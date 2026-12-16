use crate::ast::*;
use crate::lex::{self, Span};

pub struct Diagram<'a> {
    entry: &'a str,
    every: Option<String>,
    at: At,
    lanes: Vec<(&'a str, &'static str)>,
    steps: Vec<Step<'a>>,
}

pub fn sequence<'a>(
    file: &'a File,
    sources: &'a [String],
    entry: &'a str,
) -> Result<Diagram<'a>, String> {
    let (owner, name) = entry.split_once('.').unwrap_or(("", entry));
    let me = if owner.is_empty() { name } else { owner };
    let root = Frame {
        owner,
        name,
        caller: None,
    };
    let mut seq = Seq {
        file,
        sources,
        me,
        owner,
        stack: vec![root],
        lanes: vec![me],
        spawning: None,
    };
    let (decl, body) = seq
        .find(owner, name)
        .and_then(|decl| Some((decl, decl.body.as_ref()?)))
        .ok_or_else(|| {
            format!("no fn {entry} with a body (a fn inside a component is Component.fn)")
        })?;
    let at = seq.at(decl.sig.span);
    let every = decl.sig.every.as_ref().map(|every| seq.text(every.span));
    let steps = seq.block(body);
    let lanes = seq
        .lanes
        .iter()
        .map(|lane| (*lane, kind_of(file, lane)))
        .collect();
    Ok(Diagram {
        entry,
        every,
        at,
        lanes,
        steps,
    })
}

impl Diagram<'_> {
    pub fn declared(&self) -> (usize, usize) {
        (self.at.file, self.at.line)
    }

    pub fn every(&self) -> Option<&str> {
        self.every.as_deref()
    }

    pub fn mermaid(&self) -> String {
        let mut out = "sequenceDiagram\n".to_string();
        for (lane, kind) in &self.lanes {
            let shape = if *kind == "client" {
                "actor"
            } else {
                "participant"
            };
            out.push_str(&format!("    {shape} {lane}\n"));
        }
        mermaid(&self.steps, 1, &mut out);
        out
    }

    pub fn json(&self, files: &[String]) -> String {
        let files: Vec<String> = files.iter().map(|file| quote(file)).collect();
        let lanes: Vec<String> = self
            .lanes
            .iter()
            .map(|(lane, kind)| format!("{{\"name\":{},\"kind\":\"{kind}\"}}", quote(lane)))
            .collect();
        format!(
            "{{\"entry\":{},{},\"files\":[{}],\"lanes\":[{}],\"steps\":{}}}\n",
            quote(self.entry),
            place(self.at),
            files.join(","),
            lanes.join(","),
            json(&self.steps)
        )
    }
}

pub fn quote(text: &str) -> String {
    let mut out = "\"".to_string();
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out + "\""
}

enum Step<'a> {
    Call {
        from: &'a str,
        to: &'a str,
        name: &'a str,
        args: Vec<String>,
        detached: bool,
        at: At,
        def: Option<At>,
        reply: Reply<'a>,
    },
    Helper {
        lane: &'a str,
        name: &'a str,
        args: Vec<String>,
        detached: bool,
        at: At,
        def: At,
        steps: Vec<Step<'a>>,
    },
    Note {
        lane: &'a str,
        text: String,
        at: At,
    },
    Exit {
        lane: &'a str,
        to: Option<&'a str>,
        func: Option<&'a str>,
        fail: bool,
        text: String,
        at: At,
    },
    Group {
        kind: Group,
        lane: &'a str,
        subject: String,
        at: At,
        branches: Vec<(String, Vec<Step<'a>>)>,
    },
}

enum Reply<'a> {
    Opaque,
    Again,
    Body {
        result: String,
        steps: Vec<Step<'a>>,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Group {
    If,
    Else,
    Match,
    Catch,
    For,
    Atomic,
}

#[derive(Clone, Copy)]
struct At {
    file: usize,
    line: usize,
}

struct Frame<'a> {
    owner: &'a str,
    name: &'a str,
    caller: Option<&'a str>,
}

struct Seq<'a> {
    file: &'a File,
    sources: &'a [String],
    me: &'a str,
    owner: &'a str,
    stack: Vec<Frame<'a>>,
    lanes: Vec<&'a str>,
    spawning: Option<Span>,
}

impl<'a> Seq<'a> {
    fn find(&self, owner: &str, name: &str) -> Option<&'a FnDecl> {
        let file = self.file;
        let methods = file
            .actors
            .iter()
            .filter(|actor| actor.name == owner)
            .flat_map(|actor| &actor.methods);
        let top = file.fns.iter().filter(|_| owner.is_empty());
        methods.chain(top).find(|decl| decl.sig.name == name)
    }

    fn block(&mut self, block: &'a [Stmt]) -> Vec<Step<'a>> {
        let mut out = Vec::new();
        for stmt in block {
            let at = self.at(stmt.span());
            match stmt {
                Stmt::Let {
                    pat,
                    value,
                    otherwise,
                    ..
                } => {
                    out.extend(self.expr(value));
                    let label =
                        format!("{} is not {}", self.text(value.span), self.text(pat.span()));
                    let steps = self.block(otherwise.as_deref().unwrap_or(&[]));
                    out.extend(self.group(Group::Else, String::new(), at, vec![(label, steps)]));
                }
                Stmt::Assign { target, value, .. } => {
                    out.extend(self.expr(value));
                    if matches!(value.kind, ExprKind::Name(_)) || self.is_state(target) {
                        let text =
                            format!("{} = {}", self.text(target.span), self.text(value.span));
                        out.push(Step::Note {
                            lane: self.me,
                            text,
                            at,
                        });
                    }
                }
                Stmt::If {
                    cond,
                    then,
                    otherwise,
                    ..
                } => {
                    out.extend(self.expr(cond));
                    let label = self.text(cond.span);
                    let branches = vec![
                        (label.clone(), self.block(then)),
                        (
                            format!("not ({label})"),
                            self.block(otherwise.as_deref().unwrap_or(&[])),
                        ),
                    ];
                    out.extend(self.group(Group::If, label, at, branches));
                }
                Stmt::Match {
                    scrutinee,
                    arms,
                    span,
                } => {
                    out.extend(self.expr(scrutinee));
                    let mut branches: Vec<(String, Vec<Step<'a>>)> = arms
                        .iter()
                        .map(|arm| {
                            let shown = |pat: &Pat| match pat {
                                Pat::Wild(_) => "_".to_string(),
                                pat => self.text(pat.span()),
                            };
                            let pats: Vec<String> = arm.pats.iter().map(shown).collect();
                            (pats.join(" | "), self.block(&arm.body))
                        })
                        .collect();
                    let subject = self.text(scrutinee.span);
                    let otherwise = arms.get(1).and_then(|arm| arm.pats.first());
                    if matches!(otherwise, Some(Pat::Wild(wild)) if wild == span) {
                        let label = format!("{subject} is {}", branches[0].0);
                        branches[1].0 = format!("not ({label})");
                        branches[0].0 = label.clone();
                        out.extend(self.group(Group::If, label, at, branches));
                    } else {
                        out.extend(self.group(Group::Match, subject, at, branches));
                    }
                }
                Stmt::For {
                    pat, iter, body, ..
                } => {
                    out.extend(self.expr(iter));
                    let label = format!("{} in {}", self.text(pat.span()), self.text(iter.span));
                    let branches = vec![(label, self.block(body))];
                    out.extend(self.group(Group::For, String::new(), at, branches));
                }
                Stmt::Atomic { store, body, .. } => {
                    let branches = vec![(store.clone(), self.block(body))];
                    out.extend(self.group(Group::Atomic, String::new(), at, branches));
                }
                Stmt::Return { value, .. } => {
                    out.extend(value.iter().flat_map(|value| self.expr(value)));
                    let text = value
                        .as_ref()
                        .map_or(String::new(), |value| self.text(value.span));
                    out.push(self.leaving(false, text, at));
                }
                Stmt::Fail { error, message, .. } => {
                    let text = format!("{error} {}", flat(message.as_deref().unwrap_or("")));
                    out.push(self.leaving(true, text.trim().to_string(), at));
                }
                Stmt::Note { text, .. } => out.push(Step::Note {
                    lane: self.me,
                    text: flat(text),
                    at,
                }),
                Stmt::Loop { body, .. } => {
                    let branches = vec![("forever".to_string(), self.block(body))];
                    out.extend(self.group(Group::For, String::new(), at, branches));
                }
                Stmt::Wait { length, .. } => out.push(Step::Note {
                    lane: self.me,
                    text: format!("wait {}", self.text(length.span)),
                    at,
                }),
                Stmt::Spawn(expr) => {
                    self.spawning = Some(match &expr.kind {
                        ExprKind::Catch(call, _) => call.span,
                        _ => expr.span,
                    });
                    out.extend(self.expr(expr));
                    self.spawning = None;
                }
                Stmt::Expr(expr) => out.extend(self.expr(expr)),
            }
        }
        out
    }

    fn at(&self, span: Span) -> At {
        let (line, _) = lex::line_col(&self.sources[span.file], span.lo);
        At {
            file: span.file,
            line,
        }
    }

    fn expr(&mut self, expr: &'a Expr) -> Vec<Step<'a>> {
        let mut out = Vec::new();
        match &expr.kind {
            ExprKind::Field(inner, _) | ExprKind::Not(inner) | ExprKind::Try(inner) => {
                out.extend(self.expr(inner))
            }
            ExprKind::Index(left, right)
            | ExprKind::Binary(_, left, right)
            | ExprKind::Filter {
                list: left,
                cond: right,
                ..
            } => {
                out.extend(self.expr(left));
                out.extend(self.expr(right));
            }
            ExprKind::Str(items) | ExprKind::List(items) | ExprKind::Tuple(items) => {
                out.extend(items.iter().flat_map(|item| self.expr(item)))
            }
            ExprKind::Record { fields, .. } => {
                out.extend(fields.iter().flat_map(|(_, value)| self.expr(value)))
            }
            ExprKind::Call { callee, on, args } => {
                let detached = self.spawning == Some(expr.span);
                let inputs = on.iter().map(|on| &**on).chain(args);
                out.extend(inputs.flat_map(|input| self.expr(input)));
                out.extend(self.call(callee, args, self.at(expr.span), detached));
            }
            ExprKind::Catch(inner, arms) => {
                out.extend(self.expr(inner));
                let branches = arms
                    .iter()
                    .map(|arm| {
                        let errors = if arm.errors.is_empty() {
                            "any error".to_string()
                        } else {
                            arm.errors.join(" | ")
                        };
                        (errors, self.block(&arm.body))
                    })
                    .collect();
                let at = self.at(arms.first().map_or(expr.span, |arm| arm.span));
                out.extend(self.group(Group::Catch, String::new(), at, branches));
            }
            ExprKind::Int
            | ExprKind::Dur
            | ExprKind::Bool
            | ExprKind::Var(_)
            | ExprKind::Name(_) => {}
        }
        out
    }

    fn is_state(&self, target: &Expr) -> bool {
        let whole = match &target.kind {
            ExprKind::Index(base, _) => base,
            _ => target,
        };
        let fields = self
            .file
            .actors
            .iter()
            .filter(|actor| actor.name == self.owner);
        let mut fields = fields.flat_map(|actor| &actor.fields);
        path_of(whole).is_some_and(|path| fields.any(|field| field.name == path[0]))
    }

    fn text(&self, span: Span) -> String {
        flat(&self.sources[span.file][span.lo..span.hi])
    }

    fn group(
        &self,
        kind: Group,
        subject: String,
        at: At,
        branches: Vec<(String, Vec<Step<'a>>)>,
    ) -> Option<Step<'a>> {
        let branches: Vec<(String, Vec<Step<'a>>)> = branches
            .into_iter()
            .filter(|(_, steps)| !steps.is_empty())
            .collect();
        (!branches.is_empty()).then_some(Step::Group {
            kind,
            lane: self.me,
            subject,
            at,
            branches,
        })
    }

    fn leaving(&self, fail: bool, text: String, at: At) -> Step<'a> {
        let (to, func) = match self.stack.as_slice() {
            [.., frame] if self.stack.len() > 1 => (frame.caller, Some(frame.name)),
            _ => (None, None),
        };
        Step::Exit {
            lane: self.me,
            to,
            func,
            fail,
            text,
            at,
        }
    }

    fn call(
        &mut self,
        callee: &'a Callee,
        args: &'a [Expr],
        at: At,
        detached: bool,
    ) -> Vec<Step<'a>> {
        let (owner, name, remote) = match callee {
            Callee::Method(actor, method) => (actor.as_str(), method.as_str(), true),
            Callee::Fn(name) if self.find(self.owner, name).is_some() => {
                (self.owner, name.as_str(), false)
            }
            Callee::Fn(name) => ("", name.as_str(), false),
        };
        let decl = self.find(owner, name);
        let def = decl.map(|decl| self.at(decl.sig.span));
        let body = decl.and_then(|decl| decl.body.as_ref());
        let again = self
            .stack
            .iter()
            .any(|frame| frame.owner == owner && frame.name == name);
        let from = self.me;
        if remote && !self.lanes.contains(&owner) {
            self.lanes.push(owner);
        }
        let inner = match body {
            Some(body) if !again => {
                let caller = (self.me, self.owner);
                if remote {
                    (self.me, self.owner) = (owner, owner);
                }
                self.stack.push(Frame {
                    owner,
                    name,
                    caller: (remote && !detached).then_some(from),
                });
                let steps = self.block(body);
                self.stack.pop();
                (self.me, self.owner) = caller;
                Some(steps)
            }
            _ => None,
        };
        let step = match (remote, inner, def) {
            (true, inner, _) => Step::Call {
                from,
                to: owner,
                name,
                args: args.iter().map(|arg| self.text(arg.span)).collect(),
                detached,
                at,
                def,
                reply: match (inner, decl) {
                    (Some(steps), Some(decl)) => Reply::Body {
                        result: type_text(&decl.sig.ret),
                        steps,
                    },
                    _ if again && body.is_some() => Reply::Again,
                    _ => Reply::Opaque,
                },
            },
            (false, Some(steps), Some(def)) if !steps.is_empty() => Step::Helper {
                lane: from,
                name,
                args: args
                    .iter()
                    .map(|arg| self.text(arg.span))
                    .filter(|arg| !arg.is_empty())
                    .collect(),
                detached,
                at,
                def,
                steps,
            },
            (false, None, _) if again && body.is_some() => Step::Note {
                lane: from,
                text: format!("{name} again"),
                at,
            },
            _ => return Vec::new(),
        };
        vec![step]
    }
}

fn kind_of(file: &File, lane: &str) -> &'static str {
    match file.actors.iter().find(|actor| actor.name == lane) {
        Some(actor) => match actor.kind {
            Kind::Actor => "actor",
            Kind::Store => "store",
            Kind::Client => "client",
            Kind::Service => "service",
        },
        None => "fn",
    }
}

fn mermaid(steps: &[Step], depth: usize, out: &mut String) {
    let pad = "    ".repeat(depth);
    for step in steps {
        match step {
            Step::Call {
                from,
                to,
                name,
                args,
                detached,
                reply,
                ..
            } => {
                let args: Vec<String> = args.iter().map(|arg| clean(arg)).collect();
                let arrow = if *detached { "-)" } else { "->>" };
                out.push_str(&format!(
                    "{pad}{from}{arrow}{to}: {name}({})\n",
                    args.join(", ")
                ));
                match reply {
                    Reply::Opaque => {}
                    Reply::Again => out.push_str(&format!("{pad}Note over {from}: {name} again\n")),
                    Reply::Body { result, steps } => {
                        mermaid(steps, depth, out);
                        if !detached {
                            out.push_str(&format!("{pad}{to}-->>{from}: {result}\n"));
                        }
                    }
                }
            }
            Step::Helper {
                lane,
                name,
                detached,
                steps,
                ..
            } => {
                let spawn = if *detached { "spawn " } else { "" };
                out.push_str(&format!("{pad}Note over {lane}: {spawn}{name}\n"));
                mermaid(steps, depth, out);
            }
            Step::Note { lane, text, .. } => {
                out.push_str(&format!("{pad}Note over {lane}: {}\n", clean(text)))
            }
            Step::Exit {
                lane,
                func,
                fail,
                text,
                ..
            } => {
                let verb = match (func, fail) {
                    (None, false) => "return".to_string(),
                    (None, true) => "fail".to_string(),
                    (Some(name), false) => format!("{name} returns"),
                    (Some(name), true) => format!("{name} fails"),
                };
                out.push_str(&format!("{pad}Note over {lane}: {verb} {}\n", clean(text)));
            }
            Step::Group {
                kind,
                subject,
                branches,
                ..
            } => {
                for (index, (label, steps)) in branches.iter().enumerate() {
                    let word = match kind {
                        _ if index > 0 => "else",
                        Group::For => "loop",
                        Group::Atomic => "critical",
                        _ if branches.len() == 1 => "opt",
                        _ => "alt",
                    };
                    let label = match kind {
                        Group::Match => format!("{subject} is {label}"),
                        Group::Catch => format!("fails with {label}"),
                        Group::Atomic => format!("atomic {label}"),
                        Group::If | Group::Else | Group::For => label.clone(),
                    };
                    let label = label.replace(';', ",").replace('#', "");
                    out.push_str(&format!("{pad}{word} {label}\n"));
                    mermaid(steps, depth + 1, out);
                }
                out.push_str(&format!("{pad}end\n"));
            }
        }
    }
}

fn clean(text: &str) -> String {
    let text = text.replace(';', ",").replace('#', "");
    match text.char_indices().nth(90) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text,
    }
}

fn place(at: At) -> String {
    format!("\"file\":{},\"line\":{}", at.file, at.line)
}

fn json(steps: &[Step]) -> String {
    let steps: Vec<String> = steps
        .iter()
        .map(|step| match step {
            Step::Call {
                from,
                to,
                name,
                args,
                detached,
                at,
                def,
                reply,
            } => {
                let args: Vec<String> = args.iter().map(|arg| quote(arg)).collect();
                let reply = match reply {
                    Reply::Opaque => "null".to_string(),
                    Reply::Again => "\"again\"".to_string(),
                    Reply::Body { result, steps } => {
                        format!("{{\"result\":{},\"steps\":{}}}", quote(result), json(steps))
                    }
                };
                format!(
                    "{{\"t\":\"call\",\"from\":{},\"to\":{},\"name\":{},\"args\":[{}],\"detached\":{detached},{},\"def\":{},\"reply\":{reply}}}",
                    quote(from),
                    quote(to),
                    quote(name),
                    args.join(","),
                    place(*at),
                    def.map_or("null".to_string(), |def| format!("{{{}}}", place(def))),
                )
            }
            Step::Helper {
                lane,
                name,
                args,
                detached,
                at,
                def,
                steps,
            } => format!(
                "{{\"t\":\"helper\",\"lane\":{},\"name\":{},\"args\":[{}],\"detached\":{detached},{},\"def\":{{{}}},\"steps\":{}}}",
                quote(lane),
                quote(name),
                args.iter().map(|arg| quote(arg)).collect::<Vec<_>>().join(","),
                place(*at),
                place(*def),
                json(steps)
            ),
            Step::Note { lane, text, at } => format!(
                "{{\"t\":\"note\",\"lane\":{},\"text\":{},{}}}",
                quote(lane),
                quote(text),
                place(*at)
            ),
            Step::Exit {
                lane,
                to,
                func,
                fail,
                text,
                at,
            } => format!(
                "{{\"t\":\"exit\",\"lane\":{},\"to\":{},\"fn\":{},\"fail\":{fail},\"text\":{},{}}}",
                quote(lane),
                to.map_or("null".to_string(), quote),
                func.map_or("null".to_string(), quote),
                quote(text),
                place(*at)
            ),
            Step::Group {
                kind,
                lane,
                subject,
                at,
                branches,
            } => {
                let kind = match kind {
                    Group::If => "if",
                    Group::Else => "else",
                    Group::Match => "match",
                    Group::Catch => "catch",
                    Group::For => "for",
                    Group::Atomic => "atomic",
                };
                let branches: Vec<String> = branches
                    .iter()
                    .map(|(label, steps)| {
                        format!("{{\"label\":{},\"steps\":{}}}", quote(label), json(steps))
                    })
                    .collect();
                format!(
                    "{{\"t\":\"group\",\"kind\":\"{kind}\",\"lane\":{},\"subject\":{},{},\"branches\":[{}]}}",
                    quote(lane),
                    quote(subject),
                    place(*at),
                    branches.join(",")
                )
            }
        })
        .collect();
    format!("[{}]", steps.join(","))
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn type_text(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Named(name, _) => name.clone(),
        TypeExpr::Opt(inner) => format!("{}?", type_text(inner)),
        TypeExpr::List(inner) => format!("[{}]", type_text(inner)),
        TypeExpr::Map(key, value) => format!("{{{}: {}}}", type_text(key), type_text(value)),
        TypeExpr::Tuple(items) => {
            let items: Vec<String> = items.iter().map(type_text).collect();
            format!("({})", items.join(", "))
        }
        TypeExpr::Unit => "done".to_string(),
    }
}

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::Source;
use crate::ast::{self, *};
use crate::lex::{self, Span, Tok, Token};
use crate::page;
use crate::seq::type_text;

pub const GONE: char = '\u{e000}';

pub struct Spec {
    pub sources: Vec<Source>,
    pub file: File,
}

pub struct Report {
    pub before: String,
    pub after: String,
    pub flows: Vec<String>,
    pub edits: Vec<Edit>,
    pub ghosts: Vec<Ghost>,
    pub lines: Vec<Vec<(char, String)>>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Behaviour,
    Data,
    Description,
    Restructured,
    Docs,
}

pub struct Edit {
    pub class: Class,
    pub title: String,
    pub file: usize,
    pub line: usize,
    pub gone: bool,
    pub place: String,
    pub says: Vec<String>,
    pub rows: Vec<Row>,
    pub used: Vec<String>,
    pub direct: Vec<String>,
    pub via: Vec<String>,
    pub marks: Vec<(usize, usize, char)>,
    seeds: Vec<String>,
}

pub struct Row {
    pub mark: char,
    pub depth: usize,
    pub text: String,
    pub note: &'static str,
    pub line: usize,
    pub other: Option<(usize, String)>,
}

pub struct Ghost {
    owner: String,
    name: String,
    block: usize,
    index: usize,
    text: String,
    span: Span,
}

pub fn compare(before: &Spec, after: &Spec) -> Report {
    let new = Model::read(after, &Renames::default(), None);
    let mut renames = Renames::default();
    let plain = Model::read(before, &renames, None);
    renames.declared(&plain, &new);
    let named = Model::read(before, &renames, None);
    renames.functions(&named, &new);
    let old = Model::read(before, &renames, Some(&new));
    let mut work = Work {
        old: &old,
        new: &new,
        edits: Vec::new(),
        ghosts: Vec::new(),
        resigned: Vec::new(),
        usual: HashMap::new(),
        follow: Vec::new(),
        moves: Moves::default(),
    };
    work.run(&renames);
    let Work {
        mut edits, ghosts, ..
    } = work;
    for edit in &mut edits {
        (edit.direct, edit.via) = reach(&new, &edit.seeds);
    }
    edits.sort_by_key(|edit| (edit.class, edit.gone, edit.file, edit.line));
    let mut taken = vec![false; before.sources.len()];
    let lines = after
        .sources
        .iter()
        .map(|source| {
            let twin = (0..before.sources.len())
                .find(|at| !taken[*at] && base(&before.sources[*at]) == base(source));
            let was = twin.map_or("", |at| {
                taken[at] = true;
                before.sources[at].text.as_str()
            });
            lines(was, &source.text)
        })
        .collect();
    Report {
        before: before.sources[0].path.display().to_string(),
        after: after.sources[0].path.display().to_string(),
        flows: new.flows.clone(),
        edits,
        ghosts,
        lines,
    }
}

pub fn text(report: &Report) -> String {
    let mut out = format!("skel diff: {} -> {}\n", report.before, report.after);
    let (files, plus, minus) = stats(report);
    out += &format!(
        "{files} of {} files differ: +{plus} -{minus} lines.\n",
        report.lines.len()
    );
    if report.edits.is_empty() {
        let same = match files {
            0 => "The specs are the same.\n",
            _ => "No change in meaning: only layout, order or free-standing comments differ.\n",
        };
        return out + same;
    }
    out += &format!("\n{}\n", summary(report).join("\n"));
    for (class, title, about) in SECTIONS {
        let edits: Vec<&Edit> = report
            .edits
            .iter()
            .filter(|edit| edit.class == class)
            .collect();
        if edits.is_empty() {
            continue;
        }
        out += &format!("\n{}: {about}\n", title.to_uppercase());
        let mut last: Option<(&[String], &[String])> = None;
        for edit in edits {
            let pad = 78usize.saturating_sub(edit.title.chars().count() + edit.place.len());
            out += &format!(
                "\n  {}{}{}\n",
                edit.title,
                " ".repeat(pad.max(2)),
                edit.place
            );
            for say in &edit.says {
                out += &format!("    {say}\n");
            }
            for row in edit.rows.iter().take(SHOWN) {
                let note = match row.note {
                    "" => String::new(),
                    note => format!("    <- {note}"),
                };
                let pad = "  ".repeat(row.depth);
                out += &format!("      {} {pad}{}{note}\n", row.mark, row.text);
            }
            if edit.rows.len() > SHOWN {
                out += &format!("        ... {} more lines\n", edit.rows.len() - SHOWN);
            }
            if !edit.used.is_empty() {
                out += &format!("    used in {}\n", list(&edit.used));
            }
            if class == Class::Restructured || class == Class::Docs {
                continue;
            }
            let now = (edit.direct.as_slice(), edit.via.as_slice());
            out += &match (edit.direct.is_empty(), last == Some(now)) {
                (true, _) if edit.gone => String::new(),
                (true, _) => "    no flow reaches it\n".to_string(),
                (false, true) => "    reaches the same flows\n".to_string(),
                (false, false) => format!("    reaches {}\n", reached(&edit.direct, &edit.via)),
            };
            last = Some(now);
        }
    }
    let touched = touched(report);
    out += &format!(
        "\n{} of {} flows are untouched.\n",
        report.flows.len() - touched.len(),
        report.flows.len()
    );
    out
}

pub fn json(report: &Report) -> String {
    let edits: Vec<Value> = report
        .edits
        .iter()
        .map(|edit| {
            let rows: Vec<Value> = edit
                .rows
                .iter()
                .map(|row| {
                    json!([
                        row.mark.to_string(),
                        row.depth,
                        row.text,
                        row.note,
                        row.line,
                        row.other
                    ])
                })
                .collect();
            let lines: Vec<Value> = edit
                .marks
                .iter()
                .map(|(file, line, _)| json!([file, line]))
                .collect();
            json!({
                "cls": SECTIONS.iter().position(|(class, ..)| *class == edit.class),
                "title": edit.title,
                "place": edit.place,
                "says": edit.says,
                "rows": rows,
                "used": edit.used,
                "direct": edit.direct,
                "via": edit.via,
                "lines": lines,
            })
        })
        .collect();
    let mut marks = vec![serde_json::Map::new(); report.lines.len()];
    let drawn = report.edits.iter().flat_map(|edit| &edit.marks);
    for (file, line, mark) in drawn.filter(|(_, _, mark)| *mark != 'g') {
        let slot = marks[*file].entry(line.to_string()).or_insert(json!("f"));
        if *mark == '+' || *mark == '~' && *slot == json!("f") {
            *slot = json!(mark.to_string());
        }
    }
    json!({
        "before": report.before,
        "after": report.after,
        "summary": summary(report),
        "flows": report.flows.len(),
        "edits": edits,
        "marks": marks,
    })
    .to_string()
}

pub fn touched(report: &Report) -> Vec<String> {
    let reached = |flow: &&String| {
        let edits = &report.edits;
        edits
            .iter()
            .any(|edit| edit.direct.contains(flow) || edit.via.contains(flow))
    };
    report.flows.iter().filter(reached).cloned().collect()
}

pub fn inject(file: &mut File, ghosts: &[Ghost]) {
    let tops = file.fns.iter_mut().map(|decl| ("", decl));
    let methods = file.actors.iter_mut().flat_map(|actor| {
        let owner = actor.name.as_str();
        actor.methods.iter_mut().map(move |decl| (owner, decl))
    });
    for (owner, decl) in tops.chain(methods) {
        let mine: Vec<&Ghost> = ghosts
            .iter()
            .filter(|ghost| ghost.owner == owner && ghost.name == decl.sig.name)
            .collect();
        if let (false, Some(body)) = (mine.is_empty(), decl.body.as_mut()) {
            plant(body, &mut 0, &mine);
        }
    }
}

pub fn lines(before: &str, after: &str) -> Vec<(char, String)> {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    let pairs = lcs(&old, &new, &|a, b| a == b);
    for (x, y) in pairs.into_iter().chain([(old.len(), new.len())]) {
        out.extend(old[i..x].iter().map(|line| ('-', line.to_string())));
        out.extend(new[j..y].iter().map(|line| ('+', line.to_string())));
        out.extend(new.get(y).map(|line| (' ', line.to_string())));
        (i, j) = (x + 1, y + 1);
    }
    out
}

const SEP: &str = "\u{1}";

const SHOWN: usize = 16;

const SECTIONS: [(Class, &str, &str); 5] = [
    (Class::Behaviour, "Behaviour", "what happens"),
    (Class::Data, "Data", "types, errors and constants"),
    (
        Class::Description,
        "Descriptions",
        "things with no body, where the comment is all the spec says",
    ),
    (
        Class::Restructured,
        "Restructured",
        "the same thing under another name or in another place",
    ),
    (Class::Docs, "Documentation", "comments and code references"),
];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Sort {
    Part,
    State,
    Fn,
    Type,
    Error,
    Const,
}

#[derive(Default)]
struct Facts {
    entry: bool,
    open: bool,
    saved: bool,
    every: String,
    errors: Vec<String>,
    kind: &'static str,
    per: String,
    guard: String,
    params: Vec<(String, String)>,
}

struct Item {
    sort: Sort,
    key: String,
    owner: String,
    home: String,
    name: String,
    title: String,
    file: usize,
    line: usize,
    head: String,
    sig: String,
    facts: Facts,
    parts: Vec<(String, String, String)>,
    about: String,
    inner: String,
    refs: Vec<String>,
    body: Option<Vec<Node>>,
    shift: usize,
    bare: bool,
    words: HashSet<String>,
    calls: Vec<String>,
    shape: String,
    locals: Vec<(String, String)>,
    span: Span,
}

struct Node {
    sort: &'static str,
    clash: Vec<(String, String)>,
    toks: Vec<String>,
    full: String,
    show: String,
    line: usize,
    span: Span,
    limbs: Vec<Limb>,
}

struct Limb {
    label: String,
    key: String,
    tab: usize,
    block: usize,
    line: usize,
    body: Vec<Node>,
}

#[derive(Default)]
struct Renames {
    names: HashMap<String, String>,
    fns: HashMap<(String, String), String>,
    said: Vec<(Sort, String, String)>,
}

struct Model {
    items: Vec<Item>,
    at: HashMap<(Sort, String), usize>,
    files: Vec<String>,
    tops: Vec<String>,
    flows: Vec<String>,
}

struct Reader<'a> {
    spec: &'a Spec,
    toks: Vec<Vec<Token>>,
    renames: &'a Renames,
    owner: String,
    locals: HashMap<String, String>,
    next: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Same,
    Add,
    Del,
    Edit,
    Deep,
}

struct D<'a> {
    mark: Mark,
    node: &'a Node,
    was: Option<&'a Node>,
    kept: Vec<&'a Node>,
    limbs: Vec<DL<'a>>,
    swapped: Vec<(&'a Limb, &'a Limb)>,
    moved: bool,
}

struct DL<'a> {
    mark: Mark,
    limb: &'a Limb,
    was: Option<&'a Limb>,
    body: Vec<D<'a>>,
}

struct Work<'a> {
    old: &'a Model,
    new: &'a Model,
    edits: Vec<Edit>,
    ghosts: Vec<Ghost>,
    resigned: Vec<Resign>,
    usual: HashMap<String, Vec<String>>,
    follow: Vec<(String, String)>,
    moves: Moves,
}

#[derive(Default)]
struct Moves {
    into: HashMap<String, String>,
    from: HashMap<String, String>,
    old: HashMap<String, String>,
}

struct Resign {
    key: String,
    owner: String,
    name: String,
    old: Vec<String>,
    new: Vec<String>,
}

struct Place<'a> {
    owner: &'a str,
    name: &'a str,
    file: usize,
    anchor: Span,
}

type Chunk<'a> = (&'a [Node], &'a [Node], Option<(&'a Node, &'a Node)>);

impl Renames {
    fn declared(&mut self, old: &Model, new: &Model) {
        for sort in [Sort::Part, Sort::Type, Sort::Const, Sort::Error] {
            let gone: Vec<&Item> = old.only(new, sort);
            let came: Vec<&Item> = new.only(old, sort);
            let alike = |was: &Item, now: &Item| match sort {
                Sort::Error => gone.len() == 1 && came.len() == 1,
                _ => was.shape == now.shape,
            };
            for was in &gone {
                let twins: Vec<&&Item> = came.iter().filter(|now| alike(was, now)).collect();
                let [now] = twins.as_slice() else {
                    continue;
                };
                if gone.iter().filter(|other| alike(other, now)).count() == 1 {
                    self.names.insert(was.name.clone(), now.name.clone());
                    self.said.push((sort, was.title.clone(), now.key.clone()));
                }
            }
        }
    }

    fn functions(&mut self, old: &Model, new: &Model) {
        let gone: Vec<&Item> = old.only(new, Sort::Fn);
        let came: Vec<&Item> = new.only(old, Sort::Fn);
        for was in &gone {
            let alike = |other: &&&Item| other.owner == was.owner && other.shape == was.shape;
            let twins: Vec<&&Item> = came.iter().filter(alike).collect();
            let rivals = gone.iter().filter(|other| alike(&other)).count();
            if let ([now], 1) = (twins.as_slice(), rivals) {
                self.fns
                    .insert((was.home.clone(), was.name.clone()), now.name.clone());
                self.said
                    .push((Sort::Fn, was.title.clone(), now.key.clone()));
            }
        }
    }
}

impl Model {
    fn read(spec: &Spec, renames: &Renames, peer: Option<&Model>) -> Model {
        let toks = spec.sources.iter().enumerate();
        let toks = toks.map(|(at, source)| lex::lex(&source.text, at).unwrap_or_default());
        let mut reader = Reader {
            spec,
            toks: toks.collect(),
            renames,
            owner: String::new(),
            locals: HashMap::new(),
            next: 0,
        };
        let file = &spec.file;
        let mut items = Vec::new();
        for decl in &file.types {
            items.push(reader.type_decl(decl));
        }
        for (name, span) in &file.errors {
            let head = format!("error {name}");
            items.push(reader.item(Sort::Error, "", name, &head, *span));
        }
        for decl in &file.consts {
            let head = format!("const {} = {}", decl.name, reader.text(decl.value.span));
            items.push(reader.item(Sort::Const, "", &decl.name, &head, decl.span));
        }
        for actor in &file.actors {
            items.extend(reader.actor(actor, peer));
        }
        for decl in &file.fns {
            items.push(reader.function(decl, None, peer));
        }
        items.sort_by_key(|item| (item.file, item.line));
        let at = items.iter().enumerate();
        let at = at.map(|(at, item)| ((item.sort, item.key.clone()), at));
        let flows = file.actors.iter().flat_map(|actor| {
            let drawn = actor
                .methods
                .iter()
                .filter(|decl| decl.entry && decl.body.is_some());
            drawn.map(move |decl| format!("{}.{}", actor.name, decl.sig.name))
        });
        Model {
            at: at.collect(),
            files: spec.sources.iter().map(base).collect(),
            tops: spec
                .sources
                .iter()
                .map(|source| top(&source.text))
                .collect(),
            flows: flows.collect(),
            items,
        }
    }

    fn only<'a>(&'a self, other: &Model, sort: Sort) -> Vec<&'a Item> {
        let lone = |item: &&Item| item.sort == sort && other.find(sort, &item.key).is_none();
        self.items.iter().filter(lone).collect()
    }

    fn find(&self, sort: Sort, key: &str) -> Option<&Item> {
        self.at
            .get(&(sort, key.to_string()))
            .map(|at| &self.items[*at])
    }

    fn place(&self, item: &Item) -> String {
        format!("{}:{}", self.files[item.file], item.line)
    }
}

impl Reader<'_> {
    fn type_decl(&mut self, decl: &TypeDecl) -> Item {
        let field = |field: &Field| match field.name.starts_with('_') {
            true => type_text(&field.ty),
            false => format!("{}: {}", field.name, type_text(&field.ty)),
        };
        let fields = |fields: &[Field]| fields.iter().map(field).collect::<Vec<_>>().join(", ");
        let mut parts: Vec<(String, String)> = Vec::new();
        let head = match &decl.body {
            TypeBody::Opaque => format!("type {}", decl.name),
            TypeBody::Record(list) => {
                parts.extend(list.iter().map(|item| (item.name.clone(), field(item))));
                format!("type {} {{ {} }}", decl.name, fields(list))
            }
            TypeBody::Sum {
                variants,
                transitions,
            } => {
                for variant in variants {
                    let inner = match variant.fields.is_empty() {
                        true => String::new(),
                        false => format!("({})", fields(&variant.fields)),
                    };
                    parts.push((variant.name.clone(), format!("{}{inner}", variant.name)));
                }
                let all: Vec<&str> = parts.iter().map(|(_, show)| show.as_str()).collect();
                let mut head = format!("type {} = {}", decl.name, all.join(" | "));
                let moves: Vec<String> = transitions
                    .iter()
                    .map(|step| format!("{} -> {}", step.from, step.to))
                    .collect();
                if !moves.is_empty() {
                    head += &format!(" transitions {{ {} }}", moves.join(", "));
                }
                parts.extend(moves.into_iter().map(|step| (step.clone(), step)));
                head
            }
        };
        let mut item = self.item(Sort::Type, "", &decl.name, &head, decl.span);
        item.parts = parts
            .into_iter()
            .map(|(key, show)| (key, self.lexed(&show).join(SEP), show))
            .collect();
        item.bare = matches!(decl.body, TypeBody::Opaque);
        item.refs = decl
            .references
            .iter()
            .map(|found| found.target.clone())
            .collect();
        item
    }

    fn item(&mut self, sort: Sort, owner: &str, name: &str, head: &str, span: Span) -> Item {
        let text = &self.spec.sources[span.file].text;
        let (line, _) = lex::line_col(text, span.lo);
        let toks = self.lexed(head);
        let rename = |name: &str| self.renames.names.get(name).cloned();
        let owned = rename(owner).unwrap_or(owner.to_string());
        let named = match sort {
            Sort::Fn => self
                .renames
                .fns
                .get(&(owner.to_string(), name.to_string()))
                .cloned(),
            Sort::State => None,
            _ => rename(name),
        };
        let named = named.unwrap_or(name.to_string());
        let dotted = |owner: &str, name: &str| match owner {
            "" => name.to_string(),
            owner => format!("{owner}.{name}"),
        };
        let first = head.split(' ').next().unwrap_or("");
        let title = match (sort, owner) {
            (Sort::Fn, "") => format!("fn {name}"),
            (Sort::Fn | Sort::State, owner) => format!("{owner}.{name}"),
            _ => format!("{first} {name}"),
        };
        let shape: Vec<&str> = toks
            .iter()
            .map(|tok| if *tok == named { "\u{2}" } else { tok.as_str() })
            .collect();
        Item {
            sort,
            key: dotted(&owned, &named),
            owner: owned,
            home: owner.to_string(),
            name: named,
            title,
            file: span.file,
            line,
            head: head.to_string(),
            sig: toks.join(SEP),
            facts: Facts::default(),
            parts: Vec::new(),
            about: comment(text, line),
            inner: String::new(),
            refs: Vec::new(),
            body: None,
            shift: 0,
            bare: false,
            words: toks
                .iter()
                .cloned()
                .chain(toks.iter().flat_map(|tok| holes(tok)).map(str::to_string))
                .collect(),
            calls: Vec::new(),
            shape: shape.join(SEP),
            locals: Vec::new(),
            span,
        }
    }

    fn lexed(&self, text: &str) -> Vec<String> {
        self.norm(&lex::lex(text, 0).unwrap_or_default())
    }

    fn norm(&self, toks: &[Token]) -> Vec<String> {
        let mut out = Vec::new();
        for (at, token) in toks.iter().enumerate() {
            out.push(match &token.tok {
                Tok::Upper(name) => self.renames.names.get(name).unwrap_or(name).clone(),
                Tok::Lower(name) => self.lower(toks, at, name),
                Tok::Int(value) => value.to_string(),
                Tok::Dur(text) => text.clone(),
                Tok::Str(text) => format!("\"{text}\""),
                Tok::Sym(sym) => sym.to_string(),
                Tok::Eof => continue,
            });
        }
        out
    }

    fn lower(&self, toks: &[Token], at: usize, name: &str) -> String {
        let sym = |at: usize, want: &str| matches!(toks.get(at).map(|token| &token.tok), Some(Tok::Sym(found)) if *found == want);
        let renamed = |owner: &str| self.renames.fns.get(&(owner.to_string(), name.to_string()));
        let found = if at > 0 && sym(at - 1, ".") {
            receiver(toks, at - 1).and_then(renamed)
        } else if let Some(local) = self.locals.get(name) {
            Some(local)
        } else if sym(at + 1, "(") {
            renamed(&self.owner).or_else(|| renamed(""))
        } else {
            self.renames.names.get(name)
        };
        found.map_or(name, String::as_str).to_string()
    }

    fn text(&self, span: Span) -> String {
        flat(&self.spec.sources[span.file].text[span.lo..span.hi])
    }

    fn actor(&mut self, actor: &ActorDecl, peer: Option<&Model>) -> Vec<Item> {
        let kind = match actor.kind {
            Kind::Actor => "actor",
            Kind::Store => "store",
            Kind::Client => "client",
            Kind::Service => "service",
        };
        let per = actor.key.as_ref().map_or(String::new(), |key| {
            format!("{}: {}", key.name, type_text(&key.ty))
        });
        let named = actor.guard.as_ref().map(|(name, _)| name.clone());
        let guard = named.unwrap_or_default();
        let mut head = format!("{kind} {}", actor.name);
        if !per.is_empty() {
            head += &format!(" per {per}");
        }
        if !guard.is_empty() {
            head += &format!(" guard {guard}");
        }
        self.owner = actor.name.clone();
        self.locals.clear();
        let mut part = self.item(Sort::Part, "", &actor.name, &head, actor.span);
        part.facts = Facts {
            kind,
            per,
            guard,
            ..Facts::default()
        };
        part.bare = matches!(actor.kind, Kind::Actor | Kind::Store);
        part.refs = actor
            .references
            .iter()
            .map(|found| found.target.clone())
            .collect();
        let mut items = Vec::new();
        for field in &actor.fields {
            let word = if field.saved { "saved" } else { "var" };
            let head = format!("{word} {}: {}", field.name, type_text(&field.ty));
            let mut item = self.item(Sort::State, &actor.name, &field.name, &head, field.span);
            item.facts.saved = field.saved;
            item.bare = true;
            item.refs = field
                .references
                .iter()
                .map(|found| found.target.clone())
                .collect();
            items.push(item);
        }
        for decl in &actor.methods {
            items.push(self.function(decl, Some(actor), peer));
        }
        let names: Vec<&str> = items.iter().map(|item| item.name.as_str()).collect();
        part.shape = format!("{kind}{SEP}{}", names.join(SEP));
        part.parts = items
            .iter()
            .map(|item| (item.name.clone(), String::new(), item.head.clone()))
            .collect();
        items.insert(0, part);
        items
    }

    fn guard<'a>(&self, decl: &FnDecl, actor: &'a ActorDecl) -> Option<&'a FnDecl> {
        let first = decl.body.as_ref()?.first()?;
        let span = match first {
            Stmt::Expr(expr)
                if expr.span.file != decl.sig.span.file || expr.span.lo < decl.sig.span.lo =>
            {
                expr.span
            }
            _ => return None,
        };
        let text = &self.spec.sources[span.file].text[span.lo..span.hi];
        let name = text.trim_end_matches('?');
        actor.methods.iter().find(|found| found.sig.name == name)
    }

    fn function(&mut self, decl: &FnDecl, actor: Option<&ActorDecl>, peer: Option<&Model>) -> Item {
        let sig = &decl.sig;
        let owner = actor.map_or("", |actor| actor.name.as_str());
        let guard = actor.and_then(|actor| self.guard(decl, actor));
        let skipped = guard.map_or(0, |guard| guard.sig.params.len());
        let params: Vec<(String, String)> = sig.params[skipped..]
            .iter()
            .map(|param| (param.name.clone(), type_text(&param.ty)))
            .collect();
        let given =
            |error: &&(String, Span)| !guard.is_some_and(|guard| guard.sig.errors.contains(error));
        let errors: Vec<String> = sig
            .errors
            .iter()
            .filter(given)
            .map(|(name, _)| name.clone())
            .collect();
        let every = sig
            .every
            .as_ref()
            .map_or(String::new(), |every| self.text(every.span));
        let listed: Vec<String> = sig.params[skipped..]
            .iter()
            .map(|param| {
                let word = if param.mutable { "mut " } else { "" };
                format!("{word}{}: {}", param.name, type_text(&param.ty))
            })
            .collect();
        let mut head = format!("fn {}({})", sig.name, listed.join(", "));
        if decl.entry {
            head = format!("entry {head}");
        }
        if decl.open {
            head = format!("open {head}");
        }
        if !matches!(sig.ret, TypeExpr::Unit) {
            head += &format!(" -> {}", type_text(&sig.ret));
        }
        if !errors.is_empty() {
            head += &format!(" ! {}", errors.join(", "));
        }
        let needs: Vec<String> = sig
            .requires
            .iter()
            .map(|need| format!("{} in {}", need.path.join("."), need.variants.join(" | ")))
            .collect();
        if !needs.is_empty() {
            head += &format!(" where {}", needs.join(", "));
        }
        if !every.is_empty() {
            head += &format!(" every {every}");
        }
        self.owner = owner.to_string();
        self.locals.clear();
        let mut item = self.item(Sort::Fn, owner, &sig.name, &head, sig.span);
        let twin = peer.and_then(|peer| peer.find(Sort::Fn, &item.key));
        let typed = |twin: &&Item| {
            let types = |list: &[(String, String)]| {
                list.iter().map(|(_, ty)| ty.clone()).collect::<Vec<_>>()
            };
            types(&twin.facts.params) == types(&params)
        };
        if let Some(twin) = twin.filter(typed) {
            let pairs = params.iter().zip(&twin.facts.params);
            let fresh = |name: &String| !params.iter().any(|(found, _)| found == name);
            let renamed = pairs.filter(|(was, now)| was.0 != now.0 && fresh(&now.0));
            item.locals = renamed
                .map(|(was, now)| (was.0.clone(), now.0.clone()))
                .collect();
            if !item.locals.is_empty() {
                self.locals = item.locals.iter().cloned().collect();
                let locals = std::mem::take(&mut item.locals);
                item = self.item(Sort::Fn, owner, &sig.name, &head, sig.span);
                item.locals = locals;
            }
        }
        item.facts = Facts {
            entry: decl.entry,
            open: decl.open,
            every,
            errors,
            params,
            ..Facts::default()
        };
        item.bare = decl.body.is_none();
        item.refs = decl
            .references
            .iter()
            .map(|found| found.target.clone())
            .collect();
        let Some(body) = &decl.body else {
            return item;
        };
        item.shift = guard.map_or(0, |_| 1);
        self.next = 1;
        let nodes: Vec<Node> = body[item.shift..]
            .iter()
            .map(|stmt| self.node(stmt))
            .collect();
        let mut seen = Vec::new();
        collect(&nodes, &mut seen);
        item.words.extend(seen.iter().map(|tok| tok.to_string()));
        let fulls: Vec<&str> = nodes.iter().map(|node| node.full.as_str()).collect();
        let shape = format!("{}{SEP}{}", item.sig, fulls.join(SEP));
        let shape: Vec<&str> = shape
            .split(SEP)
            .map(|tok| if tok == item.name { "\u{2}" } else { tok })
            .collect();
        item.shape = shape.join(SEP);
        let mut end = sig.span.hi;
        let sibling = |name: &str| {
            actor.is_some_and(|actor| actor.methods.iter().any(|found| found.sig.name == name))
        };
        walk_block(body, &mut |found| match found {
            ast::Node::Stmt(stmt) => end = end.max(stmt.span().hi),
            ast::Node::Expr(expr) => {
                end = end.max(expr.span.hi);
                if let ExprKind::Call { callee, .. } = &expr.kind {
                    item.calls.push(match callee {
                        Callee::Method(owner, name) => format!("{owner}.{name}"),
                        Callee::Fn(name) if sibling(name) => format!("{owner}.{name}"),
                        Callee::Fn(name) => name.clone(),
                    });
                }
            }
        });
        let text = &self.spec.sources[sig.span.file].text;
        let (last, _) = lex::line_col(text, end);
        let inside = text.lines().take(last).skip(item.line).filter_map(trailing);
        item.inner = inside.collect::<Vec<_>>().join(" ");
        item.body = Some(nodes);
        item
    }

    fn node(&mut self, stmt: &Stmt) -> Node {
        let span = stmt.span();
        let head = match lead(stmt) {
            Some(Expr {
                kind: ExprKind::Catch(inner, _),
                ..
            }) => Some(inner.span.hi),
            _ => None,
        };
        let sort = match stmt {
            Stmt::Let { .. } => "let",
            Stmt::Assign { .. } => "set",
            Stmt::If { .. } => "if",
            Stmt::Match { .. } if conditional(stmt) => "if",
            Stmt::Match { .. } => "match",
            Stmt::For { .. } => "for",
            Stmt::Atomic { .. } => "atomic",
            Stmt::Return { .. } => "return",
            Stmt::Fail { .. } => "fail",
            Stmt::Note { .. } => "note",
            Stmt::Loop { .. } => "loop",
            Stmt::Wait { .. } => "wait",
            Stmt::Spawn(_) => "spawn",
            Stmt::Expr(_) => "do",
        };
        let shown = Span {
            hi: head.unwrap_or(span.hi),
            ..span
        };
        let mut toks = self.norm(self.slice(shown));
        let mut show = self.text(shown);
        let bare = sort == "return" && toks.first().map(String::as_str) != Some("return");
        if sort == "spawn" || bare {
            toks.insert(0, sort.to_string());
        }
        if sort == "spawn" {
            show = format!("spawn {show}");
        }
        if head.is_some() {
            toks.push("catch".to_string());
            show += " catch";
        }
        let (line, _) = lex::line_col(&self.spec.sources[span.file].text, span.lo);
        let mut limbs = Vec::new();
        for ((label, tab, at), block) in self.labels(stmt).into_iter().zip(kids(stmt)) {
            let id = self.next;
            self.next += 1;
            let body: Vec<Node> = block.iter().map(|stmt| self.node(stmt)).collect();
            if label == "else" && body.is_empty() {
                continue;
            }
            let first = body.first().map_or(line, |node| node.line);
            let text = &self.spec.sources[span.file].text;
            limbs.push(Limb {
                key: self.lexed(&label).join(SEP),
                line: at.map_or(first, |at| lex::line_col(text, at).0),
                label,
                tab,
                block: id,
                body,
            });
        }
        let mut arms: Vec<String> = limbs
            .iter()
            .map(|limb| {
                let body: Vec<&str> = limb.body.iter().map(|node| node.full.as_str()).collect();
                format!(
                    "{SEP}{{{SEP}{}{SEP};{SEP}{}{SEP}}}",
                    limb.key,
                    body.join(&format!("{SEP};{SEP}"))
                )
            })
            .collect();
        if limbs.iter().any(|limb| limb.tab == 1) {
            arms.sort();
        }
        let clash: Vec<(String, String)> = overlaps(stmt)
            .into_iter()
            .filter(|(_, second)| *second < limbs.len())
            .map(|(first, second)| (limbs[first].key.clone(), limbs[second].key.clone()))
            .collect();
        let order: Vec<String> = clash
            .iter()
            .map(|(first, second)| format!("{SEP}<{SEP}{first}{SEP}{second}"))
            .collect();
        let full = format!("{}{}{}", toks.join(SEP), arms.concat(), order.concat());
        Node {
            sort,
            clash,
            toks,
            full,
            show,
            line,
            span,
            limbs,
        }
    }

    fn slice(&self, span: Span) -> &[Token] {
        let toks = &self.toks[span.file];
        let from = toks.partition_point(|token| token.span.lo < span.lo);
        let to = toks.partition_point(|token| token.span.hi <= span.hi);
        &toks[from..to.max(from)]
    }

    fn labels(&self, stmt: &Stmt) -> Vec<(String, usize, Option<usize>)> {
        let mut out = Vec::new();
        if let Some(Expr {
            kind: ExprKind::Catch(_, arms),
            ..
        }) = lead(stmt)
        {
            for arm in arms {
                let label = match arm.errors.is_empty() {
                    true => "_ =>".to_string(),
                    false => format!("{} =>", arm.errors.join(" | ")),
                };
                out.push((label, 1, Some(arm.span.lo)));
            }
        }
        match stmt {
            Stmt::Let {
                otherwise: Some(_), ..
            } => out.push(("else".to_string(), 0, None)),
            Stmt::If { otherwise, .. } => {
                out.push((String::new(), 0, None));
                out.extend(otherwise.iter().map(|_| ("else".to_string(), 0, None)));
            }
            Stmt::Match { .. } if conditional(stmt) => {
                out.push((String::new(), 0, None));
                out.push(("else".to_string(), 0, None));
            }
            Stmt::Match { arms, .. } => {
                for arm in arms {
                    let (lo, hi) = (
                        arm.pats[0].span().lo,
                        arm.pats[arm.pats.len() - 1].span().hi,
                    );
                    let label = self.text(Span {
                        lo,
                        hi,
                        ..stmt.span()
                    });
                    out.push((format!("{label} =>"), 1, Some(lo)));
                }
            }
            Stmt::For { .. } | Stmt::Atomic { .. } | Stmt::Loop { .. } => {
                out.push((String::new(), 0, None))
            }
            _ => {}
        }
        out
    }
}

impl Work<'_> {
    fn run(&mut self, renames: &Renames) {
        let (old, new) = (self.old, self.new);
        for item in new.items.iter().filter(|item| item.sort == Sort::Fn) {
            match old.find(Sort::Fn, &item.key) {
                Some(was) if was.facts.params != item.facts.params => {
                    let names =
                        |facts: &Facts| facts.params.iter().map(|(name, _)| name.clone()).collect();
                    self.resigned.push(Resign {
                        key: item.key.clone(),
                        owner: item.owner.clone(),
                        name: item.name.clone(),
                        old: names(&was.facts),
                        new: names(&item.facts),
                    })
                }
                Some(_) => {}
                None => carry(item, &mut self.moves.into),
            }
        }
        for item in old.only(new, Sort::Fn) {
            carry(item, &mut self.moves.from);
        }
        for item in &old.items {
            carry(item, &mut self.moves.old);
        }
        let mut seen: Vec<(String, Vec<String>)> = Vec::new();
        for item in new.items.iter().filter(|_| !self.resigned.is_empty()) {
            let was = old
                .find(item.sort, &item.key)
                .and_then(|was| was.body.as_ref());
            if let (Some(before), Some(after)) = (was, &item.body) {
                let mut found = blocks(before, after);
                settle(&mut found, &self.resigned, &item.owner, None, &mut seen);
            }
        }
        for resign in &self.resigned {
            let mine = seen.iter().filter(|(key, _)| *key == resign.key);
            let values: Vec<&Vec<String>> = mine.map(|(_, values)| values).collect();
            let times =
                |wanted: &&&Vec<String>| values.iter().filter(|found| **found == **wanted).count();
            if let Some(most) = values.iter().max_by_key(times) {
                self.usual.insert(resign.key.clone(), (*most).clone());
            }
        }
        let fresh = |model: &Model, other: &Model, item: &Item| {
            let part = model.find(Sort::Part, &item.owner);
            matches!(item.sort, Sort::State | Sort::Fn)
                && part.is_some_and(|part| other.find(Sort::Part, &part.key).is_none())
        };
        for item in &new.items {
            match old.find(item.sort, &item.key) {
                Some(was) => self.changed(was, item),
                None if fresh(new, old, item) => {}
                None => self.lone(new, item, false),
            }
        }
        for item in &old.items {
            if new.find(item.sort, &item.key).is_none() && !fresh(old, new, item) {
                self.lone(old, item, true);
            }
        }
        for (at, top) in new.tops.iter().enumerate() {
            let twin = old.files.iter().position(|name| *name == new.files[at]);
            let was = twin.map_or("", |twin| old.tops[twin].as_str());
            if twin.is_some() && words(was) != words(top) {
                self.edits.push(Edit {
                    class: Class::Description,
                    title: format!("notes at the top of {}", new.files[at]),
                    file: at,
                    line: 1,
                    gone: false,
                    place: format!("{}:1", new.files[at]),
                    says: Vec::new(),
                    rows: prose(was, top),
                    used: Vec::new(),
                    direct: Vec::new(),
                    via: Vec::new(),
                    marks: Vec::new(),
                    seeds: Vec::new(),
                });
            }
        }
        for (name, usual) in self.usual.clone() {
            let sites = self.follow.iter().filter(|(to, _)| *to == name);
            let callers: Vec<String> = unique(sites.clone().map(|(_, from)| from));
            let calls = sites.count();
            let mine = |edit: &&mut Edit| {
                let item = edit.seeds.first().and_then(|key| new.find(Sort::Fn, key));
                let signed = edit
                    .rows
                    .first()
                    .is_some_and(|row| row.text.contains("fn "));
                edit.class == Class::Behaviour
                    && signed
                    && item.is_some_and(|item| item.key == name)
            };
            let each = match usual.is_empty() {
                true => String::new(),
                false => format!("; in each, {}", usual.join(" and ")),
            };
            for edit in self.edits.iter_mut().filter(mine).filter(|_| calls > 0) {
                edit.says.push(format!(
                    "{} updated to match, in {}{each}",
                    count(calls, "call"),
                    list(&callers)
                ));
            }
        }
        for (sort, was, key) in &renames.said {
            let Some(item) = new.find(*sort, key) else {
                continue;
            };
            let mut edit = self.edit(Class::Restructured, new, item, false);
            edit.title = format!("{was} is now called {}", item.name);
            self.edits.push(edit);
        }
        for item in &old.items {
            let Some(now) = new.find(item.sort, &item.key) else {
                continue;
            };
            for (was, name) in &item.locals {
                let mut edit = self.edit(Class::Restructured, new, now, false);
                edit.title = format!("{}: parameter {was} is now called {name}", now.title);
                self.edits.push(edit);
            }
            let part = |model: &Model, item: &Item| {
                let part = model.find(Sort::Part, &item.owner);
                part.map(|part| model.files[part.file].clone())
            };
            let (from, to) = (&old.files[item.file], &new.files[now.file]);
            let follows =
                part(old, item).as_ref() == Some(from) && part(new, now).as_ref() == Some(to);
            if from != to && !follows {
                let mut edit = self.edit(Class::Restructured, new, now, false);
                edit.title = format!("{} moved from {from} to {to}", now.title);
                self.edits.push(edit);
            }
        }
    }

    fn changed(&mut self, was: &Item, item: &Item) {
        let class = match item.sort {
            Sort::Part | Sort::State | Sort::Fn => Class::Behaviour,
            _ => Class::Data,
        };
        let mut edit = self.edit(class, self.new, item, false);
        let mut rows = Vec::new();
        let typed = item.sort == Sort::Type;
        for (key, cmp, show) in item.parts.iter().filter(|_| typed) {
            match was.parts.iter().find(|(found, ..)| found == key) {
                Some((_, old, _)) if old == cmp && item.parts.len() <= 8 => {
                    rows.push(row(' ', 0, show, "", item.line))
                }
                Some((_, old, _)) if old == cmp => {}
                Some((_, _, old)) => {
                    rows.push(row('-', 0, old, "", 0));
                    rows.push(row('+', 0, show, "", item.line));
                }
                None => rows.push(row('+', 0, show, "", item.line)),
            }
        }
        for (key, _, show) in was.parts.iter().filter(|_| typed) {
            if !item.parts.iter().any(|(found, ..)| found == key) {
                rows.push(row('-', 0, show, "", 0));
            }
        }
        if was.sig != item.sig {
            if item.sort != Sort::Type || rows.iter().all(|row| row.mark == ' ') {
                rows = vec![
                    row('-', 0, &was.head, "", 0),
                    row('+', 0, &item.head, "", item.line),
                ];
            }
            edit.rows = rows;
            edit.says = facts(&was.facts, &item.facts);
            edit.marks.push((item.file, item.line, '~'));
        }
        match (&was.body, &item.body) {
            (Some(before), Some(after)) => {
                let mut found = blocks(before, after);
                let mut sites = Vec::new();
                let usual = Some(&self.usual);
                settle(&mut found, &self.resigned, &item.owner, usual, &mut sites);
                let sites = sites.into_iter().map(|(name, _)| name);
                self.follow
                    .extend(sites.into_iter().map(|name| (name, item.title.clone())));
                rows_of(&found, 0, &self.moves, &mut edit.rows);
                says(&found, &mut edit.says);
                let place = Place {
                    owner: &item.home,
                    name: &item.name,
                    file: item.file,
                    anchor: item.span,
                };
                trace(
                    &found,
                    &place,
                    0,
                    item.shift,
                    &self.moves,
                    &mut edit.marks,
                    &mut self.ghosts,
                );
            }
            (None, Some(after)) => {
                edit.says.push(format!(
                    "is now spelled out in {}; before, only its comment said what it does",
                    count(steps(after), "step")
                ));
                for node in after {
                    whole(node, '+', 0, &HashSet::new(), "", &mut edit.rows);
                }
                lines_of(after, item.file, &mut edit.marks);
            }
            (Some(before), None) => edit.says.push(format!(
                "is now a fact: its body ({}) is no longer spelled out",
                count(steps(before), "step")
            )),
            (None, None) => {}
        }
        if !edit.rows.is_empty() || !edit.says.is_empty() {
            (edit.seeds, edit.used) = self.seeds(item);
            self.edits.push(edit);
        }
        if words(&was.about) != words(&item.about) {
            let class = if item.bare {
                Class::Description
            } else {
                Class::Docs
            };
            let mut edit = self.edit(class, self.new, item, false);
            edit.rows = prose(&was.about, &item.about);
            edit.says = match class {
                Class::Docs => vec!["comment changed".to_string()],
                _ => Vec::new(),
            };
            (edit.seeds, edit.used) = self.seeds(item);
            self.edits.push(edit);
        }
        let mut notes = Vec::new();
        if words(&was.inner) != words(&item.inner) {
            notes.push("comments inside changed".to_string());
        }
        if was.refs != item.refs {
            let shown = |refs: &[String]| match refs.is_empty() {
                true => "none".to_string(),
                false => refs.join(", "),
            };
            notes.push(format!(
                "code reference was {}, is {}",
                shown(&was.refs),
                shown(&item.refs)
            ));
        }
        if !notes.is_empty() {
            let mut edit = self.edit(Class::Docs, self.new, item, false);
            edit.rows = prose(&was.inner, &item.inner);
            edit.says = notes;
            self.edits.push(edit);
        }
    }

    fn edit(&self, class: Class, model: &Model, item: &Item, gone: bool) -> Edit {
        Edit {
            class,
            title: item.title.clone(),
            file: item.file,
            line: item.line,
            gone,
            place: match gone {
                true => format!("was {}", model.place(item)),
                false => model.place(item),
            },
            says: Vec::new(),
            rows: Vec::new(),
            used: Vec::new(),
            direct: Vec::new(),
            via: Vec::new(),
            marks: Vec::new(),
            seeds: Vec::new(),
        }
    }

    fn seeds(&self, item: &Item) -> (Vec<String>, Vec<String>) {
        let new = self.new;
        let fns = || new.items.iter().filter(|found| found.sort == Sort::Fn);
        let keys = |found: Vec<&Item>| found.iter().map(|item| item.key.clone()).collect();
        let titles = |found: &[&Item]| found.iter().map(|item| item.title.clone()).collect();
        match item.sort {
            Sort::Fn => (vec![item.key.clone()], Vec::new()),
            Sort::Part => (
                keys(fns().filter(|found| found.owner == item.key).collect()),
                Vec::new(),
            ),
            Sort::State => {
                let users: Vec<&Item> = fns()
                    .filter(|found| found.owner == item.owner && found.words.contains(&item.name))
                    .collect();
                (keys(users.clone()), titles(&users))
            }
            Sort::Type | Sort::Error | Sort::Const => {
                let mut names = vec![item.name.clone()];
                let mut at = 0;
                while at < names.len() {
                    let holds = |found: &&Item| {
                        found.sort == Sort::Type
                            && found.words.contains(&names[at])
                            && !names.contains(&found.name)
                    };
                    let wider: Vec<String> = new
                        .items
                        .iter()
                        .filter(holds)
                        .map(|found| found.name.clone())
                        .collect();
                    names.extend(wider);
                    at += 1;
                }
                let direct: Vec<&Item> = fns()
                    .filter(|found| found.words.contains(&item.name))
                    .collect();
                let users: Vec<&Item> = fns()
                    .filter(|found| names.iter().any(|name| found.words.contains(name)))
                    .collect();
                (keys(users), titles(&direct))
            }
        }
    }

    fn lone(&mut self, model: &Model, item: &Item, gone: bool) {
        let class = match item.sort {
            Sort::Part | Sort::State | Sort::Fn => Class::Behaviour,
            _ => Class::Data,
        };
        let mark = if gone { '-' } else { '+' };
        let line = if gone { 0 } else { item.line };
        let mut edit = self.edit(class, model, item, gone);
        edit.rows.push(row(mark, 0, &item.head, "", line));
        let inside = |found: &&Item| {
            item.sort == Sort::Part
                && found.owner == item.key
                && matches!(found.sort, Sort::State | Sort::Fn)
        };
        let none = HashSet::new();
        for found in model.items.iter().filter(inside) {
            let line = if gone { 0 } else { found.line };
            edit.rows.push(row(mark, 1, &found.head, "", line));
            for node in found.body.iter().flatten() {
                whole(node, mark, 2, &none, "", &mut edit.rows);
            }
        }
        for node in item.body.iter().flatten() {
            let more = if node.limbs.is_empty() { "" } else { " ..." };
            match !gone && self.moves.old.contains_key(&node.full) {
                true => edit
                    .rows
                    .push(row(' ', 1, &format!("{}{more}", node.show), "", node.line)),
                false => whole(node, mark, 1, &none, "", &mut edit.rows),
            }
        }
        let what = match (item.sort, item.facts.entry, &item.body) {
            (Sort::Fn, true, Some(body)) => format!("flow, {}", count(steps(body), "step")),
            (Sort::Fn, _, Some(body)) => format!("fn, {}", count(steps(body), "step")),
            (Sort::Fn, ..) => "fact".to_string(),
            (Sort::Part, ..) => item.facts.kind.to_string(),
            (Sort::State, ..) => "state".to_string(),
            (Sort::Type, ..) => "type".to_string(),
            (Sort::Error, ..) => "error".to_string(),
            (Sort::Const, ..) => "constant".to_string(),
        };
        edit.says.push(match gone {
            true => format!("removed {what}"),
            false => format!("new {what}"),
        });
        if !gone {
            let mine = |found: &&Item| {
                found.key == item.key && found.sort == item.sort
                    || item.sort == Sort::Part && found.owner == item.key
            };
            for found in model.items.iter().filter(mine) {
                let body = found.body.as_deref().unwrap_or(&[]);
                let known: HashSet<&str> = self.moves.old.keys().map(String::as_str).collect();
                edit.marks.push((found.file, found.line, '+'));
                for node in body {
                    added(node, found.file, '+', &known, &mut edit.marks);
                }
                let moved: Vec<&Node> = body
                    .iter()
                    .filter(|node| known.contains(node.full.as_str()))
                    .collect();
                let size: usize = moved
                    .iter()
                    .map(|node| steps(std::slice::from_ref(*node)))
                    .sum();
                if let (Some(first), true) = (moved.first(), size >= 3) {
                    edit.says.push(format!(
                        "{size} of its steps were in {}",
                        self.moves.old[&first.full]
                    ));
                }
            }
            (edit.seeds, edit.used) = self.seeds(item);
        }
        self.edits.push(edit);
    }
}

fn plain<'a>(mark: Mark, node: &'a Node) -> D<'a> {
    D {
        mark,
        node,
        was: None,
        kept: Vec::new(),
        limbs: Vec::new(),
        swapped: Vec::new(),
        moved: false,
    }
}

fn reach(model: &Model, seeds: &[String]) -> (Vec<String>, Vec<String>) {
    let calls = |key: &str| {
        let found = model.find(Sort::Fn, key);
        found.map_or(&[][..], |item| item.calls.as_slice())
    };
    let walk = |from: &str, stop: &dyn Fn(&str) -> bool| {
        let mut seen = vec![from.to_string()];
        let mut at = 0;
        while at < seen.len() {
            let here = seen[at].clone();
            at += 1;
            if here != from && stop(&here) {
                continue;
            }
            for next in calls(&here) {
                if !seen.contains(next) {
                    seen.push(next.clone());
                }
            }
        }
        seen.iter()
            .any(|key| seeds.contains(key) && (key == from || !stop(key)))
    };
    let reached: Vec<&String> = model
        .flows
        .iter()
        .filter(|flow| walk(flow, &|_| false))
        .collect();
    let inner = |key: &str| reached.iter().any(|flow| *flow == key);
    let (direct, via): (Vec<&String>, Vec<&String>) =
        reached.iter().partition(|flow| walk(flow, &inner));
    let owned = |list: Vec<&String>| list.into_iter().cloned().collect();
    (owned(direct), owned(via))
}

fn unique<'a>(names: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names {
        if !out.contains(name) {
            out.push(name.clone());
        }
    }
    out
}

fn base(source: &Source) -> String {
    let name = source.path.file_name();
    name.map_or(String::new(), |name| name.to_string_lossy().to_string())
}

fn stats(report: &Report) -> (usize, usize, usize) {
    let differs = |lines: &&Vec<(char, String)>| lines.iter().any(|(op, _)| *op != ' ');
    let count = |want: char| {
        let all = report.lines.iter().flatten();
        all.filter(|(op, _)| *op == want).count()
    };
    (
        report.lines.iter().filter(differs).count(),
        count('+'),
        count('-'),
    )
}

fn summary(report: &Report) -> Vec<String> {
    let mut parts = Vec::new();
    for (class, one, many) in [
        (Class::Behaviour, "behaviour change", "behaviour changes"),
        (Class::Data, "data change", "data changes"),
        (
            Class::Description,
            "description changed",
            "descriptions changed",
        ),
        (Class::Restructured, "rename or move", "renames or moves"),
        (
            Class::Docs,
            "comment or reference changed",
            "comments or references changed",
        ),
    ] {
        let found = report
            .edits
            .iter()
            .filter(|edit| edit.class == class)
            .count();
        if found > 0 {
            parts.push(format!("{found} {}", if found == 1 { one } else { many }));
        }
    }
    let touched = touched(report);
    let direct: Vec<String> = unique(report.edits.iter().flat_map(|edit| &edit.direct));
    let via: Vec<String> = unique(report.edits.iter().flat_map(|edit| &edit.via))
        .into_iter()
        .filter(|flow| !direct.contains(flow))
        .collect();
    let flows = match touched.len() {
        0 => format!(
            "No flow behaves differently, out of {}.",
            report.flows.len()
        ),
        found => format!(
            "Reaches {found} of {} flows: {}.",
            report.flows.len(),
            reached(&direct, &via)
        ),
    };
    vec![format!("{}.", parts.join(", ")), flows]
}

fn list(names: &[String]) -> String {
    match names.len() {
        0..=6 => names.join(", "),
        found => format!("{} and {} more", names[..6].join(", "), found - 6),
    }
}

fn reached(direct: &[String], via: &[String]) -> String {
    let through = if direct.len() == 1 { "it" } else { "them" };
    match via.is_empty() {
        true => list(direct),
        false => format!("{}, and through {through} {}", list(direct), list(via)),
    }
}

fn plant(block: &mut Block, next: &mut usize, ghosts: &[&Ghost]) {
    let id = *next;
    *next += 1;
    for stmt in block.iter_mut() {
        for kid in kids_mut(stmt) {
            plant(kid, next, ghosts);
        }
    }
    let mut here: Vec<&&Ghost> = ghosts.iter().filter(|ghost| ghost.block == id).collect();
    here.sort_by_key(|ghost| ghost.index);
    for ghost in here.iter().rev() {
        let note = Stmt::Note {
            text: format!("{GONE}{}", ghost.text),
            holes: Vec::new(),
            span: ghost.span,
        };
        block.insert(ghost.index.min(block.len()), note);
    }
}

fn lcs<T>(a: &[T], b: &[T], same: &dyn Fn(&T, &T) -> bool) -> Vec<(usize, usize)> {
    let head = a.iter().zip(b).take_while(|(x, y)| same(x, y)).count();
    let (rest_a, rest_b) = (&a[head..], &b[head..]);
    let ends = rest_a.iter().rev().zip(rest_b.iter().rev());
    let tail = ends.take_while(|(x, y)| same(x, y)).count();
    let (mid_a, mid_b) = (
        &rest_a[..rest_a.len() - tail],
        &rest_b[..rest_b.len() - tail],
    );
    let (n, m) = (mid_a.len(), mid_b.len());
    let mut table = vec![0u32; (n + 1) * (m + 1)];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i * (m + 1) + j] = match same(&mid_a[i], &mid_b[j]) {
                true => table[(i + 1) * (m + 1) + j + 1] + 1,
                false => table[(i + 1) * (m + 1) + j].max(table[i * (m + 1) + j + 1]),
            };
        }
    }
    let mut pairs: Vec<(usize, usize)> = (0..head).map(|at| (at, at)).collect();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if same(&mid_a[i], &mid_b[j]) {
            pairs.push((head + i, head + j));
            (i, j) = (i + 1, j + 1);
        } else if table[(i + 1) * (m + 1) + j] >= table[i * (m + 1) + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs.extend((0..tail).map(|at| (a.len() - tail + at, b.len() - tail + at)));
    pairs
}

fn top(text: &str) -> String {
    let lines = text.lines().skip_while(|line| line.trim().is_empty());
    let notes = lines.map_while(|line| line.trim().strip_prefix("//"));
    notes.map(str::trim).collect::<Vec<_>>().join(" ")
}

fn comment(text: &str, line: usize) -> String {
    let above = page::about(text, line);
    let beside = text.lines().nth(line.saturating_sub(1)).and_then(trailing);
    let both = [above.as_str(), beside.unwrap_or("")];
    both.iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
}

fn holes(tok: &str) -> impl Iterator<Item = &str> {
    let quoted = tok.starts_with('"');
    let inside = tok.split('{').skip(1).filter(move |_| quoted);
    inside
        .filter_map(|rest| rest.split('}').next())
        .flat_map(|path| path.split('.'))
}

fn receiver(toks: &[Token], dot: usize) -> Option<&str> {
    let mut at = dot.checked_sub(1)?;
    if matches!(toks[at].tok, Tok::Sym("]")) {
        let mut depth = 0;
        loop {
            match toks[at].tok {
                Tok::Sym("]") => depth += 1,
                Tok::Sym("[") => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                break;
            }
            at = at.checked_sub(1)?;
        }
        at = at.checked_sub(1)?;
    }
    match &toks[at].tok {
        Tok::Upper(name) => Some(name),
        _ => None,
    }
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collect<'a>(nodes: &'a [Node], out: &mut Vec<&'a str>) {
    for node in nodes {
        out.extend(node.toks.iter().map(String::as_str));
        out.extend(node.toks.iter().flat_map(|tok| holes(tok)));
        for limb in &node.limbs {
            out.extend(limb.key.split(SEP));
            collect(&limb.body, out);
        }
    }
}

fn trailing(line: &str) -> Option<&str> {
    let mut quoted = false;
    let mut chars = line.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' if quoted => {
                chars.next();
            }
            '"' => quoted = !quoted,
            '/' if !quoted && line[at..].starts_with("//") => return Some(line[at + 2..].trim()),
            _ => {}
        }
    }
    None
}

fn lead(stmt: &Stmt) -> Option<&Expr> {
    match stmt {
        Stmt::Let { value, .. } | Stmt::Assign { value, .. } => Some(value),
        Stmt::Return { value, .. } => value.as_ref(),
        Stmt::Spawn(expr) | Stmt::Expr(expr) => Some(expr),
        _ => None,
    }
}

fn overlaps(stmt: &Stmt) -> Vec<(usize, usize)> {
    let pairs = |count: usize, clash: &dyn Fn(usize, usize) -> bool| -> Vec<(usize, usize)> {
        let all =
            (0..count).flat_map(|first| (first + 1..count).map(move |second| (first, second)));
        all.filter(|(first, second)| clash(*first, *second))
            .collect()
    };
    match (lead(stmt), stmt) {
        (
            Some(Expr {
                kind: ExprKind::Catch(_, arms),
                ..
            }),
            _,
        ) => pairs(arms.len(), &|a, b| {
            let (first, second) = (&arms[a].errors, &arms[b].errors);
            first.is_empty() || second.is_empty() || first.iter().any(|name| second.contains(name))
        }),
        (_, Stmt::Match { arms, .. }) if !conditional(stmt) => pairs(arms.len(), &|a, b| {
            let (first, second) = (&arms[a].pats, &arms[b].pats);
            first
                .iter()
                .any(|one| second.iter().any(|other| unify(one, other)))
        }),
        _ => Vec::new(),
    }
}

fn unify(a: &Pat, b: &Pat) -> bool {
    let all = |one: &[Pat], other: &[Pat]| {
        one.len() != other.len() || one.iter().zip(other).all(|(x, y)| unify(x, y))
    };
    match (a, b) {
        (Pat::Wild(_) | Pat::Bind(..), _) | (_, Pat::Wild(_) | Pat::Bind(..)) => true,
        (Pat::Ctor(one, subs, _), Pat::Ctor(other, more, _)) => one == other && all(subs, more),
        (Pat::Tuple(subs, _), Pat::Tuple(more, _)) => all(subs, more),
        (Pat::Bool(one, _), Pat::Bool(other, _)) => one == other,
        _ => true,
    }
}

fn conditional(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Match { arms, span, .. } => {
            matches!(arms.get(1).and_then(|arm| arm.pats.first()), Some(Pat::Wild(wild)) if wild == span)
        }
        _ => false,
    }
}

fn kids(stmt: &Stmt) -> Vec<&Block> {
    let mut out: Vec<&Block> = Vec::new();
    if let Some(Expr {
        kind: ExprKind::Catch(_, arms),
        ..
    }) = lead(stmt)
    {
        out.extend(arms.iter().map(|arm| &arm.body));
    }
    match stmt {
        Stmt::Let {
            otherwise: Some(block),
            ..
        } => out.push(block),
        Stmt::If {
            then, otherwise, ..
        } => {
            out.push(then);
            out.extend(otherwise.iter());
        }
        Stmt::Match { arms, .. } => out.extend(arms.iter().map(|arm| &arm.body)),
        Stmt::For { body, .. } | Stmt::Atomic { body, .. } | Stmt::Loop { body, .. } => {
            out.push(body)
        }
        _ => {}
    }
    out
}

fn carry(item: &Item, homes: &mut HashMap<String, String>) {
    let mut todo: Vec<&Node> = item.body.iter().flatten().collect();
    while let Some(node) = todo.pop() {
        homes.entry(node.full.clone()).or_insert(item.title.clone());
        todo.extend(node.limbs.iter().flat_map(|limb| &limb.body));
    }
}

fn words(text: &str) -> Vec<&str> {
    text.split_whitespace().collect()
}

fn prose(before: &str, after: &str) -> Vec<Row> {
    let (old, new) = (sentences(before), sentences(after));
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    let pairs = lcs(&old, &new, &|a, b| a == b);
    for (x, y) in pairs.into_iter().chain([(old.len(), new.len())]) {
        for (mark, sentence) in old[i..x]
            .iter()
            .map(|s| ('-', s))
            .chain(new[j..y].iter().map(|s| ('+', s)))
        {
            let mut line = String::new();
            for word in sentence.split(' ') {
                if line.len() + word.len() > 76 {
                    out.push(row(mark, 0, line.trim_end(), "", 0));
                    line.clear();
                }
                line += word;
                line.push(' ');
            }
            out.push(row(mark, 0, line.trim_end(), "", 0));
        }
        (i, j) = (x + 1, y + 1);
    }
    out
}

fn count(found: usize, what: &str) -> String {
    format!("{found} {what}{}", if found == 1 { "" } else { "s" })
}

fn row(mark: char, depth: usize, text: &str, note: &'static str, line: usize) -> Row {
    Row {
        mark,
        depth,
        text: text.to_string(),
        note,
        line,
        other: None,
    }
}

fn facts(was: &Facts, now: &Facts) -> Vec<String> {
    let mut out = Vec::new();
    let mut say = |text: String| out.push(text);
    match (was.entry, now.entry) {
        (false, true) => say("is now an entry: other components can call it".to_string()),
        (true, false) => say("is no longer an entry: other components cannot call it".to_string()),
        _ => {}
    }
    match (was.open, now.open) {
        (false, true) => say("is now open: it no longer runs the guard".to_string()),
        (true, false) => say("is no longer open: it now runs the guard first".to_string()),
        _ => {}
    }
    match (was.every.as_str(), now.every.as_str()) {
        (old, new) if old == new => {}
        ("", new) => say(format!("now runs on a timer, every {new}")),
        (old, "") => say(format!("no longer runs on a timer (was every {old})")),
        (old, new) => say(format!("now runs every {new} (was every {old})")),
    }
    let extra = |a: &[String], b: &[String]| {
        let lone: Vec<String> = a.iter().filter(|name| !b.contains(name)).cloned().collect();
        lone.join(", ")
    };
    let (came, went) = (
        extra(&now.errors, &was.errors),
        extra(&was.errors, &now.errors),
    );
    if !came.is_empty() {
        say(format!("can now fail with {came}"));
    }
    if !went.is_empty() {
        say(format!("can no longer fail with {went}"));
    }
    if was.kind != now.kind {
        say(format!("is now a {} (was a {})", now.kind, was.kind));
    }
    match (was.per.as_str(), now.per.as_str()) {
        (old, new) if old == new => {}
        ("", new) => say(format!("is now one per {new}")),
        (old, "") => say(format!("is no longer one per {old}: there is a single one")),
        (old, new) => say(format!("is now one per {new} (was per {old})")),
    }
    match (was.guard.as_str(), now.guard.as_str()) {
        (old, new) if old == new => {}
        ("", new) => say(format!(
            "every entry now runs {new} first, unless it is open"
        )),
        (old, "") => say(format!("entries no longer run {old} first")),
        (old, new) => say(format!("every entry now runs {new} first (was {old})")),
    }
    match (was.saved, now.saved) {
        (false, true) => say("now survives a restart".to_string()),
        (true, false) => say("is now lost on a restart".to_string()),
        _ => {}
    }
    out
}

fn blocks<'a>(old: &'a [Node], new: &'a [Node]) -> Vec<D<'a>> {
    let mut out = Vec::new();
    for (olds, news, pair) in split(old, new, &|was, now| was.full == now.full) {
        let loose = |was: &Node, now: &Node| was.sort == now.sort && was.toks == now.toks;
        for (olds, news, pair) in split(olds, news, &loose) {
            out.extend(gap(olds, news));
            out.extend(pair.map(|(was, now)| deep(was, now, Mark::Deep)));
        }
        out.extend(pair.map(|(_, now)| plain(Mark::Same, now)));
    }
    for at in 0..out.len() {
        let lone = |d: &D, mark: Mark| d.mark == mark && d.kept.is_empty();
        let twin = (0..out.len()).find(|other| {
            lone(&out[at], Mark::Del)
                && lone(&out[*other], Mark::Add)
                && !out[*other].moved
                && out[at].node.full == out[*other].node.full
        });
        if let Some(twin) = twin {
            (out[at].moved, out[twin].moved) = (true, true);
        }
    }
    out
}

fn settle(
    list: &mut [D],
    resigned: &[Resign],
    home: &str,
    usual: Option<&HashMap<String, Vec<String>>>,
    out: &mut Vec<(String, Vec<String>)>,
) {
    for found in list.iter_mut() {
        for limb in &mut found.limbs {
            settle(&mut limb.body, resigned, home, usual, out);
        }
        let Some(was) = found.was.filter(|_| found.mark == Mark::Edit) else {
            continue;
        };
        let fits = |resign: &Resign| {
            let values = updated(&was.toks, &found.node.toks, resign, home)?;
            let wanted = usual.map_or(true, |usual| usual.get(&resign.key) == Some(&values));
            wanted.then_some((resign.key.clone(), values))
        };
        let Some(site) = resigned.iter().find_map(fits) else {
            continue;
        };
        out.push(site);
        if usual.is_some() {
            let inside = found
                .limbs
                .iter()
                .any(|limb| limb.mark != Mark::Same || dirty(&limb.body));
            found.mark = if inside { Mark::Deep } else { Mark::Same };
        }
    }
}

fn updated(was: &[String], now: &[String], resign: &Resign, home: &str) -> Option<Vec<String>> {
    let (rest, before) = calls(was, resign, home);
    let (other, after) = calls(now, resign, home);
    if rest != other || before.is_empty() || before.len() != after.len() {
        return None;
    }
    let mut values = Vec::new();
    for (old, new) in before.iter().zip(&after) {
        if old.len() != resign.old.len() || new.len() != resign.new.len() {
            return None;
        }
        for (at, name) in resign.new.iter().enumerate() {
            match resign.old.iter().position(|found| found == name) {
                Some(place) if old[place] != new[at] => return None,
                Some(_) => {}
                None => values.push(format!("{name} is `{}`", new[at].concat())),
            }
        }
    }
    Some(values)
}

fn calls(toks: &[String], resign: &Resign, home: &str) -> (Vec<String>, Vec<Vec<Vec<String>>>) {
    let (mut rest, mut found) = (Vec::new(), Vec::new());
    let on = |at: usize| {
        let mut at = at
            .checked_sub(1)
            .filter(|dot| toks[*dot] == ".")?
            .checked_sub(1)?;
        let mut depth = 0;
        while toks[at] == "]" || depth > 0 {
            depth += match toks[at].as_str() {
                "]" => 1,
                "[" => -1,
                _ => 0,
            };
            at = at.checked_sub(1)?;
        }
        Some(toks[at].as_str())
    };
    let mine = |at: usize| match (at > 0 && toks[at - 1] == ".", on(at)) {
        (true, receiver) => receiver == Some(resign.owner.as_str()),
        (false, _) => resign.owner == home || resign.owner.is_empty(),
    };
    let mut at = 0;
    while at < toks.len() {
        rest.push(toks[at].clone());
        let called = toks[at] == resign.name && toks.get(at + 1).is_some_and(|tok| tok == "(");
        let opens = called && mine(at);
        at += 1;
        if !opens {
            continue;
        }
        let (mut args, mut depth) = (vec![Vec::new()], 1);
        at += 1;
        while at < toks.len() && depth > 0 {
            let tok = &toks[at];
            at += 1;
            match tok.as_str() {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                _ => {}
            }
            match (depth, tok.as_str()) {
                (0, _) => {}
                (1, ",") => args.push(Vec::new()),
                _ => args
                    .iter_mut()
                    .last()
                    .into_iter()
                    .for_each(|arg| arg.push(tok.clone())),
            }
        }
        args.retain(|arg| !arg.is_empty());
        found.push(args);
    }
    (rest, found)
}

fn rows_of(list: &[D], depth: usize, moves: &Moves, out: &mut Vec<Row>) {
    let carried = carried(list, moves);
    let twin = |at: usize, mark: Mark| {
        (0..list.len()).find(|other| {
            list[at].moved
                && list[*other].moved
                && list[*other].mark == mark
                && list[*other].node.full == list[at].node.full
        })
    };
    let between = |at: usize| {
        (0..list.len()).any(|from| {
            let to = twin(from, Mark::Add).filter(|_| list[from].mark == Mark::Del);
            to.is_some_and(|to| from.min(to) < at && at < from.max(to) && from.abs_diff(to) <= 4)
        })
    };
    let mut at = 0;
    while at < list.len() {
        let found = &list[at];
        if let Some((end, text)) = carried
            .iter()
            .find(|(start, ..)| *start == at)
            .map(|(_, end, text)| (*end, text))
        {
            let mark = if found.mark == Mark::Del { '-' } else { '+' };
            out.push(row(
                mark,
                depth,
                text,
                "",
                if mark == '-' { 0 } else { found.node.line },
            ));
            at = end;
            continue;
        }
        at += 1;
        let kept: HashSet<&str> = found.kept.iter().map(|node| node.full.as_str()).collect();
        match found.mark {
            Mark::Same if between(at - 1) => {
                let more = if found.node.limbs.is_empty() {
                    ""
                } else {
                    " ..."
                };
                out.push(row(
                    ' ',
                    depth,
                    &format!("{}{more}", found.node.show),
                    "",
                    found.node.line,
                ));
            }
            Mark::Same => {}
            Mark::Add | Mark::Del => {
                let (mark, note) = match (found.mark, found.moved) {
                    (Mark::Add, true) => ('+', "moved to here"),
                    (Mark::Add, false) => ('+', ""),
                    (_, true) => ('-', "moved from here"),
                    (_, false) => ('-', ""),
                };
                let from = out.len();
                whole(found.node, mark, depth, &kept, note, out);
                for row in &mut out[from..] {
                    if let Some(other) = &mut row.other {
                        other.0 = depth;
                    }
                }
            }
            Mark::Edit | Mark::Deep => {
                let mut inner = Vec::new();
                for limb in &found.limbs {
                    limb_rows(limb, depth, moves, &mut inner);
                }
                match found.was.filter(|_| found.mark == Mark::Edit) {
                    Some(was) => {
                        out.push(row('-', depth, &was.show, "", 0));
                        out.push(row('+', depth, &found.node.show, "", found.node.line));
                    }
                    None if inner.is_empty() && found.swapped.is_empty() => continue,
                    None => out.push(row(' ', depth, &found.node.show, "", found.node.line)),
                }
                out.extend(inner);
                for (first, second) in &found.swapped {
                    out.push(row('-', depth + 1, &format!("{} ...", second.label), "", 0));
                    out.push(row('-', depth + 1, &format!("{} ...", first.label), "", 0));
                    out.push(row(
                        '+',
                        depth + 1,
                        &format!("{} ...", first.label),
                        "",
                        first.line,
                    ));
                    out.push(row(
                        '+',
                        depth + 1,
                        &format!("{} ...", second.label),
                        "",
                        second.line,
                    ));
                }
            }
        }
    }
}

fn says(list: &[D], out: &mut Vec<String>) {
    for found in list {
        for (first, second) in &found.swapped {
            out.push(format!(
                "`{}` is now tried before `{}`, and a value can fit both",
                first.label.trim_end_matches(" =>"),
                second.label.trim_end_matches(" =>")
            ));
        }
        let head = &found.node.show;
        let first = found.kept.first().map(|node| short(&node.show));
        let more = match found.kept.len() {
            0 | 1 => String::new(),
            many => format!(" and {} more", count(many - 1, "step")),
        };
        let gate = matches!(found.node.sort, "if" | "match");
        match (found.mark, first) {
            (Mark::Add, Some(first)) if gate => {
                out.push(format!("`{first}`{more} now depends on `{}`", short(head)))
            }
            (Mark::Add, Some(first)) => {
                out.push(format!("`{first}`{more} is now inside `{}`", short(head)))
            }
            (Mark::Del, Some(first)) if gate => out.push(format!(
                "`{first}`{more} no longer depends on `{}`",
                short(head)
            )),
            (Mark::Del, Some(first)) => out.push(format!(
                "`{first}`{more} is no longer inside `{}`",
                short(head)
            )),
            _ => {}
        }
        if let (Mark::Edit, Some(was)) = (found.mark, found.was) {
            let (old, new) = (&was.toks, &found.node.toks);
            let spawned = |a: &[String], b: &[String]| {
                a.first().is_some_and(|tok| tok == "spawn") && a[1..] == *b
            };
            if spawned(new, old) {
                out.push(format!("`{}` is no longer waited for", short(&was.show)));
            } else if spawned(old, new) {
                out.push(format!("`{}` is now waited for", short(head)));
            }
        }
        for limb in &found.limbs {
            says(&limb.body, out);
        }
    }
}

fn trace(
    list: &[D],
    place: &Place,
    block: usize,
    shift: usize,
    moves: &Moves,
    marks: &mut Vec<(usize, usize, char)>,
    ghosts: &mut Vec<Ghost>,
) {
    let mut index = shift;
    let carried = carried(list, moves);
    for (at, found) in list.iter().enumerate() {
        let later = list[at + 1..].iter().find(|next| next.mark != Mark::Del);
        let earlier = list[..at].iter().rev().find(|next| next.mark != Mark::Del);
        let near = later
            .or(earlier)
            .map_or(place.anchor, |next| next.node.span);
        let span = found.kept.first().map_or(near, |kept| kept.span);
        let beside = found
            .kept
            .first()
            .copied()
            .or(later.or(earlier).map(|next| next.node));
        if let (Mark::Del, Some(node)) = (found.mark, beside) {
            marks.push((place.file, node.line, 'g'));
        }
        let ghost = |text: String| Ghost {
            owner: place.owner.to_string(),
            name: place.name.to_string(),
            block,
            index,
            text,
            span,
        };
        let more = |node: &Node| if node.limbs.is_empty() { "" } else { " ..." };
        let run = carried
            .iter()
            .find(|(start, end, _)| (*start..*end).contains(&at));
        match found.mark {
            _ if run.is_some_and(|(start, ..)| *start != at) => {}
            Mark::Del if run.is_some() => ghosts.push(ghost(
                run.map_or(String::new(), |(_, _, text)| text.clone()),
            )),
            _ if run.is_some() => {}
            Mark::Same => {}
            Mark::Add => {
                let kept: HashSet<&str> =
                    found.kept.iter().map(|node| node.full.as_str()).collect();
                let mark = if found.moved { '~' } else { '+' };
                added(found.node, place.file, mark, &kept, marks);
            }
            Mark::Del if found.moved => {}
            Mark::Del => ghosts.push(ghost(format!("{}{}", found.node.show, more(found.node)))),
            Mark::Edit | Mark::Deep => {
                if found.mark == Mark::Edit || !found.swapped.is_empty() {
                    marks.push((place.file, found.node.line, '~'));
                }
                for limb in &found.limbs {
                    match limb.mark {
                        Mark::Add => lines_of(&limb.limb.body, place.file, marks),
                        Mark::Del => ghosts.push(ghost(format!(
                            "{}: {} ...",
                            short(&found.node.show),
                            limb.limb.label
                        ))),
                        Mark::Edit => {
                            let first = found
                                .node
                                .limbs
                                .first()
                                .map_or(found.node.line, |limb| limb.line);
                            marks.extend(
                                [found.node.line, first].map(|line| (place.file, line, 'f')),
                            );
                        }
                        _ => {}
                    }
                    let inner = Place {
                        anchor: found.node.span,
                        ..*place
                    };
                    trace(&limb.body, &inner, limb.limb.block, 0, moves, marks, ghosts);
                }
            }
        }
        index += match found.mark {
            Mark::Del => found.kept.len(),
            _ => 1,
        };
    }
}

fn steps(nodes: &[Node]) -> usize {
    let inner = |node: &Node| {
        node.limbs
            .iter()
            .map(|limb| steps(&limb.body))
            .sum::<usize>()
    };
    nodes.iter().map(|node| 1 + inner(node)).sum()
}

fn whole(
    node: &Node,
    mark: char,
    depth: usize,
    kept: &HashSet<&str>,
    note: &'static str,
    out: &mut Vec<Row>,
) {
    let line = if mark == '-' { 0 } else { node.line };
    if kept.contains(node.full.as_str()) {
        let more = if node.limbs.is_empty() { "" } else { " ..." };
        let note = if mark == '-' {
            "still happens"
        } else {
            "as before"
        };
        let shown = format!("{}{more}", node.show);
        out.push(Row {
            other: Some((0, shown.clone())),
            ..row(' ', depth, &shown, note, line)
        });
        return;
    }
    out.push(row(mark, depth, &node.show, note, line));
    for limb in &node.limbs {
        let (at, inner) = indents(limb, depth);
        let mut body = Vec::new();
        for kid in &limb.body {
            whole(kid, mark, inner, kept, "", &mut body);
        }
        join(
            limb,
            mark,
            at,
            if mark == '-' { 0 } else { limb.line },
            body,
            out,
        );
    }
}

fn lines_of(nodes: &[Node], file: usize, marks: &mut Vec<(usize, usize, char)>) {
    for node in nodes {
        added(node, file, '+', &HashSet::new(), marks);
    }
}

fn added(
    node: &Node,
    file: usize,
    mark: char,
    kept: &HashSet<&str>,
    marks: &mut Vec<(usize, usize, char)>,
) {
    if kept.contains(node.full.as_str()) {
        return;
    }
    marks.push((file, node.line, mark));
    for limb in &node.limbs {
        for kid in &limb.body {
            added(kid, file, mark, kept, marks);
        }
    }
}

fn kids_mut(stmt: &mut Stmt) -> Vec<&mut Block> {
    let mut out: Vec<&mut Block> = Vec::new();
    match stmt {
        Stmt::Let {
            value, otherwise, ..
        } => {
            out.extend(arms_mut(Some(value)));
            out.extend(otherwise.iter_mut());
        }
        Stmt::Assign { value, .. } => out.extend(arms_mut(Some(value))),
        Stmt::Return { value, .. } => out.extend(arms_mut(value.as_mut())),
        Stmt::Spawn(expr) | Stmt::Expr(expr) => out.extend(arms_mut(Some(expr))),
        Stmt::If {
            then, otherwise, ..
        } => {
            out.push(then);
            out.extend(otherwise.iter_mut());
        }
        Stmt::Match { arms, .. } => out.extend(arms.iter_mut().map(|arm| &mut arm.body)),
        Stmt::For { body, .. } | Stmt::Atomic { body, .. } | Stmt::Loop { body, .. } => {
            out.push(body)
        }
        _ => {}
    }
    out
}

fn sentences(text: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    for word in text.split_whitespace() {
        let last = out.len() - 1;
        if !out[last].is_empty() {
            out[last].push(' ');
        }
        out[last] += word;
        if word.ends_with(['.', '?', '!']) {
            out.push(String::new());
        }
    }
    out.retain(|sentence| !sentence.is_empty());
    out
}

fn split<'a>(
    old: &'a [Node],
    new: &'a [Node],
    same: &dyn Fn(&Node, &Node) -> bool,
) -> Vec<Chunk<'a>> {
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (x, y) in lcs(old, new, same) {
        out.push((&old[i..x], &new[j..y], Some((&old[x], &new[y]))));
        (i, j) = (x + 1, y + 1);
    }
    out.push((&old[i..], &new[j..], None));
    out
}

fn gap<'a>(olds: &'a [Node], news: &'a [Node]) -> Vec<D<'a>> {
    let mut used = (vec![false; olds.len()], vec![false; news.len()]);
    let mut placed: Vec<(usize, D<'a>)> = Vec::new();
    for (at, now) in news.iter().enumerate() {
        let inside = within(now);
        let free = (0..olds.len()).filter(|other| !used.0[*other]);
        let kept: Vec<usize> = free
            .filter(|other| inside.contains(olds[*other].full.as_str()))
            .collect();
        if !kept.is_empty() {
            kept.iter().for_each(|other| used.0[*other] = true);
            used.1[at] = true;
            let mut found = plain(Mark::Add, now);
            found.kept = kept.iter().map(|other| &olds[*other]).collect();
            placed.push((2 * at + 1, found));
        }
    }
    for (at, was) in olds.iter().enumerate() {
        let inside = within(was);
        let free = (0..news.len()).filter(|other| !used.0[at] && !used.1[*other]);
        let kept: Vec<usize> = free
            .filter(|other| inside.contains(news[*other].full.as_str()))
            .collect();
        if !kept.is_empty() {
            kept.iter().for_each(|other| used.1[*other] = true);
            used.0[at] = true;
            let mut found = plain(Mark::Del, was);
            found.kept = kept.iter().map(|other| &news[*other]).collect();
            placed.push((2 * kept[0] + 1, found));
        }
    }
    let left: Vec<usize> = (0..olds.len()).filter(|at| !used.0[*at]).collect();
    let right: Vec<usize> = (0..news.len()).filter(|at| !used.1[*at]).collect();
    let (mut i, mut j) = (0, 0);
    let pairs = lcs(&left, &right, &|was, now| similar(&olds[*was], &news[*now]));
    for (x, y) in pairs.into_iter().chain([(left.len(), right.len())]) {
        let spot = 2 * right.get(j).copied().unwrap_or(news.len());
        placed.extend(
            left[i..x]
                .iter()
                .map(|was| (spot, plain(Mark::Del, &olds[*was]))),
        );
        placed.extend(
            right[j..y]
                .iter()
                .map(|now| (2 * now + 1, plain(Mark::Add, &news[*now]))),
        );
        if let (Some(was), Some(now)) = (left.get(x), right.get(y)) {
            placed.push((2 * now + 1, deep(&olds[*was], &news[*now], Mark::Edit)));
        }
        (i, j) = (x + 1, y + 1);
    }
    placed.sort_by_key(|(spot, _)| *spot);
    placed.into_iter().map(|(_, found)| found).collect()
}

fn deep<'a>(was: &'a Node, now: &'a Node, mark: Mark) -> D<'a> {
    let mut left: Vec<&Limb> = was.limbs.iter().collect();
    let mut limbs: Vec<DL<'a>> = Vec::new();
    for limb in &now.limbs {
        let twin = left.iter().position(|old| old.key == limb.key);
        limbs.push(match twin.map(|at| left.remove(at)) {
            Some(old) => DL {
                mark: Mark::Same,
                limb,
                was: Some(old),
                body: blocks(&old.body, &limb.body),
            },
            None => DL {
                mark: Mark::Add,
                limb,
                was: None,
                body: Vec::new(),
            },
        });
    }
    let fulls = |limb: &Limb| {
        limb.body
            .iter()
            .map(|node| node.full.clone())
            .collect::<Vec<_>>()
    };
    let fresh = limbs.iter().filter(|limb| limb.mark == Mark::Add).count();
    for found in limbs.iter_mut().filter(|limb| limb.mark == Mark::Add) {
        let twin = match (fresh, left.len()) {
            (1, 1) => Some(0),
            _ => left.iter().position(|old| fulls(old) == fulls(found.limb)),
        };
        if let Some(old) = twin.map(|at| left.remove(at)) {
            (found.mark, found.was) = (Mark::Edit, Some(old));
            found.body = blocks(&old.body, &found.limb.body);
        }
    }
    let gone = left.into_iter().map(|limb| DL {
        mark: Mark::Del,
        limb,
        was: None,
        body: Vec::new(),
    });
    limbs.extend(gone);
    let limb = |node: &'a Node, key: &str| node.limbs.iter().find(|limb| limb.key == key);
    let place = |key: &str| was.limbs.iter().position(|limb| limb.key == key);
    let flipped = now.clash.iter().filter(
        |(first, second)| matches!((place(first), place(second)), (Some(a), Some(b)) if a > b),
    );
    D {
        mark,
        node: now,
        was: Some(was),
        kept: Vec::new(),
        swapped: flipped
            .filter_map(|(first, second)| Some((limb(now, first)?, limb(now, second)?)))
            .collect(),
        limbs,
        moved: false,
    }
}

fn dirty(list: &[D]) -> bool {
    let inside = |found: &D| {
        found
            .limbs
            .iter()
            .any(|limb| limb.mark != Mark::Same || dirty(&limb.body))
    };
    list.iter().any(|found| match found.mark {
        Mark::Same => false,
        Mark::Deep => inside(found) || !found.swapped.is_empty(),
        _ => true,
    })
}

fn carried(list: &[D], moves: &Moves) -> Vec<(usize, usize, String)> {
    let home = |found: &D| {
        let lone = found.kept.is_empty() && !found.moved;
        match found.mark {
            Mark::Del if lone => moves.into.get(&found.node.full),
            Mark::Add if lone => moves.from.get(&found.node.full),
            _ => None,
        }
    };
    let mut out = Vec::new();
    let mut at = 0;
    while at < list.len() {
        let Some(title) = home(&list[at]) else {
            at += 1;
            continue;
        };
        let same = |found: &&D| found.mark == list[at].mark && home(found) == Some(title);
        let run = list[at..].iter().take_while(same).count();
        let size: usize = list[at..at + run]
            .iter()
            .map(|found| steps(std::slice::from_ref(found.node)))
            .sum();
        if size >= 3 {
            let text = match list[at].mark {
                Mark::Del => format!("{}, now in {title}", count(size, "step")),
                _ => format!("{}, which were in {title}", count(size, "step")),
            };
            out.push((at, at + run, text));
        }
        at += run;
    }
    out
}

fn limb_rows(found: &DL, depth: usize, moves: &Moves, out: &mut Vec<Row>) {
    let limb = found.limb;
    let (at, inner) = indents(limb, depth);
    let empty = HashSet::new();
    match found.mark {
        Mark::Add | Mark::Del => {
            let mark = if found.mark == Mark::Add { '+' } else { '-' };
            let mut body = Vec::new();
            for kid in &limb.body {
                whole(kid, mark, inner, &empty, "", &mut body);
            }
            join(
                limb,
                mark,
                at,
                if mark == '-' { 0 } else { limb.line },
                body,
                out,
            );
        }
        _ => {
            let mut body = Vec::new();
            rows_of(&found.body, inner, moves, &mut body);
            if let Some(was) = found.was.filter(|_| found.mark == Mark::Edit) {
                out.push(row('-', at, &was.label, "", 0));
                out.push(row('+', at, &limb.label, "", limb.line));
            } else if !body.is_empty() && !limb.label.is_empty() {
                out.push(row(' ', at, &limb.label, "", limb.line));
            }
            out.extend(body);
        }
    }
}

fn short(text: &str) -> String {
    match text.char_indices().nth(48) {
        Some((cut, _)) => format!("{}...", &text[..cut]),
        None => text.to_string(),
    }
}

fn indents(limb: &Limb, depth: usize) -> (usize, usize) {
    match limb.label.is_empty() {
        true => (depth, depth + 1),
        false => (depth + limb.tab, depth + limb.tab + 1),
    }
}

fn join(limb: &Limb, mark: char, at: usize, line: usize, mut body: Vec<Row>, out: &mut Vec<Row>) {
    let alone = limb.body.len() == 1 && limb.body[0].limbs.is_empty() && body.len() == 1;
    if limb.label.is_empty() {
        out.extend(body);
    } else if alone && (body[0].mark == mark || body[0].mark == ' ') {
        let only = body.remove(0);
        out.push(Row {
            depth: at,
            text: format!("{} {}", limb.label, only.text),
            ..only
        });
    } else {
        out.push(row(mark, at, &limb.label, "", line));
        out.extend(body);
    }
}

fn arms_mut(expr: Option<&mut Expr>) -> Vec<&mut Block> {
    match expr {
        Some(Expr {
            kind: ExprKind::Catch(_, arms),
            ..
        }) => arms.iter_mut().map(|arm| &mut arm.body).collect(),
        _ => Vec::new(),
    }
}

fn within(node: &Node) -> HashSet<&str> {
    let mut out = HashSet::new();
    let mut todo: Vec<&Node> = node.limbs.iter().flat_map(|limb| &limb.body).collect();
    while let Some(next) = todo.pop() {
        out.insert(next.full.as_str());
        todo.extend(next.limbs.iter().flat_map(|limb| &limb.body));
    }
    out
}

fn similar(was: &Node, now: &Node) -> bool {
    let leaves = was.limbs.is_empty() && now.limbs.is_empty();
    let common = lcs(&was.toks, &now.toks, &|a, b| a == b).len();
    let kids = |node: &'_ Node| -> Vec<String> {
        let all = node.limbs.iter().flat_map(|limb| &limb.body);
        all.map(|kid| kid.full.clone()).collect()
    };
    let shared = kids(was).iter().any(|full| kids(now).contains(full));
    (was.sort == now.sort || leaves) && (4 * common >= was.toks.len() + now.toks.len() || shared)
}

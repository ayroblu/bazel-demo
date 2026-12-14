use crate::ast::*;
use crate::lex::{Error, Span, Tok, Token, lex};

pub fn parse(src: &str, file: usize) -> Result<File, Error> {
    let mut parser = Parser {
        src,
        toks: lex(src, file)?,
        pos: 0,
        no_record: false,
        file,
    };
    parser.file()
}

struct Parser<'a> {
    src: &'a str,
    toks: Vec<Token>,
    pos: usize,
    no_record: bool,
    file: usize,
}

type Parsed<T> = Result<T, Error>;

const LEVELS: [&[(&str, BinOp)]; 4] = [
    &[("||", BinOp::Or)],
    &[("&&", BinOp::And)],
    &[
        ("==", BinOp::Eq),
        ("!=", BinOp::Ne),
        ("<=", BinOp::Le),
        (">=", BinOp::Ge),
        ("<", BinOp::Lt),
        (">", BinOp::Gt),
    ],
    &[("+", BinOp::Add), ("-", BinOp::Sub)],
];

impl Parser<'_> {
    fn file(&mut self) -> Parsed<File> {
        let mut file = File::default();
        loop {
            let references = self.references()?;
            match self.peek().clone() {
                Tok::Sym("type") => file.types.push(self.type_decl(references)?),
                Tok::Sym("actor" | "store" | "client" | "service") => {
                    file.actors.push(self.actor(references)?)
                }
                Tok::Sym("entry" | "fn") => {
                    let mut decl = self.function(references)?;
                    for reference in &mut decl.references {
                        anchor(reference, None)?;
                    }
                    file.fns.push(decl);
                }
                Tok::Sym("import") if references.is_empty() => {
                    self.pos += 1;
                    file.imports.push(self.string()?);
                }
                Tok::Sym("error") if references.is_empty() => {
                    self.pos += 1;
                    file.errors.push(self.upper()?);
                    while self.eat(",") {
                        file.errors.push(self.upper()?);
                    }
                }
                Tok::Sym("const") if references.is_empty() => {
                    self.pos += 1;
                    let (name, span) = self.lower()?;
                    self.expect("=")?;
                    file.consts.push(ConstDecl {
                        name,
                        value: self.expr()?,
                        span,
                    });
                }
                Tok::Eof if references.is_empty() => return Ok(file),
                _ => {
                    return self
                        .fail("expected a declaration (import, type, error, actor, store, client, service, const, fn)");
                }
            }
        }
    }

    fn references(&mut self) -> Parsed<Vec<Reference>> {
        let mut references = Vec::new();
        while self.eat("@") {
            let (target, span) = self.string()?;
            references.push(Reference { target, span });
        }
        Ok(references)
    }

    fn type_decl(&mut self, references: Vec<Reference>) -> Parsed<TypeDecl> {
        self.pos += 1;
        let (name, span) = self.upper()?;
        let body = if self.eat("{") {
            TypeBody::Record(self.fields("}")?)
        } else if self.eat("=") {
            let mut variants = Vec::new();
            loop {
                let (name, span) = self.upper()?;
                let fields = if self.eat("(") {
                    self.fields(")")?
                } else {
                    Vec::new()
                };
                variants.push(Variant { name, fields, span });
                if !self.eat("|") {
                    break;
                }
            }
            let mut transitions = Vec::new();
            if self.eat("transitions") {
                self.expect("{")?;
                while !self.eat("}") {
                    let (from, span) = self.upper()?;
                    self.expect("->")?;
                    loop {
                        transitions.push(Transition {
                            from: from.clone(),
                            to: self.upper()?.0,
                            span,
                        });
                        if !self.eat("|") {
                            break;
                        }
                    }
                    self.eat(",");
                }
            }
            TypeBody::Sum {
                variants,
                transitions,
            }
        } else {
            TypeBody::Opaque
        };
        Ok(TypeDecl {
            name,
            body,
            span,
            references,
        })
    }

    fn fields(&mut self, close: &'static str) -> Parsed<Vec<Field>> {
        let mut fields = Vec::new();
        while !self.eat(close) {
            let span = self.span();
            let name = match self.peek() {
                Tok::Lower(_) => {
                    let (name, _) = self.lower()?;
                    self.expect(":")?;
                    name
                }
                _ => format!("_{}", fields.len()),
            };
            fields.push(Field {
                name,
                ty: self.type_expr()?,
                span,
            });
            self.eat(",");
        }
        Ok(fields)
    }

    fn actor(&mut self, mut references: Vec<Reference>) -> Parsed<ActorDecl> {
        let kind = match self.peek() {
            Tok::Sym("store") => Kind::Store,
            Tok::Sym("client") => Kind::Client,
            Tok::Sym("service") => Kind::Service,
            _ => Kind::Actor,
        };
        self.pos += 1;
        let (name, span) = self.upper()?;
        let key = match self.eat("per") {
            true => {
                let (name, span) = self.lower()?;
                self.expect(":")?;
                Some(Param {
                    name,
                    ty: self.type_expr()?,
                    mutable: false,
                    span,
                })
            }
            false => None,
        };
        let guard = match self.eat("guard") {
            true => Some(self.lower()?),
            false => None,
        };
        self.inline_references(&mut references)?;
        self.expect("{")?;
        let mut fields = Vec::new();
        let mut methods: Vec<FnDecl> = Vec::new();
        while !self.eat("}") {
            let mut references = self.references()?;
            if self.at("var") || self.at("saved") {
                let saved = self.at("saved");
                self.pos += 1;
                let (name, span) = self.lower()?;
                self.expect(":")?;
                let ty = self.type_expr()?;
                self.inline_references(&mut references)?;
                fields.push(StateField {
                    name,
                    ty,
                    saved,
                    span,
                    references,
                });
                continue;
            }
            methods.push(self.function(references)?);
        }
        let file = references
            .iter()
            .filter_map(|reference| reference.target.split('#').next())
            .find(|path| !path.is_empty());
        let inside = methods.iter_mut().map(|method| &mut method.references);
        let inside = inside.chain(fields.iter_mut().map(|field| &mut field.references));
        for reference in inside.flatten() {
            anchor(reference, file)?;
        }
        if let (None, Some(method)) = (&guard, methods.iter().find(|method| method.open)) {
            let message = format!(
                "{} is open, but {name} has no guard to be exempt from",
                method.sig.name
            );
            return Err((method.sig.span, message));
        }
        if let Some((name, at)) = guard {
            let Some(found) = methods.iter().find(|method| method.sig.name == name) else {
                return Err((at, format!("guard {name} is not a fn of this component")));
            };
            let (params, errors) = (found.sig.params.clone(), found.sig.errors.clone());
            let end = Span { lo: at.hi, ..at };
            for method in &mut methods {
                let Some(body) = method
                    .body
                    .as_mut()
                    .filter(|_| method.entry && !method.open)
                else {
                    continue;
                };
                let name_of = |param: &Param| Expr {
                    kind: ExprKind::Var(param.name.clone()),
                    span: end,
                };
                let call = Expr {
                    kind: ExprKind::Call {
                        callee: Callee::Fn(name.clone()),
                        on: None,
                        args: params.iter().map(name_of).collect(),
                    },
                    span: at,
                };
                let call = match errors.is_empty() {
                    true => call,
                    false => Expr {
                        kind: ExprKind::Try(Box::new(call)),
                        span: at,
                    },
                };
                body.insert(0, Stmt::Expr(call));
                method.sig.params.splice(0..0, params.iter().cloned());
                let declared = &mut method.sig.errors;
                let missing = |declared: &Vec<(String, Span)>, name: &str| {
                    !declared.iter().any(|(found, _)| found == name)
                };
                for error in &errors {
                    if missing(declared, &error.0) {
                        declared.push(error.clone());
                    }
                }
            }
        }
        Ok(ActorDecl {
            name,
            kind,
            key,
            fields,
            methods,
            span,
            repeats: Vec::new(),
            references,
        })
    }

    fn function(&mut self, mut references: Vec<Reference>) -> Parsed<FnDecl> {
        let open = self.eat("open");
        let entry = self.eat("entry");
        if open && !entry {
            return self.fail("`open` exempts an entry from the guard: expected `entry`");
        }
        let sig = self.sig()?;
        self.inline_references(&mut references)?;
        let body = if self.at("{") {
            let mut body = self.block()?;
            if !matches!(sig.ret, TypeExpr::Unit) {
                tail(&mut body);
            }
            Some(body)
        } else if self.eat("=") {
            let value = self.expr()?;
            Some(vec![match sig.ret {
                TypeExpr::Unit => Stmt::Expr(value),
                _ => Stmt::Return {
                    span: value.span,
                    value: Some(value),
                },
            }])
        } else {
            None
        };
        Ok(FnDecl {
            sig,
            entry,
            open,
            body,
            references,
        })
    }

    fn sig(&mut self) -> Parsed<Sig> {
        self.expect("fn")?;
        let span = self.span();
        let name = match self.peek().clone() {
            Tok::Lower(name) | Tok::Upper(name) => name,
            _ => return self.fail("expected a function name"),
        };
        self.pos += 1;
        self.expect("(")?;
        let mut params = Vec::new();
        while !self.eat(")") {
            let mutable = self.eat("mut");
            let (name, span) = self.lower()?;
            self.expect(":")?;
            params.push(Param {
                name,
                ty: self.type_expr()?,
                mutable,
                span,
            });
            if !self.eat(",") {
                self.expect(")")?;
                break;
            }
        }
        let ret = if self.eat("->") {
            self.type_expr()?
        } else {
            TypeExpr::Unit
        };
        let mut errors = Vec::new();
        if self.eat("!") {
            errors.push(self.upper()?);
            while self.eat(",") {
                errors.push(self.upper()?);
            }
        }
        let mut requires = Vec::new();
        if self.eat("where") {
            loop {
                let (root, span) = self.lower()?;
                let mut path = vec![root];
                while self.eat(".") {
                    path.push(self.lower()?.0);
                }
                self.expect("in")?;
                let mut variants = vec![self.upper()?.0];
                while self.eat("|") {
                    variants.push(self.upper()?.0);
                }
                requires.push(Requires {
                    path,
                    variants,
                    span,
                });
                if !self.eat(",") {
                    break;
                }
            }
        }
        let every = match self.eat("every") {
            true => Some(self.head()?),
            false => None,
        };
        Ok(Sig {
            name,
            params,
            ret,
            errors,
            requires,
            every,
            span,
        })
    }

    fn type_expr(&mut self) -> Parsed<TypeExpr> {
        let span = self.span();
        let mut ty = match self.peek().clone() {
            Tok::Upper(name) => {
                self.pos += 1;
                TypeExpr::Named(name, span)
            }
            Tok::Sym("[") => {
                self.pos += 1;
                let inner = self.type_expr()?;
                self.expect("]")?;
                TypeExpr::List(Box::new(inner))
            }
            Tok::Sym("{") => {
                self.pos += 1;
                let key = self.type_expr()?;
                self.expect(":")?;
                let value = self.type_expr()?;
                self.expect("}")?;
                TypeExpr::Map(Box::new(key), Box::new(value))
            }
            Tok::Sym("(") => {
                self.pos += 1;
                let mut items = Vec::new();
                while !self.eat(")") {
                    items.push(self.type_expr()?);
                    if !self.eat(",") {
                        self.expect(")")?;
                        break;
                    }
                }
                match items.len() {
                    0 => TypeExpr::Unit,
                    1 => items.remove(0),
                    _ => TypeExpr::Tuple(items),
                }
            }
            _ => return self.fail("expected a type"),
        };
        while self.at("?") && self.adjacent() {
            self.pos += 1;
            ty = TypeExpr::Opt(Box::new(ty));
        }
        Ok(ty)
    }

    fn block(&mut self) -> Parsed<Block> {
        self.expect("{")?;
        let saved = std::mem::replace(&mut self.no_record, false);
        let mut stmts = Vec::new();
        while !self.eat("}") {
            stmts.push(self.stmt()?);
            while self.eat(";") {}
        }
        self.no_record = saved;
        Ok(stmts)
    }

    fn stmt(&mut self) -> Parsed<Stmt> {
        let lo = self.span().lo;
        Ok(match self.peek().clone() {
            Tok::Sym("let") => {
                self.pos += 1;
                let pat = self.pattern()?;
                let ty = if self.eat(":") {
                    Some(self.type_expr()?)
                } else {
                    None
                };
                self.expect("=")?;
                let value = self.expr()?;
                let span = self.since(lo);
                let otherwise = if self.eat("else") {
                    Some(self.block()?)
                } else {
                    None
                };
                Stmt::Let {
                    pat,
                    ty,
                    value,
                    otherwise,
                    span,
                }
            }
            Tok::Sym("if") => self.if_stmt()?,
            Tok::Sym("match") => {
                self.pos += 1;
                let scrutinee = self.head()?;
                let span = self.since(lo);
                self.expect("{")?;
                let mut arms = Vec::new();
                while !self.eat("}") {
                    let mut pats = vec![self.pattern()?];
                    while self.eat("|") {
                        pats.push(self.pattern()?);
                    }
                    self.expect("=>")?;
                    arms.push(Arm {
                        pats,
                        body: self.arm_body()?,
                    });
                    self.eat(",");
                }
                Stmt::Match {
                    scrutinee,
                    arms,
                    span,
                }
            }
            Tok::Sym("for") => {
                self.pos += 1;
                let pat = self.pattern()?;
                self.expect("in")?;
                let iter = self.head()?;
                let span = self.since(lo);
                Stmt::For {
                    pat,
                    iter,
                    body: self.block()?,
                    span,
                }
            }
            Tok::Sym("atomic") => {
                self.pos += 1;
                let (store, _) = self.upper()?;
                let span = self.since(lo);
                Stmt::Atomic {
                    store,
                    body: self.block()?,
                    span,
                }
            }
            Tok::Sym("return") => {
                self.pos += 1;
                let value = if self.same_line() && self.starts_expr() {
                    Some(self.expr()?)
                } else {
                    None
                };
                Stmt::Return {
                    value,
                    span: self.since(lo),
                }
            }
            Tok::Sym("fail") => {
                self.pos += 1;
                let (error, _) = self.upper()?;
                let (message, holes) = match self.peek() {
                    Tok::Str(_) if self.same_line() => {
                        let (text, at) = self.string()?;
                        (Some(text), self.holes(at))
                    }
                    _ => (None, Vec::new()),
                };
                Stmt::Fail {
                    error,
                    message,
                    holes,
                    span: self.since(lo),
                }
            }
            Tok::Sym("note") => {
                self.pos += 1;
                let (text, at) = self.string()?;
                Stmt::Note {
                    text,
                    holes: self.holes(at),
                    span: self.since(lo),
                }
            }
            Tok::Sym("loop") => {
                self.pos += 1;
                let span = self.since(lo);
                Stmt::Loop {
                    body: self.block()?,
                    span,
                }
            }
            Tok::Sym("wait") => {
                self.pos += 1;
                let length = self.expr()?;
                Stmt::Wait {
                    length,
                    span: self.since(lo),
                }
            }
            Tok::Sym("spawn") => {
                self.pos += 1;
                Stmt::Spawn(self.expr()?)
            }
            _ => {
                let target = self.expr()?;
                if self.eat("=") {
                    let value = self.expr()?;
                    Stmt::Assign {
                        target,
                        value,
                        span: self.since(lo),
                    }
                } else {
                    Stmt::Expr(target)
                }
            }
        })
    }

    fn if_stmt(&mut self) -> Parsed<Stmt> {
        let lo = self.span().lo;
        self.expect("if")?;
        if self.eat("let") {
            let pat = self.pattern()?;
            self.expect("=")?;
            let scrutinee = self.head()?;
            let span = self.since(lo);
            let then = self.block()?;
            let otherwise = match self.eat("else") {
                true if self.at("if") => vec![self.if_stmt()?],
                true => self.block()?,
                false => Vec::new(),
            };
            let arm = |pat, body| Arm {
                pats: vec![pat],
                body,
            };
            return Ok(Stmt::Match {
                scrutinee,
                arms: vec![arm(pat, then), arm(Pat::Wild(span), otherwise)],
                span,
            });
        }
        let cond = self.head()?;
        let span = self.since(lo);
        let then = self.block()?;
        let otherwise = match self.eat("else") {
            true if self.at("if") => Some(vec![self.if_stmt()?]),
            true => Some(self.block()?),
            false => None,
        };
        Ok(Stmt::If {
            cond,
            then,
            otherwise,
            span,
        })
    }

    fn arm_body(&mut self) -> Parsed<Block> {
        if self.at("{") {
            return self.block();
        }
        let saved = std::mem::replace(&mut self.no_record, false);
        let stmt = self.stmt();
        self.no_record = saved;
        Ok(vec![stmt?])
    }

    fn pattern(&mut self) -> Parsed<Pat> {
        let span = self.span();
        let pat = match self.peek().clone() {
            Tok::Sym("_") => Pat::Wild(span),
            Tok::Sym("true") => Pat::Bool(true, span),
            Tok::Sym("false") => Pat::Bool(false, span),
            Tok::Lower(name) => Pat::Bind(name, span),
            Tok::Upper(name) => {
                self.pos += 1;
                let subs = if self.at("(") && self.adjacent() {
                    self.patterns()?
                } else {
                    Vec::new()
                };
                return Ok(Pat::Ctor(name, subs, self.since(span.lo)));
            }
            Tok::Sym("(") => {
                let subs = self.patterns()?;
                return Ok(Pat::Tuple(subs, self.since(span.lo)));
            }
            _ => return self.fail("expected a pattern"),
        };
        self.pos += 1;
        Ok(pat)
    }

    fn patterns(&mut self) -> Parsed<Vec<Pat>> {
        self.expect("(")?;
        let mut subs = Vec::new();
        while !self.eat(")") {
            subs.push(self.pattern()?);
            if !self.eat(",") {
                self.expect(")")?;
                break;
            }
        }
        Ok(subs)
    }

    fn head(&mut self) -> Parsed<Expr> {
        let saved = std::mem::replace(&mut self.no_record, true);
        let expr = self.expr();
        self.no_record = saved;
        expr
    }

    fn nested(&mut self) -> Parsed<Expr> {
        let saved = std::mem::replace(&mut self.no_record, false);
        let expr = self.expr();
        self.no_record = saved;
        expr
    }

    fn expr(&mut self) -> Parsed<Expr> {
        self.binary(0)
    }

    fn binary(&mut self, level: usize) -> Parsed<Expr> {
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut left = self.binary(level + 1)?;
        while let Some((_, op)) = LEVELS[level].iter().find(|(sym, _)| self.at(sym)) {
            self.pos += 1;
            let right = self.binary(level + 1)?;
            let span = Span {
                file: self.file,
                lo: left.span.lo,
                hi: right.span.hi,
            };
            left = Expr {
                kind: ExprKind::Binary(*op, Box::new(left), Box::new(right)),
                span,
            };
        }
        Ok(left)
    }

    fn unary(&mut self) -> Parsed<Expr> {
        let lo = self.span().lo;
        if self.eat("!") {
            let inner = self.unary()?;
            return Ok(Expr {
                kind: ExprKind::Not(Box::new(inner)),
                span: self.since(lo),
            });
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Parsed<Expr> {
        let mut expr = self.primary()?;
        let lo = expr.span.lo;
        loop {
            let kind = if self.eat(".") {
                ExprKind::Field(Box::new(expr), self.lower()?.0)
            } else if self.at("[") && self.adjacent() {
                self.pos += 1;
                let index = self.nested()?;
                self.expect("]")?;
                ExprKind::Index(Box::new(expr), Box::new(index))
            } else if self.eat("?") {
                ExprKind::Try(Box::new(expr))
            } else if self.eat("catch") {
                self.expect("{")?;
                let mut arms = Vec::new();
                while !self.eat("}") {
                    let lo = self.span().lo;
                    let mut errors = Vec::new();
                    if !self.eat("_") {
                        errors.push(self.upper()?.0);
                        while self.eat("|") {
                            errors.push(self.upper()?.0);
                        }
                    }
                    let span = self.since(lo);
                    self.expect("=>")?;
                    arms.push(CatchArm {
                        errors,
                        body: self.arm_body()?,
                        span,
                    });
                    self.eat(",");
                }
                ExprKind::Catch(Box::new(expr), arms)
            } else {
                return Ok(expr);
            };
            expr = Expr {
                kind,
                span: self.since(lo),
            };
        }
    }

    fn primary(&mut self) -> Parsed<Expr> {
        let lo = self.span().lo;
        let tok = self.peek().clone();
        self.pos += 1;
        let kind = match tok {
            Tok::Int(_) => ExprKind::Int,
            Tok::Dur(_) => ExprKind::Dur,
            Tok::Str(_) => ExprKind::Str(self.holes(self.toks[self.pos - 1].span)),
            Tok::Sym("true" | "false") => ExprKind::Bool,
            Tok::Lower(name) if self.at("(") && self.adjacent() => ExprKind::Call {
                callee: Callee::Fn(name),
                on: None,
                args: self.args()?,
            },
            Tok::Upper(actor) if self.at("[") && self.adjacent() => {
                self.pos += 1;
                let on = self.nested()?;
                self.expect("]")?;
                self.expect(".")?;
                let (method, _) = self.lower()?;
                ExprKind::Call {
                    callee: Callee::Method(actor, method),
                    on: Some(Box::new(on)),
                    args: self.args()?,
                }
            }
            Tok::Lower(name) => ExprKind::Var(name),
            Tok::Upper(actor)
                if self.at(".") && matches!(self.toks[self.pos + 1].tok, Tok::Lower(_)) =>
            {
                self.pos += 1;
                let (method, _) = self.lower()?;
                ExprKind::Call {
                    callee: Callee::Method(actor, method),
                    on: None,
                    args: self.args()?,
                }
            }
            Tok::Upper(name) if self.at("(") && self.adjacent() => ExprKind::Call {
                callee: Callee::Fn(name),
                on: None,
                args: self.args()?,
            },
            Tok::Upper(name) if self.at("{") && self.same_line() && !self.no_record => {
                self.pos += 1;
                let mut fields = Vec::new();
                while !self.eat("}") {
                    let (field, span) = self.lower()?;
                    let value = if self.eat(":") {
                        self.nested()?
                    } else {
                        Expr {
                            kind: ExprKind::Var(field.clone()),
                            span,
                        }
                    };
                    fields.push((field, value));
                    self.eat(",");
                }
                ExprKind::Record { name, fields }
            }
            Tok::Upper(name) => ExprKind::Name(name),
            Tok::Sym("(") => {
                self.pos -= 1;
                let mut items = self.args()?;
                match items.len() {
                    1 => items.remove(0).kind,
                    _ => ExprKind::Tuple(items),
                }
            }
            Tok::Sym("[") if self.binds_ahead() => {
                let pat = self.pattern()?;
                self.expect("in")?;
                let list = self.nested()?;
                self.expect("where")?;
                let cond = self.nested()?;
                self.expect("]")?;
                ExprKind::Filter {
                    pat,
                    list: Box::new(list),
                    cond: Box::new(cond),
                }
            }
            Tok::Sym("[") => {
                let mut items = Vec::new();
                while !self.eat("]") {
                    items.push(self.nested()?);
                    if !self.eat(",") {
                        self.expect("]")?;
                        break;
                    }
                }
                ExprKind::List(items)
            }
            _ => {
                self.pos -= 1;
                return self.fail("expected an expression");
            }
        };
        Ok(Expr {
            kind,
            span: self.since(lo),
        })
    }

    fn inline_references(&mut self, references: &mut Vec<Reference>) -> Parsed<()> {
        while self.at("@") && self.same_line() {
            self.pos += 1;
            let (target, span) = self.string()?;
            references.push(Reference { target, span });
        }
        Ok(())
    }

    fn binds_ahead(&self) -> bool {
        let is =
            |at: usize, sym: &str| matches!(&self.toks[at].tok, Tok::Sym(found) if *found == sym);
        match &self.toks[self.pos].tok {
            Tok::Lower(_) | Tok::Sym("_") => is(self.pos + 1, "in"),
            Tok::Sym("(") => {
                let mut depth = 0;
                let mut at = self.pos;
                loop {
                    match &self.toks[at].tok {
                        Tok::Sym("(") => depth += 1,
                        Tok::Sym(")") => depth -= 1,
                        Tok::Eof => return false,
                        _ => {}
                    }
                    at += 1;
                    if depth == 0 {
                        return is(at, "in");
                    }
                }
            }
            _ => false,
        }
    }

    fn holes(&self, string: Span) -> Vec<Expr> {
        let text = &self.src[string.lo..string.hi];
        let word = |part: &str| {
            part.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
                && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        };
        let mut holes = Vec::new();
        let mut from = 0;
        while let Some(open) = text[from..].find('{').map(|at| from + at) {
            let Some(close) = text[open..].find('}').map(|at| open + at) else {
                break;
            };
            from = close + 1;
            let path = &text[open + 1..close];
            if text[..open].ends_with('\\') || !path.split('.').all(word) {
                continue;
            }
            let lo = string.lo + open + 1;
            let mut hole: Option<Expr> = None;
            let mut hi = lo;
            for part in path.split('.') {
                hi += part.len();
                let span = Span {
                    file: self.file,
                    lo,
                    hi,
                };
                let kind = match hole {
                    Some(base) => ExprKind::Field(Box::new(base), part.to_string()),
                    None => ExprKind::Var(part.to_string()),
                };
                hole = Some(Expr { kind, span });
                hi += 1;
            }
            holes.extend(hole);
        }
        holes
    }

    fn args(&mut self) -> Parsed<Vec<Expr>> {
        self.expect("(")?;
        let mut args = Vec::new();
        while !self.eat(")") {
            args.push(self.nested()?);
            if !self.eat(",") {
                self.expect(")")?;
                break;
            }
        }
        Ok(args)
    }

    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }

    fn span(&self) -> Span {
        self.toks[self.pos].span
    }

    fn since(&self, lo: usize) -> Span {
        Span {
            file: self.file,
            lo,
            hi: self.toks[self.pos.saturating_sub(1)].span.hi,
        }
    }

    fn at(&self, sym: &str) -> bool {
        matches!(self.peek(), Tok::Sym(found) if *found == sym)
    }

    fn eat(&mut self, sym: &str) -> bool {
        let found = self.at(sym);
        if found {
            self.pos += 1;
        }
        found
    }

    fn expect(&mut self, sym: &str) -> Parsed<()> {
        if self.eat(sym) {
            Ok(())
        } else {
            self.fail(&format!("expected `{sym}`"))
        }
    }

    fn upper(&mut self) -> Parsed<(String, Span)> {
        let span = self.span();
        match self.peek().clone() {
            Tok::Upper(name) => {
                self.pos += 1;
                Ok((name, span))
            }
            _ => self.fail("expected a capitalised name"),
        }
    }

    fn lower(&mut self) -> Parsed<(String, Span)> {
        let span = self.span();
        match self.peek().clone() {
            Tok::Lower(name) => {
                self.pos += 1;
                Ok((name, span))
            }
            _ => self.fail("expected a lower-case name"),
        }
    }

    fn string(&mut self) -> Parsed<(String, Span)> {
        let span = self.span();
        match self.peek().clone() {
            Tok::Str(text) => {
                self.pos += 1;
                Ok((text, span))
            }
            _ => self.fail("expected a string"),
        }
    }

    fn adjacent(&self) -> bool {
        self.pos > 0 && self.toks[self.pos - 1].span.hi == self.toks[self.pos].span.lo
    }

    fn same_line(&self) -> bool {
        self.pos > 0 && self.toks[self.pos - 1].line == self.toks[self.pos].line
    }

    fn starts_expr(&self) -> bool {
        matches!(
            self.peek(),
            Tok::Lower(_)
                | Tok::Upper(_)
                | Tok::Int(_)
                | Tok::Dur(_)
                | Tok::Str(_)
                | Tok::Sym("(" | "[" | "!" | "true" | "false")
        )
    }

    fn fail<T>(&self, message: &str) -> Parsed<T> {
        let found = match self.peek() {
            Tok::Lower(text) | Tok::Upper(text) | Tok::Dur(text) => format!("`{text}`"),
            Tok::Int(value) => format!("`{value}`"),
            Tok::Str(_) => "a string".to_string(),
            Tok::Sym(sym) => format!("`{sym}`"),
            Tok::Eof => "end of file".to_string(),
        };
        Err((self.span(), format!("{message}, found {found}")))
    }
}

fn anchor(reference: &mut Reference, file: Option<&str>) -> Parsed<()> {
    if !reference.target.starts_with('#') {
        return Ok(());
    }
    let Some(file) = file else {
        let message = "a `#text` reference needs a file: give the component an `@ \"path\"`";
        return Err((reference.span, message.to_string()));
    };
    reference.target = format!("{file}{}", reference.target);
    Ok(())
}

fn tail(block: &mut Block) {
    match block.last_mut() {
        Some(Stmt::If {
            then,
            otherwise: Some(otherwise),
            ..
        }) => {
            tail(then);
            tail(otherwise);
        }
        Some(Stmt::Match { arms, .. }) => arms.iter_mut().for_each(|arm| tail(&mut arm.body)),
        Some(Stmt::Atomic { body, .. }) => tail(body),
        Some(Stmt::Expr(_)) => {
            if let Some(Stmt::Expr(value)) = block.pop() {
                block.push(Stmt::Return {
                    span: value.span,
                    value: Some(value),
                });
            }
        }
        _ => {}
    }
}

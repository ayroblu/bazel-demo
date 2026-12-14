use std::collections::{HashMap, HashSet};

use crate::Source;
use crate::ast::*;
use crate::check::{Ty, lower};
use crate::lex::{self, Span};
use crate::page::about;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sym {
    Type,
    Variant,
    Field,
    Error,
    Component,
    Fn,
    Const,
    Local,
}

pub struct Def {
    pub sym: Sym,
    pub name: String,
    pub owner: String,
}

#[derive(Default)]
pub struct Index {
    pub defs: HashMap<Span, Def>,
    pub uses: Vec<(Span, Span)>,
    pub types: HashMap<Span, Ty>,
}

pub fn index(
    file: &File,
    sources: &[Source],
    types: HashMap<Span, Ty>,
    binds: HashMap<Span, Span>,
) -> Index {
    let mut builder = Builder {
        sources,
        binds,
        decls: file
            .types
            .iter()
            .map(|decl| (decl.name.as_str(), decl))
            .collect(),
        globals: HashMap::new(),
        owner: "",
        index: Index {
            types,
            ..Index::default()
        },
    };
    builder.definitions(file);
    builder.mentions(file);
    let mut seen = HashSet::new();
    builder.index.uses.retain(|mention| seen.insert(*mention));
    builder.index
}

pub fn describe(index: &Index, sources: &[Source], def: Span) -> Option<(String, String)> {
    let found = index.defs.get(&def)?;
    let text = &sources[def.file].text;
    let (line, _) = lex::line_col(text, def.lo);
    Some(match (found.sym, index.types.get(&def)) {
        (Sym::Local, Some(ty)) if found.owner.is_empty() => {
            (format!("{}: {ty}", found.name), String::new())
        }
        (Sym::Type | Sym::Variant, _) => (declaration(text, def.lo, true), about(text, line)),
        _ => (declaration(text, def.lo, false), about(text, line)),
    })
}

struct Builder<'a> {
    sources: &'a [Source],
    binds: HashMap<Span, Span>,
    decls: HashMap<&'a str, &'a TypeDecl>,
    globals: HashMap<(Sym, &'a str, &'a str), Span>,
    owner: &'a str,
    index: Index,
}

impl<'a> Builder<'a> {
    fn definitions(&mut self, file: &'a File) {
        for decl in &file.types {
            self.define(Sym::Type, "", &decl.name, decl.span);
            match &decl.body {
                TypeBody::Opaque => {}
                TypeBody::Record(fields) => {
                    for field in fields {
                        if self.named(field) {
                            self.define(Sym::Field, &decl.name, &field.name, field.span);
                            self.index.types.insert(field.span, lower(&field.ty));
                        }
                    }
                }
                TypeBody::Sum { variants, .. } => {
                    for variant in variants {
                        self.define(Sym::Variant, &decl.name, &variant.name, variant.span);
                    }
                }
            }
        }
        for (name, span) in &file.errors {
            self.define(Sym::Error, "", name, *span);
        }
        for actor in &file.actors {
            let sources = self.sources;
            let declared = || actor.repeats.iter().copied().chain([actor.span]);
            let first = declared().min_by_key(|span| (&sources[span.file].path, span.lo));
            let first = first.unwrap_or(actor.span);
            self.define(Sym::Component, "", &actor.name, first);
            self.index
                .uses
                .extend(declared().map(|again| (again, first)));
            for field in &actor.fields {
                self.record(Sym::Local, &actor.name, &field.name, field.span);
            }
            if let Some(key) = &actor.key {
                self.record(Sym::Local, &actor.name, &key.name, key.span);
            }
            for method in &actor.methods {
                self.define(Sym::Fn, &actor.name, &method.sig.name, method.sig.span);
            }
        }
        for decl in &file.consts {
            self.define(Sym::Const, "", &decl.name, decl.span);
        }
        for decl in &file.fns {
            self.define(Sym::Fn, "", &decl.sig.name, decl.sig.span);
        }
    }

    fn mentions(&mut self, file: &'a File) {
        for decl in &file.types {
            match &decl.body {
                TypeBody::Opaque => {}
                TypeBody::Record(fields) => fields.iter().for_each(|field| self.ty(&field.ty)),
                TypeBody::Sum {
                    variants,
                    transitions,
                } => {
                    let fields = variants.iter().flat_map(|variant| &variant.fields);
                    fields.for_each(|field| self.ty(&field.ty));
                    for transition in transitions {
                        let from = transition.span;
                        self.mention(from, Sym::Variant, &decl.name, &transition.from);
                        self.find(from.file, from.hi, Sym::Variant, &decl.name, &transition.to);
                    }
                }
            }
        }
        for decl in &file.consts {
            self.expr(&decl.value);
        }
        for decl in &file.fns {
            self.function("", decl);
        }
        for actor in &file.actors {
            let keys = actor.key.iter().map(|key| &key.ty);
            let types = actor.fields.iter().map(|field| &field.ty).chain(keys);
            types.for_each(|ty| self.ty(ty));
            for method in &actor.methods {
                self.function(&actor.name, method);
            }
        }
    }

    fn define(&mut self, sym: Sym, owner: &'a str, name: &'a str, span: Span) {
        self.globals.entry((sym, owner, name)).or_insert(span);
        self.record(sym, owner, name, span);
    }

    fn named(&self, field: &Field) -> bool {
        self.sources[field.span.file].text[field.span.lo..field.span.hi] == field.name
    }

    fn ty(&mut self, ty: &TypeExpr) {
        match ty {
            TypeExpr::Named(name, span) => self.mention(*span, Sym::Type, "", name),
            TypeExpr::Opt(inner) | TypeExpr::List(inner) => self.ty(inner),
            TypeExpr::Map(key, value) => {
                self.ty(key);
                self.ty(value);
            }
            TypeExpr::Tuple(items) => items.iter().for_each(|item| self.ty(item)),
            TypeExpr::Unit => {}
        }
    }

    fn mention(&mut self, at: Span, sym: Sym, owner: &str, name: &str) {
        if let Some(def) = self.globals.get(&(sym, owner, name)) {
            self.index.uses.push((at, *def));
        }
    }

    fn find(&mut self, file: usize, from: usize, sym: Sym, owner: &str, name: &str) -> usize {
        let sources = self.sources;
        let text = &sources[file].text;
        let part = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let found = text[from..]
            .match_indices(name)
            .map(|(at, _)| from + at)
            .find(|lo| !text[..*lo].ends_with(part) && !text[lo + name.len()..].starts_with(part));
        let Some(lo) = found else { return from };
        let hi = lo + name.len();
        self.mention(Span { file, lo, hi }, sym, owner, name);
        hi
    }

    fn function(&mut self, owner: &'a str, decl: &'a FnDecl) {
        self.owner = owner;
        let sig = &decl.sig;
        for param in &sig.params {
            self.record(Sym::Local, "", &param.name, param.span);
            self.ty(&param.ty);
        }
        self.ty(&sig.ret);
        for (name, span) in &sig.errors {
            self.mention(*span, Sym::Error, "", name);
        }
        for requires in &sig.requires {
            self.requires(sig, requires);
        }
        sig.every.iter().for_each(|every| self.expr(every));
        self.block(decl.body.as_deref().unwrap_or(&[]));
    }

    fn record(&mut self, sym: Sym, owner: &str, name: &str, span: Span) {
        let def = Def {
            sym,
            name: name.to_string(),
            owner: owner.to_string(),
        };
        self.index.defs.insert(span, def);
        self.index.uses.push((span, span));
    }

    fn requires(&mut self, sig: &'a Sig, requires: &'a Requires) {
        let root = sig
            .params
            .iter()
            .find(|param| param.name == requires.path[0]);
        let Some(root) = root else { return };
        self.index.uses.push((requires.span, root.span));
        let (file, mut from) = (requires.span.file, requires.span.hi);
        let mut owner = name_of(&root.ty);
        for field in &requires.path[1..] {
            from = self.find(file, from, Sym::Field, owner, field);
            let declared = match self.decls.get(owner).map(|decl| &decl.body) {
                Some(TypeBody::Record(fields)) => fields.iter().find(|found| found.name == *field),
                _ => None,
            };
            owner = declared.map_or("", |declared| name_of(&declared.ty));
        }
        for variant in &requires.variants {
            from = self.find(file, from, Sym::Variant, owner, variant);
        }
    }

    fn block(&mut self, block: &'a [Stmt]) {
        for stmt in block {
            match stmt {
                Stmt::Let {
                    pat,
                    ty,
                    value,
                    otherwise,
                    ..
                } => {
                    self.pat(pat, &mut HashMap::new());
                    ty.iter().for_each(|ty| self.ty(ty));
                    self.expr(value);
                    self.block(otherwise.as_deref().unwrap_or(&[]));
                }
                Stmt::Assign { target, value, .. } => {
                    self.expr(target);
                    self.expr(value);
                }
                Stmt::If {
                    cond,
                    then,
                    otherwise,
                    ..
                } => {
                    self.expr(cond);
                    self.block(then);
                    self.block(otherwise.as_deref().unwrap_or(&[]));
                }
                Stmt::Match {
                    scrutinee, arms, ..
                } => {
                    self.expr(scrutinee);
                    for arm in arms {
                        let mut bound = HashMap::new();
                        arm.pats.iter().for_each(|pat| self.pat(pat, &mut bound));
                        self.block(&arm.body);
                    }
                }
                Stmt::For {
                    pat, iter, body, ..
                } => {
                    self.pat(pat, &mut HashMap::new());
                    self.expr(iter);
                    self.block(body);
                }
                Stmt::Atomic { store, body, span } => {
                    self.find(span.file, span.lo, Sym::Component, "", store);
                    self.block(body);
                }
                Stmt::Return { value, .. } => value.iter().for_each(|value| self.expr(value)),
                Stmt::Fail {
                    error, holes, span, ..
                } => {
                    self.find(span.file, span.lo, Sym::Error, "", error);
                    holes.iter().for_each(|hole| self.expr(hole));
                }
                Stmt::Note { holes, .. } => holes.iter().for_each(|hole| self.expr(hole)),
                Stmt::Loop { body, .. } => self.block(body),
                Stmt::Wait { length, .. } => self.expr(length),
                Stmt::Spawn(expr) | Stmt::Expr(expr) => self.expr(expr),
            }
        }
    }

    fn pat(&mut self, pat: &'a Pat, bound: &mut HashMap<&'a str, Span>) {
        match pat {
            Pat::Wild(_) | Pat::Bool(..) => {}
            Pat::Bind(name, span) => match bound.get(name.as_str()) {
                Some(first) => self.index.uses.push((*span, *first)),
                None => {
                    bound.insert(name, *span);
                    self.record(Sym::Local, "", name, *span);
                }
            },
            Pat::Ctor(name, subs, span) => {
                self.variant(head(*span, name), name, *span);
                subs.iter().for_each(|sub| self.pat(sub, bound));
            }
            Pat::Tuple(subs, _) => subs.iter().for_each(|sub| self.pat(sub, bound)),
        }
    }

    fn expr(&mut self, expr: &'a Expr) {
        let span = expr.span;
        match &expr.kind {
            ExprKind::Int | ExprKind::Dur | ExprKind::Bool => {}
            ExprKind::Var(_) if span.lo == span.hi => {}
            ExprKind::Var(name) => match self.binds.get(&span) {
                Some(def) => self.index.uses.push((span, *def)),
                None => self.mention(span, Sym::Const, "", name),
            },
            ExprKind::Name(name) => self.variant(span, name, span),
            ExprKind::Field(base, field) => {
                self.expr(base);
                let at = Span {
                    lo: span.hi - field.len(),
                    ..span
                };
                if let Some(Ty::Named(owner)) = self.index.types.get(&base.span).cloned() {
                    self.mention(at, Sym::Field, &owner, field);
                }
            }
            ExprKind::Index(left, right) | ExprKind::Binary(_, left, right) => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Call { callee, on, args } => {
                on.iter().for_each(|on| self.expr(on));
                match callee {
                    Callee::Fn(name) => {
                        let owner = [self.owner, ""].into_iter().find(|owner| {
                            self.globals.contains_key(&(Sym::Fn, *owner, name.as_str()))
                        });
                        match owner {
                            Some(owner) => self.mention(head(span, name), Sym::Fn, owner, name),
                            None => self.variant(head(span, name), name, span),
                        }
                    }
                    Callee::Method(actor, method) => {
                        let from = self.find(span.file, span.lo, Sym::Component, "", actor);
                        self.find(span.file, from, Sym::Fn, actor, method);
                    }
                }
                args.iter().for_each(|arg| self.expr(arg));
            }
            ExprKind::Record { name, fields } => {
                self.mention(head(span, name), Sym::Type, "", name);
                let mut from = span.lo + name.len();
                for (field, value) in fields {
                    self.find(span.file, from, Sym::Field, name, field);
                    self.expr(value);
                    from = value.span.hi;
                }
            }
            ExprKind::Str(items) | ExprKind::List(items) | ExprKind::Tuple(items) => {
                items.iter().for_each(|item| self.expr(item))
            }
            ExprKind::Filter { pat, list, cond } => {
                self.pat(pat, &mut HashMap::new());
                self.expr(list);
                self.expr(cond);
            }
            ExprKind::Not(inner) | ExprKind::Try(inner) => self.expr(inner),
            ExprKind::Catch(inner, arms) => {
                self.expr(inner);
                for arm in arms {
                    let mut from = arm.span.lo;
                    for error in &arm.errors {
                        from = self.find(arm.span.file, from, Sym::Error, "", error);
                    }
                    self.block(&arm.body);
                }
            }
        }
    }

    fn variant(&mut self, at: Span, name: &str, typed: Span) {
        if let Some(Ty::Named(owner)) = self.index.types.get(&typed).cloned() {
            self.mention(at, Sym::Variant, &owner, name);
        }
    }
}

fn name_of(ty: &TypeExpr) -> &str {
    match ty {
        TypeExpr::Named(name, _) => name,
        _ => "",
    }
}

fn head(span: Span, name: &str) -> Span {
    Span {
        hi: span.lo + name.len(),
        ..span
    }
}

fn declaration(text: &str, offset: usize, whole: bool) -> String {
    let start = text[..offset].rfind('\n').map_or(0, |nl| nl + 1);
    let mut lines = text[start..].lines();
    let first = lines.next().unwrap_or("").trim();
    if !whole {
        let mut line = first.trim_end_matches('{').trim_end().to_string();
        while let Some(at) = line.find(" @ \"") {
            let end = line[at + 4..]
                .find('"')
                .map_or(line.len(), |end| at + 5 + end);
            line.replace_range(at..end, "");
        }
        return line;
    }
    let nesting = |line: &str| -> i32 {
        let step = |c| match c {
            '{' | '(' | '[' => 1,
            '}' | ')' | ']' => -1,
            _ => 0,
        };
        line.chars().map(step).sum()
    };
    let mut out = first.to_string();
    let mut depth = nesting(first);
    for line in lines {
        if depth <= 0 && !line.trim_start().starts_with("transitions") {
            break;
        }
        depth += nesting(line);
        out = format!("{out}\n{line}");
    }
    out
}

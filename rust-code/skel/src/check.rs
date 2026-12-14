use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;

use crate::ast::*;
use crate::exhaust::{P, missing, show, useful};
use crate::lex::Span;

pub struct Diag {
    pub span: Span,
    pub message: String,
    pub warning: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Bool,
    Int,
    Str,
    Time,
    Duration,
    Unit,
    Named(String),
    Opt(Box<Ty>),
    List(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Tuple(Vec<Ty>),
    Unknown,
}

pub struct Checked {
    pub diags: Vec<Diag>,
    pub types: HashMap<Span, Ty>,
    pub binds: HashMap<Span, Span>,
}

pub fn check(file: &File) -> Checked {
    let mut checker = Checker::new(file);
    checker.declarations(file);
    let mut waiting: Vec<&ConstDecl> = file.consts.iter().collect();
    while !waiting.is_empty() {
        let unchecked: Vec<&str> = waiting.iter().map(|decl| decl.name.as_str()).collect();
        let (mut ready, later): (Vec<&ConstDecl>, Vec<&ConstDecl>) = waiting
            .into_iter()
            .partition(|decl| !mentions(&decl.value, &unchecked));
        waiting = later;
        if ready.is_empty() {
            ready = std::mem::take(&mut waiting);
        }
        for decl in ready {
            let ty = checker.expr(&decl.value, None, true);
            checker.typed.insert(decl.span, ty.clone());
            if checker.consts.insert(&decl.name, ty).is_some() {
                checker.error(decl.span, format!("const {} is already defined", decl.name));
            }
        }
    }
    for (owner, decl) in bodies(file) {
        checker.function(owner, decl);
    }
    for (owner, decl) in bodies(file) {
        let unused = decl.sig.span.file == 0
            && !decl.entry
            && (owner.is_empty() || decl.body.is_some())
            && !checker.used.contains(&(owner, decl.sig.name.as_str()));
        if unused {
            let message = format!(
                "fn {} is never called; mark it `entry` if something outside this spec calls it",
                decl.sig.name
            );
            checker.diags.push(Diag {
                span: decl.sig.span,
                message,
                warning: true,
            });
        }
    }
    let types = file
        .types
        .iter()
        .map(|decl| ("type", &decl.name, decl.span));
    let errors = file
        .errors
        .iter()
        .map(|(name, span)| ("error", name, *span));
    let consts = file
        .consts
        .iter()
        .map(|decl| ("const", &decl.name, decl.span));
    for (kind, name, span) in types.chain(errors).chain(consts) {
        if span.file == 0 && !checker.mentioned.contains(name) {
            checker.diags.push(Diag {
                span,
                message: format!("{kind} {name} is never used"),
                warning: true,
            });
        }
    }
    checker
        .diags
        .sort_by_key(|diag| (diag.span.file, diag.span.lo));
    Checked {
        diags: checker.diags,
        types: checker.typed,
        binds: checker.binds,
    }
}

pub fn lower(ty: &TypeExpr) -> Ty {
    match ty {
        TypeExpr::Named(name, _) => match name.as_str() {
            "Bool" => Ty::Bool,
            "Int" => Ty::Int,
            "Str" => Ty::Str,
            "Time" => Ty::Time,
            "Duration" => Ty::Duration,
            _ => Ty::Named(name.clone()),
        },
        TypeExpr::Opt(inner) => Ty::Opt(Box::new(lower(inner))),
        TypeExpr::List(inner) => Ty::List(Box::new(lower(inner))),
        TypeExpr::Map(key, value) => Ty::Map(Box::new(lower(key)), Box::new(lower(value))),
        TypeExpr::Tuple(items) => Ty::Tuple(items.iter().map(lower).collect()),
        TypeExpr::Unit => Ty::Unit,
    }
}

type Narrow = HashMap<String, BTreeSet<String>>;

type FnKey<'a> = (&'a str, &'a str);

pub const BUILTINS: [&str; 5] = ["Bool", "Int", "Str", "Time", "Duration"];

struct Local {
    ty: Ty,
    mutable: bool,
    span: Span,
}

enum Fact {
    Only(String, BTreeSet<String>),
    Not(String, String),
}

#[derive(Default)]
struct Checker<'a> {
    types: HashMap<&'a str, &'a TypeDecl>,
    variants: HashMap<&'a str, Vec<&'a str>>,
    errors: HashSet<&'a str>,
    actors: HashMap<&'a str, &'a ActorDecl>,
    fns: HashMap<&'a str, &'a FnDecl>,
    effects: HashMap<FnKey<'a>, BTreeSet<&'a str>>,
    used: HashSet<FnKey<'a>>,
    transactional: HashSet<FnKey<'a>>,
    owner: &'a str,
    consts: HashMap<&'a str, Ty>,
    scopes: Vec<HashMap<String, Local>>,
    narrow: Narrow,
    current: Option<&'a Sig>,
    raised: HashSet<&'a str>,
    changed: HashSet<String>,
    mentioned: HashSet<String>,
    atomic: Option<&'a str>,
    silent: usize,
    failures: usize,
    diags: Vec<Diag>,
    typed: HashMap<Span, Ty>,
    binds: HashMap<Span, Span>,
}

impl<'a> Checker<'a> {
    fn new(file: &'a File) -> Self {
        let mut checker = Checker::default();
        for decl in &file.types {
            if BUILTINS.contains(&decl.name.as_str())
                || checker.types.insert(&decl.name, decl).is_some()
            {
                checker.error(decl.span, format!("type {} is already defined", decl.name));
            }
            if let TypeBody::Sum { variants, .. } = &decl.body {
                for variant in variants {
                    checker
                        .variants
                        .entry(&variant.name)
                        .or_default()
                        .push(&decl.name);
                }
            }
        }
        for (name, span) in &file.errors {
            if !checker.errors.insert(name) {
                checker.error(*span, format!("error {name} is already declared"));
            }
        }
        for decl in &file.actors {
            if checker.actors.insert(&decl.name, decl).is_some() {
                checker.error(
                    decl.span,
                    format!("component {} is already defined", decl.name),
                );
            }
        }
        for decl in &file.fns {
            let name = decl.sig.name.as_str();
            if checker.fns.insert(name, decl).is_some() {
                checker.error(decl.sig.span, format!("fn {name} is already defined"));
            }
            if checker.variants.contains_key(name) || ["Some", "None"].contains(&name) {
                checker.error(
                    decl.sig.span,
                    format!("fn {name} has the same name as a variant"),
                );
            }
        }
        checker.effects = effects(file, &mut checker.used, &mut checker.transactional);
        checker
    }

    fn declarations(&mut self, file: &'a File) {
        for decl in &file.types {
            match &decl.body {
                TypeBody::Opaque => {}
                TypeBody::Record(fields) => self.fields(fields),
                TypeBody::Sum {
                    variants,
                    transitions,
                } => {
                    let mut names = HashSet::new();
                    for variant in variants {
                        if !names.insert(variant.name.as_str())
                            || ["Some", "None"].contains(&variant.name.as_str())
                        {
                            self.error(
                                variant.span,
                                format!("variant {} is already defined", variant.name),
                            );
                        }
                        self.fields(&variant.fields);
                    }
                    for transition in transitions {
                        for name in [&transition.from, &transition.to] {
                            if !names.contains(name.as_str()) {
                                self.error(
                                    transition.span,
                                    format!("{name} is not a variant of {}", decl.name),
                                );
                            }
                        }
                    }
                }
            }
        }
        for decl in &file.actors {
            let outside = match decl.kind {
                Kind::Actor => Some("an actor"),
                Kind::Store => Some("a store"),
                Kind::Client | Kind::Service => None,
            };
            let mut names = HashSet::new();
            for field in &decl.fields {
                if !names.insert(field.name.as_str()) {
                    self.error(
                        field.span,
                        format!("{}.{} is already defined", decl.name, field.name),
                    );
                }
                if let Some(kind) = outside {
                    let message = format!(
                        "{} is {kind}, known only by what can be called on it: it cannot hold state; make it a service to describe it",
                        decl.name
                    );
                    self.error(field.span, message);
                }
                self.resolve(&field.ty);
            }
            if let Some(key) = &decl.key {
                self.resolve(&key.ty);
            }
            for method in &decl.methods {
                let sig = &method.sig;
                if !names.insert(sig.name.as_str()) {
                    self.error(
                        sig.span,
                        format!("{}.{} is already defined", decl.name, sig.name),
                    );
                }
                if let Some(kind) = outside.filter(|_| method.body.is_some()) {
                    let message = format!(
                        "{} is {kind}, known only by what can be called on it: {} cannot have a body; make it a service to describe it",
                        decl.name, sig.name
                    );
                    self.error(sig.span, message);
                }
                self.timer(method);
                self.signature(sig);
            }
        }
        for decl in &file.fns {
            self.timer(decl);
            self.signature(&decl.sig);
        }
    }

    fn timer(&mut self, decl: &'a FnDecl) {
        if decl.sig.every.is_some() && !(decl.entry && decl.body.is_some()) {
            let message = format!(
                "{} runs on a timer, which starts it from outside: it must be an `entry` with a body",
                decl.sig.name
            );
            self.error(decl.sig.span, message);
        }
    }

    fn fields(&mut self, fields: &'a [Field]) {
        let mut names = HashSet::new();
        for field in fields {
            if !names.insert(field.name.as_str()) {
                self.error(
                    field.span,
                    format!("field {} is already defined", field.name),
                );
            }
            self.resolve(&field.ty);
        }
    }

    fn resolve(&mut self, ty: &TypeExpr) {
        match ty {
            TypeExpr::Named(name, span) => {
                if !BUILTINS.contains(&name.as_str()) && !self.types.contains_key(name.as_str()) {
                    self.error(*span, format!("unknown type {name}"));
                }
                self.mentioned.insert(name.clone());
            }
            TypeExpr::Opt(inner) | TypeExpr::List(inner) => self.resolve(inner),
            TypeExpr::Map(key, value) => {
                self.resolve(key);
                self.resolve(value);
            }
            TypeExpr::Tuple(items) => items.iter().for_each(|item| self.resolve(item)),
            TypeExpr::Unit => {}
        }
    }

    fn signature(&mut self, sig: &'a Sig) {
        for param in &sig.params {
            self.resolve(&param.ty);
        }
        self.resolve(&sig.ret);
        for (name, span) in &sig.errors {
            if !self.errors.contains(name.as_str()) {
                self.error(*span, format!("error {name} is not declared"));
            }
            self.mentioned.insert(name.clone());
        }
        for requires in &sig.requires {
            let root = sig
                .params
                .iter()
                .find(|param| param.name == requires.path[0])
                .map(|param| lower(&param.ty));
            let ty = root.and_then(|root| {
                requires.path[1..]
                    .iter()
                    .try_fold(root, |ty, field| self.field_ty(&ty, field))
            });
            match ty.as_ref().and_then(|ty| self.variant_names(ty)) {
                Some(all) => {
                    for variant in requires
                        .variants
                        .iter()
                        .filter(|variant| !all.contains(*variant))
                    {
                        self.error(
                            requires.span,
                            format!("{variant} is not a variant of {}", requires.path.join(".")),
                        );
                    }
                }
                None => self.error(
                    requires.span,
                    format!(
                        "{} is not a sum-typed field of a parameter",
                        requires.path.join(".")
                    ),
                ),
            }
        }
    }

    fn function(&mut self, owner: &'a str, decl: &'a FnDecl) {
        let Some(body) = &decl.body else { return };
        self.owner = owner;
        self.scopes = vec![HashMap::new()];
        self.narrow.clear();
        self.raised.clear();
        self.changed.clear();
        self.current = Some(&decl.sig);
        if let Some(actor) = self.actors.get(owner).copied() {
            for field in &actor.fields {
                self.declare(&field.name, lower(&field.ty), true, field.span);
            }
            if let Some(key) = &actor.key {
                self.declare(&key.name, lower(&key.ty), false, key.span);
            }
        }
        for param in &decl.sig.params {
            self.declare(&param.name, lower(&param.ty), param.mutable, param.span);
        }
        for requires in &decl.sig.requires {
            self.narrow.insert(
                requires.path.join("."),
                requires.variants.iter().cloned().collect(),
            );
        }
        if let Some(every) = &decl.sig.every {
            let found = self.expr(every, Some(&Ty::Duration), true);
            self.expect(every.span, &found, &Ty::Duration);
        }
        if !self.stmts(body) && lower(&decl.sig.ret) != Ty::Unit {
            self.error(
                decl.sig.span,
                format!(
                    "fn {} can reach its end without returning {}",
                    decl.sig.name,
                    lower(&decl.sig.ret)
                ),
            );
        }
        for (name, span) in &decl.sig.errors {
            if !self.raised.contains(name.as_str()) {
                let message = format!(
                    "{} never fails with {name}: remove it from the signature",
                    decl.sig.name
                );
                self.error(*span, message);
            }
        }
        for param in &decl.sig.params {
            if param.mutable && !self.changed.contains(&param.name) {
                let message = format!(
                    "{} never changes {}: remove `mut`",
                    decl.sig.name, param.name
                );
                self.error(param.span, message);
            }
        }
        self.current = None;
    }

    fn block(&mut self, block: &'a [Stmt]) -> bool {
        self.scopes.push(HashMap::new());
        let diverges = self.stmts(block);
        self.leave();
        diverges
    }

    fn leave(&mut self) {
        for name in self.scopes.pop().unwrap_or_default().into_keys() {
            self.narrow.remove(&name);
            self.forget(&name);
        }
    }

    fn stmts(&mut self, block: &'a [Stmt]) -> bool {
        for (index, stmt) in block.iter().enumerate() {
            if self.stmt(stmt) {
                if let Some(next) = block.get(index + 1) {
                    self.error(
                        next.span(),
                        "unreachable: the statement before always returns or fails".to_string(),
                    );
                }
                return true;
            }
        }
        false
    }

    fn stmt(&mut self, stmt: &'a Stmt) -> bool {
        match stmt {
            Stmt::Let {
                pat,
                ty,
                value,
                otherwise,
                span,
            } => {
                let annotated = ty.as_ref().map(|ty| {
                    self.resolve(ty);
                    lower(ty)
                });
                let found = self.expr(value, annotated.as_ref(), true);
                if let Some(annotated) = &annotated {
                    self.expect(value.span, &found, annotated);
                }
                let bound = annotated.unwrap_or(found);
                match otherwise {
                    Some(block) => {
                        let saved = self.narrow.clone();
                        if !self.block(block) {
                            self.error(
                                *span,
                                "the else block of a let must return or fail".to_string(),
                            );
                        }
                        self.narrow = saved;
                    }
                    None => {
                        if let Some(witness) = missing(
                            &|ty| self.ctors(ty),
                            &[vec![self.to_p(pat, &bound)]],
                            std::slice::from_ref(&bound),
                        ) {
                            self.error(
                                pat.span(),
                                format!(
                                    "pattern does not cover {}; add `else {{ ... }}`",
                                    show(&witness[0])
                                ),
                            );
                        }
                    }
                }
                self.pattern(pat, &bound);
                if let (Pat::Bind(name, _), ExprKind::Record { fields, .. }) = (pat, &value.kind) {
                    for (field, value) in fields {
                        if let ExprKind::Name(variant) = &value.kind {
                            self.narrow.insert(
                                format!("{name}.{field}"),
                                BTreeSet::from([variant.clone()]),
                            );
                        }
                    }
                }
                false
            }
            Stmt::Assign {
                target,
                value,
                span,
            } => {
                let target_ty = self.expr(target, None, true);
                let found = self.expr(value, Some(&target_ty), true);
                self.expect(value.span, &found, &target_ty);
                let whole = match &target.kind {
                    ExprKind::Index(base, _) => base,
                    _ => target,
                };
                let Some(path) = path_of(whole) else {
                    self.error(
                        *span,
                        "can only assign to a variable or one of its fields".to_string(),
                    );
                    return false;
                };
                match self.lookup(&path[0]) {
                    Some(local) if !local.mutable => {
                        self.error(*span, format!("{} is not `mut`", path[0]));
                    }
                    None if self.consts.contains_key(path[0].as_str()) => {
                        self.error(*span, format!("{} is a const", path[0]));
                    }
                    _ => {}
                }
                self.changed.insert(path[0].clone());
                let key = path.join(".");
                self.forget(&key);
                if matches!(target.kind, ExprKind::Index(..)) {
                    self.narrow.remove(&key);
                    return false;
                }
                match self.stateful_field(&target_ty, &mut Vec::new()) {
                    Some((field, _)) if !field.is_empty() => {
                        let message = format!(
                            "cannot replace a whole {target_ty}: its field {field} declares transitions; assign fields, or bind a new name with let"
                        );
                        self.error(*span, message);
                    }
                    Some((_, state)) => {
                        let message = format!(
                            "cannot assign a {target_ty}: {state} declares transitions, so a {state} that changes must be a plain field, not inside an optional, list, map or tuple"
                        );
                        self.error(*span, message);
                    }
                    None => {}
                }
                let Some((name, transitions)) = self.transitions(&target_ty) else {
                    return false;
                };
                let ExprKind::Name(to) = &value.kind else {
                    self.narrow.remove(&key);
                    if !transitions.is_empty() {
                        self.error(
                            *span,
                            format!(
                                "assign a literal variant to {key}: {name} declares transitions"
                            ),
                        );
                    }
                    return false;
                };
                let from = self
                    .narrow
                    .get(&key)
                    .cloned()
                    .or_else(|| self.variant_names(&target_ty))
                    .unwrap_or_default();
                let undeclared: Vec<&str> = from
                    .iter()
                    .filter(|from| {
                        !transitions
                            .iter()
                            .any(|transition| transition.from == **from && transition.to == *to)
                    })
                    .map(String::as_str)
                    .collect();
                if !transitions.is_empty() && !undeclared.is_empty() {
                    let message = format!(
                        "{name} does not declare {} -> {to} ({key} may be {} here; narrow it with match or if)",
                        undeclared.join(" | "),
                        join(&from),
                    );
                    self.error(*span, message);
                }
                self.narrow.insert(key, BTreeSet::from([to.clone()]));
                false
            }
            Stmt::If {
                cond,
                then,
                otherwise,
                ..
            } => {
                let found = self.expr(cond, Some(&Ty::Bool), true);
                self.expect(cond.span, &found, &Ty::Bool);
                let (yes, no) = self.facts(cond);
                let before = self.narrow.clone();
                self.apply(&yes);
                let then_diverges = self.block(then);
                let after_then = std::mem::replace(&mut self.narrow, before);
                self.apply(&no);
                let else_diverges = otherwise.as_ref().is_some_and(|block| self.block(block));
                let after_else = std::mem::take(&mut self.narrow);
                self.narrow = merge([(then_diverges, after_then), (else_diverges, after_else)]);
                then_diverges && else_diverges
            }
            Stmt::Match {
                scrutinee,
                arms,
                span,
            } => self.match_stmt(scrutinee, arms, *span),
            Stmt::For {
                pat, iter, body, ..
            } => {
                let elem = match self.expr(iter, None, true) {
                    Ty::List(elem) => *elem,
                    Ty::Map(key, value) => Ty::Tuple(vec![*key, *value]),
                    Ty::Unknown => Ty::Unknown,
                    other => {
                        self.error(iter.span, format!("cannot iterate over {other}"));
                        Ty::Unknown
                    }
                };
                if let Some(witness) = missing(
                    &|ty| self.ctors(ty),
                    &[vec![self.to_p(pat, &elem)]],
                    std::slice::from_ref(&elem),
                ) {
                    self.error(
                        pat.span(),
                        format!("loop pattern does not cover {}", show(&witness[0])),
                    );
                }
                let before = self.narrow.clone();
                self.silent += 1;
                self.loop_body(pat, &elem, body);
                self.silent -= 1;
                let entry = merge([(false, before), (false, std::mem::take(&mut self.narrow))]);
                self.narrow = entry.clone();
                self.loop_body(pat, &elem, body);
                self.narrow = merge([(false, entry), (false, std::mem::take(&mut self.narrow))]);
                false
            }
            Stmt::Atomic { store, body, span } => {
                match self.actors.get(store.as_str()) {
                    Some(actor) if actor.kind == Kind::Store => {}
                    Some(_) => self.error(
                        *span,
                        format!("{store} is not a store: only a store can run an atomic block"),
                    ),
                    None => self.error(*span, format!("unknown store {store}")),
                }
                if self.atomic.is_some() {
                    self.error(*span, "atomic blocks do not nest".to_string());
                }
                let saved = self.atomic.replace(store);
                let diverges = self.stmts(body);
                self.atomic = saved;
                diverges
            }
            Stmt::Return { value, span } => {
                let want = self.current.map_or(Ty::Unknown, |sig| lower(&sig.ret));
                match value {
                    Some(value) => {
                        let found = self.expr(value, Some(&want), true);
                        self.expect(value.span, &found, &want);
                    }
                    None if want != Ty::Unit => {
                        self.error(*span, format!("return needs a value of type {want}"))
                    }
                    None => {}
                }
                true
            }
            Stmt::Fail {
                error, holes, span, ..
            } => {
                for hole in holes {
                    self.expr(hole, None, true);
                }
                self.raised.insert(error);
                if !self
                    .current
                    .is_some_and(|sig| sig.errors.iter().any(|(name, _)| name == error))
                {
                    let name = self.current.map_or("this fn", |sig| sig.name.as_str());
                    self.error(*span, format!("{name} does not declare `! {error}`"));
                }
                true
            }
            Stmt::Note { holes, .. } => {
                for hole in holes {
                    self.expr(hole, None, true);
                }
                false
            }
            Stmt::Loop { body, .. } => {
                let before = self.narrow.clone();
                self.silent += 1;
                self.block(body);
                self.silent -= 1;
                self.narrow = merge([(false, before), (false, std::mem::take(&mut self.narrow))]);
                self.block(body);
                true
            }
            Stmt::Wait { length, .. } => {
                let found = self.expr(length, Some(&Ty::Duration), true);
                self.expect(length.span, &found, &Ty::Duration);
                false
            }
            Stmt::Spawn(expr) | Stmt::Expr(expr) => {
                if matches!(stmt, Stmt::Spawn(_)) && matches!(expr.kind, ExprKind::Try(_)) {
                    let message = "a spawned call is not waited for: handle its errors with catch";
                    self.error(expr.span, message.to_string());
                }
                let called = match &expr.kind {
                    ExprKind::Try(inner) | ExprKind::Catch(inner, _) => &inner.kind,
                    kind => kind,
                };
                let is_call = match called {
                    ExprKind::Call {
                        callee: Callee::Fn(name),
                        ..
                    } => self.callable(name).is_some() || !name.starts_with(char::is_uppercase),
                    kind => matches!(kind, ExprKind::Call { .. }),
                };
                if !is_call {
                    self.error(
                        expr.span,
                        "this expression does nothing as a statement".to_string(),
                    );
                }
                self.expr(expr, None, false);
                false
            }
        }
    }

    fn match_stmt(&mut self, scrutinee: &'a Expr, arms: &'a [Arm], span: Span) -> bool {
        let ty = self.expr(scrutinee, None, true);
        let single = !matches!(scrutinee.kind, ExprKind::Tuple(_));
        let keys: Vec<Option<String>> = match &scrutinee.kind {
            ExprKind::Tuple(items) => items
                .iter()
                .map(|item| path_of(item).map(|path| path.join(".")))
                .collect(),
            _ => vec![path_of(scrutinee).map(|path| path.join("."))],
        };
        let before = self.narrow.clone();
        let mut sound = true;
        let mut rows: Vec<Vec<P>> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let mut ends = Vec::new();
        for arm in arms {
            self.scopes.push(HashMap::new());
            self.narrow = before.clone();
            let mut bound: Option<HashMap<String, Local>> = None;
            for pat in &arm.pats {
                let failures = self.failures;
                self.pattern(pat, &ty);
                sound &= self.failures == failures;
                let scope = self
                    .scopes
                    .last_mut()
                    .map(std::mem::take)
                    .unwrap_or_default();
                match &bound {
                    Some(first) if !same_bindings(first, &scope) => self.error(
                        pat.span(),
                        "every alternative of an arm must bind the same names with the same types"
                            .to_string(),
                    ),
                    Some(_) => {}
                    None => bound = Some(scope),
                }
                let row = vec![self.to_p(pat, &ty)];
                if sound && !useful(&|ty| self.ctors(ty), &rows, &row, std::slice::from_ref(&ty)) {
                    self.error(
                        pat.span(),
                        "unreachable pattern: earlier arms already cover it".to_string(),
                    );
                }
                rows.push(row);
            }
            if let (Some(scope), Some(top)) = (bound, self.scopes.last_mut()) {
                *top = scope;
            }
            for (index, key) in keys.iter().enumerate() {
                let Some(key) = key else { continue };
                let heads: Option<BTreeSet<String>> = arm
                    .pats
                    .iter()
                    .map(|pat| head(pat, index, single))
                    .collect();
                match heads {
                    Some(heads) => self.apply(&[Fact::Only(key.clone(), heads)]),
                    None if single => {
                        let facts: Vec<Fact> = seen
                            .iter()
                            .map(|variant| Fact::Not(key.clone(), variant.clone()))
                            .collect();
                        self.apply(&facts);
                    }
                    None => {}
                }
            }
            for pat in &arm.pats {
                if let Pat::Ctor(name, subs, _) = pat {
                    if subs
                        .iter()
                        .all(|sub| matches!(sub, Pat::Wild(_) | Pat::Bind(..)))
                    {
                        seen.push(name.clone());
                    }
                }
            }
            let diverges = self.stmts(&arm.body);
            self.leave();
            ends.push((diverges, std::mem::take(&mut self.narrow)));
        }
        if sound {
            if let Some(witness) = missing(&|ty| self.ctors(ty), &rows, std::slice::from_ref(&ty)) {
                self.error(
                    span,
                    format!(
                        "match is not exhaustive: {} is not handled",
                        show(&witness[0])
                    ),
                );
            }
        }
        let diverges = !arms.is_empty() && ends.iter().all(|(diverges, _)| *diverges);
        self.narrow = if arms.is_empty() { before } else { merge(ends) };
        diverges
    }

    fn loop_body(&mut self, pat: &'a Pat, elem: &Ty, body: &'a [Stmt]) {
        self.scopes.push(HashMap::new());
        self.pattern(pat, elem);
        self.stmts(body);
        self.leave();
    }

    fn pattern(&mut self, pat: &'a Pat, ty: &Ty) {
        match pat {
            Pat::Wild(_) => {}
            Pat::Bind(name, span) => self.declare(name, ty.clone(), true, *span),
            Pat::Bool(_, span) => self.expect(*span, &Ty::Bool, ty),
            Pat::Tuple(subs, span) => match ty {
                Ty::Tuple(items) if items.len() == subs.len() => {
                    for (sub, item) in subs.iter().zip(items) {
                        self.pattern(sub, item);
                    }
                }
                _ => {
                    if *ty != Ty::Unknown {
                        self.error(
                            *span,
                            format!("a tuple pattern of {} does not match {ty}", subs.len()),
                        );
                    }
                    subs.iter().for_each(|sub| self.pattern(sub, &Ty::Unknown));
                }
            },
            Pat::Ctor(name, subs, span) => {
                self.typed.insert(*span, ty.clone());
                let fields = self
                    .ctors(ty)
                    .and_then(|all| all.into_iter().find(|(found, _)| found == name))
                    .map(|(_, fields)| fields);
                match fields {
                    Some(fields) if subs.is_empty() || subs.len() == fields.len() => {
                        for (sub, field) in subs.iter().zip(&fields) {
                            self.pattern(sub, field);
                        }
                    }
                    found => {
                        match found {
                            Some(fields) => self.error(
                                *span,
                                format!(
                                    "{name} has {} fields, the pattern has {}",
                                    fields.len(),
                                    subs.len()
                                ),
                            ),
                            None if *ty != Ty::Unknown => {
                                self.error(*span, format!("{name} is not a case of {ty}"))
                            }
                            None => {}
                        }
                        subs.iter().for_each(|sub| self.pattern(sub, &Ty::Unknown));
                    }
                }
            }
        }
    }

    fn to_p(&self, pat: &Pat, ty: &Ty) -> P {
        match (pat, ty) {
            (Pat::Bool(value, _), Ty::Bool) => P::Ctor(value.to_string(), Vec::new()),
            (Pat::Tuple(subs, _), Ty::Tuple(items)) if items.len() == subs.len() => P::Ctor(
                "()".to_string(),
                subs.iter()
                    .zip(items)
                    .map(|(sub, item)| self.to_p(sub, item))
                    .collect(),
            ),
            (Pat::Ctor(name, subs, _), _) => {
                let Some((_, fields)) = self
                    .ctors(ty)
                    .and_then(|all| all.into_iter().find(|(found, _)| found == name))
                else {
                    return P::Wild;
                };
                let args = match subs.len() == fields.len() {
                    true => subs
                        .iter()
                        .zip(&fields)
                        .map(|(sub, field)| self.to_p(sub, field))
                        .collect(),
                    false => vec![P::Wild; fields.len()],
                };
                P::Ctor(name.clone(), args)
            }
            _ => P::Wild,
        }
    }

    fn ctors(&self, ty: &Ty) -> Option<Vec<(String, Vec<Ty>)>> {
        match ty {
            Ty::Bool => Some(vec![
                ("true".to_string(), Vec::new()),
                ("false".to_string(), Vec::new()),
            ]),
            Ty::Opt(inner) => Some(vec![
                ("None".to_string(), Vec::new()),
                ("Some".to_string(), vec![(**inner).clone()]),
            ]),
            Ty::Tuple(items) => Some(vec![("()".to_string(), items.clone())]),
            Ty::Named(name) => match &self.types.get(name.as_str())?.body {
                TypeBody::Sum { variants, .. } => Some(
                    variants
                        .iter()
                        .map(|variant| {
                            (
                                variant.name.clone(),
                                variant
                                    .fields
                                    .iter()
                                    .map(|field| lower(&field.ty))
                                    .collect(),
                            )
                        })
                        .collect(),
                ),
                _ => None,
            },
            _ => None,
        }
    }

    fn expr(&mut self, expr: &'a Expr, expected: Option<&Ty>, used: bool) -> Ty {
        let ty = self.infer(expr, expected, used);
        self.typed.insert(expr.span, ty.clone());
        ty
    }

    fn infer(&mut self, expr: &'a Expr, expected: Option<&Ty>, used: bool) -> Ty {
        match &expr.kind {
            ExprKind::Int => Ty::Int,
            ExprKind::Dur => Ty::Duration,
            ExprKind::Str(holes) => {
                for hole in holes {
                    self.expr(hole, None, true);
                }
                Ty::Str
            }
            ExprKind::Bool => Ty::Bool,
            ExprKind::Var(name) => {
                if let Some(local) = self.lookup(name) {
                    let (ty, span) = (local.ty.clone(), local.span);
                    self.binds.insert(expr.span, span);
                    return ty;
                }
                if let Some(ty) = self.consts.get(name.as_str()) {
                    self.mentioned.insert(name.clone());
                    return ty.clone();
                }
                self.error(expr.span, format!("unknown name {name}"));
                Ty::Unknown
            }
            ExprKind::Name(name) => self.construct(name, &[], expected, expr.span),
            ExprKind::Field(base, field) => {
                let base_ty = self.expr(base, None, true);
                self.field_ty(&base_ty, field).unwrap_or_else(|| {
                    match &base_ty {
                        Ty::Unknown => {}
                        Ty::Opt(_) => self.error(expr.span, format!("{base_ty} may be None: unwrap it with `let Some(x) = ... else {{ ... }}` or match")),
                        _ => self.error(expr.span, format!("{base_ty} has no field {field}")),
                    }
                    Ty::Unknown
                })
            }
            ExprKind::Index(base, index) => {
                let (key, value) = match self.expr(base, None, true) {
                    Ty::List(elem) => (Ty::Int, *elem),
                    Ty::Map(key, value) => (*key, Ty::Opt(value)),
                    Ty::Unknown => (Ty::Unknown, Ty::Unknown),
                    other => {
                        self.error(base.span, format!("cannot index {other}"));
                        (Ty::Unknown, Ty::Unknown)
                    }
                };
                let found = self.expr(index, Some(&key), true);
                self.expect(index.span, &found, &key);
                value
            }
            ExprKind::Call { callee, .. } => {
                let (ty, errors) = self.call(expr, expected);
                if !errors.is_empty() {
                    let message = format!(
                        "{} can fail with {}: add `?` to propagate or `catch {{ ... }}` to handle",
                        callee.name(),
                        names(errors)
                    );
                    self.error(expr.span, message);
                }
                ty
            }
            ExprKind::Record { name, fields } => {
                let Some(TypeBody::Record(declared)) = self
                    .types
                    .get(name.as_str())
                    .copied()
                    .map(|decl| &decl.body)
                else {
                    self.error(expr.span, format!("{name} is not a record type"));
                    fields
                        .iter()
                        .for_each(|(_, value)| drop(self.expr(value, None, true)));
                    return Ty::Unknown;
                };
                for (field, value) in fields {
                    let want = declared
                        .iter()
                        .find(|declared| declared.name == *field)
                        .map(|declared| lower(&declared.ty));
                    let found = self.expr(value, want.as_ref(), true);
                    match want {
                        Some(want) => self.expect(value.span, &found, &want),
                        None => self.error(value.span, format!("{name} has no field {field}")),
                    }
                }
                let absent: Vec<&str> = declared
                    .iter()
                    .filter(|declared| {
                        !matches!(declared.ty, TypeExpr::Opt(_))
                            && !fields.iter().any(|(field, _)| *field == declared.name)
                    })
                    .map(|declared| declared.name.as_str())
                    .collect();
                if !absent.is_empty() {
                    self.error(
                        expr.span,
                        format!("{name} is missing {}", absent.join(", ")),
                    );
                }
                Ty::Named(name.clone())
            }
            ExprKind::List(items) => {
                let mut elem = match expected {
                    Some(Ty::List(elem)) => Some((**elem).clone()),
                    _ => None,
                };
                for item in items {
                    let found = self.expr(item, elem.as_ref(), true);
                    match &elem {
                        Some(elem) => self.expect(item.span, &found, elem),
                        None => elem = Some(found),
                    }
                }
                Ty::List(Box::new(elem.unwrap_or(Ty::Unknown)))
            }
            ExprKind::Filter { pat, list, cond } => {
                let element = match self.expr(list, None, true) {
                    Ty::List(element) => *element,
                    Ty::Map(key, value) => Ty::Tuple(vec![*key, *value]),
                    Ty::Unknown => Ty::Unknown,
                    other => {
                        self.error(list.span, format!("cannot pick from {other}"));
                        Ty::Unknown
                    }
                };
                self.scopes.push(HashMap::new());
                self.pattern(pat, &element);
                let found = self.expr(cond, Some(&Ty::Bool), true);
                self.expect(cond.span, &found, &Ty::Bool);
                self.leave();
                Ty::List(Box::new(element))
            }
            ExprKind::Tuple(items) => {
                let wants = match expected {
                    Some(Ty::Tuple(wants)) if wants.len() == items.len() => wants.as_slice(),
                    _ => &[],
                };
                Ty::Tuple(
                    items
                        .iter()
                        .enumerate()
                        .map(|(index, item)| self.expr(item, wants.get(index), true))
                        .collect(),
                )
            }
            ExprKind::Not(inner) => {
                let found = self.expr(inner, Some(&Ty::Bool), true);
                self.expect(inner.span, &found, &Ty::Bool);
                Ty::Bool
            }
            ExprKind::Binary(op, left, right) => self.binary(*op, left, right, expr.span),
            ExprKind::Try(inner) => {
                let ExprKind::Call { callee, .. } = &inner.kind else {
                    self.error(expr.span, "`?` applies to a call".to_string());
                    return self.expr(inner, expected, used);
                };
                let (ty, errors) = self.call(inner, expected);
                if errors.is_empty() {
                    self.error(
                        expr.span,
                        format!("{} cannot fail: remove `?`", callee.name()),
                    );
                }
                self.raised
                    .extend(errors.iter().map(|(name, _)| name.as_str()));
                let declared: &[(String, Span)] =
                    self.current.map_or(&[], |sig| sig.errors.as_slice());
                let extra: Vec<&str> = errors
                    .iter()
                    .map(|(name, _)| name.as_str())
                    .filter(|name| !declared.iter().any(|(declared, _)| declared == name))
                    .collect();
                if !extra.is_empty() {
                    let caller = self.current.map_or("this context", |sig| sig.name.as_str());
                    self.error(
                        expr.span,
                        format!(
                            "{} can fail with {}, which {caller} does not declare",
                            callee.name(),
                            extra.join(", ")
                        ),
                    );
                }
                ty
            }
            ExprKind::Catch(inner, arms) => {
                let ExprKind::Call { callee, .. } = &inner.kind else {
                    self.error(expr.span, "`catch` applies to a call".to_string());
                    return self.expr(inner, expected, used);
                };
                let (ty, errors) = self.call(inner, expected);
                if errors.is_empty() {
                    self.error(
                        expr.span,
                        format!("{} cannot fail: remove `catch`", callee.name()),
                    );
                }
                let mut remaining: Vec<&str> =
                    errors.iter().map(|(name, _)| name.as_str()).collect();
                let mut ends = vec![(false, self.narrow.clone())];
                let before = self.narrow.clone();
                for arm in arms {
                    if arm.errors.is_empty() {
                        if remaining.is_empty() && !errors.is_empty() {
                            self.error(
                                arm.span,
                                "unreachable catch arm: every error is already handled".to_string(),
                            );
                        }
                        remaining.clear();
                    }
                    for name in &arm.errors {
                        if !errors.iter().any(|(declared, _)| declared == name) {
                            self.error(
                                arm.span,
                                format!("{} cannot fail with {name}", callee.name()),
                            );
                        } else if !remaining.contains(&name.as_str()) {
                            self.error(arm.span, format!("{name} is already handled"));
                        }
                        remaining.retain(|left| left != name);
                    }
                    self.narrow = before.clone();
                    let diverges = self.block(&arm.body);
                    if !diverges && used && ty != Ty::Unit {
                        self.error(
                            arm.span,
                            "this catch arm must return or fail, because the call's result is used"
                                .to_string(),
                        );
                    }
                    ends.push((diverges, std::mem::take(&mut self.narrow)));
                }
                if !remaining.is_empty() {
                    self.error(
                        expr.span,
                        format!("catch does not handle {}", remaining.join(", ")),
                    );
                }
                self.narrow = merge(ends);
                ty
            }
        }
    }

    fn callable(&self, name: &str) -> Option<(&'a str, &'a FnDecl)> {
        let sibling = self
            .actors
            .get(self.owner)
            .copied()
            .and_then(|decl| decl.methods.iter().find(|found| found.sig.name == name));
        match sibling {
            Some(decl) => Some((self.owner, decl)),
            None => self.fns.get(name).copied().map(|decl| ("", decl)),
        }
    }

    fn call(&mut self, expr: &'a Expr, expected: Option<&Ty>) -> (Ty, &'a [(String, Span)]) {
        let ExprKind::Call { callee, on, args } = &expr.kind else {
            return (Ty::Unknown, &[]);
        };
        let (sig, key, target, has_body): (&'a Sig, FnKey<'a>, Option<&'a str>, bool) = match callee
        {
            Callee::Method(actor, method) => {
                let Some(decl) = self.actors.get(actor.as_str()).copied() else {
                    self.error(expr.span, format!("unknown component {actor}"));
                    return (self.skip(args), &[]);
                };
                let Some(found) = decl.methods.iter().find(|found| found.sig.name == *method)
                else {
                    self.error(expr.span, format!("{actor} has no fn {method}"));
                    return (self.skip(args), &[]);
                };
                if decl.name != self.owner && found.body.is_some() && !found.entry {
                    let message = format!(
                        "{actor}.{method} is not `entry`: another component can only call entry fns"
                    );
                    self.error(expr.span, message);
                }
                self.keyed(decl, on.as_deref(), expr.span, method);
                let key = (decl.name.as_str(), found.sig.name.as_str());
                let target = Some(decl.name.as_str()).filter(|name| *name != self.owner);
                (&found.sig, key, target, found.body.is_some())
            }
            Callee::Fn(name) => match self.callable(name) {
                Some((owner, decl)) => {
                    let key = (owner, decl.sig.name.as_str());
                    (&decl.sig, key, None, decl.body.is_some())
                }
                None if ["count", "any", "first"].contains(&name.as_str()) && args.len() == 1 => {
                    let element = match self.expr(&args[0], None, true) {
                        Ty::List(element) => *element,
                        Ty::Map(key, value) => Ty::Tuple(vec![*key, *value]),
                        Ty::Unknown => Ty::Unknown,
                        other => {
                            self.error(
                                args[0].span,
                                format!("{name} needs a list or a map, found {other}"),
                            );
                            Ty::Unknown
                        }
                    };
                    let ty = match name.as_str() {
                        "count" => Ty::Int,
                        "any" => Ty::Bool,
                        _ => Ty::Opt(Box::new(element)),
                    };
                    return (ty, &[]);
                }
                None => return (self.construct(name, args, expected, expr.span), &[]),
            },
        };
        let touched: BTreeSet<&str> = self
            .effects
            .get(&key)
            .into_iter()
            .flatten()
            .copied()
            .chain(target)
            .collect();
        if let Some(store) = self.atomic {
            if self.transactional.contains(&key) {
                let message = format!(
                    "{} opens its own atomic block, and atomic blocks do not nest (called inside `atomic {store}`)",
                    callee.name()
                );
                self.error(expr.span, message);
            }
            let outside: Vec<&str> = touched
                .into_iter()
                .filter(|actor| *actor != store)
                .collect();
            if !outside.is_empty() {
                let message = format!(
                    "{} reaches {} inside `atomic {store}`: move it before or after the transaction",
                    callee.name(),
                    outside.join(", ")
                );
                self.error(expr.span, message);
            }
        }
        if args.len() != sig.params.len() {
            self.error(
                expr.span,
                format!(
                    "{} takes {} arguments, found {}",
                    callee.name(),
                    sig.params.len(),
                    args.len()
                ),
            );
        }
        let mut stale = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            let Some(param) = sig.params.get(index) else {
                self.expr(arg, None, true);
                continue;
            };
            let want = lower(&param.ty);
            let found = self.expr(arg, Some(&want), true);
            self.expect(arg.span, &found, &want);
            if !param.mutable {
                continue;
            }
            match path_of(arg) {
                Some(path) => {
                    let fixed = match self.lookup(&path[0]) {
                        Some(local) => !local.mutable,
                        None => self.consts.contains_key(path[0].as_str()),
                    };
                    if fixed {
                        self.error(
                            arg.span,
                            format!("{} is not `mut`, but {} changes it", path[0], callee.name()),
                        );
                    }
                    self.changed.insert(path[0].clone());
                    stale.push(path.join("."));
                }
                None => self.error(
                    arg.span,
                    format!("{} changes this argument: pass a variable", callee.name()),
                ),
            }
        }
        for requires in &sig.requires {
            let arg = sig
                .params
                .iter()
                .position(|param| param.name == requires.path[0])
                .and_then(|index| args.get(index));
            let Some(arg) = arg else { continue };
            let Some(mut path) = path_of(arg) else {
                self.error(
                    arg.span,
                    format!(
                        "{} requires {} in {}: pass a variable so it can be checked",
                        callee.name(),
                        requires.path.join("."),
                        requires.variants.join(" | ")
                    ),
                );
                continue;
            };
            path.extend(requires.path[1..].iter().cloned());
            let key = path.join(".");
            let possible = self
                .narrow
                .get(&key)
                .cloned()
                .or_else(|| self.path_ty(&path).and_then(|ty| self.variant_names(&ty)))
                .unwrap_or_default();
            let outside: Vec<&str> = possible
                .iter()
                .filter(|variant| !requires.variants.contains(*variant))
                .map(String::as_str)
                .collect();
            if !outside.is_empty() {
                let message = format!(
                    "{} requires {key} in {}, but it may be {} here",
                    callee.name(),
                    requires.variants.join(" | "),
                    outside.join(" | ")
                );
                self.error(arg.span, message);
            }
        }
        for key in stale {
            self.narrow.remove(&key);
            self.forget(&key);
        }
        let own = self.actors.get(self.owner).copied().filter(|_| has_body);
        for field in own.iter().flat_map(|own| &own.fields) {
            self.narrow.remove(&field.name);
            self.forget(&field.name);
        }
        (lower(&sig.ret), &sig.errors)
    }

    fn keyed(&mut self, decl: &'a ActorDecl, on: Option<&'a Expr>, span: Span, method: &str) {
        let key = decl
            .key
            .as_ref()
            .map(|key| (key.name.as_str(), lower(&key.ty)));
        match (key, on) {
            (Some((_, want)), Some(on)) => {
                let found = self.expr(on, Some(&want), true);
                self.expect(on.span, &found, &want);
            }
            (Some((name, want)), None) => {
                let own = self.actors.get(self.owner).and_then(|own| own.key.as_ref());
                if !own.is_some_and(|own| lower(&own.ty) == want) {
                    let message = format!(
                        "{0} is per {name}: say which one with {0}[{name}].{method}(...)",
                        decl.name
                    );
                    self.error(span, message);
                }
            }
            (None, Some(on)) => {
                self.expr(on, None, true);
                let message = format!("{} is not per anything: drop the [...]", decl.name);
                self.error(on.span, message);
            }
            (None, None) => {}
        }
    }

    fn skip(&mut self, args: &'a [Expr]) -> Ty {
        for arg in args {
            self.expr(arg, None, true);
        }
        Ty::Unknown
    }

    fn construct(&mut self, name: &str, args: &'a [Expr], expected: Option<&Ty>, span: Span) -> Ty {
        let inner = match expected {
            Some(Ty::Opt(inner)) => Some(&**inner),
            other => other,
        };
        if name == "None" || name == "Some" {
            let found = match (name, args) {
                ("Some", [arg]) => self.expr(arg, inner, true),
                ("None", []) => inner.cloned().unwrap_or(Ty::Unknown),
                _ => {
                    self.error(
                        span,
                        format!(
                            "{name} takes {} arguments",
                            if name == "Some" { 1 } else { 0 }
                        ),
                    );
                    self.skip(args)
                }
            };
            return Ty::Opt(Box::new(found));
        }
        let owners = self.variants.get(name).cloned().unwrap_or_default();
        let owner = match inner {
            Some(Ty::Named(wanted)) if owners.contains(&wanted.as_str()) => wanted.as_str(),
            _ if owners.len() == 1 => owners[0],
            _ => {
                let message = match owners.is_empty() {
                    true => format!("unknown name {name}"),
                    false => format!(
                        "{name} is a variant of {}: the type is not known here, annotate it",
                        owners.join(" and ")
                    ),
                };
                self.error(span, message);
                return self.skip(args);
            }
        };
        let fields = self
            .ctors(&Ty::Named(owner.to_string()))
            .and_then(|all| all.into_iter().find(|(found, _)| found == name))
            .map_or(Vec::new(), |(_, fields)| fields);
        if fields.len() != args.len() {
            self.error(
                span,
                format!(
                    "{name} takes {} arguments, found {}",
                    fields.len(),
                    args.len()
                ),
            );
        }
        for (index, arg) in args.iter().enumerate() {
            let found = self.expr(arg, fields.get(index), true);
            if let Some(want) = fields.get(index) {
                self.expect(arg.span, &found, want);
            }
        }
        Ty::Named(owner.to_string())
    }

    fn binary(&mut self, op: BinOp, left: &'a Expr, right: &'a Expr, span: Span) -> Ty {
        if matches!(op, BinOp::And | BinOp::Or) {
            for side in [left, right] {
                let found = self.expr(side, Some(&Ty::Bool), true);
                self.expect(side.span, &found, &Ty::Bool);
            }
            return Ty::Bool;
        }
        let left_ty = self.expr(left, None, true);
        let right_ty = self.expr(right, Some(&left_ty), true);
        if left_ty == Ty::Unknown || right_ty == Ty::Unknown {
            return if matches!(op, BinOp::Add | BinOp::Sub) {
                Ty::Unknown
            } else {
                Ty::Bool
            };
        }
        let result = match (op, &left_ty, &right_ty) {
            (BinOp::Eq | BinOp::Ne, _, _) => (compatible(&right_ty, &left_ty)
                || compatible(&left_ty, &right_ty))
            .then_some(Ty::Bool),
            (
                BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge,
                Ty::Int | Ty::Time | Ty::Duration,
                _,
            ) => (left_ty == right_ty).then_some(Ty::Bool),
            (BinOp::Add | BinOp::Sub, Ty::Int, Ty::Int) => Some(Ty::Int),
            (BinOp::Add | BinOp::Sub, Ty::Duration, Ty::Duration) => Some(Ty::Duration),
            (BinOp::Add | BinOp::Sub, Ty::Time, Ty::Duration) => Some(Ty::Time),
            (BinOp::Sub, Ty::Time, Ty::Time) => Some(Ty::Duration),
            (BinOp::Add, Ty::List(_), Ty::List(_))
                if compatible(&right_ty, &left_ty) || compatible(&left_ty, &right_ty) =>
            {
                Some(left_ty.clone())
            }
            _ => None,
        };
        result.unwrap_or_else(|| {
            self.error(
                span,
                format!("this operator does not apply to {left_ty} and {right_ty}"),
            );
            Ty::Unknown
        })
    }

    fn facts(&self, cond: &Expr) -> (Vec<Fact>, Vec<Fact>) {
        match &cond.kind {
            ExprKind::Not(inner) => {
                let (yes, no) = self.facts(inner);
                (no, yes)
            }
            ExprKind::Binary(BinOp::And, left, right) => {
                let (mut yes, _) = self.facts(left);
                yes.extend(self.facts(right).0);
                (yes, Vec::new())
            }
            ExprKind::Binary(BinOp::Or, left, right) => {
                let (_, mut no) = self.facts(left);
                no.extend(self.facts(right).1);
                (Vec::new(), no)
            }
            ExprKind::Binary(op @ (BinOp::Eq | BinOp::Ne), left, right) => {
                let (Some(path), ExprKind::Name(variant)) = (path_of(left), &right.kind) else {
                    return (Vec::new(), Vec::new());
                };
                let key = path.join(".");
                let only = vec![Fact::Only(key.clone(), BTreeSet::from([variant.clone()]))];
                let not = vec![Fact::Not(key, variant.clone())];
                if *op == BinOp::Eq {
                    (only, not)
                } else {
                    (not, only)
                }
            }
            _ => (Vec::new(), Vec::new()),
        }
    }

    fn apply(&mut self, facts: &[Fact]) {
        for fact in facts {
            let (Fact::Only(key, _) | Fact::Not(key, _)) = fact;
            let path: Vec<String> = key.split('.').map(str::to_string).collect();
            let Some(all) = self.path_ty(&path).and_then(|ty| self.variant_names(&ty)) else {
                continue;
            };
            let current = self.narrow.remove(key).unwrap_or(all);
            let next = match fact {
                Fact::Only(_, only) => current.intersection(only).cloned().collect(),
                Fact::Not(_, variant) => current
                    .into_iter()
                    .filter(|found| found != variant)
                    .collect(),
            };
            self.narrow.insert(key.clone(), next);
        }
    }

    fn transitions(&self, ty: &Ty) -> Option<(&'a str, &'a [Transition])> {
        let Ty::Named(name) = ty else { return None };
        let decl = self.types.get(name.as_str()).copied()?;
        match &decl.body {
            TypeBody::Sum { transitions, .. } => Some((decl.name.as_str(), transitions.as_slice())),
            _ => None,
        }
    }

    fn stateful_field(&self, ty: &Ty, seen: &mut Vec<String>) -> Option<(String, String)> {
        match ty {
            Ty::Opt(inner) | Ty::List(inner) => self.held(inner, seen),
            Ty::Map(key, value) => self.held(key, seen).or_else(|| self.held(value, seen)),
            Ty::Tuple(items) => items.iter().find_map(|item| self.held(item, seen)),
            Ty::Named(name) if !seen.contains(name) => {
                seen.push(name.clone());
                let fields: Vec<(String, &Field)> =
                    match &self.types.get(name.as_str()).copied()?.body {
                        TypeBody::Record(fields) => {
                            fields.iter().map(|field| (String::new(), field)).collect()
                        }
                        TypeBody::Sum { variants, .. } => variants
                            .iter()
                            .flat_map(|variant| {
                                let inside = format!("{}.", variant.name);
                                variant
                                    .fields
                                    .iter()
                                    .map(move |field| (inside.clone(), field))
                            })
                            .collect(),
                        TypeBody::Opaque => Vec::new(),
                    };
                fields.into_iter().find_map(|(variant, field)| {
                    let (inner, state) = self.held(&lower(&field.ty), seen)?;
                    let path = match inner.as_str() {
                        "" => format!("{variant}{}", field.name),
                        inner => format!("{variant}{}.{inner}", field.name),
                    };
                    Some((path, state))
                })
            }
            _ => None,
        }
    }

    fn held(&self, ty: &Ty, seen: &mut Vec<String>) -> Option<(String, String)> {
        match self.transitions(ty) {
            Some((state, transitions)) if !transitions.is_empty() => {
                Some((String::new(), state.to_string()))
            }
            _ => self.stateful_field(ty, seen),
        }
    }

    fn variant_names(&self, ty: &Ty) -> Option<BTreeSet<String>> {
        let Ty::Named(name) = ty else { return None };
        match &self.types.get(name.as_str())?.body {
            TypeBody::Sum { variants, .. } => Some(
                variants
                    .iter()
                    .map(|variant| variant.name.clone())
                    .collect(),
            ),
            _ => None,
        }
    }

    fn field_ty(&self, ty: &Ty, field: &str) -> Option<Ty> {
        let Ty::Named(name) = ty else { return None };
        match &self.types.get(name.as_str())?.body {
            TypeBody::Record(fields) => fields
                .iter()
                .find(|found| found.name == field)
                .map(|found| lower(&found.ty)),
            _ => None,
        }
    }

    fn path_ty(&self, path: &[String]) -> Option<Ty> {
        let root = self.lookup(&path[0])?.ty.clone();
        path[1..]
            .iter()
            .try_fold(root, |ty, field| self.field_ty(&ty, field))
    }

    fn lookup(&self, name: &str) -> Option<&Local> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    fn declare(&mut self, name: &str, ty: Ty, mutable: bool, span: Span) {
        self.narrow.remove(name);
        self.forget(name);
        self.typed.insert(span, ty.clone());
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), Local { ty, mutable, span });
        }
    }

    fn forget(&mut self, key: &str) {
        let prefix = format!("{key}.");
        self.narrow.retain(|found, _| !found.starts_with(&prefix));
    }

    fn expect(&mut self, span: Span, found: &Ty, want: &Ty) {
        if !compatible(found, want) {
            self.error(span, format!("expected {want}, found {found}"));
        }
    }

    fn error(&mut self, span: Span, message: String) {
        self.failures += 1;
        if self.silent == 0 {
            self.diags.push(Diag {
                span,
                message,
                warning: false,
            });
        }
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ty::Bool => write!(f, "Bool"),
            Ty::Int => write!(f, "Int"),
            Ty::Str => write!(f, "Str"),
            Ty::Time => write!(f, "Time"),
            Ty::Duration => write!(f, "Duration"),
            Ty::Unit => write!(f, "()"),
            Ty::Named(name) => write!(f, "{name}"),
            Ty::Opt(inner) => write!(f, "{inner}?"),
            Ty::List(inner) => write!(f, "[{inner}]"),
            Ty::Map(key, value) => write!(f, "{{{key}: {value}}}"),
            Ty::Tuple(items) => write!(
                f,
                "({})",
                items
                    .iter()
                    .map(Ty::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Ty::Unknown => write!(f, "?"),
        }
    }
}

fn mentions(expr: &Expr, names: &[&str]) -> bool {
    let mut found = false;
    walk_expr(expr, &mut |node| {
        if let Node::Expr(Expr {
            kind: ExprKind::Var(name),
            ..
        }) = node
        {
            found |= names.contains(&name.as_str());
        }
    });
    found
}

fn bodies(file: &File) -> impl Iterator<Item = (&str, &FnDecl)> {
    let methods = file.actors.iter().flat_map(|actor| {
        actor
            .methods
            .iter()
            .map(move |decl| (actor.name.as_str(), decl))
    });
    file.fns.iter().map(|decl| ("", decl)).chain(methods)
}

fn effects<'a>(
    file: &'a File,
    used: &mut HashSet<FnKey<'a>>,
    transactional: &mut HashSet<FnKey<'a>>,
) -> HashMap<FnKey<'a>, BTreeSet<&'a str>> {
    let sibling = |owner: &str, name: &str| {
        bodies(file)
            .any(|(found, decl)| !owner.is_empty() && found == owner && decl.sig.name == name)
    };
    let mut reached: HashMap<FnKey, BTreeSet<&str>> = HashMap::new();
    let mut calls: Vec<(FnKey, FnKey)> = Vec::new();
    for (owner, decl) in bodies(file) {
        let caller = (owner, decl.sig.name.as_str());
        let actors = reached.entry(caller).or_default();
        walk_block(
            decl.body.as_deref().unwrap_or(&[]),
            &mut |node| match node {
                Node::Stmt(Stmt::Atomic { .. }) => {
                    transactional.insert(caller);
                }
                Node::Expr(Expr {
                    kind: ExprKind::Call { callee, .. },
                    ..
                }) => {
                    let callee = match callee {
                        Callee::Method(actor, method) => {
                            if actor != owner {
                                actors.insert(actor.as_str());
                            }
                            (actor.as_str(), method.as_str())
                        }
                        Callee::Fn(name) if sibling(owner, name) => (owner, name.as_str()),
                        Callee::Fn(name) => ("", name.as_str()),
                    };
                    calls.push((caller, callee));
                    used.insert(callee);
                }
                _ => {}
            },
        );
    }
    loop {
        let mut changed = false;
        for (caller, callee) in &calls {
            let extra: Vec<&str> = reached
                .get(callee)
                .map_or(Vec::new(), |set| set.iter().copied().collect());
            let own = reached.entry(*caller).or_default();
            for actor in extra {
                changed |= own.insert(actor);
            }
            changed |= transactional.contains(callee) && transactional.insert(*caller);
        }
        if !changed {
            return reached;
        }
    }
}

fn join(set: &BTreeSet<String>) -> String {
    set.iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" | ")
}

fn merge(ends: impl IntoIterator<Item = (bool, Narrow)>) -> Narrow {
    let mut live = ends
        .into_iter()
        .filter(|(diverges, _)| !diverges)
        .map(|(_, narrow)| narrow);
    let Some(mut merged) = live.next() else {
        return Narrow::new();
    };
    for narrow in live {
        merged.retain(|key, _| narrow.contains_key(key));
        for (key, set) in narrow {
            if let Some(found) = merged.get_mut(&key) {
                found.extend(set);
            }
        }
    }
    merged
}

fn same_bindings(first: &HashMap<String, Local>, other: &HashMap<String, Local>) -> bool {
    first.len() == other.len()
        && first
            .iter()
            .all(|(name, local)| other.get(name).is_some_and(|found| found.ty == local.ty))
}

fn head(pat: &Pat, index: usize, single: bool) -> Option<String> {
    let pat = match pat {
        Pat::Tuple(subs, _) if !single => subs.get(index)?,
        pat if single => pat,
        _ => return None,
    };
    match pat {
        Pat::Ctor(name, _, _) => Some(name.clone()),
        _ => None,
    }
}

fn names(errors: &[(String, Span)]) -> String {
    errors
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn compatible(found: &Ty, want: &Ty) -> bool {
    match (found, want) {
        (Ty::Unknown, _) | (_, Ty::Unknown) => true,
        (found, want) if found == want => true,
        (Ty::Opt(found), Ty::Opt(want)) => compatible(found, want),
        (found, Ty::Opt(want)) => compatible(found, want),
        (Ty::List(found), Ty::List(want)) => compatible(found, want),
        (Ty::Map(found_key, found_value), Ty::Map(want_key, want_value)) => {
            compatible(found_key, want_key) && compatible(found_value, want_value)
        }
        (Ty::Tuple(found), Ty::Tuple(want)) => {
            found.len() == want.len()
                && found
                    .iter()
                    .zip(want)
                    .all(|(found, want)| compatible(found, want))
        }
        _ => false,
    }
}

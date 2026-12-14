use crate::lex::Span;

#[derive(Default)]
pub struct File {
    pub imports: Vec<(String, Span)>,
    pub types: Vec<TypeDecl>,
    pub errors: Vec<(String, Span)>,
    pub actors: Vec<ActorDecl>,
    pub consts: Vec<ConstDecl>,
    pub fns: Vec<FnDecl>,
}

pub struct Reference {
    pub target: String,
    pub span: Span,
}

pub struct TypeDecl {
    pub name: String,
    pub body: TypeBody,
    pub span: Span,
    pub references: Vec<Reference>,
}

pub enum TypeBody {
    Opaque,
    Record(Vec<Field>),
    Sum {
        variants: Vec<Variant>,
        transitions: Vec<Transition>,
    },
}

pub struct Field {
    pub name: String,
    pub ty: TypeExpr,
    pub span: Span,
}

pub struct Variant {
    pub name: String,
    pub fields: Vec<Field>,
    pub span: Span,
}

pub struct Transition {
    pub from: String,
    pub to: String,
    pub span: Span,
}

#[derive(Clone)]
pub enum TypeExpr {
    Named(String, Span),
    Opt(Box<TypeExpr>),
    List(Box<TypeExpr>),
    Map(Box<TypeExpr>, Box<TypeExpr>),
    Tuple(Vec<TypeExpr>),
    Unit,
}

pub struct ActorDecl {
    pub name: String,
    pub kind: Kind,
    pub key: Option<Param>,
    pub guard: Option<(String, Span)>,
    pub fields: Vec<StateField>,
    pub methods: Vec<FnDecl>,
    pub span: Span,
    pub repeats: Vec<Span>,
    pub references: Vec<Reference>,
}

pub struct StateField {
    pub name: String,
    pub ty: TypeExpr,
    pub saved: bool,
    pub span: Span,
    pub references: Vec<Reference>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Actor,
    Store,
    Client,
    Service,
}

pub struct ConstDecl {
    pub name: String,
    pub value: Expr,
    pub span: Span,
}

pub struct FnDecl {
    pub sig: Sig,
    pub entry: bool,
    pub open: bool,
    pub body: Option<Block>,
    pub references: Vec<Reference>,
}

pub struct Sig {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: TypeExpr,
    pub errors: Vec<(String, Span)>,
    pub requires: Vec<Requires>,
    pub every: Option<Expr>,
    pub span: Span,
}

#[derive(Clone)]
pub struct Param {
    pub name: String,
    pub ty: TypeExpr,
    pub mutable: bool,
    pub span: Span,
}

pub struct Requires {
    pub path: Vec<String>,
    pub variants: Vec<String>,
    pub span: Span,
}

pub type Block = Vec<Stmt>;

pub enum Stmt {
    Let {
        pat: Pat,
        ty: Option<TypeExpr>,
        value: Expr,
        otherwise: Option<Block>,
        span: Span,
    },
    Assign {
        target: Expr,
        value: Expr,
        span: Span,
    },
    If {
        cond: Expr,
        then: Block,
        otherwise: Option<Block>,
        span: Span,
    },
    Match {
        scrutinee: Expr,
        arms: Vec<Arm>,
        span: Span,
    },
    For {
        pat: Pat,
        iter: Expr,
        body: Block,
        span: Span,
    },
    Atomic {
        store: String,
        body: Block,
        span: Span,
    },
    Return {
        value: Option<Expr>,
        span: Span,
    },
    Fail {
        error: String,
        message: Option<String>,
        holes: Vec<Expr>,
        span: Span,
    },
    Note {
        text: String,
        holes: Vec<Expr>,
        span: Span,
    },
    Loop {
        body: Block,
        span: Span,
    },
    Wait {
        length: Expr,
        span: Span,
    },
    Spawn(Expr),
    Expr(Expr),
}

pub struct Arm {
    pub pats: Vec<Pat>,
    pub body: Block,
}

pub enum Pat {
    Wild(Span),
    Bind(String, Span),
    Ctor(String, Vec<Pat>, Span),
    Tuple(Vec<Pat>, Span),
    Bool(bool, Span),
}

pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

pub enum ExprKind {
    Int,
    Dur,
    Str(Vec<Expr>),
    Bool,
    Var(String),
    Name(String),
    Field(Box<Expr>, String),
    Index(Box<Expr>, Box<Expr>),
    Call {
        callee: Callee,
        on: Option<Box<Expr>>,
        args: Vec<Expr>,
    },
    Record {
        name: String,
        fields: Vec<(String, Expr)>,
    },
    List(Vec<Expr>),
    Tuple(Vec<Expr>),
    Filter {
        pat: Pat,
        list: Box<Expr>,
        cond: Box<Expr>,
    },
    Not(Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Try(Box<Expr>),
    Catch(Box<Expr>, Vec<CatchArm>),
}

pub enum Callee {
    Fn(String),
    Method(String, String),
}

pub struct CatchArm {
    pub errors: Vec<String>,
    pub body: Block,
    pub span: Span,
}

#[derive(Clone, Copy, PartialEq)]
pub enum BinOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
}

pub enum Node<'a> {
    Stmt(&'a Stmt),
    Expr(&'a Expr),
}

impl Stmt {
    pub fn span(&self) -> Span {
        match self {
            Stmt::Let { span, .. }
            | Stmt::Assign { span, .. }
            | Stmt::If { span, .. }
            | Stmt::Match { span, .. }
            | Stmt::For { span, .. }
            | Stmt::Atomic { span, .. }
            | Stmt::Return { span, .. }
            | Stmt::Fail { span, .. }
            | Stmt::Note { span, .. }
            | Stmt::Loop { span, .. }
            | Stmt::Wait { span, .. } => *span,
            Stmt::Spawn(expr) | Stmt::Expr(expr) => expr.span,
        }
    }
}

impl Pat {
    pub fn span(&self) -> Span {
        match self {
            Pat::Wild(span)
            | Pat::Bind(_, span)
            | Pat::Ctor(_, _, span)
            | Pat::Tuple(_, span)
            | Pat::Bool(_, span) => *span,
        }
    }
}

impl Callee {
    pub fn name(&self) -> String {
        match self {
            Callee::Fn(name) => name.clone(),
            Callee::Method(actor, method) => format!("{actor}.{method}"),
        }
    }
}

pub fn path_of(expr: &Expr) -> Option<Vec<String>> {
    match &expr.kind {
        ExprKind::Var(name) => Some(vec![name.clone()]),
        ExprKind::Field(base, field) => {
            let mut path = path_of(base)?;
            path.push(field.clone());
            Some(path)
        }
        _ => None,
    }
}

pub fn walk_block<'a>(block: &'a [Stmt], visit: &mut dyn FnMut(Node<'a>)) {
    for stmt in block {
        visit(Node::Stmt(stmt));
        match stmt {
            Stmt::Let {
                value, otherwise, ..
            } => {
                walk_expr(value, visit);
                walk_block(otherwise.as_deref().unwrap_or(&[]), visit);
            }
            Stmt::Assign { target, value, .. } => {
                walk_expr(target, visit);
                walk_expr(value, visit);
            }
            Stmt::If {
                cond,
                then,
                otherwise,
                ..
            } => {
                walk_expr(cond, visit);
                walk_block(then, visit);
                walk_block(otherwise.as_deref().unwrap_or(&[]), visit);
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                walk_expr(scrutinee, visit);
                for arm in arms {
                    walk_block(&arm.body, visit);
                }
            }
            Stmt::For { iter, body, .. } => {
                walk_expr(iter, visit);
                walk_block(body, visit);
            }
            Stmt::Atomic { body, .. } | Stmt::Loop { body, .. } => walk_block(body, visit),
            Stmt::Wait { length, .. } => walk_expr(length, visit),
            Stmt::Return {
                value: Some(value), ..
            } => walk_expr(value, visit),
            Stmt::Spawn(expr) | Stmt::Expr(expr) => walk_expr(expr, visit),
            Stmt::Fail { holes, .. } | Stmt::Note { holes, .. } => {
                holes.iter().for_each(|hole| walk_expr(hole, visit))
            }
            Stmt::Return { value: None, .. } => {}
        }
    }
}

pub fn walk_expr<'a>(expr: &'a Expr, visit: &mut dyn FnMut(Node<'a>)) {
    visit(Node::Expr(expr));
    match &expr.kind {
        ExprKind::Field(inner, _) | ExprKind::Not(inner) | ExprKind::Try(inner) => {
            walk_expr(inner, visit)
        }
        ExprKind::Index(left, right)
        | ExprKind::Binary(_, left, right)
        | ExprKind::Filter {
            list: left,
            cond: right,
            ..
        } => {
            walk_expr(left, visit);
            walk_expr(right, visit);
        }
        ExprKind::Call { on, args, .. } => {
            for item in on.iter().map(|on| &**on).chain(args) {
                walk_expr(item, visit);
            }
        }
        ExprKind::Str(items) | ExprKind::List(items) | ExprKind::Tuple(items) => {
            for item in items {
                walk_expr(item, visit);
            }
        }
        ExprKind::Record { fields, .. } => {
            for (_, value) in fields {
                walk_expr(value, visit);
            }
        }
        ExprKind::Catch(inner, arms) => {
            walk_expr(inner, visit);
            for arm in arms {
                walk_block(&arm.body, visit);
            }
        }
        ExprKind::Int | ExprKind::Dur | ExprKind::Bool | ExprKind::Var(_) | ExprKind::Name(_) => {}
    }
}

//! Arena-backed syntax tree.
//!
//! Nodes live in `Vec`s. Edges are typed integer ids, so the tree can be
//! walked without holding a borrow of the arena.

use crate::span::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ExprId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StmtId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    And,
    Or,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeExpr {
    Named(String),
    /// `Option<T>` or `Result<T, E>`. Only those two names take arguments in this milestone.
    App {
        name: String,
        args: Vec<TypeExpr>,
    },
    Array(Box<TypeExpr>),
    Fun {
        params: Vec<TypeExpr>,
        ret: Box<TypeExpr>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InterpPart {
    Text(String),
    Expr(ExprId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    pub span: Span,
    pub ty: Option<TypeExpr>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssignTarget {
    Name {
        name: String,
        name_span: Span,
    },
    Index {
        target: Box<AssignTarget>,
        index: ExprId,
    },
    Field {
        target: Box<AssignTarget>,
        name: String,
        name_span: Span,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldInit {
    pub name: String,
    pub span: Span,
    pub value: ExprId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldPat {
    pub name: String,
    pub name_span: Span,
    /// `None` is the shorthand `field`, which binds a variable of that name.
    pub pattern: Option<Box<Pattern>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pattern {
    Wild {
        span: Span,
    },
    Bind {
        name: String,
        span: Span,
    },
    LitInt {
        value: i64,
        span: Span,
    },
    LitFloat {
        bits: u64,
        span: Span,
    },
    LitBool {
        value: bool,
        span: Span,
    },
    LitStr {
        value: String,
        span: Span,
    },
    Variant {
        enum_name: Option<String>,
        variant: String,
        fields: Vec<Pattern>,
        span: Span,
    },
    Struct {
        name: String,
        fields: Vec<FieldPat>,
        span: Span,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<ExprId>,
    pub body: ExprId,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExprKind {
    Int(i64),
    /// Bits of an `f64`.
    Float(u64),
    Bool(bool),
    Str(String),
    Interp(Vec<InterpPart>),
    Ident(String),
    Array(Vec<ExprId>),
    Index {
        target: ExprId,
        index: ExprId,
    },
    Slice {
        target: ExprId,
        start: Option<ExprId>,
        end: Option<ExprId>,
    },
    Range {
        start: ExprId,
        end: ExprId,
    },
    Unary {
        op: UnaryOp,
        expr: ExprId,
    },
    Binary {
        op: BinaryOp,
        lhs: ExprId,
        rhs: ExprId,
    },
    Call {
        callee: ExprId,
        args: Vec<ExprId>,
    },
    If {
        cond: ExprId,
        then_branch: ExprId,
        else_branch: Option<ExprId>,
    },
    Block {
        stmts: Vec<StmtId>,
        tail: Option<ExprId>,
    },
    StructLit {
        name: String,
        name_span: Span,
        fields: Vec<FieldInit>,
    },
    Field {
        target: ExprId,
        name: String,
        name_span: Span,
    },
    /// `Enum::Variant(args)`, or a bare `Some` / `None` / `Ok` / `Err`.
    Construct {
        enum_name: Option<String>,
        variant: String,
        args: Vec<ExprId>,
    },
    Match {
        scrutinee: ExprId,
        arms: Vec<MatchArm>,
    },
    Try(ExprId),
    /// `fn (params) { ... }` in expression position. It captures by value.
    /// `type_params` is empty unless the closure is written `fn<T>(...)`.
    Closure {
        type_params: Vec<String>,
        /// Promise names required of each type parameter. Empty when there is no `:`.
        bounds: Vec<Vec<String>>,
        params: Vec<Param>,
        ret: Option<TypeExpr>,
        body: ExprId,
    },
    /// `pair[left, right]`.
    Pair(ExprId, ExprId),
    /// `map{ key: value, ... }` in source order. An empty literal needs a type.
    MapLit(Vec<(ExprId, ExprId)>),
    /// `set[a, b]`. An empty literal needs a type.
    SetLit(Vec<ExprId>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StmtKind {
    Let {
        name: String,
        name_span: Span,
        ty: Option<TypeExpr>,
        init: ExprId,
    },
    Assign {
        target: AssignTarget,
        value: ExprId,
    },
    While {
        cond: ExprId,
        body: ExprId,
    },
    For {
        name: String,
        name_span: Span,
        iter: ExprId,
        body: ExprId,
    },
    Break,
    Continue,
    Return {
        value: ExprId,
    },
    /// `fail expr.` yields `stuck of expr` from the current task.
    Fail {
        value: ExprId,
    },
    Expr(ExprId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldDecl {
    pub name: String,
    pub span: Span,
    pub ty: TypeExpr,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Method {
    pub name: String,
    pub name_span: Span,
    /// `self` is the receiver and is not included in `params`.
    pub has_self: bool,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub body: ExprId,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructDecl {
    pub name: String,
    pub name_span: Span,
    pub type_params: Vec<String>,
    pub fields: Vec<FieldDecl>,
    pub methods: Vec<Method>,
    pub shared: bool,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariantDecl {
    pub name: String,
    pub span: Span,
    pub fields: Vec<TypeExpr>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumDecl {
    pub name: String,
    pub name_span: Span,
    pub type_params: Vec<String>,
    pub variants: Vec<VariantDecl>,
    pub shared: bool,
    /// `error Name` is a choice meant to be the failure side of an outcome.
    pub is_error: bool,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub name_span: Span,
    pub type_params: Vec<String>,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub body: ExprId,
    pub shared: bool,
    /// One list of promise names for each type parameter.
    pub bounds: Vec<Vec<String>>,
    pub span: Span,
}

/// A method signature inside a `promise`, with no body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromiseMethod {
    pub name: String,
    pub name_span: Span,
    pub params: Vec<Param>,
    pub ret: Option<TypeExpr>,
    pub span: Span,
}

/// `promise Show.` A type fulfills it with `fulfill`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromiseDecl {
    pub name: String,
    pub name_span: Span,
    pub type_params: Vec<String>,
    pub methods: Vec<PromiseMethod>,
    pub shared: bool,
    pub span: Span,
}

/// `fulfill Show for Point.` The methods supply the promise for one form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FulfillDecl {
    pub promise: String,
    pub promise_span: Span,
    pub type_args: Vec<TypeExpr>,
    pub type_name: String,
    pub type_span: Span,
    pub methods: Vec<Method>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub path: String,
    pub span: Span,
    /// `None` brings in every name the file defines. `Some` keeps only those names.
    pub sharing: Option<Vec<String>>,
}

/// One parsed chunk: top-level functions plus a statement list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ast {
    pub functions: Vec<Function>,
    pub structs: Vec<StructDecl>,
    pub enums: Vec<EnumDecl>,
    pub promises: Vec<PromiseDecl>,
    pub fulfills: Vec<FulfillDecl>,
    pub imports: Vec<Import>,
    pub stmts: Vec<Stmt>,
    pub exprs: Vec<Expr>,
    pub top_stmts: Vec<StmtId>,
    pub tail: Option<ExprId>,
}

impl Ast {
    pub fn new() -> Self {
        Self {
            functions: Vec::new(),
            structs: Vec::new(),
            enums: Vec::new(),
            promises: Vec::new(),
            fulfills: Vec::new(),
            imports: Vec::new(),
            stmts: Vec::new(),
            exprs: Vec::new(),
            top_stmts: Vec::new(),
            tail: None,
        }
    }

    pub fn expr(&self, id: ExprId) -> &Expr {
        &self.exprs[id.0 as usize]
    }

    pub fn stmt(&self, id: StmtId) -> &Stmt {
        &self.stmts[id.0 as usize]
    }

    pub(crate) fn push_expr(&mut self, kind: ExprKind, span: Span) -> ExprId {
        let id = ExprId(self.exprs.len() as u32);
        self.exprs.push(Expr { kind, span });
        id
    }

    pub(crate) fn push_stmt(&mut self, kind: StmtKind, span: Span) -> StmtId {
        let id = StmtId(self.stmts.len() as u32);
        self.stmts.push(Stmt { kind, span });
        id
    }
}

impl Default for Ast {
    fn default() -> Self {
        Self::new()
    }
}

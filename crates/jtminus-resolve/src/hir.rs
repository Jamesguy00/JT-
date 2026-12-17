//! Resolved names, ready for the type checker and the interpreter.
//!
//! Identifiers are gone. Each use is a [`Place`] or a [`Callee`], and each
//! binding is a [`Symbol`] with a stable id.

use jtminus_syntax::{BinaryOp, Span, TypeExpr, UnaryOp};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ExprId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StmtId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Global(u32),
    Local(u32),
}

/// Something assignment can update: a binding, or an index into one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LValue {
    Place(Place),
    Index { target: Box<LValue>, index: ExprId },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callee {
    Function(u32),
    Builtin,
}

/// One piece of a resolved string template. Expression ids are HIR ids.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InterpPart {
    Text(String),
    Expr(ExprId),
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
    Array(Vec<ExprId>),
    Place(Place),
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
    Interp(Vec<InterpPart>),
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
        callee: Callee,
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StmtKind {
    Let {
        place: Place,
        ty: Option<TypeExpr>,
        init: ExprId,
    },
    Assign {
        target: LValue,
        value: ExprId,
    },
    While {
        cond: ExprId,
        body: ExprId,
    },
    For {
        place: Place,
        iter: ExprId,
        body: ExprId,
    },
    Break,
    Continue,
    Return {
        value: ExprId,
    },
    Expr(ExprId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hir {
    pub exprs: Vec<Expr>,
    pub stmts: Vec<Stmt>,
    pub symbols: Vec<Symbol>,
}

impl Hir {
    pub fn expr(&self, id: ExprId) -> &Expr {
        &self.exprs[id.0 as usize]
    }

    pub fn stmt(&self, id: StmtId) -> &Stmt {
        &self.stmts[id.0 as usize]
    }
}

/// A binding introduced while resolving one chunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub span: Span,
    pub kind: SymbolKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Global(u32),
    Local(u32),
    Function { index: u32, arity: u32 },
    Builtin { arity: u32 },
}

/// A name that already exists before this chunk is resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extern {
    Global(u32),
    Function { index: u32, arity: u32 },
    Builtin { arity: u32 },
}

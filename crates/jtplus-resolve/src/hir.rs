//! Lowered, type-checked program.
//!
//! A bytecode VM or a Cranelift backend can consume this HIR later.
//! The tree-walk interpreter is the only backend today, and it does not
//! need LLVM.

use std::fmt;

use jtplus_span::Span;
use jtplus_syntax::{BinaryOp, UnaryOp};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SymbolId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FunctionId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ExprId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StmtId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Int,
    Bool,
    String,
    Unit,
    /// Produced after a diagnostic so later checks do not cascade.
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Builtin {
    Print,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub ty: Type,
    pub span: Span,
    pub kind: SymbolKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Local {
        function: FunctionId,
        slot: u32,
    },
    Function {
        function: FunctionId,
        params: Vec<Type>,
        ret: Type,
    },
    Builtin(Builtin),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callee {
    Function(FunctionId),
    Builtin(Builtin),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HirFunction {
    pub name: String,
    pub local_count: u32,
    pub ret: Type,
    pub body: Vec<StmtId>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HirStmt {
    pub kind: HirStmtKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HirStmtKind {
    Let {
        slot: u32,
        init: ExprId,
    },
    Return {
        value: Option<ExprId>,
    },
    If {
        cond: ExprId,
        then_body: Vec<StmtId>,
        else_body: Option<Vec<StmtId>>,
    },
    While {
        cond: ExprId,
        body: Vec<StmtId>,
    },
    Expr {
        expr: ExprId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HirExpr {
    pub kind: HirExprKind,
    pub span: Span,
    pub ty: Type,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HirExprKind {
    Int(i64),
    Bool(bool),
    Str(String),
    Local(u32),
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
    Assign {
        slot: u32,
        value: ExprId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hir {
    pub symbols: Vec<Symbol>,
    pub functions: Vec<HirFunction>,
    pub exprs: Vec<HirExpr>,
    pub stmts: Vec<HirStmt>,
    pub main: Option<FunctionId>,
}

impl fmt::Display for Type {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Type::Int => "int",
            Type::Bool => "bool",
            Type::String => "string",
            Type::Unit => "unit",
            Type::Error => "<error>",
        })
    }
}

impl Hir {
    pub fn expr(&self, id: ExprId) -> &HirExpr {
        &self.exprs[id.0 as usize]
    }

    pub fn stmt(&self, id: StmtId) -> &HirStmt {
        &self.stmts[id.0 as usize]
    }

    pub fn function(&self, id: FunctionId) -> &HirFunction {
        &self.functions[id.0 as usize]
    }
}

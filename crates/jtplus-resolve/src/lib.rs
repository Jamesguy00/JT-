//! Name resolution and type checking.
//!
//! The checked program is a lowered HIR. Names are symbol ids and locals
//! are slots, so the interpreter does not look up strings.

#![forbid(unsafe_code)]

mod hir;

pub use hir::*;

use std::collections::{HashMap, HashSet};

use jtplus_diag::Diagnostic;
use jtplus_span::Span;
use jtplus_syntax::{
    Ast, BinaryOp, ExprId as AstExprId, ExprKind, StmtId as AstStmtId, StmtKind, TypeName, UnaryOp,
};

pub fn resolve(ast: &Ast) -> Result<Hir, Vec<Diagnostic>> {
    let mut resolver = Resolver {
        ast,
        diagnostics: Vec::new(),
        scopes: Vec::new(),
        hir: Hir {
            symbols: Vec::new(),
            functions: Vec::new(),
            exprs: Vec::new(),
            stmts: Vec::new(),
            main: None,
        },
        current_ret: Type::Unit,
        current_fn: None,
        next_slot: 0,
    };
    resolver.declare_builtins();
    resolver.declare_functions();
    for index in 0..ast.functions.len() {
        resolver.lower_function(index);
    }
    if resolver.diagnostics.is_empty() {
        Ok(resolver.hir)
    } else {
        Err(resolver.diagnostics)
    }
}

struct Resolver<'a> {
    ast: &'a Ast,
    diagnostics: Vec<Diagnostic>,
    scopes: Vec<HashMap<String, SymbolId>>,
    hir: Hir,
    current_ret: Type,
    current_fn: Option<FunctionId>,
    next_slot: u32,
}

impl<'a> Resolver<'a> {
    fn declare_builtins(&mut self) {
        self.push_scope();
        let id = self.add_symbol(Symbol {
            name: "print".to_string(),
            ty: Type::Unit,
            span: Span::new(0, 0),
            kind: SymbolKind::Builtin(Builtin::Print),
        });
        self.define("print".to_string(), id);
    }

    fn declare_functions(&mut self) {
        let decls: Vec<_> = self
            .ast
            .functions
            .iter()
            .enumerate()
            .map(|(index, function)| {
                let params = function
                    .params
                    .iter()
                    .map(|param| type_name(param.ty))
                    .collect::<Vec<_>>();
                let ret = function
                    .ret
                    .map(|(name, _)| type_name(name))
                    .unwrap_or(Type::Unit);
                (
                    FunctionId(index as u32),
                    function.name.clone(),
                    function.name_span,
                    function.span,
                    params,
                    ret,
                )
            })
            .collect();
        for (id, name, name_span, span, params, ret) in decls {
            if name == "main" {
                if !params.is_empty() {
                    self.error(name_span, "`main` must not take parameters");
                }
                if !matches!(ret, Type::Unit | Type::Int) {
                    self.error(span, "`main` must return `int` or nothing");
                }
            }
            if self.lookup(&name).is_some() {
                self.error(name_span, format!("duplicate definition of `{name}`"));
                continue;
            }
            let symbol = self.add_symbol(Symbol {
                name: name.clone(),
                ty: ret,
                span: name_span,
                kind: SymbolKind::Function {
                    function: id,
                    params,
                    ret,
                },
            });
            self.define(name.clone(), symbol);
            if name == "main" {
                self.hir.main = Some(id);
            }
        }
    }

    fn lower_function(&mut self, index: usize) {
        let function = self.ast.functions[index].clone();
        let ret = function
            .ret
            .map(|(name, _)| type_name(name))
            .unwrap_or(Type::Unit);
        let fn_id = FunctionId(index as u32);
        self.push_scope();
        self.current_fn = Some(fn_id);
        self.current_ret = ret;
        self.next_slot = 0;
        let mut seen = HashSet::new();
        for param in &function.params {
            if !seen.insert(param.name.clone()) {
                self.error(
                    param.name_span,
                    format!("duplicate parameter `{}`", param.name),
                );
            }
            let slot = self.alloc_slot();
            let ty = type_name(param.ty);
            let symbol = self.add_symbol(Symbol {
                name: param.name.clone(),
                ty,
                span: param.name_span,
                kind: SymbolKind::Local {
                    function: fn_id,
                    slot,
                },
            });
            self.define(param.name.clone(), symbol);
        }
        let body = self.lower_stmts(&function.body);
        if ret != Type::Unit && !self.block_returns(&function.body) {
            self.error(
                function.name_span,
                format!(
                    "function `{}` is missing a return of type {ret}",
                    function.name
                ),
            );
        }
        let local_count = self.next_slot;
        self.pop_scope();
        self.hir.functions.push(HirFunction {
            name: function.name,
            local_count,
            ret,
            body,
            span: function.span,
        });
    }

    fn lower_stmts(&mut self, stmts: &[AstStmtId]) -> Vec<StmtId> {
        stmts.iter().map(|id| self.lower_stmt(*id)).collect()
    }

    fn lower_stmt(&mut self, id: AstStmtId) -> StmtId {
        let stmt = self.ast.stmt(id).clone();
        match stmt.kind {
            StmtKind::Let {
                name,
                name_span,
                ty,
                init,
            } => {
                let init_span = self.ast.expr(init).span;
                let (init_id, init_ty) = self.lower_expr(init);
                let bound = if let Some((annotated, _)) = ty {
                    let expected = type_name(annotated);
                    self.expect_type(expected, init_ty, init_span);
                    expected
                } else if init_ty == Type::Unit {
                    self.error(stmt.span, "cannot bind a value of type unit");
                    Type::Error
                } else {
                    init_ty
                };
                if self
                    .scopes
                    .last()
                    .and_then(|scope| scope.get(&name))
                    .is_some()
                {
                    self.error(name_span, format!("duplicate definition of `{name}`"));
                }
                let slot = self.alloc_slot();
                let fn_id = self.current_fn.expect("local is inside a function");
                let symbol = self.add_symbol(Symbol {
                    name: name.clone(),
                    ty: bound,
                    span: name_span,
                    kind: SymbolKind::Local {
                        function: fn_id,
                        slot,
                    },
                });
                self.define(name, symbol);
                self.push_stmt(
                    HirStmtKind::Let {
                        slot,
                        init: init_id,
                    },
                    stmt.span,
                )
            }
            StmtKind::Return { value } => {
                let value_id = if let Some(expr) = value {
                    let expr_span = self.ast.expr(expr).span;
                    let expected = self.current_ret;
                    let (id, ty) = self.lower_expr(expr);
                    self.expect_type(expected, ty, expr_span);
                    Some(id)
                } else {
                    let expected = self.current_ret;
                    if expected != Type::Unit && expected != Type::Error {
                        self.error(
                            stmt.span,
                            format!("expected return value of type {expected}"),
                        );
                    }
                    None
                };
                self.push_stmt(HirStmtKind::Return { value: value_id }, stmt.span)
            }
            StmtKind::If {
                cond,
                then_body,
                else_body,
            } => {
                let cond_span = self.ast.expr(cond).span;
                let (cond_id, cond_ty) = self.lower_expr(cond);
                self.expect_condition(cond_ty, cond_span);
                let then_body = self.lower_nested(&then_body);
                let else_body = else_body.as_ref().map(|body| self.lower_nested(body));
                self.push_stmt(
                    HirStmtKind::If {
                        cond: cond_id,
                        then_body,
                        else_body,
                    },
                    stmt.span,
                )
            }
            StmtKind::While { cond, body } => {
                let cond_span = self.ast.expr(cond).span;
                let (cond_id, cond_ty) = self.lower_expr(cond);
                self.expect_condition(cond_ty, cond_span);
                let body = self.lower_nested(&body);
                self.push_stmt(
                    HirStmtKind::While {
                        cond: cond_id,
                        body,
                    },
                    stmt.span,
                )
            }
            StmtKind::Expr { expr } => {
                let (expr_id, _) = self.lower_expr(expr);
                self.push_stmt(HirStmtKind::Expr { expr: expr_id }, stmt.span)
            }
        }
    }

    fn lower_nested(&mut self, stmts: &[AstStmtId]) -> Vec<StmtId> {
        self.push_scope();
        let body = self.lower_stmts(stmts);
        self.pop_scope();
        body
    }

    fn lower_expr(&mut self, id: AstExprId) -> (ExprId, Type) {
        let expr = self.ast.expr(id).clone();
        match expr.kind {
            ExprKind::Int(value) => self.typed(HirExprKind::Int(value), expr.span, Type::Int),
            ExprKind::Bool(value) => self.typed(HirExprKind::Bool(value), expr.span, Type::Bool),
            ExprKind::Str(value) => self.typed(HirExprKind::Str(value), expr.span, Type::String),
            ExprKind::Ident(name) => self.lower_ident(&name, expr.span),
            ExprKind::Unary { op, expr: inner } => {
                let (inner_id, inner_ty) = self.lower_expr(inner);
                let ty = self.unary_type(op, inner_ty, expr.span);
                self.typed(HirExprKind::Unary { op, expr: inner_id }, expr.span, ty)
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let (lhs_id, lhs_ty) = self.lower_expr(lhs);
                let (rhs_id, rhs_ty) = self.lower_expr(rhs);
                let ty = self.binary_type(op, lhs_ty, rhs_ty, expr.span);
                self.typed(
                    HirExprKind::Binary {
                        op,
                        lhs: lhs_id,
                        rhs: rhs_id,
                    },
                    expr.span,
                    ty,
                )
            }
            ExprKind::Call { callee, args } => self.lower_call(callee, &args, expr.span),
            ExprKind::Assign {
                name,
                name_span,
                value,
            } => self.lower_assign(&name, name_span, value, expr.span),
        }
    }

    fn lower_ident(&mut self, name: &str, span: Span) -> (ExprId, Type) {
        let Some(symbol) = self.lookup(name) else {
            self.error(span, format!("undefined variable `{name}`"));
            return self.poison(span);
        };
        let kind = self.hir.symbols[symbol.0 as usize].kind.clone();
        let ty = self.hir.symbols[symbol.0 as usize].ty;
        match kind {
            SymbolKind::Local { slot, .. } => self.typed(HirExprKind::Local(slot), span, ty),
            SymbolKind::Function { .. } | SymbolKind::Builtin(_) => {
                self.error(span, format!("`{name}` is a function and must be called"));
                self.poison(span)
            }
        }
    }

    fn lower_call(&mut self, callee: AstExprId, args: &[AstExprId], span: Span) -> (ExprId, Type) {
        let callee_expr = self.ast.expr(callee).clone();
        let ExprKind::Ident(name) = callee_expr.kind else {
            self.error(callee_expr.span, "can only call functions by name");
            for arg in args {
                let _ = self.lower_expr(*arg);
            }
            return self.poison(span);
        };
        let Some(symbol) = self.lookup(&name) else {
            self.error(callee_expr.span, format!("undefined function `{name}`"));
            for arg in args {
                let _ = self.lower_expr(*arg);
            }
            return self.poison(span);
        };
        let kind = self.hir.symbols[symbol.0 as usize].kind.clone();
        match kind {
            SymbolKind::Builtin(Builtin::Print) => {
                if args.len() != 1 {
                    self.error(
                        span,
                        format!("`print` expects 1 argument, found {}", args.len()),
                    );
                    for arg in args {
                        let _ = self.lower_expr(*arg);
                    }
                    return self.poison(span);
                }
                let arg_span = self.ast.expr(args[0]).span;
                let (arg_id, arg_ty) = self.lower_expr(args[0]);
                if !matches!(arg_ty, Type::Int | Type::Bool | Type::String | Type::Error) {
                    self.error(
                        arg_span,
                        format!("`print` cannot print values of type {arg_ty}"),
                    );
                }
                self.typed(
                    HirExprKind::Call {
                        callee: Callee::Builtin(Builtin::Print),
                        args: vec![arg_id],
                    },
                    span,
                    Type::Unit,
                )
            }
            SymbolKind::Function {
                function,
                params,
                ret,
            } => {
                if args.len() != params.len() {
                    let plural = if params.len() == 1 { "" } else { "s" };
                    self.error(
                        span,
                        format!(
                            "`{name}` expects {} argument{plural}, found {}",
                            params.len(),
                            args.len()
                        ),
                    );
                }
                let mut arg_ids = Vec::with_capacity(args.len());
                for (index, arg) in args.iter().enumerate() {
                    let arg_span = self.ast.expr(*arg).span;
                    let (arg_id, arg_ty) = self.lower_expr(*arg);
                    if let Some(expected) = params.get(index) {
                        self.expect_type(*expected, arg_ty, arg_span);
                    }
                    arg_ids.push(arg_id);
                }
                self.typed(
                    HirExprKind::Call {
                        callee: Callee::Function(function),
                        args: arg_ids,
                    },
                    span,
                    ret,
                )
            }
            SymbolKind::Local { .. } => {
                self.error(
                    callee_expr.span,
                    format!("cannot call `{name}`, it is not a function"),
                );
                for arg in args {
                    let _ = self.lower_expr(*arg);
                }
                self.poison(span)
            }
        }
    }

    fn lower_assign(
        &mut self,
        name: &str,
        name_span: Span,
        value: AstExprId,
        span: Span,
    ) -> (ExprId, Type) {
        let value_span = self.ast.expr(value).span;
        let (value_id, value_ty) = self.lower_expr(value);
        let Some(symbol) = self.lookup(name) else {
            self.error(name_span, format!("undefined variable `{name}`"));
            return self.poison(span);
        };
        let kind = self.hir.symbols[symbol.0 as usize].kind.clone();
        let ty = self.hir.symbols[symbol.0 as usize].ty;
        match kind {
            SymbolKind::Local { slot, .. } => {
                self.expect_type(ty, value_ty, value_span);
                self.typed(
                    HirExprKind::Assign {
                        slot,
                        value: value_id,
                    },
                    span,
                    ty,
                )
            }
            _ => {
                self.error(name_span, format!("cannot assign to `{name}`"));
                self.poison(span)
            }
        }
    }

    fn unary_type(&mut self, op: UnaryOp, ty: Type, span: Span) -> Type {
        if ty == Type::Error {
            return Type::Error;
        }
        match op {
            UnaryOp::Not if ty == Type::Bool => Type::Bool,
            UnaryOp::Neg if ty == Type::Int => Type::Int,
            UnaryOp::Not => {
                self.error(span, format!("operator `!` expects bool, found {ty}"));
                Type::Error
            }
            UnaryOp::Neg => {
                self.error(span, format!("operator `-` expects int, found {ty}"));
                Type::Error
            }
        }
    }

    fn binary_type(&mut self, op: BinaryOp, lhs: Type, rhs: Type, span: Span) -> Type {
        if lhs == Type::Error || rhs == Type::Error {
            return Type::Error;
        }
        let ok = match op {
            BinaryOp::Add => {
                (lhs == Type::Int && rhs == Type::Int)
                    || (lhs == Type::String && rhs == Type::String)
            }
            BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => lhs == Type::Int && rhs == Type::Int,
            BinaryOp::Eq | BinaryOp::NotEq => {
                lhs == rhs && matches!(lhs, Type::Int | Type::Bool | Type::String)
            }
            BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq => {
                lhs == Type::Int && rhs == Type::Int
            }
            BinaryOp::And | BinaryOp::Or => lhs == Type::Bool && rhs == Type::Bool,
        };
        if ok {
            return match op {
                BinaryOp::Add if lhs == Type::String => Type::String,
                BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => Type::Int,
                BinaryOp::Eq
                | BinaryOp::NotEq
                | BinaryOp::Lt
                | BinaryOp::LtEq
                | BinaryOp::Gt
                | BinaryOp::GtEq
                | BinaryOp::And
                | BinaryOp::Or => Type::Bool,
            };
        }
        self.error(
            span,
            format!(
                "operator `{}` cannot be applied to {lhs} and {rhs}",
                op_symbol(op)
            ),
        );
        Type::Error
    }

    fn expect_type(&mut self, expected: Type, found: Type, span: Span) {
        if expected == Type::Error || found == Type::Error || expected == found {
            return;
        }
        self.error(
            span,
            format!("type mismatch: expected {expected}, found {found}"),
        );
    }

    fn expect_condition(&mut self, found: Type, span: Span) {
        if found == Type::Error || found == Type::Bool {
            return;
        }
        self.error(span, format!("condition must be a bool, found {found}"));
    }

    fn block_returns(&self, stmts: &[AstStmtId]) -> bool {
        stmts.iter().any(|id| self.stmt_returns(*id))
    }

    fn stmt_returns(&self, id: AstStmtId) -> bool {
        match &self.ast.stmt(id).kind {
            StmtKind::Return { .. } => true,
            StmtKind::If {
                then_body,
                else_body: Some(else_body),
                ..
            } => self.block_returns(then_body) && self.block_returns(else_body),
            _ => false,
        }
    }

    fn alloc_slot(&mut self) -> u32 {
        let slot = self.next_slot;
        self.next_slot += 1;
        slot
    }

    fn typed(&mut self, kind: HirExprKind, span: Span, ty: Type) -> (ExprId, Type) {
        let id = ExprId(self.hir.exprs.len() as u32);
        self.hir.exprs.push(HirExpr { kind, span, ty });
        (id, ty)
    }

    fn poison(&mut self, span: Span) -> (ExprId, Type) {
        self.typed(HirExprKind::Bool(false), span, Type::Error)
    }

    fn push_stmt(&mut self, kind: HirStmtKind, span: Span) -> StmtId {
        let id = StmtId(self.hir.stmts.len() as u32);
        self.hir.stmts.push(HirStmt { kind, span });
        id
    }

    fn add_symbol(&mut self, symbol: Symbol) -> SymbolId {
        let id = SymbolId(self.hir.symbols.len() as u32);
        self.hir.symbols.push(symbol);
        id
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn define(&mut self, name: String, id: SymbolId) {
        self.scopes
            .last_mut()
            .expect("scope stack is non-empty")
            .insert(name, id);
    }

    fn lookup(&self, name: &str) -> Option<SymbolId> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(span, message));
    }
}

fn type_name(name: TypeName) -> Type {
    match name {
        TypeName::Int => Type::Int,
        TypeName::Bool => Type::Bool,
        TypeName::String => Type::String,
    }
}

fn op_symbol(op: BinaryOp) -> &'static str {
    match op {
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Eq => "==",
        BinaryOp::NotEq => "!=",
        BinaryOp::Lt => "<",
        BinaryOp::LtEq => "<=",
        BinaryOp::Gt => ">",
        BinaryOp::GtEq => ">=",
        BinaryOp::And => "&&",
        BinaryOp::Or => "||",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jtplus_syntax::parse;

    fn messages(source: &str) -> Vec<String> {
        let ast = parse(source).expect("parse");
        match resolve(&ast) {
            Ok(_) => Vec::new(),
            Err(diagnostics) => diagnostics.into_iter().map(|d| d.message).collect(),
        }
    }

    #[test]
    fn reports_undefined_and_mismatched_types() {
        let found = messages("fn main() {\n  let a: int = true;\n  print(nope);\n}\n");
        assert!(found
            .iter()
            .any(|message| message.contains("type mismatch")));
        assert!(found
            .iter()
            .any(|message| message.contains("undefined variable `nope`")));
    }

    #[test]
    fn requires_a_return_on_every_path() {
        let found = messages("fn f() -> int { if true { return 1; } }");
        assert!(found
            .iter()
            .any(|message| message.contains("missing a return")));
        assert!(messages("fn f() -> int { if true { return 1; } else { return 2; } }").is_empty());
    }

    #[test]
    fn records_function_symbols() {
        let ast = parse("fn add(a: int, b: int) -> int { return a + b; }").expect("parse");
        let hir = resolve(&ast).expect("resolve");
        let symbol = hir
            .symbols
            .iter()
            .find(|symbol| symbol.name == "add")
            .expect("symbol");
        assert_eq!(symbol.ty, Type::Int);
        match &symbol.kind {
            SymbolKind::Function { params, ret, .. } => {
                assert_eq!(*ret, Type::Int);
                assert_eq!(params.as_slice(), [Type::Int, Type::Int]);
            }
            other => panic!("expected function symbol, found {other:?}"),
        }
    }
}

//! Lexical scopes and name resolution for JT-.
//!
//! This crate does not type-check. It replaces names with symbol ids so a
//! static type checker can be added on [`ResolvedChunk`] without rebuilding
//! scopes.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use jtminus_syntax::{Ast, Diagnostic, Span};

mod hir;

pub use hir::{
    Callee, Expr, ExprId, ExprKind, Extern, Hir, Place, Stmt, StmtId, StmtKind, Symbol, SymbolKind,
};

/// Names already in scope when a chunk is resolved, plus the next free slots.
#[derive(Clone, Debug)]
pub struct ResolveSeed {
    pub bindings: Vec<(String, Extern)>,
    pub global_count: u32,
    pub function_count: u32,
}

/// The built-in `print` function, and nothing else.
pub fn builtin_seed() -> ResolveSeed {
    ResolveSeed {
        bindings: vec![("print".to_string(), Extern::Builtin { arity: 1 })],
        global_count: 0,
        function_count: 0,
    }
}

/// One resolved chunk: functions, top-level statements, and the bindings it added.
#[derive(Clone, Debug)]
pub struct ResolvedChunk {
    pub functions: Vec<ResolvedFunction>,
    pub top: Hir,
    pub body: Vec<StmtId>,
    pub tail: Option<ExprId>,
    pub global_count: u32,
    pub new_bindings: Vec<(String, Extern)>,
    /// Functions and globals introduced by this chunk, in definition order.
    pub symbols: Vec<Symbol>,
}

#[derive(Clone, Debug)]
pub struct ResolvedFunction {
    pub name: String,
    pub arity: u32,
    pub local_count: u32,
    pub hir: Hir,
    pub body: ExprId,
    pub span: Span,
}

/// Seam for a static type checker. Resolution succeeds before this runs.
pub trait TypeChecker {
    fn check(&mut self, chunk: &ResolvedChunk) -> Result<(), Vec<Diagnostic>>;
}

pub fn resolve(ast: &Ast, seed: &ResolveSeed) -> Result<ResolvedChunk, Vec<Diagnostic>> {
    let mut resolver = Resolver::new(ast, seed);
    resolver.declare_functions();
    let functions = resolver.resolve_functions();
    let (body, tail) = resolver.resolve_top();
    let chunk = ResolvedChunk {
        functions,
        top: resolver.take_hir(),
        body,
        tail,
        global_count: resolver.global_count,
        new_bindings: resolver.new_bindings,
        symbols: resolver.chunk_symbols,
    };
    if resolver.diagnostics.is_empty() {
        Ok(chunk)
    } else {
        Err(resolver.diagnostics)
    }
}

#[derive(Clone, Copy)]
enum Binding {
    Global(u32),
    Local(u32),
    Function { index: u32, arity: u32 },
    Builtin { arity: u32 },
}

impl From<Extern> for Binding {
    fn from(binding: Extern) -> Self {
        match binding {
            Extern::Global(slot) => Binding::Global(slot),
            Extern::Function { index, arity } => Binding::Function { index, arity },
            Extern::Builtin { arity } => Binding::Builtin { arity },
        }
    }
}

struct Resolver<'a> {
    ast: &'a Ast,
    diagnostics: Vec<Diagnostic>,
    scopes: Vec<HashMap<String, Binding>>,
    exprs: Vec<Expr>,
    stmts: Vec<Stmt>,
    symbols: Vec<Symbol>,
    chunk_symbols: Vec<Symbol>,
    next_local: u32,
    global_count: u32,
    function_base: u32,
    in_function: bool,
    new_bindings: Vec<(String, Extern)>,
}

impl<'a> Resolver<'a> {
    fn new(ast: &'a Ast, seed: &ResolveSeed) -> Self {
        let mut global = HashMap::new();
        for (name, binding) in &seed.bindings {
            global.insert(name.clone(), Binding::from(*binding));
        }
        Self {
            ast,
            diagnostics: Vec::new(),
            scopes: vec![global],
            exprs: Vec::new(),
            stmts: Vec::new(),
            symbols: Vec::new(),
            chunk_symbols: Vec::new(),
            next_local: 0,
            global_count: seed.global_count,
            function_base: seed.function_count,
            in_function: false,
            new_bindings: Vec::new(),
        }
    }

    fn declare_functions(&mut self) {
        let declared: Vec<(String, Span, u32)> = self
            .ast
            .functions
            .iter()
            .map(|function| {
                (
                    function.name.clone(),
                    function.name_span,
                    function.params.len() as u32,
                )
            })
            .collect();
        for (offset, (name, span, arity)) in declared.into_iter().enumerate() {
            let index = self.function_base + offset as u32;
            if self.scopes[0].contains_key(&name) {
                self.error(span, format!("duplicate binding `{name}`"));
                continue;
            }
            self.scopes[0].insert(name.clone(), Binding::Function { index, arity });
            self.chunk_symbols.push(Symbol {
                name: name.clone(),
                span,
                kind: SymbolKind::Function { index, arity },
            });
            self.new_bindings
                .push((name, Extern::Function { index, arity }));
        }
    }

    fn resolve_functions(&mut self) -> Vec<ResolvedFunction> {
        let count = self.ast.functions.len();
        let mut functions = Vec::with_capacity(count);
        for index in 0..count {
            functions.push(self.resolve_function(index));
        }
        functions
    }

    fn resolve_function(&mut self, index: usize) -> ResolvedFunction {
        let function = self.ast.functions[index].clone();
        self.in_function = true;
        self.next_local = 0;
        self.push_scope();
        for (name, span) in &function.params {
            self.bind_new(name, *span);
        }
        let body = self.resolve_expr(function.body);
        let local_count = self.next_local;
        self.pop_scope();
        self.in_function = false;
        ResolvedFunction {
            name: function.name,
            arity: function.params.len() as u32,
            local_count,
            hir: self.take_hir(),
            body,
            span: function.span,
        }
    }

    fn resolve_top(&mut self) -> (Vec<StmtId>, Option<ExprId>) {
        self.in_function = false;
        let stmts = self.ast.top_stmts.clone();
        let tail = self.ast.tail;
        let body = stmts
            .into_iter()
            .map(|stmt| self.resolve_stmt(stmt))
            .collect();
        let tail = tail.map(|expr| self.resolve_expr(expr));
        (body, tail)
    }

    fn resolve_stmt(&mut self, id: jtminus_syntax::StmtId) -> StmtId {
        let stmt = self.ast.stmt(id).clone();
        let span = stmt.span;
        let kind = match stmt.kind {
            jtminus_syntax::StmtKind::Let {
                name,
                name_span,
                init,
            } => {
                let init = self.resolve_expr(init);
                let place = self.bind_new(&name, name_span);
                StmtKind::Let { place, init }
            }
            jtminus_syntax::StmtKind::Assign {
                name,
                name_span,
                value,
            } => {
                let value = self.resolve_expr(value);
                let place = self.resolve_assign(&name, name_span);
                StmtKind::Assign { place, value }
            }
            jtminus_syntax::StmtKind::While { cond, body } => StmtKind::While {
                cond: self.resolve_expr(cond),
                body: self.resolve_expr(body),
            },
            jtminus_syntax::StmtKind::Return { value } => {
                if !self.in_function {
                    self.error(span, "return outside of a function");
                }
                StmtKind::Return {
                    value: self.resolve_expr(value),
                }
            }
            jtminus_syntax::StmtKind::Expr(expr) => StmtKind::Expr(self.resolve_expr(expr)),
        };
        self.push_stmt(kind, span)
    }

    fn resolve_expr(&mut self, id: jtminus_syntax::ExprId) -> ExprId {
        let expr = self.ast.expr(id).clone();
        let span = expr.span;
        let kind = match expr.kind {
            jtminus_syntax::ExprKind::Int(value) => ExprKind::Int(value),
            jtminus_syntax::ExprKind::Bool(value) => ExprKind::Bool(value),
            jtminus_syntax::ExprKind::Str(value) => ExprKind::Str(value),
            jtminus_syntax::ExprKind::Ident(name) => {
                ExprKind::Place(self.resolve_value(&name, span))
            }
            jtminus_syntax::ExprKind::Unary { op, expr } => ExprKind::Unary {
                op,
                expr: self.resolve_expr(expr),
            },
            jtminus_syntax::ExprKind::Binary { op, lhs, rhs } => ExprKind::Binary {
                op,
                lhs: self.resolve_expr(lhs),
                rhs: self.resolve_expr(rhs),
            },
            jtminus_syntax::ExprKind::Call { callee, args } => {
                let argc = args.len();
                let args = args.into_iter().map(|arg| self.resolve_expr(arg)).collect();
                ExprKind::Call {
                    callee: self.resolve_callee(callee, argc, span),
                    args,
                }
            }
            jtminus_syntax::ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => ExprKind::If {
                cond: self.resolve_expr(cond),
                then_branch: self.resolve_expr(then_branch),
                else_branch: else_branch.map(|expr| self.resolve_expr(expr)),
            },
            jtminus_syntax::ExprKind::Block { stmts, tail } => {
                self.push_scope();
                let stmts = stmts
                    .into_iter()
                    .map(|stmt| self.resolve_stmt(stmt))
                    .collect();
                let tail = tail.map(|expr| self.resolve_expr(expr));
                self.pop_scope();
                ExprKind::Block { stmts, tail }
            }
        };
        self.push_expr(kind, span)
    }

    fn resolve_callee(
        &mut self,
        callee: jtminus_syntax::ExprId,
        argc: usize,
        span: Span,
    ) -> Callee {
        let expr = self.ast.expr(callee).clone();
        let jtminus_syntax::ExprKind::Ident(name) = expr.kind else {
            self.error(expr.span, "can only call functions by name");
            return Callee::Builtin;
        };
        match self.lookup(&name) {
            Some(Binding::Function { index, arity }) => {
                self.check_arity(&name, arity, argc, span);
                Callee::Function(index)
            }
            Some(Binding::Builtin { arity }) => {
                self.check_arity(&name, arity, argc, span);
                Callee::Builtin
            }
            Some(Binding::Global(_) | Binding::Local(_)) => {
                self.error(expr.span, format!("`{name}` is not a function"));
                Callee::Builtin
            }
            None => {
                self.error(expr.span, format!("undefined variable `{name}`"));
                Callee::Builtin
            }
        }
    }

    fn resolve_value(&mut self, name: &str, span: Span) -> Place {
        match self.lookup(name) {
            Some(Binding::Global(slot)) => Place::Global(slot),
            Some(Binding::Local(slot)) => Place::Local(slot),
            Some(Binding::Function { .. } | Binding::Builtin { .. }) => {
                self.error(span, format!("cannot use `{name}` as a value"));
                Place::Global(0)
            }
            None => {
                self.error(span, format!("undefined variable `{name}`"));
                Place::Global(0)
            }
        }
    }

    fn resolve_assign(&mut self, name: &str, span: Span) -> Place {
        match self.lookup(name) {
            Some(Binding::Global(slot)) => Place::Global(slot),
            Some(Binding::Local(slot)) => Place::Local(slot),
            Some(Binding::Function { .. } | Binding::Builtin { .. }) => {
                self.error(span, format!("cannot assign to `{name}`"));
                Place::Global(0)
            }
            None => {
                self.error(span, format!("undefined variable `{name}`"));
                Place::Global(0)
            }
        }
    }

    fn check_arity(&mut self, name: &str, expected: u32, found: usize, span: Span) {
        if expected as usize != found {
            let noun = if expected == 1 {
                "argument"
            } else {
                "arguments"
            };
            self.error(
                span,
                format!("function `{name}` expects {expected} {noun}, found {found}"),
            );
        }
    }

    fn bind_new(&mut self, name: &str, span: Span) -> Place {
        if self.scope_has(name) {
            self.error(span, format!("duplicate binding `{name}`"));
        }
        if self.in_function {
            let slot = self.next_local;
            self.next_local += 1;
            self.insert(
                name,
                Binding::Local(slot),
                Symbol {
                    name: name.to_string(),
                    span,
                    kind: SymbolKind::Local(slot),
                },
            );
            Place::Local(slot)
        } else {
            let slot = self.global_count;
            self.global_count += 1;
            let symbol = Symbol {
                name: name.to_string(),
                span,
                kind: SymbolKind::Global(slot),
            };
            self.chunk_symbols.push(symbol.clone());
            self.new_bindings
                .push((name.to_string(), Extern::Global(slot)));
            self.insert(name, Binding::Global(slot), symbol);
            Place::Global(slot)
        }
    }

    fn insert(&mut self, name: &str, binding: Binding, symbol: Symbol) {
        self.scopes
            .last_mut()
            .expect("global scope")
            .insert(name.to_string(), binding);
        self.symbols.push(symbol);
    }

    fn lookup(&self, name: &str) -> Option<Binding> {
        for scope in self.scopes.iter().rev() {
            if let Some(binding) = scope.get(name) {
                return Some(*binding);
            }
        }
        None
    }

    fn scope_has(&self, name: &str) -> bool {
        self.scopes
            .last()
            .is_some_and(|scope| scope.contains_key(name))
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn push_expr(&mut self, kind: ExprKind, span: Span) -> ExprId {
        let id = ExprId(self.exprs.len() as u32);
        self.exprs.push(Expr { kind, span });
        id
    }

    fn push_stmt(&mut self, kind: StmtKind, span: Span) -> StmtId {
        let id = StmtId(self.stmts.len() as u32);
        self.stmts.push(Stmt { kind, span });
        id
    }

    fn take_hir(&mut self) -> Hir {
        Hir {
            exprs: std::mem::take(&mut self.exprs),
            stmts: std::mem::take(&mut self.stmts),
            symbols: std::mem::take(&mut self.symbols),
        }
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(span, message));
    }
}

#[cfg(test)]
mod tests {
    use jtminus_syntax::parse;

    use super::*;

    fn resolve_source(source: &str) -> Result<ResolvedChunk, Vec<Diagnostic>> {
        let ast = parse(source).expect("syntax");
        resolve(&ast, &builtin_seed())
    }

    fn messages(diagnostics: &[Diagnostic]) -> Vec<&str> {
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.message.as_str())
            .collect()
    }

    #[test]
    fn reports_an_undefined_variable() {
        let diagnostics = resolve_source("print(nope);").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["undefined variable `nope`"]);
        assert!(diagnostics[0].span.start < diagnostics[0].span.end);
    }

    #[test]
    fn reports_a_duplicate_binding_in_the_same_scope() {
        let diagnostics = resolve_source("let x = 1; let x = 2;").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["duplicate binding `x`"]);
    }

    #[test]
    fn allows_shadowing_and_sees_the_outer_name_in_an_initializer() {
        resolve_source("let x = 1; { let x = x + 1; }").unwrap();
        let diagnostics = resolve_source("let x = x;").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["undefined variable `x`"]);
    }

    #[test]
    fn rejects_duplicate_parameters_and_a_return_outside_a_function() {
        let diagnostics = resolve_source("fn f(a, a) { a }").unwrap_err();
        assert!(messages(&diagnostics).contains(&"duplicate binding `a`"));
        let diagnostics = resolve_source("return 1;").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["return outside of a function"]);
    }

    #[test]
    fn type_checker_can_see_symbols_without_resolving_again() {
        let chunk = resolve_source("fn id(n) { n } let x = id(1);").unwrap();
        struct Count {
            functions: usize,
            globals: usize,
            locals: usize,
        }
        impl TypeChecker for Count {
            fn check(&mut self, chunk: &ResolvedChunk) -> Result<(), Vec<Diagnostic>> {
                for symbol in &chunk.symbols {
                    match symbol.kind {
                        SymbolKind::Function { .. } => self.functions += 1,
                        SymbolKind::Global(_) => self.globals += 1,
                        SymbolKind::Local(_) | SymbolKind::Builtin { .. } => {}
                    }
                }
                self.locals = chunk
                    .functions
                    .iter()
                    .map(|function| function.hir.symbols.len())
                    .sum();
                assert_eq!(chunk.functions[0].name, "id");
                assert!(matches!(
                    chunk.functions[0].hir.symbols[0].kind,
                    SymbolKind::Local(0)
                ));
                Ok(())
            }
        }
        let mut checker = Count {
            functions: 0,
            globals: 0,
            locals: 0,
        };
        checker.check(&chunk).unwrap();
        assert_eq!(
            (checker.functions, checker.globals, checker.locals),
            (1, 1, 1)
        );
    }
}

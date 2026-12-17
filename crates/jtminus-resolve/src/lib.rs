//! Lexical scopes, name resolution, and static types for JT-.
//!
//! Resolution replaces names with symbol ids. [`typecheck`] then checks the
//! resolved chunk. The two steps stay separate so a caller can inspect
//! symbols without running inference.

#![forbid(unsafe_code)]

use std::collections::HashMap;

use jtminus_syntax::{Ast, Diagnostic, Span};

mod hir;
mod types;

pub use hir::{
    Adt, Callee, EnumDef, Expr, ExprId, ExprKind, Extern, FieldDef, Hir, InterpPart, LValue,
    MatchArm, MethodDef, Pattern, Place, Stmt, StmtId, StmtKind, StructDef, Symbol, SymbolKind,
    VariantDef,
};
pub use types::{typecheck, StaticChecker, Ty};

/// Names already in scope when a chunk is resolved, plus the next free slots.
#[derive(Clone, Debug)]
pub struct ResolveSeed {
    pub bindings: Vec<(String, Extern)>,
    pub global_count: u32,
    pub function_count: u32,
    /// Definitions already in the session. New definitions are appended, and
    /// HIR indexes are positions in this list followed by the new ones.
    pub structs: Vec<StructDef>,
    pub enums: Vec<EnumDef>,
}

/// The built-in `print` function, and nothing else.
pub fn builtin_seed() -> ResolveSeed {
    ResolveSeed {
        bindings: vec![("print".to_string(), Extern::Builtin { arity: 1 })],
        global_count: 0,
        function_count: 0,
        structs: Vec::new(),
        enums: Vec::new(),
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
    pub structs: Vec<StructDef>,
    pub enums: Vec<EnumDef>,
    pub new_bindings: Vec<(String, Extern)>,
    /// Functions and globals introduced by this chunk, in definition order.
    pub symbols: Vec<Symbol>,
}

#[derive(Clone, Debug)]
pub struct ResolvedFunction {
    pub name: String,
    pub arity: u32,
    pub param_tys: Vec<Option<jtminus_syntax::TypeExpr>>,
    pub ret_ty: Option<jtminus_syntax::TypeExpr>,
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
        structs: Vec::new(),
        enums: Vec::new(),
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
    Function {
        index: u32,
        arity: u32,
    },
    Builtin {
        arity: u32,
    },
    #[allow(dead_code)]
    Struct(u32),
    #[allow(dead_code)]
    Enum(u32),
}

impl From<Extern> for Binding {
    fn from(binding: Extern) -> Self {
        match binding {
            Extern::Global(slot) => Binding::Global(slot),
            Extern::Function { index, arity } => Binding::Function { index, arity },
            Extern::Builtin { arity } => Binding::Builtin { arity },
            Extern::Struct(index) => Binding::Struct(index),
            Extern::Enum(index) => Binding::Enum(index),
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
    /// `while` and `for` bodies currently being resolved. Functions start at zero.
    loop_depth: u32,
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
            loop_depth: 0,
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
        let saved_loop = self.loop_depth;
        self.loop_depth = 0;
        self.in_function = true;
        self.next_local = 0;
        self.push_scope();
        for param in &function.params {
            self.bind_new(&param.name, param.span);
        }
        let body = self.resolve_expr(function.body);
        let local_count = self.next_local;
        self.pop_scope();
        self.in_function = false;
        self.loop_depth = saved_loop;
        ResolvedFunction {
            name: function.name,
            arity: function.params.len() as u32,
            param_tys: function
                .params
                .iter()
                .map(|param| param.ty.clone())
                .collect(),
            ret_ty: function.ret.clone(),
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
                ty,
                init,
            } => {
                let init = self.resolve_expr(init);
                let place = self.bind_new(&name, name_span);
                StmtKind::Let { place, ty, init }
            }
            jtminus_syntax::StmtKind::Assign { target, value } => {
                let value = self.resolve_expr(value);
                let target = self.resolve_lvalue(&target);
                StmtKind::Assign { target, value }
            }
            jtminus_syntax::StmtKind::While { cond, body } => {
                let cond = self.resolve_expr(cond);
                self.loop_depth += 1;
                let body = self.resolve_expr(body);
                self.loop_depth -= 1;
                StmtKind::While { cond, body }
            }
            jtminus_syntax::StmtKind::For {
                name,
                name_span,
                iter,
                body,
            } => {
                let iter = self.resolve_expr(iter);
                self.push_scope();
                let place = self.bind_ephemeral(&name, name_span);
                self.loop_depth += 1;
                let body = self.resolve_expr(body);
                self.loop_depth -= 1;
                self.pop_scope();
                StmtKind::For { place, iter, body }
            }
            jtminus_syntax::StmtKind::Break => {
                if self.loop_depth == 0 {
                    self.error(span, "break outside of a loop");
                }
                StmtKind::Break
            }
            jtminus_syntax::StmtKind::Continue => {
                if self.loop_depth == 0 {
                    self.error(span, "continue outside of a loop");
                }
                StmtKind::Continue
            }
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
            jtminus_syntax::ExprKind::Float(bits) => ExprKind::Float(bits),
            jtminus_syntax::ExprKind::Bool(value) => ExprKind::Bool(value),
            jtminus_syntax::ExprKind::Str(value) => ExprKind::Str(value),
            jtminus_syntax::ExprKind::Array(elems) => ExprKind::Array(
                elems
                    .into_iter()
                    .map(|elem| self.resolve_expr(elem))
                    .collect(),
            ),
            jtminus_syntax::ExprKind::Ident(name) => {
                ExprKind::Place(self.resolve_value(&name, span))
            }
            jtminus_syntax::ExprKind::Index { target, index } => ExprKind::Index {
                target: self.resolve_expr(target),
                index: self.resolve_expr(index),
            },
            jtminus_syntax::ExprKind::Slice { target, start, end } => ExprKind::Slice {
                target: self.resolve_expr(target),
                start: start.map(|expr| self.resolve_expr(expr)),
                end: end.map(|expr| self.resolve_expr(expr)),
            },
            jtminus_syntax::ExprKind::Range { start, end } => ExprKind::Range {
                start: self.resolve_expr(start),
                end: self.resolve_expr(end),
            },
            jtminus_syntax::ExprKind::Interp(parts) => {
                let parts = parts
                    .into_iter()
                    .map(|part| match part {
                        jtminus_syntax::InterpPart::Text(text) => InterpPart::Text(text),
                        jtminus_syntax::InterpPart::Expr(expr) => {
                            InterpPart::Expr(self.resolve_expr(expr))
                        }
                    })
                    .collect();
                ExprKind::Interp(parts)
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
            jtminus_syntax::ExprKind::StructLit { .. }
            | jtminus_syntax::ExprKind::Field { .. }
            | jtminus_syntax::ExprKind::Construct { .. }
            | jtminus_syntax::ExprKind::Match { .. }
            | jtminus_syntax::ExprKind::Try(_) => {
                self.error(
                    span,
                    "struct, enum, and match expressions are not resolved yet",
                );
                ExprKind::Int(0)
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
            Some(
                Binding::Global(_) | Binding::Local(_) | Binding::Struct(_) | Binding::Enum(_),
            ) => {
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
            Some(
                Binding::Function { .. }
                | Binding::Builtin { .. }
                | Binding::Struct(_)
                | Binding::Enum(_),
            ) => {
                self.error(span, format!("cannot use `{name}` as a value"));
                Place::Global(0)
            }
            None => {
                self.error(span, format!("undefined variable `{name}`"));
                Place::Global(0)
            }
        }
    }

    fn resolve_lvalue(&mut self, target: &jtminus_syntax::AssignTarget) -> LValue {
        match target {
            jtminus_syntax::AssignTarget::Name { name, name_span } => {
                LValue::Place(self.resolve_assign(name, *name_span))
            }
            jtminus_syntax::AssignTarget::Index { target, index } => LValue::Index {
                target: Box::new(self.resolve_lvalue(target)),
                index: self.resolve_expr(*index),
            },
            jtminus_syntax::AssignTarget::Field { .. } => {
                self.error(Span::new(0, 0), "field assignment is not resolved yet");
                LValue::Place(Place::Global(0))
            }
        }
    }

    fn resolve_assign(&mut self, name: &str, span: Span) -> Place {
        match self.lookup(name) {
            Some(Binding::Global(slot)) => Place::Global(slot),
            Some(Binding::Local(slot)) => Place::Local(slot),
            Some(
                Binding::Function { .. }
                | Binding::Builtin { .. }
                | Binding::Struct(_)
                | Binding::Enum(_),
            ) => {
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
        self.bind(name, span, true)
    }

    /// A `for` binding lives only in the loop body. It still occupies one slot,
    /// reused on every iteration, but the name is not exported from the chunk.
    fn bind_ephemeral(&mut self, name: &str, span: Span) -> Place {
        self.bind(name, span, false)
    }

    fn bind(&mut self, name: &str, span: Span, publish: bool) -> Place {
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
            if publish {
                self.chunk_symbols.push(symbol.clone());
                self.new_bindings
                    .push((name.to_string(), Extern::Global(slot)));
            }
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
                        SymbolKind::Local(_)
                        | SymbolKind::Builtin { .. }
                        | SymbolKind::Struct(_)
                        | SymbolKind::Enum(_) => {}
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

    fn type_messages(source: &str) -> Vec<String> {
        let chunk = resolve_source(source).expect("resolution");
        typecheck(&chunk)
            .unwrap_err()
            .into_iter()
            .map(|diagnostic| diagnostic.message)
            .collect()
    }

    #[test]
    fn type_error_for_int_plus_bool() {
        let messages = type_messages("1 + true");
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        assert!(messages
            .iter()
            .any(|message| message.contains("cannot add int and bool")));
    }

    #[test]
    fn annotation_mismatch_on_let() {
        let chunk = resolve_source("let x: bool = 1;").unwrap();
        let diagnostics = typecheck(&chunk).unwrap_err();
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("type error")));
        assert!(diagnostics[0].span.start < diagnostics[0].span.end);
    }

    #[test]
    fn break_and_continue_need_a_loop() {
        let diagnostics = resolve_source("break;").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["break outside of a loop"]);
        let diagnostics = resolve_source("continue;").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["continue outside of a loop"]);
        resolve_source("while true { break; continue; }").unwrap();
        resolve_source("for i in [1] { break; continue; }").unwrap();
        resolve_source("while true { { break; } }").unwrap();
        let diagnostics = resolve_source("fn f() { break; }").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["break outside of a loop"]);
        resolve_source("fn f() { while true { break; } }").unwrap();
        let diagnostics = resolve_source("for i in { break; [1] } { }").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["break outside of a loop"]);
        resolve_source("while true { for i in { break; [1] } { } }").unwrap();
    }

    #[test]
    fn infers_inc_as_int() {
        let chunk = resolve_source("fn inc(n) { n + 1 }").unwrap();
        typecheck(&chunk).unwrap();
        let mut checker = StaticChecker;
        checker
            .check(&resolve_source("fn inc(n) { n + 1 } inc(1) + 2").unwrap())
            .unwrap();
        let messages = type_messages("fn inc(n) { n + 1 } inc(true)");
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        let messages = type_messages("fn inc(n) { n + 1 } inc(1.0)");
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
    }

    #[test]
    fn for_binding_is_scoped_and_reuses_one_slot() {
        let diagnostics = resolve_source("for i in [1] { } i").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["undefined variable `i`"]);
        typecheck(&resolve_source("let i = 1; for i in [i] { i + 1; }").unwrap()).unwrap();
        let messages = type_messages("let i = 1; for i in i { }");
        assert!(messages
            .iter()
            .any(|message| message.contains("cannot iterate int")));
        let chunk =
            resolve_source("fn f(xs: [int]) { for i in xs { i; } for i in xs { i; } }").unwrap();
        assert_eq!(chunk.functions[0].local_count, 3);
        assert!(chunk.new_bindings.iter().all(|(name, _)| name != "i"));
    }

    #[test]
    fn stores_parameter_and_return_types() {
        let chunk = resolve_source("fn f(n: int) -> bool { n == 1 }").unwrap();
        assert_eq!(
            chunk.functions[0].param_tys,
            vec![Some(jtminus_syntax::TypeExpr::Named("int".to_string()))]
        );
        assert_eq!(
            chunk.functions[0].ret_ty,
            Some(jtminus_syntax::TypeExpr::Named("bool".to_string()))
        );
        let plain = resolve_source("fn id(n) { n }").unwrap();
        assert_eq!(plain.functions[0].param_tys, vec![None]);
        assert!(plain.functions[0].ret_ty.is_none());
    }

    #[test]
    fn lowers_index_assignment() {
        let chunk = resolve_source("let a = [1]; a[0] = 2;").unwrap();
        match &chunk.top.stmt(chunk.body[1]).kind {
            StmtKind::Assign {
                target: LValue::Index { target, .. },
                ..
            } => {
                assert!(matches!(target.as_ref(), LValue::Place(Place::Global(_))));
            }
            other => panic!("expected index assignment, got {other:?}"),
        }
        typecheck(&chunk).unwrap();
        let messages = type_messages("let a = [1]; a[0] = true;");
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        let messages = type_messages("let s = \"ab\"; s[0] = \"x\";");
        assert!(messages
            .iter()
            .any(|message| message.contains("cannot assign to index of str")));
    }

    #[test]
    fn checks_arrays_slices_ranges_and_templates() {
        typecheck(&resolve_source("let x: [int] = [];").unwrap()).unwrap();
        let messages = type_messages("let x = [];");
        assert!(messages
            .iter()
            .any(|message| message == "cannot infer element type"));
        let messages = type_messages("[1, true]");
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        typecheck(&resolve_source("let a = [1, 2, 3]; a[1..2][0] + a[0]").unwrap()).unwrap();
        typecheck(&resolve_source("let s = \"hi\"; s[0] + s[1..]").unwrap()).unwrap();
        typecheck(&resolve_source("for i in 0..10 { i + 1; }").unwrap()).unwrap();
        let messages = type_messages("for x in true { }");
        assert!(messages
            .iter()
            .any(|message| message.contains("type error: cannot iterate bool")));
        typecheck(&resolve_source("for c in \"ab\" { c + \"!\"; }").unwrap()).unwrap();
        typecheck(&resolve_source("\"a{1 + 2}b\"").unwrap()).unwrap();
        let messages = type_messages("\"a{[]}b\"");
        assert!(messages
            .iter()
            .any(|message| message == "cannot infer element type"));
        let messages = unknown_type_messages();
        assert!(messages
            .iter()
            .any(|message| message == "unknown type `integer`"));
    }

    /// The parser rejects unknown names itself. This builds the annotation
    /// directly so the checker still reports them.
    fn unknown_type_messages() -> Vec<String> {
        use jtminus_syntax::{Expr, ExprId, ExprKind, Span, Stmt, StmtId, StmtKind, TypeExpr};
        let span = Span::new(0, 7);
        let mut ast = jtminus_syntax::Ast::new();
        ast.exprs.push(Expr {
            kind: ExprKind::Int(1),
            span,
        });
        ast.stmts.push(Stmt {
            kind: StmtKind::Let {
                name: "x".to_string(),
                name_span: span,
                ty: Some(TypeExpr::Named("integer".to_string())),
                init: ExprId(0),
            },
            span,
        });
        ast.top_stmts.push(StmtId(0));
        let chunk = resolve(&ast, &builtin_seed()).expect("resolution");
        typecheck(&chunk)
            .unwrap_err()
            .into_iter()
            .map(|diagnostic| diagnostic.message)
            .collect()
    }

    #[test]
    fn numeric_promotion_and_rejected_mixes() {
        typecheck(&resolve_source("1 + 2.0").unwrap()).unwrap();
        typecheck(&resolve_source("let x: float = 1.5 + 2;").unwrap()).unwrap();
        let messages = type_messages("let x: float = 1;");
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        let messages = type_messages("1.0 % 2");
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        typecheck(&resolve_source("1 < 2.0").unwrap()).unwrap();
        let messages = type_messages("1 == 1.0");
        assert!(messages
            .iter()
            .any(|message| message.contains("cannot compare int and float")));
        let messages = type_messages("fn f(n) { n + 1.0 } f(1) + f(1.0)");
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        typecheck(&resolve_source("fn f(n) { n + 1.0 } f(1)").unwrap()).unwrap();
        typecheck(&resolve_source("fn f(n) { n + 1.0 } f(1.0)").unwrap()).unwrap();
        let messages = type_messages("fn f(n) { n + 1.0 } f(true)");
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        typecheck(&resolve_source("fn id(x) { x } id(1) + 2").unwrap()).unwrap();
        typecheck(&resolve_source("fn early() { return 7; 1 } early()").unwrap()).unwrap();
        typecheck(&resolve_source("fn f() { return 1; } f() + 2").unwrap()).unwrap();
        typecheck(&resolve_source("fn f(c) { if c { return 1; } else { 2 } } f(true)").unwrap())
            .unwrap();
        assert!(type_messages("fn f() -> int { }")
            .iter()
            .any(|message| message.contains("type error")));
        let messages = type_messages("fn id(x) { x } id([])");
        assert!(messages
            .iter()
            .any(|message| message == "cannot infer element type"));
    }
}

//! Monomorphic type inference for a resolved chunk.
//!
//! Function signatures are declared before any body is checked, so a
//! function can call itself. Unconstrained variables become `unit` at the
//! end of the chunk. An array element that is still unknown is an error.

use std::collections::{HashMap, HashSet};

use jtminus_syntax::{BinaryOp, Diagnostic, Span, TypeExpr, UnaryOp};

use crate::{
    Callee, ExprId, ExprKind, InterpPart, LValue, Place, ResolvedChunk, StmtId, StmtKind,
    SymbolKind, TypeChecker,
};

/// A solved type. During inference, variables live only inside the checker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ty {
    Int,
    Float,
    Bool,
    Str,
    Unit,
    Array(Box<Ty>),
    Fun { params: Vec<Ty>, ret: Box<Ty> },
    Range,
    Struct(u32),
    Enum(u32),
    Option(Box<Ty>),
    Result(Box<Ty>, Box<Ty>),
    Error,
}

/// Runs [`typecheck`] on one resolved chunk.
pub struct StaticChecker;

impl TypeChecker for StaticChecker {
    fn check(&mut self, chunk: &ResolvedChunk) -> Result<(), Vec<Diagnostic>> {
        self::typecheck(chunk)
    }
}

pub fn typecheck(chunk: &ResolvedChunk) -> Result<(), Vec<Diagnostic>> {
    let mut cx = Cx::new(chunk);
    let sigs = cx.predeclare();
    for (index, sig) in sigs.iter().enumerate() {
        cx.check_function(index, sig);
    }
    cx.check_top();
    cx.finish();
    if cx.diagnostics.is_empty() {
        Ok(())
    } else {
        Err(cx.diagnostics)
    }
}

#[derive(Clone, Debug)]
enum Node {
    Unbound,
    /// Integer or float, not chosen yet. Defaults to int.
    Num,
    Int,
    Float,
    Bool,
    Str,
    Unit,
    Range,
    Error,
    Array(u32),
    Fun {
        params: Vec<u32>,
        ret: u32,
    },
    #[allow(dead_code)]
    Struct(u32),
    #[allow(dead_code)]
    Enum(u32),
    #[allow(dead_code)]
    Option(u32),
    #[allow(dead_code)]
    Result(u32, u32),
}

#[derive(Clone)]
struct Sig {
    params: Vec<u32>,
    ret: u32,
}

enum Which {
    Top,
    Func(usize),
}

struct Cx<'a> {
    chunk: &'a ResolvedChunk,
    which: Which,
    nodes: Vec<Node>,
    parent: Vec<u32>,
    diagnostics: Vec<Diagnostic>,
    element_sites: Vec<(u32, Span)>,
    locals: HashMap<u32, u32>,
    globals: HashMap<u32, u32>,
    /// Session function index → signature for functions declared in this chunk.
    sigs: HashMap<u32, Sig>,
    ret: Option<u32>,
    int: u32,
    float: u32,
    bool_ty: u32,
    str_ty: u32,
    unit: u32,
    range: u32,
    error: u32,
}

impl<'a> Cx<'a> {
    fn new(chunk: &'a ResolvedChunk) -> Self {
        let mut cx = Self {
            chunk,
            which: Which::Top,
            nodes: Vec::new(),
            parent: Vec::new(),
            diagnostics: Vec::new(),
            element_sites: Vec::new(),
            locals: HashMap::new(),
            globals: HashMap::new(),
            sigs: HashMap::new(),
            ret: None,
            int: 0,
            float: 0,
            bool_ty: 0,
            str_ty: 0,
            unit: 0,
            range: 0,
            error: 0,
        };
        cx.int = cx.primitive(Node::Int);
        cx.float = cx.primitive(Node::Float);
        cx.bool_ty = cx.primitive(Node::Bool);
        cx.str_ty = cx.primitive(Node::Str);
        cx.unit = cx.primitive(Node::Unit);
        cx.range = cx.primitive(Node::Range);
        cx.error = cx.primitive(Node::Error);
        cx
    }

    fn primitive(&mut self, node: Node) -> u32 {
        let id = self.nodes.len() as u32;
        self.nodes.push(node);
        self.parent.push(id);
        id
    }

    fn fresh(&mut self) -> u32 {
        self.primitive(Node::Unbound)
    }

    fn fresh_element(&mut self, span: Span) -> u32 {
        let id = self.fresh();
        self.element_sites.push((id, span));
        id
    }

    fn mark_element(&mut self, ty: u32, span: Span) {
        let root = self.find(ty);
        if matches!(self.nodes[root as usize], Node::Unbound) {
            self.element_sites.push((root, span));
        }
    }

    fn array_ty(&mut self, elem: u32) -> u32 {
        self.primitive(Node::Array(elem))
    }

    fn fun_ty(&mut self, params: Vec<u32>, ret: u32) -> u32 {
        self.primitive(Node::Fun { params, ret })
    }

    fn find(&mut self, mut ty: u32) -> u32 {
        let mut root = ty;
        while self.parent[root as usize] != root {
            root = self.parent[root as usize];
        }
        while ty != root {
            let next = self.parent[ty as usize];
            self.parent[ty as usize] = root;
            ty = next;
        }
        root
    }

    fn node(&mut self, ty: u32) -> Node {
        let root = self.find(ty);
        self.nodes[root as usize].clone()
    }

    fn link(&mut self, child: u32, parent: u32) {
        if child != parent {
            self.parent[child as usize] = parent;
        }
    }

    fn is_error(&mut self, ty: u32) -> bool {
        matches!(self.node(ty), Node::Error)
    }

    fn make_num(&mut self, ty: u32) {
        let root = self.find(ty);
        if matches!(self.nodes[root as usize], Node::Unbound) {
            self.nodes[root as usize] = Node::Num;
        }
    }

    fn unify(&mut self, a: u32, b: u32, span: Span) -> bool {
        let a = self.find(a);
        let b = self.find(b);
        if a == b {
            return true;
        }
        let na = self.nodes[a as usize].clone();
        let nb = self.nodes[b as usize].clone();
        match (na, nb) {
            (Node::Error, _) | (_, Node::Error) => true,
            (Node::Unbound, Node::Unbound) => {
                self.link(a, b);
                true
            }
            (Node::Unbound, _) => {
                self.link(a, b);
                true
            }
            (_, Node::Unbound) => {
                self.link(b, a);
                true
            }
            (Node::Num, Node::Num) => {
                self.link(a, b);
                true
            }
            (Node::Num, Node::Int) | (Node::Int, Node::Num) => {
                let (num, int_node) = if matches!(self.nodes[a as usize], Node::Num) {
                    (a, b)
                } else {
                    (b, a)
                };
                self.link(num, int_node);
                true
            }
            (Node::Num, Node::Float) | (Node::Float, Node::Num) => {
                let (num, float_node) = if matches!(self.nodes[a as usize], Node::Num) {
                    (a, b)
                } else {
                    (b, a)
                };
                self.link(num, float_node);
                true
            }
            (Node::Int, Node::Int)
            | (Node::Float, Node::Float)
            | (Node::Bool, Node::Bool)
            | (Node::Str, Node::Str)
            | (Node::Unit, Node::Unit)
            | (Node::Range, Node::Range) => {
                self.link(a, b);
                true
            }
            (Node::Array(x), Node::Array(y)) => {
                let ok = self.unify(x, y, span);
                if ok {
                    let a = self.find(a);
                    let b = self.find(b);
                    if a != b {
                        self.link(a, b);
                    }
                }
                ok
            }
            (
                Node::Fun {
                    params: p1,
                    ret: r1,
                },
                Node::Fun {
                    params: p2,
                    ret: r2,
                },
            ) => {
                if p1.len() != p2.len() {
                    self.expected_found(span, a, b);
                    false
                } else {
                    let mut ok = true;
                    for (x, y) in p1.into_iter().zip(p2) {
                        ok &= self.unify(x, y, span);
                    }
                    ok &= self.unify(r1, r2, span);
                    if ok {
                        let a = self.find(a);
                        let b = self.find(b);
                        if a != b {
                            self.link(a, b);
                        }
                    }
                    ok
                }
            }
            _ => {
                self.expected_found(span, a, b);
                false
            }
        }
    }

    fn expected_found(&mut self, span: Span, expected: u32, found: u32) {
        if self.is_error(expected) || self.is_error(found) {
            return;
        }
        let expected = self.render(expected);
        let found = self.render(found);
        self.error(
            span,
            format!("type error: expected {expected}, found {found}"),
        );
    }

    fn render(&mut self, ty: u32) -> String {
        self.render_depth(ty, 8)
    }

    fn render_depth(&mut self, ty: u32, depth: u32) -> String {
        if depth == 0 {
            return "...".to_string();
        }
        match self.node(ty) {
            Node::Unbound => "?".to_string(),
            Node::Num => "number".to_string(),
            Node::Int => "int".to_string(),
            Node::Float => "float".to_string(),
            Node::Bool => "bool".to_string(),
            Node::Str => "str".to_string(),
            Node::Unit => "unit".to_string(),
            Node::Range => "range".to_string(),
            Node::Error => "error".to_string(),
            Node::Array(elem) => format!("[{}]", self.render_depth(elem, depth - 1)),
            Node::Fun { params, ret } => {
                let mut parts = Vec::with_capacity(params.len());
                for param in params {
                    parts.push(self.render_depth(param, depth - 1));
                }
                format!(
                    "fn({}) -> {}",
                    parts.join(", "),
                    self.render_depth(ret, depth - 1)
                )
            }
            Node::Struct(index) => self
                .chunk
                .structs
                .get(index as usize)
                .map(|def| def.name.clone())
                .unwrap_or_else(|| "struct".to_string()),
            Node::Enum(index) => self
                .chunk
                .enums
                .get(index as usize)
                .map(|def| def.name.clone())
                .unwrap_or_else(|| "enum".to_string()),
            Node::Option(inner) => format!("Option<{}>", self.render_depth(inner, depth - 1)),
            Node::Result(ok, err) => format!(
                "Result<{}, {}>",
                self.render_depth(ok, depth - 1),
                self.render_depth(err, depth - 1)
            ),
        }
    }

    fn error(&mut self, span: Span, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic::error(span, message));
    }

    fn cannot(&mut self, span: Span, verb: &str, lhs: u32, rhs: u32) -> u32 {
        if self.is_error(lhs) || self.is_error(rhs) {
            return self.error;
        }
        let left = self.render(lhs);
        let right = self.render(rhs);
        self.error(
            span,
            format!("type error: cannot {verb} {left} and {right}"),
        );
        self.error
    }

    fn predeclare(&mut self) -> Vec<Sig> {
        let bound: Vec<(String, u32)> = self
            .chunk
            .symbols
            .iter()
            .filter_map(|symbol| match symbol.kind {
                SymbolKind::Function { index, .. } => Some((symbol.name.clone(), index)),
                _ => None,
            })
            .collect();
        let mut bound_at = 0;
        let mut sigs = Vec::with_capacity(self.chunk.functions.len());
        for func in &self.chunk.functions {
            let param_spans: Vec<Span> = func
                .hir
                .symbols
                .iter()
                .filter_map(|symbol| match symbol.kind {
                    SymbolKind::Local(_) => Some(symbol.span),
                    _ => None,
                })
                .take(func.param_tys.len())
                .collect();
            let params =
                func.param_tys
                    .iter()
                    .enumerate()
                    .map(|(index, ty)| match ty {
                        Some(ty) => self
                            .lower_type(ty, param_spans.get(index).copied().unwrap_or(func.span)),
                        None => self.fresh(),
                    })
                    .collect();
            let ret = match &func.ret_ty {
                Some(ty) => self.lower_type(ty, func.span),
                None => self.fresh(),
            };
            let sig = Sig { params, ret };
            if bound_at < bound.len() && bound[bound_at].0 == func.name {
                self.sigs.insert(bound[bound_at].1, sig.clone());
                bound_at += 1;
            }
            sigs.push(sig);
        }
        sigs
    }

    fn lower_type(&mut self, ty: &TypeExpr, span: Span) -> u32 {
        match ty {
            TypeExpr::Named(name) => match name.as_str() {
                "int" => self.int,
                "float" => self.float,
                "bool" => self.bool_ty,
                "str" => self.str_ty,
                "unit" => self.unit,
                _ => {
                    self.error(span, format!("unknown type `{name}`"));
                    self.error
                }
            },
            TypeExpr::Array(elem) => {
                let elem = self.lower_type(elem, span);
                self.array_ty(elem)
            }
            TypeExpr::Fun { params, ret } => {
                let params = params.iter().map(|ty| self.lower_type(ty, span)).collect();
                let ret = self.lower_type(ret, span);
                self.fun_ty(params, ret)
            }
            TypeExpr::App { name, args } => {
                self.error(span, format!("unknown type `{name}`"));
                let _ = args;
                self.error
            }
        }
    }

    fn check_function(&mut self, index: usize, sig: &Sig) {
        self.which = Which::Func(index);
        self.locals.clear();
        for (slot, ty) in sig.params.iter().enumerate() {
            self.locals.insert(slot as u32, *ty);
        }
        self.ret = Some(sig.ret);
        let body = self.chunk.functions[index].body;
        self.eval_expr(body, Some(sig.ret));
        self.ret = None;
        self.locals.clear();
    }

    fn check_top(&mut self) {
        self.which = Which::Top;
        self.locals.clear();
        self.ret = None;
        let body: Vec<StmtId> = self.chunk.body.clone();
        for stmt in body {
            self.check_stmt(stmt);
        }
        if let Some(tail) = self.chunk.tail {
            self.eval_expr(tail, None);
        }
    }

    fn hir_expr(&self, id: ExprId) -> (ExprKind, Span) {
        let hir = match self.which {
            Which::Top => &self.chunk.top,
            Which::Func(index) => &self.chunk.functions[index].hir,
        };
        let expr = hir.expr(id);
        (expr.kind.clone(), expr.span)
    }

    fn ends_with_return(&self, stmts: &[StmtId]) -> bool {
        let Some(last) = stmts.last() else {
            return false;
        };
        matches!(self.hir_stmt(*last).0, StmtKind::Return { .. })
    }

    fn hir_stmt(&self, id: StmtId) -> (StmtKind, Span) {
        let hir = match self.which {
            Which::Top => &self.chunk.top,
            Which::Func(index) => &self.chunk.functions[index].hir,
        };
        let stmt = hir.stmt(id);
        (stmt.kind.clone(), stmt.span)
    }

    fn check_stmt(&mut self, id: StmtId) {
        let (kind, span) = self.hir_stmt(id);
        match kind {
            StmtKind::Let { place, ty, init } => {
                let bound = if let Some(ty) = ty {
                    let expected = self.lower_type(&ty, span);
                    self.eval_expr(init, Some(expected));
                    expected
                } else {
                    self.eval_expr(init, None)
                };
                self.bind_place(place, bound);
            }
            StmtKind::Assign { target, value } => {
                let slot = self.lvalue_ty(&target, span);
                self.eval_expr(value, Some(slot));
            }
            StmtKind::While { cond, body } => {
                self.eval_expr(cond, Some(self.bool_ty));
                self.eval_expr(body, None);
            }
            StmtKind::For { place, iter, body } => {
                let iter_ty = self.eval_expr(iter, None);
                let elem = self.iterate(iter_ty, span);
                self.bind_place(place, elem);
                self.eval_expr(body, None);
            }
            StmtKind::Break | StmtKind::Continue => {}
            StmtKind::Return { value } => {
                if let Some(ret) = self.ret {
                    self.eval_expr(value, Some(ret));
                } else {
                    self.eval_expr(value, None);
                }
            }
            StmtKind::Expr(expr) => {
                self.eval_expr(expr, None);
            }
        }
    }

    fn eval_expr(&mut self, id: ExprId, expected: Option<u32>) -> u32 {
        let (kind, span) = self.hir_expr(id);
        let ty = self.eval_kind(kind, span, expected);
        if let Some(expected) = expected {
            self.unify(ty, expected, span);
        }
        ty
    }

    fn eval_kind(&mut self, kind: ExprKind, span: Span, expected: Option<u32>) -> u32 {
        match kind {
            ExprKind::Int(_) => self.int,
            ExprKind::Float(_) => self.float,
            ExprKind::Bool(_) => self.bool_ty,
            ExprKind::Str(_) => self.str_ty,
            ExprKind::Array(elems) => self.array_literal(&elems, span, expected),
            ExprKind::Place(place) => self.place_ty(place),
            ExprKind::Index { target, index } => {
                let target_ty = self.eval_expr(target, None);
                let index_ty = self.eval_expr(index, None);
                self.index_ty(target_ty, index_ty, span)
            }
            ExprKind::Slice { target, start, end } => {
                let target_ty = self.eval_expr(target, None);
                let start_ty = start.map(|expr| self.eval_expr(expr, None));
                let end_ty = end.map(|expr| self.eval_expr(expr, None));
                self.slice_ty(target_ty, start_ty, end_ty, span)
            }
            ExprKind::Range { start, end } => {
                let start_ty = self.eval_expr(start, Some(self.int));
                let end_ty = self.eval_expr(end, Some(self.int));
                if self.is_error(start_ty) || self.is_error(end_ty) {
                    self.error
                } else {
                    self.range
                }
            }
            ExprKind::Interp(parts) => {
                for part in parts {
                    if let InterpPart::Expr(expr) = part {
                        self.eval_expr(expr, None);
                    }
                }
                self.str_ty
            }
            ExprKind::Unary { op, expr } => {
                let ty = self.eval_expr(expr, None);
                self.unary(op, ty, span)
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let lhs = self.eval_expr(lhs, None);
                let rhs = self.eval_expr(rhs, None);
                self.binary(op, lhs, rhs, span)
            }
            ExprKind::Call { callee, args } => self.call(callee, &args, span),
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => self.if_expr(cond, then_branch, else_branch, expected),
            ExprKind::Block { stmts, tail } => {
                for stmt in &stmts {
                    self.check_stmt(*stmt);
                }
                match tail {
                    Some(tail) => {
                        let ty = self.eval_expr(tail, expected);
                        expected.unwrap_or(ty)
                    }
                    // `return` does not produce a block value. A block that
                    // exits through `return` takes the function result type
                    // when that type is already known, so `fn f() { return 1; }`
                    // is an int and `if c { return 1; } else { 2 }` agrees.
                    None if self.ends_with_return(&stmts) => {
                        expected.or(self.ret).unwrap_or(self.unit)
                    }
                    None => self.unit,
                }
            }
            ExprKind::StructLit { .. }
            | ExprKind::Field { .. }
            | ExprKind::Construct { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::Match { .. }
            | ExprKind::Try(_) => {
                self.error(
                    span,
                    "struct, enum, and match expressions are not type-checked yet",
                );
                self.error
            }
        }
    }

    fn array_literal(&mut self, elems: &[ExprId], span: Span, expected: Option<u32>) -> u32 {
        if elems.is_empty() {
            return self.empty_array(span, expected);
        }
        let elem = self
            .element_hint(expected, span)
            .unwrap_or_else(|| self.fresh());
        for elem_expr in elems {
            self.eval_expr(*elem_expr, Some(elem));
        }
        self.array_ty(elem)
    }

    fn empty_array(&mut self, span: Span, expected: Option<u32>) -> u32 {
        let Some(expected) = expected else {
            let elem = self.fresh_element(span);
            return self.array_ty(elem);
        };
        if self.is_error(expected) {
            return self.error;
        }
        match self.node(expected) {
            Node::Array(elem) => {
                self.mark_element(elem, span);
                self.array_ty(elem)
            }
            Node::Unbound => {
                let elem = self.fresh_element(span);
                let arr = self.array_ty(elem);
                self.unify(expected, arr, span);
                arr
            }
            Node::Error => self.error,
            _ => {
                let elem = self.fresh();
                self.array_ty(elem)
            }
        }
    }

    /// Element type when `expected` is already an array or an unbound variable.
    fn element_hint(&mut self, expected: Option<u32>, span: Span) -> Option<u32> {
        let expected = expected?;
        if self.is_error(expected) {
            return Some(self.error);
        }
        match self.node(expected) {
            Node::Array(elem) => Some(elem),
            Node::Unbound => {
                let elem = self.fresh();
                let arr = self.array_ty(elem);
                self.unify(expected, arr, span);
                Some(elem)
            }
            _ => None,
        }
    }

    fn if_expr(
        &mut self,
        cond: ExprId,
        then_branch: ExprId,
        else_branch: Option<ExprId>,
        expected: Option<u32>,
    ) -> u32 {
        self.eval_expr(cond, Some(self.bool_ty));
        match else_branch {
            Some(else_branch) => {
                if let Some(expected) = expected {
                    self.eval_expr(then_branch, Some(expected));
                    self.eval_expr(else_branch, Some(expected));
                    expected
                } else {
                    let then_ty = self.eval_expr(then_branch, None);
                    self.eval_expr(else_branch, Some(then_ty));
                    then_ty
                }
            }
            None => {
                let before = self.diagnostics.len();
                self.eval_expr(then_branch, Some(self.unit));
                if self.diagnostics.len() != before {
                    self.error
                } else {
                    self.unit
                }
            }
        }
    }

    fn unary(&mut self, op: UnaryOp, ty: u32, span: Span) -> u32 {
        if self.is_error(ty) {
            return self.error;
        }
        match op {
            UnaryOp::Neg => match self.node(ty) {
                Node::Int | Node::Unbound => {
                    self.unify(ty, self.int, span);
                    self.int
                }
                Node::Float => self.float,
                Node::Num => ty,
                Node::Error => self.error,
                _ => {
                    let name = self.render(ty);
                    self.error(span, format!("type error: cannot negate {name}"));
                    self.error
                }
            },
            UnaryOp::Not => match self.node(ty) {
                Node::Bool | Node::Unbound => {
                    self.unify(ty, self.bool_ty, span);
                    self.bool_ty
                }
                Node::Error => self.error,
                _ => {
                    let name = self.render(ty);
                    self.error(span, format!("type error: `!` expects bool, found {name}"));
                    self.error
                }
            },
        }
    }

    fn binary(&mut self, op: BinaryOp, lhs: u32, rhs: u32, span: Span) -> u32 {
        match op {
            BinaryOp::Add => self.add(lhs, rhs, span),
            BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => self.arith(op, lhs, rhs, span),
            BinaryOp::Rem => self.remainder(lhs, rhs, span),
            BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq => {
                let ty = self.arith(op, lhs, rhs, span);
                if ty == self.error || self.is_error(ty) {
                    self.error
                } else {
                    self.bool_ty
                }
            }
            BinaryOp::Eq | BinaryOp::NotEq => self.equality(lhs, rhs, span),
            BinaryOp::And | BinaryOp::Or => self.logic(lhs, rhs, span),
        }
    }

    fn add(&mut self, lhs: u32, rhs: u32, span: Span) -> u32 {
        if self.is_error(lhs) || self.is_error(rhs) {
            return self.error;
        }
        let left = self.node(lhs);
        let right = self.node(rhs);
        if matches!(left, Node::Str) || matches!(right, Node::Str) {
            return self.string_add(lhs, rhs, span);
        }
        self.arith(BinaryOp::Add, lhs, rhs, span)
    }

    fn string_add(&mut self, lhs: u32, rhs: u32, span: Span) -> u32 {
        match (self.node(lhs), self.node(rhs)) {
            (Node::Error, _) | (_, Node::Error) => self.error,
            (Node::Str, Node::Str) | (Node::Str, Node::Unbound) | (Node::Unbound, Node::Str) => {
                self.unify(lhs, self.str_ty, span);
                self.unify(rhs, self.str_ty, span);
                self.str_ty
            }
            _ => self.cannot(span, "add", lhs, rhs),
        }
    }

    fn arith(&mut self, op: BinaryOp, lhs: u32, rhs: u32, span: Span) -> u32 {
        if self.is_error(lhs) || self.is_error(rhs) {
            return self.error;
        }
        let verb = arith_verb(op);
        match (self.node(lhs), self.node(rhs)) {
            (Node::Error, _) | (_, Node::Error) => self.error,
            (Node::Int, Node::Int) => self.int,
            (Node::Float, Node::Float) | (Node::Int, Node::Float) | (Node::Float, Node::Int) => {
                self.float
            }
            (Node::Num, Node::Float) | (Node::Float, Node::Num) => self.float,
            (Node::Num, Node::Int) => lhs,
            (Node::Int, Node::Num) => rhs,
            (Node::Num, Node::Num) => {
                self.unify(lhs, rhs, span);
                lhs
            }
            (Node::Unbound, Node::Int) | (Node::Int, Node::Unbound) => {
                self.unify(lhs, self.int, span);
                self.unify(rhs, self.int, span);
                self.int
            }
            (Node::Unbound, Node::Float) | (Node::Float, Node::Unbound) => {
                if matches!(self.node(lhs), Node::Unbound) {
                    self.make_num(lhs);
                }
                if matches!(self.node(rhs), Node::Unbound) {
                    self.make_num(rhs);
                }
                self.float
            }
            (Node::Unbound, Node::Num) => {
                self.unify(lhs, rhs, span);
                rhs
            }
            (Node::Num, Node::Unbound) => {
                self.unify(lhs, rhs, span);
                lhs
            }
            (Node::Unbound, Node::Unbound) => {
                self.unify(lhs, self.int, span);
                self.unify(rhs, self.int, span);
                self.int
            }
            _ => self.cannot(span, verb, lhs, rhs),
        }
    }

    fn remainder(&mut self, lhs: u32, rhs: u32, span: Span) -> u32 {
        if self.is_error(lhs) || self.is_error(rhs) {
            return self.error;
        }
        match (self.node(lhs), self.node(rhs)) {
            (Node::Error, _) | (_, Node::Error) => self.error,
            (Node::Int, Node::Int)
            | (Node::Unbound, Node::Int)
            | (Node::Int, Node::Unbound)
            | (Node::Unbound, Node::Unbound)
            | (Node::Num, Node::Int)
            | (Node::Int, Node::Num)
            | (Node::Num, Node::Unbound)
            | (Node::Unbound, Node::Num)
            | (Node::Num, Node::Num) => {
                self.unify(lhs, self.int, span);
                self.unify(rhs, self.int, span);
                self.int
            }
            _ => self.cannot(span, "take the remainder of", lhs, rhs),
        }
    }

    fn equality(&mut self, lhs: u32, rhs: u32, span: Span) -> u32 {
        if self.is_error(lhs) || self.is_error(rhs) {
            return self.error;
        }
        let left = self.node(lhs);
        let right = self.node(rhs);
        if !eq_base(&left) || !eq_base(&right) {
            return self.cannot(span, "compare", lhs, rhs);
        }
        let compatible = matches!(
            (&left, &right),
            (Node::Unbound, _)
                | (_, Node::Unbound)
                | (Node::Int, Node::Int)
                | (Node::Float, Node::Float)
                | (Node::Bool, Node::Bool)
                | (Node::Str, Node::Str)
                | (Node::Unit, Node::Unit)
                | (Node::Num, Node::Num)
                | (Node::Num, Node::Int)
                | (Node::Int, Node::Num)
                | (Node::Num, Node::Float)
                | (Node::Float, Node::Num)
        );
        if !compatible {
            return self.cannot(span, "compare", lhs, rhs);
        }
        if self.unify(lhs, rhs, span) {
            self.bool_ty
        } else {
            self.error
        }
    }

    fn logic(&mut self, lhs: u32, rhs: u32, span: Span) -> u32 {
        if self.is_error(lhs) || self.is_error(rhs) {
            return self.error;
        }
        let left_ok = matches!(self.node(lhs), Node::Bool | Node::Unbound);
        let right_ok = matches!(self.node(rhs), Node::Bool | Node::Unbound);
        if left_ok && right_ok {
            self.unify(lhs, self.bool_ty, span);
            self.unify(rhs, self.bool_ty, span);
            self.bool_ty
        } else {
            self.cannot(span, "combine", lhs, rhs)
        }
    }

    fn index_ty(&mut self, target: u32, index: u32, span: Span) -> u32 {
        self.unify(index, self.int, span);
        if self.is_error(target) {
            return self.error;
        }
        match self.node(target) {
            Node::Array(elem) => elem,
            Node::Str => self.str_ty,
            Node::Unbound => {
                let elem = self.fresh();
                let arr = self.array_ty(elem);
                self.unify(target, arr, span);
                elem
            }
            Node::Error => self.error,
            _ => {
                let name = self.render(target);
                self.error(span, format!("type error: cannot index {name}"));
                self.error
            }
        }
    }

    fn slice_ty(&mut self, target: u32, start: Option<u32>, end: Option<u32>, span: Span) -> u32 {
        if let Some(start) = start {
            self.unify(start, self.int, span);
        }
        if let Some(end) = end {
            self.unify(end, self.int, span);
        }
        if self.is_error(target) {
            return self.error;
        }
        match self.node(target) {
            Node::Array(_) => self.find(target),
            Node::Str => self.str_ty,
            Node::Unbound => {
                let elem = self.fresh();
                let arr = self.array_ty(elem);
                self.unify(target, arr, span);
                self.find(target)
            }
            Node::Error => self.error,
            _ => {
                let name = self.render(target);
                self.error(span, format!("type error: cannot slice {name}"));
                self.error
            }
        }
    }

    fn iterate(&mut self, iter: u32, span: Span) -> u32 {
        if self.is_error(iter) {
            return self.error;
        }
        match self.node(iter) {
            Node::Array(elem) => elem,
            Node::Str => self.str_ty,
            Node::Range => self.int,
            Node::Unbound => {
                let elem = self.fresh();
                let arr = self.array_ty(elem);
                self.unify(iter, arr, span);
                elem
            }
            Node::Error => self.error,
            _ => {
                let name = self.render(iter);
                self.error(span, format!("type error: cannot iterate {name}"));
                self.error
            }
        }
    }

    fn call(&mut self, callee: Callee, args: &[ExprId], _span: Span) -> u32 {
        match callee {
            Callee::Builtin => {
                for arg in args {
                    self.eval_expr(*arg, None);
                }
                self.unit
            }
            Callee::Function(index) => {
                let Some(sig) = self.sigs.get(&index).cloned() else {
                    for arg in args {
                        self.eval_expr(*arg, None);
                    }
                    return self.fresh();
                };
                if sig.params.len() != args.len() {
                    for arg in args {
                        self.eval_expr(*arg, None);
                    }
                    return self.error;
                }
                for (arg, param) in args.iter().zip(sig.params) {
                    self.eval_expr(*arg, Some(param));
                }
                sig.ret
            }
        }
    }

    fn lvalue_ty(&mut self, target: &LValue, span: Span) -> u32 {
        match target {
            LValue::Place(place) => self.place_ty(*place),
            LValue::Index { target, index } => {
                let container = self.lvalue_ty(target, span);
                self.eval_expr(*index, Some(self.int));
                if self.is_error(container) {
                    return self.error;
                }
                match self.node(container) {
                    Node::Array(elem) => elem,
                    Node::Unbound => {
                        let elem = self.fresh();
                        let arr = self.array_ty(elem);
                        self.unify(container, arr, span);
                        elem
                    }
                    Node::Error => self.error,
                    _ => {
                        let name = self.render(container);
                        self.error(
                            span,
                            format!("type error: cannot assign to index of {name}"),
                        );
                        self.error
                    }
                }
            }
            LValue::Field { .. } => {
                self.error(span, "field assignment is not type-checked yet");
                self.error
            }
        }
    }

    fn place_ty(&mut self, place: Place) -> u32 {
        match place {
            Place::Local(slot) => {
                if let Some(ty) = self.locals.get(&slot).copied() {
                    ty
                } else {
                    let ty = self.fresh();
                    self.locals.insert(slot, ty);
                    ty
                }
            }
            Place::Global(slot) => {
                if let Some(ty) = self.globals.get(&slot).copied() {
                    ty
                } else {
                    let ty = self.fresh();
                    self.globals.insert(slot, ty);
                    ty
                }
            }
        }
    }

    fn bind_place(&mut self, place: Place, ty: u32) {
        match place {
            Place::Local(slot) => {
                self.locals.insert(slot, ty);
            }
            Place::Global(slot) => {
                self.globals.insert(slot, ty);
            }
        }
    }

    fn finish(&mut self) {
        let sites = std::mem::take(&mut self.element_sites);
        let mut seen = HashSet::new();
        for (var, span) in sites {
            let root = self.find(var);
            if !seen.insert(root) {
                continue;
            }
            if matches!(self.nodes[root as usize], Node::Unbound) {
                self.error(span, "cannot infer element type");
                self.nodes[root as usize] = Node::Error;
            }
        }
        for index in 0..self.nodes.len() {
            if self.parent[index] != index as u32 {
                continue;
            }
            match self.nodes[index] {
                Node::Unbound => self.nodes[index] = Node::Unit,
                Node::Num => self.nodes[index] = Node::Int,
                _ => {}
            }
        }
    }
}

fn arith_verb(op: BinaryOp) -> &'static str {
    match op {
        BinaryOp::Add => "add",
        BinaryOp::Sub => "subtract",
        BinaryOp::Mul => "multiply",
        BinaryOp::Div => "divide",
        BinaryOp::Rem => "take the remainder of",
        BinaryOp::Eq | BinaryOp::NotEq => "compare",
        BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq => "order",
        BinaryOp::And | BinaryOp::Or => "combine",
    }
}

fn eq_base(node: &Node) -> bool {
    matches!(
        node,
        Node::Int
            | Node::Float
            | Node::Bool
            | Node::Str
            | Node::Unit
            | Node::Unbound
            | Node::Num
            | Node::Error
    )
}

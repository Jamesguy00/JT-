//! Monomorphic type inference for a resolved chunk.
//!
//! Function signatures are declared before any body is checked, so a
//! function can call itself. Unconstrained variables become `unit` at the
//! end of the chunk. An array element that is still unknown is an error.

use std::collections::{HashMap, HashSet};

use jtminus_syntax::{BinaryOp, Diagnostic, Span, TypeExpr, UnaryOp};

use crate::{
    Adt, Builtin, Callee, ExprId, ExprKind, InterpPart, LValue, MatchArm, Pattern, Place,
    ResolvedChunk, StmtId, StmtKind, SymbolKind, TypeChecker,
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
    cx.prepare_method_rets();
    for (index, sig) in sigs.iter().enumerate() {
        cx.check_function(index, sig);
    }
    cx.check_methods();
    cx.check_fulfills();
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
    Map(u32, u32),
    Pair(u32, u32),
    Bytes,
    Set(u32),
    /// A generic function. `generics` are rigid nodes substituted at each call.
    Scheme {
        generics: Vec<u32>,
        params: Vec<u32>,
        ret: u32,
    },
    /// A generic type parameter. It unifies only with itself.
    Rigid(u32),
    StructApp {
        index: u32,
        args: Vec<u32>,
    },
    EnumApp {
        index: u32,
        args: Vec<u32>,
    },
}

#[derive(Clone)]
struct Sig {
    params: Vec<u32>,
    ret: u32,
    /// Rigid type-parameter nodes, in declaration order.
    generics: Vec<u32>,
    /// Promise names required of each generic, parallel to `generics`.
    bounds: Vec<Vec<String>>,
}

enum Which {
    Top,
    Func(usize),
    Method { struct_index: usize, method: usize },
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
    /// `(struct index, method index)` → return type variable.
    method_rets: HashMap<(u32, u32), u32>,
    /// Type-parameter name → rigid node, while checking one generic item.
    type_subst: HashMap<String, u32>,
    /// Rigid node → the type parameter's name, so errors can say `T`.
    rigid_names: HashMap<u32, String>,
    /// Struct index → rigid nodes for its type parameters.
    struct_rigids: HashMap<u32, Vec<u32>>,
    /// Type variable or rigid → promise names it must fulfill.
    var_bounds: HashMap<u32, Vec<String>>,
    /// Type variable or rigid that fulfills `Next` → its element type.
    next_item: HashMap<u32, u32>,
    ret: Option<u32>,
    int: u32,
    float: u32,
    bool_ty: u32,
    str_ty: u32,
    bytes_ty: u32,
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
            method_rets: HashMap::new(),
            type_subst: HashMap::new(),
            rigid_names: HashMap::new(),
            struct_rigids: HashMap::new(),
            var_bounds: HashMap::new(),
            next_item: HashMap::new(),
            ret: None,
            int: 0,
            float: 0,
            bool_ty: 0,
            str_ty: 0,
            bytes_ty: 0,
            unit: 0,
            range: 0,
            error: 0,
        };
        cx.int = cx.primitive(Node::Int);
        cx.float = cx.primitive(Node::Float);
        cx.bool_ty = cx.primitive(Node::Bool);
        cx.str_ty = cx.primitive(Node::Str);
        cx.bytes_ty = cx.primitive(Node::Bytes);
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

    fn struct_ty(&mut self, index: u32) -> u32 {
        self.primitive(Node::Struct(index))
    }

    fn enum_ty(&mut self, index: u32) -> u32 {
        self.primitive(Node::Enum(index))
    }

    fn option_ty(&mut self, inner: u32) -> u32 {
        self.primitive(Node::Option(inner))
    }

    fn result_ty(&mut self, ok: u32, err: u32) -> u32 {
        self.primitive(Node::Result(ok, err))
    }

    fn map_ty(&mut self, key: u32, value: u32) -> u32 {
        self.primitive(Node::Map(key, value))
    }

    fn pair_ty(&mut self, left: u32, right: u32) -> u32 {
        self.primitive(Node::Pair(left, right))
    }

    fn set_ty(&mut self, elem: u32) -> u32 {
        self.primitive(Node::Set(elem))
    }

    fn rigid(&mut self, index: u32, name: &str) -> u32 {
        let id = self.primitive(Node::Rigid(index));
        self.rigid_names.insert(id, name.to_string());
        id
    }

    fn struct_app(&mut self, index: u32, args: Vec<u32>) -> u32 {
        self.primitive(Node::StructApp { index, args })
    }

    fn enum_app(&mut self, index: u32, args: Vec<u32>) -> u32 {
        self.primitive(Node::EnumApp { index, args })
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
                self.merge_bounds(a, b);
                self.link(a, b);
                true
            }
            (Node::Unbound, _) => {
                self.finish_unbound(a, b, span);
                true
            }
            (_, Node::Unbound) => {
                self.finish_unbound(b, a, span);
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
            (Node::Struct(x), Node::Struct(y)) if x == y => {
                self.link(a, b);
                true
            }
            (Node::Enum(x), Node::Enum(y)) if x == y => {
                self.link(a, b);
                true
            }
            (Node::Rigid(x), Node::Rigid(y)) if x == y => {
                self.link(a, b);
                true
            }
            (Node::StructApp { index: x, args: xs }, Node::StructApp { index: y, args: ys })
                if x == y && xs.len() == ys.len() =>
            {
                let ok = xs
                    .into_iter()
                    .zip(ys)
                    .all(|(left, right)| self.unify(left, right, span));
                if ok {
                    let a = self.find(a);
                    let b = self.find(b);
                    if a != b {
                        self.link(a, b);
                    }
                }
                ok
            }
            (Node::EnumApp { index: x, args: xs }, Node::EnumApp { index: y, args: ys })
                if x == y && xs.len() == ys.len() =>
            {
                let ok = xs
                    .into_iter()
                    .zip(ys)
                    .all(|(left, right)| self.unify(left, right, span));
                if ok {
                    let a = self.find(a);
                    let b = self.find(b);
                    if a != b {
                        self.link(a, b);
                    }
                }
                ok
            }
            (Node::Option(x), Node::Option(y)) => {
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
            (Node::Result(ok1, err1), Node::Result(ok2, err2)) => {
                let ok = self.unify(ok1, ok2, span) && self.unify(err1, err2, span);
                if ok {
                    let a = self.find(a);
                    let b = self.find(b);
                    if a != b {
                        self.link(a, b);
                    }
                }
                ok
            }
            (Node::Set(x), Node::Set(y)) => {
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
            (Node::Pair(l1, r1), Node::Pair(l2, r2)) => {
                let ok = self.unify(l1, l2, span) && self.unify(r1, r2, span);
                if ok {
                    let a = self.find(a);
                    let b = self.find(b);
                    if a != b {
                        self.link(a, b);
                    }
                }
                ok
            }
            (Node::Map(k1, v1), Node::Map(k2, v2)) => {
                let ok = self.unify(k1, k2, span) && self.unify(v1, v2, span);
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
            (
                Node::Scheme {
                    generics,
                    params,
                    ret,
                },
                Node::Fun {
                    params: expected_params,
                    ret: expected_ret,
                },
            )
            | (
                Node::Fun {
                    params: expected_params,
                    ret: expected_ret,
                },
                Node::Scheme {
                    generics,
                    params,
                    ret,
                },
            ) => {
                let sig = Sig {
                    params,
                    ret,
                    generics,
                    bounds: Vec::new(),
                };
                let (params, ret) = self.instantiate(&sig);
                if params.len() != expected_params.len() {
                    self.expected_found(span, a, b);
                    return false;
                }
                let mut ok = true;
                for (found, expected) in params.into_iter().zip(expected_params) {
                    ok &= self.unify(found, expected, span);
                }
                ok &= self.unify(ret, expected_ret, span);
                ok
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
            Node::Unbound => "unknown".to_string(),
            Node::Num => "number".to_string(),
            Node::Int => "whole".to_string(),
            Node::Float => "real".to_string(),
            Node::Bool => "flag".to_string(),
            Node::Str => "text".to_string(),
            Node::Bytes => "bytes".to_string(),
            Node::Unit => "none".to_string(),
            Node::Range => "range".to_string(),
            Node::Error => "error".to_string(),
            Node::Array(elem) => format!("list of {}", self.render_depth(elem, depth - 1)),
            Node::Fun { params, ret } => {
                let mut parts = Vec::with_capacity(params.len());
                for param in params {
                    parts.push(self.render_depth(param, depth - 1));
                }
                format!(
                    "task({}) {}",
                    parts.join(", "),
                    self.render_depth(ret, depth - 1)
                )
            }
            Node::Scheme {
                generics,
                params,
                ret,
            } => {
                let names = generics
                    .iter()
                    .map(|generic| self.render_depth(*generic, depth - 1))
                    .collect::<Vec<_>>()
                    .join(", ");
                let mut parts = Vec::with_capacity(params.len());
                for param in params {
                    parts.push(self.render_depth(param, depth - 1));
                }
                format!(
                    "task<{names}>({}) {}",
                    parts.join(", "),
                    self.render_depth(ret, depth - 1)
                )
            }
            Node::Rigid(_) => {
                let root = self.find(ty);
                self.rigid_names
                    .get(&root)
                    .cloned()
                    .unwrap_or_else(|| "type parameter".to_string())
            }
            Node::StructApp { index, args } => self.render_app(index, &args, true, depth),
            Node::EnumApp { index, args } => self.render_app(index, &args, false, depth),
            Node::Struct(index) => self
                .chunk
                .structs
                .get(index as usize)
                .map(|def| def.name.clone())
                .unwrap_or_else(|| "form".to_string()),
            Node::Enum(index) => self
                .chunk
                .enums
                .get(index as usize)
                .map(|def| def.name.clone())
                .unwrap_or_else(|| "choice".to_string()),
            Node::Option(inner) => format!("maybe of {}", self.render_depth(inner, depth - 1)),
            Node::Result(ok, err) => format!(
                "outcome of {}, {}",
                self.render_depth(ok, depth - 1),
                self.render_depth(err, depth - 1)
            ),
            Node::Map(key, value) => format!(
                "table of {} to {}",
                self.render_depth(key, depth - 1),
                self.render_depth(value, depth - 1)
            ),
            Node::Pair(left, right) => format!(
                "pair of {}, {}",
                self.render_depth(left, depth - 1),
                self.render_depth(right, depth - 1)
            ),
            Node::Set(elem) => format!("set of {}", self.render_depth(elem, depth - 1)),
        }
    }

    fn render_app(&mut self, index: u32, args: &[u32], is_struct: bool, depth: u32) -> String {
        let name = if is_struct {
            self.chunk
                .structs
                .get(index as usize)
                .map(|def| def.name.clone())
                .unwrap_or_else(|| "struct".to_string())
        } else {
            self.chunk
                .enums
                .get(index as usize)
                .map(|def| def.name.clone())
                .unwrap_or_else(|| "enum".to_string())
        };
        let rendered: Vec<_> = args
            .iter()
            .map(|arg| self.render_depth(*arg, depth - 1))
            .collect();
        if rendered.is_empty() {
            name
        } else {
            format!("{name} of {}", rendered.join(", "))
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
            self.type_subst.clear();
            let mut generics = Vec::new();
            for (index, name) in func.type_params.iter().enumerate() {
                let rigid = self.rigid(index as u32, name);
                self.type_subst.insert(name.clone(), rigid);
                if let Some(bounds) = func.bounds.get(index) {
                    if !bounds.is_empty() {
                        self.var_bounds.insert(rigid, bounds.clone());
                    }
                }
                generics.push(rigid);
            }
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
            self.type_subst.clear();
            let sig = Sig {
                params,
                ret,
                generics,
                bounds: func.bounds.clone(),
            };
            if bound_at < bound.len() && bound[bound_at].0 == func.name {
                self.sigs.insert(bound[bound_at].1, sig.clone());
                bound_at += 1;
            }
            sigs.push(sig);
        }
        for func in &self.chunk.extern_functions {
            if self.sigs.contains_key(&func.index) {
                continue;
            }
            let sig = self.signature(
                &func.type_params,
                &func.bounds,
                &func.param_tys,
                func.ret_ty.as_ref(),
                func.span,
                &[],
            );
            self.sigs.insert(func.index, sig);
        }
        sigs
    }

    fn signature(
        &mut self,
        type_params: &[String],
        bounds: &[Vec<String>],
        param_tys: &[Option<TypeExpr>],
        ret_ty: Option<&TypeExpr>,
        span: Span,
        param_spans: &[Span],
    ) -> Sig {
        self.type_subst.clear();
        let mut generics = Vec::new();
        for (index, name) in type_params.iter().enumerate() {
            let rigid = self.rigid(index as u32, name);
            self.type_subst.insert(name.clone(), rigid);
            if let Some(bound) = bounds.get(index) {
                if !bound.is_empty() {
                    self.var_bounds.insert(rigid, bound.clone());
                }
            }
            generics.push(rigid);
        }
        let params = param_tys
            .iter()
            .enumerate()
            .map(|(index, ty)| match ty {
                Some(ty) => self.lower_type(ty, param_spans.get(index).copied().unwrap_or(span)),
                None => self.fresh(),
            })
            .collect();
        let ret = match ret_ty {
            Some(ty) => self.lower_type(ty, span),
            None => self.fresh(),
        };
        self.type_subst.clear();
        Sig {
            params,
            ret,
            generics,
            bounds: bounds.to_vec(),
        }
    }

    fn lower_type(&mut self, ty: &TypeExpr, span: Span) -> u32 {
        match ty {
            TypeExpr::Named(name) => {
                if let Some(rigid) = self.type_subst.get(name).copied() {
                    return rigid;
                }
                match name.as_str() {
                    "int" => self.int,
                    "float" => self.float,
                    "bool" => self.bool_ty,
                    "str" => self.str_ty,
                    "bytes" => self.bytes_ty,
                    "unit" => self.unit,
                    "Map" => {
                        self.error(span, "`Map` requires type arguments");
                        self.error
                    }
                    _ => {
                        if let Some(index) =
                            self.chunk.structs.iter().position(|def| def.name == *name)
                        {
                            if self.chunk.structs[index].type_params.is_empty() {
                                self.struct_ty(index as u32)
                            } else {
                                self.error(span, format!("`{name}` requires type arguments"));
                                self.error
                            }
                        } else if let Some(index) =
                            self.chunk.enums.iter().position(|def| def.name == *name)
                        {
                            if self.chunk.enums[index].type_params.is_empty() {
                                self.enum_ty(index as u32)
                            } else {
                                self.error(span, format!("`{name}` requires type arguments"));
                                self.error
                            }
                        } else {
                            self.error(span, format!("unknown type `{name}`"));
                            self.error
                        }
                    }
                }
            }
            TypeExpr::Array(elem) => {
                let elem = self.lower_type(elem, span);
                self.array_ty(elem)
            }
            TypeExpr::Fun { params, ret } => {
                let params = params.iter().map(|ty| self.lower_type(ty, span)).collect();
                let ret = self.lower_type(ret, span);
                self.fun_ty(params, ret)
            }
            TypeExpr::App { name, args } => match (name.as_str(), args.as_slice()) {
                ("Option", [inner]) => {
                    let inner = self.lower_type(inner, span);
                    self.option_ty(inner)
                }
                ("Result", [ok, err]) => {
                    let ok = self.lower_type(ok, span);
                    let err = self.lower_type(err, span);
                    self.result_ty(ok, err)
                }
                ("Pair", [left, right]) => {
                    let left = self.lower_type(left, span);
                    let right = self.lower_type(right, span);
                    self.pair_ty(left, right)
                }
                ("Pair", _) => {
                    self.error(span, "`pair` expects 2 type arguments");
                    self.error
                }
                ("Map", [key, value]) => {
                    let key = self.lower_type(key, span);
                    let value = self.lower_type(value, span);
                    self.map_ty(key, value)
                }
                ("Set", [inner]) => {
                    let inner = self.lower_type(inner, span);
                    self.set_ty(inner)
                }
                ("Set", _) => {
                    self.error(span, "`set` expects 1 type argument");
                    self.error
                }
                _ => {
                    if let Some(applied) = self.apply_named(name, args, span) {
                        applied
                    } else {
                        self.error(span, format!("unknown type `{name}`"));
                        self.error
                    }
                }
            },
        }
    }

    fn check_function(&mut self, index: usize, sig: &Sig) {
        self.which = Which::Func(index);
        self.locals.clear();
        self.type_subst.clear();
        for (name, rigid) in self.chunk.functions[index]
            .type_params
            .iter()
            .zip(&sig.generics)
        {
            self.type_subst.insert(name.clone(), *rigid);
        }
        for (slot, ty) in sig.params.iter().enumerate() {
            self.locals.insert(slot as u32, *ty);
        }
        self.ret = Some(sig.ret);
        let body = self.chunk.functions[index].body;
        self.eval_expr(body, Some(sig.ret));
        self.ret = None;
        self.locals.clear();
        self.type_subst.clear();
    }

    fn prepare_method_rets(&mut self) {
        let structs = self.chunk.structs.len();
        for struct_index in 0..structs {
            let names = self.chunk.structs[struct_index].type_params.clone();
            let mut rigids = Vec::new();
            for (index, name) in names.iter().enumerate() {
                let rigid = self.rigid(index as u32, name);
                self.type_subst.insert(name.clone(), rigid);
                rigids.push(rigid);
            }
            self.struct_rigids.insert(struct_index as u32, rigids);
            self.type_subst.clear();
        }
        for struct_index in 0..structs {
            let methods = self.chunk.structs[struct_index].methods.len();
            for method in 0..methods {
                self.bind_struct_subst(struct_index as u32);
                let annotated = self.chunk.structs[struct_index].methods[method].ret.clone();
                let span = self.chunk.structs[struct_index].methods[method].span;
                let ret = match &annotated {
                    Some(ty) => self.lower_type(ty, span),
                    None => self.fresh(),
                };
                self.method_rets
                    .insert((struct_index as u32, method as u32), ret);
                self.type_subst.clear();
            }
        }
    }

    fn bind_struct_subst(&mut self, struct_index: u32) {
        self.type_subst.clear();
        let names = self
            .chunk
            .structs
            .get(struct_index as usize)
            .map(|def| def.type_params.clone())
            .unwrap_or_default();
        let rigids = self
            .struct_rigids
            .get(&struct_index)
            .cloned()
            .unwrap_or_default();
        for (name, rigid) in names.iter().zip(rigids) {
            self.type_subst.insert(name.clone(), rigid);
        }
    }

    fn check_methods(&mut self) {
        let count = self.chunk.structs.len();
        for struct_index in 0..count {
            let methods = self.chunk.structs[struct_index].methods.len();
            for method in 0..methods {
                self.check_method(struct_index, method);
            }
        }
    }

    fn check_method(&mut self, struct_index: usize, method: usize) {
        let def = &self.chunk.structs[struct_index].methods[method];
        let has_self = def.has_self;
        let params = def.params.clone();
        let body = def.body;
        let span = def.span;
        self.which = Which::Method {
            struct_index,
            method,
        };
        self.locals.clear();
        let mut slot = 0u32;
        self.bind_struct_subst(struct_index as u32);
        if has_self {
            let rigids = self
                .struct_rigids
                .get(&(struct_index as u32))
                .cloned()
                .unwrap_or_default();
            let self_ty = if rigids.is_empty() {
                self.struct_ty(struct_index as u32)
            } else {
                self.struct_app(struct_index as u32, rigids)
            };
            self.locals.insert(slot, self_ty);
            slot += 1;
        }
        let mut param_tys = Vec::new();
        for ty in &params {
            let lowered = match ty {
                Some(ty) => self.lower_type(ty, span),
                None => self.fresh(),
            };
            self.locals.insert(slot, lowered);
            param_tys.push(lowered);
            slot += 1;
        }
        let ret = self
            .method_rets
            .get(&(struct_index as u32, method as u32))
            .copied()
            .unwrap_or_else(|| self.fresh());
        self.ret = Some(ret);
        self.eval_expr(body, Some(ret));
        self.ret = None;
        self.locals.clear();
        self.type_subst.clear();
        let _ = param_tys;
    }

    fn active_hir(&self) -> &crate::Hir {
        match self.which {
            Which::Top => &self.chunk.top,
            Which::Func(index) => &self.chunk.functions[index].hir,
            Which::Method {
                struct_index,
                method,
            } => &self.chunk.structs[struct_index].methods[method].hir,
        }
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
        let hir = self.active_hir();
        let expr = hir.expr(id);
        (expr.kind.clone(), expr.span)
    }

    fn ends_with_return(&self, stmts: &[StmtId]) -> bool {
        let Some(last) = stmts.last() else {
            return false;
        };
        matches!(
            self.hir_stmt(*last).0,
            StmtKind::Return { .. } | StmtKind::Fail { .. }
        )
    }

    fn hir_stmt(&self, id: StmtId) -> (StmtKind, Span) {
        let hir = self.active_hir();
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
            StmtKind::Fail { value } => self.check_fail(value, span),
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
            ExprKind::StructLit { index, fields } => {
                self.struct_lit(index, &fields, span, expected)
            }
            ExprKind::Field { target, index } => self.field_ty(target, index, span),
            ExprKind::Construct { adt, variant, args } => {
                self.construct(adt, variant, &args, span, expected)
            }
            ExprKind::MethodCall {
                receiver,
                struct_index,
                method,
                args,
            } => self.method_call(receiver, struct_index, method, &args, span),
            ExprKind::Match { scrutinee, arms } => self.match_expr(scrutinee, &arms, span),
            ExprKind::Try(inner) => self.try_expr(inner, span),
            ExprKind::Function(index) => self.function_ty(index),
            ExprKind::MethodValue {
                receiver,
                struct_index,
                method,
            } => self.method_value_ty(receiver, struct_index, method, span),
            ExprKind::MapLit(pairs) => self.map_lit(&pairs, span, expected),
            ExprKind::Pair(left, right) => self.pair_expr(left, right, span, expected),
            ExprKind::PairField { target, second } => self.pair_field(target, second, span),
            ExprKind::SetLit(items) => self.set_lit(&items, span, expected),
            ExprKind::PromiseCall {
                receiver,
                method,
                args,
            } => self.promise_call(receiver, &method, &args, span, expected),
            ExprKind::Closure {
                type_params,
                params,
                ret,
                body,
                captures,
                ..
            } => self.closure_ty(
                &type_params,
                &params,
                ret.as_ref(),
                body,
                &captures,
                span,
                expected,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn closure_ty(
        &mut self,
        type_params: &[String],
        params: &[Option<TypeExpr>],
        ret: Option<&TypeExpr>,
        body: ExprId,
        captures: &[Place],
        span: Span,
        expected: Option<u32>,
    ) -> u32 {
        let saved_subst = self.type_subst.clone();
        let mut generics = Vec::new();
        for (index, name) in type_params.iter().enumerate() {
            let rigid = self.rigid(index as u32, name);
            self.type_subst.insert(name.clone(), rigid);
            generics.push(rigid);
        }
        let expected_fun = expected.and_then(|ty| match self.node(ty) {
            Node::Fun { params, ret } => Some((params, ret)),
            _ => None,
        });
        let saved_locals = self.locals.clone();
        let saved_ret = self.ret;
        self.locals.clear();
        let mut slot = 0u32;
        for place in captures {
            let ty = self.place_ty(*place);
            self.locals.insert(slot, ty);
            slot += 1;
        }
        let mut param_tys = Vec::new();
        for (index, ty) in params.iter().enumerate() {
            let lowered = if let Some(ty) = ty {
                self.lower_type(ty, span)
            } else if let Some((expected_params, _)) = &expected_fun {
                expected_params
                    .get(index)
                    .copied()
                    .unwrap_or_else(|| self.fresh())
            } else {
                self.fresh()
            };
            self.locals.insert(slot, lowered);
            param_tys.push(lowered);
            slot += 1;
        }
        let ret_ty = if let Some(ty) = ret {
            self.lower_type(ty, span)
        } else if let Some((_, expected_ret)) = expected_fun {
            expected_ret
        } else {
            self.fresh()
        };
        self.ret = Some(ret_ty);
        self.eval_expr(body, Some(ret_ty));
        self.locals = saved_locals;
        self.ret = saved_ret;
        self.type_subst = saved_subst;
        if generics.is_empty() {
            self.fun_ty(param_tys, ret_ty)
        } else {
            self.primitive(Node::Scheme {
                generics,
                params: param_tys,
                ret: ret_ty,
            })
        }
    }

    fn map_lit(&mut self, pairs: &[(ExprId, ExprId)], span: Span, expected: Option<u32>) -> u32 {
        let hinted = expected.and_then(|ty| match self.node(ty) {
            Node::Map(key, value) => Some((key, value)),
            _ => None,
        });
        let (key, value) = if let Some(pair) = hinted {
            pair
        } else if pairs.is_empty() {
            self.error(
                span,
                "type error: an empty table needs a type, such as `table of text to whole`",
            );
            return self.error;
        } else {
            (self.fresh(), self.fresh())
        };
        for (key_expr, value_expr) in pairs {
            self.eval_expr(*key_expr, Some(key));
            self.eval_expr(*value_expr, Some(value));
        }
        let key = self.find(key);
        let value = self.find(value);
        self.map_ty(key, value)
    }

    fn set_lit(&mut self, items: &[ExprId], span: Span, expected: Option<u32>) -> u32 {
        let hinted = expected.and_then(|ty| match self.node(ty) {
            Node::Set(elem) => Some(elem),
            _ => None,
        });
        let elem = if let Some(elem) = hinted {
            elem
        } else if items.is_empty() {
            self.error(
                span,
                "type error: an empty set needs a type, such as `set of text`",
            );
            return self.error;
        } else {
            self.fresh()
        };
        for item in items {
            self.eval_expr(*item, Some(elem));
        }
        let elem = self.find(elem);
        self.set_ty(elem)
    }

    fn function_ty(&mut self, index: u32) -> u32 {
        let Some(sig) = self.sigs.get(&index).cloned() else {
            return self.fresh();
        };
        if sig.generics.is_empty() {
            self.fun_ty(sig.params, sig.ret)
        } else {
            self.primitive(Node::Scheme {
                generics: sig.generics,
                params: sig.params,
                ret: sig.ret,
            })
        }
    }

    fn method_value_ty(
        &mut self,
        receiver: ExprId,
        struct_index: u32,
        method: u32,
        span: Span,
    ) -> u32 {
        let receiver_ty = self.eval_expr(receiver, None);
        let type_args = match self.node(receiver_ty) {
            Node::Struct(index) if index == struct_index => Vec::new(),
            Node::StructApp { index, args } if index == struct_index => args,
            Node::Unbound => {
                let count = self
                    .chunk
                    .structs
                    .get(struct_index as usize)
                    .map(|def| def.type_params.len())
                    .unwrap_or(0);
                let args: Vec<u32> = (0..count).map(|_| self.fresh()).collect();
                let expected = if args.is_empty() {
                    self.struct_ty(struct_index)
                } else {
                    self.struct_app(struct_index, args.clone())
                };
                self.unify(receiver_ty, expected, span);
                args
            }
            _ => {
                let found = self.render(receiver_ty);
                self.error(
                    span,
                    format!("type error: expected a struct, found {found}"),
                );
                Vec::new()
            }
        };
        let names = self
            .chunk
            .structs
            .get(struct_index as usize)
            .map(|def| def.type_params.clone())
            .unwrap_or_default();
        let saved = self.type_subst.clone();
        for (name, arg) in names.iter().zip(&type_args) {
            self.type_subst.insert(name.clone(), *arg);
        }
        let (params, ret_ty) = self
            .chunk
            .structs
            .get(struct_index as usize)
            .and_then(|def| def.methods.get(method as usize))
            .map(|method| (method.params.clone(), method.ret.clone()))
            .unwrap_or_default();
        let params = params
            .iter()
            .map(|ty| match ty {
                Some(ty) => self.lower_type(ty, span),
                None => self.fresh(),
            })
            .collect();
        let ret = match &ret_ty {
            Some(ty) => self.lower_type(ty, span),
            None => self
                .method_rets
                .get(&(struct_index, method))
                .copied()
                .unwrap_or(self.unit),
        };
        self.type_subst = saved;
        self.fun_ty(params, ret)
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
                self.order(op, lhs, rhs, span)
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

    fn order(&mut self, op: BinaryOp, lhs: u32, rhs: u32, span: Span) -> u32 {
        if self.is_error(lhs) || self.is_error(rhs) {
            return self.error;
        }
        match (self.node(lhs), self.node(rhs)) {
            (Node::Str, Node::Str) | (Node::Str, Node::Unbound) | (Node::Unbound, Node::Str) => {
                self.unify(lhs, self.str_ty, span);
                self.unify(rhs, self.str_ty, span);
                return self.bool_ty;
            }
            _ => {}
        }
        let ty = self.arith(op, lhs, rhs, span);
        if ty == self.error || self.is_error(ty) {
            self.error
        } else {
            self.bool_ty
        }
    }

    fn arith(&mut self, op: BinaryOp, lhs: u32, rhs: u32, span: Span) -> u32 {
        self.numeric(arith_verb(op), lhs, rhs, span)
    }

    fn numeric(&mut self, verb: &str, lhs: u32, rhs: u32, span: Span) -> u32 {
        if self.is_error(lhs) || self.is_error(rhs) {
            return self.error;
        }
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
        if comparable_value(&left) || comparable_value(&right) {
            if self.unify(lhs, rhs, span) {
                return self.bool_ty;
            }
            return self.error;
        }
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
            Node::Map(key, _) => key,
            Node::Set(elem) => elem,
            Node::Struct(index) | Node::StructApp { index, .. } => {
                self.next_element(index, span).unwrap_or_else(|| {
                    let name = self.render(iter);
                    self.error(span, format!("type error: cannot iterate {name}"));
                    self.error
                })
            }
            Node::Rigid(_) => self.next_bound_item(iter, span),
            Node::Unbound => {
                let id = self.find(iter);
                if self
                    .var_bounds
                    .get(&id)
                    .is_some_and(|bounds| bounds.iter().any(|bound| bound == "Next"))
                {
                    if let Some(item) = self.next_item.get(&id).copied() {
                        return item;
                    }
                    let item = self.fresh();
                    self.next_item.insert(id, item);
                    return item;
                }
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

    fn next_bound_item(&mut self, iter: u32, span: Span) -> u32 {
        let id = self.find(iter);
        let has = self
            .var_bounds
            .get(&id)
            .is_some_and(|bounds| bounds.iter().any(|bound| bound == "Next"));
        if !has {
            let name = self.render(iter);
            self.error(span, format!("type error: cannot iterate {name}"));
            return self.error;
        }
        if let Some(item) = self.next_item.get(&id).copied() {
            return item;
        }
        let item = self.fresh();
        self.next_item.insert(id, item);
        item
    }

    fn next_element(&mut self, index: u32, span: Span) -> Option<u32> {
        let name = self.chunk.structs.get(index as usize)?.name.clone();
        let arg = self
            .chunk
            .fulfills
            .iter()
            .find(|fulfill| fulfill.type_name == name && fulfill.promise == "Next")
            .and_then(|fulfill| fulfill.type_args.first())
            .cloned()?;
        Some(self.lower_type(&arg, span))
    }

    fn check_fail(&mut self, value: ExprId, span: Span) {
        let Some(ret) = self.ret else {
            self.error(span, "fail outside of a task");
            self.eval_expr(value, None);
            return;
        };
        match self.node(ret) {
            Node::Result(_, err) => {
                self.eval_expr(value, Some(err));
            }
            Node::Unbound => {
                let ok = self.fresh();
                let err = self.fresh();
                let result = self.result_ty(ok, err);
                self.unify(ret, result, span);
                self.eval_expr(value, Some(err));
            }
            _ => {
                let found = self.render(ret);
                self.error(
                    span,
                    format!("type error: fail needs an outcome, found {found}"),
                );
                self.eval_expr(value, None);
            }
        }
    }

    fn pair_expr(&mut self, left: ExprId, right: ExprId, span: Span, expected: Option<u32>) -> u32 {
        let found = expected.map(|ty| self.find(ty));
        let (want_left, want_right) = match found.map(|ty| self.node(ty)) {
            Some(Node::Pair(left, right)) => (Some(left), Some(right)),
            _ => (None, None),
        };
        let left = self.eval_expr(left, want_left);
        let right = self.eval_expr(right, want_right);
        let pair = self.pair_ty(left, right);
        if let Some(expected) = expected {
            self.unify(expected, pair, span);
        }
        self.find(pair)
    }

    fn pair_field(&mut self, target: ExprId, second: bool, span: Span) -> u32 {
        let pair = self.eval_expr(target, None);
        match self.node(pair) {
            Node::Pair(left, right) => {
                if second {
                    right
                } else {
                    left
                }
            }
            Node::Unbound => {
                let left = self.fresh();
                let right = self.fresh();
                let built = self.pair_ty(left, right);
                self.unify(pair, built, span);
                if second {
                    right
                } else {
                    left
                }
            }
            _ => {
                let found = self.render(pair);
                self.error(span, format!("type error: {found} is not a pair"));
                self.error
            }
        }
    }

    fn promise_call(
        &mut self,
        receiver: ExprId,
        method: &str,
        args: &[ExprId],
        span: Span,
        expected: Option<u32>,
    ) -> u32 {
        let recv_ty = self.eval_expr(receiver, None);
        let Some((params, ret)) = self.promise_signature(recv_ty, method, span) else {
            for arg in args {
                self.eval_expr(*arg, None);
            }
            return self.error;
        };
        if params.len() != args.len() {
            self.error(
                span,
                format!(
                    "type error: `{method}` expects {} arguments, found {}",
                    params.len(),
                    args.len()
                ),
            );
        }
        for (arg, param) in args.iter().zip(&params) {
            self.eval_expr(*arg, Some(*param));
        }
        if let Some(expected) = expected {
            self.unify(expected, ret, span);
        }
        ret
    }

    fn promise_signature(
        &mut self,
        recv_ty: u32,
        method: &str,
        span: Span,
    ) -> Option<(Vec<u32>, u32)> {
        let recv_ty = self.find(recv_ty);
        if let Some(name) = self.struct_name_of(recv_ty) {
            let fulfill = self
                .chunk
                .fulfills
                .iter()
                .find(|fulfill| {
                    fulfill.type_name == name
                        && fulfill.methods.iter().any(|slot| slot.name == method)
                })
                .cloned();
            if let Some(fulfill) = fulfill {
                let method_def = fulfill
                    .methods
                    .iter()
                    .find(|slot| slot.name == method)
                    .cloned()
                    .expect("method");
                let mut subst = vec![("Self".to_string(), recv_ty)];
                if let Some(promise) = self
                    .chunk
                    .promises
                    .iter()
                    .find(|promise| promise.name == fulfill.promise)
                    .cloned()
                {
                    for (param, arg) in promise.type_params.iter().zip(&fulfill.type_args) {
                        subst.push((param.clone(), self.lower_type(arg, span)));
                    }
                }
                return Some(self.lower_method(
                    &method_def.params,
                    method_def.ret.as_ref(),
                    &subst,
                    span,
                ));
            }
            let found = self.render(recv_ty);
            self.error(
                span,
                format!("type error: unknown method `{method}` on {found}"),
            );
            return None;
        }
        let bounds = self.var_bounds.get(&recv_ty).cloned().unwrap_or_default();
        for promise_name in bounds {
            let Some(promise) = self
                .chunk
                .promises
                .iter()
                .find(|promise| promise.name == promise_name)
                .cloned()
            else {
                continue;
            };
            let Some(method_def) = promise
                .methods
                .iter()
                .find(|slot| slot.name == method)
                .cloned()
            else {
                continue;
            };
            let mut subst = vec![("Self".to_string(), recv_ty)];
            for (index, param) in promise.type_params.iter().enumerate() {
                let fresh = if promise_name == "Next" && index == 0 {
                    if let Some(item) = self.next_item.get(&recv_ty).copied() {
                        item
                    } else {
                        let item = self.fresh();
                        self.next_item.insert(recv_ty, item);
                        item
                    }
                } else {
                    self.fresh()
                };
                subst.push((param.clone(), fresh));
            }
            return Some(self.lower_method(
                &method_def.params,
                method_def.ret.as_ref(),
                &subst,
                span,
            ));
        }
        let found = self.render(recv_ty);
        self.error(
            span,
            format!("type error: unknown method `{method}` on {found}"),
        );
        None
    }

    fn lower_method(
        &mut self,
        params: &[Option<TypeExpr>],
        ret: Option<&TypeExpr>,
        subst: &[(String, u32)],
        span: Span,
    ) -> (Vec<u32>, u32) {
        let params = params
            .iter()
            .map(|ty| match ty {
                Some(ty) => self.lower_with(ty, subst, span),
                None => self.fresh(),
            })
            .collect();
        let ret = match ret {
            Some(ty) => self.lower_with(ty, subst, span),
            None => self.unit,
        };
        (params, ret)
    }

    fn lower_with(&mut self, ty: &TypeExpr, subst: &[(String, u32)], span: Span) -> u32 {
        let saved = self.type_subst.clone();
        self.type_subst.clear();
        for (name, id) in subst {
            self.type_subst.insert(name.clone(), *id);
        }
        let got = self.lower_type(ty, span);
        self.type_subst = saved;
        got
    }

    fn struct_name_of(&mut self, ty: u32) -> Option<String> {
        let ty = self.find(ty);
        let index = match self.nodes.get(ty as usize)? {
            Node::Struct(index) | Node::StructApp { index, .. } => *index,
            _ => return None,
        };
        self.chunk
            .structs
            .get(index as usize)
            .map(|def| def.name.clone())
    }

    fn fulfills_promise(&mut self, ty: u32, promise: &str) -> bool {
        let Some(name) = self.struct_name_of(ty) else {
            return false;
        };
        self.chunk
            .fulfills
            .iter()
            .any(|fulfill| fulfill.type_name == name && fulfill.promise == promise)
    }

    fn merge_bounds(&mut self, from: u32, into: u32) {
        let extra = self.var_bounds.remove(&from).unwrap_or_default();
        if !extra.is_empty() {
            let slot = self.var_bounds.entry(into).or_default();
            for name in extra {
                if !slot.contains(&name) {
                    slot.push(name);
                }
            }
        }
        if let Some(item) = self.next_item.remove(&from) {
            if let Some(existing) = self.next_item.get(&into).copied() {
                self.unify(item, existing, Span::new(0, 0));
            } else {
                self.next_item.insert(into, item);
            }
        }
    }

    fn finish_unbound(&mut self, var: u32, concrete: u32, span: Span) {
        let bounds = self.var_bounds.remove(&var).unwrap_or_default();
        let item = self.next_item.remove(&var);
        self.link(var, concrete);
        self.enforce_bounds(&bounds, concrete, span);
        if let Some(item) = item {
            let root = self.find(concrete);
            if let Some(elem) = self.struct_name_of(root).and_then(|_| {
                let index = match self.node(root) {
                    Node::Struct(index) | Node::StructApp { index, .. } => Some(index),
                    _ => None,
                }?;
                self.next_element(index, span)
            }) {
                self.unify(item, elem, span);
            } else if matches!(self.node(root), Node::Unbound | Node::Rigid(_)) {
                self.next_item.insert(root, item);
            }
        }
    }

    fn enforce_bounds(&mut self, bounds: &[String], ty: u32, span: Span) {
        if bounds.is_empty() {
            return;
        }
        let ty = self.find(ty);
        match self.node(ty) {
            Node::Unbound | Node::Rigid(_) => {
                let slot = self.var_bounds.entry(ty).or_default();
                for name in bounds {
                    if !slot.contains(name) {
                        slot.push(name.clone());
                    }
                }
            }
            _ => {
                for promise in bounds {
                    if !self.fulfills_promise(ty, promise) {
                        let found = self.render(ty);
                        self.error(
                            span,
                            format!("type error: {found} does not fulfill {promise}"),
                        );
                    }
                }
            }
        }
    }

    fn check_fulfills(&mut self) {
        let fulfills = self.chunk.fulfills.clone();
        for fulfill in fulfills {
            let Some(promise) = self
                .chunk
                .promises
                .iter()
                .find(|promise| promise.name == fulfill.promise)
                .cloned()
            else {
                continue;
            };
            let Some(struct_index) = self
                .chunk
                .structs
                .iter()
                .position(|def| def.name == fulfill.type_name)
            else {
                continue;
            };
            if !self.chunk.structs[struct_index].type_params.is_empty() {
                continue;
            }
            let recv = self.struct_ty(struct_index as u32);
            let mut subst = vec![("Self".to_string(), recv)];
            for (param, arg) in promise.type_params.iter().zip(&fulfill.type_args) {
                subst.push((param.clone(), self.lower_type(arg, fulfill.span)));
            }
            for signature in &promise.methods {
                let Some(method) = fulfill
                    .methods
                    .iter()
                    .find(|method| method.name == signature.name)
                else {
                    self.error(
                        fulfill.span,
                        format!(
                            "type error: {} does not fulfill {}: missing {}",
                            fulfill.type_name, fulfill.promise, signature.name
                        ),
                    );
                    continue;
                };
                if signature.params.len() != method.params.len() {
                    self.error(
                        fulfill.span,
                        format!(
                            "type error: `{}` on {} does not match {}",
                            signature.name, fulfill.type_name, fulfill.promise
                        ),
                    );
                    continue;
                }
                for (expected, found) in signature.params.iter().zip(&method.params) {
                    if let (Some(expected), Some(found)) = (expected, found) {
                        let expected = self.lower_with(expected, &subst, fulfill.span);
                        let found = self.lower_with(found, &subst, fulfill.span);
                        self.unify(expected, found, fulfill.span);
                    }
                }
                if let (Some(expected), Some(found)) = (&signature.ret, &method.ret) {
                    let expected = self.lower_with(expected, &subst, fulfill.span);
                    let found = self.lower_with(found, &subst, fulfill.span);
                    self.unify(expected, found, fulfill.span);
                }
            }
        }
    }

    fn builtin_call(&mut self, which: Builtin, args: &[ExprId], span: Span) -> u32 {
        match which {
            Builtin::Print | Builtin::Str => {
                for arg in args {
                    self.eval_expr(*arg, None);
                }
                if which == Builtin::Str {
                    self.str_ty
                } else {
                    self.unit
                }
            }
            Builtin::Len => {
                let Some(arg) = args.first().copied() else {
                    return self.error;
                };
                let ty = self.eval_expr(arg, None);
                match self.node(ty) {
                    Node::Array(_) | Node::Str | Node::Set(_) | Node::Bytes | Node::Error => {}
                    Node::Unbound => {
                        let elem = self.fresh();
                        let array = self.array_ty(elem);
                        self.unify(ty, array, span);
                    }
                    _ => {
                        let name = self.render(ty);
                        self.error(
                            span,
                            format!("type error: cannot take the length of {name}"),
                        );
                    }
                }
                self.int
            }
            Builtin::Abs => {
                let Some(arg) = args.first().copied() else {
                    return self.error;
                };
                let ty = self.eval_expr(arg, None);
                self.numeric_unary(ty, span)
            }
            Builtin::Floor | Builtin::Ceil | Builtin::Round => {
                let result = self.int;
                self.number_call(args, span, result)
            }
            Builtin::Sqrt | Builtin::Sin | Builtin::Cos | Builtin::Log | Builtin::Exp => {
                let result = self.float;
                self.number_call(args, span, result)
            }
            Builtin::Pow => {
                if args.len() != 2 {
                    return self.error;
                }
                let left = self.eval_expr(args[0], None);
                let right = self.eval_expr(args[1], None);
                if self.expect_number(left, span) && self.expect_number(right, span) {
                    self.float
                } else {
                    self.error
                }
            }
            Builtin::Pi | Builtin::E => self.float,
            Builtin::Min | Builtin::Max => {
                if args.len() != 2 {
                    return self.error;
                }
                let left = self.eval_expr(args[0], None);
                let right = self.eval_expr(args[1], None);
                self.numeric("order", left, right, span)
            }
            Builtin::Push => self.push_type(args, span),
            Builtin::Int => {
                let Some(arg) = args.first().copied() else {
                    return self.error;
                };
                let ty = self.eval_expr(arg, None);
                match self.node(ty) {
                    Node::Int | Node::Float | Node::Str | Node::Error => {}
                    Node::Unbound => {
                        self.unify(ty, self.str_ty, span);
                    }
                    _ => {
                        let name = self.render(ty);
                        self.error(span, format!("type error: cannot convert {name} to whole"));
                    }
                }
                self.int
            }
            Builtin::Assert => {
                let Some(arg) = args.first().copied() else {
                    return self.error;
                };
                let ty = self.eval_expr(arg, Some(self.bool_ty));
                self.unify(ty, self.bool_ty, span);
                self.unit
            }
            Builtin::Read => {
                self.expect_str_arg(args.first().copied(), span);
                self.result_ty(self.str_ty, self.str_ty)
            }
            Builtin::Write => {
                self.expect_str_arg(args.first().copied(), span);
                self.expect_str_arg(args.get(1).copied(), span);
                self.result_ty(self.unit, self.str_ty)
            }
            Builtin::Lines => {
                self.expect_str_arg(args.first().copied(), span);
                let rows = self.array_ty(self.str_ty);
                self.result_ty(rows, self.str_ty)
            }
            Builtin::Split => {
                self.expect_str_arg(args.first().copied(), span);
                self.expect_str_arg(args.get(1).copied(), span);
                self.array_ty(self.str_ty)
            }
            Builtin::Join => self.join_type(args, span),
            Builtin::Contains => {
                self.expect_str_arg(args.first().copied(), span);
                self.expect_str_arg(args.get(1).copied(), span);
                self.bool_ty
            }
            Builtin::Trim => {
                self.expect_str_arg(args.first().copied(), span);
                self.str_ty
            }
            Builtin::MapNew => {
                let key = self.fresh();
                let value = self.fresh();
                self.map_ty(key, value)
            }
            Builtin::Insert => self.insert_type(args, span),
            Builtin::Get => self.get_type(args, span),
            Builtin::Keys => self.keys_type(args, span),
            other => self.stdlib_type(other, args, span),
        }
    }

    fn stdlib_type(&mut self, which: Builtin, args: &[ExprId], span: Span) -> u32 {
        let text = |cx: &mut Self, index: usize| {
            cx.expect_str_arg(args.get(index).copied(), span);
        };
        match which {
            Builtin::Replace => {
                text(self, 0);
                text(self, 1);
                text(self, 2);
                self.str_ty
            }
            Builtin::Starts | Builtin::Ends | Builtin::Matches => {
                text(self, 0);
                text(self, 1);
                self.bool_ty
            }
            Builtin::Find | Builtin::Capture => {
                text(self, 0);
                text(self, 1);
                self.option_ty(if which == Builtin::Find {
                    self.int
                } else {
                    self.str_ty
                })
            }
            Builtin::Repeat | Builtin::Pad | Builtin::PadLeft => {
                text(self, 0);
                self.expect_int_arg(args.get(1).copied(), span);
                self.str_ty
            }
            Builtin::Lower | Builtin::Upper | Builtin::Trim => {
                text(self, 0);
                self.str_ty
            }
            Builtin::Pop | Builtin::Dequeue | Builtin::PopFront | Builtin::HeapPop => {
                self.list_pop_type(args, span)
            }
            Builtin::ListInsert => self.list_insert_type(args, span),
            Builtin::Remove => {
                let elem = self.expect_list_arg(args.first().copied(), span);
                self.expect_int_arg(args.get(1).copied(), span);
                self.array_ty(elem)
            }
            Builtin::Reverse | Builtin::Sort | Builtin::Unique => {
                let elem = self.expect_list_arg(args.first().copied(), span);
                self.array_ty(elem)
            }
            Builtin::SortBy => self.sort_by_type(args, span),
            Builtin::IndexOf => {
                let elem = self.expect_list_arg(args.first().copied(), span);
                if let Some(arg) = args.get(1).copied() {
                    let ty = self.eval_expr(arg, Some(elem));
                    self.unify(ty, elem, span);
                }
                self.option_ty(self.int)
            }
            Builtin::Has => self.has_type(args, span),
            Builtin::Flatten => self.flatten_type(args, span),
            Builtin::Enqueue | Builtin::PushFront | Builtin::HeapPush => {
                self.list_push_type(args, span)
            }
            Builtin::Drop => {
                let Some((key, value)) = args
                    .first()
                    .copied()
                    .and_then(|arg| self.expect_map(arg, span))
                else {
                    return self.error;
                };
                if let Some(arg) = args.get(1).copied() {
                    let ty = self.eval_expr(arg, Some(key));
                    self.unify(ty, key, span);
                }
                self.map_ty(key, value)
            }
            Builtin::HasKey => {
                let Some((key, _)) = args
                    .first()
                    .copied()
                    .and_then(|arg| self.expect_map(arg, span))
                else {
                    return self.error;
                };
                if let Some(arg) = args.get(1).copied() {
                    let ty = self.eval_expr(arg, Some(key));
                    self.unify(ty, key, span);
                }
                self.bool_ty
            }
            Builtin::Values => {
                let Some((_, value)) = args
                    .first()
                    .copied()
                    .and_then(|arg| self.expect_map(arg, span))
                else {
                    return self.error;
                };
                self.array_ty(value)
            }
            Builtin::Entries => {
                let Some((key, value)) = args
                    .first()
                    .copied()
                    .and_then(|arg| self.expect_map(arg, span))
                else {
                    return self.error;
                };
                let pair = self.pair_ty(key, value);
                self.array_ty(pair)
            }
            Builtin::Merge => {
                let Some((key, value)) = args
                    .first()
                    .copied()
                    .and_then(|arg| self.expect_map(arg, span))
                else {
                    return self.error;
                };
                if let Some(arg) = args.get(1).copied() {
                    let ty = self.eval_expr(arg, None);
                    let expected = self.map_ty(key, value);
                    self.unify(ty, expected, span);
                }
                self.map_ty(key, value)
            }
            Builtin::Include | Builtin::Exclude => {
                let elem = self.expect_set_arg(args.first().copied(), span);
                if let Some(arg) = args.get(1).copied() {
                    let ty = self.eval_expr(arg, Some(elem));
                    self.unify(ty, elem, span);
                }
                self.set_ty(elem)
            }
            Builtin::Union | Builtin::Intersect | Builtin::Differ => {
                let elem = self.expect_set_arg(args.first().copied(), span);
                if let Some(arg) = args.get(1).copied() {
                    let ty = self.eval_expr(arg, None);
                    let expected = self.set_ty(elem);
                    self.unify(ty, expected, span);
                }
                self.set_ty(elem)
            }
            Builtin::Members => {
                let elem = self.expect_set_arg(args.first().copied(), span);
                self.array_ty(elem)
            }
            Builtin::Gcd => {
                self.expect_int_arg(args.first().copied(), span);
                self.expect_int_arg(args.get(1).copied(), span);
                self.int
            }
            Builtin::Clamp => self.clamp_type(args, span),
            Builtin::Seed | Builtin::Sleep | Builtin::Halt => {
                self.expect_int_arg(args.first().copied(), span);
                self.unit
            }
            Builtin::Random => self.float,
            Builtin::RandomWhole | Builtin::Now => {
                if which == Builtin::RandomWhole {
                    self.expect_int_arg(args.first().copied(), span);
                    self.expect_int_arg(args.get(1).copied(), span);
                }
                self.int
            }
            Builtin::Stamp => {
                self.expect_int_arg(args.first().copied(), span);
                self.str_ty
            }
            Builtin::StampIn => {
                self.expect_int_arg(args.first().copied(), span);
                text(self, 1);
                self.str_ty
            }
            Builtin::ParseStamp => {
                text(self, 0);
                self.result_ty(self.int, self.str_ty)
            }
            Builtin::Exists => {
                text(self, 0);
                self.bool_ty
            }
            Builtin::Delete | Builtin::MakeDir | Builtin::Append => {
                text(self, 0);
                if which == Builtin::Append {
                    text(self, 1);
                }
                self.result_ty(self.unit, self.str_ty)
            }
            Builtin::Rename | Builtin::Copy | Builtin::JoinPath => {
                text(self, 0);
                text(self, 1);
                if which == Builtin::JoinPath {
                    self.str_ty
                } else {
                    self.result_ty(self.unit, self.str_ty)
                }
            }
            Builtin::ListDir => {
                text(self, 0);
                let rows = self.array_ty(self.str_ty);
                self.result_ty(rows, self.str_ty)
            }
            Builtin::Meta => {
                text(self, 0);
                let pair = self.pair_ty(self.int, self.bool_ty);
                self.result_ty(pair, self.str_ty)
            }
            Builtin::ToJson => {
                if let Some(arg) = args.first().copied() {
                    self.eval_expr(arg, None);
                }
                self.str_ty
            }
            Builtin::JsonGet => {
                text(self, 0);
                text(self, 1);
                self.result_ty(self.str_ty, self.str_ty)
            }
            Builtin::ReadBytes | Builtin::Gunzip | Builtin::Gzip => {
                if which == Builtin::ReadBytes {
                    text(self, 0);
                } else if let Some(arg) = args.first().copied() {
                    let ty = self.eval_expr(arg, Some(self.bytes_ty));
                    self.unify(ty, self.bytes_ty, span);
                }
                self.result_ty(self.bytes_ty, self.str_ty)
            }
            Builtin::WriteBytes => {
                text(self, 0);
                if let Some(arg) = args.get(1).copied() {
                    let ty = self.eval_expr(arg, Some(self.bytes_ty));
                    self.unify(ty, self.bytes_ty, span);
                }
                self.result_ty(self.unit, self.str_ty)
            }
            Builtin::ReadChunk => {
                text(self, 0);
                self.expect_int_arg(args.get(1).copied(), span);
                self.expect_int_arg(args.get(2).copied(), span);
                self.result_ty(self.bytes_ty, self.str_ty)
            }
            Builtin::TempFile | Builtin::TempDir => self.result_ty(self.str_ty, self.str_ty),
            Builtin::Parent | Builtin::FileName | Builtin::Extension | Builtin::Env => {
                text(self, 0);
                self.option_ty(self.str_ty)
            }
            Builtin::Absolute | Builtin::NormalizePath => {
                text(self, 0);
                if which == Builtin::NormalizePath {
                    self.str_ty
                } else {
                    self.result_ty(self.str_ty, self.str_ty)
                }
            }
            Builtin::Args => self.array_ty(self.str_ty),
            Builtin::Input => self.option_ty(self.str_ty),
            Builtin::Shout => {
                if let Some(arg) = args.first().copied() {
                    self.eval_expr(arg, None);
                }
                self.unit
            }
            Builtin::Run => {
                text(self, 0);
                if let Some(arg) = args.get(1).copied() {
                    let ty = self.eval_expr(arg, None);
                    let expected = self.array_ty(self.str_ty);
                    self.unify(ty, expected, span);
                }
                let texts = self.pair_ty(self.str_ty, self.str_ty);
                let pair = self.pair_ty(self.int, texts);
                self.result_ty(pair, self.str_ty)
            }
            Builtin::LogMsg => {
                text(self, 0);
                text(self, 1);
                self.unit
            }
            Builtin::AssertEq => {
                if let (Some(left), Some(right)) = (args.first().copied(), args.get(1).copied()) {
                    let lhs = self.eval_expr(left, None);
                    let rhs = self.eval_expr(right, Some(lhs));
                    self.unify(lhs, rhs, span);
                }
                self.unit
            }
            Builtin::Csv => {
                text(self, 0);
                let row = self.array_ty(self.str_ty);
                let rows = self.array_ty(row);
                self.result_ty(rows, self.str_ty)
            }
            Builtin::ToCsv => {
                if let Some(arg) = args.first().copied() {
                    let ty = self.eval_expr(arg, None);
                    let row = self.array_ty(self.str_ty);
                    let rows = self.array_ty(row);
                    self.unify(ty, rows, span);
                }
                self.str_ty
            }
            Builtin::BytesOf => {
                text(self, 0);
                self.bytes_ty
            }
            Builtin::Utf8 | Builtin::Unhex | Builtin::Unbase64 => {
                if let Some(arg) = args.first().copied() {
                    let expect = if which == Builtin::Utf8 {
                        self.bytes_ty
                    } else {
                        self.str_ty
                    };
                    let ty = self.eval_expr(arg, Some(expect));
                    self.unify(ty, expect, span);
                }
                if which == Builtin::Utf8 {
                    self.result_ty(self.str_ty, self.str_ty)
                } else {
                    self.result_ty(self.bytes_ty, self.str_ty)
                }
            }
            Builtin::TcpListen
            | Builtin::TcpAccept
            | Builtin::TcpRecv
            | Builtin::TcpClose
            | Builtin::HttpGet
            | Builtin::HttpServe
            | Builtin::HttpNext
            | Builtin::HttpOpen
            | Builtin::HttpChunk
            | Builtin::SseNext
            | Builtin::TlsRecv
            | Builtin::TlsClose
            | Builtin::WsConnect
            | Builtin::WsRecv
            | Builtin::WsClose
            | Builtin::WsAccept
            | Builtin::DbOpen
            | Builtin::DbClose
            | Builtin::PgOpen
            | Builtin::PgClose
            | Builtin::ModelReply
            | Builtin::ModelStream
            | Builtin::ConfigRead => {
                if matches!(
                    which,
                    Builtin::TcpListen
                        | Builtin::TcpAccept
                        | Builtin::TcpRecv
                        | Builtin::TcpClose
                        | Builtin::HttpServe
                        | Builtin::HttpNext
                        | Builtin::HttpChunk
                        | Builtin::SseNext
                        | Builtin::TlsRecv
                        | Builtin::TlsClose
                        | Builtin::WsRecv
                        | Builtin::WsClose
                        | Builtin::WsAccept
                        | Builtin::DbClose
                        | Builtin::PgClose
                ) {
                    self.expect_int_arg(args.first().copied(), span);
                } else {
                    text(self, 0);
                }
                if matches!(
                    which,
                    Builtin::HttpPath | Builtin::HttpMethod | Builtin::HttpBody
                ) {
                    self.str_ty
                } else if matches!(
                    which,
                    Builtin::TcpClose
                        | Builtin::TlsClose
                        | Builtin::WsClose
                        | Builtin::DbClose
                        | Builtin::PgClose
                ) {
                    self.result_ty(self.unit, self.str_ty)
                } else if matches!(
                    which,
                    Builtin::TcpListen
                        | Builtin::TcpAccept
                        | Builtin::HttpServe
                        | Builtin::HttpNext
                        | Builtin::HttpOpen
                        | Builtin::WsConnect
                        | Builtin::WsAccept
                        | Builtin::DbOpen
                        | Builtin::PgOpen
                        | Builtin::ModelStream
                ) {
                    self.result_ty(self.int, self.str_ty)
                } else {
                    self.result_ty(self.str_ty, self.str_ty)
                }
            }
            Builtin::TcpConnect | Builtin::TlsConnect => {
                text(self, 0);
                self.expect_int_arg(args.get(1).copied(), span);
                self.result_ty(self.int, self.str_ty)
            }
            Builtin::TcpSend | Builtin::TlsSend | Builtin::WsSend | Builtin::HttpPost => {
                if which == Builtin::HttpPost {
                    text(self, 0);
                    text(self, 1);
                    self.result_ty(self.str_ty, self.str_ty)
                } else {
                    self.expect_int_arg(args.first().copied(), span);
                    text(self, 1);
                    self.result_ty(self.unit, self.str_ty)
                }
            }
            Builtin::HttpPath | Builtin::HttpMethod | Builtin::HttpBody => {
                self.expect_int_arg(args.first().copied(), span);
                self.str_ty
            }
            Builtin::HttpReply => {
                self.expect_int_arg(args.first().copied(), span);
                self.expect_int_arg(args.get(1).copied(), span);
                text(self, 2);
                self.result_ty(self.unit, self.str_ty)
            }
            Builtin::DbExec | Builtin::DbQuery | Builtin::PgExec | Builtin::PgQuery => {
                self.expect_int_arg(args.first().copied(), span);
                text(self, 1);
                if matches!(which, Builtin::DbQuery | Builtin::PgQuery) {
                    self.result_ty(self.str_ty, self.str_ty)
                } else {
                    self.result_ty(self.unit, self.str_ty)
                }
            }
            Builtin::Hmac => {
                if let Some(arg) = args.first().copied() {
                    let ty = self.eval_expr(arg, Some(self.bytes_ty));
                    self.unify(ty, self.bytes_ty, span);
                }
                if let Some(arg) = args.get(1).copied() {
                    let ty = self.eval_expr(arg, Some(self.bytes_ty));
                    self.unify(ty, self.bytes_ty, span);
                }
                self.str_ty
            }
            Builtin::RandomBytes => {
                self.expect_int_arg(args.first().copied(), span);
                self.bytes_ty
            }
            Builtin::SecretHash => {
                text(self, 0);
                text(self, 1);
                self.str_ty
            }
            Builtin::SecretOk => {
                text(self, 0);
                text(self, 1);
                text(self, 2);
                self.bool_ty
            }
            Builtin::JobPush => {
                text(self, 0);
                self.unit
            }
            Builtin::JobPop => self.option_ty(self.str_ty),
            Builtin::ScreenClear => self.unit,
            Builtin::ScreenAt => {
                self.expect_int_arg(args.first().copied(), span);
                self.expect_int_arg(args.get(1).copied(), span);
                text(self, 2);
                self.unit
            }
            Builtin::Hex | Builtin::Base64 | Builtin::Sha256 => {
                if let Some(arg) = args.first().copied() {
                    let ty = self.eval_expr(arg, Some(self.bytes_ty));
                    self.unify(ty, self.bytes_ty, span);
                }
                self.str_ty
            }
            _ => {
                for arg in args {
                    self.eval_expr(*arg, None);
                }
                self.error
            }
        }
    }

    fn expect_int_arg(&mut self, arg: Option<ExprId>, span: Span) {
        let Some(arg) = arg else {
            return;
        };
        let ty = self.eval_expr(arg, Some(self.int));
        self.unify(ty, self.int, span);
    }

    fn expect_list_arg(&mut self, arg: Option<ExprId>, span: Span) -> u32 {
        let Some(arg) = arg else {
            return self.error;
        };
        let ty = self.eval_expr(arg, None);
        match self.node(ty) {
            Node::Array(elem) => elem,
            Node::Unbound => {
                let elem = self.fresh();
                let array = self.array_ty(elem);
                self.unify(ty, array, span);
                elem
            }
            Node::Error => self.error,
            _ => {
                let name = self.render(ty);
                self.error(span, format!("type error: expected a list, found {name}"));
                self.error
            }
        }
    }

    fn expect_set_arg(&mut self, arg: Option<ExprId>, span: Span) -> u32 {
        let Some(arg) = arg else {
            return self.error;
        };
        let ty = self.eval_expr(arg, None);
        match self.node(ty) {
            Node::Set(elem) => elem,
            Node::Unbound => {
                let elem = self.fresh();
                let set = self.set_ty(elem);
                self.unify(ty, set, span);
                elem
            }
            Node::Error => self.error,
            _ => {
                let name = self.render(ty);
                self.error(span, format!("type error: expected a set, found {name}"));
                self.error
            }
        }
    }

    fn list_pop_type(&mut self, args: &[ExprId], span: Span) -> u32 {
        let elem = self.expect_list_arg(args.first().copied(), span);
        let list = self.array_ty(elem);
        let pair = self.pair_ty(elem, list);
        self.option_ty(pair)
    }

    fn list_insert_type(&mut self, args: &[ExprId], span: Span) -> u32 {
        let elem = self.expect_list_arg(args.first().copied(), span);
        self.expect_int_arg(args.get(1).copied(), span);
        if let Some(arg) = args.get(2).copied() {
            let ty = self.eval_expr(arg, Some(elem));
            self.unify(ty, elem, span);
        }
        self.array_ty(elem)
    }

    fn list_push_type(&mut self, args: &[ExprId], span: Span) -> u32 {
        let elem = self.expect_list_arg(args.first().copied(), span);
        if let Some(arg) = args.get(1).copied() {
            let ty = self.eval_expr(arg, Some(elem));
            self.unify(ty, elem, span);
        }
        self.array_ty(elem)
    }

    fn sort_by_type(&mut self, args: &[ExprId], span: Span) -> u32 {
        let elem = self.expect_list_arg(args.first().copied(), span);
        if let Some(arg) = args.get(1).copied() {
            let ty = self.eval_expr(arg, None);
            let fun = self.fun_ty(vec![elem, elem], self.int);
            self.unify(ty, fun, span);
        }
        self.array_ty(elem)
    }

    fn has_type(&mut self, args: &[ExprId], span: Span) -> u32 {
        let Some(arg) = args.first().copied() else {
            return self.error;
        };
        let ty = self.eval_expr(arg, None);
        let elem = match self.node(ty) {
            Node::Array(elem) | Node::Set(elem) => elem,
            Node::Unbound => {
                let elem = self.fresh();
                let array = self.array_ty(elem);
                self.unify(ty, array, span);
                elem
            }
            Node::Error => self.error,
            _ => {
                let name = self.render(ty);
                self.error(
                    span,
                    format!("type error: has expects a list or a set, found {name}"),
                );
                self.error
            }
        };
        if let Some(value) = args.get(1).copied() {
            let found = self.eval_expr(value, Some(elem));
            self.unify(found, elem, span);
        }
        self.bool_ty
    }

    fn flatten_type(&mut self, args: &[ExprId], span: Span) -> u32 {
        let Some(arg) = args.first().copied() else {
            return self.error;
        };
        let ty = self.eval_expr(arg, None);
        match self.node(ty) {
            Node::Array(inner) => match self.node(inner) {
                Node::Array(elem) => self.array_ty(elem),
                Node::Unbound => {
                    let elem = self.fresh();
                    let nested = self.array_ty(elem);
                    self.unify(inner, nested, span);
                    self.array_ty(elem)
                }
                Node::Error => self.error,
                _ => {
                    let name = self.render(inner);
                    self.error(
                        span,
                        format!(
                            "type error: flatten expects a list of lists, found list of {name}"
                        ),
                    );
                    self.error
                }
            },
            Node::Unbound => {
                let elem = self.fresh();
                let nested = self.array_ty(elem);
                let outer = self.array_ty(nested);
                self.unify(ty, outer, span);
                self.array_ty(elem)
            }
            Node::Error => self.error,
            _ => {
                let name = self.render(ty);
                self.error(
                    span,
                    format!("type error: flatten expects a list, found {name}"),
                );
                self.error
            }
        }
    }

    fn clamp_type(&mut self, args: &[ExprId], span: Span) -> u32 {
        if args.len() != 3 {
            return self.error;
        }
        let value = self.eval_expr(args[0], None);
        let low = self.eval_expr(args[1], None);
        let high = self.eval_expr(args[2], None);
        self.unify(low, value, span);
        self.unify(high, value, span);
        if self.expect_number(value, span) {
            value
        } else {
            self.error
        }
    }

    fn join_type(&mut self, args: &[ExprId], span: Span) -> u32 {
        let Some(parts) = args.first().copied() else {
            return self.error;
        };
        let parts_ty = self.eval_expr(parts, None);
        match self.node(parts_ty) {
            Node::Array(elem) => {
                self.unify(elem, self.str_ty, span);
            }
            Node::Unbound => {
                let array = self.array_ty(self.str_ty);
                self.unify(parts_ty, array, span);
            }
            Node::Error => {}
            _ => {
                let name = self.render(parts_ty);
                self.error(span, format!("type error: cannot join {name}"));
            }
        }
        self.expect_str_arg(args.get(1).copied(), span);
        self.str_ty
    }

    fn expect_map(&mut self, arg: ExprId, span: Span) -> Option<(u32, u32)> {
        let ty = self.eval_expr(arg, None);
        match self.node(ty) {
            Node::Map(key, value) => Some((key, value)),
            Node::Unbound => {
                let key = self.fresh();
                let value = self.fresh();
                let map = self.map_ty(key, value);
                self.unify(ty, map, span);
                Some((key, value))
            }
            Node::Error => None,
            _ => {
                let name = self.render(ty);
                self.error(span, format!("type error: cannot use {name} as a map"));
                None
            }
        }
    }

    fn insert_type(&mut self, args: &[ExprId], span: Span) -> u32 {
        let Some(map) = args.first().copied() else {
            return self.error;
        };
        let Some((key, value)) = self.expect_map(map, span) else {
            for arg in args.iter().skip(1) {
                self.eval_expr(*arg, None);
            }
            return self.error;
        };
        if let Some(key_arg) = args.get(1) {
            self.eval_expr(*key_arg, Some(key));
        }
        if let Some(value_arg) = args.get(2) {
            self.eval_expr(*value_arg, Some(value));
        }
        let key = self.find(key);
        let value = self.find(value);
        self.map_ty(key, value)
    }

    fn get_type(&mut self, args: &[ExprId], span: Span) -> u32 {
        let Some(map) = args.first().copied() else {
            return self.error;
        };
        let Some((key, value)) = self.expect_map(map, span) else {
            if let Some(key_arg) = args.get(1) {
                self.eval_expr(*key_arg, None);
            }
            return self.error;
        };
        if let Some(key_arg) = args.get(1) {
            self.eval_expr(*key_arg, Some(key));
        }
        let value = self.find(value);
        self.option_ty(value)
    }

    fn keys_type(&mut self, args: &[ExprId], span: Span) -> u32 {
        let Some(map) = args.first().copied() else {
            return self.error;
        };
        let Some((key, _)) = self.expect_map(map, span) else {
            return self.error;
        };
        let key = self.find(key);
        self.array_ty(key)
    }

    fn expect_str_arg(&mut self, arg: Option<ExprId>, span: Span) {
        let Some(arg) = arg else {
            return;
        };
        let ty = self.eval_expr(arg, Some(self.str_ty));
        self.unify(ty, self.str_ty, span);
    }

    fn number_call(&mut self, args: &[ExprId], span: Span, result: u32) -> u32 {
        let Some(arg) = args.first().copied() else {
            return self.error;
        };
        let ty = self.eval_expr(arg, None);
        if self.expect_number(ty, span) {
            result
        } else {
            self.error
        }
    }

    fn expect_number(&mut self, arg: u32, span: Span) -> bool {
        if self.is_error(arg) {
            return false;
        }
        match self.node(arg) {
            Node::Int | Node::Float | Node::Num => true,
            Node::Unbound => {
                self.make_num(arg);
                true
            }
            Node::Error => false,
            _ => {
                let name = self.render(arg);
                self.error(span, format!("type error: expected a number, found {name}"));
                false
            }
        }
    }

    fn numeric_unary(&mut self, arg: u32, span: Span) -> u32 {
        if self.is_error(arg) {
            return self.error;
        }
        match self.node(arg) {
            Node::Int | Node::Unbound => {
                self.unify(arg, self.int, span);
                self.int
            }
            Node::Float => self.float,
            Node::Num => self.find(arg),
            Node::Error => self.error,
            _ => {
                let name = self.render(arg);
                self.error(span, format!("type error: expected a number, found {name}"));
                self.error
            }
        }
    }

    fn push_type(&mut self, args: &[ExprId], span: Span) -> u32 {
        if args.len() != 2 {
            return self.error;
        }
        let array = self.eval_expr(args[0], None);
        let elem = match self.node(array) {
            Node::Array(elem) => Some(elem),
            Node::Unbound => {
                let elem = self.fresh();
                let array_ty = self.array_ty(elem);
                self.unify(array, array_ty, span);
                Some(elem)
            }
            Node::Error => None,
            _ => {
                let name = self.render(array);
                self.error(span, format!("type error: cannot push onto {name}"));
                None
            }
        };
        if let Some(elem) = elem {
            self.eval_expr(args[1], Some(elem));
        } else {
            self.eval_expr(args[1], None);
        }
        self.find(array)
    }

    fn call(&mut self, callee: Callee, args: &[ExprId], span: Span) -> u32 {
        match callee {
            Callee::Builtin(which) => self.builtin_call(which, args, span),
            Callee::Function(index) => {
                let Some(sig) = self.sigs.get(&index).cloned() else {
                    for arg in args {
                        self.eval_expr(*arg, None);
                    }
                    return self.fresh();
                };
                let (params, ret) = self.instantiate(&sig);
                if params.len() != args.len() {
                    for arg in args {
                        self.eval_expr(*arg, None);
                    }
                    return self.error;
                }
                for (arg, param) in args.iter().zip(params) {
                    self.eval_expr(*arg, Some(param));
                }
                ret
            }
            Callee::Value(callee) => {
                let callee_ty = self.eval_expr(callee, None);
                let sig = match self.node(callee_ty) {
                    Node::Fun { params, ret } => Sig {
                        params,
                        ret,
                        generics: Vec::new(),
                        bounds: Vec::new(),
                    },
                    Node::Scheme {
                        generics,
                        params,
                        ret,
                    } => Sig {
                        params,
                        ret,
                        generics,
                        bounds: Vec::new(),
                    },
                    _ => {
                        let found = self.render(callee_ty);
                        self.error(span, format!("type error: cannot call {found}"));
                        for arg in args {
                            self.eval_expr(*arg, None);
                        }
                        return self.error;
                    }
                };
                let (params, ret) = self.instantiate(&sig);
                if params.len() != args.len() {
                    self.error(
                        span,
                        format!(
                            "type error: expected {} arguments, found {}",
                            params.len(),
                            args.len()
                        ),
                    );
                }
                for (arg, param) in args.iter().zip(params) {
                    self.eval_expr(*arg, Some(param));
                }
                ret
            }
        }
    }

    fn instantiate(&mut self, sig: &Sig) -> (Vec<u32>, u32) {
        if sig.generics.is_empty() {
            return (sig.params.clone(), sig.ret);
        }
        let mut map = HashMap::new();
        for (offset, rigid) in sig.generics.iter().enumerate() {
            let fresh = self.fresh();
            if let Some(bounds) = sig.bounds.get(offset) {
                if !bounds.is_empty() {
                    self.var_bounds.insert(fresh, bounds.clone());
                }
            }
            map.insert(*rigid, fresh);
        }
        let params = sig
            .params
            .iter()
            .map(|ty| self.subst_ty(*ty, &map))
            .collect();
        (params, self.subst_ty(sig.ret, &map))
    }

    fn subst_ty(&mut self, ty: u32, map: &HashMap<u32, u32>) -> u32 {
        let ty = self.find(ty);
        if let Some(replacement) = map.get(&ty).copied() {
            return replacement;
        }
        match self.node(ty) {
            Node::Array(inner) => {
                let inner = self.subst_ty(inner, map);
                self.array_ty(inner)
            }
            Node::Fun { params, ret } => {
                let params = params
                    .into_iter()
                    .map(|param| self.subst_ty(param, map))
                    .collect();
                let ret = self.subst_ty(ret, map);
                self.fun_ty(params, ret)
            }
            Node::Option(inner) => {
                let inner = self.subst_ty(inner, map);
                self.option_ty(inner)
            }
            Node::Result(ok, err) => {
                let ok = self.subst_ty(ok, map);
                let err = self.subst_ty(err, map);
                self.result_ty(ok, err)
            }
            Node::Map(key, value) => {
                let key = self.subst_ty(key, map);
                let value = self.subst_ty(value, map);
                self.map_ty(key, value)
            }
            Node::Pair(left, right) => {
                let left = self.subst_ty(left, map);
                let right = self.subst_ty(right, map);
                self.pair_ty(left, right)
            }
            Node::Set(elem) => {
                let elem = self.subst_ty(elem, map);
                self.set_ty(elem)
            }
            Node::StructApp { index, args } => {
                let args = args
                    .into_iter()
                    .map(|arg| self.subst_ty(arg, map))
                    .collect();
                self.struct_app(index, args)
            }
            Node::EnumApp { index, args } => {
                let args = args
                    .into_iter()
                    .map(|arg| self.subst_ty(arg, map))
                    .collect();
                self.enum_app(index, args)
            }
            _ => ty,
        }
    }

    fn apply_named(&mut self, name: &str, args: &[TypeExpr], span: Span) -> Option<u32> {
        if let Some(index) = self.chunk.structs.iter().position(|def| def.name == name) {
            let expected = self.chunk.structs[index].type_params.len();
            if expected != args.len() {
                self.error(
                    span,
                    format!(
                        "`{name}` expects {expected} type arguments, found {}",
                        args.len()
                    ),
                );
                return Some(self.error);
            }
            let lowered = args.iter().map(|ty| self.lower_type(ty, span)).collect();
            return Some(self.struct_app(index as u32, lowered));
        }
        if let Some(index) = self.chunk.enums.iter().position(|def| def.name == name) {
            let expected = self.chunk.enums[index].type_params.len();
            if expected != args.len() {
                self.error(
                    span,
                    format!(
                        "`{name}` expects {expected} type arguments, found {}",
                        args.len()
                    ),
                );
                return Some(self.error);
            }
            let lowered = args.iter().map(|ty| self.lower_type(ty, span)).collect();
            return Some(self.enum_app(index as u32, lowered));
        }
        None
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
            LValue::Field { target, index } => {
                let container = self.lvalue_ty(target, span);
                if self.is_error(container) {
                    return self.error;
                }
                match self.node(container) {
                    Node::Struct(struct_index)
                    | Node::StructApp {
                        index: struct_index,
                        ..
                    } => {
                        let args = match self.node(container) {
                            Node::StructApp { args, .. } => args,
                            _ => Vec::new(),
                        };
                        let (names, field_ty) = self
                            .chunk
                            .structs
                            .get(struct_index as usize)
                            .and_then(|def| {
                                def.fields
                                    .get(*index as usize)
                                    .map(|field| (def.type_params.clone(), field.ty.clone()))
                            })
                            .unwrap_or_else(|| (Vec::new(), TypeExpr::Named("unit".to_string())));
                        let saved = self.type_subst.clone();
                        for (name, arg) in names.iter().zip(&args) {
                            self.type_subst.insert(name.clone(), *arg);
                        }
                        let lowered = self.lower_type(&field_ty, span);
                        self.type_subst = saved;
                        lowered
                    }
                    Node::Error => self.error,
                    _ => {
                        let name = self.render(container);
                        self.error(span, format!("type error: cannot assign field of {name}"));
                        self.error
                    }
                }
            }
        }
    }

    fn struct_lit(
        &mut self,
        index: u32,
        fields: &[ExprId],
        span: Span,
        expected: Option<u32>,
    ) -> u32 {
        let (names, tys): (Vec<String>, Vec<TypeExpr>) = self
            .chunk
            .structs
            .get(index as usize)
            .map(|def| {
                (
                    def.type_params.clone(),
                    def.fields.iter().map(|field| field.ty.clone()).collect(),
                )
            })
            .unwrap_or_default();
        let args = self.type_args(names.len(), expected, true, index);
        let saved = self.type_subst.clone();
        for (name, arg) in names.iter().zip(&args) {
            self.type_subst.insert(name.clone(), *arg);
        }
        for (expr, ty) in fields.iter().zip(&tys) {
            let expected = self.lower_type(ty, span);
            self.eval_expr(*expr, Some(expected));
        }
        self.type_subst = saved;
        if args.is_empty() {
            self.struct_ty(index)
        } else {
            self.struct_app(index, args)
        }
    }

    fn type_args(
        &mut self,
        count: usize,
        expected: Option<u32>,
        is_struct: bool,
        index: u32,
    ) -> Vec<u32> {
        if count == 0 {
            return Vec::new();
        }
        if let Some(ty) = expected {
            match self.node(ty) {
                Node::StructApp { index: found, args }
                    if is_struct && found == index && args.len() == count =>
                {
                    return args;
                }
                Node::EnumApp { index: found, args }
                    if !is_struct && found == index && args.len() == count =>
                {
                    return args;
                }
                _ => {}
            }
        }
        (0..count).map(|_| self.fresh()).collect()
    }

    fn field_ty(&mut self, target: ExprId, index: u32, span: Span) -> u32 {
        let target_ty = self.eval_expr(target, None);
        if self.is_error(target_ty) {
            return self.error;
        }
        match self.node(target_ty) {
            Node::Struct(struct_index)
            | Node::StructApp {
                index: struct_index,
                ..
            } => {
                let args = match self.node(target_ty) {
                    Node::StructApp { args, .. } => args,
                    _ => Vec::new(),
                };
                let (names, field_ty) = self
                    .chunk
                    .structs
                    .get(struct_index as usize)
                    .and_then(|def| {
                        def.fields
                            .get(index as usize)
                            .map(|field| (def.type_params.clone(), field.ty.clone()))
                    })
                    .unwrap_or_else(|| (Vec::new(), TypeExpr::Named("unit".to_string())));
                let saved = self.type_subst.clone();
                for (name, arg) in names.iter().zip(&args) {
                    self.type_subst.insert(name.clone(), *arg);
                }
                let lowered = self.lower_type(&field_ty, span);
                self.type_subst = saved;
                lowered
            }
            _ => {
                let name = self.render(target_ty);
                self.error(span, format!("type error: cannot read field of {name}"));
                self.error
            }
        }
    }

    fn construct(
        &mut self,
        adt: Adt,
        variant: u32,
        args: &[ExprId],
        span: Span,
        expected: Option<u32>,
    ) -> u32 {
        match adt {
            Adt::Option => {
                let inner = expected
                    .and_then(|ty| match self.node(ty) {
                        Node::Option(inner) => Some(inner),
                        _ => None,
                    })
                    .unwrap_or_else(|| self.fresh());
                if variant == 0 {
                    if let Some(arg) = args.first() {
                        self.eval_expr(*arg, Some(inner));
                    }
                }
                self.option_ty(inner)
            }
            Adt::Result => {
                let (ok, err) = expected
                    .and_then(|ty| match self.node(ty) {
                        Node::Result(ok, err) => Some((ok, err)),
                        _ => None,
                    })
                    .unwrap_or_else(|| (self.fresh(), self.fresh()));
                if let Some(arg) = args.first() {
                    let expected_arg = if variant == 0 { ok } else { err };
                    self.eval_expr(*arg, Some(expected_arg));
                }
                self.result_ty(ok, err)
            }
            Adt::Enum(index) => {
                let names = self
                    .chunk
                    .enums
                    .get(index as usize)
                    .map(|def| def.type_params.clone())
                    .unwrap_or_default();
                let type_args = self.type_args(names.len(), expected, false, index);
                let fields = self
                    .chunk
                    .enums
                    .get(index as usize)
                    .and_then(|def| def.variants.get(variant as usize))
                    .map(|variant| variant.fields.clone())
                    .unwrap_or_default();
                let saved = self.type_subst.clone();
                for (name, arg) in names.iter().zip(&type_args) {
                    self.type_subst.insert(name.clone(), *arg);
                }
                for (arg, ty) in args.iter().zip(&fields) {
                    let expected = self.lower_type(ty, span);
                    self.eval_expr(*arg, Some(expected));
                }
                self.type_subst = saved;
                if type_args.is_empty() {
                    self.enum_ty(index)
                } else {
                    self.enum_app(index, type_args)
                }
            }
            Adt::Struct(_) => self.error,
        }
    }

    fn method_call(
        &mut self,
        receiver: ExprId,
        struct_index: u32,
        method: u32,
        args: &[ExprId],
        span: Span,
    ) -> u32 {
        let receiver_ty = self.eval_expr(receiver, None);
        let type_args = match self.node(receiver_ty) {
            Node::Struct(index) if index == struct_index => Vec::new(),
            Node::StructApp { index, args } if index == struct_index => args,
            Node::Unbound => {
                let count = self
                    .chunk
                    .structs
                    .get(struct_index as usize)
                    .map(|def| def.type_params.len())
                    .unwrap_or(0);
                let args: Vec<u32> = (0..count).map(|_| self.fresh()).collect();
                let expected = if args.is_empty() {
                    self.struct_ty(struct_index)
                } else {
                    self.struct_app(struct_index, args.clone())
                };
                self.unify(receiver_ty, expected, span);
                args
            }
            _ => {
                let found = self.render(receiver_ty);
                self.error(
                    span,
                    format!("type error: expected a struct, found {found}"),
                );
                Vec::new()
            }
        };
        let names = self
            .chunk
            .structs
            .get(struct_index as usize)
            .map(|def| def.type_params.clone())
            .unwrap_or_default();
        let saved = self.type_subst.clone();
        for (name, arg) in names.iter().zip(&type_args) {
            self.type_subst.insert(name.clone(), *arg);
        }
        let params = self
            .chunk
            .structs
            .get(struct_index as usize)
            .and_then(|def| def.methods.get(method as usize))
            .map(|method| method.params.clone())
            .unwrap_or_default();
        for (arg, ty) in args.iter().zip(&params) {
            let expected = match ty {
                Some(ty) => self.lower_type(ty, span),
                None => self.fresh(),
            };
            self.eval_expr(*arg, Some(expected));
        }
        let ret = self
            .method_rets
            .get(&(struct_index, method))
            .copied()
            .unwrap_or(self.unit);
        let rigids = self
            .struct_rigids
            .get(&struct_index)
            .cloned()
            .unwrap_or_default();
        let mut map = HashMap::new();
        for (rigid, arg) in rigids.iter().zip(&type_args) {
            map.insert(*rigid, *arg);
        }
        let ret = if map.is_empty() {
            ret
        } else {
            self.subst_ty(ret, &map)
        };
        self.type_subst = saved;
        ret
    }

    fn match_expr(&mut self, scrutinee: ExprId, arms: &[MatchArm], span: Span) -> u32 {
        let scrutinee_ty = self.eval_expr(scrutinee, None);
        let mut result = None;
        for arm in arms {
            self.bind_pattern(&arm.pattern, scrutinee_ty, span);
            if let Some(guard) = arm.guard {
                self.eval_expr(guard, Some(self.bool_ty));
            }
            let arm_ty = self.eval_expr(arm.body, result);
            result = Some(arm_ty);
        }
        self.exhaustive(scrutinee_ty, arms, span);
        result.unwrap_or(self.unit)
    }

    fn bind_pattern(&mut self, pattern: &Pattern, ty: u32, span: Span) {
        match pattern {
            Pattern::Wild => {}
            Pattern::Bind(place) => self.bind_place(*place, ty),
            Pattern::LitInt(_) => {
                self.unify(ty, self.int, span);
            }
            Pattern::LitFloat(_) => {
                self.unify(ty, self.float, span);
            }
            Pattern::LitBool(_) => {
                self.unify(ty, self.bool_ty, span);
            }
            Pattern::LitStr(_) => {
                self.unify(ty, self.str_ty, span);
            }
            Pattern::Variant {
                adt,
                variant,
                fields,
            } => {
                if let Adt::Enum(index) = *adt {
                    let names = self
                        .chunk
                        .enums
                        .get(index as usize)
                        .map(|def| def.type_params.clone())
                        .unwrap_or_default();
                    let args = match self.node(ty) {
                        Node::EnumApp { index: found, args } if found == index => args,
                        _ => names.iter().map(|_| self.fresh()).collect(),
                    };
                    let constructed = if names.is_empty() {
                        self.enum_ty(index)
                    } else {
                        self.enum_app(index, args.clone())
                    };
                    self.unify(ty, constructed, span);
                    let saved = self.type_subst.clone();
                    for (name, arg) in names.iter().zip(&args) {
                        self.type_subst.insert(name.clone(), *arg);
                    }
                    let field_tys = self.variant_fields(*adt, *variant, span);
                    self.type_subst = saved;
                    for (field, field_ty) in fields.iter().zip(field_tys) {
                        self.bind_pattern(field, field_ty, span);
                    }
                    return;
                }
                let constructed = self.variant_type(*adt, *variant, span);
                self.unify(ty, constructed, span);
                let field_tys = match (*adt, self.node(ty)) {
                    (Adt::Option, Node::Option(inner)) => {
                        if *variant == 0 {
                            vec![inner]
                        } else {
                            Vec::new()
                        }
                    }
                    (Adt::Result, Node::Result(ok, err)) => {
                        vec![if *variant == 0 { ok } else { err }]
                    }
                    _ => self.variant_fields(*adt, *variant, span),
                };
                for (field, field_ty) in fields.iter().zip(field_tys) {
                    self.bind_pattern(field, field_ty, span);
                }
            }
            Pattern::Struct { index, fields } => {
                let struct_ty = self.struct_ty(*index);
                self.unify(ty, struct_ty, span);
                for (slot, field) in fields {
                    let field_ty = self
                        .chunk
                        .structs
                        .get(*index as usize)
                        .and_then(|def| def.fields.get(*slot as usize))
                        .map(|field| self.lower_type(&field.ty.clone(), span))
                        .unwrap_or(self.error);
                    self.bind_pattern(field, field_ty, span);
                }
            }
        }
    }

    fn variant_type(&mut self, adt: Adt, variant: u32, span: Span) -> u32 {
        match adt {
            Adt::Option => {
                let inner = self.fresh();
                self.option_ty(inner)
            }
            Adt::Result => {
                let ok = self.fresh();
                let err = self.fresh();
                self.result_ty(ok, err)
            }
            Adt::Enum(index) => {
                let _ = (variant, span);
                self.enum_ty(index)
            }
            Adt::Struct(index) => self.struct_ty(index),
        }
    }

    fn variant_fields(&mut self, adt: Adt, variant: u32, span: Span) -> Vec<u32> {
        match adt {
            Adt::Option => {
                if variant == 0 {
                    vec![self.fresh()]
                } else {
                    Vec::new()
                }
            }
            Adt::Result => vec![self.fresh()],
            Adt::Enum(index) => self
                .chunk
                .enums
                .get(index as usize)
                .and_then(|def| def.variants.get(variant as usize))
                .map(|variant| {
                    variant
                        .fields
                        .iter()
                        .map(|ty| self.lower_type(ty, span))
                        .collect()
                })
                .unwrap_or_default(),
            Adt::Struct(_) => Vec::new(),
        }
    }

    fn try_expr(&mut self, inner: ExprId, span: Span) -> u32 {
        let inner_ty = self.eval_expr(inner, None);
        let Some(ret) = self.ret else {
            self.error(span, "cannot use `or back` outside a task");
            return self.error;
        };
        match self.node(inner_ty) {
            Node::Option(value) => {
                if !matches!(self.node(ret), Node::Option(_)) {
                    let found = self.render(ret);
                    self.error(
                        span,
                        format!("cannot use `or back` in a task that returns {found}"),
                    );
                }
                value
            }
            Node::Result(value, err) => match self.node(ret) {
                Node::Result(_, ret_err) => {
                    self.unify(err, ret_err, span);
                    value
                }
                _ => {
                    let found = self.render(ret);
                    self.error(
                        span,
                        format!("cannot use `or back` in a task that returns {found}"),
                    );
                    value
                }
            },
            Node::Unbound => {
                self.error(span, "cannot use `or back` in a task that returns none");
                self.error
            }
            _ => {
                let found = self.render(inner_ty);
                self.error(span, format!("cannot use `or back` on {found}"));
                self.error
            }
        }
    }

    fn exhaustive(&mut self, ty: u32, arms: &[MatchArm], span: Span) {
        if arms
            .iter()
            .any(|arm| arm.guard.is_none() && irrefutable(&arm.pattern))
        {
            return;
        }
        let missing: Vec<&str> = match self.node(ty) {
            Node::Option(_) => {
                let mut some = false;
                let mut none = false;
                for arm in arms.iter().filter(|arm| arm.guard.is_none()) {
                    if let Pattern::Variant {
                        adt: Adt::Option,
                        variant,
                        fields,
                    } = &arm.pattern
                    {
                        if *variant == 0 && fields.iter().all(irrefutable) {
                            some = true;
                        }
                        if *variant == 1 {
                            none = true;
                        }
                    }
                }
                [(!some).then_some("got"), (!none).then_some("miss")]
                    .into_iter()
                    .flatten()
                    .collect()
            }
            Node::Result(_, _) => {
                let mut ok = false;
                let mut err = false;
                for arm in arms.iter().filter(|arm| arm.guard.is_none()) {
                    if let Pattern::Variant {
                        adt: Adt::Result,
                        variant,
                        fields,
                    } = &arm.pattern
                    {
                        if *variant == 0 && fields.iter().all(irrefutable) {
                            ok = true;
                        }
                        if *variant == 1 && fields.iter().all(irrefutable) {
                            err = true;
                        }
                    }
                }
                [(!ok).then_some("done"), (!err).then_some("stuck")]
                    .into_iter()
                    .flatten()
                    .collect()
            }
            Node::Enum(index) | Node::EnumApp { index, .. } => {
                let names: Vec<String> = self
                    .chunk
                    .enums
                    .get(index as usize)
                    .map(|def| {
                        def.variants
                            .iter()
                            .map(|variant| variant.name.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                let mut covered = vec![false; names.len()];
                for arm in arms.iter().filter(|arm| arm.guard.is_none()) {
                    if let Pattern::Variant {
                        adt: Adt::Enum(found),
                        variant,
                        fields,
                    } = &arm.pattern
                    {
                        if *found == index && fields.iter().all(irrefutable) {
                            if let Some(slot) = covered.get_mut(*variant as usize) {
                                *slot = true;
                            }
                        }
                    }
                }
                return if covered.iter().all(|item| *item) {
                } else {
                    let missing = names
                        .iter()
                        .zip(&covered)
                        .filter_map(|(name, covered)| (!covered).then_some(name.as_str()))
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.error(
                        span,
                        format!("non-exhaustive match: missing variant {missing}"),
                    );
                };
            }
            Node::Bool => {
                let mut yes = false;
                let mut no = false;
                for arm in arms.iter().filter(|arm| arm.guard.is_none()) {
                    match &arm.pattern {
                        Pattern::LitBool(true) => yes = true,
                        Pattern::LitBool(false) => no = true,
                        _ => {}
                    }
                }
                if yes && no {
                    return;
                }
                self.error(span, "non-exhaustive match: missing variant bool");
                return;
            }
            _ => {
                self.error(span, "non-exhaustive match");
                return;
            }
        };
        if !missing.is_empty() {
            self.error(
                span,
                format!(
                    "non-exhaustive match: missing variant {}",
                    missing.join(", ")
                ),
            );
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

fn comparable_value(node: &Node) -> bool {
    matches!(
        node,
        Node::Array(_)
            | Node::Struct(_)
            | Node::Enum(_)
            | Node::StructApp { .. }
            | Node::EnumApp { .. }
            | Node::Option(_)
            | Node::Result(_, _)
            | Node::Map(_, _)
            | Node::Pair(_, _)
            | Node::Set(_)
            | Node::Bytes
    )
}

fn irrefutable(pattern: &Pattern) -> bool {
    match pattern {
        Pattern::Wild | Pattern::Bind(_) => true,
        Pattern::Struct { fields, .. } => fields.iter().all(|(_, field)| irrefutable(field)),
        _ => false,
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

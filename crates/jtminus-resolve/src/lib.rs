//! Lexical scopes, name resolution, and static types for JT-.
//!
//! Resolution replaces names with symbol ids. [`typecheck`] then checks the
//! resolved chunk. The two steps stay separate so a caller can inspect
//! symbols without running inference.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

use jtminus_syntax::{Ast, Diagnostic, Span, TypeExpr};

mod hir;
mod types;

pub use hir::{
    Adt, Builtin, Callee, EnumDef, Expr, ExprId, ExprKind, Extern, ExternFunction, FieldDef,
    FulfillDef, FulfillMethod, Hir, InterpPart, LValue, MatchArm, MethodDef, NameAt, NameUse,
    Pattern, Place, PromiseDef, PromiseMethod, Stmt, StmtId, StmtKind, StructDef, Symbol,
    SymbolKind, VariantDef,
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
    pub promises: Vec<PromiseDef>,
    pub fulfills: Vec<FulfillDef>,
}

fn builtin(which: Builtin, arity: u32) -> Extern {
    Extern::Builtin { which, arity }
}

/// Names that exist before any user code runs.
pub fn builtin_seed() -> ResolveSeed {
    ResolveSeed {
        bindings: vec![
            ("show".to_string(), builtin(Builtin::Print, 1)),
            ("len".to_string(), builtin(Builtin::Len, 1)),
            ("abs".to_string(), builtin(Builtin::Abs, 1)),
            ("floor".to_string(), builtin(Builtin::Floor, 1)),
            ("ceil".to_string(), builtin(Builtin::Ceil, 1)),
            ("round".to_string(), builtin(Builtin::Round, 1)),
            ("sqrt".to_string(), builtin(Builtin::Sqrt, 1)),
            ("pow".to_string(), builtin(Builtin::Pow, 2)),
            ("sin".to_string(), builtin(Builtin::Sin, 1)),
            ("cos".to_string(), builtin(Builtin::Cos, 1)),
            ("log".to_string(), builtin(Builtin::Log, 1)),
            ("exp".to_string(), builtin(Builtin::Exp, 1)),
            ("pi".to_string(), builtin(Builtin::Pi, 0)),
            ("e".to_string(), builtin(Builtin::E, 0)),
            ("min".to_string(), builtin(Builtin::Min, 2)),
            ("max".to_string(), builtin(Builtin::Max, 2)),
            ("push".to_string(), builtin(Builtin::Push, 2)),
            ("text".to_string(), builtin(Builtin::Str, 1)),
            ("whole".to_string(), builtin(Builtin::Int, 1)),
            ("assert".to_string(), builtin(Builtin::Assert, 1)),
            ("read".to_string(), builtin(Builtin::Read, 1)),
            ("write".to_string(), builtin(Builtin::Write, 2)),
            ("lines".to_string(), builtin(Builtin::Lines, 1)),
            ("split".to_string(), builtin(Builtin::Split, 2)),
            ("join".to_string(), builtin(Builtin::Join, 2)),
            ("contains".to_string(), builtin(Builtin::Contains, 2)),
            ("trim".to_string(), builtin(Builtin::Trim, 1)),
            ("put".to_string(), builtin(Builtin::Insert, 3)),
            ("get".to_string(), builtin(Builtin::Get, 2)),
            ("keys".to_string(), builtin(Builtin::Keys, 1)),
            ("replace".to_string(), builtin(Builtin::Replace, 3)),
            ("starts".to_string(), builtin(Builtin::Starts, 2)),
            ("ends".to_string(), builtin(Builtin::Ends, 2)),
            ("find".to_string(), builtin(Builtin::Find, 2)),
            ("repeat".to_string(), builtin(Builtin::Repeat, 2)),
            ("pad".to_string(), builtin(Builtin::Pad, 2)),
            ("pad_left".to_string(), builtin(Builtin::PadLeft, 2)),
            ("lower".to_string(), builtin(Builtin::Lower, 1)),
            ("upper".to_string(), builtin(Builtin::Upper, 1)),
            ("pop".to_string(), builtin(Builtin::Pop, 1)),
            ("insert".to_string(), builtin(Builtin::ListInsert, 3)),
            ("remove".to_string(), builtin(Builtin::Remove, 2)),
            ("reverse".to_string(), builtin(Builtin::Reverse, 1)),
            ("sort".to_string(), builtin(Builtin::Sort, 1)),
            ("sort_by".to_string(), builtin(Builtin::SortBy, 2)),
            ("index_of".to_string(), builtin(Builtin::IndexOf, 2)),
            ("has".to_string(), builtin(Builtin::Has, 2)),
            ("unique".to_string(), builtin(Builtin::Unique, 1)),
            ("flatten".to_string(), builtin(Builtin::Flatten, 1)),
            ("enqueue".to_string(), builtin(Builtin::Enqueue, 2)),
            ("dequeue".to_string(), builtin(Builtin::Dequeue, 1)),
            ("push_front".to_string(), builtin(Builtin::PushFront, 2)),
            ("pop_front".to_string(), builtin(Builtin::PopFront, 1)),
            ("heap_push".to_string(), builtin(Builtin::HeapPush, 2)),
            ("heap_pop".to_string(), builtin(Builtin::HeapPop, 1)),
            ("drop".to_string(), builtin(Builtin::Drop, 2)),
            ("has_key".to_string(), builtin(Builtin::HasKey, 2)),
            ("values".to_string(), builtin(Builtin::Values, 1)),
            ("entries".to_string(), builtin(Builtin::Entries, 1)),
            ("merge".to_string(), builtin(Builtin::Merge, 2)),
            ("include".to_string(), builtin(Builtin::Include, 2)),
            ("exclude".to_string(), builtin(Builtin::Exclude, 2)),
            ("union".to_string(), builtin(Builtin::Union, 2)),
            ("intersect".to_string(), builtin(Builtin::Intersect, 2)),
            ("differ".to_string(), builtin(Builtin::Differ, 2)),
            ("members".to_string(), builtin(Builtin::Members, 1)),
            ("gcd".to_string(), builtin(Builtin::Gcd, 2)),
            ("clamp".to_string(), builtin(Builtin::Clamp, 3)),
            ("seed".to_string(), builtin(Builtin::Seed, 1)),
            ("random".to_string(), builtin(Builtin::Random, 0)),
            ("random_whole".to_string(), builtin(Builtin::RandomWhole, 2)),
            ("now".to_string(), builtin(Builtin::Now, 0)),
            ("sleep".to_string(), builtin(Builtin::Sleep, 1)),
            ("stamp".to_string(), builtin(Builtin::Stamp, 1)),
            ("stamp_in".to_string(), builtin(Builtin::StampIn, 2)),
            ("parse_stamp".to_string(), builtin(Builtin::ParseStamp, 1)),
            ("exists".to_string(), builtin(Builtin::Exists, 1)),
            ("delete".to_string(), builtin(Builtin::Delete, 1)),
            ("rename".to_string(), builtin(Builtin::Rename, 2)),
            ("copy".to_string(), builtin(Builtin::Copy, 2)),
            ("list_dir".to_string(), builtin(Builtin::ListDir, 1)),
            ("make_dir".to_string(), builtin(Builtin::MakeDir, 1)),
            ("meta".to_string(), builtin(Builtin::Meta, 1)),
            ("append".to_string(), builtin(Builtin::Append, 2)),
            ("read_bytes".to_string(), builtin(Builtin::ReadBytes, 1)),
            ("write_bytes".to_string(), builtin(Builtin::WriteBytes, 2)),
            ("read_chunk".to_string(), builtin(Builtin::ReadChunk, 3)),
            ("temp_file".to_string(), builtin(Builtin::TempFile, 0)),
            ("temp_dir".to_string(), builtin(Builtin::TempDir, 0)),
            ("join_path".to_string(), builtin(Builtin::JoinPath, 2)),
            ("parent".to_string(), builtin(Builtin::Parent, 1)),
            ("file_name".to_string(), builtin(Builtin::FileName, 1)),
            ("extension".to_string(), builtin(Builtin::Extension, 1)),
            ("absolute".to_string(), builtin(Builtin::Absolute, 1)),
            (
                "normalize_path".to_string(),
                builtin(Builtin::NormalizePath, 1),
            ),
            ("args".to_string(), builtin(Builtin::Args, 0)),
            ("input".to_string(), builtin(Builtin::Input, 0)),
            ("shout".to_string(), builtin(Builtin::Shout, 1)),
            ("env".to_string(), builtin(Builtin::Env, 1)),
            ("run".to_string(), builtin(Builtin::Run, 2)),
            ("halt".to_string(), builtin(Builtin::Halt, 1)),
            ("log_line".to_string(), builtin(Builtin::LogMsg, 2)),
            ("assert_eq".to_string(), builtin(Builtin::AssertEq, 2)),
            ("matches".to_string(), builtin(Builtin::Matches, 2)),
            ("capture".to_string(), builtin(Builtin::Capture, 2)),
            ("csv".to_string(), builtin(Builtin::Csv, 1)),
            ("to_csv".to_string(), builtin(Builtin::ToCsv, 1)),
            ("bytes".to_string(), builtin(Builtin::BytesOf, 1)),
            ("utf8".to_string(), builtin(Builtin::Utf8, 1)),
            ("hex".to_string(), builtin(Builtin::Hex, 1)),
            ("unhex".to_string(), builtin(Builtin::Unhex, 1)),
            ("base64".to_string(), builtin(Builtin::Base64, 1)),
            ("unbase64".to_string(), builtin(Builtin::Unbase64, 1)),
            ("sha256".to_string(), builtin(Builtin::Sha256, 1)),
            ("gzip".to_string(), builtin(Builtin::Gzip, 1)),
            ("gunzip".to_string(), builtin(Builtin::Gunzip, 1)),
            ("to_json".to_string(), builtin(Builtin::ToJson, 1)),
            ("json_get".to_string(), builtin(Builtin::JsonGet, 2)),
            ("tcp_listen".to_string(), builtin(Builtin::TcpListen, 1)),
            ("tcp_accept".to_string(), builtin(Builtin::TcpAccept, 1)),
            ("tcp_connect".to_string(), builtin(Builtin::TcpConnect, 2)),
            ("tcp_send".to_string(), builtin(Builtin::TcpSend, 2)),
            ("tcp_recv".to_string(), builtin(Builtin::TcpRecv, 1)),
            ("tcp_close".to_string(), builtin(Builtin::TcpClose, 1)),
            ("http_get".to_string(), builtin(Builtin::HttpGet, 1)),
            ("http_post".to_string(), builtin(Builtin::HttpPost, 2)),
            ("http_serve".to_string(), builtin(Builtin::HttpServe, 1)),
            ("http_next".to_string(), builtin(Builtin::HttpNext, 1)),
            ("http_path".to_string(), builtin(Builtin::HttpPath, 1)),
            ("http_method".to_string(), builtin(Builtin::HttpMethod, 1)),
            ("http_body".to_string(), builtin(Builtin::HttpBody, 1)),
            ("http_reply".to_string(), builtin(Builtin::HttpReply, 3)),
            ("http_open".to_string(), builtin(Builtin::HttpOpen, 1)),
            ("http_chunk".to_string(), builtin(Builtin::HttpChunk, 1)),
            ("sse_next".to_string(), builtin(Builtin::SseNext, 1)),
            ("tls_connect".to_string(), builtin(Builtin::TlsConnect, 2)),
            ("tls_send".to_string(), builtin(Builtin::TlsSend, 2)),
            ("tls_recv".to_string(), builtin(Builtin::TlsRecv, 1)),
            ("tls_close".to_string(), builtin(Builtin::TlsClose, 1)),
            ("ws_connect".to_string(), builtin(Builtin::WsConnect, 1)),
            ("ws_send".to_string(), builtin(Builtin::WsSend, 2)),
            ("ws_recv".to_string(), builtin(Builtin::WsRecv, 1)),
            ("ws_close".to_string(), builtin(Builtin::WsClose, 1)),
            ("ws_accept".to_string(), builtin(Builtin::WsAccept, 1)),
            ("db_open".to_string(), builtin(Builtin::DbOpen, 1)),
            ("db_exec".to_string(), builtin(Builtin::DbExec, 2)),
            ("db_query".to_string(), builtin(Builtin::DbQuery, 2)),
            ("db_close".to_string(), builtin(Builtin::DbClose, 1)),
            ("pg_open".to_string(), builtin(Builtin::PgOpen, 1)),
            ("pg_exec".to_string(), builtin(Builtin::PgExec, 2)),
            ("pg_query".to_string(), builtin(Builtin::PgQuery, 2)),
            ("pg_close".to_string(), builtin(Builtin::PgClose, 1)),
            ("model_reply".to_string(), builtin(Builtin::ModelReply, 1)),
            ("model_stream".to_string(), builtin(Builtin::ModelStream, 1)),
            ("hmac".to_string(), builtin(Builtin::Hmac, 2)),
            ("random_bytes".to_string(), builtin(Builtin::RandomBytes, 1)),
            ("secret_hash".to_string(), builtin(Builtin::SecretHash, 2)),
            ("secret_ok".to_string(), builtin(Builtin::SecretOk, 3)),
            ("config_read".to_string(), builtin(Builtin::ConfigRead, 1)),
            ("job_push".to_string(), builtin(Builtin::JobPush, 1)),
            ("job_pop".to_string(), builtin(Builtin::JobPop, 0)),
            ("screen_clear".to_string(), builtin(Builtin::ScreenClear, 0)),
            ("screen_at".to_string(), builtin(Builtin::ScreenAt, 3)),
        ],
        global_count: 0,
        function_count: 0,
        structs: Vec::new(),
        enums: Vec::new(),
        promises: Vec::new(),
        fulfills: Vec::new(),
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
    pub promises: Vec<PromiseDef>,
    pub fulfills: Vec<FulfillDef>,
    pub new_bindings: Vec<(String, Extern)>,
    /// Functions and globals introduced by this chunk, in definition order.
    pub symbols: Vec<Symbol>,
    /// Names in scope, for completion. Filled even when resolution reports errors.
    pub names: Vec<NameAt>,
    /// Uses of names defined in this file, for go to definition.
    pub uses: Vec<NameUse>,
    /// Functions from earlier chunks. The session fills this before type checking.
    pub extern_functions: Vec<ExternFunction>,
}

#[derive(Clone, Debug)]
pub struct ResolvedFunction {
    pub name: String,
    pub arity: u32,
    pub type_params: Vec<String>,
    /// Promise names required of each type parameter, parallel to `type_params`.
    pub bounds: Vec<Vec<String>>,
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
    let (chunk, diagnostics) = resolve_chunk(ast, seed);
    if diagnostics.is_empty() {
        Ok(chunk)
    } else {
        Err(diagnostics)
    }
}

/// Names and uses from one file, kept even when the file has resolve errors.
pub fn index_names(source: &str) -> (Vec<NameAt>, Vec<NameUse>) {
    let Ok(ast) = jtminus_syntax::parse(source) else {
        return (Vec::new(), Vec::new());
    };
    let (chunk, _) = resolve_chunk(&ast, &builtin_seed());
    (chunk.names, chunk.uses)
}

fn resolve_chunk(ast: &Ast, seed: &ResolveSeed) -> (ResolvedChunk, Vec<Diagnostic>) {
    let mut resolver = Resolver::new(ast, seed);
    resolver.declare_functions();
    resolver.prepare_types();
    resolver.prepare_promises();
    let mut functions = resolver.resolve_functions();
    resolver.resolve_methods();
    functions.extend(resolver.resolve_fulfill_functions());
    let (body, tail) = resolver.resolve_top();
    let chunk = ResolvedChunk {
        functions,
        top: resolver.take_hir(),
        body,
        tail,
        global_count: resolver.global_count,
        structs: std::mem::take(&mut resolver.structs),
        enums: std::mem::take(&mut resolver.enums),
        promises: std::mem::take(&mut resolver.promises),
        fulfills: std::mem::take(&mut resolver.fulfills),
        new_bindings: resolver.new_bindings,
        symbols: resolver.chunk_symbols,
        names: resolver.names,
        uses: resolver.uses,
        extern_functions: Vec::new(),
    };
    (chunk, resolver.diagnostics)
}

#[derive(Clone, Copy)]
enum Binding {
    Global(u32),
    Local(u32),
    Function { index: u32, arity: u32 },
    Builtin { which: Builtin, arity: u32 },
    Struct(u32),
    Enum(u32),
}

/// A struct-shaped type tracked while resolving fields and methods.
#[derive(Clone, Debug)]
enum Form {
    Struct(u32),
    Array(Box<Form>),
}

impl From<Extern> for Binding {
    fn from(binding: Extern) -> Self {
        match binding {
            Extern::Global(slot) => Binding::Global(slot),
            Extern::Function { index, arity } => Binding::Function { index, arity },
            Extern::Builtin { which, arity } => Binding::Builtin { which, arity },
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
    structs: Vec<StructDef>,
    enums: Vec<EnumDef>,
    promises: Vec<PromiseDef>,
    fulfills: Vec<FulfillDef>,
    /// `(true, slot)` is a local. `(false, slot)` is a global.
    place_form: HashMap<(bool, u32), Form>,
    expr_form: HashMap<u32, Form>,
    seed_structs: usize,
    /// Scope index at which the current closure started. Outer places are captured.
    capture_floor: Option<usize>,
    captures: Vec<Place>,
    capture_slots: HashMap<(bool, u32), u32>,
    names: Vec<NameAt>,
    uses: Vec<NameUse>,
    /// Definition spans parallel to `scopes`. A zero-length span is an external name.
    def_spans: Vec<HashMap<String, Span>>,
    /// Range assigned to bindings created now.
    visible: Span,
}

impl<'a> Resolver<'a> {
    fn new(ast: &'a Ast, seed: &ResolveSeed) -> Self {
        let mut global = HashMap::new();
        let mut global_spans = HashMap::new();
        let mut names = Vec::new();
        let file = Span::new(0, u32::MAX);
        for (name, binding) in &seed.bindings {
            global.insert(name.clone(), Binding::from(*binding));
            global_spans.insert(name.clone(), Span::new(0, 0));
            names.push(NameAt {
                name: name.clone(),
                def: Span::new(0, 0),
                visible: file,
            });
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
            structs: seed.structs.clone(),
            enums: seed.enums.clone(),
            promises: seed.promises.clone(),
            fulfills: seed.fulfills.clone(),
            place_form: HashMap::new(),
            expr_form: HashMap::new(),
            seed_structs: seed.structs.len(),
            capture_floor: None,
            captures: Vec::new(),
            capture_slots: HashMap::new(),
            names,
            uses: Vec::new(),
            def_spans: vec![global_spans],
            visible: file,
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
            if self.scopes[0]
                .get(&name)
                .is_some_and(|binding| !matches!(binding, Binding::Builtin { .. }))
            {
                self.error(span, format!("duplicate binding `{name}`"));
                continue;
            }
            self.scopes[0].insert(name.clone(), Binding::Function { index, arity });
            self.def_spans[0].insert(name.clone(), span);
            self.names.push(NameAt {
                name: name.clone(),
                def: span,
                visible: Span::new(0, u32::MAX),
            });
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
        let saved_visible = self.visible;
        self.loop_depth = 0;
        self.in_function = true;
        self.next_local = 0;
        self.visible = function.span;
        self.push_scope();
        for param in &function.params {
            let place = self.bind_new(&param.name, param.span);
            self.note_annotated(place, param.ty.as_ref());
        }
        let body = self.resolve_expr(function.body);
        let local_count = self.next_local;
        self.pop_scope();
        self.visible = saved_visible;
        self.in_function = false;
        self.loop_depth = saved_loop;
        ResolvedFunction {
            name: function.name,
            arity: function.params.len() as u32,
            type_params: function.type_params,
            bounds: function.bounds,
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
                if let Some(annotated) = ty.as_ref().and_then(|ty| self.form_of_type(ty)) {
                    self.note_place(place, annotated);
                } else if let Some(form) = self.expr_form.get(&init.0).cloned() {
                    self.note_place(place, form);
                }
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
                let saved_visible = self.visible;
                self.visible = span;
                let place = self.bind_ephemeral(&name, name_span);
                self.visible = saved_visible;
                if let Some(Form::Array(inner)) = self.expr_form.get(&iter.0).cloned() {
                    self.note_place(place, *inner);
                } else if let Some(form) = self.next_item_form(iter) {
                    self.note_place(place, form);
                }
                self.loop_depth += 1;
                let body = self.resolve_expr(body);
                self.loop_depth -= 1;
                self.pop_scope();
                StmtKind::For { place, iter, body }
            }
            jtminus_syntax::StmtKind::Break => {
                if self.loop_depth == 0 {
                    self.error(span, "leave outside of a loop");
                }
                StmtKind::Break
            }
            jtminus_syntax::StmtKind::Continue => {
                if self.loop_depth == 0 {
                    self.error(span, "skip outside of a loop");
                }
                StmtKind::Continue
            }
            jtminus_syntax::StmtKind::Return { value } => {
                if !self.in_function {
                    self.error(span, "yield outside of a task");
                }
                StmtKind::Return {
                    value: self.resolve_expr(value),
                }
            }
            jtminus_syntax::StmtKind::Fail { value } => {
                if !self.in_function {
                    self.error(span, "fail outside of a task");
                }
                StmtKind::Fail {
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
            jtminus_syntax::ExprKind::Array(elems) => {
                let elems: Vec<_> = elems
                    .into_iter()
                    .map(|elem| self.resolve_expr(elem))
                    .collect();
                let form = common_form(&elems, &self.expr_form);
                let id = self.push_expr(ExprKind::Array(elems), span);
                if let Some(form) = form {
                    self.expr_form.insert(id.0, Form::Array(Box::new(form)));
                }
                return id;
            }
            jtminus_syntax::ExprKind::Ident(name) => {
                if let Some((Binding::Function { index, .. }, _)) = self.lookup_scoped(&name) {
                    self.note_use(&name, span);
                    return self.push_expr(ExprKind::Function(index), span);
                }
                let place = self.resolve_value(&name, span);
                if let Some(form) = self.place_form.get(&place_key(place)).cloned() {
                    let id = self.push_expr(ExprKind::Place(place), span);
                    self.expr_form.insert(id.0, form);
                    return id;
                }
                ExprKind::Place(place)
            }
            jtminus_syntax::ExprKind::Index { target, index } => {
                let target = self.resolve_expr(target);
                let index = self.resolve_expr(index);
                let id = self.push_expr(ExprKind::Index { target, index }, span);
                if let Some(Form::Array(inner)) = self.expr_form.get(&target.0).cloned() {
                    self.expr_form.insert(id.0, *inner);
                }
                return id;
            }
            jtminus_syntax::ExprKind::Slice { target, start, end } => {
                let target = self.resolve_expr(target);
                let start = start.map(|expr| self.resolve_expr(expr));
                let end = end.map(|expr| self.resolve_expr(expr));
                let id = self.push_expr(ExprKind::Slice { target, start, end }, span);
                if let Some(form) = self.expr_form.get(&target.0).cloned() {
                    self.expr_form.insert(id.0, form);
                }
                return id;
            }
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
                if let jtminus_syntax::ExprKind::Field {
                    target,
                    name,
                    name_span,
                } = self.ast.expr(callee).kind.clone()
                {
                    return self.resolve_method_call(target, &name, name_span, args, span);
                }
                let argc = args.len();
                let args: Vec<_> = args.into_iter().map(|arg| self.resolve_expr(arg)).collect();
                let callee = self.resolve_callee(callee, argc, span);
                let id = self.push_expr(ExprKind::Call { callee, args }, span);
                if let Callee::Function(index) = callee {
                    if let Some(form) = self.function_form(index) {
                        self.expr_form.insert(id.0, form);
                    }
                }
                return id;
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
                let saved_visible = self.visible;
                self.visible = span;
                self.push_scope();
                let stmts = stmts
                    .into_iter()
                    .map(|stmt| self.resolve_stmt(stmt))
                    .collect();
                let tail = tail.map(|expr| self.resolve_expr(expr));
                let form = tail.and_then(|expr| self.expr_form.get(&expr.0).cloned());
                self.pop_scope();
                self.visible = saved_visible;
                let id = self.push_expr(ExprKind::Block { stmts, tail }, span);
                if let Some(form) = form {
                    self.expr_form.insert(id.0, form);
                }
                return id;
            }
            jtminus_syntax::ExprKind::StructLit {
                name,
                name_span,
                fields,
            } => return self.resolve_struct_lit(&name, name_span, &fields, span),
            jtminus_syntax::ExprKind::Field {
                target,
                name,
                name_span,
            } => return self.resolve_field(target, &name, name_span, span),
            jtminus_syntax::ExprKind::Construct {
                enum_name,
                variant,
                args,
            } => return self.resolve_construct(enum_name.as_deref(), &variant, &args, span),
            jtminus_syntax::ExprKind::Match { scrutinee, arms } => {
                return self.resolve_match(scrutinee, &arms, span);
            }
            jtminus_syntax::ExprKind::Try(inner) => ExprKind::Try(self.resolve_expr(inner)),
            jtminus_syntax::ExprKind::MapLit(pairs) => {
                let pairs = pairs
                    .into_iter()
                    .map(|(key, value)| (self.resolve_expr(key), self.resolve_expr(value)))
                    .collect();
                ExprKind::MapLit(pairs)
            }
            jtminus_syntax::ExprKind::Pair(left, right) => {
                let left = self.resolve_expr(left);
                let right = self.resolve_expr(right);
                ExprKind::Pair(left, right)
            }
            jtminus_syntax::ExprKind::SetLit(items) => {
                let items = items
                    .into_iter()
                    .map(|item| self.resolve_expr(item))
                    .collect();
                ExprKind::SetLit(items)
            }
            jtminus_syntax::ExprKind::Closure {
                type_params,
                bounds,
                params,
                ret,
                body,
            } => {
                return self.resolve_closure(&type_params, &bounds, &params, ret, body, span);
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
        let jtminus_syntax::ExprKind::Ident(name) = &expr.kind else {
            let value = self.resolve_expr(callee);
            return Callee::Value(value);
        };
        self.note_use(name, expr.span);
        match self.lookup_scoped(name) {
            Some((Binding::Function { index, arity }, _)) => {
                self.check_arity(name, arity, argc, span);
                Callee::Function(index)
            }
            Some((Binding::Builtin { which, arity }, _)) => {
                self.check_arity(name, arity, argc, span);
                Callee::Builtin(which)
            }
            Some((Binding::Global(slot), depth)) => {
                let place = self.capture_if_needed(Place::Global(slot), depth);
                Callee::Value(self.push_expr(ExprKind::Place(place), expr.span))
            }
            Some((Binding::Local(slot), depth)) => {
                let place = self.capture_if_needed(Place::Local(slot), depth);
                Callee::Value(self.push_expr(ExprKind::Place(place), expr.span))
            }
            Some((Binding::Struct(_) | Binding::Enum(_), _)) => {
                self.error(expr.span, format!("`{name}` is not a function"));
                Callee::Builtin(Builtin::Print)
            }
            None => {
                self.error(expr.span, format!("undefined variable `{name}`"));
                Callee::Builtin(Builtin::Print)
            }
        }
    }

    fn resolve_value(&mut self, name: &str, span: Span) -> Place {
        self.note_use(name, span);
        match self.lookup_scoped(name) {
            Some((Binding::Global(slot), depth)) => {
                self.capture_if_needed(Place::Global(slot), depth)
            }
            Some((Binding::Local(slot), depth)) => {
                self.capture_if_needed(Place::Local(slot), depth)
            }
            Some((
                Binding::Function { .. }
                | Binding::Builtin { .. }
                | Binding::Struct(_)
                | Binding::Enum(_),
                _,
            )) => {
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
            jtminus_syntax::AssignTarget::Field {
                target,
                name,
                name_span,
            } => {
                let inner = self.resolve_lvalue(target);
                let index = self.field_on_lvalue(&inner, name, *name_span);
                LValue::Field {
                    target: Box::new(inner),
                    index,
                }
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
        if self.scope_has(name) && !self.shadows_builtin(name) {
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
        if let Some(spans) = self.def_spans.last_mut() {
            spans.insert(name.to_string(), symbol.span);
        }
        self.names.push(NameAt {
            name: name.to_string(),
            def: symbol.span,
            visible: self.visible,
        });
        self.symbols.push(symbol);
    }

    fn note_use(&mut self, name: &str, span: Span) {
        let Some(def) = self.def_span(name) else {
            return;
        };
        if def.end == 0 {
            return;
        }
        self.uses.push(NameUse {
            name: name.to_string(),
            at: span,
            def,
        });
    }

    fn def_span(&self, name: &str) -> Option<Span> {
        for scope in self.def_spans.iter().rev() {
            if let Some(span) = scope.get(name) {
                return Some(*span);
            }
        }
        None
    }

    fn field_span(&self, index: u32, name: &str) -> Option<Span> {
        let struct_name = self.structs.get(index as usize)?.name.as_str();
        let decl = self
            .ast
            .structs
            .iter()
            .find(|decl| decl.name == struct_name)?;
        decl.fields
            .iter()
            .find(|field| field.name == name)
            .map(|field| field.span)
    }

    fn method_span(&self, index: u32, name: &str) -> Option<Span> {
        let struct_name = self.structs.get(index as usize)?.name.as_str();
        let decl = self
            .ast
            .structs
            .iter()
            .find(|decl| decl.name == struct_name)?;
        decl.methods
            .iter()
            .find(|method| method.name == name)
            .map(|method| method.name_span)
    }

    fn lookup(&self, name: &str) -> Option<Binding> {
        self.lookup_scoped(name).map(|(binding, _)| binding)
    }

    fn lookup_scoped(&self, name: &str) -> Option<(Binding, usize)> {
        for (depth, scope) in self.scopes.iter().enumerate().rev() {
            if let Some(binding) = scope.get(name) {
                return Some((*binding, depth));
            }
        }
        None
    }

    fn capture_if_needed(&mut self, place: Place, depth: usize) -> Place {
        let Some(floor) = self.capture_floor else {
            return place;
        };
        if depth >= floor {
            return place;
        }
        let key = place_key(place);
        if let Some(slot) = self.capture_slots.get(&key).copied() {
            return Place::Local(slot);
        }
        let slot = self.next_local;
        self.next_local += 1;
        self.capture_slots.insert(key, slot);
        self.captures.push(place);
        if let Some(form) = self.place_form.get(&key).cloned() {
            self.note_place(Place::Local(slot), form);
        }
        Place::Local(slot)
    }

    fn resolve_closure(
        &mut self,
        type_params: &[String],
        bounds: &[Vec<String>],
        params: &[jtminus_syntax::Param],
        ret: Option<TypeExpr>,
        body: jtminus_syntax::ExprId,
        span: Span,
    ) -> ExprId {
        let saved_floor = self.capture_floor;
        let saved_captures = std::mem::take(&mut self.captures);
        let saved_slots = std::mem::take(&mut self.capture_slots);
        let saved_next = self.next_local;
        let saved_function = self.in_function;
        let saved_visible = self.visible;
        self.capture_floor = Some(self.scopes.len());
        self.next_local = 0;
        self.in_function = true;
        self.visible = span;
        self.push_scope();
        let param_tys = params
            .iter()
            .map(|param| {
                let place = self.bind_new(&param.name, param.span);
                self.note_annotated(place, param.ty.as_ref());
                param.ty.clone()
            })
            .collect();
        let body = self.resolve_expr(body);
        let local_count = self.next_local;
        let captures = std::mem::take(&mut self.captures);
        self.pop_scope();
        self.capture_floor = saved_floor;
        self.captures = saved_captures;
        self.capture_slots = saved_slots;
        self.next_local = saved_next;
        self.in_function = saved_function;
        self.visible = saved_visible;
        self.push_expr(
            ExprKind::Closure {
                type_params: type_params.to_vec(),
                params: param_tys,
                ret,
                body,
                captures,
                local_count,
                bounds: bounds.to_vec(),
            },
            span,
        )
    }

    fn scope_has(&self, name: &str) -> bool {
        self.scopes
            .last()
            .is_some_and(|scope| scope.contains_key(name))
    }

    /// A user binding may hide a built-in. A second user binding of the same
    /// name in that scope is still a duplicate.
    fn shadows_builtin(&self, name: &str) -> bool {
        self.scopes.len() == 1 && matches!(self.scopes[0].get(name), Some(Binding::Builtin { .. }))
    }

    fn prepare_types(&mut self) {
        let structs = self.ast.structs.clone();
        for decl in structs {
            if self.scopes[0].contains_key(&decl.name) {
                self.error(decl.name_span, format!("duplicate binding `{}`", decl.name));
                continue;
            }
            let index = self.structs.len() as u32;
            self.bind_type_name(
                &decl.name,
                decl.name_span,
                Binding::Struct(index),
                Extern::Struct(index),
            );
            let mut seen = HashSet::new();
            let mut fields = Vec::new();
            for field in &decl.fields {
                if !seen.insert(field.name.clone()) {
                    self.error(field.span, format!("duplicate field `{}`", field.name));
                }
                fields.push(FieldDef {
                    name: field.name.clone(),
                    ty: field.ty.clone(),
                });
            }
            for method in &decl.methods {
                if !seen.insert(method.name.clone()) {
                    self.error(
                        method.name_span,
                        format!("duplicate field `{}`", method.name),
                    );
                }
            }
            self.structs.push(StructDef {
                name: decl.name,
                type_params: decl.type_params,
                fields,
                methods: Vec::new(),
                span: decl.span,
            });
        }
        let enums = self.ast.enums.clone();
        for decl in enums {
            if self.scopes[0].contains_key(&decl.name) {
                self.error(decl.name_span, format!("duplicate binding `{}`", decl.name));
                continue;
            }
            let index = self.enums.len() as u32;
            self.bind_type_name(
                &decl.name,
                decl.name_span,
                Binding::Enum(index),
                Extern::Enum(index),
            );
            let mut seen = HashSet::new();
            let mut variants = Vec::new();
            for variant in &decl.variants {
                if !seen.insert(variant.name.clone()) {
                    self.error(
                        variant.span,
                        format!("duplicate variant `{}`", variant.name),
                    );
                }
                variants.push(VariantDef {
                    name: variant.name.clone(),
                    fields: variant.fields.clone(),
                });
            }
            self.enums.push(EnumDef {
                name: decl.name,
                type_params: decl.type_params,
                variants,
                span: decl.span,
            });
        }
    }

    fn bind_type_name(&mut self, name: &str, span: Span, binding: Binding, ext: Extern) {
        let kind = match binding {
            Binding::Struct(index) => SymbolKind::Struct(index),
            Binding::Enum(index) => SymbolKind::Enum(index),
            _ => SymbolKind::Struct(0),
        };
        self.scopes[0].insert(name.to_string(), binding);
        self.def_spans[0].insert(name.to_string(), span);
        self.names.push(NameAt {
            name: name.to_string(),
            def: span,
            visible: Span::new(0, u32::MAX),
        });
        self.chunk_symbols.push(Symbol {
            name: name.to_string(),
            span,
            kind,
        });
        self.new_bindings.push((name.to_string(), ext));
    }

    fn resolve_methods(&mut self) {
        let decls = self.ast.structs.clone();
        for decl in &decls {
            let Some(struct_index) = self.struct_named(&decl.name) else {
                continue;
            };
            if (struct_index as usize) < self.seed_structs {
                continue;
            }
            let mut methods = Vec::new();
            for method in &decl.methods {
                methods.push(self.resolve_method(struct_index, method));
            }
            if let Some(def) = self.structs.get_mut(struct_index as usize) {
                def.methods = methods;
            }
        }
    }

    fn resolve_method(&mut self, struct_index: u32, method: &jtminus_syntax::Method) -> MethodDef {
        let saved_loop = self.loop_depth;
        let saved_visible = self.visible;
        self.loop_depth = 0;
        self.in_function = true;
        self.next_local = 0;
        self.visible = method.span;
        self.push_scope();
        if method.has_self {
            let place = self.bind_new("self", method.name_span);
            self.note_place(place, Form::Struct(struct_index));
        }
        for param in &method.params {
            let place = self.bind_new(&param.name, param.span);
            self.note_annotated(place, param.ty.as_ref());
        }
        let body = self.resolve_expr(method.body);
        let local_count = self.next_local;
        self.pop_scope();
        self.visible = saved_visible;
        self.in_function = false;
        self.loop_depth = saved_loop;
        MethodDef {
            name: method.name.clone(),
            params: method.params.iter().map(|param| param.ty.clone()).collect(),
            ret: method.ret.clone(),
            has_self: method.has_self,
            local_count,
            hir: self.take_hir(),
            body,
            span: method.span,
        }
    }

    fn resolve_struct_lit(
        &mut self,
        name: &str,
        name_span: Span,
        fields: &[jtminus_syntax::FieldInit],
        span: Span,
    ) -> ExprId {
        let Some(index) = self.struct_named(name) else {
            self.error(name_span, format!("unknown struct `{name}`"));
            return self.push_expr(ExprKind::Int(0), span);
        };
        let def_fields = self.structs[index as usize].fields.clone();
        let mut filled = vec![None; def_fields.len()];
        for field in fields {
            match def_fields.iter().position(|def| def.name == field.name) {
                Some(slot) if filled[slot].is_some() => {
                    self.error(field.span, format!("duplicate field `{}`", field.name));
                }
                Some(slot) => filled[slot] = Some(self.resolve_expr(field.value)),
                None => self.error(
                    field.span,
                    format!("unknown field `{}` on {name}", field.name),
                ),
            }
        }
        let mut ordered = Vec::with_capacity(def_fields.len());
        for (slot, expr) in filled.into_iter().enumerate() {
            match expr {
                Some(expr) => ordered.push(expr),
                None => {
                    self.error(
                        name_span,
                        format!("missing field `{}`", def_fields[slot].name),
                    );
                    ordered.push(self.push_expr(ExprKind::Int(0), name_span));
                }
            }
        }
        let id = self.push_expr(
            ExprKind::StructLit {
                index,
                fields: ordered,
            },
            span,
        );
        self.expr_form.insert(id.0, Form::Struct(index));
        id
    }

    fn resolve_field(
        &mut self,
        target: jtminus_syntax::ExprId,
        name: &str,
        name_span: Span,
        span: Span,
    ) -> ExprId {
        let target = self.resolve_expr(target);
        let Some(Form::Struct(index)) = self.expr_form.get(&target.0).cloned() else {
            if name == "first" || name == "second" {
                return self.push_expr(
                    ExprKind::PairField {
                        target,
                        second: name == "second",
                    },
                    span,
                );
            }
            self.error(name_span, format!("unknown field `{name}`"));
            return self.push_expr(ExprKind::Int(0), span);
        };
        if let Some(method) = self.method_named(index, name) {
            if let Some(def) = self.method_span(index, name) {
                self.uses.push(NameUse {
                    name: name.to_string(),
                    at: name_span,
                    def,
                });
            }
            return self.push_expr(
                ExprKind::MethodValue {
                    receiver: target,
                    struct_index: index,
                    method,
                },
                span,
            );
        }
        let Some(slot) = self.field_slot(index, name) else {
            let struct_name = self.structs[index as usize].name.clone();
            self.error(
                name_span,
                format!("unknown field `{name}` on {struct_name}"),
            );
            return self.push_expr(ExprKind::Int(0), span);
        };
        if let Some(def) = self.field_span(index, name) {
            self.uses.push(NameUse {
                name: name.to_string(),
                at: name_span,
                def,
            });
        }
        let id = self.push_expr(
            ExprKind::Field {
                target,
                index: slot,
            },
            span,
        );
        if let Some(form) = self.field_form(index, slot) {
            self.expr_form.insert(id.0, form);
        }
        id
    }

    fn resolve_method_call(
        &mut self,
        target: jtminus_syntax::ExprId,
        name: &str,
        name_span: Span,
        args: Vec<jtminus_syntax::ExprId>,
        span: Span,
    ) -> ExprId {
        let receiver = self.resolve_expr(target);
        let args: Vec<_> = args.into_iter().map(|arg| self.resolve_expr(arg)).collect();
        let Some(Form::Struct(index)) = self.expr_form.get(&receiver.0).cloned() else {
            return self.push_expr(
                ExprKind::PromiseCall {
                    receiver,
                    method: name.to_string(),
                    args,
                },
                span,
            );
        };
        if self.field_slot(index, name).is_some() && self.method_named(index, name).is_none() {
            self.error(name_span, format!("cannot call field `{name}`"));
            return self.push_expr(ExprKind::Int(0), span);
        }
        let Some(method) = self.method_named(index, name) else {
            return self.push_expr(
                ExprKind::PromiseCall {
                    receiver,
                    method: name.to_string(),
                    args,
                },
                span,
            );
        };
        let expected = self.method_param_count(index, method);
        if expected != args.len() {
            self.error(
                span,
                format!(
                    "method `{name}` expects {expected} arguments, found {}",
                    args.len()
                ),
            );
        }
        let id = self.push_expr(
            ExprKind::MethodCall {
                receiver,
                struct_index: index,
                method,
                args,
            },
            span,
        );
        if let Some(form) = self.method_ret_form(index, method) {
            self.expr_form.insert(id.0, form);
        }
        id
    }

    fn method_param_count(&self, index: u32, method: u32) -> usize {
        self.ast
            .structs
            .iter()
            .find(|decl| self.struct_named(&decl.name) == Some(index))
            .and_then(|decl| decl.methods.get(method as usize))
            .map(|method| method.params.len())
            .unwrap_or(0)
    }

    fn method_ret_form(&self, index: u32, method: u32) -> Option<Form> {
        let ret = self
            .ast
            .structs
            .iter()
            .find(|decl| self.struct_named(&decl.name) == Some(index))
            .and_then(|decl| decl.methods.get(method as usize))
            .and_then(|method| method.ret.as_ref());
        ret.and_then(|ty| self.form_of_type(ty))
    }

    fn resolve_construct(
        &mut self,
        enum_name: Option<&str>,
        variant: &str,
        args: &[jtminus_syntax::ExprId],
        span: Span,
    ) -> ExprId {
        let args: Vec<_> = args
            .iter()
            .copied()
            .map(|arg| self.resolve_expr(arg))
            .collect();
        let (adt, expected) = if let Some(name) = enum_name {
            let Some(index) = self.enum_named(name) else {
                self.error(span, format!("unknown enum `{name}`"));
                return self.push_expr(ExprKind::Int(0), span);
            };
            let Some(slot) = self.enums[index as usize]
                .variants
                .iter()
                .position(|item| item.name == variant)
            else {
                self.error(span, format!("unknown variant `{variant}` on {name}"));
                return self.push_expr(ExprKind::Int(0), span);
            };
            let expected = self.enums[index as usize].variants[slot].fields.len();
            (Adt::Enum(index), (slot as u32, expected))
        } else {
            match variant {
                "Some" => (Adt::Option, (0, 1)),
                "miss" => (Adt::Option, (1, 0)),
                "Ok" => (Adt::Result, (0, 1)),
                "Err" => (Adt::Result, (1, 1)),
                _ => {
                    self.error(span, format!("unknown constructor `{variant}`"));
                    return self.push_expr(ExprKind::Int(0), span);
                }
            }
        };
        if expected.1 != args.len() {
            self.error(
                span,
                format!(
                    "`{variant}` expects {} arguments, found {}",
                    expected.1,
                    args.len()
                ),
            );
        }
        self.push_expr(
            ExprKind::Construct {
                adt,
                variant: expected.0,
                args,
            },
            span,
        )
    }

    fn resolve_match(
        &mut self,
        scrutinee: jtminus_syntax::ExprId,
        arms: &[jtminus_syntax::MatchArm],
        span: Span,
    ) -> ExprId {
        let scrutinee = self.resolve_expr(scrutinee);
        let mut lowered = Vec::new();
        for arm in arms {
            self.push_scope();
            let pattern = self.resolve_pattern(&arm.pattern);
            let guard = arm.guard.map(|expr| self.resolve_expr(expr));
            let body = self.resolve_expr(arm.body);
            self.pop_scope();
            lowered.push(MatchArm {
                pattern,
                guard,
                body,
            });
        }
        let form = lowered
            .first()
            .and_then(|arm| self.expr_form.get(&arm.body.0).cloned());
        let id = self.push_expr(
            ExprKind::Match {
                scrutinee,
                arms: lowered,
            },
            span,
        );
        if let Some(form) = form {
            self.expr_form.insert(id.0, form);
        }
        id
    }

    fn resolve_pattern(&mut self, pattern: &jtminus_syntax::Pattern) -> Pattern {
        match pattern {
            jtminus_syntax::Pattern::Wild { .. } => Pattern::Wild,
            jtminus_syntax::Pattern::Bind { name, span } => {
                Pattern::Bind(self.bind_ephemeral(name, *span))
            }
            jtminus_syntax::Pattern::LitInt { value, .. } => Pattern::LitInt(*value),
            jtminus_syntax::Pattern::LitFloat { bits, .. } => Pattern::LitFloat(*bits),
            jtminus_syntax::Pattern::LitBool { value, .. } => Pattern::LitBool(*value),
            jtminus_syntax::Pattern::LitStr { value, .. } => Pattern::LitStr(value.clone()),
            jtminus_syntax::Pattern::Variant {
                enum_name,
                variant,
                fields,
                span,
            } => {
                let (adt, index, expected) = self.variant_ref(enum_name.as_deref(), variant, *span);
                if expected != fields.len() {
                    self.error(
                        *span,
                        format!(
                            "`{variant}` expects {expected} arguments, found {}",
                            fields.len()
                        ),
                    );
                }
                Pattern::Variant {
                    adt,
                    variant: index,
                    fields: fields
                        .iter()
                        .map(|field| self.resolve_pattern(field))
                        .collect(),
                }
            }
            jtminus_syntax::Pattern::Struct { name, fields, span } => {
                let Some(index) = self.struct_named(name) else {
                    self.error(*span, format!("unknown struct `{name}`"));
                    return Pattern::Wild;
                };
                let mut lowered = Vec::new();
                for field in fields {
                    let Some(slot) = self.field_slot(index, &field.name) else {
                        self.error(
                            field.name_span,
                            format!("unknown field `{}` on {name}", field.name),
                        );
                        continue;
                    };
                    let pattern = match &field.pattern {
                        Some(inner) => self.resolve_pattern(inner),
                        None => Pattern::Bind(self.bind_ephemeral(&field.name, field.name_span)),
                    };
                    lowered.push((slot, pattern));
                }
                let def_len = self.structs[index as usize].fields.len();
                if lowered.len() != def_len {
                    self.error(*span, format!("missing field in pattern `{name}`"));
                }
                Pattern::Struct {
                    index,
                    fields: lowered,
                }
            }
        }
    }

    fn variant_ref(
        &mut self,
        enum_name: Option<&str>,
        variant: &str,
        span: Span,
    ) -> (Adt, u32, usize) {
        if let Some(name) = enum_name {
            let Some(index) = self.enum_named(name) else {
                self.error(span, format!("unknown enum `{name}`"));
                return (Adt::Enum(0), 0, 0);
            };
            let Some(slot) = self.enums[index as usize]
                .variants
                .iter()
                .position(|item| item.name == variant)
            else {
                self.error(span, format!("unknown variant `{variant}` on {name}"));
                return (Adt::Enum(index), 0, 0);
            };
            let arity = self.enums[index as usize].variants[slot].fields.len();
            return (Adt::Enum(index), slot as u32, arity);
        }
        match variant {
            "Some" => (Adt::Option, 0, 1),
            "miss" => (Adt::Option, 1, 0),
            "Ok" => (Adt::Result, 0, 1),
            "Err" => (Adt::Result, 1, 1),
            _ => {
                self.error(span, format!("unknown constructor `{variant}`"));
                (Adt::Option, 0, 0)
            }
        }
    }

    fn field_on_lvalue(&mut self, target: &LValue, name: &str, span: Span) -> u32 {
        let Some(Form::Struct(index)) = self.lvalue_form(target) else {
            self.error(span, format!("unknown field `{name}`"));
            return 0;
        };
        self.field_slot(index, name).unwrap_or_else(|| {
            let struct_name = self.structs[index as usize].name.clone();
            self.error(span, format!("unknown field `{name}` on {struct_name}"));
            0
        })
    }

    fn lvalue_form(&self, target: &LValue) -> Option<Form> {
        match target {
            LValue::Place(place) => self.place_form.get(&place_key(*place)).cloned(),
            LValue::Index { target, .. } => match self.lvalue_form(target) {
                Some(Form::Array(inner)) => Some(*inner),
                _ => None,
            },
            LValue::Field { target, index } => match self.lvalue_form(target) {
                Some(Form::Struct(struct_index)) => self.field_form(struct_index, *index),
                _ => None,
            },
        }
    }

    fn note_place(&mut self, place: Place, form: Form) {
        self.place_form.insert(place_key(place), form);
    }

    fn note_annotated(&mut self, place: Place, ty: Option<&jtminus_syntax::TypeExpr>) {
        if let Some(form) = ty.and_then(|ty| self.form_of_type(ty)) {
            self.note_place(place, form);
        }
    }

    fn form_of_type(&self, ty: &jtminus_syntax::TypeExpr) -> Option<Form> {
        match ty {
            jtminus_syntax::TypeExpr::Named(name) => self.struct_named(name).map(Form::Struct),
            jtminus_syntax::TypeExpr::Array(inner) => self
                .form_of_type(inner)
                .map(|form| Form::Array(Box::new(form))),
            _ => None,
        }
    }

    fn struct_named(&self, name: &str) -> Option<u32> {
        self.structs
            .iter()
            .position(|def| def.name == name)
            .map(|index| index as u32)
    }

    fn enum_named(&self, name: &str) -> Option<u32> {
        self.enums
            .iter()
            .position(|def| def.name == name)
            .map(|index| index as u32)
    }

    fn field_slot(&self, index: u32, name: &str) -> Option<u32> {
        self.structs
            .get(index as usize)?
            .fields
            .iter()
            .position(|field| field.name == name)
            .map(|slot| slot as u32)
    }

    fn method_named(&self, index: u32, name: &str) -> Option<u32> {
        let decl = self
            .ast
            .structs
            .iter()
            .find(|decl| self.struct_named(&decl.name) == Some(index));
        // Methods are stored on the definition after resolution. Before that,
        // the AST still lists them, and afterwards the definition does too.
        if let Some(slot) = self
            .structs
            .get(index as usize)
            .and_then(|def| def.methods.iter().position(|method| method.name == name))
        {
            return Some(slot as u32);
        }
        decl.and_then(|decl| {
            decl.methods
                .iter()
                .position(|method| method.name == name)
                .map(|slot| slot as u32)
        })
    }

    fn field_form(&self, index: u32, slot: u32) -> Option<Form> {
        let ty = &self
            .structs
            .get(index as usize)?
            .fields
            .get(slot as usize)?
            .ty;
        self.form_of_type(ty)
    }

    fn function_form(&self, index: u32) -> Option<Form> {
        let local = index.checked_sub(self.function_base)? as usize;
        let ret = self.ast.functions.get(local)?.ret.as_ref()?;
        self.form_of_type(ret)
    }

    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
        self.def_spans.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
        self.def_spans.pop();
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

    fn prepare_promises(&mut self) {
        let promises = self.ast.promises.clone();
        for decl in promises {
            if self.promises.iter().any(|known| known.name == decl.name)
                || self.scopes[0].contains_key(&decl.name)
            {
                self.error(decl.name_span, format!("duplicate binding `{}`", decl.name));
                continue;
            }
            self.promises.push(PromiseDef {
                name: decl.name,
                type_params: decl.type_params,
                methods: decl
                    .methods
                    .iter()
                    .map(|method| PromiseMethod {
                        name: method.name.clone(),
                        params: method.params.iter().map(|param| param.ty.clone()).collect(),
                        ret: method.ret.clone(),
                    })
                    .collect(),
                span: decl.span,
            });
        }
        let fulfills = self.ast.fulfills.clone();
        for decl in fulfills {
            self.fulfills.push(FulfillDef {
                promise: decl.promise,
                type_args: decl.type_args,
                type_name: decl.type_name,
                methods: Vec::new(),
                span: decl.span,
            });
        }
    }

    /// Compiles each fulfill task into a function. The witness stores that index.
    fn resolve_fulfill_functions(&mut self) -> Vec<ResolvedFunction> {
        let decls = self.ast.fulfills.clone();
        let base = self.fulfills.len() - decls.len();
        let user_count = self.ast.functions.len() as u32;
        let mut functions = Vec::new();
        for (offset, decl) in decls.iter().enumerate() {
            let Some(struct_index) = self.struct_named(&decl.type_name) else {
                self.error(decl.type_span, format!("unknown form `{}`", decl.type_name));
                continue;
            };
            let Some(promise) = self
                .promises
                .iter()
                .find(|known| known.name == decl.promise)
                .cloned()
            else {
                self.error(
                    decl.promise_span,
                    format!("unknown promise `{}`", decl.promise),
                );
                continue;
            };
            if promise.type_params.len() != decl.type_args.len() {
                self.error(
                    decl.promise_span,
                    format!(
                        "`{}` expects {} type arguments, found {}",
                        decl.promise,
                        promise.type_params.len(),
                        decl.type_args.len()
                    ),
                );
            }
            let mut methods = Vec::new();
            for method in &decl.methods {
                if promise
                    .methods
                    .iter()
                    .all(|signature| signature.name != method.name)
                {
                    self.error(
                        method.name_span,
                        format!("`{}` has no task `{}`", decl.promise, method.name),
                    );
                }
                let def = self.resolve_method(struct_index, method);
                let func_index = self.function_base + user_count + functions.len() as u32;
                let form = decl.type_name.clone();
                let ret = def.ret.as_ref().map(|ty| rename_self(ty, &form));
                let params = def
                    .params
                    .iter()
                    .map(|ty| ty.as_ref().map(|ty| rename_self(ty, &form)))
                    .collect::<Vec<_>>();
                let mut param_tys = vec![Some(TypeExpr::Named(form.clone()))];
                param_tys.extend(params.iter().cloned());
                functions.push(ResolvedFunction {
                    name: format!("{form}::{}", method.name),
                    arity: if def.has_self {
                        1 + def.params.len() as u32
                    } else {
                        def.params.len() as u32
                    },
                    type_params: Vec::new(),
                    bounds: Vec::new(),
                    param_tys,
                    ret_ty: ret.clone(),
                    local_count: def.local_count,
                    hir: def.hir,
                    body: def.body,
                    span: def.span,
                });
                methods.push(FulfillMethod {
                    name: method.name.clone(),
                    params,
                    ret,
                    func: func_index,
                });
            }
            for signature in &promise.methods {
                if methods.iter().all(|method| method.name != signature.name) {
                    self.error(
                        decl.span,
                        format!(
                            "`{}` does not fulfill `{}`: missing `{}`",
                            decl.type_name, decl.promise, signature.name
                        ),
                    );
                }
            }
            if let Some(slot) = self.fulfills.get_mut(base + offset) {
                slot.methods = methods;
            }
        }
        functions
    }

    /// Element form of a `Next` cursor, so `each item in count` can read fields.
    fn next_item_form(&self, iter: ExprId) -> Option<Form> {
        let Form::Struct(index) = self.expr_form.get(&iter.0)?.clone() else {
            return None;
        };
        let type_name = &self.structs.get(index as usize)?.name;
        let fulfill = self
            .fulfills
            .iter()
            .find(|fulfill| fulfill.type_name == *type_name && fulfill.promise == "Next")?;
        let arg = fulfill.type_args.first()?;
        self.form_of_type(arg)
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

/// `Self` in a fulfill signature means the form being fulfilled.
fn rename_self(ty: &TypeExpr, name: &str) -> TypeExpr {
    match ty {
        TypeExpr::Named(found) if found == "Self" => TypeExpr::Named(name.to_string()),
        TypeExpr::Named(_) => ty.clone(),
        TypeExpr::App { name: app, args } => TypeExpr::App {
            name: app.clone(),
            args: args.iter().map(|arg| rename_self(arg, name)).collect(),
        },
        TypeExpr::Array(inner) => TypeExpr::Array(Box::new(rename_self(inner, name))),
        TypeExpr::Fun { params, ret } => TypeExpr::Fun {
            params: params
                .iter()
                .map(|param| rename_self(param, name))
                .collect(),
            ret: Box::new(rename_self(ret, name)),
        },
    }
}

fn place_key(place: Place) -> (bool, u32) {
    match place {
        Place::Local(slot) => (true, slot),
        Place::Global(slot) => (false, slot),
    }
}

fn common_form(exprs: &[ExprId], forms: &HashMap<u32, Form>) -> Option<Form> {
    let mut found = None;
    for expr in exprs {
        let form = forms.get(&expr.0)?.clone();
        match &found {
            None => found = Some(form),
            Some(previous) if forms_match(previous, &form) => {}
            Some(_) => return None,
        }
    }
    found
}

fn forms_match(left: &Form, right: &Form) -> bool {
    match (left, right) {
        (Form::Struct(a), Form::Struct(b)) => a == b,
        (Form::Array(a), Form::Array(b)) => forms_match(a, b),
        _ => false,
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
        let diagnostics = resolve_source("show nope.").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["undefined variable `nope`"]);
        assert!(diagnostics[0].span.start < diagnostics[0].span.end);
    }

    #[test]
    fn reports_a_duplicate_binding_in_the_same_scope() {
        let diagnostics = resolve_source(
            r#"hold x = 1.
hold x = 2."#,
        )
        .unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["duplicate binding `x`"]);
    }

    #[test]
    fn allows_shadowing_and_sees_the_outer_name_in_an_initializer() {
        resolve_source(
            r#"hold x = 1.
do.
  hold x = x + 1.
.do"#,
        )
        .unwrap();
        let diagnostics = resolve_source("hold x = x.").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["undefined variable `x`"]);
    }

    #[test]
    fn rejects_duplicate_parameters_and_a_return_outside_a_function() {
        let diagnostics = resolve_source(
            r#"task f (a, a).
  a
.f"#,
        )
        .unwrap_err();
        assert!(messages(&diagnostics).contains(&"duplicate binding `a`"));
        let diagnostics = resolve_source("yield 1.").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["yield outside of a task"]);
    }

    #[test]
    fn type_checker_can_see_symbols_without_resolving_again() {
        let chunk = resolve_source(
            r#"task id (n).
  n
.id
hold x = id(1)."#,
        )
        .unwrap();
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
        let messages = type_messages("1 + yes");
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        assert!(messages
            .iter()
            .any(|message| message.contains("cannot add whole and flag")));
    }

    #[test]
    fn annotation_mismatch_on_let() {
        let chunk = resolve_source("hold x: flag = 1.").unwrap();
        let diagnostics = typecheck(&chunk).unwrap_err();
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("type error")));
        assert!(diagnostics[0].span.start < diagnostics[0].span.end);
    }

    #[test]
    fn break_and_continue_need_a_loop() {
        let diagnostics = resolve_source("leave.").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["leave outside of a loop"]);
        let diagnostics = resolve_source("skip.").unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["skip outside of a loop"]);
        resolve_source(
            r#"repeat while yes.
  leave.
  skip.
.repeat"#,
        )
        .unwrap();
        resolve_source(
            r#"each i in list[1].
  leave.
  skip.
.each"#,
        )
        .unwrap();
        resolve_source(
            r#"repeat while yes.
  do.
    leave.
  .do
.repeat"#,
        )
        .unwrap();
        let diagnostics = resolve_source(
            r#"task f ().
  leave.
.f"#,
        )
        .unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["leave outside of a loop"]);
        resolve_source(
            r#"task f ().
  repeat while yes.
    leave.
  .repeat
.f"#,
        )
        .unwrap();
        let diagnostics = resolve_source(
            r#"each i in do.
  leave.
  list[1]
.do.

.each"#,
        )
        .unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["leave outside of a loop"]);
        resolve_source(
            r#"repeat while yes.
  each i in do.
  leave.
  list[1]
.do.

  .each
.repeat"#,
        )
        .unwrap();
    }

    #[test]
    fn infers_inc_as_int() {
        let chunk = resolve_source(
            r#"task inc (n).
  n + 1
.inc"#,
        )
        .unwrap();
        typecheck(&chunk).unwrap();
        let mut checker = StaticChecker;
        checker
            .check(
                &resolve_source(
                    r#"task inc (n).
  n + 1
.inc
inc(1) + 2"#,
                )
                .unwrap(),
            )
            .unwrap();
        let messages = type_messages(
            r#"task inc (n).
  n + 1
.inc
inc(yes)"#,
        );
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        let messages = type_messages(
            r#"task inc (n).
  n + 1
.inc
inc(1.0)"#,
        );
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
    }

    #[test]
    fn for_binding_is_scoped_and_reuses_one_slot() {
        let diagnostics = resolve_source(
            r#"each i in list[1].

.each
i"#,
        )
        .unwrap_err();
        assert_eq!(messages(&diagnostics), vec!["undefined variable `i`"]);
        typecheck(
            &resolve_source(
                r#"hold i = 1.
each i in list[i].
  i + 1.
.each"#,
            )
            .unwrap(),
        )
        .unwrap();
        let messages = type_messages(
            r#"hold i = 1.
each i in i.

.each"#,
        );
        assert!(messages
            .iter()
            .any(|message| message.contains("cannot iterate whole")));
        let chunk = resolve_source(
            r#"task f (xs: list of whole).
  each i in xs.
    i.
  .each
  each i in xs.
    i.
  .each
.f"#,
        )
        .unwrap();
        assert_eq!(chunk.functions[0].local_count, 3);
        assert!(chunk.new_bindings.iter().all(|(name, _)| name != "i"));
    }

    #[test]
    fn stores_parameter_and_return_types() {
        let chunk = resolve_source(
            r#"task f (n: whole) flag.
  n == 1
.f"#,
        )
        .unwrap();
        assert_eq!(
            chunk.functions[0].param_tys,
            vec![Some(jtminus_syntax::TypeExpr::Named("int".to_string()))]
        );
        assert_eq!(
            chunk.functions[0].ret_ty,
            Some(jtminus_syntax::TypeExpr::Named("bool".to_string()))
        );
        let plain = resolve_source(
            r#"task id (n).
  n
.id"#,
        )
        .unwrap();
        assert_eq!(plain.functions[0].param_tys, vec![None]);
        assert!(plain.functions[0].ret_ty.is_none());
    }

    #[test]
    fn lowers_index_assignment() {
        let chunk = resolve_source(
            r#"hold a = list[1].
redo a[0] = 2."#,
        )
        .unwrap();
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
        let messages = type_messages(
            r#"hold a = list[1].
redo a[0] = yes."#,
        );
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        let messages = type_messages(
            r#"hold s = "ab".
redo s[0] = "x"."#,
        );
        assert!(messages
            .iter()
            .any(|message| message.contains("cannot assign to index of text")));
    }

    #[test]
    fn checks_arrays_slices_ranges_and_templates() {
        typecheck(&resolve_source("hold x: list of whole = list[].").unwrap()).unwrap();
        let messages = type_messages("hold x = list[].");
        assert!(messages
            .iter()
            .any(|message| message == "cannot infer element type"));
        let messages = type_messages("list[1, yes]");
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        typecheck(
            &resolve_source(
                r#"hold a = list[1, 2, 3].
a[1..2][0] + a[0]"#,
            )
            .unwrap(),
        )
        .unwrap();
        typecheck(
            &resolve_source(
                r#"hold s = "hi".
s[0] + s[1..]"#,
            )
            .unwrap(),
        )
        .unwrap();
        typecheck(
            &resolve_source(
                r#"each i in 0..10.
  i + 1.
.each"#,
            )
            .unwrap(),
        )
        .unwrap();
        let messages = type_messages(
            r#"each x in yes.

.each"#,
        );
        assert!(messages
            .iter()
            .any(|message| message.contains("type error: cannot iterate flag")));
        typecheck(
            &resolve_source(
                r#"each c in "ab".
  c + "!".
.each"#,
            )
            .unwrap(),
        )
        .unwrap();
        typecheck(&resolve_source("\"a{1 + 2}b\"").unwrap()).unwrap();
        let messages = type_messages("\"a{list[]}b\"");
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
        typecheck(&resolve_source("hold x: real = 1.5 + 2.").unwrap()).unwrap();
        let messages = type_messages("hold x: real = 1.");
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
            .any(|message| message.contains("cannot compare whole and real")));
        let messages = type_messages(
            r#"task f (n).
  n + 1.0
.f
f(1) + f(1.0)"#,
        );
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        typecheck(
            &resolve_source(
                r#"task f (n).
  n + 1.0
.f
f(1)"#,
            )
            .unwrap(),
        )
        .unwrap();
        typecheck(
            &resolve_source(
                r#"task f (n).
  n + 1.0
.f
f(1.0)"#,
            )
            .unwrap(),
        )
        .unwrap();
        let messages = type_messages(
            r#"task f (n).
  n + 1.0
.f
f(yes)"#,
        );
        assert!(messages
            .iter()
            .any(|message| message.contains("type error")));
        typecheck(
            &resolve_source(
                r#"task id (x).
  x
.id
id(1) + 2"#,
            )
            .unwrap(),
        )
        .unwrap();
        typecheck(
            &resolve_source(
                r#"task early ().
  yield 7.
  1
.early
early()"#,
            )
            .unwrap(),
        )
        .unwrap();
        typecheck(
            &resolve_source(
                r#"task f ().
  yield 1.
.f
f() + 2"#,
            )
            .unwrap(),
        )
        .unwrap();
        typecheck(
            &resolve_source(
                r#"task f (c).
  ask c.
    yield 1.
  else.
    2
  .ask
.f
f(yes)"#,
            )
            .unwrap(),
        )
        .unwrap();
        assert!(type_messages(
            r#"task f () whole.

.f"#
        )
        .iter()
        .any(|message| message.contains("type error")));
        let messages = type_messages(
            r#"task id (x).
  x
.id
id(list[])"#,
        );
        assert!(messages
            .iter()
            .any(|message| message == "cannot infer element type"));
    }

    #[test]
    fn match_must_be_exhaustive_and_try_needs_result() {
        let messages = type_messages(
            r#"task f (v: maybe of whole) whole.
  pick v.
    case got of n.
      n.
  .pick
.f
f(got of 1)"#,
        );
        assert!(messages
            .iter()
            .any(|message| message.contains("missing variant miss")));
        let messages = type_messages(
            r#"task f (n: whole) whole.
  n or back
.f"#,
        );
        assert!(messages
            .iter()
            .any(|message| message.contains("cannot use `or back`")));
        typecheck(
            &resolve_source(
                r#"task f (v: outcome of whole, text) outcome of whole, text.
  hold n = v or back.
  done of n
.f"#,
            )
            .unwrap(),
        )
        .unwrap();
    }
}

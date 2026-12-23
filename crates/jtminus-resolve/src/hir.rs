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

/// Something assignment can update: a binding, an index, or a field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LValue {
    Place(Place),
    Index { target: Box<LValue>, index: ExprId },
    Field { target: Box<LValue>, index: u32 },
}

/// Which algebraic type a constructor or pattern refers to.
///
/// `Option` variants are `Some` = 0 and `None` = 1.
/// `Result` variants are `Ok` = 0 and `Err` = 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adt {
    Struct(u32),
    Enum(u32),
    Option,
    Result,
}

/// A function provided by the language rather than by user code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Print,
    Len,
    Abs,
    Floor,
    Ceil,
    Round,
    Sqrt,
    Pow,
    Sin,
    Cos,
    Log,
    Exp,
    Pi,
    E,
    Min,
    Max,
    Push,
    Str,
    Int,
    Assert,
    Read,
    Write,
    Lines,
    Split,
    Join,
    Contains,
    Trim,
    MapNew,
    Insert,
    Get,
    Keys,
    Replace,
    Starts,
    Ends,
    Find,
    Repeat,
    Pad,
    PadLeft,
    Lower,
    Upper,
    Pop,
    ListInsert,
    Remove,
    Reverse,
    Sort,
    SortBy,
    IndexOf,
    Has,
    Unique,
    Flatten,
    Enqueue,
    Dequeue,
    PushFront,
    PopFront,
    HeapPush,
    HeapPop,
    Drop,
    HasKey,
    Values,
    Entries,
    Merge,
    Include,
    Exclude,
    Union,
    Intersect,
    Differ,
    Members,
    Gcd,
    Clamp,
    Seed,
    Random,
    RandomWhole,
    Now,
    Sleep,
    Stamp,
    StampIn,
    ParseStamp,
    Exists,
    Delete,
    Rename,
    Copy,
    ListDir,
    MakeDir,
    Meta,
    Append,
    ReadBytes,
    WriteBytes,
    ReadChunk,
    TempFile,
    TempDir,
    JoinPath,
    Parent,
    FileName,
    Extension,
    Absolute,
    NormalizePath,
    Args,
    Input,
    Shout,
    Env,
    Run,
    Halt,
    LogMsg,
    AssertEq,
    Matches,
    Capture,
    Csv,
    ToCsv,
    BytesOf,
    Utf8,
    Hex,
    Unhex,
    Base64,
    Unbase64,
    Sha256,
    Gzip,
    Gunzip,
    ToJson,
    JsonGet,
    TcpListen,
    TcpAccept,
    TcpConnect,
    TcpSend,
    TcpRecv,
    TcpClose,
    HttpGet,
    HttpPost,
    HttpServe,
    HttpNext,
    HttpPath,
    HttpMethod,
    HttpBody,
    HttpReply,
    HttpOpen,
    HttpChunk,
    SseNext,
    TlsConnect,
    TlsSend,
    TlsRecv,
    TlsClose,
    WsConnect,
    WsSend,
    WsRecv,
    WsClose,
    WsAccept,
    DbOpen,
    DbExec,
    DbQuery,
    DbClose,
    PgOpen,
    PgExec,
    PgQuery,
    PgClose,
    ModelReply,
    ModelStream,
    Hmac,
    RandomBytes,
    SecretHash,
    SecretOk,
    ConfigRead,
    JobPush,
    JobPop,
    ScreenClear,
    ScreenAt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callee {
    Function(u32),
    Builtin(Builtin),
    /// Call a value, usually a closure.
    Value(ExprId),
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
    /// Fields are in declaration order.
    StructLit {
        index: u32,
        fields: Vec<ExprId>,
    },
    Field {
        target: ExprId,
        index: u32,
    },
    Construct {
        adt: Adt,
        variant: u32,
        args: Vec<ExprId>,
    },
    MethodCall {
        receiver: ExprId,
        struct_index: u32,
        method: u32,
        args: Vec<ExprId>,
    },
    Match {
        scrutinee: ExprId,
        arms: Vec<MatchArm>,
    },
    Try(ExprId),
    /// A named function used as a value.
    Function(u32),
    /// A method with the receiver already evaluated. Calling it passes that receiver.
    MethodValue {
        receiver: ExprId,
        struct_index: u32,
        method: u32,
    },
    /// Pairs in source order.
    MapLit(Vec<(ExprId, ExprId)>),
    Closure {
        type_params: Vec<String>,
        params: Vec<Option<TypeExpr>>,
        ret: Option<TypeExpr>,
        body: ExprId,
        /// Outer places copied into the closure, in local-slot order.
        captures: Vec<Place>,
        local_count: u32,
        bounds: Vec<Vec<String>>,
    },
    /// A call through a promise, resolved from the value's form at runtime.
    PromiseCall {
        receiver: ExprId,
        method: String,
        args: Vec<ExprId>,
    },
    Pair(ExprId, ExprId),
    PairField {
        target: ExprId,
        second: bool,
    },
    /// Members in source order. Duplicates are dropped when the value is built.
    SetLit(Vec<ExprId>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<ExprId>,
    pub body: ExprId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pattern {
    Wild,
    Bind(Place),
    LitInt(i64),
    LitFloat(u64),
    LitBool(bool),
    LitStr(String),
    Variant {
        adt: Adt,
        variant: u32,
        fields: Vec<Pattern>,
    },
    Struct {
        index: u32,
        fields: Vec<(u32, Pattern)>,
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
    /// `fail expr` — return `stuck of expr` from the current task.
    Fail {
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

/// A name the language server can offer or jump to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameAt {
    pub name: String,
    pub def: Span,
    /// Byte range where the name is visible. The whole file is `0..u32::MAX`.
    pub visible: Span,
}

/// One use of a name, pointing at the definition in this file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameUse {
    pub name: String,
    pub at: Span,
    pub def: Span,
}

/// Signature of a function loaded by an earlier chunk, so calls can be checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternFunction {
    pub index: u32,
    pub type_params: Vec<String>,
    pub param_tys: Vec<Option<jtminus_syntax::TypeExpr>>,
    pub ret_ty: Option<jtminus_syntax::TypeExpr>,
    pub bounds: Vec<Vec<String>>,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Global(u32),
    Local(u32),
    Function { index: u32, arity: u32 },
    Builtin { which: Builtin, arity: u32 },
    Struct(u32),
    Enum(u32),
}

/// A name that already exists before this chunk is resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extern {
    Global(u32),
    Function { index: u32, arity: u32 },
    Builtin { which: Builtin, arity: u32 },
    Struct(u32),
    Enum(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldDef {
    pub name: String,
    pub ty: jtminus_syntax::TypeExpr,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodDef {
    pub name: String,
    /// Parameter types, not including the receiver.
    pub params: Vec<Option<jtminus_syntax::TypeExpr>>,
    pub ret: Option<jtminus_syntax::TypeExpr>,
    pub has_self: bool,
    pub local_count: u32,
    pub hir: Hir,
    pub body: ExprId,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructDef {
    pub name: String,
    pub type_params: Vec<String>,
    pub fields: Vec<FieldDef>,
    pub methods: Vec<MethodDef>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariantDef {
    pub name: String,
    pub fields: Vec<jtminus_syntax::TypeExpr>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumDef {
    pub name: String,
    pub type_params: Vec<String>,
    pub variants: Vec<VariantDef>,
    pub span: Span,
}

/// One task signature inside a promise. Parameters do not include `self`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromiseMethod {
    pub name: String,
    pub params: Vec<Option<TypeExpr>>,
    pub ret: Option<TypeExpr>,
}

/// `promise Show.` Methods are signatures only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromiseDef {
    pub name: String,
    pub type_params: Vec<String>,
    pub methods: Vec<PromiseMethod>,
    pub span: Span,
}

/// One task a form supplies for a promise. `func` is a session function index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FulfillMethod {
    pub name: String,
    pub params: Vec<Option<TypeExpr>>,
    pub ret: Option<TypeExpr>,
    pub func: u32,
}

/// `fulfill Show for Point.` The form's tasks live in the function table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FulfillDef {
    pub promise: String,
    pub type_args: Vec<TypeExpr>,
    pub type_name: String,
    pub methods: Vec<FulfillMethod>,
    pub span: Span,
}

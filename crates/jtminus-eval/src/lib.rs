//! Tree-walk interpreter for JT-.
//!
//! A [`Session`] keeps globals and functions between chunks, which is what
//! the REPL needs. Each chunk is parsed, name-resolved, type-checked, and
//! then executed on the bytecode VM. A failed chunk does not keep the bindings
//! it introduced.

#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use jtminus_resolve::{
    builtin_seed, resolve, Builtin, EnumDef, ExprId, Extern, ExternFunction, FulfillDef, Hir,
    ResolveSeed, ResolvedChunk, ResolvedFunction, StructDef,
};
use jtminus_syntax::{parse, render, Diagnostic, Span};

mod apps;
mod bytecode;
mod interpret;
mod shared;
mod stdlib;

pub(crate) use shared::{Blob, Fields, Items, List, Members, Table, Text};

pub use bytecode::Bytecode;
pub use interpret::{Backend, Output, TreeWalk};
pub use jtminus_resolve::{index_names, NameAt, NameUse};

fn exported_bindings(ast: &jtminus_syntax::Ast, chunk: &ResolvedChunk) -> HashMap<String, Extern> {
    let mut marked = HashSet::new();
    let mut any = false;
    for function in ast.functions.iter().filter(|function| function.shared) {
        any = true;
        marked.insert(function.name.clone());
    }
    for form in ast.structs.iter().filter(|form| form.shared) {
        any = true;
        marked.insert(form.name.clone());
    }
    for choice in ast.enums.iter().filter(|choice| choice.shared) {
        any = true;
        marked.insert(choice.name.clone());
    }
    chunk
        .new_bindings
        .iter()
        .filter(|(name, _)| !any || marked.contains(name))
        .map(|(name, binding)| (name.clone(), *binding))
        .collect()
}

fn import_candidate(dir: &Path, import_path: &str) -> PathBuf {
    let direct = dir.join(import_path);
    if direct.is_file() {
        return direct;
    }
    let path = Path::new(import_path);
    if path.extension().is_none() {
        let with_ext = dir.join(format!("{import_path}.jtm"));
        if with_ext.is_file() {
            return with_ext;
        }
        let module = dir.join(import_path).join("mod.jtm");
        if module.is_file() {
            return module;
        }
    }
    if let Some(package) = package_main(dir, import_path) {
        return package;
    }
    direct
}

/// A dependency named in the nearest `jt.pkg`, walking up from `dir`.
fn package_main(dir: &Path, name: &str) -> Option<PathBuf> {
    if name.contains('/') || name.contains('\\') || name.ends_with(".jtm") {
        return None;
    }
    let mut cursor = dir.to_path_buf();
    loop {
        let manifest = cursor.join("jt.pkg");
        if manifest.is_file() {
            let text = std::fs::read_to_string(&manifest).ok()?;
            for line in text.lines() {
                let line = line.trim();
                let Some(rest) = line.strip_prefix("depend ") else {
                    continue;
                };
                let mut parts = rest.split_whitespace();
                let Some(alias) = parts.next() else {
                    continue;
                };
                let Some(path) = parts.next() else {
                    continue;
                };
                if alias != name {
                    continue;
                }
                let root = cursor.join(path);
                let main = package_entry(&root);
                if main.is_file() {
                    return Some(main);
                }
            }
            return None;
        }
        if !cursor.pop() {
            return None;
        }
    }
}

fn package_entry(root: &Path) -> PathBuf {
    let manifest = root.join("jt.pkg");
    if let Ok(text) = std::fs::read_to_string(manifest) {
        for line in text.lines() {
            if let Some(main) = line.trim().strip_prefix("main ") {
                return root.join(main.trim());
            }
        }
    }
    root.join("main.jtm")
}

/// A runtime value.
///
/// Floats are stored as IEEE-754 bit patterns so this type can stay [`Eq`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Int(i64),
    /// Bits of an `f64`.
    Float(u64),
    Bool(bool),
    Str(Text),
    Array(List),
    Range {
        start: i64,
        end: i64,
    },
    Struct {
        name: String,
        fields: Fields,
    },
    Enum {
        name: String,
        variant: String,
        fields: Items,
    },
    /// Index into the session's closure table.
    Closure(u32),
    /// Index into the session's function table.
    Function(u32),
    /// A method with its receiver already supplied.
    BoundMethod {
        struct_index: u32,
        method: u32,
        receiver: Box<Value>,
    },
    /// Key-value pairs in insertion order. An existing key keeps its place.
    Map(Table),
    Pair(Box<Value>, Box<Value>),
    /// Raw bytes. Display is `bytes` followed by lowercase hex.
    Bytes(Blob),
    /// Members in display order. Duplicates are dropped.
    Set(Members),
    Unit,
}

impl Value {
    pub(crate) fn type_name(&self) -> &'static str {
        match self {
            Value::Int(_) => "whole",
            Value::Float(_) => "real",
            Value::Bool(_) => "flag",
            Value::Str(_) => "text",
            Value::Array(_) => "list",
            Value::Range { .. } => "range",
            Value::Struct { .. } => "form",
            Value::Enum { .. } => "choice",
            Value::Closure(_) | Value::Function(_) | Value::BoundMethod { .. } => "task",
            Value::Map(_) => "table",
            Value::Pair(_, _) => "pair",
            Value::Bytes(_) => "bytes",
            Value::Set(_) => "set",
            Value::Unit => "none",
        }
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Int(value) => write!(formatter, "{value}"),
            Value::Float(bits) => write!(formatter, "{}", f64::from_bits(*bits)),
            Value::Bool(value) => write!(formatter, "{}", if *value { "yes" } else { "no" }),
            Value::Str(value) => write!(formatter, "{value}"),
            Value::Array(items) => {
                write!(formatter, "list[")?;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        write!(formatter, ", ")?;
                    }
                    write!(formatter, "{item}")?;
                }
                write!(formatter, "]")
            }
            Value::Range { start, end } => write!(formatter, "{start}..{end}"),
            Value::Struct { name, fields } => {
                write!(formatter, "{name} with")?;
                for (index, (field, value)) in fields.iter().enumerate() {
                    if index > 0 {
                        write!(formatter, ",")?;
                    }
                    write!(formatter, " {field}: {value}")?;
                }
                Ok(())
            }
            Value::Enum {
                name,
                variant,
                fields,
            } => {
                let shown = match variant.as_str() {
                    "Some" => "got",
                    "miss" => "miss",
                    "Ok" => "done",
                    "Err" => "stuck",
                    other => other,
                };
                let head = if name == "Option" || name == "Result" {
                    shown.to_string()
                } else {
                    format!("{name}'s {shown}")
                };
                if fields.is_empty() {
                    write!(formatter, "{head}")
                } else {
                    write!(formatter, "{head} of ")?;
                    for (index, field) in fields.iter().enumerate() {
                        if index > 0 {
                            write!(formatter, ", ")?;
                        }
                        write!(formatter, "{field}")?;
                    }
                    Ok(())
                }
            }
            Value::Pair(left, right) => write!(formatter, "pair[{left}, {right}]"),
            Value::Bytes(bytes) => {
                write!(formatter, "bytes")?;
                for byte in bytes {
                    write!(formatter, "{byte:02x}")?;
                }
                Ok(())
            }
            Value::Set(items) => {
                write!(formatter, "set[")?;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        write!(formatter, ", ")?;
                    }
                    write!(formatter, "{item}")?;
                }
                write!(formatter, "]")
            }
            Value::Closure(_) | Value::Function(_) | Value::BoundMethod { .. } => {
                write!(formatter, "task")
            }
            Value::Map(pairs) => {
                write!(formatter, "table[")?;
                for (index, (key, value)) in pairs.iter().enumerate() {
                    if index > 0 {
                        write!(formatter, ", ")?;
                    }
                    write!(formatter, "{key}: {value}")?;
                }
                write!(formatter, "]")
            }
            Value::Unit => write!(formatter, "none"),
        }
    }
}

/// `got of pair[item, next]` advances a `Next` cursor. `miss` ends it.
pub(crate) fn cursor_step(value: Value) -> Result<Option<(Value, Value)>, String> {
    match value {
        Value::Enum {
            name,
            variant,
            fields,
        } if name == "Option" && variant == "None" && fields.is_empty() => Ok(None),
        Value::Enum {
            name,
            variant,
            mut fields,
        } if name == "Option" && variant == "Some" && fields.len() == 1 => {
            match fields.pop().unwrap() {
                Value::Pair(left, right) => Ok(Some((*left, *right))),
                other => Err(format!("next yielded {other}, expected a pair")),
            }
        }
        other => Err(format!("next yielded {other}, expected maybe of pair")),
    }
}

pub(crate) fn witness(fulfills: &[FulfillDef], type_name: &str, method: &str) -> Option<u32> {
    fulfills.iter().find_map(|fulfill| {
        if fulfill.type_name != type_name {
            return None;
        }
        fulfill
            .methods
            .iter()
            .find(|slot| slot.name == method)
            .map(|slot| slot.func)
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeError {
    pub span: Span,
    pub kind: RuntimeErrorKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeErrorKind {
    DivisionByZero,
    RemainderByZero,
    Overflow,
    IndexOutOfBounds,
    TypeError(String),
    CallStackOverflow,
    AssertionFailed,
    InvalidInteger,
    /// `halt(code)` asks the process to exit with this status.
    Halt(i64),
}

pub(crate) fn float_math(
    which: Builtin,
    args: &[Value],
    span: Span,
) -> Result<Value, RuntimeError> {
    if matches!(which, Builtin::Pi) {
        return Ok(Value::Float(std::f64::consts::PI.to_bits()));
    }
    if matches!(which, Builtin::E) {
        return Ok(Value::Float(std::f64::consts::E.to_bits()));
    }
    let number = |value: Option<&Value>, name: &str| -> Result<f64, RuntimeError> {
        match value.and_then(as_number) {
            Some(number) => Ok(number),
            None => Err(number_error(span, format!("{name} needs a number"))),
        }
    };
    let finite = |number: f64| -> Result<Value, RuntimeError> {
        if number.is_finite() {
            Ok(Value::Float(number.to_bits()))
        } else {
            Err(number_error(span, "float result is not finite"))
        }
    };
    let rounded = |number: f64| -> Result<Value, RuntimeError> {
        if !number.is_finite() || number < i64::MIN as f64 || number >= 9223372036854775808.0 {
            return Err(RuntimeError {
                span,
                kind: RuntimeErrorKind::Overflow,
            });
        }
        Ok(Value::Int(number as i64))
    };
    match which {
        Builtin::Floor => {
            let number = number(args.first(), "floor")?;
            rounded(number.floor())
        }
        Builtin::Ceil => {
            let number = number(args.first(), "ceil")?;
            rounded(number.ceil())
        }
        Builtin::Round => {
            let number = number(args.first(), "round")?;
            rounded(number.round())
        }
        Builtin::Sqrt => {
            let number = number(args.first(), "sqrt")?;
            if number < 0.0 {
                return Err(number_error(span, "square root of a negative number"));
            }
            finite(number.sqrt())
        }
        Builtin::Sin => finite(number(args.first(), "sin")?.sin()),
        Builtin::Cos => finite(number(args.first(), "cos")?.cos()),
        Builtin::Log => {
            let number = number(args.first(), "log")?;
            if number <= 0.0 {
                return Err(number_error(span, "logarithm of a non-positive number"));
            }
            finite(number.ln())
        }
        Builtin::Exp => finite(number(args.first(), "exp")?.exp()),
        Builtin::Pow => {
            let base = number(args.first(), "pow")?;
            let exp = number(args.get(1), "pow")?;
            finite(base.powf(exp))
        }
        _ => Err(number_error(span, "not a float function")),
    }
}

fn as_number(value: &Value) -> Option<f64> {
    match value {
        Value::Float(bits) => Some(f64::from_bits(*bits)),
        Value::Int(number) => Some(*number as f64),
        _ => None,
    }
}

fn number_error(span: Span, detail: impl Into<String>) -> RuntimeError {
    RuntimeError {
        span,
        kind: RuntimeErrorKind::TypeError(detail.into()),
    }
}

impl RuntimeError {
    pub fn message(&self) -> String {
        match &self.kind {
            RuntimeErrorKind::DivisionByZero => "division by zero".to_string(),
            RuntimeErrorKind::RemainderByZero => "remainder by zero".to_string(),
            RuntimeErrorKind::Overflow => "integer overflow".to_string(),
            RuntimeErrorKind::IndexOutOfBounds => "index out of bounds".to_string(),
            RuntimeErrorKind::TypeError(message) => message.clone(),
            RuntimeErrorKind::CallStackOverflow => "call stack overflow".to_string(),
            RuntimeErrorKind::AssertionFailed => "assertion failed".to_string(),
            RuntimeErrorKind::InvalidInteger => "invalid integer".to_string(),
            RuntimeErrorKind::Halt(code) => format!("halt {code}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EvalError {
    Diagnostics(Vec<Diagnostic>),
    Runtime(RuntimeError),
}

impl EvalError {
    pub fn render(&self, filename: &str, source: &str) -> String {
        match self {
            EvalError::Diagnostics(diagnostics) => render(filename, source, diagnostics),
            EvalError::Runtime(error) => render(
                filename,
                source,
                &[Diagnostic::error(error.span, error.message())],
            ),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ClosureData {
    pub hir: Hir,
    pub body: ExprId,
    pub local_count: u32,
    pub captures: Vec<Value>,
}

/// Globals, functions, and output shared by every [`Backend`].
#[derive(Debug)]
pub struct ExecEnv {
    pub globals: Vec<Value>,
    pub functions: Vec<ResolvedFunction>,
    pub closures: Vec<ClosureData>,
    pub output: Output,
    /// Directory relative `read`, `write`, and `lines` paths start from.
    pub base_dir: PathBuf,
    /// Arguments after the file name, returned by `args()`.
    pub args: Vec<String>,
    /// xorshift state used by `random` and `random_whole`.
    pub rng: u64,
}

/// One `test_` function after `run_tests`.
#[derive(Debug)]
pub struct TestOutcome {
    pub name: String,
    /// `None` when the test returned normally.
    pub failure: Option<EvalError>,
    /// The name starts with `test_skip_`, so the test was not called.
    pub skipped: bool,
}

/// Bindings and function bodies that survive from one chunk to the next.
#[derive(Debug)]
pub struct Session {
    names: HashMap<String, Extern>,
    env: ExecEnv,
    structs: Vec<StructDef>,
    enums: Vec<EnumDef>,
    promises: Vec<jtminus_resolve::PromiseDef>,
    fulfills: Vec<FulfillDef>,
    loading: Vec<PathBuf>,
    loaded: HashSet<PathBuf>,
    /// Names a loaded file publishes. A file that marks nothing `shared`
    /// publishes every name it defines. A file that marks one publishes only
    /// the marked names.
    module_exports: HashMap<PathBuf, HashMap<String, Extern>>,
    pending_exports: HashMap<String, Extern>,
    /// When set, chunks run on the bytecode VM. Tests can turn it off to
    /// compare with the tree walk.
    vm: bool,
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    pub fn new() -> Self {
        Self::with_output(Output::Capture(Vec::new()))
    }

    /// Tree-walk session. The bytecode VM is the default; this is the reference.
    pub fn with_tree() -> Self {
        let mut session = Self::new();
        session.vm = false;
        session
    }

    pub fn with_output(output: Output) -> Self {
        let seed = builtin_seed();
        let mut names = HashMap::new();
        for (name, binding) in seed.bindings {
            names.insert(name, binding);
        }
        Self {
            names,
            structs: Vec::new(),
            enums: Vec::new(),
            promises: Vec::new(),
            fulfills: Vec::new(),
            loading: Vec::new(),
            loaded: HashSet::new(),
            module_exports: HashMap::new(),
            pending_exports: HashMap::new(),
            vm: true,
            env: ExecEnv {
                globals: Vec::new(),
                functions: Vec::new(),
                closures: Vec::new(),
                output,
                base_dir: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                args: Vec::new(),
                rng: 0x9E37_79B9_7F4A_7C15,
            },
        }
    }

    /// Arguments `args()` returns. The CLI sets these from the command line.
    pub fn set_args(&mut self, args: Vec<String>) {
        self.env.args = args;
    }

    pub fn output(&self) -> String {
        match &self.env.output {
            Output::Capture(buffer) => String::from_utf8_lossy(buffer).into_owned(),
            Output::Inherit => String::new(),
        }
    }

    pub fn eval(&mut self, source: &str) -> Result<Value, EvalError> {
        let dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        self.eval_in(source, &dir)
    }

    /// Type-check a file and the files it imports. Nothing is executed.
    pub fn check_file(&mut self, path: &Path) -> Result<(), EvalError> {
        self.load_file(path, false).map(|_| ())
    }

    /// Type-check `source` as a file that lives in `dir`. Imports load from
    /// `dir`. Nothing runs. A successful check installs names into this
    /// session, so each unsaved buffer should be checked on a fresh session.
    pub fn check_text(&mut self, source: &str, dir: &Path) -> Vec<Diagnostic> {
        match self.analyze(source, dir, false) {
            Ok(_) => Vec::new(),
            Err(EvalError::Diagnostics(items)) => items,
            Err(EvalError::Runtime(error)) => {
                vec![Diagnostic::error(error.span, error.message())]
            }
        }
    }

    /// Run a file. `import` paths are resolved relative to that file.
    pub fn eval_file(&mut self, path: &Path) -> Result<Value, EvalError> {
        self.load_file(path, true)
    }

    /// Run every `fn test_...()` in `path`. The file's top level runs first.
    /// A failing test does not stop the later tests. A test with parameters
    /// is reported and not called. Imports' `test_` functions are not run.
    pub fn run_tests(&mut self, path: &Path) -> Result<Vec<TestOutcome>, EvalError> {
        self.run_tests_filtered(path, None)
    }

    /// Run tests whose names contain `filter`, when a filter is given.
    /// `setup()` runs before each test when that task exists. A name that
    /// starts with `test_skip_` is reported and not called.
    pub fn run_tests_filtered(
        &mut self,
        path: &Path,
        filter: Option<&str>,
    ) -> Result<Vec<TestOutcome>, EvalError> {
        let source = std::fs::read_to_string(path).map_err(|error| {
            EvalError::Diagnostics(vec![Diagnostic::error(
                Span::new(0, 0),
                format!("could not read {}: {error}", path.display()),
            )])
        })?;
        let ast = parse(&source).map_err(|error| {
            EvalError::Diagnostics(vec![Diagnostic::error(error.span, error.message)])
        })?;
        let tests: Vec<(String, bool, Span)> = ast
            .functions
            .iter()
            .filter(|function| function.name.starts_with("test_"))
            .map(|function| {
                (
                    function.name.clone(),
                    function.params.is_empty(),
                    function.span,
                )
            })
            .collect();
        self.eval_file(path)?;
        let has_setup = matches!(
            self.names.get("setup"),
            Some(Extern::Function { arity: 0, .. })
        );
        let mut outcomes = Vec::with_capacity(tests.len());
        for (name, takes_nothing, span) in tests {
            if filter.is_some_and(|filter| !name.contains(filter)) {
                continue;
            }
            if name.starts_with("test_skip_") {
                outcomes.push(TestOutcome {
                    name,
                    failure: None,
                    skipped: true,
                });
                continue;
            }
            if !takes_nothing {
                outcomes.push(TestOutcome {
                    name,
                    failure: Some(EvalError::Diagnostics(vec![Diagnostic::error(
                        span,
                        "a test takes no arguments".to_string(),
                    )])),
                    skipped: false,
                });
                continue;
            }
            if has_setup {
                if let Err(error) = self.call_function("setup") {
                    outcomes.push(TestOutcome {
                        name,
                        failure: Some(error),
                        skipped: false,
                    });
                    continue;
                }
            }
            let failure = self.call_function(&name).err();
            outcomes.push(TestOutcome {
                name,
                failure,
                skipped: false,
            });
        }
        Ok(outcomes)
    }

    /// Call a zero-argument function installed in this session.
    pub fn call_function(&mut self, name: &str) -> Result<Value, EvalError> {
        let (index, arity) = match self.names.get(name).copied() {
            Some(Extern::Function { index, arity }) => (index, arity),
            _ => {
                return Err(EvalError::Diagnostics(vec![Diagnostic::error(
                    Span::new(0, 0),
                    format!("no function `{name}`"),
                )]));
            }
        };
        if arity != 0 {
            let span = self.env.functions[index as usize].span;
            return Err(EvalError::Diagnostics(vec![Diagnostic::error(
                span,
                format!("`{name}` takes no arguments"),
            )]));
        }
        let result = if self.vm {
            Bytecode::call_function(index as usize, &mut self.env, &self.structs, &self.enums)
        } else {
            TreeWalk.call_function(index as usize, &mut self.env, &self.structs, &self.enums)
        };
        result.map_err(EvalError::Runtime)
    }

    fn load_file(&mut self, path: &Path, execute: bool) -> Result<Value, EvalError> {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        if self.loaded.contains(&path) {
            return Ok(Value::Unit);
        }
        let source = std::fs::read_to_string(&path).map_err(|error| {
            EvalError::Diagnostics(vec![Diagnostic::error(
                Span::new(0, 0),
                format!("could not read {}: {error}", path.display()),
            )])
        })?;
        let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        self.loading.push(path.clone());
        let result = self.analyze(&source, &dir, execute);
        self.loading.pop();
        if result.is_ok() {
            self.loaded.insert(path);
        }
        result
    }

    fn load_import(
        &mut self,
        dir: &Path,
        import_path: &str,
        span: Span,
        execute: bool,
    ) -> Result<HashMap<String, Extern>, EvalError> {
        let child = import_candidate(dir, import_path);
        let path = child.canonicalize().unwrap_or(child);
        if self.loading.iter().any(|item| item == &path) {
            return Err(EvalError::Diagnostics(vec![Diagnostic::error(
                span,
                format!("import cycle involving {}", path.display()),
            )]));
        }
        if let Some(exports) = self.module_exports.get(&path).cloned() {
            return Ok(exports);
        }
        let source = std::fs::read_to_string(&path).map_err(|_| {
            EvalError::Diagnostics(vec![Diagnostic::error(
                span,
                format!("could not read `{import_path}`"),
            )])
        })?;
        let child_dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let baseline = self.names.clone();
        self.loading.push(path.clone());
        let result = self.analyze(&source, &child_dir, execute);
        self.loading.pop();
        match result {
            Ok(_) => {
                let exports = std::mem::take(&mut self.pending_exports);
                self.module_exports.insert(path.clone(), exports.clone());
                self.loaded.insert(path);
                self.names = baseline;
                Ok(exports)
            }
            Err(error) => {
                self.names = baseline;
                self.pending_exports.clear();
                Err(EvalError::Diagnostics(vec![Diagnostic::error(
                    span,
                    format!(
                        "error in {}:\n{}",
                        import_path,
                        error.render(import_path, &source)
                    ),
                )]))
            }
        }
    }

    fn eval_in(&mut self, source: &str, dir: &Path) -> Result<Value, EvalError> {
        self.analyze(source, dir, true)
    }

    fn analyze(&mut self, source: &str, dir: &Path, execute: bool) -> Result<Value, EvalError> {
        let ast = match parse(source) {
            Ok(ast) => ast,
            Err(error) => {
                let mut found = jtminus_syntax::syntax_errors(source);
                if found.is_empty() {
                    found.push(error);
                }
                return Err(EvalError::Diagnostics(
                    found
                        .into_iter()
                        .map(|error| Diagnostic::error(error.span, error.message))
                        .collect(),
                ));
            }
        };
        let baseline = self.names.clone();
        let mut allow: HashMap<String, Extern> = HashMap::new();
        for import in &ast.imports {
            let exports = self.load_import(dir, &import.path, import.span, execute)?;
            let names = match &import.sharing {
                None => exports.keys().cloned().collect::<Vec<_>>(),
                Some(list) => {
                    for name in list {
                        if !exports.contains_key(name) {
                            return Err(EvalError::Diagnostics(vec![Diagnostic::error(
                                import.span,
                                format!("`{name}` is not shared by `{}`", import.path),
                            )]));
                        }
                    }
                    list.clone()
                }
            };
            for name in names {
                if let Some(binding) = exports.get(&name) {
                    allow.insert(name, *binding);
                }
            }
        }
        self.names = baseline;
        for (name, binding) in &allow {
            self.names.insert(name.clone(), *binding);
        }
        let seed = ResolveSeed {
            bindings: self
                .names
                .iter()
                .map(|(name, binding)| (name.clone(), *binding))
                .collect(),
            global_count: self.env.globals.len() as u32,
            function_count: self.env.functions.len() as u32,
            structs: self.structs.clone(),
            enums: self.enums.clone(),
            promises: self.promises.clone(),
            fulfills: self.fulfills.clone(),
        };
        let mut chunk = resolve(&ast, &seed).map_err(EvalError::Diagnostics)?;
        chunk.extern_functions = self
            .env
            .functions
            .iter()
            .enumerate()
            .map(|(index, func)| ExternFunction {
                index: index as u32,
                type_params: func.type_params.clone(),
                param_tys: func.param_tys.clone(),
                ret_ty: func.ret_ty.clone(),
                bounds: func.bounds.clone(),
                span: func.span,
            })
            .collect();
        // A chunk that fails type checking is not executed.
        jtminus_resolve::typecheck(&chunk).map_err(EvalError::Diagnostics)?;
        self.pending_exports = exported_bindings(&ast, &chunk);
        if !execute {
            self.install(&chunk);
            return Ok(Value::Unit);
        }
        self.env.base_dir = dir.to_path_buf();
        self.execute(&chunk)
    }

    fn install(&mut self, chunk: &ResolvedChunk) {
        for (name, binding) in &chunk.new_bindings {
            self.names.insert(name.clone(), *binding);
        }
        self.env.functions.extend(chunk.functions.iter().cloned());
        self.env
            .globals
            .resize(chunk.global_count as usize, Value::Unit);
        self.structs = chunk.structs.clone();
        self.enums = chunk.enums.clone();
        self.promises = chunk.promises.clone();
        self.fulfills = chunk.fulfills.clone();
    }

    fn execute(&mut self, chunk: &ResolvedChunk) -> Result<Value, EvalError> {
        let saved_names = self.names.clone();
        let saved_functions = self.env.functions.len();
        let saved_globals = self.env.globals.len();
        for (name, binding) in &chunk.new_bindings {
            self.names.insert(name.clone(), *binding);
        }
        self.env.functions.extend(chunk.functions.iter().cloned());
        self.env
            .globals
            .resize(chunk.global_count as usize, Value::Unit);
        let result = if self.vm {
            Bytecode.execute(chunk, &mut self.env)
        } else {
            TreeWalk.execute(chunk, &mut self.env)
        };
        if result.is_err() {
            self.names = saved_names;
            self.env.functions.truncate(saved_functions);
            self.env.globals.truncate(saved_globals);
        } else {
            self.structs = chunk.structs.clone();
            self.enums = chunk.enums.clone();
            self.promises = chunk.promises.clone();
            self.fulfills = chunk.fulfills.clone();
        }
        result.map_err(EvalError::Runtime)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn run(source: &str) -> Result<(Value, String), EvalError> {
        let mut session = Session::new();
        let value = session.eval(source)?;
        Ok((value, session.output()))
    }

    fn value(source: &str) -> Value {
        run(source).unwrap().0
    }

    fn float(value: f64) -> Value {
        Value::Float(value.to_bits())
    }

    /// A private directory for one test. The counter keeps parallel tests
    /// from deleting each other's files when they share a process id.
    fn scratch_dir(label: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("jtminus-{label}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn evaluates_precedence_arithmetic_and_logic() {
        assert_eq!(value("1 + 2 * 3"), Value::Int(7));
        assert_eq!(value("(1 + 2) * 3"), Value::Int(9));
        assert_eq!(value("1 + 2 * 3 - 4"), Value::Int(3));
        assert_eq!(value("10 % 3"), Value::Int(1));
        assert_eq!(value("-5 + 2"), Value::Int(-3));
        assert_eq!(value("1 - -2"), Value::Int(3));
        assert_eq!(value("!no"), Value::Bool(true));
        assert_eq!(value("1 + 2 == 3"), Value::Bool(true));
        assert_eq!(value("1 < 2 == yes"), Value::Bool(true));
        assert_eq!(value("yes || no && no"), Value::Bool(true));
        assert_eq!(value("!no && no"), Value::Bool(false));
        assert_eq!(
            value(
                r#"1 + 2
note comment"#
            ),
            Value::Int(3)
        );
    }

    #[test]
    fn prints_and_concatenates_strings() {
        let (result, output) = run(r#"show "hi\nthere".
show yes.
show 1 + 2."#)
        .unwrap();
        assert_eq!(result, Value::Unit);
        assert_eq!(output, "hi\nthere\nyes\n3\n");
        assert_eq!(
            value("\"a\" + \"b\""),
            Value::Str(("ab".to_string()).into())
        );
    }

    #[test]
    fn scopes_shadowing_and_assignment() {
        assert_eq!(
            value(
                r#"hold x = 1.
hold y = do.
  hold x = 5.
  x + 1
.do
y * x"#
            ),
            Value::Int(6)
        );
        assert_eq!(
            value(
                r#"hold n = 0.
repeat while n < 4.
  redo n = n + 1.
.repeat
n"#
            ),
            Value::Int(4)
        );
        let (result, output) = run(r#"hold hit = 0.
no && do.
  redo hit = 1.
  no
.do.
show hit."#)
        .unwrap();
        assert_eq!(result, Value::Unit);
        assert_eq!(output, "0\n");
        assert_eq!(
            value(
                r#"hold hit = 0.
yes && do.
  redo hit = 1.
  yes
.do.
hit"#
            ),
            Value::Int(1)
        );
    }

    #[test]
    fn recurses_and_returns_the_last_expression() {
        let source = r#"task fib (n).
  ask n <= 1.
    n
  else.
    fib(n - 1) + fib(n - 2)
  .ask
.fib
fib(10)"#;
        assert_eq!(value(source), Value::Int(55));
        assert_eq!(
            value(
                r#"task early ().
  yield 7.
  1
.early
early()"#
            ),
            Value::Int(7)
        );
        assert_eq!(
            value(
                r#"task nested ().
  hold x = do.
  yield 4.
  1
.do
  x
.nested
nested()"#
            ),
            Value::Int(4)
        );
    }

    #[test]
    fn keeps_bindings_between_chunks_and_rolls_back_failures() {
        let mut session = Session::new();
        session
            .eval(
                r#"task inc (n).
  n + 1
.inc"#,
            )
            .unwrap();
        assert_eq!(session.eval("hold x = 2.").unwrap(), Value::Unit);
        assert_eq!(session.eval("inc(x)").unwrap(), Value::Int(3));
        let error = session.eval("hold y = 1 / 0.").unwrap_err();
        match error {
            EvalError::Runtime(error) => {
                assert_eq!(error.kind, RuntimeErrorKind::DivisionByZero);
            }
            other => panic!("expected runtime error, got {other:?}"),
        }
        match session.eval("y") {
            Err(EvalError::Diagnostics(diagnostics)) => {
                assert!(diagnostics[0].message.contains("undefined variable `y`"));
            }
            other => panic!("failed chunk should not bind y, got {other:?}"),
        }
        assert_eq!(session.eval("x").unwrap(), Value::Int(2));
    }

    #[test]
    fn reports_syntax_undefined_division_and_overflow() {
        match run("hold = 1.") {
            Err(EvalError::Diagnostics(diagnostics)) => {
                assert_eq!(diagnostics[0].message, "expected binding name");
            }
            other => panic!("expected a syntax diagnostic, got {other:?}"),
        }
        let source = "show nope.";
        match run(source) {
            Err(error @ EvalError::Diagnostics(_)) => {
                let rendered = error.render("bad.jtm", source);
                assert!(rendered.contains("undefined variable `nope`"));
                assert!(rendered.contains("show nope."));
            }
            other => panic!("expected an undefined variable, got {other:?}"),
        }
        match run("1 / 0") {
            Err(EvalError::Runtime(error)) => {
                assert_eq!(error.kind, RuntimeErrorKind::DivisionByZero);
                assert_eq!(error.message(), "division by zero");
            }
            other => panic!("expected division by zero, got {other:?}"),
        }
        match run("1 % 0") {
            Err(EvalError::Runtime(error)) => {
                assert_eq!(error.kind, RuntimeErrorKind::RemainderByZero);
            }
            other => panic!("expected remainder by zero, got {other:?}"),
        }
        match run("9223372036854775807 + 1") {
            Err(EvalError::Runtime(error)) => assert_eq!(error.kind, RuntimeErrorKind::Overflow),
            other => panic!("expected overflow, got {other:?}"),
        }
        let source = "1 + yes";
        match run(source) {
            Err(error @ EvalError::Diagnostics(_)) => {
                let rendered = error.render("bad.jtm", source);
                assert!(rendered.contains("type error"), "{rendered}");
                assert!(rendered.contains("1 + yes"), "{rendered}");
            }
            other => panic!("expected a type error, got {other:?}"),
        }
        match run(r#"task forever (n).
  forever(n)
.forever
forever(0)"#)
        {
            Err(EvalError::Runtime(error)) => {
                assert_eq!(error.kind, RuntimeErrorKind::CallStackOverflow);
            }
            other => panic!("expected a stack overflow, got {other:?}"),
        }
    }

    #[test]
    fn runs_the_sample_scripts() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let arithmetic = fs::read_to_string(root.join("arithmetic.jtm")).unwrap();
        let (result, output) = run(&arithmetic).unwrap();
        assert_eq!(result, Value::Unit);
        assert_eq!(output, "42\n64\n84\n1\n");

        let fibonacci = fs::read_to_string(root.join("fibonacci.jtm")).unwrap();
        let (_, output) = run(&fibonacci).unwrap();
        assert_eq!(output, "55\n");

        let error_source = fs::read_to_string(root.join("error.jtm")).unwrap();
        let error = run(&error_source).unwrap_err();
        assert!(matches!(error, EvalError::Runtime(_)));
        let rendered = error.render("error.jtm", &error_source);
        assert!(rendered.contains("division by zero"));
        assert!(rendered.contains("1 / 0"));
        assert!(!rendered.contains("type error"));
    }

    #[test]
    fn promises_iterators_and_custom_errors() {
        let source = fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/promises.jtm"),
        )
        .unwrap();
        let (_, output) = run(&source).unwrap();
        assert_eq!(output, "point\n3\ngone\n");
        let mut tree = Session::with_tree();
        tree.eval(&source).unwrap();
        assert_eq!(tree.output(), output);

        assert_eq!(
            value(
                r#"hold p = pair[1, "a"].
p's second"#
            ),
            Value::Str(("a".to_string()).into())
        );

        let rejected = r#"promise Show.
  task show (self) text.
.Show
task present <T: Show> (value: T) text.
  value's show().
.present
present(1)"#;
        let error = run(rejected).unwrap_err();
        let rendered = error.render("bad.jtm", rejected);
        assert!(rendered.contains("does not fulfill Show"), "{rendered}");
    }

    #[test]
    fn existing_programs_return_the_same_values() {
        assert_eq!(value("1 + 2 * 3"), Value::Int(7));
        assert_eq!(value("(1 + 2) * 3"), Value::Int(9));
        assert_eq!(value("10 % 3"), Value::Int(1));
        assert_eq!(value("-5 + 2"), Value::Int(-3));
        assert_eq!(
            value("\"a\" + \"b\""),
            Value::Str(("ab".to_string()).into())
        );
        assert_eq!(
            value(
                r#"hold x = 1.
hold y = do.
  hold x = 5.
  x + 1
.do
y * x"#
            ),
            Value::Int(6)
        );
        assert_eq!(
            value(
                r#"hold n = 0.
repeat while n < 4.
  redo n = n + 1.
.repeat
n"#
            ),
            Value::Int(4)
        );
        assert_eq!(
            value(
                r#"task fib (n).
  ask n <= 1.
    n
  else.
    fib(n - 1) + fib(n - 2)
  .ask
.fib
fib(10)"#
            ),
            Value::Int(55)
        );
        assert_eq!(
            value(
                r#"task early ().
  yield 7.
  1
.early
early()"#
            ),
            Value::Int(7)
        );
        let (result, output) = run("show 1 + 2.").unwrap();
        assert_eq!(result, Value::Unit);
        assert_eq!(output, "3\n");
    }

    #[test]
    fn typecheck_failure_does_not_execute() {
        let mut session = Session::new();
        let source = r#"show 1.
1 + yes"#;
        match session.eval(source) {
            Err(error @ EvalError::Diagnostics(_)) => {
                let rendered = error.render("bad.jtm", source);
                assert!(rendered.contains("type error"), "{rendered}");
                assert!(rendered.contains("1 + yes"), "{rendered}");
            }
            other => panic!("expected a type error, got {other:?}"),
        }
        assert_eq!(session.output(), "");
    }

    #[test]
    fn indexes_arrays_and_strings() {
        assert_eq!(value("list[1, 2, 3][1]"), Value::Int(2));
        assert_eq!(value("list[1, 2, 3]").to_string(), "list[1, 2, 3]");
        assert_eq!(
            value(
                r#"hold a = list[1, 2].
redo a[0] = 9.
a[0]"#
            ),
            Value::Int(9)
        );
        assert_eq!(
            value(
                r#"hold a = list[1, 2, 3].
redo a[1] = 9.
a"#
            ),
            Value::Array((vec![Value::Int(1), Value::Int(9), Value::Int(3)]).into())
        );
        assert_eq!(
            value(
                r#"hold a = list[list[1, 2], list[3, 4]].
redo a[1][0] = 9.
a[1][0]"#
            ),
            Value::Int(9)
        );
        assert_eq!(
            value(
                r#"hold a = list[list[1, 2], list[3, 4]].
redo a[1][0] = 9.
a[0][0]"#
            ),
            Value::Int(1)
        );
        assert_eq!(value("\"ab\"[1]"), Value::Str(("b".to_string()).into()));
        assert_eq!(value("\"ab\"[0]"), Value::Str(("a".to_string()).into()));
        assert_eq!(value("\"hé\"[1]"), Value::Str(("é".to_string()).into()));
        assert_eq!(
            value("\"hello\"[1..4]"),
            Value::Str(("ell".to_string()).into())
        );
        assert_eq!(value("\"hé\"[0..2]"), Value::Str(("hé".to_string()).into()));
        assert_eq!(
            value("list[1, 2, 3, 4][1..3]"),
            Value::Array((vec![Value::Int(2), Value::Int(3)]).into())
        );
        assert_eq!(
            value("list[1, 2, 3][1..]"),
            Value::Array((vec![Value::Int(2), Value::Int(3)]).into())
        );
        assert_eq!(
            value("list[1, 2, 3][..2]"),
            Value::Array((vec![Value::Int(1), Value::Int(2)]).into())
        );
        match run("list[1][3]") {
            Err(EvalError::Runtime(error)) => {
                assert_eq!(error.kind, RuntimeErrorKind::IndexOutOfBounds);
                assert_eq!(error.message(), "index out of bounds");
            }
            other => panic!("expected an index error, got {other:?}"),
        }
        match run("\"ab\"[-1]") {
            Err(EvalError::Runtime(error)) => {
                assert_eq!(error.kind, RuntimeErrorKind::IndexOutOfBounds);
            }
            other => panic!("expected an index error, got {other:?}"),
        }
        match run("\"ab\"[0..3]") {
            Err(EvalError::Runtime(error)) => {
                assert_eq!(error.kind, RuntimeErrorKind::IndexOutOfBounds);
            }
            other => panic!("expected an index error, got {other:?}"),
        }
    }

    #[test]
    fn loops_ranges_floats_and_interpolation() {
        assert_eq!(
            value(
                r#"hold s = 0.
each i in 0..3.
  redo s = s + i.
.each
s"#
            ),
            Value::Int(3)
        );
        assert_eq!(value("0..10").to_string(), "0..10");
        assert_eq!(
            value(
                r#"hold n = 0.
repeat while n < 10.
  redo n = n + 1.
  ask n == 4.
    leave.
  .ask
.repeat
n"#
            ),
            Value::Int(4)
        );
        assert_eq!(
            value(
                r#"hold s = 0.
hold n = 0.
repeat while n < 5.
  redo n = n + 1.
  ask n == 3.
    skip.
  .ask
  redo s = s + n.
.repeat
s"#
            ),
            Value::Int(12)
        );
        assert_eq!(
            value(
                r#"hold s = 0.
each i in 0..5.
  ask i == 2.
    skip.
  .ask
  redo s = s + i.
.each
s"#
            ),
            Value::Int(8)
        );
        assert_eq!(
            value(
                r#"hold n = 0.
repeat while n < 3.
  hold m = 0.
  repeat while m < 5.
    ask m == 2.
      leave.
    .ask
    redo m = m + 1.
  .repeat
  redo n = n + 1.
.repeat
n"#
            ),
            Value::Int(3)
        );
        assert_eq!(
            value(
                r#"task f ().
  hold n = 0.
  repeat while n < 10.
    redo n = n + 1.
    ask n == 3.
      leave.
    .ask
  .repeat
  n
.f
f()"#
            ),
            Value::Int(3)
        );
        assert_eq!(
            value(
                r#"task f ().
  hold s = 0.
  each i in 0..4.
    ask i == 1.
      skip.
    .ask
    redo s = s + i.
  .each
  s
.f
f()"#
            ),
            Value::Int(5)
        );
        assert_eq!(value("1 + 2.5"), float(3.5));
        assert_eq!(value("1 + 2.5").to_string(), "3.5");
        assert_eq!(value("2.5 + 1"), float(3.5));
        assert_eq!(value("-2.5"), float(-2.5));
        assert_eq!(value("5 / 2.0"), float(2.5));
        assert_eq!(value("1 < 2.5"), Value::Bool(true));
        let interpolated = value("\"n={1 + 1}\"");
        assert_eq!(interpolated, Value::Str(("n=2".to_string()).into()));
        assert_eq!(interpolated.to_string(), "n=2");
        let (result, output) = run(r#"show list[1, 2].
show 1 + 2.5.
show 0..3."#)
        .unwrap();
        assert_eq!(result, Value::Unit);
        assert_eq!(output, "list[1, 2]\n3.5\n0..3\n");
        match run("1.0 / 0") {
            Err(EvalError::Runtime(error)) => {
                assert_eq!(error.kind, RuntimeErrorKind::DivisionByZero);
            }
            other => panic!("expected division by zero, got {other:?}"),
        }
    }

    #[test]
    fn closures_capture_by_value_and_generics_instantiate() {
        let (_, output) = run(r#"task apply (f: task(whole) whole, n: whole) whole.
  f(n)
.apply
hold add = task (x).
  x + 1
.task
show apply(add, 41).
hold base = 10.
hold bump = task (x).
  base + x
.task
redo base = 100.
show bump(5).
task id <T> (x: T) T.
  x
.id
form Box <T>.
  slot value: T.
  task get (self) T.
    self's value
  .get
.Box
show id("hi").
hold b = Box with value: 4.
show b's get().
task outer () whole.
  hold f = task ().
  yield 3.
.task
  f().
  7
.outer
show outer()."#)
        .unwrap();
        assert_eq!(output, "42\n15\nhi\n4\n7\n");
    }

    #[test]
    fn shared_names_are_what_an_open_can_see() {
        let dir = scratch_dir("shared");
        fs::write(
            dir.join("lib.jtm"),
            r#"task secret () whole.
  1
.secret
shared task public () whole.
  secret() + 1
.public
"#,
        )
        .unwrap();
        let mut session = Session::new();
        assert_eq!(
            session
                .eval_in(r#"open "lib.jtm". public()"#, &dir)
                .unwrap(),
            Value::Int(2)
        );
        let hidden = Session::new().eval_in(r#"open "lib.jtm". secret()"#, &dir);
        let message = hidden
            .unwrap_err()
            .render("main.jtm", r#"open "lib.jtm". secret()"#);
        assert!(message.contains("undefined variable"), "{message}");
        let selective = Session::new().eval_in(r#"open "lib.jtm" sharing public. public()"#, &dir);
        assert_eq!(selective.unwrap(), Value::Int(2));
        let refused = Session::new().eval_in(r#"open "lib.jtm" sharing secret. 0"#, &dir);
        let message = refused.unwrap_err().render("main.jtm", "open");
        assert!(message.contains("is not shared"), "{message}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_loads_a_file_once_and_rejects_cycles() {
        let dir = scratch_dir("import-cycle");
        fs::write(
            dir.join("math.jtm"),
            r#"task square (n: whole) whole.
  n * n
.square"#,
        )
        .unwrap();
        fs::write(
            dir.join("main.jtm"),
            r#"open "math.jtm".
show square(6)."#,
        )
        .unwrap();
        fs::write(dir.join("a.jtm"), r#"open "b.jtm"."#).unwrap();
        fs::write(dir.join("b.jtm"), r#"open "a.jtm"."#).unwrap();
        let mut session = Session::new();
        session.eval_file(&dir.join("main.jtm")).unwrap();
        assert_eq!(session.output(), "36\n");
        let mut session = Session::new();
        let error = session.eval_file(&dir.join("a.jtm")).unwrap_err();
        let rendered = error.render("a.jtm", r#"open "b.jtm"."#);
        assert!(rendered.contains("import cycle"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn strings_and_maps_count_words() {
        let (value, output) = run(r#"hold parts = split(trim("  one,two,two  "), ",").
assert(join(split("ab", ""), "") == "ab").
assert(join(list[], ",") == "").
hold counts: table of text to whole = table[].
each word in parts.
  pick get(counts, word).
    case got of n.
do.
  redo counts = put(counts, word, n + 1).
.do
    case miss.
do.
  redo counts = put(counts, word, 1).
.do
  .pick
.each
redo counts = put(counts, "one", 7).
pick get(counts, "one").
  case got of n.
    n.
  case miss.
    0.
.pick"#)
        .unwrap();
        assert_eq!(value, Value::Int(7));
        assert_eq!(output, "");
        let keys = run(r#"hold scores = table["a": 1, "b": 2].
redo scores = put(scores, "a", 3).
keys(scores)"#)
        .unwrap()
        .0;
        assert_eq!(
            keys,
            Value::Array(
                (vec![
                    Value::Str(("a".to_string()).into()),
                    Value::Str(("b".to_string()).into())
                ])
                .into()
            )
        );
        let error = run("contains(1, \"a\")").unwrap_err();
        assert!(error
            .render("t.jtm", "contains(1, \"a\")")
            .contains("type error"));
    }

    #[test]
    fn files_round_trip_and_report_a_missing_path() {
        let dir = scratch_dir("files");
        let path = dir.join("note.txt");
        let path_lit = path.display().to_string().replace('\\', "\\\\");
        let (value, output) = run(&format!(
            "hold path = \"{path_lit}\".
             pick write(path, \"a\\nb\\n\").
               case done of _.
                 show \"saved\".
               case stuck of reason.
                 show reason.
             .pick
             pick read(path).
               case done of text.
                 show text.
               case stuck of reason.
                 show reason.
             .pick
             pick lines(path).
               case done of rows.
                 show len(rows).
               case stuck of reason.
                 show reason.
             .pick
             pick read(path + \".missing\").
               case done of text.
                 text
               case stuck of reason.
                 reason
             .pick"
        ))
        .unwrap();
        assert!(matches!(value, Value::Str(reason) if !reason.is_empty()));
        assert_eq!(output, "saved\na\nb\n\n2\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn errors_explain_the_fix_and_name_type_parameters() {
        let source = r#"task bad <T> (x: T) whole.
  x + 1
.bad"#;
        let error = run(source).unwrap_err();
        let rendered = error.render("bad.jtm", source);
        assert!(rendered.contains("cannot add T and whole"), "{rendered}");
        assert!(rendered.contains("= help:"), "{rendered}");
        assert!(rendered.contains("both sides strings"), "{rendered}");
        let source = "hold = 1.\n";
        let error = run(source).unwrap_err();
        let rendered = error.render("bad.jtm", source);
        assert!(rendered.contains("expected binding name"), "{rendered}");
        assert!(rendered.contains("hold n = 1."), "{rendered}");
        let source = "show 1 / 0.";
        let error = run(source).unwrap_err();
        let rendered = error.render("bad.jtm", source);
        assert!(rendered.contains("division by zero"), "{rendered}");
        assert!(rendered.contains("Check the divisor"), "{rendered}");
    }

    #[test]
    fn stdlib_measures_builds_and_converts() {
        let (value, output) = run(r#"hold items = push(push(list[], 3), -8).
redo items = push(items, 5).
show len(items).
show len("hé").
show min(items[0], items[1]).
show max(abs(items[1]), items[2]).
show text(items[0]) + "n".
show whole("42").
show whole(3.9).
assert(len(items) == 3).
items"#)
        .unwrap();
        assert_eq!(
            value,
            Value::Array((vec![Value::Int(3), Value::Int(-8), Value::Int(5)]).into())
        );
        assert_eq!(output, "3\n2\n-8\n8\n3n\n42\n3\n");
        let error = run("assert(1 == 2).").unwrap_err();
        assert!(error
            .render("test.jtm", "assert(1 == 2).")
            .contains("assertion failed"));
        let error = run("whole(\"no\")").unwrap_err();
        assert!(error
            .render("test.jtm", "whole(\"no\")")
            .contains("invalid integer"));
        let error = run("len(1)").unwrap_err();
        assert!(error
            .render("test.jtm", "len(1)")
            .contains("cannot take the length"));
    }

    #[test]
    fn structs_enums_match_and_try() {
        assert_eq!(
            value(
                r#"form Point.
  slot x: whole.
  slot y: whole.
  task dist (self) whole.
    self's x * self's x + self's y * self's y
  .dist
.Point
hold p = Point with x: 3, y: 4.
redo p's x = 1.
p's dist()"#
            ),
            Value::Int(17)
        );
        let (result, output) = run(r#"choice Shape.
  arm Dot.
  arm Circle of whole.
  arm Rect of whole, whole.
.Shape
task area (s: Shape) whole.
  pick s.
    case Shape's Dot.
      0.
    case Shape's Circle of r when r > 0.
      r * r.
    case Shape's Circle of r.
      0 - r.
    case Shape's Rect of w, h.
      w * h.
  .pick
.area
show area(Shape's Circle of 3).
show area(Shape's Dot)."#)
        .unwrap();
        assert_eq!(result, Value::Unit);
        assert_eq!(output, "9\n0\n");
        let (result, output) = run(r#"task parse (s: text) outcome of whole, text.
  ask s == "3".
    done of 3
  else.
    stuck of "no"
  .ask
.parse
task double (s: text) outcome of whole, text.
  hold n = parse(s) or back.
  done of n + n
.double
pick double("x").
  case done of n.
    show n.
  case stuck of e.
    show e.
.pick"#)
        .unwrap();
        assert_eq!(result, Value::Unit);
        assert_eq!(output, "no\n");
        assert_eq!(
            value(
                r#"task first (items: list of whole) maybe of whole.
  ask items == list[].
    miss
  else.
    got of items[0]
  .ask
.first
pick first(list[4]).
  case got of n.
    n.
  case miss.
    0.
.pick"#
            ),
            Value::Int(4)
        );
    }

    #[test]
    fn float_functions_round_and_reject_bad_results() {
        assert_eq!(value("floor(1.9)"), Value::Int(1));
        assert_eq!(value("ceil(1.1)"), Value::Int(2));
        assert_eq!(value("round(1.5)"), Value::Int(2));
        assert_eq!(value("round(-1.5)"), Value::Int(-2));
        assert_eq!(value("floor(4)"), Value::Int(4));
        assert_eq!(value("sqrt(9)"), float(3.0));
        assert_eq!(value("pow(2, 10)"), float(1024.0));
        assert_eq!(value("sin(0)"), float(0.0));
        match value("pi()") {
            Value::Float(bits) => {
                assert!((f64::from_bits(bits) - std::f64::consts::PI).abs() < 1e-15);
            }
            other => panic!("pi was {other}"),
        }
        match value("log(e())") {
            Value::Float(bits) => assert!((f64::from_bits(bits) - 1.0).abs() < 1e-12),
            other => panic!("log(e()) was {other}"),
        }
        agree("floor(1.9) + ceil(1.1) + round(-1.5)");
        agree("sqrt(9) + pow(2, 3) + sin(0.0) + cos(0.0) + exp(0.0)");
        agree("log(e())");
        let negative = run("sqrt(-1)").unwrap_err();
        assert!(negative
            .render("test.jtm", "sqrt(-1)")
            .contains("square root of a negative number"));
        let log = run("log(0)").unwrap_err();
        assert!(log
            .render("test.jtm", "log(0)")
            .contains("logarithm of a non-positive number"));
        let huge = run("floor(100000000000000000000.0)").unwrap_err();
        assert!(huge
            .render("test.jtm", "floor(100000000000000000000.0)")
            .contains("integer overflow"));
        let text = run("floor(\"a\")").unwrap_err();
        assert!(text
            .render("test.jtm", "floor(\"a\")")
            .contains("expected a number"));
    }

    #[test]
    fn functions_strings_maps_and_imports() {
        assert_eq!(value("\"a\" < \"b\""), Value::Bool(true));
        assert_eq!(value("\"b\" < \"a\""), Value::Bool(false));
        assert_eq!(value("\"ab\" <= \"ab\""), Value::Bool(true));
        assert_eq!(value("\"b\" >= \"a\""), Value::Bool(true));
        assert!(run("\"a\" < 1").is_err());
        assert_eq!(
            value(
                r#"task add (x: whole, y: whole) whole.
  x + y
.add
hold f = add.
f(20, 22)"#
            ),
            Value::Int(42)
        );
        assert_eq!(
            value(
                r#"task id <T> (x: T) T.
  x
.id
hold f = id.
f(3)"#
            ),
            Value::Int(3)
        );
        assert_eq!(
            value(
                r#"hold id = task <T>(x: T) T.
  x
.task
id("a")"#
            ),
            Value::Str(("a".to_string()).into())
        );
        assert_eq!(
            value(
                "form Pair.\n  slot left: whole.\n  slot right: whole.\n  task total (self) whole.\n    self's left + self's right.\n  .total\n.Pair\nhold p = Pair with left: 10, right: 5.\nhold f = p's total.\nf()"
            ),
            Value::Int(15)
        );
        assert_eq!(
            value(
                r#"hold m = table["b": 1, "a": 2].
hold s = "".
each k in m.
  redo s = s + k.
.each
s"#
            ),
            Value::Str(("ba".to_string()).into())
        );
        assert_eq!(
            value(
                r#"hold m = table["a": 2].
get(m, "a")"#
            )
            .to_string(),
            "got of 2"
        );
        let mut session = Session::new();
        let empty = session.check_text("hold m = table[].", Path::new("."));
        assert!(
            empty
                .iter()
                .any(|item| item.message.contains("empty table")),
            "{empty:?}"
        );
        assert!(session
            .check_text("hold m: table of text to whole = table[].", Path::new("."))
            .is_empty());

        let dir = scratch_dir("import-check");
        fs::create_dir_all(dir.join("pkg")).unwrap();
        fs::write(
            dir.join("lib.jtm"),
            r#"task add (x: whole, y: whole) whole.
  x + y
.add"#,
        )
        .unwrap();
        fs::write(
            dir.join("pkg/mod.jtm"),
            r#"task bump (n: whole) whole.
  n + 1
.bump"#,
        )
        .unwrap();
        let bad = Session::new().check_text(
            r#"open "lib.jtm".
add(1, yes)."#,
            &dir,
        );
        assert!(
            bad.iter().any(|item| item.message.contains("type error")),
            "{bad:?}"
        );
        let main = dir.join("main.jtm");
        fs::write(
            &main,
            r#"open "lib.jtm".
open "pkg".
add(bump(1), 3)"#,
        )
        .unwrap();
        let mut tree = Session::with_tree();
        let mut vm = Session::new();
        assert_eq!(tree.eval_file(&main).unwrap(), Value::Int(5));
        assert_eq!(vm.eval_file(&main).unwrap(), Value::Int(5));
    }

    #[test]
    fn check_text_reports_types_without_running() {
        let mut session = Session::new();
        let items = session.check_text(
            r#"show "nope".
hold n: whole = yes."#,
            Path::new("."),
        );
        assert!(
            items.iter().any(|item| item.message.contains("type error")),
            "{items:?}"
        );
        assert!(items.iter().all(|item| !item.help.is_empty()));
        assert!(session.output().is_empty(), "{}", session.output());
        let mut clean = Session::new();
        assert!(clean.check_text("hold n = 1.", Path::new(".")).is_empty());
    }

    #[test]
    fn tests_keep_going_after_one_fails() {
        let dir = scratch_dir("suite");
        let path = dir.join("suite.jtm");
        let source = "task test_ok ().\n  assert(yes).\n.test_ok\n\
                      task test_bad ().\n  assert(no).\n.test_bad\n\
                      task test_later ().\n  assert(1 == 1).\n.test_later\n\
                      task test_args (n: whole).\n  assert(n == 0).\n.test_args\n";
        fs::write(&path, source).unwrap();
        let mut session = Session::new();
        let outcomes = session.run_tests(&path).unwrap();
        assert_eq!(outcomes.len(), 4);
        assert!(outcomes[0].failure.is_none());
        assert_eq!(outcomes[0].name, "test_ok");
        let bad = outcomes[1]
            .failure
            .as_ref()
            .unwrap()
            .render("suite.jtm", source);
        assert!(bad.contains("assertion failed"), "{bad}");
        assert!(outcomes[2].failure.is_none());
        let args = outcomes[3]
            .failure
            .as_ref()
            .unwrap()
            .render("suite.jtm", source);
        assert!(args.contains("a test takes no arguments"), "{args}");
        assert!(args.contains("Remove the parameters"), "{args}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn formatted_examples_run_like_the_originals() {
        let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let dir = scratch_dir("fmt");
        for entry in fs::read_dir(&examples).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name();
            fs::copy(entry.path(), dir.join(&name)).unwrap();
        }
        for entry in fs::read_dir(&examples).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("jtm") {
                continue;
            }
            let source = fs::read_to_string(&path).unwrap();
            let formatted = jtminus_syntax::format_source(&source)
                .unwrap_or_else(|error| panic!("{}: {}", path.display(), error.message));
            assert_eq!(
                jtminus_syntax::format_source(&formatted).unwrap(),
                formatted,
                "{}",
                path.display()
            );
            let formatted_path = dir.join(format!("fmt-{}", entry.file_name().to_string_lossy()));
            fs::write(&formatted_path, &formatted).unwrap();
            let mut original = Session::new();
            let mut rewritten = Session::new();
            let left = original.eval_file(&path);
            let right = rewritten.eval_file(&formatted_path);
            match (&left, &right) {
                (Ok(left_value), Ok(right_value)) => {
                    assert_eq!(left_value, right_value, "{}", path.display());
                    assert_eq!(original.output(), rewritten.output(), "{}", path.display());
                }
                (Err(left_error), Err(right_error)) => {
                    let left_text = left_error.render("example.jtm", &source);
                    let right_text = right_error.render("example.jtm", &formatted);
                    assert!(left_text.contains("division by zero"), "{left_text}");
                    assert!(right_text.contains("division by zero"), "{right_text}");
                }
                (left_result, right_result) => {
                    panic!(
                        "{} formatted differently: {:?} vs {:?}",
                        path.display(),
                        left_result.as_ref().map(|_| "ok"),
                        right_result.as_ref().map(|_| "ok")
                    );
                }
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bytecode_matches_the_tree_walk() {
        let snippets = [
            "1 + 2 * 3",
            "no && yes",
            "yes || no",
            r#"task flag (n: whole) flag.
  show n.
  n != 0
.flag
flag(0) && flag(1)"#,
            r#"task flag (n: whole) flag.
  show n.
  n != 0
.flag
flag(1) || flag(0)"#,
            r#"hold a = list[1, 2, 3].
redo a[0] = 9.
redo a[1] = a[0].
show a."#,
            r#"hold items = sort(list[3, 1, 2]).
show items.
show set[2, 1, 2] == set[1, 2].
show replace("aba", "a", "c").
seed(1).
show random_whole(4, 4).
show sha256(bytes("abc"))."#,
            r#"hold s = 0.
each i in 0..4.
  ask i == 2.
    skip.
  .ask
  redo s = s + i.
.each
s"#,
            r#"hold n = 0.
repeat while n < 3.
  redo n = n + 1.
.repeat
n"#,
            r#"task down (n: whole) whole.
  ask n == 0.
    0
  else.
    down(n - 1)
  .ask
.down
down(63)"#,
            r#"task down (n: whole) whole.
  ask n == 0.
    0
  else.
    down(n - 1)
  .ask
.down
down(64)"#,
            r#"task add (a: whole, b: whole) whole.
  a + b
.add
hold f = task (x: whole) whole.
  add(x, 1)
.task
f(41)"#,
            "\"a\" < \"b\"",
            r#"task add (x: whole, y: whole) whole.
  x + y
.add
hold f = add.
f(20, 22)"#,
            r#"hold id = task <T>(x: T) T.
  x
.task
id(7)"#,
            r#"hold m = table["b": 1, "a": 2].
hold s = "".
each k in m.
  redo s = s + k.
.each
s"#,
            "1 / 0",
            "assert(no).",
        ];
        for source in snippets {
            agree(source);
        }
        let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        for entry in fs::read_dir(&examples).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("jtm") {
                continue;
            }
            let mut tree = Session::with_tree();
            let mut vm = Session::new();
            let left = tree.eval_file(&path);
            let right = vm.eval_file(&path);
            let source = fs::read_to_string(&path).unwrap();
            assert_eq!(
                report(&left, &source),
                report(&right, &source),
                "{}",
                path.display()
            );
            assert_eq!(tree.output(), vm.output(), "{}", path.display());
        }
    }

    fn agree(source: &str) {
        let source = source.to_string();
        std::thread::Builder::new()
            .name("jtminus-diff".to_string())
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                let mut tree = Session::with_tree();
                let mut vm = Session::new();
                let left = tree.eval(&source);
                let right = vm.eval(&source);
                assert_eq!(report(&left, &source), report(&right, &source), "{source}");
                assert_eq!(tree.output(), vm.output(), "{source}");
            })
            .expect("spawn")
            .join()
            .expect("diff thread");
    }

    fn report(result: &Result<Value, EvalError>, source: &str) -> String {
        match result {
            Ok(value) => format!("{value:?}"),
            Err(error) => error.render("diff.jtm", source),
        }
    }
}

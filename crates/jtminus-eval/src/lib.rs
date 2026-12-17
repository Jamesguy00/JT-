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
    builtin_seed, resolve, Builtin, EnumDef, ExprId, Extern, ExternFunction, Hir, ResolveSeed,
    ResolvedChunk, ResolvedFunction, StructDef,
};
use jtminus_syntax::{parse, render, Diagnostic, Span};

mod bytecode;
mod interpret;

pub use bytecode::Bytecode;
pub use interpret::{Backend, Output, TreeWalk};
pub use jtminus_resolve::{index_names, NameAt, NameUse};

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
    direct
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
    Str(String),
    Array(Vec<Value>),
    Range {
        start: i64,
        end: i64,
    },
    Struct {
        name: String,
        fields: Vec<(String, Value)>,
    },
    Enum {
        name: String,
        variant: String,
        fields: Vec<Value>,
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
    Map(Vec<(Value, Value)>),
    Unit,
}

impl Value {
    pub(crate) fn type_name(&self) -> &'static str {
        match self {
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Bool(_) => "bool",
            Value::Str(_) => "string",
            Value::Array(_) => "array",
            Value::Range { .. } => "range",
            Value::Struct { .. } => "struct",
            Value::Enum { .. } => "enum",
            Value::Closure(_) | Value::Function(_) | Value::BoundMethod { .. } => "function",
            Value::Map(_) => "map",
            Value::Unit => "unit",
        }
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Int(value) => write!(formatter, "{value}"),
            Value::Float(bits) => write!(formatter, "{}", f64::from_bits(*bits)),
            Value::Bool(value) => write!(formatter, "{value}"),
            Value::Str(value) => write!(formatter, "{value}"),
            Value::Array(items) => {
                write!(formatter, "[")?;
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
                write!(formatter, "{name} {{")?;
                for (index, (field, value)) in fields.iter().enumerate() {
                    if index > 0 {
                        write!(formatter, ",")?;
                    }
                    write!(formatter, " {field}: {value}")?;
                }
                if fields.is_empty() {
                    write!(formatter, "}}")
                } else {
                    write!(formatter, " }}")
                }
            }
            Value::Enum {
                name,
                variant,
                fields,
            } => {
                let head = if name == "Option" || name == "Result" {
                    variant.clone()
                } else {
                    format!("{name}::{variant}")
                };
                if fields.is_empty() {
                    write!(formatter, "{head}")
                } else {
                    write!(formatter, "{head}(")?;
                    for (index, field) in fields.iter().enumerate() {
                        if index > 0 {
                            write!(formatter, ", ")?;
                        }
                        write!(formatter, "{field}")?;
                    }
                    write!(formatter, ")")
                }
            }
            Value::Closure(_) | Value::Function(_) | Value::BoundMethod { .. } => {
                write!(formatter, "fn")
            }
            Value::Map(pairs) => {
                write!(formatter, "map{{")?;
                for (index, (key, value)) in pairs.iter().enumerate() {
                    if index > 0 {
                        write!(formatter, ", ")?;
                    }
                    write!(formatter, "{key}: {value}")?;
                }
                write!(formatter, "}}")
            }
            Value::Unit => write!(formatter, "()"),
        }
    }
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
}

/// One `test_` function after `run_tests`.
#[derive(Debug)]
pub struct TestOutcome {
    pub name: String,
    /// `None` when the test returned normally.
    pub failure: Option<EvalError>,
}

/// Bindings and function bodies that survive from one chunk to the next.
#[derive(Debug)]
pub struct Session {
    names: HashMap<String, Extern>,
    env: ExecEnv,
    structs: Vec<StructDef>,
    enums: Vec<EnumDef>,
    loading: Vec<PathBuf>,
    loaded: HashSet<PathBuf>,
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

    /// Tree-walk session used to check the bytecode VM.
    #[cfg(test)]
    pub(crate) fn with_tree() -> Self {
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
            loading: Vec::new(),
            loaded: HashSet::new(),
            vm: true,
            env: ExecEnv {
                globals: Vec::new(),
                functions: Vec::new(),
                closures: Vec::new(),
                output,
                base_dir: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            },
        }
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
        let mut outcomes = Vec::with_capacity(tests.len());
        for (name, takes_nothing, span) in tests {
            if !takes_nothing {
                outcomes.push(TestOutcome {
                    name,
                    failure: Some(EvalError::Diagnostics(vec![Diagnostic::error(
                        span,
                        "a test takes no arguments".to_string(),
                    )])),
                });
                continue;
            }
            let failure = self.call_function(&name).err();
            outcomes.push(TestOutcome { name, failure });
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
    ) -> Result<(), EvalError> {
        let child = import_candidate(dir, import_path);
        let path = child.canonicalize().unwrap_or(child);
        if self.loading.iter().any(|item| item == &path) {
            return Err(EvalError::Diagnostics(vec![Diagnostic::error(
                span,
                format!("import cycle involving {}", path.display()),
            )]));
        }
        if self.loaded.contains(&path) {
            return Ok(());
        }
        let source = std::fs::read_to_string(&path).map_err(|_| {
            EvalError::Diagnostics(vec![Diagnostic::error(
                span,
                format!("could not read `{import_path}`"),
            )])
        })?;
        let child_dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        self.loading.push(path.clone());
        let result = self.analyze(&source, &child_dir, execute);
        self.loading.pop();
        match result {
            Ok(_) => {
                self.loaded.insert(path);
                Ok(())
            }
            Err(error) => Err(EvalError::Diagnostics(vec![Diagnostic::error(
                span,
                format!(
                    "error in {}:\n{}",
                    import_path,
                    error.render(import_path, &source)
                ),
            )])),
        }
    }

    fn eval_in(&mut self, source: &str, dir: &Path) -> Result<Value, EvalError> {
        self.analyze(source, dir, true)
    }

    fn analyze(&mut self, source: &str, dir: &Path, execute: bool) -> Result<Value, EvalError> {
        let ast = parse(source).map_err(|error| {
            EvalError::Diagnostics(vec![Diagnostic::error(error.span, error.message)])
        })?;
        for import in &ast.imports {
            self.load_import(dir, &import.path, import.span, execute)?;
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
                span: func.span,
            })
            .collect();
        // A chunk that fails type checking is not executed.
        jtminus_resolve::typecheck(&chunk).map_err(EvalError::Diagnostics)?;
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

    #[test]
    fn evaluates_precedence_arithmetic_and_logic() {
        assert_eq!(value("1 + 2 * 3"), Value::Int(7));
        assert_eq!(value("(1 + 2) * 3"), Value::Int(9));
        assert_eq!(value("1 + 2 * 3 - 4"), Value::Int(3));
        assert_eq!(value("10 % 3"), Value::Int(1));
        assert_eq!(value("-5 + 2"), Value::Int(-3));
        assert_eq!(value("1 - -2"), Value::Int(3));
        assert_eq!(value("!false"), Value::Bool(true));
        assert_eq!(value("1 + 2 == 3"), Value::Bool(true));
        assert_eq!(value("1 < 2 == true"), Value::Bool(true));
        assert_eq!(value("true || false && false"), Value::Bool(true));
        assert_eq!(value("!false && false"), Value::Bool(false));
        assert_eq!(value("1 + // comment\n2"), Value::Int(3));
    }

    #[test]
    fn prints_and_concatenates_strings() {
        let (result, output) = run("print(\"hi\\nthere\"); print(true); print(1 + 2);").unwrap();
        assert_eq!(result, Value::Unit);
        assert_eq!(output, "hi\nthere\ntrue\n3\n");
        assert_eq!(value("\"a\" + \"b\""), Value::Str("ab".to_string()));
    }

    #[test]
    fn scopes_shadowing_and_assignment() {
        assert_eq!(
            value("let x = 1; let y = { let x = 5; x + 1 }; y * x"),
            Value::Int(6)
        );
        assert_eq!(
            value("let n = 0; while n < 4 { n = n + 1; } n"),
            Value::Int(4)
        );
        let (result, output) =
            run("let hit = 0; false && { hit = 1; false }; print(hit);").unwrap();
        assert_eq!(result, Value::Unit);
        assert_eq!(output, "0\n");
        assert_eq!(
            value("let hit = 0; true && { hit = 1; true }; hit"),
            Value::Int(1)
        );
    }

    #[test]
    fn recurses_and_returns_the_last_expression() {
        let source = "fn fib(n) { if n <= 1 { n } else { fib(n - 1) + fib(n - 2) } } fib(10)";
        assert_eq!(value(source), Value::Int(55));
        assert_eq!(value("fn early() { return 7; 1 } early()"), Value::Int(7));
        assert_eq!(
            value("fn nested() { let x = { return 4; 1 }; x } nested()"),
            Value::Int(4)
        );
    }

    #[test]
    fn keeps_bindings_between_chunks_and_rolls_back_failures() {
        let mut session = Session::new();
        session.eval("fn inc(n) { n + 1 }").unwrap();
        assert_eq!(session.eval("let x = 2;").unwrap(), Value::Unit);
        assert_eq!(session.eval("inc(x)").unwrap(), Value::Int(3));
        let error = session.eval("let y = 1 / 0;").unwrap_err();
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
        match run("let = 1;") {
            Err(EvalError::Diagnostics(diagnostics)) => {
                assert_eq!(diagnostics[0].message, "expected binding name");
            }
            other => panic!("expected a syntax diagnostic, got {other:?}"),
        }
        let source = "print(nope);";
        match run(source) {
            Err(error @ EvalError::Diagnostics(_)) => {
                let rendered = error.render("bad.jtm", source);
                assert!(rendered.contains("undefined variable `nope`"));
                assert!(rendered.contains("print(nope);"));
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
        let source = "1 + true";
        match run(source) {
            Err(error @ EvalError::Diagnostics(_)) => {
                let rendered = error.render("bad.jtm", source);
                assert!(rendered.contains("type error"), "{rendered}");
                assert!(rendered.contains("1 + true"), "{rendered}");
            }
            other => panic!("expected a type error, got {other:?}"),
        }
        match run("fn forever(n) { forever(n) } forever(0)") {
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
    fn existing_programs_return_the_same_values() {
        assert_eq!(value("1 + 2 * 3"), Value::Int(7));
        assert_eq!(value("(1 + 2) * 3"), Value::Int(9));
        assert_eq!(value("10 % 3"), Value::Int(1));
        assert_eq!(value("-5 + 2"), Value::Int(-3));
        assert_eq!(value("\"a\" + \"b\""), Value::Str("ab".to_string()));
        assert_eq!(
            value("let x = 1; let y = { let x = 5; x + 1 }; y * x"),
            Value::Int(6)
        );
        assert_eq!(
            value("let n = 0; while n < 4 { n = n + 1; } n"),
            Value::Int(4)
        );
        assert_eq!(
            value("fn fib(n) { if n <= 1 { n } else { fib(n - 1) + fib(n - 2) } } fib(10)"),
            Value::Int(55)
        );
        assert_eq!(value("fn early() { return 7; 1 } early()"), Value::Int(7));
        let (result, output) = run("print(1 + 2);").unwrap();
        assert_eq!(result, Value::Unit);
        assert_eq!(output, "3\n");
    }

    #[test]
    fn typecheck_failure_does_not_execute() {
        let mut session = Session::new();
        let source = "print(1); 1 + true";
        match session.eval(source) {
            Err(error @ EvalError::Diagnostics(_)) => {
                let rendered = error.render("bad.jtm", source);
                assert!(rendered.contains("type error"), "{rendered}");
                assert!(rendered.contains("1 + true"), "{rendered}");
            }
            other => panic!("expected a type error, got {other:?}"),
        }
        assert_eq!(session.output(), "");
    }

    #[test]
    fn indexes_arrays_and_strings() {
        assert_eq!(value("[1, 2, 3][1]"), Value::Int(2));
        assert_eq!(value("[1, 2, 3]").to_string(), "[1, 2, 3]");
        assert_eq!(value("let a = [1, 2]; a[0] = 9; a[0]"), Value::Int(9));
        assert_eq!(
            value("let a = [1, 2, 3]; a[1] = 9; a"),
            Value::Array(vec![Value::Int(1), Value::Int(9), Value::Int(3)])
        );
        assert_eq!(
            value("let a = [[1, 2], [3, 4]]; a[1][0] = 9; a[1][0]"),
            Value::Int(9)
        );
        assert_eq!(
            value("let a = [[1, 2], [3, 4]]; a[1][0] = 9; a[0][0]"),
            Value::Int(1)
        );
        assert_eq!(value("\"ab\"[1]"), Value::Str("b".to_string()));
        assert_eq!(value("\"ab\"[0]"), Value::Str("a".to_string()));
        assert_eq!(value("\"hé\"[1]"), Value::Str("é".to_string()));
        assert_eq!(value("\"hello\"[1..4]"), Value::Str("ell".to_string()));
        assert_eq!(value("\"hé\"[0..2]"), Value::Str("hé".to_string()));
        assert_eq!(
            value("[1, 2, 3, 4][1..3]"),
            Value::Array(vec![Value::Int(2), Value::Int(3)])
        );
        assert_eq!(
            value("[1, 2, 3][1..]"),
            Value::Array(vec![Value::Int(2), Value::Int(3)])
        );
        assert_eq!(
            value("[1, 2, 3][..2]"),
            Value::Array(vec![Value::Int(1), Value::Int(2)])
        );
        match run("[1][3]") {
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
            value("let s = 0; for i in 0..3 { s = s + i; } s"),
            Value::Int(3)
        );
        assert_eq!(value("0..10").to_string(), "0..10");
        assert_eq!(
            value("let n = 0; while n < 10 { n = n + 1; if n == 4 { break; } } n"),
            Value::Int(4)
        );
        assert_eq!(
            value("let s = 0; let n = 0; while n < 5 { n = n + 1; if n == 3 { continue; } s = s + n; } s"),
            Value::Int(12)
        );
        assert_eq!(
            value("let s = 0; for i in 0..5 { if i == 2 { continue; } s = s + i; } s"),
            Value::Int(8)
        );
        assert_eq!(
            value("let n = 0; while n < 3 { let m = 0; while m < 5 { if m == 2 { break; } m = m + 1; } n = n + 1; } n"),
            Value::Int(3)
        );
        assert_eq!(
            value("fn f() { let n = 0; while n < 10 { n = n + 1; if n == 3 { break; } } n } f()"),
            Value::Int(3)
        );
        assert_eq!(
            value(
                "fn f() { let s = 0; for i in 0..4 { if i == 1 { continue; } s = s + i; } s } f()"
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
        assert_eq!(interpolated, Value::Str("n=2".to_string()));
        assert_eq!(interpolated.to_string(), "n=2");
        let (result, output) = run("print([1, 2]); print(1 + 2.5); print(0..3);").unwrap();
        assert_eq!(result, Value::Unit);
        assert_eq!(output, "[1, 2]\n3.5\n0..3\n");
        match run("1.0 / 0") {
            Err(EvalError::Runtime(error)) => {
                assert_eq!(error.kind, RuntimeErrorKind::DivisionByZero);
            }
            other => panic!("expected division by zero, got {other:?}"),
        }
    }

    #[test]
    fn closures_capture_by_value_and_generics_instantiate() {
        let (_, output) = run("fn apply(f: fn(int) -> int, n: int) -> int { f(n) }
             let add = fn(x) { x + 1 };
             print(apply(add, 41));
             let base = 10;
             let bump = fn(x) { base + x };
             base = 100;
             print(bump(5));
             fn id<T>(x: T) -> T { x }
             struct Box<T> { value: T, fn get(self) -> T { self.value } }
             print(id(\"hi\"));
             let b = Box { value: 4 };
             print(b.get());
             fn outer() -> int { let f = fn() { return 3; }; f(); 7 }
             print(outer());")
        .unwrap();
        assert_eq!(output, "42\n15\nhi\n4\n7\n");
    }

    #[test]
    fn import_loads_a_file_once_and_rejects_cycles() {
        let dir = std::env::temp_dir().join(format!("jtminus-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("math.jtm"), "fn square(n: int) -> int { n * n }\n").unwrap();
        fs::write(
            dir.join("main.jtm"),
            "import \"math.jtm\";\nprint(square(6));\n",
        )
        .unwrap();
        fs::write(dir.join("a.jtm"), "import \"b.jtm\";\n").unwrap();
        fs::write(dir.join("b.jtm"), "import \"a.jtm\";\n").unwrap();
        let mut session = Session::new();
        session.eval_file(&dir.join("main.jtm")).unwrap();
        assert_eq!(session.output(), "36\n");
        let mut session = Session::new();
        let error = session.eval_file(&dir.join("a.jtm")).unwrap_err();
        let rendered = error.render("a.jtm", "import \"b.jtm\";\n");
        assert!(rendered.contains("import cycle"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn strings_and_maps_count_words() {
        let (value, output) = run("let parts = split(trim(\"  one,two,two  \"), \",\");
             assert(join(split(\"ab\", \"\"), \"\") == \"ab\");
             assert(join([], \",\") == \"\");
             let counts: Map<str, int> = map();
             for word in parts {
               match get(counts, word) {
                 Some(n) => { counts = insert(counts, word, n + 1); },
                 None => { counts = insert(counts, word, 1); },
               }
             }
             counts = insert(counts, \"one\", 7);
             match get(counts, \"one\") {
               Some(n) => n,
               None => 0,
             }")
        .unwrap();
        assert_eq!(value, Value::Int(7));
        assert_eq!(output, "");
        let keys = run("let scores = insert(insert(map(), \"a\", 1), \"b\", 2);
             scores = insert(scores, \"a\", 3);
             keys(scores)")
        .unwrap()
        .0;
        assert_eq!(
            keys,
            Value::Array(vec![
                Value::Str("a".to_string()),
                Value::Str("b".to_string())
            ])
        );
        let error = run("contains(1, \"a\")").unwrap_err();
        assert!(error
            .render("t.jtm", "contains(1, \"a\")")
            .contains("type error"));
    }

    #[test]
    fn files_round_trip_and_report_a_missing_path() {
        let dir = std::env::temp_dir().join(format!("jtminus-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.txt");
        let path_lit = path.display().to_string().replace('\\', "\\\\");
        let (value, output) = run(&format!(
            "let path = \"{path_lit}\";
             match write(path, \"a\\nb\\n\") {{
               Ok(_) => print(\"saved\"),
               Err(reason) => print(reason),
             }}
             match read(path) {{
               Ok(text) => print(text),
               Err(reason) => print(reason),
             }}
             match lines(path) {{
               Ok(rows) => print(len(rows)),
               Err(reason) => print(reason),
             }}
             match read(path + \".missing\") {{
               Ok(text) => text,
               Err(reason) => reason,
             }}"
        ))
        .unwrap();
        assert!(matches!(value, Value::Str(reason) if !reason.is_empty()));
        assert_eq!(output, "saved\na\nb\n\n2\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn errors_explain_the_fix_and_name_type_parameters() {
        let source = "fn bad<T>(x: T) -> int { x + 1 }\n";
        let error = run(source).unwrap_err();
        let rendered = error.render("bad.jtm", source);
        assert!(rendered.contains("cannot add T and int"), "{rendered}");
        assert!(rendered.contains("= help:"), "{rendered}");
        assert!(rendered.contains("both sides strings"), "{rendered}");
        let source = "let = 1;\n";
        let error = run(source).unwrap_err();
        let rendered = error.render("bad.jtm", source);
        assert!(rendered.contains("expected binding name"), "{rendered}");
        assert!(rendered.contains("let n = 1;"), "{rendered}");
        let source = "print(1 / 0);\n";
        let error = run(source).unwrap_err();
        let rendered = error.render("bad.jtm", source);
        assert!(rendered.contains("division by zero"), "{rendered}");
        assert!(rendered.contains("Check the divisor"), "{rendered}");
    }

    #[test]
    fn stdlib_measures_builds_and_converts() {
        let (value, output) = run("let items = push(push([], 3), -8);
             items = push(items, 5);
             print(len(items));
             print(len(\"hé\"));
             print(min(items[0], items[1]));
             print(max(abs(items[1]), items[2]));
             print(str(items[0]) + \"n\");
             print(int(\"42\"));
             print(int(3.9));
             assert(len(items) == 3);
             items")
        .unwrap();
        assert_eq!(
            value,
            Value::Array(vec![Value::Int(3), Value::Int(-8), Value::Int(5)])
        );
        assert_eq!(output, "3\n2\n-8\n8\n3n\n42\n3\n");
        let error = run("assert(1 == 2);").unwrap_err();
        assert!(error
            .render("test.jtm", "assert(1 == 2);")
            .contains("assertion failed"));
        let error = run("int(\"no\")").unwrap_err();
        assert!(error
            .render("test.jtm", "int(\"no\")")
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
                "struct Point { x: int, y: int, fn dist(self) -> int { self.x * self.x + self.y * self.y } }
                 let p = Point { x: 3, y: 4 };
                 p.x = 1;
                 p.dist()"
            ),
            Value::Int(17)
        );
        let (result, output) = run("enum Shape { Dot, Circle(int), Rect(int, int) }
             fn area(s: Shape) -> int {
               match s {
                 Shape::Dot => 0,
                 Shape::Circle(r) if r > 0 => r * r,
                 Shape::Circle(r) => 0 - r,
                 Shape::Rect(w, h) => w * h,
               }
             }
             print(area(Shape::Circle(3)));
             print(area(Shape::Dot));")
        .unwrap();
        assert_eq!(result, Value::Unit);
        assert_eq!(output, "9\n0\n");
        let (result, output) = run(
            "fn parse(s: str) -> Result<int, str> { if s == \"3\" { Ok(3) } else { Err(\"no\") } }
             fn double(s: str) -> Result<int, str> { let n = parse(s)?; Ok(n + n) }
             match double(\"x\") { Ok(n) => print(n), Err(e) => print(e), }",
        )
        .unwrap();
        assert_eq!(result, Value::Unit);
        assert_eq!(output, "no\n");
        assert_eq!(
            value("fn first(items: [int]) -> Option<int> { if items == [] { None } else { Some(items[0]) } } match first([4]) { Some(n) => n, None => 0, }"),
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
            value("fn add(x: int, y: int) -> int { x + y } let f = add; f(20, 22)"),
            Value::Int(42)
        );
        assert_eq!(
            value("fn id<T>(x: T) -> T { x } let f = id; f(3)"),
            Value::Int(3)
        );
        assert_eq!(
            value("let id = fn<T>(x: T) -> T { x }; id(\"a\")"),
            Value::Str("a".to_string())
        );
        assert_eq!(
            value(
                "struct Pair { left: int, right: int, fn total(self) -> int { self.left + self.right } } \
                 let p = Pair { left: 10, right: 5 }; let f = p.total; f()"
            ),
            Value::Int(15)
        );
        assert_eq!(
            value("let m = map{\"b\": 1, \"a\": 2}; let s = \"\"; for k in m { s = s + k; } s"),
            Value::Str("ba".to_string())
        );
        assert_eq!(
            value("let m = map{\"a\": 2}; get(m, \"a\")").to_string(),
            "Some(2)"
        );
        let mut session = Session::new();
        let empty = session.check_text("let m = map{};\n", Path::new("."));
        assert!(
            empty.iter().any(|item| item.message.contains("empty map")),
            "{empty:?}"
        );
        assert!(session
            .check_text("let m: Map<str, int> = map{};\n", Path::new("."))
            .is_empty());

        let dir = std::env::temp_dir().join(format!("jtminus-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("pkg")).unwrap();
        fs::write(
            dir.join("lib.jtm"),
            "fn add(x: int, y: int) -> int { x + y }\n",
        )
        .unwrap();
        fs::write(
            dir.join("pkg/mod.jtm"),
            "fn bump(n: int) -> int { n + 1 }\n",
        )
        .unwrap();
        let bad = Session::new().check_text("import \"lib.jtm\";\nadd(1, true);\n", &dir);
        assert!(
            bad.iter().any(|item| item.message.contains("type error")),
            "{bad:?}"
        );
        let main = dir.join("main.jtm");
        fs::write(
            &main,
            "import \"lib.jtm\";\nimport \"pkg\";\nadd(bump(1), 3)\n",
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
        let items = session.check_text("print(\"nope\");\nlet n: int = true;\n", Path::new("."));
        assert!(
            items.iter().any(|item| item.message.contains("type error")),
            "{items:?}"
        );
        assert!(items.iter().all(|item| !item.help.is_empty()));
        assert!(session.output().is_empty(), "{}", session.output());
        let mut clean = Session::new();
        assert!(clean.check_text("let n = 1;\n", Path::new(".")).is_empty());
    }

    #[test]
    fn tests_keep_going_after_one_fails() {
        let dir = std::env::temp_dir().join(format!("jtminus-suite-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("suite.jtm");
        let source = "fn test_ok() { assert(true); }\n\
                      fn test_bad() { assert(false); }\n\
                      fn test_later() { assert(1 == 1); }\n\
                      fn test_args(n: int) { assert(n == 0); }\n";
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
        let dir = std::env::temp_dir().join(format!("jtminus-fmt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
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
            "false && true",
            "true || false",
            "fn flag(n: int) -> bool { print(n); n != 0 } flag(0) && flag(1)",
            "fn flag(n: int) -> bool { print(n); n != 0 } flag(1) || flag(0)",
            "let a = [1, 2, 3]; a[0] = 9; a[1] = a[0]; print(a);",
            "let s = 0; for i in 0..4 { if i == 2 { continue; } s = s + i; } s",
            "let n = 0; while n < 3 { n = n + 1; } n",
            "fn down(n: int) -> int { if n == 0 { 0 } else { down(n - 1) } } down(63)",
            "fn down(n: int) -> int { if n == 0 { 0 } else { down(n - 1) } } down(64)",
            "fn add(a: int, b: int) -> int { a + b } let f = fn(x: int) -> int { add(x, 1) }; f(41)",
            "\"a\" < \"b\"",
            "fn add(x: int, y: int) -> int { x + y } let f = add; f(20, 22)",
            "let id = fn<T>(x: T) -> T { x }; id(7)",
            "let m = map{\"b\": 1, \"a\": 2}; let s = \"\"; for k in m { s = s + k; } s",
            "1 / 0",
            "assert(false);",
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

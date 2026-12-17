//! Pipeline driver and the tree-walk execution backend.
//!
//! [`Backend`] is the seam for a future bytecode VM or Cranelift backend.
//! Neither of those is implemented, and the default toolchain does not
//! install LLVM.

#![forbid(unsafe_code)]

mod interpret;

use std::io::Write;

pub use interpret::{RuntimeError, TreeWalkBackend, Value};
pub use jtplus_resolve::Hir;

use jtplus_diag::Diagnostic;
use jtplus_resolve::resolve;
use jtplus_span::Span;
use jtplus_syntax::{parse, SyntaxError};

/// Executes a resolved program.
///
/// [`TreeWalkBackend`] walks the HIR in the interpreter. A bytecode VM or a
/// Cranelift backend can implement the same trait without changing the
/// front end.
pub trait Backend {
    fn execute(&mut self, program: &Hir, stdout: &mut dyn Write) -> Result<Value, RuntimeError>;
}

impl Backend for TreeWalkBackend {
    fn execute(&mut self, program: &Hir, stdout: &mut dyn Write) -> Result<Value, RuntimeError> {
        interpret::execute(program, stdout)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub value: Value,
    pub stdout: String,
}

#[derive(Debug)]
pub enum RunError {
    Diagnostics(Vec<Diagnostic>),
    Runtime(RuntimeError),
}

pub fn check(source: &str) -> Result<(), Vec<Diagnostic>> {
    let _program = compile(source)?;
    Ok(())
}

pub fn run(source: &str) -> Result<Outcome, RunError> {
    let program = compile(source).map_err(RunError::Diagnostics)?;
    if program.main.is_none() {
        return Err(RunError::Diagnostics(vec![Diagnostic::error(
            Span::new(0, 0),
            "program has no `main` function",
        )]));
    }
    let mut backend = TreeWalkBackend;
    let mut stdout = Vec::new();
    let value = backend
        .execute(&program, &mut stdout)
        .map_err(RunError::Runtime)?;
    let stdout = String::from_utf8(stdout)
        .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned());
    Ok(Outcome { value, stdout })
}

fn compile(source: &str) -> Result<Hir, Vec<Diagnostic>> {
    let ast = parse(source).map_err(|err| vec![syntax_diagnostic(err)])?;
    resolve(&ast)
}

fn syntax_diagnostic(err: SyntaxError) -> Diagnostic {
    Diagnostic::error(err.span, err.message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_ok(source: &str) -> Outcome {
        run(source).unwrap_or_else(|err| panic!("run failed: {err:?}"))
    }

    #[test]
    fn hello_example() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello.jt");
        let source = std::fs::read_to_string(path).expect("example");
        let outcome = run_ok(&source);
        assert_eq!(outcome.stdout, "hello, JT+\n42\n");
        assert_eq!(outcome.value, Value::Unit);
    }

    #[test]
    fn arithmetic_if_while_and_calls() {
        let source = r#"
            fn main() {
              let i = 0;
              let sum = 0;
              while i < 4 {
                if i != 1 {
                  sum = sum + i;
                }
                i = i + 1;
              }
              print(sum);
              print(fact(5));
            }
            fn fact(n: int) -> int {
              if n <= 1 {
                return 1;
              } else {
                return n * fact(n - 1);
              }
            }
        "#;
        let outcome = run_ok(source);
        assert_eq!(outcome.stdout, "5\n120\n");
    }

    #[test]
    fn short_circuit_skips_division_by_zero() {
        let source = r#"
            fn main() -> int {
              if false && (1 / 0 == 1) {
                return 1;
              }
              return 0;
            }
        "#;
        let outcome = run_ok(source);
        assert_eq!(outcome.value, Value::Int(0));
    }

    #[test]
    fn division_by_zero_is_a_runtime_error() {
        let source = "fn main() { print(1 / 0); }";
        let Err(RunError::Runtime(err)) = run(source) else {
            panic!("expected runtime error");
        };
        assert_eq!(err.message, "division by zero");
    }

    #[test]
    fn check_collects_type_errors_without_running() {
        let source = "fn main() { let a: int = true; print(missing); }";
        let Err(diagnostics) = check(source) else {
            panic!("expected diagnostics");
        };
        assert!(diagnostics.len() >= 2);
    }
}

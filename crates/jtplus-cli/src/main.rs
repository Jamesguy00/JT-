//! `jtplus` runs and type-checks JT+ programs.

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::process::ExitCode;

use jtplus_diag::{render, Diagnostic};
use jtplus_eval::{check, run, RunError, Value};

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let command = args.next();
    let path = args.next();
    if args.next().is_some() {
        usage();
        return ExitCode::from(2);
    }
    match (command.as_deref(), path.as_deref()) {
        (Some("run"), Some(path)) => run_file(path),
        (Some("check"), Some(path)) => check_file(path),
        _ => {
            usage();
            ExitCode::from(2)
        }
    }
}

fn run_file(path: &str) -> ExitCode {
    let source = match read_source(path) {
        Ok(source) => source,
        Err(code) => return code,
    };
    match run(&source) {
        Ok(outcome) => {
            print!("{}", outcome.stdout);
            exit_from_value(outcome.value)
        }
        Err(RunError::Diagnostics(diagnostics)) => {
            emit(path, &source, &diagnostics);
            ExitCode::from(1)
        }
        Err(RunError::Runtime(err)) => {
            emit(path, &source, &[Diagnostic::error(err.span, err.message)]);
            ExitCode::from(1)
        }
    }
}

fn check_file(path: &str) -> ExitCode {
    let source = match read_source(path) {
        Ok(source) => source,
        Err(code) => return code,
    };
    match check(&source) {
        Ok(()) => ExitCode::SUCCESS,
        Err(diagnostics) => {
            emit(path, &source, &diagnostics);
            ExitCode::from(1)
        }
    }
}

fn exit_from_value(value: Value) -> ExitCode {
    match value {
        Value::Unit => ExitCode::SUCCESS,
        Value::Int(code) if (0..256).contains(&code) => ExitCode::from(code as u8),
        Value::Int(code) => {
            eprintln!("error: `main` returned {code}, which is outside 0..=255");
            ExitCode::from(1)
        }
        other => {
            eprintln!("error: `main` returned {other}, expected int or unit");
            ExitCode::from(1)
        }
    }
}

fn read_source(path: &str) -> Result<String, ExitCode> {
    fs::read_to_string(path).map_err(|err| {
        eprintln!("error: could not read {path}: {err}");
        ExitCode::from(1)
    })
}

fn emit(path: &str, source: &str, diagnostics: &[Diagnostic]) {
    eprint!("{}", render(path, source, diagnostics));
}

fn usage() {
    eprintln!("usage: jtplus <run|check> <file>");
}

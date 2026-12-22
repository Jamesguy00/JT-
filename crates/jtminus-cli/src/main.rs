//! `jtminus` runs, type-checks, tests, or formats a `.jtm` file, serves a
//! language server, or starts a REPL. `jtminus --version` prints the version.
//! `jtminus update` reinstalls the latest release. `jtminus uninstall` removes
//! a copy installed under `~/.local/bin` or `/usr/local/bin`.

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use jtminus_eval::{EvalError, Output, RuntimeErrorKind, Session, Value};
use jtminus_syntax::{format_source, render, Diagnostic};

mod lsp;

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        None => repl(),
        Some("run") => run_command(args.next(), args.collect()),
        Some("check") => file_command(args.next(), args.next(), false),
        Some("test") => test_command(args.next(), args.collect()),
        Some("fmt") => fmt_command(args.next(), args.next()),
        Some("lsp") => lsp_command(args.next()),
        Some("--version") | Some("-V") | Some("version") => version_command(),
        Some("update") => update_command(),
        Some("uninstall") => uninstall_command(),
        Some("--help") | Some("-h") => {
            usage();
            ExitCode::SUCCESS
        }
        _ => {
            usage();
            ExitCode::from(2)
        }
    }
}

fn version_command() -> ExitCode {
    println!("jtminus {}", env!("CARGO_PKG_VERSION"));
    ExitCode::SUCCESS
}

fn update_command() -> ExitCode {
    let script = "curl -fsSL https://raw.githubusercontent.com/Jamesguy00/JT-/main/install.sh | sh";
    println!("Update jtminus from the latest GitHub Release:");
    println!("  {script}");
    if env::var("JTMINUS_UPDATE_DRY_RUN").ok().as_deref() == Some("1") {
        return ExitCode::SUCCESS;
    }
    match Command::new("sh").arg("-c").arg(script).status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => ExitCode::from(u8::try_from(status.code().unwrap_or(1)).unwrap_or(1)),
        Err(error) => {
            eprintln!("could not run the installer: {error}");
            ExitCode::from(1)
        }
    }
}

fn uninstall_command() -> ExitCode {
    let override_path = env::var("JTMINUS_UNINSTALL_PATH").ok();
    let path = if let Some(custom) = override_path.clone() {
        PathBuf::from(custom)
    } else {
        match env::current_exe() {
            Ok(path) => path,
            Err(error) => {
                eprintln!("could not find jtminus: {error}");
                return ExitCode::from(1);
            }
        }
    };
    if override_path.is_none() && !installed_location(&path) {
        println!("jtminus is at {}", path.display());
        println!("Remove that file to uninstall:");
        println!("  rm {}", path.display());
        println!("A copy from the installer is usually one of:");
        println!("  rm \"$HOME/.local/bin/jtminus\"");
        println!("  rm /usr/local/bin/jtminus");
        return ExitCode::SUCCESS;
    }
    match fs::remove_file(&path) {
        Ok(()) => {
            println!("Removed {}", path.display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("could not remove {}: {error}", path.display());
            eprintln!("Remove it by hand:");
            eprintln!("  rm {}", path.display());
            ExitCode::from(1)
        }
    }
}

fn installed_location(path: &Path) -> bool {
    if path == Path::new("/usr/local/bin/jtminus") {
        return true;
    }
    let Ok(home) = env::var("HOME") else {
        return false;
    };
    path == PathBuf::from(home).join(".local/bin/jtminus")
}

fn file_command(path: Option<String>, extra: Option<String>, execute: bool) -> ExitCode {
    let Some(path) = path else {
        usage();
        return ExitCode::from(2);
    };
    if extra.is_some() {
        usage();
        return ExitCode::from(2);
    }
    if execute {
        run_file(&path, Vec::new())
    } else {
        check_file(&path)
    }
}

fn usage() {
    eprintln!("usage: jtminus run <file.jtm> [--] [args...]");
    eprintln!("       jtminus check <file.jtm>");
    eprintln!("       jtminus test <file.jtm> [filter]");
    eprintln!("       jtminus fmt <file.jtm>");
    eprintln!("       jtminus lsp");
    eprintln!("       jtminus --version");
    eprintln!("       jtminus update");
    eprintln!("       jtminus uninstall");
}

fn lsp_command(extra: Option<String>) -> ExitCode {
    if extra.is_some() {
        usage();
        return ExitCode::from(2);
    }
    lsp::serve()
}

fn run_command(path: Option<String>, rest: Vec<String>) -> ExitCode {
    let Some(path) = path else {
        usage();
        return ExitCode::from(2);
    };
    let args = if rest.first().map(String::as_str) == Some("--") {
        rest.into_iter().skip(1).collect()
    } else {
        rest
    };
    run_file(&path, args)
}

fn test_command(path: Option<String>, rest: Vec<String>) -> ExitCode {
    let Some(path) = path else {
        usage();
        return ExitCode::from(2);
    };
    let filter = match rest.as_slice() {
        [] => None,
        [filter] if filter != "--" => Some(filter.as_str()),
        _ => {
            usage();
            return ExitCode::from(2);
        }
    };
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("error: could not read {path}: {error}");
            return ExitCode::from(1);
        }
    };
    let mut session = Session::with_output(Output::Inherit);
    match session.run_tests_filtered(Path::new(&path), filter) {
        Err(error) => {
            eprint!("{}", error.render(&path, &source));
            ExitCode::from(1)
        }
        Ok(outcomes) if outcomes.is_empty() => {
            println!("0 tests");
            ExitCode::SUCCESS
        }
        Ok(outcomes) => {
            let mut failed = 0usize;
            let mut skipped = 0usize;
            for outcome in &outcomes {
                if outcome.skipped {
                    skipped += 1;
                    println!("skip {}", outcome.name);
                    continue;
                }
                match &outcome.failure {
                    None => println!("ok {}", outcome.name),
                    Some(error) => {
                        failed += 1;
                        println!("fail {}", outcome.name);
                        eprint!("{}", error.render(&path, &source));
                    }
                }
            }
            let passed = outcomes.len() - failed - skipped;
            if skipped == 0 {
                println!("{passed} passed, {failed} failed");
            } else {
                println!("{passed} passed, {failed} failed, {skipped} skipped");
            }
            if failed == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
    }
}

fn fmt_command(path: Option<String>, extra: Option<String>) -> ExitCode {
    let Some(path) = path else {
        usage();
        return ExitCode::from(2);
    };
    if extra.is_some() {
        usage();
        return ExitCode::from(2);
    }
    let source = match fs::read_to_string(&path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("error: could not read {path}: {error}");
            return ExitCode::from(1);
        }
    };
    match format_source(&source) {
        Ok(formatted) => {
            if formatted != source {
                if let Err(error) = fs::write(&path, formatted) {
                    eprintln!("error: could not write {path}: {error}");
                    return ExitCode::from(1);
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprint!(
                "{}",
                render(
                    &path,
                    &source,
                    &[Diagnostic::error(error.span, error.message)]
                )
            );
            ExitCode::from(1)
        }
    }
}

fn check_file(path: &str) -> ExitCode {
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("error: could not read {path}: {error}");
            return ExitCode::from(1);
        }
    };
    let mut session = Session::with_output(Output::Inherit);
    match session.check_file(std::path::Path::new(path)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprint!("{}", error.render(path, &source));
            ExitCode::from(1)
        }
    }
}

fn run_file(path: &str, args: Vec<String>) -> ExitCode {
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("error: could not read {path}: {error}");
            return ExitCode::from(1);
        }
    };
    let mut session = Session::with_output(Output::Inherit);
    session.set_args(args);
    match session.eval_file(std::path::Path::new(path)) {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            if let EvalError::Runtime(runtime) = &error {
                if let RuntimeErrorKind::Halt(code) = runtime.kind {
                    let code = u8::try_from(code).unwrap_or(1);
                    return ExitCode::from(code);
                }
            }
            eprint!("{}", error.render(path, &source));
            ExitCode::from(1)
        }
    }
}

fn repl() -> ExitCode {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    let mut session = Session::with_output(Output::Inherit);
    let mut failed = false;
    loop {
        write!(stdout, "> ").ok();
        let _ = stdout.flush();
        let Some(source) = read_entry(&stdin) else {
            break;
        };
        if source.trim().is_empty() {
            continue;
        }
        match session.eval(&source) {
            Ok(Value::Unit) => {}
            Ok(value) => {
                println!("{value}");
            }
            Err(error) => {
                failed = true;
                eprint!("{}", error.render("<repl>", &source));
            }
        }
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn read_entry(stdin: &io::Stdin) -> Option<String> {
    let mut entry = String::new();
    let mut line = String::new();
    let mut reader = stdin.lock();
    loop {
        line.clear();
        let read = reader.read_line(&mut line).ok()?;
        if read == 0 {
            if entry.is_empty() {
                return None;
            }
            return Some(entry);
        }
        entry.push_str(&line);
        if entry_complete(&entry) {
            return Some(entry);
        }
    }
}

/// An entry is ready when it parses, or when the failure is a finished
/// mistake rather than an unclosed string, bracket, or clause.
fn entry_complete(source: &str) -> bool {
    if source.trim().is_empty() {
        return true;
    }
    match jtminus_syntax::parse(source) {
        Ok(_) => true,
        Err(error) => {
            let message = error.message.as_str();
            !(message == "unterminated string"
                || message == "unterminated interpolation"
                || message.starts_with("expected `.")
                || message == "expected `)`"
                || message == "expected `]`")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_line_is_complete_and_an_open_brace_is_not() {
        assert!(entry_complete("1 + 2\n"));
        assert!(!entry_complete("task f ().\n"));
        assert!(entry_complete("task f ().\n  a + b\n.f\n"));
        assert!(!entry_complete("\"hi\n"));
        assert!(entry_complete("note still open\n1\n"));
        assert!(entry_complete(".ask\n"));
        assert!(entry_complete(")\n"));
        assert!(!entry_complete("(1 + 2\n"));
    }
}

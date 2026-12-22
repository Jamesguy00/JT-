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
mod playground;

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        None => repl(),
        Some("run") => run_command(args.next(), args.collect()),
        Some("check") => file_command(args.next(), args.next(), false),
        Some("test") => test_command(args.next(), args.collect()),
        Some("fmt") => fmt_command(args.next(), args.next()),
        Some("lsp") => lsp_command(args.next()),
        Some("new") => new_command(args.next(), args.next()),
        Some("add") => add_command(args.next(), args.next()),
        Some("build") => build_command(args.next()),
        Some("lint") => lint_command(args.next(), args.next()),
        Some("doc") => doc_command(args.next(), args.next()),
        Some("debug") => debug_command(args.next(), args.collect()),
        Some("playground") => playground::serve(args.next(), args.next()),
        Some("bench") => bench_command(args.next()),
        Some("explain") => explain_command(args.next(), args.next()),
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
    eprintln!("       jtminus lint <file.jtm>");
    eprintln!("       jtminus doc <file.jtm>");
    eprintln!("       jtminus debug <file.jtm>");
    eprintln!("       jtminus playground [port]");
    eprintln!("       jtminus bench");
    eprintln!("       jtminus explain <code>");
    eprintln!("       jtminus new <name>");
    eprintln!("       jtminus add <path>");
    eprintln!("       jtminus build");
    eprintln!("       jtminus lsp");
    eprintln!("       jtminus --version");
    eprintln!("       jtminus update");
    eprintln!("       jtminus uninstall");
}

fn new_command(name: Option<String>, extra: Option<String>) -> ExitCode {
    let Some(name) = name else {
        usage();
        return ExitCode::from(2);
    };
    if extra.is_some() || name.contains(['/', '\\']) || name.is_empty() {
        usage();
        return ExitCode::from(2);
    }
    let root = PathBuf::from(&name);
    if root.exists() {
        eprintln!("error: {name} already exists");
        return ExitCode::from(1);
    }
    if let Err(error) = fs::create_dir(&root) {
        eprintln!("error: could not create {name}: {error}");
        return ExitCode::from(1);
    }
    let manifest = format!("name {name}\nmain main.jtm\n");
    let source = "show \"hello\".\n";
    if fs::write(root.join("jt.pkg"), manifest).is_err()
        || fs::write(root.join("main.jtm"), source).is_err()
    {
        eprintln!("error: could not write the new project");
        return ExitCode::from(1);
    }
    println!("created {name}");
    ExitCode::SUCCESS
}

fn add_command(path: Option<String>, extra: Option<String>) -> ExitCode {
    let Some(path) = path else {
        usage();
        return ExitCode::from(2);
    };
    if extra.is_some() {
        usage();
        return ExitCode::from(2);
    }
    let manifest = PathBuf::from("jt.pkg");
    let Ok(mut text) = fs::read_to_string(&manifest) else {
        eprintln!("error: no jt.pkg in this directory");
        return ExitCode::from(1);
    };
    let alias = Path::new(&path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("pkg");
    if text
        .lines()
        .any(|line| line.trim() == format!("depend {alias} {path}"))
    {
        println!("already added {alias}");
        return ExitCode::SUCCESS;
    }
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("depend {alias} {path}\n"));
    if let Err(error) = fs::write(&manifest, text) {
        eprintln!("error: could not write jt.pkg: {error}");
        return ExitCode::from(1);
    }
    println!("added {alias}");
    ExitCode::SUCCESS
}

fn build_command(extra: Option<String>) -> ExitCode {
    if extra.is_some() {
        usage();
        return ExitCode::from(2);
    }
    let Ok(text) = fs::read_to_string("jt.pkg") else {
        eprintln!("error: no jt.pkg in this directory");
        return ExitCode::from(1);
    };
    let main = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("main "))
        .unwrap_or("main.jtm")
        .trim();
    check_file(main)
}

fn lint_command(path: Option<String>, extra: Option<String>) -> ExitCode {
    let Some(path) = path else {
        usage();
        return ExitCode::from(2);
    };
    if extra.is_some() {
        usage();
        return ExitCode::from(2);
    }
    let checked = check_file(&path);
    if checked != ExitCode::SUCCESS {
        return checked;
    }
    let Ok(source) = fs::read_to_string(&path) else {
        return ExitCode::from(1);
    };
    let mut warnings = Vec::new();
    let mut offset = 0u32;
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("hold ") {
            let name = rest.split([' ', ':', '=']).next().unwrap_or("").trim();
            if !name.is_empty() && name != "_" {
                let uses = source
                    .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                    .filter(|word| *word == name)
                    .count();
                if uses <= 1 {
                    let start = offset + line.find(name).unwrap_or(0) as u32;
                    warnings.push(Diagnostic::warning(
                        jtminus_syntax::Span::new(start, start + name.len() as u32),
                        format!("`{name}` is never used"),
                    ));
                }
            }
        }
        offset += line.len() as u32 + 1;
    }
    let warned = !warnings.is_empty();
    if warned {
        eprint!("{}", render(&path, &source, &warnings));
    }
    if warned {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn doc_command(path: Option<String>, extra: Option<String>) -> ExitCode {
    let Some(path) = path else {
        usage();
        return ExitCode::from(2);
    };
    if extra.is_some() {
        usage();
        return ExitCode::from(2);
    }
    let Ok(source) = fs::read_to_string(&path) else {
        eprintln!("error: could not read {path}");
        return ExitCode::from(1);
    };
    let Ok(ast) = jtminus_syntax::parse(&source) else {
        return check_file(&path);
    };
    println!("# {path}");
    println!();
    let lines: Vec<&str> = source.lines().collect();
    for function in &ast.functions {
        let line = jtminus_syntax::LineMap::new(&source)
            .line_col(function.name_span.start)
            .0 as usize;
        let mut notes = Vec::new();
        let mut cursor = line.saturating_sub(1);
        while cursor > 0 {
            cursor -= 1;
            let text = lines.get(cursor).map(|line| line.trim()).unwrap_or("");
            if let Some(note) = text.strip_prefix("note ") {
                notes.push(note.to_string());
            } else if text.is_empty() {
                continue;
            } else {
                break;
            }
        }
        notes.reverse();
        print!("## {}", function.name);
        if !function.params.is_empty() {
            let names: Vec<&str> = function
                .params
                .iter()
                .map(|param| param.name.as_str())
                .collect();
            print!(" ({})", names.join(", "));
        }
        println!();
        println!();
        for note in notes {
            println!("{note}");
            println!();
        }
    }
    ExitCode::SUCCESS
}

fn debug_command(path: Option<String>, rest: Vec<String>) -> ExitCode {
    let Some(path) = path else {
        usage();
        return ExitCode::from(2);
    };
    // The virtual machines print `trace name` when this variable is set.
    env::set_var("JTMINUS_TRACE", "1");
    let args = if rest.first().map(String::as_str) == Some("--") {
        rest.into_iter().skip(1).collect()
    } else {
        rest
    };
    run_file(&path, args)
}

fn bench_command(extra: Option<String>) -> ExitCode {
    if extra.is_some() {
        usage();
        return ExitCode::from(2);
    }
    // The tree walk uses the native stack. Windows debug builds overflow the
    // default stack on recursive Fibonacci, so the benchmark gets a larger one.
    let worker = std::thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(bench_body);
    match worker.and_then(|thread| {
        thread
            .join()
            .map_err(|_| std::io::Error::other("bench thread"))
    }) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: could not run the benchmark: {error}");
            ExitCode::from(1)
        }
    }
}

fn bench_body() -> ExitCode {
    let cases = [
        (
            "fib",
            "task fib (n).\n  ask n <= 1.\n    n\n  else.\n    fib(n - 1) + fib(n - 2)\n  .ask\n.fib\nshow fib(24).\n",
        ),
        (
            "loop",
            "hold n = 0.\nhold i = 0.\nrepeat while i < 200000.\n  redo n = n + 1.\n  redo i = i + 1.\n.repeat\nshow n.\n",
        ),
        (
            "lists",
            "hold items = list[].\nhold i = 0.\nrepeat while i < 20000.\n  push(items, i).\n  redo i = i + 1.\n.repeat\nshow len(items).\n",
        ),
    ];
    println!("case bytecode_ms tree_ms");
    for (name, source) in cases {
        let bytecode = time_source(source, false);
        let tree = time_source(source, true);
        match (bytecode, tree) {
            (Ok(bytecode_ms), Ok(tree_ms)) => {
                println!("{name} {bytecode_ms:.1} {tree_ms:.1}");
            }
            (Err(error), _) | (_, Err(error)) => {
                eprintln!("error: benchmark {name} failed: {error}");
                return ExitCode::from(1);
            }
        }
    }
    ExitCode::SUCCESS
}

fn time_source(source: &str, tree: bool) -> Result<f64, String> {
    let mut session = if tree {
        Session::with_tree()
    } else {
        Session::new()
    };
    let start = std::time::Instant::now();
    session
        .eval(source)
        .map_err(|error| error.render("bench", source))?;
    Ok(start.elapsed().as_secs_f64() * 1000.0)
}

fn explain_command(code: Option<String>, extra: Option<String>) -> ExitCode {
    let Some(code) = code else {
        usage();
        return ExitCode::from(2);
    };
    if extra.is_some() {
        usage();
        return ExitCode::from(2);
    }
    match jtminus_syntax::explain(&code) {
        Some(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        None => {
            eprintln!("error: unknown code `{code}`");
            ExitCode::from(1)
        }
    }
}

fn beginner() -> bool {
    env::var_os("JTMINUS_BEGINNER").is_some()
}

fn explain_codes(rendered: &str) {
    if !beginner() {
        return;
    }
    let mut seen = Vec::new();
    for part in rendered.split("error[").skip(1) {
        let Some(code) = part.split(']').next() else {
            continue;
        };
        if seen.iter().any(|found| found == code) {
            continue;
        }
        seen.push(code.to_string());
        if let Some(text) = jtminus_syntax::explain(code) {
            eprintln!("{text}");
        }
    }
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
            let rendered = error.render(path, &source);
            eprint!("{rendered}");
            explain_codes(&rendered);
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
            let rendered = error.render(path, &source);
            eprint!("{rendered}");
            explain_codes(&rendered);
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

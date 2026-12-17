use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn jtminus(args: &[&str], stdin: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_jtminus"));
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command.spawn().expect("spawn jtminus");
    if let Some(input) = stdin {
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input.as_bytes())
            .expect("write stdin");
    }
    child.wait_with_output().expect("wait")
}

fn example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("utf-8")
}

#[test]
fn runs_arithmetic_and_fibonacci() {
    let arithmetic = jtminus(&["run", example("arithmetic.jtm").to_str().unwrap()], None);
    assert!(arithmetic.status.success());
    assert_eq!(text(&arithmetic.stdout), "42\n64\n84\n1\n");
    assert!(text(&arithmetic.stderr).is_empty());

    let fibonacci = jtminus(&["run", example("fibonacci.jtm").to_str().unwrap()], None);
    assert!(fibonacci.status.success());
    assert_eq!(text(&fibonacci.stdout), "55\n");
}

#[test]
fn runs_words() {
    let words = jtminus(&["run", example("words.jtm").to_str().unwrap()], None);
    assert!(words.status.success(), "{}", text(&words.stderr));
    assert_eq!(text(&words.stdout), "one two two\ntrue\nSome(2)\n2\n");
    assert!(text(&words.stderr).is_empty());
}

#[test]
fn runs_files() {
    let files = jtminus(&["run", example("files.jtm").to_str().unwrap()], None);
    assert!(files.status.success(), "{}", text(&files.stderr));
    assert_eq!(text(&files.stdout), "1\nmissing\n");
    assert!(text(&files.stderr).is_empty());
}

#[test]
fn runs_sieve() {
    let sieve = jtminus(&["run", example("sieve.jtm").to_str().unwrap()], None);
    assert!(sieve.status.success(), "{}", text(&sieve.stderr));
    assert_eq!(text(&sieve.stdout), "10\n2\n29\n");
    assert!(text(&sieve.stderr).is_empty());
}

#[test]
fn runs_import() {
    let imported = jtminus(&["run", example("import.jtm").to_str().unwrap()], None);
    assert!(imported.status.success(), "{}", text(&imported.stderr));
    assert_eq!(text(&imported.stdout), "36\n");
    assert!(text(&imported.stderr).is_empty());
}

#[test]
fn runs_shapes() {
    let shapes = jtminus(&["run", example("shapes.jtm").to_str().unwrap()], None);
    assert!(shapes.status.success());
    assert_eq!(text(&shapes.stdout), "25\n9\n10\n");
    assert!(text(&shapes.stderr).is_empty());
}

#[test]
fn reports_division_by_zero_from_a_file() {
    let output = jtminus(&["run", example("error.jtm").to_str().unwrap()], None);
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("division by zero"));
    assert!(stderr.contains("1 / 0"));
    assert!(stderr.contains("^"));
}

#[test]
fn reports_an_undefined_variable_with_a_snippet() {
    let path = std::env::temp_dir().join("jtminus-undefined.jtm");
    fs::write(&path, "print(nope);\n").unwrap();
    let output = jtminus(&["run", path.to_str().unwrap()], None);
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("undefined variable `nope`"));
    assert!(stderr.contains("print(nope);"));
}

#[test]
fn repl_keeps_state_and_prompts_with_a_greater_than() {
    let output = jtminus(
        &[],
        Some("1 + 2\nlet x = 10;\nx\nfn add(a, b) {\n  a + b\n}\nadd(20, 22)\n"),
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "> 3\n> > 10\n> > 42\n> ");
    assert!(text(&output.stderr).is_empty());
}

#[test]
fn repl_continues_after_a_syntax_error() {
    let output = jtminus(&[], Some("let =\n1 + 2\n"));
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(text(&output.stdout), "> > 3\n> ");
    assert!(text(&output.stderr).contains("expected binding name"));
}

#[test]
fn check_reports_a_type_error_without_running() {
    let path = std::env::temp_dir().join(format!("jtminus-check-{}.jtm", std::process::id()));
    fs::write(&path, "print(1);\nlet n: int = true;\n").unwrap();
    let output = jtminus(&["check", path.to_str().unwrap()], None);
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains("type error"));
    assert!(text(&output.stdout).is_empty());
    let words = jtminus(&["check", example("words.jtm").to_str().unwrap()], None);
    assert!(words.status.success(), "{}", text(&words.stderr));
    assert!(text(&words.stdout).is_empty());
    assert!(text(&words.stderr).is_empty());
    let _ = fs::remove_file(path);
}

#[test]
fn rejects_unknown_arguments() {
    let output = jtminus(&["nope"], None);
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stderr).contains("usage: jtminus run <file.jtm>"));
}

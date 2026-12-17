use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn jtplus(args: &[&str], stdin: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_jtplus"));
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = command.spawn().expect("spawn jtplus");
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
    let arithmetic = jtplus(&["run", example("arithmetic.jtp").to_str().unwrap()], None);
    assert!(arithmetic.status.success());
    assert_eq!(text(&arithmetic.stdout), "42\n64\n84\n1\n");
    assert!(text(&arithmetic.stderr).is_empty());

    let fibonacci = jtplus(&["run", example("fibonacci.jtp").to_str().unwrap()], None);
    assert!(fibonacci.status.success());
    assert_eq!(text(&fibonacci.stdout), "55\n");
}

#[test]
fn reports_division_by_zero_from_a_file() {
    let output = jtplus(&["run", example("error.jtp").to_str().unwrap()], None);
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("division by zero"));
    assert!(stderr.contains("1 / 0"));
    assert!(stderr.contains("^"));
}

#[test]
fn reports_an_undefined_variable_with_a_snippet() {
    let path = std::env::temp_dir().join("jtplus-undefined-fa89.jtp");
    fs::write(&path, "print(nope);\n").unwrap();
    let output = jtplus(&["run", path.to_str().unwrap()], None);
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("undefined variable `nope`"));
    assert!(stderr.contains("print(nope);"));
}

#[test]
fn repl_keeps_state_and_prompts_with_a_greater_than() {
    let output = jtplus(
        &[],
        Some("1 + 2\nlet x = 10;\nx\nfn add(a, b) {\n  a + b\n}\nadd(20, 22)\n"),
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "> 3\n> > 10\n> > 42\n> ");
    assert!(text(&output.stderr).is_empty());
}

#[test]
fn repl_continues_after_a_syntax_error() {
    let output = jtplus(&[], Some("let =\n1 + 2\n"));
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(text(&output.stdout), "> > 3\n> ");
    assert!(text(&output.stderr).contains("expected binding name"));
}

#[test]
fn rejects_unknown_arguments() {
    let output = jtplus(&["nope"], None);
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stderr).contains("usage: jtplus run <file.jtp>"));
}

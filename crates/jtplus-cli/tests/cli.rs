use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn jtplus() -> Command {
    Command::new(env!("CARGO_BIN_EXE_jtplus"))
}

fn write_temp(name: &str, source: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("jtplus-{name}-{}.jt", std::process::id()));
    fs::write(&path, source).expect("write temp program");
    path
}

#[test]
fn run_hello_example() {
    let hello = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello.jt");
    let output = jtplus()
        .args(["run", hello.to_str().expect("utf-8 path")])
        .output()
        .expect("spawn");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).expect("utf-8"),
        "hello, JT+\n42\n"
    );
}

#[test]
fn check_reports_an_undefined_variable() {
    let path = write_temp("undefined", "fn main() {\n  print(nope);\n}\n");
    let output = jtplus()
        .args(["check", path.to_str().expect("utf-8 path")])
        .output()
        .expect("spawn");
    let _ = fs::remove_file(&path);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).expect("utf-8");
    assert!(stderr.contains("undefined variable `nope`"), "{stderr}");
    assert!(stderr.contains("print(nope);"), "{stderr}");
}

#[test]
fn usage_without_a_file() {
    let output = jtplus().arg("run").output().expect("spawn");
    assert_eq!(output.status.code(), Some(2));
}

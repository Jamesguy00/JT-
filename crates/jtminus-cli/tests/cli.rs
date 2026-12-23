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
fn selfhost_matches_the_rust_engine() {
    let compiler = example("selfhost.jtm");
    for name in ["arithmetic.jtm", "fibonacci.jtm", "loops.jtm", "arrays.jtm"] {
        let rust = jtminus(&["run", example(name).to_str().unwrap()], None);
        let hosted = jtminus(&["run", compiler.to_str().unwrap(), "--", name], None);
        assert!(rust.status.success(), "{}", text(&rust.stderr));
        assert!(hosted.status.success(), "{}", text(&hosted.stderr));
        assert_eq!(
            text(&hosted.stdout).trim_end(),
            text(&rust.stdout).trim_end(),
            "{name}"
        );
    }
    let boot = jtminus(
        &["run", compiler.to_str().unwrap(), "--", "selfhost.jtm"],
        None,
    );
    assert!(boot.status.success(), "{}", text(&boot.stderr));
    assert_eq!(text(&boot.stdout), "42\n42\n");
    let again = jtminus(
        &["run", compiler.to_str().unwrap(), "--", "selfhost.jtm"],
        None,
    );
    assert!(again.status.success(), "{}", text(&again.stderr));
    assert_eq!(text(&again.stdout), text(&boot.stdout));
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
fn runs_the_standard_library_and_the_tool() {
    let library = jtminus(&["run", example("library.jtm").to_str().unwrap()], None);
    assert!(library.status.success(), "{}", text(&library.stderr));
    assert_eq!(
        text(&library.stdout),
        "one bird\nlist[1, 2, 3]\nlist[1, 2, 3]\n6\n1970-01-01T00:00:00.000Z\nba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\naGk=\nyes\na,b\n"
    );

    let tool = jtminus(&["run", example("tool.jtm").to_str().unwrap()], None);
    assert!(tool.status.success(), "{}", text(&tool.stderr));
    assert_eq!(text(&tool.stdout), "tool\n");
    assert!(text(&tool.stderr).contains("info: walking files"));

    let echoed = jtminus(
        &[
            "run",
            example("tool.jtm").to_str().unwrap(),
            "--",
            "echo",
            "hi",
        ],
        Some("there\n"),
    );
    assert!(echoed.status.success(), "{}", text(&echoed.stderr));
    assert_eq!(text(&echoed.stdout), "echo hi\nthere\n");

    let suite = jtminus(&["test", example("tool.jtm").to_str().unwrap()], None);
    assert!(suite.status.success(), "{}", text(&suite.stderr));
    let stdout = text(&suite.stdout);
    assert!(stdout.contains("ok test_replace_and_sort"), "{stdout}");
    assert!(stdout.contains("ok test_count_dir"), "{stdout}");
    assert!(stdout.contains("skip test_skip_stdin"), "{stdout}");
    assert!(stdout.contains("3 passed, 0 failed, 1 skipped"), "{stdout}");
}

#[test]
fn runs_words() {
    let words = jtminus(&["run", example("words.jtm").to_str().unwrap()], None);
    assert!(words.status.success(), "{}", text(&words.stderr));
    assert_eq!(text(&words.stdout), "one two two\nyes\ngot of 2\n2\n");
    assert!(text(&words.stderr).is_empty());
}

#[test]
fn runs_files() {
    let files = jtminus(&["run", example("files.jtm").to_str().unwrap()], None);
    assert!(files.status.success(), "{}", text(&files.stderr));
    assert_eq!(text(&files.stdout), "3\nmissing\n");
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
    fs::write(&path, "show nope.").unwrap();
    let output = jtminus(&["run", path.to_str().unwrap()], None);
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr);
    assert!(stderr.contains("undefined variable `nope`"));
    assert!(stderr.contains("show nope."));
}

#[test]
fn repl_keeps_state_and_prompts_with_a_greater_than() {
    let output = jtminus(
        &[],
        Some(
            r#"1 + 2
hold x = 10.
x
task add (a, b).
  a + b
.add
add(20, 22)"#,
        ),
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "> 3\n> > 10\n> > 42\n> ");
    assert!(text(&output.stderr).is_empty());
}

#[test]
fn repl_continues_after_a_syntax_error() {
    let output = jtminus(&[], Some("hold =\n1 + 2\n"));
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(text(&output.stdout), "> > 3\n> ");
    assert!(text(&output.stderr).contains("expected binding name"));
}

#[test]
fn check_reports_a_type_error_without_running() {
    let path = std::env::temp_dir().join(format!("jtminus-check-{}.jtm", std::process::id()));
    fs::write(
        &path,
        r#"show 1.
hold n: whole = yes."#,
    )
    .unwrap();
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
fn runs_tests_and_formats_a_file() {
    let suite = jtminus(&["test", example("tests.jtm").to_str().unwrap()], None);
    assert!(suite.status.success(), "{}", text(&suite.stderr));
    assert_eq!(
        text(&suite.stdout),
        "ok test_add\nok test_trim\n2 passed, 0 failed\n"
    );
    let quiet = jtminus(&["run", example("tests.jtm").to_str().unwrap()], None);
    assert!(quiet.status.success(), "{}", text(&quiet.stderr));
    assert!(text(&quiet.stdout).is_empty());

    let path =
        std::env::temp_dir().join(format!("jtminus-failing-tests-{}.jtm", std::process::id()));
    fs::write(
        &path,
        r#"task test_bad ().
  assert(no).
.test_bad
task test_ok ().
  assert(yes).
.test_ok"#,
    )
    .unwrap();
    let failing = jtminus(&["test", path.to_str().unwrap()], None);
    assert_eq!(failing.status.code(), Some(1));
    let stdout = text(&failing.stdout);
    assert!(stdout.contains("fail test_bad"), "{stdout}");
    assert!(stdout.contains("ok test_ok"), "{stdout}");
    assert!(stdout.contains("1 passed, 1 failed"), "{stdout}");
    assert!(text(&failing.stderr).contains("assertion failed"));

    let messy = std::env::temp_dir().join(format!("jtminus-fmt-{}.jtm", std::process::id()));
    fs::write(
        &messy,
        r#"note keep me
hold n = 1 + 2 * 3.
show n."#,
    )
    .unwrap();
    let formatted = jtminus(&["fmt", messy.to_str().unwrap()], None);
    assert!(formatted.status.success(), "{}", text(&formatted.stderr));
    let body = fs::read_to_string(&messy).unwrap();
    assert!(body.contains("note keep me"), "{body}");
    assert!(body.contains("1 + 2 * 3"), "{body}");
    let again = jtminus(&["fmt", messy.to_str().unwrap()], None);
    assert!(again.status.success(), "{}", text(&again.stderr));
    assert_eq!(fs::read_to_string(&messy).unwrap(), body);
    let ran = jtminus(&["run", messy.to_str().unwrap()], None);
    assert!(ran.status.success(), "{}", text(&ran.stderr));
    assert_eq!(text(&ran.stdout), "7\n");
    let _ = fs::remove_file(&path);
    let _ = fs::remove_file(&messy);
}

fn lsp_frame(json: &str) -> String {
    format!("Content-Length: {}\r\n\r\n{json}", json.len())
}

#[test]
fn serves_diagnostics_over_lsp() {
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    let open = r#"{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":"file:///tmp/bad.jtm","languageId":"jtminus","version":1,"text":"hold n: whole = yes.\n"}}}"#;
    let hover = r#"{"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///tmp/bad.jtm"},"position":{"line":0,"character":16}}}"#;
    let change = r#"{"jsonrpc":"2.0","method":"textDocument/didChange","params":{"textDocument":{"uri":"file:///tmp/bad.jtm"},"contentChanges":[{"text":"hold n = 1.\n"}]}}"#;
    let hover_clean = r#"{"jsonrpc":"2.0","id":4,"method":"textDocument/hover","params":{"textDocument":{"uri":"file:///tmp/bad.jtm"},"position":{"line":0,"character":0}}}"#;
    let shutdown = r#"{"jsonrpc":"2.0","id":3,"method":"shutdown"}"#;
    let exit = r#"{"jsonrpc":"2.0","method":"exit"}"#;
    let mut stdin = String::new();
    for message in [init, open, hover, change, hover_clean, shutdown, exit] {
        stdin.push_str(&lsp_frame(message));
    }
    let output = jtminus(&["lsp"], Some(&stdin));
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(text(&output.stderr).is_empty());
    let stdout = text(&output.stdout);
    assert!(stdout.contains("\"textDocumentSync\":1"), "{stdout}");
    assert!(stdout.contains("\"hoverProvider\":true"), "{stdout}");
    assert!(
        stdout.contains("textDocument/publishDiagnostics"),
        "{stdout}"
    );
    assert!(stdout.contains("type error"), "{stdout}");
    assert!(stdout.contains("help:"), "{stdout}");
    assert!(stdout.contains("\"id\":2"), "{stdout}");
    assert!(
        stdout.contains("\"contents\":{\"kind\":\"plaintext\",\"value\":\"type error"),
        "{stdout}"
    );
    assert!(stdout.contains("\"diagnostics\":[]"), "{stdout}");
    assert!(stdout.contains("\"id\":4,\"result\":null"), "{stdout}");
    assert!(stdout.contains("\"id\":3,\"result\":null"), "{stdout}");
}

#[test]
fn runs_the_tiny_language() {
    let tested = jtminus(&["test", example("tiny.jtm").to_str().unwrap()], None);
    assert!(tested.status.success(), "{}", text(&tested.stderr));
    let stdout = text(&tested.stdout);
    assert!(stdout.contains("ok test_sample_file"), "{stdout}");
    assert!(stdout.contains("14 passed, 0 failed"), "{stdout}");
    let ran = jtminus(&["run", example("tiny_run.jtm").to_str().unwrap()], None);
    assert!(ran.status.success(), "{}", text(&ran.stderr));
    assert_eq!(text(&ran.stdout), "64\n");
    let quiet = jtminus(&["run", example("tiny.jtm").to_str().unwrap()], None);
    assert!(quiet.status.success(), "{}", text(&quiet.stderr));
    assert!(text(&quiet.stdout).is_empty());
}

#[test]
fn reports_version_update_and_uninstall() {
    let version = jtminus(&["--version"], None);
    assert!(version.status.success(), "{}", text(&version.stderr));
    assert_eq!(text(&version.stdout), "jtminus 1.0.0\n");

    let mut update = Command::new(env!("CARGO_BIN_EXE_jtminus"));
    let update = update
        .arg("update")
        .env("JTMINUS_UPDATE_DRY_RUN", "1")
        .output()
        .expect("update");
    assert!(update.status.success(), "{}", text(&update.stderr));
    let update_out = text(&update.stdout);
    assert!(
        update_out.contains("https://raw.githubusercontent.com/Jamesguy00/JT-/main/install.sh"),
        "{update_out}"
    );

    let path = std::env::temp_dir().join(format!("jtminus-uninstall-{}", std::process::id()));
    fs::write(&path, b"not-the-real-binary").unwrap();
    let removed = Command::new(env!("CARGO_BIN_EXE_jtminus"))
        .arg("uninstall")
        .env("JTMINUS_UNINSTALL_PATH", &path)
        .output()
        .expect("uninstall");
    assert!(removed.status.success(), "{}", text(&removed.stderr));
    assert!(
        text(&removed.stdout).contains("Removed "),
        "{}",
        text(&removed.stdout)
    );
    assert!(!path.exists());
}

#[test]
fn creates_a_project_adds_a_package_and_writes_docs() {
    let root = std::env::temp_dir().join(format!("jtminus-phase3-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir(&root).unwrap();
    let bin = env!("CARGO_BIN_EXE_jtminus");
    let created = Command::new(bin)
        .current_dir(&root)
        .args(["new", "demo"])
        .output()
        .unwrap();
    assert!(created.status.success(), "{}", text(&created.stderr));
    assert!(root.join("demo/jt.pkg").is_file());
    assert!(root.join("demo/main.jtm").is_file());

    let pkg = root.join("greet");
    fs::create_dir(&pkg).unwrap();
    fs::write(pkg.join("jt.pkg"), "name greet\nmain main.jtm\n").unwrap();
    fs::write(
        pkg.join("main.jtm"),
        "shared task hello () text.\n  yield \"hi\".\n.hello\n",
    )
    .unwrap();
    let added = Command::new(bin)
        .current_dir(root.join("demo"))
        .args(["add", "../greet"])
        .output()
        .unwrap();
    assert!(added.status.success(), "{}", text(&added.stderr));
    fs::write(
        root.join("demo/main.jtm"),
        "open \"greet\".\nshow hello().\n",
    )
    .unwrap();
    let built = Command::new(bin)
        .current_dir(root.join("demo"))
        .arg("build")
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", text(&built.stderr));
    let ran = Command::new(bin)
        .current_dir(root.join("demo"))
        .args(["run", "main.jtm"])
        .output()
        .unwrap();
    assert!(ran.status.success(), "{}", text(&ran.stderr));
    assert_eq!(text(&ran.stdout), "hi\n");

    fs::write(
        root.join("demo/main.jtm"),
        "note Says hello.\ntask hello ().\n  show \"hi\".\n.hello\nhold unused = 1.\nhello().\n",
    )
    .unwrap();
    let docs = Command::new(bin)
        .current_dir(root.join("demo"))
        .args(["doc", "main.jtm"])
        .output()
        .unwrap();
    assert!(docs.status.success(), "{}", text(&docs.stderr));
    let doc_text = text(&docs.stdout);
    assert!(doc_text.contains("## hello"), "{doc_text}");
    assert!(doc_text.contains("Says hello."), "{doc_text}");
    let lint = Command::new(bin)
        .current_dir(root.join("demo"))
        .args(["lint", "main.jtm"])
        .output()
        .unwrap();
    assert_eq!(lint.status.code(), Some(1));
    assert!(text(&lint.stderr).contains("unused"));
    let debug = Command::new(bin)
        .current_dir(root.join("demo"))
        .args(["debug", "main.jtm"])
        .output()
        .unwrap();
    assert!(
        text(&debug.stderr).contains("trace hello"),
        "{}",
        text(&debug.stderr)
    );
    let formatted = Command::new(bin)
        .current_dir(root.join("demo"))
        .args(["fmt", "main.jtm"])
        .output()
        .unwrap();
    assert!(formatted.status.success(), "{}", text(&formatted.stderr));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn playground_runs_a_program() {
    let bin = env!("CARGO_BIN_EXE_jtminus");
    let port = 18000 + (std::process::id() % 1000) as u16;
    let mut child = Command::new(bin)
        .args(["playground", &port.to_string()])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = false;
    for _ in 0..50 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            ready = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(ready, "playground did not start");
    let page = http_get(port, "/");
    assert!(page.contains("JT- playground"), "{page}");
    let ran = http_post(port, "/run", "show \"hello\".\n");
    assert!(ran.contains("hello"), "{ran}");
    let _ = child.kill();
    let _ = child.wait();
}

fn http_get(port: u16, path: &str) -> String {
    http_exchange(
        port,
        &format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"),
    )
}

fn http_post(port: u16, path: &str, body: &str) -> String {
    http_exchange(
        port,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    )
}

fn http_exchange(port: u16, request: &str) -> String {
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

#[test]
fn bench_prints_bytecode_and_tree_times() {
    let output = jtminus(&["bench"], None);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let stdout = text(&output.stdout);
    assert!(stdout.contains("case bytecode_ms tree_ms"), "{stdout}");
    assert!(stdout.contains("fib "), "{stdout}");
    assert!(stdout.contains("loop "), "{stdout}");
    assert!(stdout.contains("lists "), "{stdout}");
}

#[test]
fn explain_and_beginner_mode_and_exercises() {
    let explained = jtminus(&["explain", "E0101"], None);
    assert!(explained.status.success(), "{}", text(&explained.stderr));
    assert!(text(&explained.stdout).contains("E0101"));

    let path = std::env::temp_dir().join("jtminus-two-syntax.jtm");
    fs::write(&path, "hold n =\nhold m =\n").unwrap();
    let checked = jtminus(&["check", path.to_str().unwrap()], None);
    assert_eq!(checked.status.code(), Some(1));
    let stderr = text(&checked.stderr);
    assert!(stderr.contains("E0001"), "{stderr}");
    assert!(stderr.matches("error[").count() >= 2, "{stderr}");

    let mut beginner = Command::new(env!("CARGO_BIN_EXE_jtminus"));
    let bad = std::env::temp_dir().join("jtminus-beginner.jtm");
    fs::write(&bad, "show missing.\n").unwrap();
    let output = beginner
        .env("JTMINUS_BEGINNER", "1")
        .args(["check", bad.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        text(&output.stderr).contains("E0101 means"),
        "{}",
        text(&output.stderr)
    );

    let hello = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../exercises/hello.jtm");
    let tested = jtminus(&["test", hello.to_str().unwrap()], None);
    assert!(tested.status.success(), "{}", text(&tested.stderr));
    assert!(text(&tested.stdout).contains("1 passed"));
}

#[test]
fn json_round_trip() {
    let path = std::env::temp_dir().join("jtminus-json.jtm");
    fs::write(
        &path,
        "hold body = to_json(table[\"n\": \"2\"]).\nshow body.\npick json_get(body, \"n\").\n  case done of text.\n    show text.\n  case stuck of problem.\n    show problem.\n.pick\n",
    )
    .unwrap();
    let output = jtminus(&["run", path.to_str().unwrap()], None);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "{\"n\":\"2\"}\n2\n");
}

#[test]
fn apps_example_uses_sqlite_and_config() {
    let output = jtminus(&["run", example("apps.jtm").to_str().unwrap()], None);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let stdout = text(&output.stdout);
    assert!(stdout.contains("ready"), "{stdout}");
    assert!(stdout.contains("closed"), "{stdout}");
    assert!(stdout.contains("{\"name\":\"jt\"}"), "{stdout}");
    assert!(stdout.contains("later"), "{stdout}");
    assert!(stdout.contains("yes"), "{stdout}");
}

#[test]
fn chat_server_answers_a_prompt() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut child = Command::new(env!("CARGO_BIN_EXE_jtminus"))
        .args([
            "run",
            example("chat.jtm").to_str().unwrap(),
            "--",
            "serve",
            &port.to_string(),
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut body = String::new();
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        if let Ok(mut stream) = std::net::TcpStream::connect(("127.0.0.1", port)) {
            use std::io::{Read, Write};
            let request = "POST /ask HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 5\r\n\r\nhello";
            stream.write_all(request.as_bytes()).unwrap();
            stream.read_to_string(&mut body).unwrap();
            break;
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    assert!(body.contains("hello"), "{body}");
}

#[test]
fn http_client_reads_a_local_server() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        use std::io::{Read, Write};
        let mut buf = [0u8; 512];
        let _ = stream.read(&mut buf);
        let body = "pong";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    let path = std::env::temp_dir().join("jtminus-http.jtm");
    fs::write(
        &path,
        format!(
            "pick http_get(\"http://127.0.0.1:{port}/\").\n  case done of text.\n    show text.\n  case stuck of problem.\n    show problem.\n.pick\n"
        ),
    )
    .unwrap();
    let output = jtminus(&["run", path.to_str().unwrap()], None);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(
        text(&output.stdout).contains("pong"),
        "{}",
        text(&output.stdout)
    );
}

#[test]
fn model_reply_reads_the_configured_server() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        use std::io::{Read, Write};
        let mut buf = [0u8; 2048];
        let _ = stream.read(&mut buf);
        let body = "{\"choices\":[{\"message\":{\"content\":\"hi\"}}]}";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    let path = std::env::temp_dir().join("jtminus-model.jtm");
    fs::write(
        &path,
        "pick model_reply(\"hello\").\n  case done of text.\n    show text.\n  case stuck of problem.\n    show problem.\n.pick\n",
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_jtminus"));
    let output = command
        .env("JTMINUS_MODEL_URL", format!("http://127.0.0.1:{port}/v1"))
        .env("JTMINUS_MODEL_KEY", "test-key")
        .args(["run", path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "hi\n");
}

#[test]
fn chat_reads_a_streamed_model_reply() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        use std::io::{Read, Write};
        let mut buf = [0u8; 2048];
        let _ = stream.read(&mut buf);
        let events = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"strea\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"med\"}}]}\n\n",
            "data: [DONE]\n\n",
        );
        let mut body = String::new();
        for piece in events.as_bytes().chunks(17) {
            body.push_str(&format!("{:x}\r\n", piece.len()));
            body.push_str(&String::from_utf8_lossy(piece));
            body.push_str("\r\n");
        }
        body.push_str("0\r\n\r\n");
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{body}"
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    let mut command = Command::new(env!("CARGO_BIN_EXE_jtminus"));
    let output = command
        .env("JTMINUS_MODEL_URL", format!("http://127.0.0.1:{port}/v1"))
        .env("JTMINUS_MODEL_KEY", "test-key")
        .args(["run", example("chat.jtm").to_str().unwrap(), "--", "hello"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "streamed\n");
}

#[test]
fn postgres_open_reports_a_missing_server() {
    let path = std::env::temp_dir().join("jtminus-pg.jtm");
    fs::write(
        &path,
        "pick pg_open(\"postgres://127.0.0.1:1/none\").\n  case done of _.\n    show \"open\".\n  case stuck of _.\n    show \"stuck\".\n.pick\n",
    )
    .unwrap();
    let output = jtminus(&["run", path.to_str().unwrap()], None);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "stuck\n");
}

#[test]
fn rejects_unknown_arguments() {
    let output = jtminus(&["nope"], None);
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stderr).contains("usage: jtminus run <file.jtm>"));
}

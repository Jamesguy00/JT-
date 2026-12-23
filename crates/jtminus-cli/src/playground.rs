//! A local page that runs a JT- program and shows what it printed.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::ExitCode;

use jtminus_eval::Session;

const PAGE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>JT- playground</title>
<style>
  body { font-family: sans-serif; margin: 2rem; max-width: 48rem; }
  textarea { width: 100%; height: 14rem; font-family: monospace; }
  pre { background: #f4f4f4; padding: 1rem; white-space: pre-wrap; }
  button { margin-top: 0.5rem; }
</style>
</head>
<body>
<h1>JT- playground</h1>
<p>Write a program, then run it. The page stays on this computer.</p>
<textarea id="source">show "hello".
</textarea>
<button id="run">Run</button>
<pre id="out"></pre>
<script>
document.getElementById("run").onclick = async () => {
  const source = document.getElementById("source").value;
  const response = await fetch("/run", { method: "POST", body: source });
  document.getElementById("out").textContent = await response.text();
};
</script>
</body>
</html>
"#;

pub fn serve(port: Option<String>, extra: Option<String>) -> ExitCode {
    if extra.is_some() {
        eprintln!("usage: jtminus playground [port]");
        return ExitCode::from(2);
    }
    let port = match port {
        None => 7373,
        Some(text) => match text.parse::<u16>() {
            Ok(port) => port,
            Err(_) => {
                eprintln!("error: port must be a number from 0 to 65535");
                return ExitCode::from(2);
            }
        },
    };
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("error: could not start the playground: {error}");
            return ExitCode::from(1);
        }
    };
    let bound = listener
        .local_addr()
        .map(|addr| addr.port())
        .unwrap_or(port);
    println!("playground http://127.0.0.1:{bound}");
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            continue;
        };
        let _ = handle(stream);
    }
    ExitCode::SUCCESS
}

fn handle(mut stream: TcpStream) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
        if buf.len() > 1_000_000 {
            break;
        }
    }
    let header_end = buf
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|index| index + 4)
        .unwrap_or(buf.len());
    let header = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = header.lines();
    let request = lines.next().unwrap_or("");
    let mut length = 0usize;
    for line in lines {
        if let Some(value) = line
            .split_once(':')
            .filter(|(name, _)| name.eq_ignore_ascii_case("content-length"))
            .map(|(_, value)| value.trim())
        {
            length = value.parse().unwrap_or(0);
        }
    }
    if length > 1_000_000 {
        return write_response(
            &mut stream,
            "413 Payload Too Large",
            "text/plain",
            "too large",
        );
    }
    let mut body = buf[header_end..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(length);
    if request.starts_with("GET / ") || request.starts_with("GET /HTTP") {
        write_response(&mut stream, "200 OK", "text/html; charset=utf-8", PAGE)
    } else if request.starts_with("POST /run ") {
        let source = String::from_utf8_lossy(&body);
        let output = run_source(&source);
        write_response(&mut stream, "200 OK", "text/plain; charset=utf-8", &output)
    } else {
        write_response(&mut stream, "404 Not Found", "text/plain", "not found")
    }
}

fn run_source(source: &str) -> String {
    let mut session = Session::new();
    match session.eval(source) {
        Ok(_) => {
            let printed = session.output();
            if printed.is_empty() {
                "(no output)\n".to_string()
            } else {
                printed
            }
        }
        Err(error) => error.render("playground", source),
    }
}

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes())
}

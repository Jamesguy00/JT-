//! Networking, storage, and application helpers for Phase 6.
//!
//! Handles live in a process-wide table because both virtual machines rebuild
//! the host on every builtin call. The Wasm build keeps the same names and
//! returns `stuck` for calls that need a native socket or database.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;
use std::io::Write;
#[cfg(not(target_arch = "wasm32"))]
use std::net::{TcpListener, TcpStream};
use std::sync::{Mutex, OnceLock};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

use jtminus_resolve::Builtin;
use jtminus_syntax::Span;

use crate::stdlib::{err, fail, hex_encode, int_at, ok, sha256, text_at};
use crate::{RuntimeError, Value};

pub fn handles(which: Builtin) -> bool {
    matches!(
        which,
        Builtin::TcpListen
            | Builtin::TcpAccept
            | Builtin::TcpConnect
            | Builtin::TcpSend
            | Builtin::TcpRecv
            | Builtin::TcpClose
            | Builtin::HttpGet
            | Builtin::HttpPost
            | Builtin::HttpServe
            | Builtin::HttpNext
            | Builtin::HttpPath
            | Builtin::HttpMethod
            | Builtin::HttpBody
            | Builtin::HttpReply
            | Builtin::HttpOpen
            | Builtin::HttpChunk
            | Builtin::SseNext
            | Builtin::TlsConnect
            | Builtin::TlsSend
            | Builtin::TlsRecv
            | Builtin::TlsClose
            | Builtin::WsConnect
            | Builtin::WsSend
            | Builtin::WsRecv
            | Builtin::WsClose
            | Builtin::WsAccept
            | Builtin::DbOpen
            | Builtin::DbExec
            | Builtin::DbQuery
            | Builtin::DbClose
            | Builtin::PgOpen
            | Builtin::PgExec
            | Builtin::PgQuery
            | Builtin::PgClose
            | Builtin::ModelReply
            | Builtin::ModelStream
            | Builtin::Hmac
            | Builtin::RandomBytes
            | Builtin::SecretHash
            | Builtin::SecretOk
            | Builtin::ConfigRead
            | Builtin::JobPush
            | Builtin::JobPop
            | Builtin::ScreenClear
            | Builtin::ScreenAt
    )
}

pub fn call(
    which: Builtin,
    values: Vec<Value>,
    host: &mut crate::stdlib::Host<'_>,
    span: Span,
) -> Result<Value, RuntimeError> {
    match which {
        Builtin::Hmac => {
            let key = bytes_at(&values, 0, span, "hmac")?;
            let data = bytes_at(&values, 1, span, "hmac")?;
            Ok(Value::Str((hex_encode(&hmac_sha256(&key, &data))).into()))
        }
        Builtin::RandomBytes => {
            let count = int_at(&values, 0, span, "random_bytes")?;
            if !(0..=4096).contains(&count) {
                return Err(fail(span, "random_bytes needs a count from 0 to 4096"));
            }
            let mut bytes = vec![0u8; count as usize];
            fill_random(&mut bytes, host.rng);
            Ok(Value::Bytes((bytes).into()))
        }
        Builtin::SecretHash => {
            let password = text_at(&values, 0, span, "secret_hash")?;
            let salt = text_at(&values, 1, span, "secret_hash")?;
            Ok(Value::Str(
                (hex_encode(&sha256(format!("{salt}:{password}").as_bytes()))).into(),
            ))
        }
        Builtin::SecretOk => {
            let password = text_at(&values, 0, span, "secret_ok")?;
            let salt = text_at(&values, 1, span, "secret_ok")?;
            let hash = text_at(&values, 2, span, "secret_ok")?;
            let expect = hex_encode(&sha256(format!("{salt}:{password}").as_bytes()));
            Ok(Value::Bool(expect == hash))
        }
        Builtin::ConfigRead => {
            let path = text_at(&values, 0, span, "config_read")?;
            let full = host.base.join(&path);
            Ok(match std::fs::read_to_string(&full) {
                Ok(text) => ok(Value::Str((config_json(&text)).into())),
                Err(error) => err(&error.to_string()),
            })
        }
        Builtin::JobPush => {
            let text = text_at(&values, 0, span, "job_push")?;
            jobs().lock().expect("jobs").push(text);
            Ok(Value::Unit)
        }
        Builtin::JobPop => Ok(match jobs().lock().expect("jobs").pop() {
            Some(text) => some(Value::Str((text).into())),
            None => none(),
        }),
        Builtin::ScreenClear => {
            print!("\x1b[2J\x1b[H");
            let _ = std::io::stdout().flush();
            Ok(Value::Unit)
        }
        Builtin::ScreenAt => {
            let row = int_at(&values, 0, span, "screen_at")?;
            let col = int_at(&values, 1, span, "screen_at")?;
            let text = text_at(&values, 2, span, "screen_at")?;
            print!("\x1b[{row};{col}H{text}");
            let _ = std::io::stdout().flush();
            Ok(Value::Unit)
        }
        other => native(other, values, span),
    }
}

fn native(which: Builtin, values: Vec<Value>, span: Span) -> Result<Value, RuntimeError> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (which, values);
        let _ = span;
        Ok(err("this call is not available in the Wasm build"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        native_call(which, values, span)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn native_call(which: Builtin, values: Vec<Value>, span: Span) -> Result<Value, RuntimeError> {
    match which {
        Builtin::TcpListen => {
            let port = port_at(&values, 0, span, "tcp_listen")?;
            Ok(match TcpListener::bind(("127.0.0.1", port)) {
                Ok(listener) => {
                    let _ = listener.set_nonblocking(false);
                    ok(Value::Int(store_listener(listener)))
                }
                Err(error) => err(&error.to_string()),
            })
        }
        Builtin::TcpAccept => {
            let id = int_at(&values, 0, span, "tcp_accept")?;
            Ok(match take_listener(id) {
                Some(listener) => match listener.accept() {
                    Ok((stream, _)) => {
                        put_listener(id, listener);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        ok(Value::Int(store_stream(stream)))
                    }
                    Err(error) => {
                        put_listener(id, listener);
                        err(&error.to_string())
                    }
                },
                None => err("tcp_accept needs an open listener"),
            })
        }
        Builtin::TcpConnect => {
            let host = text_at(&values, 0, span, "tcp_connect")?;
            let port = port_at(&values, 1, span, "tcp_connect")?;
            Ok(match TcpStream::connect((host.as_str(), port)) {
                Ok(stream) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    ok(Value::Int(store_stream(stream)))
                }
                Err(error) => err(&error.to_string()),
            })
        }
        Builtin::TcpSend => {
            let id = int_at(&values, 0, span, "tcp_send")?;
            let text = text_at(&values, 1, span, "tcp_send")?;
            Ok(with_stream(id, |stream| stream.write_all(text.as_bytes())))
        }
        Builtin::TcpRecv => {
            let id = int_at(&values, 0, span, "tcp_recv")?;
            Ok(read_stream(id))
        }
        Builtin::TcpClose => {
            let id = int_at(&values, 0, span, "tcp_close")?;
            net().lock().expect("net").streams.remove(&id);
            net().lock().expect("net").listeners.remove(&id);
            Ok(ok(Value::Unit))
        }
        Builtin::HttpGet => {
            let url = text_at(&values, 0, span, "http_get")?;
            Ok(http_exchange("GET", &url, "", None))
        }
        Builtin::HttpPost => {
            let url = text_at(&values, 0, span, "http_post")?;
            let body = text_at(&values, 1, span, "http_post")?;
            Ok(http_exchange("POST", &url, &body, None))
        }
        Builtin::HttpServe => {
            let port = port_at(&values, 0, span, "http_serve")?;
            Ok(match TcpListener::bind(("127.0.0.1", port)) {
                Ok(listener) => ok(Value::Int(store_listener(listener))),
                Err(error) => err(&error.to_string()),
            })
        }
        Builtin::HttpNext => {
            let id = int_at(&values, 0, span, "http_next")?;
            Ok(accept_http(id))
        }
        Builtin::HttpPath => Ok(Value::Str(
            (request_field(int_at(&values, 0, span, "http_path")?, |req| {
                req.path.clone()
            }))
            .into(),
        )),
        Builtin::HttpMethod => Ok(Value::Str(
            (request_field(int_at(&values, 0, span, "http_method")?, |req| {
                req.method.clone()
            }))
            .into(),
        )),
        Builtin::HttpBody => Ok(Value::Str(
            (request_field(int_at(&values, 0, span, "http_body")?, |req| {
                req.body.clone()
            }))
            .into(),
        )),
        Builtin::HttpReply => {
            let id = int_at(&values, 0, span, "http_reply")?;
            let status = int_at(&values, 1, span, "http_reply")?;
            let body = text_at(&values, 2, span, "http_reply")?;
            Ok(reply_http(id, status, &body))
        }
        Builtin::HttpOpen => {
            let url = text_at(&values, 0, span, "http_open")?;
            Ok(open_http(&url))
        }
        Builtin::HttpChunk => {
            let id = int_at(&values, 0, span, "http_chunk")?;
            Ok(read_chunk(id))
        }
        Builtin::SseNext => {
            let id = int_at(&values, 0, span, "sse_next")?;
            Ok(read_sse(id))
        }
        Builtin::TlsConnect => {
            let host = text_at(&values, 0, span, "tls_connect")?;
            let port = port_at(&values, 1, span, "tls_connect")?;
            Ok(tls_connect(&host, port))
        }
        Builtin::TlsSend => {
            let id = int_at(&values, 0, span, "tls_send")?;
            let text = text_at(&values, 1, span, "tls_send")?;
            Ok(tls_send(id, &text))
        }
        Builtin::TlsRecv => {
            let id = int_at(&values, 0, span, "tls_recv")?;
            Ok(tls_recv(id))
        }
        Builtin::TlsClose => {
            let id = int_at(&values, 0, span, "tls_close")?;
            tls_close(id);
            Ok(ok(Value::Unit))
        }
        Builtin::WsConnect => {
            let url = text_at(&values, 0, span, "ws_connect")?;
            Ok(ws_connect(&url))
        }
        Builtin::WsSend => {
            let id = int_at(&values, 0, span, "ws_send")?;
            let text = text_at(&values, 1, span, "ws_send")?;
            Ok(ws_send(id, &text))
        }
        Builtin::WsRecv => {
            let id = int_at(&values, 0, span, "ws_recv")?;
            Ok(ws_recv(id))
        }
        Builtin::WsClose => {
            let id = int_at(&values, 0, span, "ws_close")?;
            net().lock().expect("net").chunks.remove(&id);
            Ok(ok(Value::Unit))
        }
        Builtin::WsAccept => {
            let id = int_at(&values, 0, span, "ws_accept")?;
            Ok(ws_accept(id))
        }
        Builtin::DbOpen => {
            let path = text_at(&values, 0, span, "db_open")?;
            Ok(db_open(&path))
        }
        Builtin::DbExec => {
            let id = int_at(&values, 0, span, "db_exec")?;
            let sql = text_at(&values, 1, span, "db_exec")?;
            Ok(db_exec(id, &sql))
        }
        Builtin::DbQuery => {
            let id = int_at(&values, 0, span, "db_query")?;
            let sql = text_at(&values, 1, span, "db_query")?;
            Ok(db_query(id, &sql))
        }
        Builtin::DbClose => {
            let id = int_at(&values, 0, span, "db_close")?;
            db_close(id);
            Ok(ok(Value::Unit))
        }
        Builtin::PgOpen => {
            let url = text_at(&values, 0, span, "pg_open")?;
            Ok(pg_open(&url))
        }
        Builtin::PgExec => {
            let id = int_at(&values, 0, span, "pg_exec")?;
            let sql = text_at(&values, 1, span, "pg_exec")?;
            Ok(pg_exec(id, &sql))
        }
        Builtin::PgQuery => {
            let id = int_at(&values, 0, span, "pg_query")?;
            let sql = text_at(&values, 1, span, "pg_query")?;
            Ok(pg_query(id, &sql))
        }
        Builtin::PgClose => {
            let id = int_at(&values, 0, span, "pg_close")?;
            pg_close(id);
            Ok(ok(Value::Unit))
        }
        Builtin::ModelReply => {
            let prompt = text_at(&values, 0, span, "model_reply")?;
            Ok(model_reply(&prompt))
        }
        Builtin::ModelStream => {
            let prompt = text_at(&values, 0, span, "model_stream")?;
            Ok(model_stream(&prompt))
        }
        _ => Err(fail(span, "this builtin is handled by the virtual machine")),
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct Request {
    method: String,
    path: String,
    body: String,
    headers: String,
    stream: TcpStream,
}

#[cfg(not(target_arch = "wasm32"))]
struct Net {
    next: i64,
    listeners: HashMap<i64, TcpListener>,
    streams: HashMap<i64, TcpStream>,
    requests: HashMap<i64, Request>,
    chunks: HashMap<i64, Chunked>,
}

#[cfg(not(target_arch = "wasm32"))]
struct Chunked {
    stream: Box<dyn ReadWrite>,
    buffer: Vec<u8>,
    raw: Vec<u8>,
    headers: bool,
    chunked: bool,
    done: bool,
}

#[cfg(not(target_arch = "wasm32"))]
fn open_chunk(stream: Box<dyn ReadWrite>) -> Chunked {
    Chunked {
        stream,
        buffer: Vec::new(),
        raw: Vec::new(),
        headers: false,
        chunked: false,
        done: false,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn net() -> &'static Mutex<Net> {
    static NET: OnceLock<Mutex<Net>> = OnceLock::new();
    NET.get_or_init(|| {
        Mutex::new(Net {
            next: 1,
            listeners: HashMap::new(),
            streams: HashMap::new(),
            requests: HashMap::new(),
            chunks: HashMap::new(),
        })
    })
}

fn jobs() -> &'static Mutex<Vec<String>> {
    static JOBS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    JOBS.get_or_init(|| Mutex::new(Vec::new()))
}

#[cfg(not(target_arch = "wasm32"))]
fn next_id(net: &mut Net) -> i64 {
    let id = net.next;
    net.next += 1;
    id
}

#[cfg(not(target_arch = "wasm32"))]
fn store_listener(listener: TcpListener) -> i64 {
    let mut net = net().lock().expect("net");
    let id = next_id(&mut net);
    net.listeners.insert(id, listener);
    id
}

#[cfg(not(target_arch = "wasm32"))]
fn take_listener(id: i64) -> Option<TcpListener> {
    net().lock().expect("net").listeners.remove(&id)
}

#[cfg(not(target_arch = "wasm32"))]
fn put_listener(id: i64, listener: TcpListener) {
    net().lock().expect("net").listeners.insert(id, listener);
}

#[cfg(not(target_arch = "wasm32"))]
fn store_stream(stream: TcpStream) -> i64 {
    let mut net = net().lock().expect("net");
    let id = next_id(&mut net);
    net.streams.insert(id, stream);
    id
}

#[cfg(not(target_arch = "wasm32"))]
fn with_stream(id: i64, write: impl FnOnce(&mut TcpStream) -> std::io::Result<()>) -> Value {
    let mut net = net().lock().expect("net");
    match net.streams.get_mut(&id) {
        Some(stream) => match write(stream) {
            Ok(()) => ok(Value::Unit),
            Err(error) => err(&error.to_string()),
        },
        None => err("that connection is not open"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn read_stream(id: i64) -> Value {
    let mut net = net().lock().expect("net");
    match net.streams.get_mut(&id) {
        Some(stream) => {
            let mut buf = [0u8; 4096];
            match stream.read(&mut buf) {
                Ok(0) => ok(Value::Str((String::new()).into())),
                Ok(n) => ok(Value::Str(
                    (String::from_utf8_lossy(&buf[..n]).into_owned()).into(),
                )),
                Err(error) => err(&error.to_string()),
            }
        }
        None => err("that connection is not open"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn port_at(values: &[Value], index: usize, span: Span, name: &str) -> Result<u16, RuntimeError> {
    let port = int_at(values, index, span, name)?;
    u16::try_from(port).map_err(|_| fail(span, format!("{name} needs a port from 0 to 65535")))
}

fn bytes_at(
    values: &[Value],
    index: usize,
    span: Span,
    name: &str,
) -> Result<Vec<u8>, RuntimeError> {
    match values.get(index) {
        Some(Value::Bytes(bytes)) => Ok((bytes.clone()).to_vec()),
        _ => Err(fail(span, format!("{name} needs bytes"))),
    }
}

fn some(value: Value) -> Value {
    Value::Enum {
        name: "Option".to_string(),
        variant: "Some".to_string(),
        fields: (vec![value]).into(),
    }
}

fn none() -> Value {
    Value::Enum {
        name: "Option".to_string(),
        variant: "None".to_string(),
        fields: (Vec::new()).into(),
    }
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&sha256(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Vec::with_capacity(64 + data.len());
    let mut outer = Vec::with_capacity(96);
    for byte in block {
        inner.push(byte ^ 0x36);
        outer.push(byte ^ 0x5c);
    }
    inner.extend_from_slice(data);
    outer.extend_from_slice(&sha256(&inner));
    sha256(&outer)
}

fn fill_random(bytes: &mut [u8], rng: &mut u64) {
    if getrandom_fill(bytes) {
        return;
    }
    for byte in bytes.iter_mut() {
        *rng ^= *rng << 13;
        *rng ^= *rng >> 7;
        *rng ^= *rng << 17;
        *byte = (*rng >> 24) as u8;
    }
}

fn getrandom_fill(bytes: &mut [u8]) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        getrandom::getrandom(bytes).is_ok()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = bytes;
        false
    }
}

fn config_json(text: &str) -> String {
    let mut fields = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            fields.push(format!(
                "\"{}\":\"{}\"",
                escape(key.trim()),
                escape(value.trim())
            ));
        }
    }
    format!("{{{}}}", fields.join(","))
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(not(target_arch = "wasm32"))]
fn accept_http(id: i64) -> Value {
    let Some(listener) = take_listener(id) else {
        return err("http_next needs an open server");
    };
    let accepted = listener.accept();
    put_listener(id, listener);
    let Ok((mut stream, _)) = accepted else {
        return err("http_next could not accept a request");
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    match read_http_request(&mut stream) {
        Ok(request) => {
            let mut net = net().lock().expect("net");
            let req_id = next_id(&mut net);
            net.requests.insert(
                req_id,
                Request {
                    method: request.0,
                    path: request.1,
                    body: request.2,
                    headers: request.3,
                    stream,
                },
            );
            ok(Value::Int(req_id))
        }
        Err(message) => err(&message),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn read_http_request(stream: &mut TcpStream) -> Result<(String, String, String, String), String> {
    let mut data = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let n = stream.read(&mut buf).map_err(|error| error.to_string())?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        if data.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
        if data.len() > 1024 * 1024 {
            return Err("request is too large".to_string());
        }
    }
    let text = String::from_utf8_lossy(&data);
    let (head, rest) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| "request has no headers".to_string())?;
    let mut lines = head.split("\r\n");
    let start = lines.next().unwrap_or("");
    let mut parts = start.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_string();
    let path = parts.next().unwrap_or("/").to_string();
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
    let mut body = rest.as_bytes().to_vec();
    while body.len() < length {
        let n = stream.read(&mut buf).map_err(|error| error.to_string())?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
    }
    body.truncate(length);
    Ok((
        method,
        path,
        String::from_utf8_lossy(&body).into_owned(),
        head.to_string(),
    ))
}

#[cfg(not(target_arch = "wasm32"))]
fn request_field(id: i64, field: impl FnOnce(&Request) -> String) -> String {
    net()
        .lock()
        .expect("net")
        .requests
        .get(&id)
        .map(field)
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
fn reply_http(id: i64, status: i64, body: &str) -> Value {
    let Some(mut request) = net().lock().expect("net").requests.remove(&id) else {
        return err("http_reply needs an open request");
    };
    let reason = if status == 200 { "OK" } else { "Done" };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    match request.stream.write_all(response.as_bytes()) {
        Ok(()) => ok(Value::Unit),
        Err(error) => err(&error.to_string()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct Url {
    tls: bool,
    host: String,
    port: u16,
    path: String,
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_url(url: &str) -> Result<Url, String> {
    let (tls, rest) = if let Some(rest) = url.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = url.strip_prefix("http://") {
        (false, rest)
    } else if let Some(rest) = url.strip_prefix("wss://") {
        (true, rest)
    } else if let Some(rest) = url.strip_prefix("ws://") {
        (false, rest)
    } else {
        return Err("url needs http, https, ws, or wss".to_string());
    };
    let (hostport, path) = rest.split_once('/').unwrap_or((rest, ""));
    let path = format!("/{path}");
    let (host, port) = if let Some((host, port)) = hostport.rsplit_once(':') {
        (
            host.to_string(),
            port.parse::<u16>().map_err(|_| "bad port".to_string())?,
        )
    } else {
        (hostport.to_string(), if tls { 443 } else { 80 })
    };
    if host.is_empty() {
        return Err("url needs a host".to_string());
    }
    Ok(Url {
        tls,
        host,
        port,
        path,
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn connect_url(url: &Url) -> Result<Box<dyn ReadWrite>, String> {
    let stream =
        TcpStream::connect((url.host.as_str(), url.port)).map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .map_err(|error| error.to_string())?;
    if url.tls {
        tls_wrap(stream, &url.host)
    } else {
        Ok(Box::new(stream))
    }
}

#[cfg(not(target_arch = "wasm32"))]
trait ReadWrite: Read + Write + Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Read + Write + Send> ReadWrite for T {}

#[cfg(not(target_arch = "wasm32"))]
fn http_exchange(method: &str, url: &str, body: &str, bearer: Option<&str>) -> Value {
    match http_raw(method, url, body, bearer, false) {
        Ok((status, text)) => ok(Value::Str(
            format!("{{\"status\":{status},\"body\":\"{}\"}}", escape(&text)).into(),
        )),
        Err(message) => err(&message),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn http_raw(
    method: &str,
    url: &str,
    body: &str,
    bearer: Option<&str>,
    stream_body: bool,
) -> Result<(i64, String), String> {
    let parsed = parse_url(url)?;
    let mut conn = connect_url(&parsed)?;
    let auth = bearer
        .map(|key| format!("Authorization: Bearer {key}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "{method} {} HTTP/1.1\r\nHost: {}\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        parsed.path,
        parsed.host,
        body.len()
    );
    conn.write_all(request.as_bytes())
        .map_err(|error| error.to_string())?;
    let mut data = Vec::new();
    conn.read_to_end(&mut data)
        .map_err(|error| error.to_string())?;
    let _ = stream_body;
    split_response(&data)
}

#[cfg(not(target_arch = "wasm32"))]
fn split_response(data: &[u8]) -> Result<(i64, String), String> {
    let text = String::from_utf8_lossy(data);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| "response has no headers".to_string())?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let body = if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        decode_chunked(body.as_bytes())
    } else {
        body.to_string()
    };
    Ok((status, body))
}

#[cfg(not(target_arch = "wasm32"))]
fn decode_chunked(bytes: &[u8]) -> String {
    let mut rest = bytes;
    let mut out = Vec::new();
    while let Some(pos) = rest.windows(2).position(|window| window == b"\r\n") {
        let size = std::str::from_utf8(&rest[..pos])
            .ok()
            .and_then(|line| usize::from_str_radix(line.trim(), 16).ok())
            .unwrap_or(0);
        rest = &rest[pos + 2..];
        if size == 0 || rest.len() < size {
            break;
        }
        out.extend_from_slice(&rest[..size]);
        rest = rest.get(size + 2..).unwrap_or(&[]);
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(not(target_arch = "wasm32"))]
fn open_http(url: &str) -> Value {
    let parsed = match parse_url(url) {
        Ok(parsed) => parsed,
        Err(message) => return err(&message),
    };
    let mut conn = match connect_url(&parsed) {
        Ok(conn) => conn,
        Err(message) => return err(&message),
    };
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        parsed.path, parsed.host
    );
    if let Err(error) = conn.write_all(request.as_bytes()) {
        return err(&error.to_string());
    }
    let mut net = net().lock().expect("net");
    let id = next_id(&mut net);
    net.chunks.insert(id, open_chunk(conn));
    ok(Value::Int(id))
}

#[cfg(not(target_arch = "wasm32"))]
fn read_chunk(id: i64) -> Value {
    let mut net = net().lock().expect("net");
    let Some(chunk) = net.chunks.get_mut(&id) else {
        return err("http_chunk needs an open stream");
    };
    if chunk.done {
        return ok(Value::Str((String::new()).into()));
    }
    let mut buf = [0u8; 1024];
    match chunk.stream.read(&mut buf) {
        Ok(0) => {
            chunk.done = true;
            ok(Value::Str((String::new()).into()))
        }
        Ok(n) => ok(Value::Str(
            (String::from_utf8_lossy(&buf[..n]).into_owned()).into(),
        )),
        Err(error) => err(&error.to_string()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn read_sse(id: i64) -> Value {
    let mut net = net().lock().expect("net");
    let Some(chunk) = net.chunks.get_mut(&id) else {
        return err("sse_next needs an open stream");
    };
    loop {
        prepare_sse(chunk);
        if let Some(event) = take_sse(&mut chunk.buffer) {
            return ok(Value::Str((event).into()));
        }
        if chunk.done && chunk.headers {
            return ok(Value::Str((String::new()).into()));
        }
        let mut buf = [0u8; 1024];
        match chunk.stream.read(&mut buf) {
            Ok(0) => chunk.done = true,
            Ok(n) => chunk.raw.extend_from_slice(&buf[..n]),
            Err(error) => return err(&error.to_string()),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn prepare_sse(chunk: &mut Chunked) {
    if !chunk.headers {
        let Some((end, skip)) = header_end(&chunk.raw) else {
            if chunk.done {
                chunk.headers = true;
                chunk.buffer.append(&mut chunk.raw);
            }
            return;
        };
        let head = String::from_utf8_lossy(&chunk.raw[..end]).to_ascii_lowercase();
        chunk.chunked = head.contains("transfer-encoding: chunked");
        chunk.raw.drain(..end + skip);
        chunk.headers = true;
    }
    if chunk.chunked {
        loop {
            match take_http_chunk(&mut chunk.raw) {
                ChunkStep::NeedMore => break,
                ChunkStep::Data(bytes) => chunk.buffer.extend_from_slice(&bytes),
                ChunkStep::End => {
                    chunk.done = true;
                    chunk.raw.clear();
                    break;
                }
            }
        }
        if chunk.done {
            chunk.raw.clear();
        }
    } else {
        chunk.buffer.append(&mut chunk.raw);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn header_end(raw: &[u8]) -> Option<(usize, usize)> {
    if let Some(end) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
        return Some((end, 4));
    }
    raw.windows(2)
        .position(|window| window == b"\n\n")
        .map(|end| (end, 2))
}

#[cfg(not(target_arch = "wasm32"))]
enum ChunkStep {
    NeedMore,
    Data(Vec<u8>),
    End,
}

#[cfg(not(target_arch = "wasm32"))]
fn take_http_chunk(raw: &mut Vec<u8>) -> ChunkStep {
    let Some(line_end) = raw.iter().position(|byte| *byte == b'\n') else {
        return ChunkStep::NeedMore;
    };
    let line = String::from_utf8_lossy(&raw[..line_end]);
    let size_text = line.trim().split(';').next().unwrap_or("").trim();
    let Ok(size) = usize::from_str_radix(size_text, 16) else {
        return ChunkStep::End;
    };
    let data_at = line_end + 1;
    if size == 0 {
        raw.drain(..data_at.min(raw.len()));
        return ChunkStep::End;
    }
    if raw.len() < data_at + size {
        return ChunkStep::NeedMore;
    }
    let data = raw[data_at..data_at + size].to_vec();
    let mut consumed = data_at + size;
    if raw.get(consumed) == Some(&b'\r') {
        consumed += 1;
    }
    if raw.get(consumed) == Some(&b'\n') {
        consumed += 1;
    }
    raw.drain(..consumed);
    ChunkStep::Data(data)
}

#[cfg(not(target_arch = "wasm32"))]
fn take_sse(buffer: &mut Vec<u8>) -> Option<String> {
    let text = String::from_utf8_lossy(buffer);
    let end = text.find("\n\n").or_else(|| text.find("\r\n\r\n"))?;
    let block = text[..end].to_string();
    let skip = if text[end..].starts_with("\r\n\r\n") {
        end + 4
    } else {
        end + 2
    };
    buffer.drain(..skip.min(buffer.len()));
    let mut data = Vec::new();
    for line in block.lines() {
        if let Some(rest) = line.strip_prefix("data:") {
            data.push(rest.trim_start().to_string());
        }
    }
    if data.is_empty() {
        None
    } else {
        Some(data.join("\n"))
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(deprecated)]
fn tls_config() -> std::sync::Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    std::sync::Arc::new(
        rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .expect("tls versions")
        .with_root_certificates(roots)
        .with_no_client_auth(),
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn tls_wrap(stream: TcpStream, host: &str) -> Result<Box<dyn ReadWrite>, String> {
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|_| "tls needs a host name".to_string())?;
    let conn =
        rustls::ClientConnection::new(tls_config(), name).map_err(|error| error.to_string())?;
    Ok(Box::new(rustls::StreamOwned::new(conn, stream)))
}

#[cfg(not(target_arch = "wasm32"))]
fn tls_connect(host: &str, port: u16) -> Value {
    let stream = match TcpStream::connect((host, port)) {
        Ok(stream) => stream,
        Err(error) => return err(&error.to_string()),
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    match tls_wrap(stream, host) {
        Ok(conn) => {
            let mut net = net().lock().expect("net");
            let id = next_id(&mut net);
            net.chunks.insert(id, open_chunk(conn));
            ok(Value::Int(id))
        }
        Err(message) => err(&message),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn tls_send(id: i64, text: &str) -> Value {
    let mut net = net().lock().expect("net");
    match net.chunks.get_mut(&id) {
        Some(chunk) => match chunk.stream.write_all(text.as_bytes()) {
            Ok(()) => ok(Value::Unit),
            Err(error) => err(&error.to_string()),
        },
        None => err("that TLS connection is not open"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn tls_recv(id: i64) -> Value {
    let mut net = net().lock().expect("net");
    match net.chunks.get_mut(&id) {
        Some(chunk) => {
            let mut buf = [0u8; 4096];
            match chunk.stream.read(&mut buf) {
                Ok(n) => ok(Value::Str(
                    (String::from_utf8_lossy(&buf[..n]).into_owned()).into(),
                )),
                Err(error) => err(&error.to_string()),
            }
        }
        None => err("that TLS connection is not open"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn tls_close(id: i64) {
    net().lock().expect("net").chunks.remove(&id);
}

#[cfg(not(target_arch = "wasm32"))]
fn ws_connect(url: &str) -> Value {
    let parsed = match parse_url(url) {
        Ok(parsed) => parsed,
        Err(message) => return err(&message),
    };
    let mut conn = match connect_url(&parsed) {
        Ok(conn) => conn,
        Err(message) => return err(&message),
    };
    let key = "dGhlIHNhbXBsZSBub25jZQ==";
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n",
        parsed.path, parsed.host
    );
    if conn.write_all(request.as_bytes()).is_err() {
        return err("websocket handshake failed");
    }
    let mut data = Vec::new();
    let mut buf = [0u8; 512];
    loop {
        match conn.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                data.extend_from_slice(&buf[..n]);
                if data.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            Err(error) => return err(&error.to_string()),
        }
    }
    let head = String::from_utf8_lossy(&data);
    if !head.contains("101") {
        return err("server did not switch to websocket");
    }
    // The boxed stream is stored as a chunk reader. Frames are read later.
    let mut net = net().lock().expect("net");
    let id = next_id(&mut net);
    net.chunks.insert(id, open_chunk(conn));
    ok(Value::Int(id))
}

#[cfg(not(target_arch = "wasm32"))]
fn ws_send(id: i64, text: &str) -> Value {
    let mut frame = vec![0x81];
    let bytes = text.as_bytes();
    if bytes.len() < 126 {
        frame.push(0x80 | bytes.len() as u8);
    } else {
        return err("websocket text is limited to 125 bytes");
    }
    let mask = [1u8, 2, 3, 4];
    frame.extend_from_slice(&mask);
    for (index, byte) in bytes.iter().enumerate() {
        frame.push(byte ^ mask[index % 4]);
    }
    let mut net = net().lock().expect("net");
    match net.chunks.get_mut(&id) {
        Some(chunk) => match chunk.stream.write_all(&frame) {
            Ok(()) => ok(Value::Unit),
            Err(error) => err(&error.to_string()),
        },
        None => err("that websocket is not open"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn ws_recv(id: i64) -> Value {
    let mut net = net().lock().expect("net");
    let Some(chunk) = net.chunks.get_mut(&id) else {
        return err("that websocket is not open");
    };
    let mut header = [0u8; 2];
    if chunk.stream.read_exact(&mut header).is_err() {
        return err("websocket closed");
    }
    let masked = header[1] & 0x80 != 0;
    let mut len = (header[1] & 0x7f) as usize;
    if len == 126 {
        let mut ext = [0u8; 2];
        if chunk.stream.read_exact(&mut ext).is_err() {
            return err("websocket closed");
        }
        len = u16::from_be_bytes(ext) as usize;
    }
    let mut mask = [0u8; 4];
    if masked && chunk.stream.read_exact(&mut mask).is_err() {
        return err("websocket closed");
    }
    let mut payload = vec![0u8; len];
    if chunk.stream.read_exact(&mut payload).is_err() {
        return err("websocket closed");
    }
    if masked {
        for (index, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[index % 4];
        }
    }
    ok(Value::Str(
        (String::from_utf8_lossy(&payload).into_owned()).into(),
    ))
}

#[cfg(not(target_arch = "wasm32"))]
fn ws_accept(id: i64) -> Value {
    let Some(request) = net().lock().expect("net").requests.remove(&id) else {
        return err("ws_accept needs an open request");
    };
    let key = request
        .headers
        .lines()
        .find_map(|line| {
            line.split_once(':').and_then(|(name, value)| {
                name.eq_ignore_ascii_case("sec-websocket-key")
                    .then(|| value.trim().to_string())
            })
        })
        .unwrap_or_default();
    let accept = websocket_accept(&key);
    let mut stream = request.stream;
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    if stream.write_all(response.as_bytes()).is_err() {
        return err("websocket accept failed");
    }
    let mut net = net().lock().expect("net");
    let sock = next_id(&mut net);
    net.chunks.insert(sock, open_chunk(Box::new(stream)));
    ok(Value::Int(sock))
}

#[cfg(not(target_arch = "wasm32"))]
fn websocket_accept(key: &str) -> String {
    let mut data = key.as_bytes().to_vec();
    data.extend_from_slice(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    base64_encode(&sha1(&data))
}

#[cfg(not(target_arch = "wasm32"))]
fn db_open(path: &str) -> Value {
    match rusqlite::Connection::open(path) {
        Ok(conn) => {
            let mut dbs = sqlite().lock().expect("sqlite");
            let id = {
                let mut net = net().lock().expect("net");
                next_id(&mut net)
            };
            dbs.insert(id, conn);
            ok(Value::Int(id))
        }
        Err(error) => err(&error.to_string()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn sqlite() -> &'static Mutex<HashMap<i64, rusqlite::Connection>> {
    static DBS: OnceLock<Mutex<HashMap<i64, rusqlite::Connection>>> = OnceLock::new();
    DBS.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(not(target_arch = "wasm32"))]
fn db_exec(id: i64, sql: &str) -> Value {
    let dbs = sqlite().lock().expect("sqlite");
    match dbs.get(&id) {
        Some(conn) => match conn.execute_batch(sql) {
            Ok(()) => ok(Value::Unit),
            Err(error) => err(&error.to_string()),
        },
        None => err("that database is not open"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn db_query(id: i64, sql: &str) -> Value {
    let dbs = sqlite().lock().expect("sqlite");
    let Some(conn) = dbs.get(&id) else {
        return err("that database is not open");
    };
    let mut stmt = match conn.prepare(sql) {
        Ok(stmt) => stmt,
        Err(error) => return err(&error.to_string()),
    };
    let names: Vec<String> = stmt
        .column_names()
        .iter()
        .map(|name| name.to_string())
        .collect();
    let mut rows = stmt.query([]).map_err(|error| error.to_string());
    let Ok(rows) = rows.as_mut() else {
        return err(&rows.err().unwrap());
    };
    let mut out = Vec::new();
    loop {
        match rows.next() {
            Ok(Some(row)) => {
                let mut fields = Vec::new();
                for (index, name) in names.iter().enumerate() {
                    let value: String = row
                        .get::<_, Option<String>>(index)
                        .ok()
                        .flatten()
                        .unwrap_or_default();
                    fields.push(format!("\"{}\":\"{}\"", escape(name), escape(&value)));
                }
                out.push(format!("{{{}}}", fields.join(",")));
            }
            Ok(None) => break,
            Err(error) => return err(&error.to_string()),
        }
    }
    ok(Value::Str(format!("[{}]", out.join(",")).into()))
}

#[cfg(not(target_arch = "wasm32"))]
fn db_close(id: i64) {
    sqlite().lock().expect("sqlite").remove(&id);
}

#[cfg(not(target_arch = "wasm32"))]
fn pg_open(url: &str) -> Value {
    match postgres::Client::connect(url, postgres::NoTls) {
        Ok(client) => {
            let mut dbs = pg().lock().expect("pg");
            let id = {
                let mut net = net().lock().expect("net");
                next_id(&mut net)
            };
            dbs.insert(id, client);
            ok(Value::Int(id))
        }
        Err(error) => err(&error.to_string()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn pg() -> &'static Mutex<HashMap<i64, postgres::Client>> {
    static DBS: OnceLock<Mutex<HashMap<i64, postgres::Client>>> = OnceLock::new();
    DBS.get_or_init(|| Mutex::new(HashMap::new()))
}

#[cfg(not(target_arch = "wasm32"))]
fn pg_exec(id: i64, sql: &str) -> Value {
    let mut dbs = pg().lock().expect("pg");
    match dbs.get_mut(&id) {
        Some(client) => match client.batch_execute(sql) {
            Ok(()) => ok(Value::Unit),
            Err(error) => err(&error.to_string()),
        },
        None => err("that database is not open"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn pg_query(id: i64, sql: &str) -> Value {
    let mut dbs = pg().lock().expect("pg");
    let Some(client) = dbs.get_mut(&id) else {
        return err("that database is not open");
    };
    match client.query(sql, &[]) {
        Ok(rows) => {
            let mut out = Vec::new();
            for row in rows {
                let mut fields = Vec::new();
                for (index, column) in row.columns().iter().enumerate() {
                    let value = row
                        .try_get::<_, Option<String>>(index)
                        .ok()
                        .flatten()
                        .unwrap_or_default();
                    fields.push(format!(
                        "\"{}\":\"{}\"",
                        escape(column.name()),
                        escape(&value)
                    ));
                }
                out.push(format!("{{{}}}", fields.join(",")));
            }
            ok(Value::Str(format!("[{}]", out.join(",")).into()))
        }
        Err(error) => err(&error.to_string()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn pg_close(id: i64) {
    pg().lock().expect("pg").remove(&id);
}

#[cfg(not(target_arch = "wasm32"))]
fn model_reply(prompt: &str) -> Value {
    let Ok(url) = std::env::var("JTMINUS_MODEL_URL") else {
        return err("set JTMINUS_MODEL_URL to call a hosted model");
    };
    let key = std::env::var("JTMINUS_MODEL_KEY").ok();
    let body = format!(
        "{{\"model\":\"jtminus\",\"messages\":[{{\"role\":\"user\",\"content\":\"{}\"}}]}}",
        escape(prompt)
    );
    match http_raw("POST", &url, &body, key.as_deref(), false) {
        Ok((_, text)) => {
            if let Some(content) = json_content(&text) {
                ok(Value::Str((content).into()))
            } else {
                ok(Value::Str((text).into()))
            }
        }
        Err(message) => err(&message),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn model_stream(prompt: &str) -> Value {
    let Ok(url) = std::env::var("JTMINUS_MODEL_URL") else {
        return err("set JTMINUS_MODEL_URL to call a hosted model");
    };
    let key = std::env::var("JTMINUS_MODEL_KEY").ok();
    let body = format!(
        "{{\"model\":\"jtminus\",\"stream\":true,\"messages\":[{{\"role\":\"user\",\"content\":\"{}\"}}]}}",
        escape(prompt)
    );
    let parsed = match parse_url(&url) {
        Ok(parsed) => parsed,
        Err(message) => return err(&message),
    };
    let mut conn = match connect_url(&parsed) {
        Ok(conn) => conn,
        Err(message) => return err(&message),
    };
    let auth = key
        .map(|key| format!("Authorization: Bearer {key}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        parsed.path,
        parsed.host,
        body.len()
    );
    if let Err(error) = conn.write_all(request.as_bytes()) {
        return err(&error.to_string());
    }
    let mut net = net().lock().expect("net");
    let id = next_id(&mut net);
    net.chunks.insert(id, open_chunk(conn));
    ok(Value::Int(id))
}

#[cfg(not(target_arch = "wasm32"))]
fn json_content(text: &str) -> Option<String> {
    let marker = "\"content\":\"";
    let start = text.find(marker)? + marker.len();
    let rest = &text[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

#[cfg(not(target_arch = "wasm32"))]
fn sha1(bytes: &[u8]) -> [u8; 20] {
    let mut state = [
        0x67452301u32,
        0xEFCDAB89,
        0x98BADCFE,
        0x10325476,
        0xC3D2E1F0,
    ];
    let mut data = bytes.to_vec();
    let bit_len = (bytes.len() as u64) * 8;
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in data.chunks(64) {
        let mut words = [0u32; 80];
        for index in 0..16 {
            words[index] = u32::from_be_bytes(chunk[index * 4..index * 4 + 4].try_into().unwrap());
        }
        for index in 16..80 {
            words[index] =
                (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                    .rotate_left(1);
        }
        let mut a = state[0];
        let mut b = state[1];
        let mut c = state[2];
        let mut d = state[3];
        let mut e = state[4];
        for (index, word) in words.iter().enumerate() {
            let (f, k) = match index {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (index, word) in state.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 63) as usize] as char);
        out.push(TABLE[((triple >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

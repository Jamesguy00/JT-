//! A small language server for JT-.
//!
//! `jtminus lsp` speaks JSON-RPC over standard input, framed with
//! `Content-Length`. It publishes the same diagnostics as `jtminus check`,
//! including the `help:` line, and answers `textDocument/hover` on an error.
//! It also completes names in scope and jumps to their definitions.
//! Documents are synced in full.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use jtminus_eval::{index_names, Session};
use jtminus_syntax::{Diagnostic, Span};

pub fn serve() -> ExitCode {
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let stdout = io::stdout();
    let mut output = stdout.lock();
    let mut docs = HashMap::new();
    let mut shutdown = false;
    loop {
        let message = match read_message(&mut input) {
            Ok(Some(text)) => text,
            Ok(None) => return ExitCode::SUCCESS,
            Err(_) => return ExitCode::from(1),
        };
        let Some(value) = parse_json(&message) else {
            continue;
        };
        let method = value
            .get("method")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        let id = value.get("id").cloned();
        let replied = match method.as_str() {
            "initialize" => reply(&mut output, id.as_ref(), &initialize_result()),
            "initialized" => true,
            "shutdown" => {
                shutdown = true;
                reply(&mut output, id.as_ref(), &Json::Null)
            }
            "exit" => {
                return if shutdown {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(1)
                }
            }
            "textDocument/didOpen" => {
                if let Some((uri, text)) = document_text(&value, &docs, true) {
                    publish(&mut output, &uri, &text, &mut docs)
                } else {
                    true
                }
            }
            "textDocument/didChange" => {
                if let Some((uri, text)) = document_text(&value, &docs, false) {
                    publish(&mut output, &uri, &text, &mut docs)
                } else {
                    true
                }
            }
            "textDocument/hover" => {
                let result = hover_result(&value, &docs);
                reply(&mut output, id.as_ref(), &result)
            }
            "textDocument/completion" => {
                let result = completion_result(&value, &docs);
                reply(&mut output, id.as_ref(), &result)
            }
            "textDocument/definition" => {
                let result = definition_result(&value, &docs);
                reply(&mut output, id.as_ref(), &result)
            }
            "textDocument/semanticTokens/full" => {
                let result = semantic_tokens_result(&value, &docs);
                reply(&mut output, id.as_ref(), &result)
            }
            _ => {
                if id.is_some() {
                    reply(&mut output, id.as_ref(), &Json::Null)
                } else {
                    true
                }
            }
        };
        if !replied {
            return ExitCode::from(1);
        }
    }
}

fn reply(output: &mut impl Write, id: Option<&Json>, result: &Json) -> bool {
    let Some(id) = id else {
        return true;
    };
    let body = encode(&Json::object([
        ("jsonrpc", Json::from("2.0")),
        ("id", id.clone()),
        ("result", result.clone()),
    ]));
    write_message(output, &body).is_ok()
}

fn publish(
    output: &mut impl Write,
    uri: &str,
    text: &str,
    docs: &mut HashMap<String, String>,
) -> bool {
    docs.insert(uri.to_string(), text.to_string());
    let items = diagnostics_for(uri, text);
    let body = encode(&Json::object([
        ("jsonrpc", Json::from("2.0")),
        ("method", Json::from("textDocument/publishDiagnostics")),
        (
            "params",
            Json::object([
                ("uri", Json::from(uri)),
                (
                    "diagnostics",
                    Json::Array(
                        items
                            .iter()
                            .map(|item| diagnostic_json(text, item))
                            .collect(),
                    ),
                ),
            ]),
        ),
    ]));
    write_message(output, &body).is_ok()
}

fn initialize_result() -> Json {
    Json::object([(
        "capabilities",
        Json::object([
            ("textDocumentSync", Json::Number(1)),
            ("hoverProvider", Json::Bool(true)),
            (
                "completionProvider",
                Json::object([("resolveProvider", Json::Bool(false))]),
            ),
            ("definitionProvider", Json::Bool(true)),
            (
                "semanticTokensProvider",
                Json::object([
                    (
                        "legend",
                        Json::object([
                            (
                                "tokenTypes",
                                Json::Array(vec![
                                    Json::from("keyword"),
                                    Json::from("comment"),
                                    Json::from("string"),
                                    Json::from("number"),
                                    Json::from("function"),
                                ]),
                            ),
                            ("tokenModifiers", Json::Array(Vec::new())),
                        ]),
                    ),
                    ("full", Json::Bool(true)),
                ]),
            ),
        ]),
    )])
}

fn semantic_tokens_result(value: &Json, docs: &HashMap<String, String>) -> Json {
    let Some(uri) = value
        .get("params")
        .and_then(|params| params.get("textDocument"))
        .and_then(|doc| doc.get("uri"))
        .and_then(Json::as_str)
    else {
        return Json::Null;
    };
    let Some(text) = docs.get(uri) else {
        return Json::Null;
    };
    Json::object([("data", Json::Array(semantic_token_data(text)))])
}

fn semantic_token_data(text: &str) -> Vec<Json> {
    let Ok(tokens) = jtminus_syntax::lex(text) else {
        return Vec::new();
    };
    let mut marks: Vec<(u32, u32, u32)> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let kind = match &token.kind {
            jtminus_syntax::TokenKind::Ident(_) => matches!(
                tokens.get(index + 1).map(|next| &next.kind),
                Some(jtminus_syntax::TokenKind::LParen)
            )
            .then_some(4),
            jtminus_syntax::TokenKind::Int(_) | jtminus_syntax::TokenKind::Float(_) => Some(3),
            jtminus_syntax::TokenKind::Str(_) | jtminus_syntax::TokenKind::Interp => Some(2),
            jtminus_syntax::TokenKind::Plus
            | jtminus_syntax::TokenKind::Minus
            | jtminus_syntax::TokenKind::Star
            | jtminus_syntax::TokenKind::Slash
            | jtminus_syntax::TokenKind::Percent
            | jtminus_syntax::TokenKind::Eq
            | jtminus_syntax::TokenKind::EqEq
            | jtminus_syntax::TokenKind::NotEq
            | jtminus_syntax::TokenKind::Lt
            | jtminus_syntax::TokenKind::LtEq
            | jtminus_syntax::TokenKind::Gt
            | jtminus_syntax::TokenKind::GtEq
            | jtminus_syntax::TokenKind::Bang
            | jtminus_syntax::TokenKind::AndAnd
            | jtminus_syntax::TokenKind::OrOr
            | jtminus_syntax::TokenKind::DotDot
            | jtminus_syntax::TokenKind::Colon
            | jtminus_syntax::TokenKind::Comma
            | jtminus_syntax::TokenKind::Period
            | jtminus_syntax::TokenKind::Field
            | jtminus_syntax::TokenKind::LParen
            | jtminus_syntax::TokenKind::RParen
            | jtminus_syntax::TokenKind::LBracket
            | jtminus_syntax::TokenKind::RBracket
            | jtminus_syntax::TokenKind::Eof => None,
            jtminus_syntax::TokenKind::Closer(_) => Some(0),
            _ => Some(0),
        };
        if let Some(kind) = kind {
            marks.push((token.span.start, token.span.end, kind));
        }
    }
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut in_string = false;
    while index < bytes.len() {
        if in_string {
            if bytes[index] == b'\\' {
                index += 2;
                continue;
            }
            if bytes[index] == b'"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if bytes[index] == b'"' {
            in_string = true;
            index += 1;
            continue;
        }
        let word = text[index..].starts_with("note");
        let before =
            index == 0 || !bytes[index - 1].is_ascii_alphanumeric() && bytes[index - 1] != b'_';
        let after = index + 4 >= bytes.len()
            || (!bytes[index + 4].is_ascii_alphanumeric() && bytes[index + 4] != b'_');
        if word && before && after {
            let end = text[index..]
                .find('\n')
                .map(|found| index + found)
                .unwrap_or(text.len());
            marks.push((index as u32, end as u32, 1));
            index = end;
            continue;
        }
        index += 1;
    }
    marks.sort_by_key(|mark| mark.0);
    let mut data = Vec::new();
    let mut prev_line = 0u32;
    let mut prev_char = 0u32;
    for (start, end, kind) in marks {
        let start = start as usize;
        let end = (end as usize).min(text.len());
        if start >= text.len() || end < start {
            continue;
        }
        let (line, character) = position_at(text, start);
        let length = text[start..end].encode_utf16().count() as u32;
        let delta_line = line - prev_line;
        let delta_char = if delta_line == 0 {
            character.saturating_sub(prev_char)
        } else {
            character
        };
        data.push(Json::Number(delta_line as i64));
        data.push(Json::Number(delta_char as i64));
        data.push(Json::Number(length as i64));
        data.push(Json::Number(kind as i64));
        data.push(Json::Number(0));
        prev_line = line;
        prev_char = character;
    }
    data
}

fn hover_result(value: &Json, docs: &HashMap<String, String>) -> Json {
    let Some(params) = value.get("params") else {
        return Json::Null;
    };
    let Some(uri) = params
        .get("textDocument")
        .and_then(|doc| doc.get("uri"))
        .and_then(Json::as_str)
    else {
        return Json::Null;
    };
    let Some(text) = docs.get(uri) else {
        return Json::Null;
    };
    let Some(position) = params.get("position") else {
        return Json::Null;
    };
    let line = position.get("line").and_then(Json::as_u32).unwrap_or(0);
    let character = position
        .get("character")
        .and_then(Json::as_u32)
        .unwrap_or(0);
    let items = diagnostics_for(uri, text);
    let Some(item) = items
        .iter()
        .find(|item| covers(text, item.span, line, character))
    else {
        return Json::Null;
    };
    Json::object([(
        "contents",
        Json::object([
            ("kind", Json::from("plaintext")),
            ("value", Json::from(explain(item))),
        ]),
    )])
}

fn diagnostics_for(uri: &str, text: &str) -> Vec<Diagnostic> {
    let mut session = Session::new();
    session.check_text(text, &directory_of(uri))
}

fn completion_result(value: &Json, docs: &HashMap<String, String>) -> Json {
    let Some((text, offset)) = cursor(value, docs) else {
        return Json::Null;
    };
    let (names, _) = index_names(&text);
    let mut chosen: Vec<(String, i64)> = Vec::new();
    for name in names {
        if !contains_offset(name.visible, offset) {
            continue;
        }
        let kind = if name.def.end == 0 || looks_like_function(&text, name.def) {
            3
        } else {
            6
        };
        if let Some(found) = chosen.iter_mut().find(|(label, _)| label == &name.name) {
            let local = name.visible.end != u32::MAX;
            if local {
                *found = (name.name, kind);
            }
            continue;
        }
        chosen.push((name.name, kind));
    }
    chosen.sort_by(|left, right| left.0.cmp(&right.0));
    Json::Array(
        chosen
            .into_iter()
            .map(|(label, kind)| {
                Json::object([("label", Json::from(label)), ("kind", Json::Number(kind))])
            })
            .collect(),
    )
}

fn definition_result(value: &Json, docs: &HashMap<String, String>) -> Json {
    let Some((uri, text, offset)) = cursor_uri(value, docs) else {
        return Json::Null;
    };
    let (names, uses) = index_names(&text);
    let mut found: Option<Span> = None;
    for name_use in uses {
        if !contains_offset(name_use.at, offset) {
            continue;
        }
        let tighter = found.is_none_or(|span| span_width(name_use.at) < span_width(span));
        if tighter {
            found = Some(name_use.def);
        }
    }
    if found.is_none() {
        for name in names {
            if name.def.end == 0 || !contains_offset(name.def, offset) {
                continue;
            }
            let tighter = found.is_none_or(|span| span_width(name.def) < span_width(span));
            if tighter {
                found = Some(name.def);
            }
        }
    }
    let Some(span) = found else {
        return Json::Null;
    };
    Json::object([("uri", Json::from(uri)), ("range", span_range(&text, span))])
}

fn cursor(value: &Json, docs: &HashMap<String, String>) -> Option<(String, usize)> {
    let (uri, text, offset) = cursor_uri(value, docs)?;
    let _ = uri;
    Some((text, offset))
}

fn cursor_uri(value: &Json, docs: &HashMap<String, String>) -> Option<(String, String, usize)> {
    let params = value.get("params")?;
    let uri = params
        .get("textDocument")
        .and_then(|doc| doc.get("uri"))
        .and_then(Json::as_str)?;
    let text = docs.get(uri)?.clone();
    let position = params.get("position")?;
    let line = position.get("line").and_then(Json::as_u32).unwrap_or(0);
    let character = position
        .get("character")
        .and_then(Json::as_u32)
        .unwrap_or(0);
    let offset = offset_at(&text, line, character);
    Some((uri.to_string(), text, offset))
}

fn contains_offset(span: Span, offset: usize) -> bool {
    let offset = u32::try_from(offset).unwrap_or(u32::MAX);
    offset >= span.start && offset <= span.end
}

fn span_width(span: Span) -> u32 {
    span.end.saturating_sub(span.start)
}

fn looks_like_function(source: &str, def: Span) -> bool {
    source[..def.start as usize].ends_with("task ")
}

fn span_range(source: &str, span: Span) -> Json {
    let (start_line, start_char) = position_at(source, span.start as usize);
    let (end_line, end_char) = position_at(source, span.end as usize);
    Json::object([
        (
            "start",
            Json::object([
                ("line", Json::Number(i64::from(start_line))),
                ("character", Json::Number(i64::from(start_char))),
            ]),
        ),
        (
            "end",
            Json::object([
                ("line", Json::Number(i64::from(end_line))),
                ("character", Json::Number(i64::from(end_char))),
            ]),
        ),
    ])
}

fn explain(item: &Diagnostic) -> String {
    if item.help.is_empty() {
        item.message.clone()
    } else {
        format!("{}\nhelp: {}", item.message, item.help)
    }
}

fn diagnostic_json(source: &str, item: &Diagnostic) -> Json {
    let (start_line, start_char) = position_at(source, item.span.start as usize);
    let (end_line, end_char) = position_at(source, item.span.end as usize);
    Json::object([
        (
            "range",
            Json::object([
                (
                    "start",
                    Json::object([
                        ("line", Json::Number(i64::from(start_line))),
                        ("character", Json::Number(i64::from(start_char))),
                    ]),
                ),
                (
                    "end",
                    Json::object([
                        ("line", Json::Number(i64::from(end_line))),
                        ("character", Json::Number(i64::from(end_char))),
                    ]),
                ),
            ]),
        ),
        ("severity", Json::Number(1)),
        ("source", Json::from("jtminus")),
        ("message", Json::from(explain(item))),
    ])
}

/// `opened` reads `textDocument.text`. A change walks `contentChanges`.
fn document_text(
    value: &Json,
    docs: &HashMap<String, String>,
    opened: bool,
) -> Option<(String, String)> {
    let params = value.get("params")?;
    if opened {
        let doc = params.get("textDocument")?;
        let uri = doc.get("uri")?.as_str()?.to_string();
        let text = doc.get("text")?.as_str()?.to_string();
        return Some((uri, text));
    }
    let uri = params
        .get("textDocument")?
        .get("uri")?
        .as_str()?
        .to_string();
    let changes = params.get("contentChanges")?.as_array()?;
    let mut text = docs.get(&uri).cloned();
    for change in changes {
        let next = change.get("text")?.as_str()?;
        if let Some(range) = change.get("range") {
            let current = text.as_deref()?;
            text = Some(apply_range(current, range, next)?);
        } else {
            text = Some(next.to_string());
        }
    }
    Some((uri, text?))
}

fn apply_range(source: &str, range: &Json, next: &str) -> Option<String> {
    let start = range.get("start")?;
    let end = range.get("end")?;
    let start_off = offset_at(
        source,
        start.get("line")?.as_u32()?,
        start.get("character")?.as_u32()?,
    );
    let end_off = offset_at(
        source,
        end.get("line")?.as_u32()?,
        end.get("character")?.as_u32()?,
    );
    if start_off > end_off
        || !source.is_char_boundary(start_off)
        || !source.is_char_boundary(end_off)
    {
        return None;
    }
    let mut out = String::new();
    out.push_str(&source[..start_off]);
    out.push_str(next);
    out.push_str(&source[end_off..]);
    Some(out)
}

fn directory_of(uri: &str) -> PathBuf {
    let path = uri_to_path(uri);
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

fn uri_to_path(uri: &str) -> PathBuf {
    let rest = uri.strip_prefix("file://").unwrap_or(uri);
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    PathBuf::from(percent_decode(path))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&text[index + 1..index + 3], 16) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn covers(source: &str, span: Span, line: u32, character: u32) -> bool {
    let offset = offset_at(source, line, character);
    let start = span.start as usize;
    let end = span.end as usize;
    if start == end {
        offset == start
    } else {
        offset >= start && offset < end
    }
}

/// LSP positions are 0-based. `character` counts UTF-16 code units.
fn offset_at(source: &str, line: u32, character: u32) -> usize {
    let mut current = 0u32;
    let mut line_start = 0usize;
    for (index, byte) in source.bytes().enumerate() {
        if current == line {
            break;
        }
        if byte == b'\n' {
            current += 1;
            line_start = index + 1;
        }
    }
    if current < line {
        return source.len();
    }
    let mut units = 0u32;
    let mut index = line_start;
    while index < source.len() && units < character {
        let Some(ch) = source[index..].chars().next() else {
            break;
        };
        if ch == '\n' {
            break;
        }
        units += ch.len_utf16() as u32;
        index += ch.len_utf8();
    }
    index
}

fn position_at(source: &str, offset: usize) -> (u32, u32) {
    let offset = floor_char(source, offset.min(source.len()));
    let mut line = 0u32;
    let mut line_start = 0usize;
    for (index, byte) in source.bytes().enumerate() {
        if index >= offset {
            break;
        }
        if byte == b'\n' {
            line += 1;
            line_start = index + 1;
        }
    }
    let character = source[line_start..offset].encode_utf16().count() as u32;
    (line, character)
}

fn floor_char(source: &str, offset: usize) -> usize {
    let mut index = offset.min(source.len());
    while index > 0 && !source.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn read_message(input: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        if line == "\n" || line == "\r\n" {
            break;
        }
        let header = line.trim();
        let Some((name, value)) = header.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("Content-Length") {
            length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
            );
        }
    }
    let Some(length) = length else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "missing Content-Length",
        ));
    };
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    String::from_utf8(body)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn write_message(output: &mut impl Write, body: &str) -> io::Result<()> {
    write!(output, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    output.flush()
}

#[derive(Clone, Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(i64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn object<const N: usize>(fields: [(&str, Json); N]) -> Self {
        Self::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key.to_string(), value))
                .collect(),
        )
    }

    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(fields) => fields
                .iter()
                .rev()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(text) => Some(text),
            _ => None,
        }
    }

    fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Number(value) => Some(*value),
            _ => None,
        }
    }

    fn as_u32(&self) -> Option<u32> {
        u32::try_from(self.as_i64()?).ok()
    }

    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }
}

impl From<&str> for Json {
    fn from(text: &str) -> Self {
        Json::String(text.to_string())
    }
}

impl From<String> for Json {
    fn from(text: String) -> Self {
        Json::String(text)
    }
}

fn encode(value: &Json) -> String {
    let mut out = String::new();
    push_json(&mut out, value);
    out
}

fn push_json(out: &mut String, value: &Json) {
    match value {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        Json::Number(number) => out.push_str(&number.to_string()),
        Json::String(text) => push_string(out, text),
        Json::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                push_json(out, item);
            }
            out.push(']');
        }
        Json::Object(fields) => {
            out.push('{');
            for (index, (key, item)) in fields.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                push_string(out, key);
                out.push(':');
                push_json(out, item);
            }
            out.push('}');
        }
    }
}

fn push_string(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other if (other as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", other as u32));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

struct Parser<'a> {
    src: &'a str,
    index: usize,
}

fn parse_json(source: &str) -> Option<Json> {
    let mut parser = Parser {
        src: source,
        index: 0,
    };
    parser.skip_ws();
    let value = parser.parse_value()?;
    parser.skip_ws();
    if parser.index == parser.src.len() {
        Some(value)
    } else {
        None
    }
}

impl<'a> Parser<'a> {
    fn parse_value(&mut self) -> Option<Json> {
        self.skip_ws();
        match self.peek()? {
            b'n' if self.eat_word("null") => Some(Json::Null),
            b't' if self.eat_word("true") => Some(Json::Bool(true)),
            b'f' if self.eat_word("false") => Some(Json::Bool(false)),
            b'"' => Some(Json::String(self.parse_string()?)),
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => None,
        }
    }

    fn parse_object(&mut self) -> Option<Json> {
        self.bump(b'{')?;
        self.skip_ws();
        let mut fields = Vec::new();
        if self.peek() == Some(b'}') {
            self.index += 1;
            return Some(Json::Object(fields));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            self.bump(b':')?;
            let value = self.parse_value()?;
            fields.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.index += 1;
                }
                Some(b'}') => {
                    self.index += 1;
                    break;
                }
                _ => return None,
            }
        }
        Some(Json::Object(fields))
    }

    fn parse_array(&mut self) -> Option<Json> {
        self.bump(b'[')?;
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.index += 1;
            return Some(Json::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.index += 1;
                }
                Some(b']') => {
                    self.index += 1;
                    break;
                }
                _ => return None,
            }
        }
        Some(Json::Array(items))
    }

    fn parse_string(&mut self) -> Option<String> {
        self.bump(b'"')?;
        let mut out = String::new();
        loop {
            let ch = self.bump_char()?;
            match ch {
                '"' => return Some(out),
                '\\' => {
                    let escaped = self.bump_char()?;
                    match escaped {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000c}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => out.push(self.unicode_escape()?),
                        _ => return None,
                    }
                }
                other => out.push(other),
            }
        }
    }

    fn unicode_escape(&mut self) -> Option<char> {
        let unit = self.hex4()?;
        if (0xD800..=0xDBFF).contains(&unit) {
            if !self.eat_word("\\u") {
                return None;
            }
            let low = self.hex4()?;
            if !(0xDC00..=0xDFFF).contains(&low) {
                return None;
            }
            let value = 0x10000 + (((unit as u32) - 0xD800) << 10) + ((low as u32) - 0xDC00);
            char::from_u32(value)
        } else {
            char::from_u32(unit as u32)
        }
    }

    fn hex4(&mut self) -> Option<u16> {
        let start = self.index;
        if self.index + 4 > self.src.len() {
            return None;
        }
        self.index += 4;
        u16::from_str_radix(&self.src[start..self.index], 16).ok()
    }

    fn parse_number(&mut self) -> Option<Json> {
        let start = self.index;
        if self.peek() == Some(b'-') {
            self.index += 1;
        }
        if self.peek() == Some(b'0') {
            self.index += 1;
        } else if self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                self.index += 1;
            }
        } else {
            return None;
        }
        let mut fractional = false;
        if self.peek() == Some(b'.') {
            fractional = true;
            self.index += 1;
            if !self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                return None;
            }
            while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                self.index += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            fractional = true;
            self.index += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.index += 1;
            }
            if !self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                return None;
            }
            while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                self.index += 1;
            }
        }
        let text = &self.src[start..self.index];
        if fractional {
            let value: f64 = text.parse().ok()?;
            if !value.is_finite() {
                return None;
            }
            Some(Json::Number(value as i64))
        } else {
            Some(Json::Number(text.parse().ok()?))
        }
    }

    fn eat_word(&mut self, word: &str) -> bool {
        if !self.src[self.index..].starts_with(word) {
            return false;
        }
        let after = self.index + word.len();
        if self.src[after..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            return false;
        }
        self.index = after;
        true
    }

    fn bump_char(&mut self) -> Option<char> {
        let ch = self.src[self.index..].chars().next()?;
        self.index += ch.len_utf8();
        Some(ch)
    }

    fn bump(&mut self, byte: u8) -> Option<()> {
        if self.peek() == Some(byte) {
            self.index += 1;
            Some(())
        } else {
            None
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.as_bytes().get(self.index).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.index += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_request_and_encodes_a_reply() {
        let value = parse_json(r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#).unwrap();
        assert_eq!(
            value.get("method").and_then(Json::as_str),
            Some("initialize")
        );
        assert_eq!(value.get("id").and_then(Json::as_i64), Some(1));
        let body = encode(&Json::object([
            ("jsonrpc", Json::from("2.0")),
            ("id", value.get("id").unwrap().clone()),
            ("result", Json::Null),
        ]));
        assert_eq!(body, r#"{"jsonrpc":"2.0","id":1,"result":null}"#);
    }

    #[test]
    fn utf16_columns_round_trip_an_emoji() {
        let source = "\"😀\"";
        assert_eq!(offset_at(source, 0, 1), 1);
        assert_eq!(offset_at(source, 0, 3), 5);
        assert_eq!(position_at(source, 5), (0, 3));
        assert_eq!(
            uri_to_path("file:///tmp/my%20file.jtm"),
            PathBuf::from("/tmp/my file.jtm")
        );
    }

    #[test]
    fn completes_a_name_and_jumps_to_its_definition() {
        let source = r#"task add (x: whole) whole.
  x
.add
hold n = add(1)."#;
        let mut docs = HashMap::new();
        docs.insert("file:///tmp/a.jtm".to_string(), source.to_string());
        let request = Json::object([(
            "params",
            Json::object([
                (
                    "textDocument",
                    Json::object([("uri", Json::from("file:///tmp/a.jtm"))]),
                ),
                (
                    "position",
                    Json::object([("line", Json::Number(3)), ("character", Json::Number(9))]),
                ),
            ]),
        )]);
        let completion = completion_result(&request, &docs);
        let Json::Array(items) = completion else {
            panic!("completion was not a list");
        };
        assert!(items.iter().any(|item| {
            item.get("label").and_then(Json::as_str) == Some("add")
                && item.get("kind").and_then(Json::as_i64) == Some(3)
        }));
        let definition = definition_result(&request, &docs);
        let range = definition.get("range").expect("definition range");
        assert_eq!(
            range
                .get("start")
                .and_then(|start| start.get("line"))
                .and_then(Json::as_u32),
            Some(0)
        );
        assert_eq!(
            range
                .get("start")
                .and_then(|start| start.get("character"))
                .and_then(Json::as_u32),
            Some(5)
        );
    }

    #[test]
    fn highlights_keywords_comments_and_calls() {
        let data =
            semantic_token_data("note hello\ntask add (n: whole) whole.\n  n\n.add\nshow add(1).");
        let kinds: Vec<i64> = data
            .iter()
            .enumerate()
            .filter(|(index, _)| index % 5 == 3)
            .filter_map(|(_, item)| item.as_i64())
            .collect();
        assert!(kinds.contains(&0), "keywords: {kinds:?}");
        assert!(kinds.contains(&1), "comment: {kinds:?}");
        assert!(kinds.contains(&3), "number: {kinds:?}");
        assert!(kinds.contains(&4), "call: {kinds:?}");
    }

    #[test]
    fn applies_a_ranged_edit() {
        let range =
            parse_json(r#"{"start":{"line":0,"character":5},"end":{"line":0,"character":6}}"#)
                .unwrap();
        assert_eq!(
            apply_range("hold n = 1.", &range, "count").as_deref(),
            Some("hold count = 1.")
        );
    }
}

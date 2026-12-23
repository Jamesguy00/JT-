//! Shared standard-library runtime.
//!
//! Both the tree walk and the bytecode VM call [`call`]. Host state that a
//! builtin can change — the random seed — lives on the session.

use std::io::{BufRead, Read};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flate2::read::{GzDecoder, GzEncoder};
use flate2::Compression;
use jtminus_resolve::Builtin;
use jtminus_syntax::Span;

use crate::{RuntimeError, RuntimeErrorKind, Value};

/// Paths, arguments, and the random seed a builtin may read or update.
pub struct Host<'a> {
    pub base: &'a Path,
    pub args: &'a [String],
    pub rng: &'a mut u64,
}

pub fn handles(which: Builtin) -> bool {
    !matches!(
        which,
        Builtin::Print
            | Builtin::Len
            | Builtin::Abs
            | Builtin::Floor
            | Builtin::Ceil
            | Builtin::Round
            | Builtin::Sqrt
            | Builtin::Pow
            | Builtin::Sin
            | Builtin::Cos
            | Builtin::Log
            | Builtin::Exp
            | Builtin::Pi
            | Builtin::E
            | Builtin::Min
            | Builtin::Max
            | Builtin::Push
            | Builtin::Str
            | Builtin::Int
            | Builtin::Assert
            | Builtin::Read
            | Builtin::Write
            | Builtin::Lines
            | Builtin::Split
            | Builtin::Join
            | Builtin::Contains
            | Builtin::Trim
            | Builtin::MapNew
            | Builtin::Insert
            | Builtin::Get
            | Builtin::Keys
            | Builtin::SortBy
    )
}

pub fn build_set(items: Vec<Value>) -> Value {
    let mut set = Vec::new();
    for item in items {
        if !set.iter().any(|seen| seen == &item) {
            set.push(item);
        }
    }
    set.sort_by_key(|item| item.to_string());
    Value::Set((set).into())
}

pub fn call(
    which: Builtin,
    values: Vec<Value>,
    host: &mut Host<'_>,
    span: Span,
) -> Result<Value, RuntimeError> {
    match which {
        Builtin::Replace => {
            let (text, from, to) = three_text(&values, span, "replace")?;
            Ok(Value::Str((text.replace(&from, &to)).into()))
        }
        Builtin::Starts => {
            let (text, prefix) = two_text(&values, span, "starts")?;
            Ok(Value::Bool(text.starts_with(&prefix)))
        }
        Builtin::Ends => {
            let (text, suffix) = two_text(&values, span, "ends")?;
            Ok(Value::Bool(text.ends_with(&suffix)))
        }
        Builtin::Find => {
            let (text, part) = two_text(&values, span, "find")?;
            Ok(match text.find(&part) {
                Some(byte) => some(Value::Int(text[..byte].chars().count() as i64)),
                None => none(),
            })
        }
        Builtin::Repeat => {
            let text = text_at(&values, 0, span, "repeat")?;
            let count = int_at(&values, 1, span, "repeat")?;
            if count < 0 {
                return Err(fail(span, "repeat needs a count of zero or more"));
            }
            Ok(Value::Str((text.repeat(count as usize)).into()))
        }
        Builtin::Pad | Builtin::PadLeft => {
            let text = text_at(&values, 0, span, "pad")?;
            let width = int_at(&values, 1, span, "pad")?;
            if width < 0 {
                return Err(fail(span, "pad needs a width of zero or more"));
            }
            let width = width as usize;
            let len = text.chars().count();
            if len >= width {
                return Ok(Value::Str((text).into()));
            }
            let fill = " ".repeat(width - len);
            if which == Builtin::PadLeft {
                Ok(Value::Str(format!("{fill}{text}").into()))
            } else {
                Ok(Value::Str(format!("{text}{fill}").into()))
            }
        }
        Builtin::Lower => Ok(Value::Str(
            (text_at(&values, 0, span, "lower")?.to_lowercase()).into(),
        )),
        Builtin::Upper => Ok(Value::Str(
            (text_at(&values, 0, span, "upper")?.to_uppercase()).into(),
        )),
        Builtin::Pop => pop_end(list_at(&values, 0, span, "pop")?),
        Builtin::Dequeue | Builtin::PopFront => pop_front(list_at(&values, 0, span, "pop")?),
        Builtin::HeapPop => heap_pop(list_at(&values, 0, span, "heap_pop")?, span),
        Builtin::ListInsert => {
            let mut items = list_at(&values, 0, span, "insert")?;
            let index = int_at(&values, 1, span, "insert")?;
            let value = values
                .get(2)
                .cloned()
                .ok_or_else(|| fail(span, "insert needs a value"))?;
            if index < 0 || index as usize > items.len() {
                return Err(fail(span, "insert index is out of bounds"));
            }
            items.insert(index as usize, value);
            Ok(Value::Array((items).into()))
        }
        Builtin::Remove => {
            let mut items = list_at(&values, 0, span, "remove")?;
            let index = int_at(&values, 1, span, "remove")?;
            if index < 0 || index as usize >= items.len() {
                return Err(fail(span, "remove index is out of bounds"));
            }
            items.remove(index as usize);
            Ok(Value::Array((items).into()))
        }
        Builtin::Reverse => {
            let mut items = list_at(&values, 0, span, "reverse")?;
            items.reverse();
            Ok(Value::Array((items).into()))
        }
        Builtin::Sort => {
            let mut items = list_at(&values, 0, span, "sort")?;
            sort_values(&mut items, span)?;
            Ok(Value::Array((items).into()))
        }
        Builtin::IndexOf => {
            let items = list_at(&values, 0, span, "index_of")?;
            let needle = values
                .get(1)
                .ok_or_else(|| fail(span, "index_of needs a value"))?;
            Ok(match items.iter().position(|item| item == needle) {
                Some(index) => some(Value::Int(index as i64)),
                None => none(),
            })
        }
        Builtin::Has => {
            let needle = values
                .get(1)
                .ok_or_else(|| fail(span, "has needs a value"))?;
            match values.first() {
                Some(Value::Array(items)) => {
                    Ok(Value::Bool(items.iter().any(|item| item == needle)))
                }
                Some(Value::Set(items)) => Ok(Value::Bool(items.iter().any(|item| item == needle))),
                _ => Err(fail(span, "has needs a list or a set")),
            }
        }
        Builtin::Unique => {
            let items = list_at(&values, 0, span, "unique")?;
            let mut out = Vec::new();
            for item in items {
                if !out.iter().any(|seen| seen == &item) {
                    out.push(item);
                }
            }
            Ok(Value::Array((out).into()))
        }
        Builtin::Flatten => {
            let items = list_at(&values, 0, span, "flatten")?;
            let mut out = Vec::new();
            for item in items {
                match item {
                    Value::Array(inner) => out.extend(inner),
                    other => {
                        return Err(fail(
                            span,
                            format!("flatten needs a list of lists, found {}", other.type_name()),
                        ));
                    }
                }
            }
            Ok(Value::Array((out).into()))
        }
        Builtin::Enqueue => {
            let mut items = list_at(&values, 0, span, "enqueue")?;
            items.push(value_at(&values, 1, span, "enqueue")?);
            Ok(Value::Array((items).into()))
        }
        Builtin::PushFront => {
            let mut items = list_at(&values, 0, span, "push_front")?;
            items.insert(0, value_at(&values, 1, span, "push_front")?);
            Ok(Value::Array((items).into()))
        }
        Builtin::HeapPush => {
            let mut items = list_at(&values, 0, span, "heap_push")?;
            items.push(value_at(&values, 1, span, "heap_push")?);
            sift_up(&mut items, span)?;
            Ok(Value::Array((items).into()))
        }
        Builtin::Drop => {
            let mut pairs = map_at(&values, 0, span, "drop")?;
            let key = value_at(&values, 1, span, "drop")?;
            pairs.retain(|(seen, _)| seen != &key);
            Ok(Value::Map((pairs).into()))
        }
        Builtin::HasKey => {
            let pairs = map_at(&values, 0, span, "has_key")?;
            let key = value_at(&values, 1, span, "has_key")?;
            Ok(Value::Bool(pairs.iter().any(|(seen, _)| seen == &key)))
        }
        Builtin::Values => {
            let pairs = map_at(&values, 0, span, "values")?;
            Ok(Value::Array(
                pairs.into_iter().map(|(_, value)| value).collect(),
            ))
        }
        Builtin::Entries => {
            let pairs = map_at(&values, 0, span, "entries")?;
            Ok(Value::Array(
                pairs
                    .into_iter()
                    .map(|(key, value)| Value::Pair(Box::new(key), Box::new(value)))
                    .collect(),
            ))
        }
        Builtin::Merge => {
            let mut pairs = map_at(&values, 0, span, "merge")?;
            let right = map_at(&values, 1, span, "merge")?;
            for (key, value) in right {
                if let Some(slot) = pairs.iter_mut().find(|(seen, _)| seen == &key) {
                    slot.1 = value;
                } else {
                    pairs.push((key, value));
                }
            }
            Ok(Value::Map((pairs).into()))
        }
        Builtin::Include => {
            let mut items = set_at(&values, 0, span, "include")?;
            let value = value_at(&values, 1, span, "include")?;
            if !items.iter().any(|seen| seen == &value) {
                items.push(value);
                items.sort_by_key(|item| item.to_string());
            }
            Ok(Value::Set((items).into()))
        }
        Builtin::Exclude => {
            let mut items = set_at(&values, 0, span, "exclude")?;
            let value = value_at(&values, 1, span, "exclude")?;
            items.retain(|seen| seen != &value);
            Ok(Value::Set((items).into()))
        }
        Builtin::Union => {
            let mut items = set_at(&values, 0, span, "union")?;
            for value in set_at(&values, 1, span, "union")? {
                if !items.iter().any(|seen| seen == &value) {
                    items.push(value);
                }
            }
            items.sort_by_key(|item| item.to_string());
            Ok(Value::Set((items).into()))
        }
        Builtin::Intersect => {
            let left = set_at(&values, 0, span, "intersect")?;
            let right = set_at(&values, 1, span, "intersect")?;
            Ok(build_set(
                left.into_iter()
                    .filter(|item| right.iter().any(|seen| seen == item))
                    .collect(),
            ))
        }
        Builtin::Differ => {
            let left = set_at(&values, 0, span, "differ")?;
            let right = set_at(&values, 1, span, "differ")?;
            Ok(build_set(
                left.into_iter()
                    .filter(|item| !right.iter().any(|seen| seen == item))
                    .collect(),
            ))
        }
        Builtin::Members => Ok(Value::Array(set_at(&values, 0, span, "members")?.into())),
        Builtin::Gcd => {
            let mut left = int_at(&values, 0, span, "gcd")?.unsigned_abs();
            let mut right = int_at(&values, 1, span, "gcd")?.unsigned_abs();
            while right != 0 {
                let next = left % right;
                left = right;
                right = next;
            }
            i64::try_from(left)
                .map(Value::Int)
                .map_err(|_| fail(span, "integer overflow"))
        }
        Builtin::Clamp => clamp(&values, span),
        Builtin::Seed => {
            let seed = int_at(&values, 0, span, "seed")? as u64;
            *host.rng = if seed == 0 { 1 } else { seed };
            Ok(Value::Unit)
        }
        Builtin::Random => {
            let bits = next_rand(host.rng);
            let unit = (bits >> 11) as f64 / ((1u64 << 53) as f64);
            Ok(Value::Float(unit.to_bits()))
        }
        Builtin::RandomWhole => {
            let low = int_at(&values, 0, span, "random_whole")?;
            let high = int_at(&values, 1, span, "random_whole")?;
            if low > high {
                return Err(fail(span, "random_whole needs low <= high"));
            }
            let span_len = (high as i128) - (low as i128) + 1;
            let pick = (next_rand(host.rng) as i128) % span_len;
            Ok(Value::Int((low as i128 + pick) as i64))
        }
        Builtin::Now => Ok(Value::Int(now_ms())),
        Builtin::Sleep => {
            let ms = int_at(&values, 0, span, "sleep")?;
            if ms < 0 {
                return Err(fail(span, "sleep needs zero or more milliseconds"));
            }
            std::thread::sleep(Duration::from_millis(ms as u64));
            Ok(Value::Unit)
        }
        Builtin::Stamp => {
            let ms = int_at(&values, 0, span, "stamp")?;
            format_stamp(ms, 0)
                .map(|text| Value::Str(text.into()))
                .ok_or_else(|| fail(span, "stamp is outside the supported range"))
        }
        Builtin::StampIn => {
            let ms = int_at(&values, 0, span, "stamp_in")?;
            let zone = text_at(&values, 1, span, "stamp_in")?;
            let offset = parse_offset(&zone)
                .ok_or_else(|| fail(span, "stamp_in needs Z or an offset such as +07:00"))?;
            format_stamp(ms, offset)
                .map(|text| Value::Str(text.into()))
                .ok_or_else(|| fail(span, "stamp is outside the supported range"))
        }
        Builtin::ParseStamp => {
            let text = text_at(&values, 0, span, "parse_stamp")?;
            Ok(match parse_stamp(&text) {
                Some(ms) => ok(Value::Int(ms)),
                None => err("stamp needs YYYY-MM-DDTHH:MM:SS with Z or an offset"),
            })
        }
        Builtin::Exists => {
            let path = resolve(host.base, &text_at(&values, 0, span, "exists")?);
            Ok(Value::Bool(path.exists()))
        }
        Builtin::Delete => file_unit(host.base, &values, span, "delete", |path| {
            if path.is_dir() {
                std::fs::remove_dir_all(path)
            } else {
                std::fs::remove_file(path)
            }
        }),
        Builtin::Rename => {
            let from = resolve(host.base, &text_at(&values, 0, span, "rename")?);
            let to = resolve(host.base, &text_at(&values, 1, span, "rename")?);
            Ok(io_unit(std::fs::rename(from, to)))
        }
        Builtin::Copy => {
            let from = resolve(host.base, &text_at(&values, 0, span, "copy")?);
            let to = resolve(host.base, &text_at(&values, 1, span, "copy")?);
            Ok(match std::fs::copy(from, to) {
                Ok(_) => ok(Value::Unit),
                Err(error) => err(&error.to_string()),
            })
        }
        Builtin::ListDir => {
            let path = resolve(host.base, &text_at(&values, 0, span, "list_dir")?);
            Ok(match std::fs::read_dir(path) {
                Ok(entries) => {
                    let mut names = Vec::new();
                    for entry in entries {
                        match entry {
                            Ok(entry) => names.push(Value::Str(
                                (entry.file_name().to_string_lossy().into_owned()).into(),
                            )),
                            Err(error) => return Ok(err(&error.to_string())),
                        }
                    }
                    names.sort_by_key(|left| left.to_string());
                    ok(Value::Array((names).into()))
                }
                Err(error) => err(&error.to_string()),
            })
        }
        Builtin::MakeDir => file_unit(host.base, &values, span, "make_dir", |path| {
            std::fs::create_dir_all(path)
        }),
        Builtin::Meta => {
            let path = resolve(host.base, &text_at(&values, 0, span, "meta")?);
            Ok(match std::fs::metadata(path) {
                Ok(meta) => ok(Value::Pair(
                    Box::new(Value::Int(meta.len() as i64)),
                    Box::new(Value::Bool(meta.is_dir())),
                )),
                Err(error) => err(&error.to_string()),
            })
        }
        Builtin::Append => {
            let path = resolve(host.base, &text_at(&values, 0, span, "append")?);
            let text = text_at(&values, 1, span, "append")?;
            Ok(io_unit(
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .and_then(|mut file| {
                        use std::io::Write;
                        file.write_all(text.as_bytes())
                    }),
            ))
        }
        Builtin::ReadBytes => {
            let path = resolve(host.base, &text_at(&values, 0, span, "read_bytes")?);
            Ok(match std::fs::read(path) {
                Ok(bytes) => ok(Value::Bytes((bytes).into())),
                Err(error) => err(&error.to_string()),
            })
        }
        Builtin::WriteBytes => {
            let path = resolve(host.base, &text_at(&values, 0, span, "write_bytes")?);
            let bytes = bytes_at(&values, 1, span, "write_bytes")?;
            Ok(io_unit(std::fs::write(path, bytes)))
        }
        Builtin::ReadChunk => {
            let path = resolve(host.base, &text_at(&values, 0, span, "read_chunk")?);
            let offset = int_at(&values, 1, span, "read_chunk")?;
            let count = int_at(&values, 2, span, "read_chunk")?;
            if offset < 0 || count < 0 {
                return Err(fail(
                    span,
                    "read_chunk needs a non-negative offset and count",
                ));
            }
            Ok(match read_chunk(&path, offset as u64, count as usize) {
                Ok(bytes) => ok(Value::Bytes((bytes).into())),
                Err(error) => err(&error),
            })
        }
        Builtin::TempFile => Ok(match temp_path(false) {
            Ok(path) => ok(Value::Str((path).into())),
            Err(error) => err(&error),
        }),
        Builtin::TempDir => Ok(match temp_path(true) {
            Ok(path) => ok(Value::Str((path).into())),
            Err(error) => err(&error),
        }),
        Builtin::JoinPath => {
            let left = text_at(&values, 0, span, "join_path")?;
            let right = text_at(&values, 1, span, "join_path")?;
            Ok(Value::Str(
                (Path::new(&left).join(right).to_string_lossy().into_owned()).into(),
            ))
        }
        Builtin::Parent => Ok(path_part(&text_at(&values, 0, span, "parent")?, |path| {
            path.parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(|parent| parent.to_string_lossy().into_owned())
        })),
        Builtin::FileName => Ok(path_part(
            &text_at(&values, 0, span, "file_name")?,
            |path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            },
        )),
        Builtin::Extension => Ok(path_part(
            &text_at(&values, 0, span, "extension")?,
            |path| {
                path.extension()
                    .map(|name| name.to_string_lossy().into_owned())
            },
        )),
        Builtin::Absolute => {
            let path = resolve(host.base, &text_at(&values, 0, span, "absolute")?);
            Ok(match std::path::absolute(&path) {
                Ok(path) => ok(Value::Str((path.to_string_lossy().into_owned()).into())),
                Err(error) => err(&error.to_string()),
            })
        }
        Builtin::NormalizePath => {
            let path = text_at(&values, 0, span, "normalize_path")?;
            Ok(Value::Str((normalize(&path)).into()))
        }
        Builtin::Args => Ok(Value::Array(
            host.args
                .iter()
                .cloned()
                .map(|text| Value::Str(text.into()))
                .collect(),
        )),
        Builtin::Input => {
            let mut line = String::new();
            match std::io::stdin().lock().read_line(&mut line) {
                Ok(0) => Ok(none()),
                Ok(_) => {
                    if line.ends_with('\n') {
                        line.pop();
                        if line.ends_with('\r') {
                            line.pop();
                        }
                    }
                    Ok(some(Value::Str((line).into())))
                }
                Err(_) => Ok(none()),
            }
        }
        Builtin::Shout => {
            let value = values.first().cloned().unwrap_or(Value::Unit);
            eprintln!("{value}");
            Ok(Value::Unit)
        }
        Builtin::Env => {
            let name = text_at(&values, 0, span, "env")?;
            Ok(match std::env::var(name) {
                Ok(value) => some(Value::Str((value).into())),
                Err(_) => none(),
            })
        }
        Builtin::Run => {
            let program = text_at(&values, 0, span, "run")?;
            let args = list_at(&values, 1, span, "run")?;
            let mut command = Command::new(program);
            for arg in args {
                match arg {
                    Value::Str(text) => {
                        command.arg(text);
                    }
                    _ => return Err(fail(span, "run needs a list of text arguments")),
                }
            }
            Ok(match command.output() {
                Ok(output) => {
                    let code = output.status.code().unwrap_or(1) as i64;
                    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
                    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
                    ok(Value::Pair(
                        Box::new(Value::Int(code)),
                        Box::new(Value::Pair(
                            Box::new(Value::Str((stdout).into())),
                            Box::new(Value::Str((stderr).into())),
                        )),
                    ))
                }
                Err(error) => err(&error.to_string()),
            })
        }
        Builtin::Halt => {
            let code = int_at(&values, 0, span, "halt")?;
            Err(RuntimeError {
                span,
                kind: RuntimeErrorKind::Halt(code),
            })
        }
        Builtin::LogMsg => {
            let level = text_at(&values, 0, span, "log")?;
            let message = text_at(&values, 1, span, "log")?;
            eprintln!("{level}: {message}");
            Ok(Value::Unit)
        }
        Builtin::AssertEq => {
            let left = values
                .first()
                .ok_or_else(|| fail(span, "assert_eq needs two values"))?;
            let right = values
                .get(1)
                .ok_or_else(|| fail(span, "assert_eq needs two values"))?;
            if left == right {
                Ok(Value::Unit)
            } else {
                Err(RuntimeError {
                    span,
                    kind: RuntimeErrorKind::TypeError(format!(
                        "assertion failed: {left} != {right}"
                    )),
                })
            }
        }
        Builtin::Matches => {
            let text = text_at(&values, 0, span, "matches")?;
            let pattern = text_at(&values, 1, span, "matches")?;
            Ok(match regex_find(&text, &pattern) {
                Ok(found) => Value::Bool(found.is_some()),
                Err(error) => return Err(fail(span, error)),
            })
        }
        Builtin::Capture => {
            let text = text_at(&values, 0, span, "capture")?;
            let pattern = text_at(&values, 1, span, "capture")?;
            Ok(match regex_find(&text, &pattern) {
                Ok(Some(found)) => some(Value::Str((found).into())),
                Ok(None) => none(),
                Err(error) => return Err(fail(span, error)),
            })
        }
        Builtin::Csv => {
            let text = text_at(&values, 0, span, "csv")?;
            Ok(match parse_csv(&text) {
                Ok(rows) => ok(Value::Array(
                    rows.into_iter()
                        .map(|row| {
                            Value::Array(
                                row.into_iter()
                                    .map(|text| Value::Str(text.into()))
                                    .collect(),
                            )
                        })
                        .collect(),
                )),
                Err(error) => err(&error),
            })
        }
        Builtin::ToCsv => {
            let rows = list_at(&values, 0, span, "to_csv")?;
            let mut out = String::new();
            for (row_index, row) in rows.into_iter().enumerate() {
                let Value::Array(cells) = row else {
                    return Err(fail(span, "to_csv needs a list of lists of text"));
                };
                if row_index > 0 {
                    out.push('\n');
                }
                for (index, cell) in cells.into_iter().enumerate() {
                    let Value::Str(text) = cell else {
                        return Err(fail(span, "to_csv needs a list of lists of text"));
                    };
                    if index > 0 {
                        out.push(',');
                    }
                    out.push_str(&csv_cell(&text));
                }
            }
            Ok(Value::Str((out).into()))
        }
        Builtin::BytesOf => Ok(Value::Bytes(
            (text_at(&values, 0, span, "bytes")?.into_bytes()).into(),
        )),
        Builtin::Utf8 => {
            let bytes = bytes_at(&values, 0, span, "utf8")?;
            Ok(match String::from_utf8(bytes) {
                Ok(text) => ok(Value::Str((text).into())),
                Err(_) => err("bytes are not valid UTF-8"),
            })
        }
        Builtin::Hex => Ok(Value::Str(
            (hex_encode(&bytes_at(&values, 0, span, "hex")?)).into(),
        )),
        Builtin::Unhex => {
            let text = text_at(&values, 0, span, "unhex")?;
            Ok(match hex_decode(&text) {
                Some(bytes) => ok(Value::Bytes((bytes).into())),
                None => err("unhex needs an even number of hex digits"),
            })
        }
        Builtin::Base64 => Ok(Value::Str(
            (base64_encode(&bytes_at(&values, 0, span, "base64")?)).into(),
        )),
        Builtin::Unbase64 => {
            let text = text_at(&values, 0, span, "unbase64")?;
            Ok(match base64_decode(&text) {
                Some(bytes) => ok(Value::Bytes((bytes).into())),
                None => err("unbase64 needs standard base64 text"),
            })
        }
        Builtin::Sha256 => Ok(Value::Str(
            (hex_encode(&sha256(&bytes_at(&values, 0, span, "sha256")?))).into(),
        )),
        Builtin::Gzip => {
            let bytes = bytes_at(&values, 0, span, "gzip")?;
            let mut encoder = GzEncoder::new(bytes.as_slice(), Compression::default());
            let mut out = Vec::new();
            Ok(match encoder.read_to_end(&mut out) {
                Ok(_) => ok(Value::Bytes((out).into())),
                Err(error) => err(&error.to_string()),
            })
        }
        Builtin::ToJson => {
            let value = values
                .first()
                .ok_or_else(|| fail(span, "to_json expects 1 argument"))?;
            match encode_json(value) {
                Ok(text) => Ok(Value::Str((text).into())),
                Err(message) => Err(fail(span, message)),
            }
        }
        Builtin::JsonGet => {
            let (text, path) = two_text(&values, span, "json_get")?;
            Ok(match json_get(&text, &path) {
                Ok(found) => ok(Value::Str((found).into())),
                Err(message) => err(&message),
            })
        }
        Builtin::Gunzip => {
            let bytes = bytes_at(&values, 0, span, "gunzip")?;
            let mut decoder = GzDecoder::new(bytes.as_slice());
            let mut out = Vec::new();
            Ok(match decoder.read_to_end(&mut out) {
                Ok(_) => ok(Value::Bytes((out).into())),
                Err(error) => err(&error.to_string()),
            })
        }
        which if crate::apps::handles(which) => crate::apps::call(which, values, host, span),
        _ => Err(fail(span, "this builtin is handled by the virtual machine")),
    }
}

fn pop_end(mut items: Vec<Value>) -> Result<Value, RuntimeError> {
    match items.pop() {
        Some(item) => Ok(some(Value::Pair(
            Box::new(item),
            Box::new(Value::Array((items).into())),
        ))),
        None => Ok(none()),
    }
}

fn pop_front(mut items: Vec<Value>) -> Result<Value, RuntimeError> {
    if items.is_empty() {
        return Ok(none());
    }
    let item = items.remove(0);
    Ok(some(Value::Pair(
        Box::new(item),
        Box::new(Value::Array((items).into())),
    )))
}

fn heap_pop(mut items: Vec<Value>, span: Span) -> Result<Value, RuntimeError> {
    if items.is_empty() {
        return Ok(none());
    }
    let last = items.len() - 1;
    items.swap(0, last);
    let item = items.pop().unwrap();
    sift_down(&mut items, span)?;
    Ok(some(Value::Pair(
        Box::new(item),
        Box::new(Value::Array((items).into())),
    )))
}

fn sift_up(items: &mut [Value], span: Span) -> Result<(), RuntimeError> {
    let mut index = items.len().saturating_sub(1);
    while index > 0 {
        let parent = (index - 1) / 2;
        if compare(&items[index], &items[parent], span)? >= 0 {
            break;
        }
        items.swap(index, parent);
        index = parent;
    }
    Ok(())
}

fn sift_down(items: &mut [Value], span: Span) -> Result<(), RuntimeError> {
    let mut index = 0;
    loop {
        let left = index * 2 + 1;
        let right = left + 1;
        let mut smallest = index;
        if left < items.len() && compare(&items[left], &items[smallest], span)? < 0 {
            smallest = left;
        }
        if right < items.len() && compare(&items[right], &items[smallest], span)? < 0 {
            smallest = right;
        }
        if smallest == index {
            break;
        }
        items.swap(index, smallest);
        index = smallest;
    }
    Ok(())
}

fn sort_values(items: &mut [Value], span: Span) -> Result<(), RuntimeError> {
    for i in 1..items.len() {
        let mut j = i;
        while j > 0 && compare(&items[j], &items[j - 1], span)? < 0 {
            items.swap(j, j - 1);
            j -= 1;
        }
    }
    Ok(())
}

pub fn compare(left: &Value, right: &Value, span: Span) -> Result<i32, RuntimeError> {
    match (left, right) {
        (Value::Int(a), Value::Int(b)) => Ok(a.cmp(b) as i32),
        (Value::Float(a), Value::Float(b)) => Ok(f64::from_bits(*a)
            .partial_cmp(&f64::from_bits(*b))
            .map(|order| order as i32)
            .unwrap_or(0)),
        (Value::Str(a), Value::Str(b)) => Ok(a.cmp(b) as i32),
        _ => Err(fail(
            span,
            "sort needs whole, real, or text values of one type",
        )),
    }
}

fn clamp(values: &[Value], span: Span) -> Result<Value, RuntimeError> {
    let (Some(value), Some(low), Some(high)) = (values.first(), values.get(1), values.get(2))
    else {
        return Err(fail(span, "clamp needs a value, a low, and a high"));
    };
    match (value, low, high) {
        (Value::Int(value), Value::Int(low), Value::Int(high)) => {
            if low > high {
                return Err(fail(span, "clamp needs low <= high"));
            }
            Ok(Value::Int((*value).clamp(*low, *high)))
        }
        _ => {
            let Some(value) = as_float(value) else {
                return Err(fail(span, "clamp needs numbers"));
            };
            let Some(low) = as_float(low) else {
                return Err(fail(span, "clamp needs numbers"));
            };
            let Some(high) = as_float(high) else {
                return Err(fail(span, "clamp needs numbers"));
            };
            if low > high {
                return Err(fail(span, "clamp needs low <= high"));
            }
            Ok(Value::Float(value.clamp(low, high).to_bits()))
        }
    }
}

fn as_float(value: &Value) -> Option<f64> {
    match value {
        Value::Float(bits) => Some(f64::from_bits(*bits)),
        Value::Int(number) => Some(*number as f64),
        _ => None,
    }
}

fn next_rand(state: &mut u64) -> u64 {
    let mut value = *state;
    value ^= value << 13;
    value ^= value >> 7;
    value ^= value << 17;
    *state = value;
    value
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn format_stamp(ms: i64, offset_min: i32) -> Option<String> {
    let shifted = ms.checked_add(i64::from(offset_min) * 60_000)?;
    let (year, month, day, hour, minute, second, milli) = civil(shifted)?;
    let zone = if offset_min == 0 {
        "Z".to_string()
    } else {
        let sign = if offset_min < 0 { '-' } else { '+' };
        let abs = offset_min.unsigned_abs();
        format!("{sign}{:02}:{:02}", abs / 60, abs % 60)
    };
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{milli:03}{zone}"
    ))
}

fn civil(ms: i64) -> Option<(i32, u32, u32, u32, u32, u32, u32)> {
    let mut days = ms.div_euclid(86_400_000);
    let mut tod = ms.rem_euclid(86_400_000);
    if tod < 0 {
        tod += 86_400_000;
        days -= 1;
    }
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let year = yoe as i32 + era as i32 * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    let hour = (tod / 3_600_000) as u32;
    let minute = ((tod / 60_000) % 60) as u32;
    let second = ((tod / 1000) % 60) as u32;
    let milli = (tod % 1000) as u32;
    Some((year, month, day, hour, minute, second, milli))
}

fn parse_offset(text: &str) -> Option<i32> {
    if text == "Z" || text == "z" {
        return Some(0);
    }
    let sign = match text.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let rest = &text[1..];
    let (hour, minute) = rest.split_once(':')?;
    let hour: i32 = hour.parse().ok()?;
    let minute: i32 = minute.parse().ok()?;
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) {
        return None;
    }
    Some(sign * (hour * 60 + minute))
}

fn parse_stamp(text: &str) -> Option<i64> {
    let text = text.trim();
    let (date, rest) = text.split_once('T')?;
    let mut parts = date.split('-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (clock, offset) =
        if let Some(clock) = rest.strip_suffix('Z').or_else(|| rest.strip_suffix('z')) {
            (clock, 0)
        } else {
            let index = rest.rfind(['+', '-'])?;
            (&rest[..index], parse_offset(&rest[index..])?)
        };
    let (hms, milli) = if let Some((hms, frac)) = clock.split_once('.') {
        let mut digits = frac.chars().take(3).collect::<String>();
        while digits.len() < 3 {
            digits.push('0');
        }
        (hms, digits.parse::<u32>().ok()?)
    } else {
        (clock, 0)
    };
    let mut parts = hms.split(':');
    let hour: u32 = parts.next()?.parse().ok()?;
    let minute: u32 = parts.next()?.parse().ok()?;
    let second: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    let tod = i64::from(hour) * 3_600_000
        + i64::from(minute) * 60_000
        + i64::from(second) * 1000
        + i64::from(milli);
    Some(days * 86_400_000 + tod - i64::from(offset) * 60_000)
}

fn days_from_civil(year: i32, month: u32, day: u32) -> Option<i64> {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400) as u32;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(i64::from(era) * 146_097 + i64::from(doe) - 719_468)
}

fn read_chunk(path: &Path, offset: u64, count: usize) -> Result<Vec<u8>, String> {
    use std::io::{Seek, SeekFrom};
    let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
    file.seek(SeekFrom::Start(offset))
        .map_err(|error| error.to_string())?;
    let mut buf = vec![0; count];
    let read = file.read(&mut buf).map_err(|error| error.to_string())?;
    buf.truncate(read);
    Ok(buf)
}

fn temp_path(dir: bool) -> Result<String, String> {
    let base = std::env::temp_dir();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let stamp = now_ms();
    let pid = std::process::id();
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = base.join(format!("jtminus-{pid}-{stamp}-{seq}"));
    if dir {
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
    } else {
        std::fs::write(&path, []).map_err(|error| error.to_string())?;
    }
    Ok(path.to_string_lossy().into_owned())
}

fn normalize(path: &str) -> String {
    let mut parts = Vec::new();
    for component in Path::new(path).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop();
            }
            other => parts.push(other.as_os_str().to_string_lossy().into_owned()),
        }
    }
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join(std::path::MAIN_SEPARATOR_STR)
    }
}

fn path_part(path: &str, pick: impl Fn(&Path) -> Option<String>) -> Value {
    match pick(Path::new(path)) {
        Some(part) => some(Value::Str((part).into())),
        None => none(),
    }
}

fn resolve(base: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

fn file_unit(
    base: &Path,
    values: &[Value],
    span: Span,
    name: &str,
    op: impl Fn(&Path) -> std::io::Result<()>,
) -> Result<Value, RuntimeError> {
    let path = resolve(base, &text_at(values, 0, span, name)?);
    Ok(io_unit(op(&path)))
}

fn io_unit(result: std::io::Result<()>) -> Value {
    match result {
        Ok(()) => ok(Value::Unit),
        Err(error) => err(&error.to_string()),
    }
}

fn parse_csv(text: &str) -> Result<Vec<Vec<String>>, String> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    let mut saw = false;
    while let Some(ch) = chars.next() {
        saw = true;
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cell.push('"');
                } else {
                    quoted = false;
                }
            } else {
                cell.push(ch);
            }
            continue;
        }
        match ch {
            '"' if cell.is_empty() => quoted = true,
            ',' => {
                row.push(std::mem::take(&mut cell));
            }
            '\n' => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            '\r' => {}
            other => cell.push(other),
        }
    }
    if quoted {
        return Err("csv has an unclosed quote".to_string());
    }
    if saw || !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    Ok(rows)
}

fn csv_cell(text: &str) -> String {
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0xf) as usize] as char);
    }
    out
}

fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    for pair in bytes.chunks(2) {
        let hi = hex_digit(pair[0])?;
        let lo = hex_digit(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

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
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = text
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if !clean.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::new();
    for chunk in clean.chunks(4) {
        let mut nums = [0u8; 4];
        let mut pad = 0;
        for (index, byte) in chunk.iter().enumerate() {
            if *byte == b'=' {
                pad += 1;
                nums[index] = 0;
            } else if pad > 0 {
                return None;
            } else {
                nums[index] = base64_digit(*byte)?;
            }
        }
        let triple = ((nums[0] as u32) << 18)
            | ((nums[1] as u32) << 12)
            | ((nums[2] as u32) << 6)
            | nums[3] as u32;
        out.push((triple >> 16) as u8);
        if pad < 2 {
            out.push((triple >> 8) as u8);
        }
        if pad < 1 {
            out.push(triple as u8);
        }
    }
    Some(out)
}

fn base64_digit(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

pub(crate) fn sha256(bytes: &[u8]) -> [u8; 32] {
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut data = bytes.to_vec();
    let bit_len = (bytes.len() as u64) * 8;
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in data.chunks(64) {
        let mut w = [0u32; 64];
        for index in 0..16 {
            w[index] = u32::from_be_bytes(chunk[index * 4..index * 4 + 4].try_into().unwrap());
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let k: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
            0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
            0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
            0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
            0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
            0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
            0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
            0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        let mut a = state[0];
        let mut b = state[1];
        let mut c = state[2];
        let mut d = state[3];
        let mut e = state[4];
        let mut f = state[5];
        let mut g = state[6];
        let mut h = state[7];
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k[index])
                .wrapping_add(w[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }
    let mut out = [0u8; 32];
    for (index, word) in state.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// A small pattern language: literals, `.`, `*`, `+`, `?`, `^`, `$`,
/// classes, and `\d`, `\w`, `\s`. The first match is the whole capture.
fn regex_find(text: &str, pattern: &str) -> Result<Option<String>, String> {
    let chars: Vec<char> = text.chars().collect();
    let anchored = pattern.starts_with('^');
    let body = if anchored { &pattern[1..] } else { pattern };
    let (nodes, end_anchor) = parse_pattern(body)?;
    let starts: Vec<usize> = if anchored {
        vec![0]
    } else {
        (0..=chars.len()).collect()
    };
    for start in starts {
        if let Some(end) = match_nodes(&nodes, &chars, start, end_anchor) {
            return Ok(Some(chars[start..end].iter().collect()));
        }
    }
    Ok(None)
}

#[derive(Clone)]
enum Atom {
    Lit(char),
    Any,
    Class { negate: bool, chars: Vec<char> },
}

#[derive(Clone)]
struct NodePat {
    atom: Atom,
    min: usize,
    max: Option<usize>,
}

fn parse_pattern(pattern: &str) -> Result<(Vec<NodePat>, bool), String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut nodes = Vec::new();
    let mut index = 0;
    let mut end_anchor = false;
    while index < chars.len() {
        if chars[index] == '$' && index + 1 == chars.len() {
            end_anchor = true;
            break;
        }
        let atom = match chars[index] {
            '.' => {
                index += 1;
                Atom::Any
            }
            '[' => {
                index += 1;
                let negate = chars.get(index) == Some(&'^');
                if negate {
                    index += 1;
                }
                let mut class = Vec::new();
                while index < chars.len() && chars[index] != ']' {
                    if index + 2 < chars.len() && chars[index + 1] == '-' && chars[index + 2] != ']'
                    {
                        let start = chars[index];
                        let end = chars[index + 2];
                        for code in start as u32..=end as u32 {
                            if let Some(ch) = char::from_u32(code) {
                                class.push(ch);
                            }
                        }
                        index += 3;
                    } else {
                        class.push(chars[index]);
                        index += 1;
                    }
                }
                if chars.get(index) != Some(&']') {
                    return Err("pattern has an unclosed class".to_string());
                }
                index += 1;
                Atom::Class {
                    negate,
                    chars: class,
                }
            }
            '\\' => {
                index += 1;
                let Some(next) = chars.get(index).copied() else {
                    return Err("pattern ends with a backslash".to_string());
                };
                index += 1;
                match next {
                    'd' => Atom::Class {
                        negate: false,
                        chars: ('0'..='9').collect(),
                    },
                    'w' => Atom::Class {
                        negate: false,
                        chars: ('a'..='z')
                            .chain('A'..='Z')
                            .chain('0'..='9')
                            .chain(std::iter::once('_'))
                            .collect(),
                    },
                    's' => Atom::Class {
                        negate: false,
                        chars: vec![' ', '\t', '\n', '\r'],
                    },
                    other => Atom::Lit(other),
                }
            }
            other => {
                index += 1;
                Atom::Lit(other)
            }
        };
        let (min, max) = match chars.get(index) {
            Some('*') => {
                index += 1;
                (0, None)
            }
            Some('+') => {
                index += 1;
                (1, None)
            }
            Some('?') => {
                index += 1;
                (0, Some(1))
            }
            _ => (1, Some(1)),
        };
        nodes.push(NodePat { atom, min, max });
    }
    Ok((nodes, end_anchor))
}

fn match_nodes(nodes: &[NodePat], chars: &[char], start: usize, end_anchor: bool) -> Option<usize> {
    fn rec(nodes: &[NodePat], chars: &[char], at: usize, end_anchor: bool) -> Option<usize> {
        let Some((node, rest)) = nodes.split_first() else {
            if end_anchor && at != chars.len() {
                return None;
            }
            return Some(at);
        };
        let mut count = 0;
        let mut cursor = at;
        while node.max.is_none_or(|max| count < max)
            && cursor < chars.len()
            && atom_matches(&node.atom, chars[cursor])
        {
            cursor += 1;
            count += 1;
        }
        while count >= node.min {
            if let Some(end) = rec(rest, chars, at + count, end_anchor) {
                return Some(end);
            }
            if count == 0 {
                break;
            }
            count -= 1;
        }
        None
    }
    rec(nodes, chars, start, end_anchor)
}

fn atom_matches(atom: &Atom, ch: char) -> bool {
    match atom {
        Atom::Lit(expected) => *expected == ch,
        Atom::Any => ch != '\n',
        Atom::Class { negate, chars } => chars.contains(&ch) != *negate,
    }
}

pub(crate) fn text_at(
    values: &[Value],
    index: usize,
    span: Span,
    name: &str,
) -> Result<String, RuntimeError> {
    match values.get(index) {
        Some(Value::Str(text)) => Ok((text.clone()).to_string()),
        _ => Err(fail(span, format!("{name} needs text"))),
    }
}

pub(crate) fn int_at(
    values: &[Value],
    index: usize,
    span: Span,
    name: &str,
) -> Result<i64, RuntimeError> {
    match values.get(index) {
        Some(Value::Int(value)) => Ok(*value),
        _ => Err(fail(span, format!("{name} needs a whole number"))),
    }
}

fn list_at(
    values: &[Value],
    index: usize,
    span: Span,
    name: &str,
) -> Result<Vec<Value>, RuntimeError> {
    match values.get(index) {
        Some(Value::Array(items)) => Ok((items.clone()).to_vec()),
        _ => Err(fail(span, format!("{name} needs a list"))),
    }
}

fn map_at(
    values: &[Value],
    index: usize,
    span: Span,
    name: &str,
) -> Result<Vec<(Value, Value)>, RuntimeError> {
    match values.get(index) {
        Some(Value::Map(pairs)) => Ok((pairs.clone()).to_vec()),
        _ => Err(fail(span, format!("{name} needs a table"))),
    }
}

fn set_at(
    values: &[Value],
    index: usize,
    span: Span,
    name: &str,
) -> Result<Vec<Value>, RuntimeError> {
    match values.get(index) {
        Some(Value::Set(items)) => Ok((items.clone()).to_vec()),
        _ => Err(fail(span, format!("{name} needs a set"))),
    }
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

fn value_at(values: &[Value], index: usize, span: Span, name: &str) -> Result<Value, RuntimeError> {
    values
        .get(index)
        .cloned()
        .ok_or_else(|| fail(span, format!("{name} needs a value")))
}

fn two_text(values: &[Value], span: Span, name: &str) -> Result<(String, String), RuntimeError> {
    Ok((
        text_at(values, 0, span, name)?,
        text_at(values, 1, span, name)?,
    ))
}

fn three_text(
    values: &[Value],
    span: Span,
    name: &str,
) -> Result<(String, String, String), RuntimeError> {
    Ok((
        text_at(values, 0, span, name)?,
        text_at(values, 1, span, name)?,
        text_at(values, 2, span, name)?,
    ))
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

pub(crate) fn ok(value: Value) -> Value {
    Value::Enum {
        name: "Result".to_string(),
        variant: "Ok".to_string(),
        fields: (vec![value]).into(),
    }
}

pub(crate) fn err(message: &str) -> Value {
    Value::Enum {
        name: "Result".to_string(),
        variant: "Err".to_string(),
        fields: (vec![Value::Str((message.to_string()).into())]).into(),
    }
}

pub(crate) fn fail(span: Span, detail: impl Into<String>) -> RuntimeError {
    RuntimeError {
        span,
        kind: RuntimeErrorKind::TypeError(detail.into()),
    }
}

fn encode_json(value: &Value) -> Result<String, String> {
    Ok(match value {
        Value::Int(number) => number.to_string(),
        Value::Float(bits) => {
            let number = f64::from_bits(*bits);
            if !number.is_finite() {
                return Err("to_json cannot write a non-finite real".to_string());
            }
            number.to_string()
        }
        Value::Bool(true) => "true".to_string(),
        Value::Bool(false) => "false".to_string(),
        Value::Str(text) => json_string(text),
        Value::Unit => "null".to_string(),
        Value::Array(items) => {
            let mut out = String::from("[");
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&encode_json(item)?);
            }
            out.push(']');
            out
        }
        Value::Map(pairs) => {
            let mut out = String::from("{");
            for (index, (key, item)) in pairs.iter().enumerate() {
                let Value::Str(name) = key else {
                    return Err("to_json needs text keys".to_string());
                };
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&json_string(name));
                out.push(':');
                out.push_str(&encode_json(item)?);
            }
            out.push('}');
            out
        }
        Value::Enum {
            name,
            variant,
            fields,
        } if name == "Option" && variant == "None" => {
            let _ = fields;
            "null".to_string()
        }
        Value::Enum {
            name,
            variant,
            fields,
        } if name == "Option" && variant == "Some" => encode_json(&fields[0])?,
        other => {
            return Err(format!("to_json cannot write {}", other.type_name()));
        }
    })
}

fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

#[derive(Clone, Debug)]
enum Json {
    Null,
    Bool(bool),
    Number(String),
    Text(String),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
}

fn json_get(text: &str, path: &str) -> Result<String, String> {
    let value = parse_json(text)?;
    let mut current = &value;
    if !path.is_empty() {
        for part in path.split('.') {
            current = match current {
                Json::Object(fields) => fields
                    .iter()
                    .find(|(name, _)| name == part)
                    .map(|(_, value)| value)
                    .ok_or_else(|| format!("no field `{part}`"))?,
                Json::List(items) => {
                    let index: usize = part
                        .parse()
                        .map_err(|_| format!("`{part}` is not a list index"))?;
                    items.get(index).ok_or_else(|| format!("no item {index}"))?
                }
                _ => return Err(format!("cannot read `{part}`")),
            };
        }
    }
    Ok(match current {
        Json::Null => "null".to_string(),
        Json::Bool(true) => "true".to_string(),
        Json::Bool(false) => "false".to_string(),
        Json::Number(number) => number.clone(),
        Json::Text(text) => text.clone(),
        other => render_json(other),
    })
}

fn render_json(value: &Json) -> String {
    match value {
        Json::Null => "null".to_string(),
        Json::Bool(flag) => flag.to_string(),
        Json::Number(number) => number.clone(),
        Json::Text(text) => json_string(text),
        Json::List(items) => {
            let parts: Vec<String> = items.iter().map(render_json).collect();
            format!("[{}]", parts.join(","))
        }
        Json::Object(fields) => {
            let parts: Vec<String> = fields
                .iter()
                .map(|(name, value)| format!("{}:{}", json_string(name), render_json(value)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}

fn parse_json(text: &str) -> Result<Json, String> {
    let mut parser = JsonParser {
        bytes: text.as_bytes(),
        index: 0,
    };
    let value = parser.value()?;
    parser.skip();
    if parser.index != parser.bytes.len() {
        return Err("extra text after JSON".to_string());
    }
    Ok(value)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    index: usize,
}

impl JsonParser<'_> {
    fn skip(&mut self) {
        while self
            .bytes
            .get(self.index)
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            self.index += 1;
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.skip();
        match self.bytes.get(self.index).copied() {
            Some(b'n') => self.literal(b"null", Json::Null),
            Some(b't') => self.literal(b"true", Json::Bool(true)),
            Some(b'f') => self.literal(b"false", Json::Bool(false)),
            Some(b'"') => Ok(Json::Text(self.string()?)),
            Some(b'[') => self.list(),
            Some(b'{') => self.object(),
            Some(b'-') | Some(b'0'..=b'9') => self.number(),
            _ => Err("expected a JSON value".to_string()),
        }
    }

    fn literal(&mut self, word: &[u8], value: Json) -> Result<Json, String> {
        if self.bytes.get(self.index..self.index + word.len()) == Some(word) {
            self.index += word.len();
            Ok(value)
        } else {
            Err("expected a JSON value".to_string())
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.index += 1;
        let mut out = String::new();
        while let Some(byte) = self.bytes.get(self.index).copied() {
            self.index += 1;
            match byte {
                b'"' => return Ok(out),
                b'\\' => {
                    let escaped = self
                        .bytes
                        .get(self.index)
                        .copied()
                        .ok_or_else(|| "unterminated JSON string".to_string())?;
                    self.index += 1;
                    out.push(match escaped {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        _ => return Err("unsupported JSON escape".to_string()),
                    });
                }
                _ => {
                    let start = self.index - 1;
                    let width = utf8_width(byte);
                    let end = start + width;
                    let slice = self
                        .bytes
                        .get(start..end)
                        .ok_or_else(|| "invalid JSON text".to_string())?;
                    out.push_str(
                        std::str::from_utf8(slice).map_err(|_| "invalid JSON text".to_string())?,
                    );
                    self.index = end;
                }
            }
        }
        Err("unterminated JSON string".to_string())
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.index;
        if self.bytes.get(self.index) == Some(&b'-') {
            self.index += 1;
        }
        while self.bytes.get(self.index).is_some_and(|byte| {
            byte.is_ascii_digit() || matches!(byte, b'.' | b'e' | b'E' | b'+' | b'-')
        }) {
            self.index += 1;
        }
        let text = std::str::from_utf8(&self.bytes[start..self.index])
            .map_err(|_| "invalid JSON number".to_string())?;
        if text.parse::<f64>().is_err() {
            return Err("invalid JSON number".to_string());
        }
        Ok(Json::Number(text.to_string()))
    }

    fn list(&mut self) -> Result<Json, String> {
        self.index += 1;
        let mut items = Vec::new();
        self.skip();
        if self.bytes.get(self.index) == Some(&b']') {
            self.index += 1;
            return Ok(Json::List(items));
        }
        loop {
            items.push(self.value()?);
            self.skip();
            match self.bytes.get(self.index).copied() {
                Some(b',') => self.index += 1,
                Some(b']') => {
                    self.index += 1;
                    return Ok(Json::List(items));
                }
                _ => return Err("expected `,` or `]`".to_string()),
            }
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.index += 1;
        let mut fields = Vec::new();
        self.skip();
        if self.bytes.get(self.index) == Some(&b'}') {
            self.index += 1;
            return Ok(Json::Object(fields));
        }
        loop {
            self.skip();
            if self.bytes.get(self.index) != Some(&b'"') {
                return Err("expected a JSON field name".to_string());
            }
            let name = self.string()?;
            self.skip();
            if self.bytes.get(self.index) != Some(&b':') {
                return Err("expected `:`".to_string());
            }
            self.index += 1;
            let value = self.value()?;
            fields.push((name, value));
            self.skip();
            match self.bytes.get(self.index).copied() {
                Some(b',') => self.index += 1,
                Some(b'}') => {
                    self.index += 1;
                    return Ok(Json::Object(fields));
                }
                _ => return Err("expected `,` or `}`".to_string()),
            }
        }
    }
}

fn utf8_width(byte: u8) -> usize {
    if byte < 0x80 {
        1
    } else if byte < 0xE0 {
        2
    } else if byte < 0xF0 {
        3
    } else {
        4
    }
}

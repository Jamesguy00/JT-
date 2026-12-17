//! A byte-oriented lexer.

use crate::span::Span;
use crate::token::{SyntaxError, Token, TokenKind};

pub fn lex(source: &str) -> Result<Vec<Token>, SyntaxError> {
    lex_range(source, 0, source.len())
}

/// Lex `source[start..end]`. Spans are absolute offsets into `source`.
pub(crate) fn lex_range(source: &str, start: usize, end: usize) -> Result<Vec<Token>, SyntaxError> {
    let bytes = source.as_bytes();
    let end = end.min(bytes.len());
    let mut index = start;
    let mut tokens = Vec::new();
    while index < end {
        let token_start = index;
        let byte = bytes[index];
        match byte {
            b' ' | b'\t' | b'\r' | b'\n' => index += 1,
            b'/' if index + 1 < end && bytes[index + 1] == b'/' => {
                index += 2;
                while index < end && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'(' => push(&mut tokens, TokenKind::LParen, &mut index),
            b')' => push(&mut tokens, TokenKind::RParen, &mut index),
            b'[' => push(&mut tokens, TokenKind::LBracket, &mut index),
            b']' => push(&mut tokens, TokenKind::RBracket, &mut index),
            b'{' => push(&mut tokens, TokenKind::LBrace, &mut index),
            b'}' => push(&mut tokens, TokenKind::RBrace, &mut index),
            b',' => push(&mut tokens, TokenKind::Comma, &mut index),
            b';' => push(&mut tokens, TokenKind::Semicolon, &mut index),
            b':' if peek(bytes, index + 1, end) == Some(b':') => {
                tokens.push(token(TokenKind::ColonColon, token_start, index + 2));
                index += 2;
            }
            b':' => push(&mut tokens, TokenKind::Colon, &mut index),
            b'+' => push(&mut tokens, TokenKind::Plus, &mut index),
            b'*' => push(&mut tokens, TokenKind::Star, &mut index),
            b'%' => push(&mut tokens, TokenKind::Percent, &mut index),
            b'-' if peek(bytes, index + 1, end) == Some(b'>') => {
                tokens.push(token(TokenKind::Arrow, token_start, index + 2));
                index += 2;
            }
            b'-' => push(&mut tokens, TokenKind::Minus, &mut index),
            b'/' => push(&mut tokens, TokenKind::Slash, &mut index),
            b'.' if peek(bytes, index + 1, end) == Some(b'.') => {
                tokens.push(token(TokenKind::DotDot, token_start, index + 2));
                index += 2;
            }
            b'.' if dot_starts_field(bytes, index, end) => {
                push(&mut tokens, TokenKind::Dot, &mut index);
            }
            b'?' => push(&mut tokens, TokenKind::Question, &mut index),
            b'=' if peek(bytes, index + 1, end) == Some(b'=') => {
                tokens.push(token(TokenKind::EqEq, token_start, index + 2));
                index += 2;
            }
            b'=' => push(&mut tokens, TokenKind::Eq, &mut index),
            b'!' if peek(bytes, index + 1, end) == Some(b'=') => {
                tokens.push(token(TokenKind::NotEq, token_start, index + 2));
                index += 2;
            }
            b'!' => push(&mut tokens, TokenKind::Bang, &mut index),
            b'<' if peek(bytes, index + 1, end) == Some(b'=') => {
                tokens.push(token(TokenKind::LtEq, token_start, index + 2));
                index += 2;
            }
            b'<' => push(&mut tokens, TokenKind::Lt, &mut index),
            b'>' if peek(bytes, index + 1, end) == Some(b'=') => {
                tokens.push(token(TokenKind::GtEq, token_start, index + 2));
                index += 2;
            }
            b'>' => push(&mut tokens, TokenKind::Gt, &mut index),
            b'&' if peek(bytes, index + 1, end) == Some(b'&') => {
                tokens.push(token(TokenKind::AndAnd, token_start, index + 2));
                index += 2;
            }
            b'|' if peek(bytes, index + 1, end) == Some(b'|') => {
                tokens.push(token(TokenKind::OrOr, token_start, index + 2));
                index += 2;
            }
            b'"' => tokens.push(lex_string(source, &mut index, end)?),
            b'0'..=b'9' => tokens.push(lex_number(source, &mut index, end)?),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => tokens.push(lex_ident(source, &mut index, end)),
            _ => {
                return Err(SyntaxError::new(
                    Span::new(token_start as u32, (token_start + 1) as u32),
                    format!("unexpected character '{}'", byte as char),
                ));
            }
        }
    }
    tokens.push(token(TokenKind::Eof, end, end));
    Ok(tokens)
}

fn push(tokens: &mut Vec<Token>, kind: TokenKind, index: &mut usize) {
    let start = *index;
    *index += 1;
    tokens.push(token(kind, start, *index));
}

fn token(kind: TokenKind, start: usize, end: usize) -> Token {
    Token {
        kind,
        span: Span::new(start as u32, end as u32),
    }
}

/// `.` starts a field when an identifier follows, ignoring spaces and newlines.
fn dot_starts_field(bytes: &[u8], dot: usize, end: usize) -> bool {
    let mut look = dot + 1;
    while look < end && matches!(bytes[look], b' ' | b'\t' | b'\r' | b'\n') {
        look += 1;
    }
    matches!(bytes.get(look), Some(b'a'..=b'z' | b'A'..=b'Z' | b'_'))
}

fn peek(bytes: &[u8], index: usize, end: usize) -> Option<u8> {
    if index < end {
        bytes.get(index).copied()
    } else {
        None
    }
}

fn lex_ident(source: &str, index: &mut usize, end: usize) -> Token {
    let start = *index;
    let bytes = source.as_bytes();
    *index += 1;
    while let Some(byte) = peek(bytes, *index, end) {
        if byte.is_ascii_alphanumeric() || byte == b'_' {
            *index += 1;
        } else {
            break;
        }
    }
    let text = &source[start..*index];
    let kind = TokenKind::keyword(text).unwrap_or_else(|| TokenKind::Ident(text.to_string()));
    token(kind, start, *index)
}

fn lex_number(source: &str, index: &mut usize, end: usize) -> Result<Token, SyntaxError> {
    let start = *index;
    let bytes = source.as_bytes();
    while matches!(peek(bytes, *index, end), Some(b'0'..=b'9')) {
        *index += 1;
    }
    // Digits are required on both sides of `.`. `1..2` stays an int, `..`, an int,
    // and `1.` is not a float.
    let is_float = peek(bytes, *index, end) == Some(b'.')
        && matches!(peek(bytes, *index + 1, end), Some(b'0'..=b'9'));
    if is_float {
        *index += 1;
        while matches!(peek(bytes, *index, end), Some(b'0'..=b'9')) {
            *index += 1;
        }
        let text = &source[start..*index];
        let value: f64 = text.parse().map_err(|_| {
            SyntaxError::new(
                Span::new(start as u32, *index as u32),
                format!("float `{text}` is not a valid f64"),
            )
        })?;
        if !value.is_finite() {
            return Err(SyntaxError::new(
                Span::new(start as u32, *index as u32),
                format!("float `{text}` is not a finite f64"),
            ));
        }
        return Ok(token(TokenKind::Float(value.to_bits()), start, *index));
    }
    let text = &source[start..*index];
    match text.parse::<i64>() {
        Ok(value) => Ok(token(TokenKind::Int(value), start, *index)),
        Err(_) => Err(SyntaxError::new(
            Span::new(start as u32, *index as u32),
            format!("integer `{text}` does not fit in i64"),
        )),
    }
}

fn lex_string(source: &str, index: &mut usize, limit: usize) -> Result<Token, SyntaxError> {
    let start = *index;
    let quoted = scan_quoted(source, start, limit)?;
    *index = quoted.end;
    let kind = if quoted.interpolated {
        TokenKind::Interp
    } else {
        TokenKind::Str(flatten_text(quoted.pieces))
    };
    Ok(token(kind, start, quoted.end))
}

/// One piece of a quoted string. Expression spans are absolute and exclude the braces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TemplatePiece {
    Text(String),
    Expr(Span),
}

pub(crate) struct Quoted {
    pub end: usize,
    pub pieces: Vec<TemplatePiece>,
    pub interpolated: bool,
}

/// Scan a quoted string starting at `start` (the opening `"`).
///
/// `{{` is a literal `{` and `}}` is a literal `}`. A single `{ ... }` is an
/// interpolation. The scan stops at `limit` so a nested lex does not read past
/// the expression that contains the string.
pub(crate) fn scan_quoted(source: &str, start: usize, limit: usize) -> Result<Quoted, SyntaxError> {
    let bytes = source.as_bytes();
    let limit = limit.min(bytes.len());
    if start >= limit || bytes.get(start) != Some(&b'"') {
        return Err(SyntaxError::new(
            Span::new(start as u32, (start.min(limit)) as u32),
            "unterminated string",
        ));
    }
    let mut index = start + 1;
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut interpolated = false;
    while index < limit {
        match bytes[index] {
            b'"' => {
                index += 1;
                push_text(&mut pieces, &mut text);
                return Ok(Quoted {
                    end: index,
                    pieces,
                    interpolated,
                });
            }
            b'\n' => {
                return Err(SyntaxError::new(
                    Span::new(start as u32, index as u32),
                    "unterminated string",
                ));
            }
            b'\\' => text.push(decode_escape(source, &mut index, limit, start)?),
            b'{' => {
                if peek(bytes, index + 1, limit) == Some(b'{') {
                    text.push('{');
                    index += 2;
                } else {
                    interpolated = true;
                    push_text(&mut pieces, &mut text);
                    let expr_start = index + 1;
                    index += 1;
                    skip_interpolation(source, &mut index, limit, expr_start)?;
                    let expr_end = index - 1;
                    pieces.push(TemplatePiece::Expr(Span::new(
                        expr_start as u32,
                        expr_end as u32,
                    )));
                }
            }
            b'}' => {
                if peek(bytes, index + 1, limit) == Some(b'}') {
                    text.push('}');
                    index += 2;
                } else {
                    text.push('}');
                    index += 1;
                }
            }
            _ => {
                let ch = source[index..limit].chars().next().ok_or_else(|| {
                    SyntaxError::new(Span::new(start as u32, index as u32), "unterminated string")
                })?;
                text.push(ch);
                index += ch.len_utf8();
            }
        }
    }
    Err(SyntaxError::new(
        Span::new(start as u32, index as u32),
        "unterminated string",
    ))
}

fn push_text(pieces: &mut Vec<TemplatePiece>, text: &mut String) {
    if !text.is_empty() {
        pieces.push(TemplatePiece::Text(std::mem::take(text)));
    }
}

fn flatten_text(pieces: Vec<TemplatePiece>) -> String {
    let mut value = String::new();
    for piece in pieces {
        match piece {
            TemplatePiece::Text(text) => value.push_str(&text),
            TemplatePiece::Expr(_) => unreachable!("plain string has no expression"),
        }
    }
    value
}

fn decode_escape(
    source: &str,
    index: &mut usize,
    limit: usize,
    string_start: usize,
) -> Result<char, SyntaxError> {
    let escape_at = *index;
    *index += 1;
    let bytes = source.as_bytes();
    let Some(escaped) = peek(bytes, *index, limit) else {
        return Err(SyntaxError::new(
            Span::new(string_start as u32, *index as u32),
            "unterminated string",
        ));
    };
    let decoded = match escaped {
        b'n' => '\n',
        b't' => '\t',
        b'\\' => '\\',
        b'"' => '"',
        other => {
            return Err(SyntaxError::new(
                Span::new(escape_at as u32, (*index + 1) as u32),
                format!("unknown string escape '\\{}'", other as char),
            ));
        }
    };
    *index += 1;
    Ok(decoded)
}

/// Consume an interpolation body starting just after `{`, leaving `index` just after `}`.
fn skip_interpolation(
    source: &str,
    index: &mut usize,
    limit: usize,
    expr_start: usize,
) -> Result<(), SyntaxError> {
    let bytes = source.as_bytes();
    let limit = limit.min(bytes.len());
    let mut depth = 1;
    while *index < limit {
        match bytes[*index] {
            b'"' => {
                let quoted = scan_quoted(source, *index, limit)?;
                *index = quoted.end;
            }
            b'{' => {
                depth += 1;
                *index += 1;
            }
            b'}' => {
                depth -= 1;
                *index += 1;
                if depth == 0 {
                    return Ok(());
                }
            }
            b'/' if peek(bytes, *index + 1, limit) == Some(b'/') => {
                *index += 2;
                while *index < limit && bytes[*index] != b'\n' {
                    *index += 1;
                }
            }
            _ => {
                let ch = source[*index..limit].chars().next().ok_or_else(|| {
                    SyntaxError::new(
                        Span::new(expr_start.saturating_sub(1) as u32, *index as u32),
                        "unterminated interpolation",
                    )
                })?;
                *index += ch.len_utf8();
            }
        }
    }
    Err(SyntaxError::new(
        Span::new(expr_start.saturating_sub(1) as u32, *index as u32),
        "unterminated interpolation",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexes_a_function_and_operators() {
        let tokens = lex("fn add(a, b) { a + b * 2 }").unwrap();
        assert!(matches!(tokens[0].kind, TokenKind::Fn));
        assert!(matches!(tokens[1].kind, TokenKind::Ident(ref name) if name == "add"));
        assert!(tokens.iter().any(|token| token.kind == TokenKind::Star));
        assert!(matches!(tokens.last().unwrap().kind, TokenKind::Eof));
    }

    #[test]
    fn lexes_string_escapes_and_skips_comments() {
        let tokens = lex("// note\n\"hi\\n\\t\\\"\\\\\"").unwrap();
        match &tokens[0].kind {
            TokenKind::Str(value) => assert_eq!(value, "hi\n\t\"\\"),
            other => panic!("expected string, got {other:?}"),
        }
    }

    #[test]
    fn rejects_an_unterminated_string() {
        let error = lex("\"oops").unwrap_err();
        assert_eq!(error.message, "unterminated string");
    }

    #[test]
    fn lexes_a_float_token() {
        let tokens = lex("1.5 10.0").unwrap();
        assert_eq!(tokens[0].kind, TokenKind::Float(1.5f64.to_bits()));
        assert_eq!(tokens[0].span, Span::new(0, 3));
        assert_eq!(tokens[1].kind, TokenKind::Float(10.0f64.to_bits()));
        assert_eq!(tokens[1].span, Span::new(4, 8));
    }

    #[test]
    fn dotdot_between_ints_is_not_a_float() {
        let tokens = lex("1..2").unwrap();
        assert_eq!(tokens[0].kind, TokenKind::Int(1));
        assert_eq!(tokens[1].kind, TokenKind::DotDot);
        assert_eq!(tokens[2].kind, TokenKind::Int(2));
        assert!(matches!(tokens[3].kind, TokenKind::Eof));
    }

    #[test]
    fn float_then_dotdot_stays_separate() {
        let tokens = lex("1.5..2.5").unwrap();
        assert_eq!(tokens[0].kind, TokenKind::Float(1.5f64.to_bits()));
        assert_eq!(tokens[1].kind, TokenKind::DotDot);
        assert_eq!(tokens[2].kind, TokenKind::Float(2.5f64.to_bits()));
    }

    #[test]
    fn trailing_dot_is_not_a_float() {
        let error = lex("1.").unwrap_err();
        assert!(error.message.contains("unexpected character"));
    }

    #[test]
    fn doubled_braces_are_literal_text() {
        let tokens = lex("\"a{{b}}\"").unwrap();
        match &tokens[0].kind {
            TokenKind::Str(value) => assert_eq!(value, "a{b}"),
            other => panic!("expected string, got {other:?}"),
        }
        let only = lex("\"{{\"").unwrap();
        match &only[0].kind {
            TokenKind::Str(value) => assert_eq!(value, "{"),
            other => panic!("expected string, got {other:?}"),
        }
    }

    #[test]
    fn interpolation_is_one_token_covering_the_quotes() {
        let source = "\"a{1}b\"";
        let tokens = lex(source).unwrap();
        assert_eq!(tokens[0].kind, TokenKind::Interp);
        assert_eq!(tokens[0].span, Span::new(0, source.len() as u32));
    }

    #[test]
    fn rejects_unknown_escapes_inside_and_outside_interpolation() {
        assert_eq!(
            lex("\"\\q\"").unwrap_err().message,
            "unknown string escape '\\q'"
        );
        assert_eq!(
            lex("\"a{\\\"\\q\\\"}\"").unwrap_err().message,
            "unknown string escape '\\q'"
        );
    }

    #[test]
    fn lexes_new_keywords_and_brackets() {
        let tokens = lex("for in break continue -> : [ ]").unwrap();
        let kinds: Vec<_> = tokens.into_iter().map(|token| token.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::For,
                TokenKind::In,
                TokenKind::Break,
                TokenKind::Continue,
                TokenKind::Arrow,
                TokenKind::Colon,
                TokenKind::LBracket,
                TokenKind::RBracket,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn lexes_dot_coloncolon_question_and_adt_keywords() {
        let tokens = lex("struct enum match p.x Shape::Dot x?").unwrap();
        let kinds: Vec<_> = tokens.into_iter().map(|token| token.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::Struct,
                TokenKind::Enum,
                TokenKind::Match,
                TokenKind::Ident("p".to_string()),
                TokenKind::Dot,
                TokenKind::Ident("x".to_string()),
                TokenKind::Ident("Shape".to_string()),
                TokenKind::ColonColon,
                TokenKind::Ident("Dot".to_string()),
                TokenKind::Ident("x".to_string()),
                TokenKind::Question,
                TokenKind::Eof,
            ]
        );
    }
}

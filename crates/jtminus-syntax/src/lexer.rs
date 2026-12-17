//! A byte-oriented lexer.

use crate::span::Span;
use crate::token::{SyntaxError, Token, TokenKind};

pub fn lex(source: &str) -> Result<Vec<Token>, SyntaxError> {
    let bytes = source.as_bytes();
    let mut index = 0;
    let mut tokens = Vec::new();
    while index < bytes.len() {
        let start = index;
        let byte = bytes[index];
        match byte {
            b' ' | b'\t' | b'\r' | b'\n' => index += 1,
            b'/' if index + 1 < bytes.len() && bytes[index + 1] == b'/' => {
                index += 2;
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            b'(' => push(&mut tokens, TokenKind::LParen, &mut index),
            b')' => push(&mut tokens, TokenKind::RParen, &mut index),
            b'{' => push(&mut tokens, TokenKind::LBrace, &mut index),
            b'}' => push(&mut tokens, TokenKind::RBrace, &mut index),
            b',' => push(&mut tokens, TokenKind::Comma, &mut index),
            b';' => push(&mut tokens, TokenKind::Semicolon, &mut index),
            b'+' => push(&mut tokens, TokenKind::Plus, &mut index),
            b'*' => push(&mut tokens, TokenKind::Star, &mut index),
            b'%' => push(&mut tokens, TokenKind::Percent, &mut index),
            b'-' => push(&mut tokens, TokenKind::Minus, &mut index),
            b'/' => push(&mut tokens, TokenKind::Slash, &mut index),
            b'=' if peek(bytes, index + 1) == Some(b'=') => {
                tokens.push(token(TokenKind::EqEq, start, index + 2));
                index += 2;
            }
            b'=' => push(&mut tokens, TokenKind::Eq, &mut index),
            b'!' if peek(bytes, index + 1) == Some(b'=') => {
                tokens.push(token(TokenKind::NotEq, start, index + 2));
                index += 2;
            }
            b'!' => push(&mut tokens, TokenKind::Bang, &mut index),
            b'<' if peek(bytes, index + 1) == Some(b'=') => {
                tokens.push(token(TokenKind::LtEq, start, index + 2));
                index += 2;
            }
            b'<' => push(&mut tokens, TokenKind::Lt, &mut index),
            b'>' if peek(bytes, index + 1) == Some(b'=') => {
                tokens.push(token(TokenKind::GtEq, start, index + 2));
                index += 2;
            }
            b'>' => push(&mut tokens, TokenKind::Gt, &mut index),
            b'&' if peek(bytes, index + 1) == Some(b'&') => {
                tokens.push(token(TokenKind::AndAnd, start, index + 2));
                index += 2;
            }
            b'|' if peek(bytes, index + 1) == Some(b'|') => {
                tokens.push(token(TokenKind::OrOr, start, index + 2));
                index += 2;
            }
            b'"' => tokens.push(lex_string(source, &mut index)?),
            b'0'..=b'9' => tokens.push(lex_int(source, &mut index)?),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => tokens.push(lex_ident(source, &mut index)),
            _ => {
                return Err(SyntaxError::new(
                    Span::new(start as u32, (start + 1) as u32),
                    format!("unexpected character '{}'", byte as char),
                ));
            }
        }
    }
    tokens.push(token(TokenKind::Eof, source.len(), source.len()));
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

fn peek(bytes: &[u8], index: usize) -> Option<u8> {
    bytes.get(index).copied()
}

fn lex_ident(source: &str, index: &mut usize) -> Token {
    let start = *index;
    let bytes = source.as_bytes();
    *index += 1;
    while let Some(byte) = peek(bytes, *index) {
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

fn lex_int(source: &str, index: &mut usize) -> Result<Token, SyntaxError> {
    let start = *index;
    let bytes = source.as_bytes();
    while matches!(peek(bytes, *index), Some(b'0'..=b'9')) {
        *index += 1;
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

fn lex_string(source: &str, index: &mut usize) -> Result<Token, SyntaxError> {
    let start = *index;
    let bytes = source.as_bytes();
    *index += 1;
    let mut value = String::new();
    while *index < bytes.len() {
        let byte = bytes[*index];
        match byte {
            b'"' => {
                *index += 1;
                return Ok(token(TokenKind::Str(value), start, *index));
            }
            b'\n' => {
                return Err(SyntaxError::new(
                    Span::new(start as u32, *index as u32),
                    "unterminated string",
                ));
            }
            b'\\' => {
                let escape_at = *index;
                *index += 1;
                let Some(escaped) = peek(bytes, *index) else {
                    return Err(SyntaxError::new(
                        Span::new(start as u32, *index as u32),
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
                value.push(decoded);
                *index += 1;
            }
            _ => {
                let ch = source[*index..].chars().next().unwrap();
                value.push(ch);
                *index += ch.len_utf8();
            }
        }
    }
    Err(SyntaxError::new(
        Span::new(start as u32, *index as u32),
        "unterminated string",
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
}

//! Scanner from source bytes to tokens.

use jtplus_span::Span;

use crate::token::{SyntaxError, Token, TokenKind};

pub fn lex(source: &str) -> Result<Vec<Token>, SyntaxError> {
    let mut lexer = Lexer {
        source,
        bytes: source.as_bytes(),
        pos: 0,
    };
    let mut tokens = Vec::new();
    loop {
        let token = lexer.next_token()?;
        let is_eof = matches!(token.kind, TokenKind::Eof);
        tokens.push(token);
        if is_eof {
            break;
        }
    }
    Ok(tokens)
}

struct Lexer<'a> {
    source: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn next_token(&mut self) -> Result<Token, SyntaxError> {
        self.skip_trivia()?;
        let start = self.pos;
        let Some(byte) = self.bytes.get(self.pos).copied() else {
            return Ok(self.token(TokenKind::Eof, start));
        };
        if byte.is_ascii_alphabetic() || byte == b'_' {
            return Ok(self.ident(start));
        }
        if byte.is_ascii_digit() {
            return self.number(start);
        }
        if byte == b'"' {
            return self.string(start);
        }
        self.pos += 1;
        let kind = match byte {
            b'(' => TokenKind::LParen,
            b')' => TokenKind::RParen,
            b'{' => TokenKind::LBrace,
            b'}' => TokenKind::RBrace,
            b',' => TokenKind::Comma,
            b':' => TokenKind::Colon,
            b';' => TokenKind::Semicolon,
            b'+' => TokenKind::Plus,
            b'*' => TokenKind::Star,
            b'-' => {
                if self.consume(b'>') {
                    TokenKind::Arrow
                } else {
                    TokenKind::Minus
                }
            }
            b'/' => TokenKind::Slash,
            b'!' => {
                if self.consume(b'=') {
                    TokenKind::NotEq
                } else {
                    TokenKind::Not
                }
            }
            b'=' => {
                if self.consume(b'=') {
                    TokenKind::EqEq
                } else {
                    TokenKind::Eq
                }
            }
            b'<' => {
                if self.consume(b'=') {
                    TokenKind::LtEq
                } else {
                    TokenKind::Lt
                }
            }
            b'>' => {
                if self.consume(b'=') {
                    TokenKind::GtEq
                } else {
                    TokenKind::Gt
                }
            }
            b'&' => {
                if self.consume(b'&') {
                    TokenKind::AndAnd
                } else {
                    return Err(self.bad(start, "expected `&&`"));
                }
            }
            b'|' => {
                if self.consume(b'|') {
                    TokenKind::OrOr
                } else {
                    return Err(self.bad(start, "expected `||`"));
                }
            }
            _ => {
                return Err(self.bad(start, format!("unexpected character `{}`", byte as char)));
            }
        };
        Ok(self.token(kind, start))
    }

    fn ident(&mut self, start: usize) -> Token {
        self.pos += 1;
        while self
            .bytes
            .get(self.pos)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            self.pos += 1;
        }
        let text = &self.source[start..self.pos];
        let kind = match text {
            "fn" => TokenKind::Fn,
            "let" => TokenKind::Let,
            "return" => TokenKind::Return,
            "if" => TokenKind::If,
            "else" => TokenKind::Else,
            "while" => TokenKind::While,
            "true" => TokenKind::True,
            "false" => TokenKind::False,
            "int" => TokenKind::IntType,
            "bool" => TokenKind::BoolType,
            "string" => TokenKind::StringType,
            _ => TokenKind::Ident(text.to_string()),
        };
        self.token(kind, start)
    }

    fn number(&mut self, start: usize) -> Result<Token, SyntaxError> {
        self.pos += 1;
        while self
            .bytes
            .get(self.pos)
            .is_some_and(|byte| byte.is_ascii_digit())
        {
            self.pos += 1;
        }
        let text = &self.source[start..self.pos];
        match text.parse::<i64>() {
            Ok(value) => Ok(self.token(TokenKind::IntLit(value), start)),
            Err(_) => Err(SyntaxError {
                span: self.span(start),
                message: format!("integer literal `{text}` does not fit in int"),
            }),
        }
    }

    fn string(&mut self, start: usize) -> Result<Token, SyntaxError> {
        self.pos += 1;
        let mut value = String::new();
        while let Some(byte) = self.bytes.get(self.pos).copied() {
            if byte == b'"' {
                self.pos += 1;
                return Ok(self.token(TokenKind::StrLit(value), start));
            }
            if byte == b'\n' || byte == b'\r' {
                return Err(self.bad(start, "unterminated string"));
            }
            if byte == b'\\' {
                let escape = self.pos;
                self.pos += 1;
                let Some(escaped) = self.bytes.get(self.pos).copied() else {
                    return Err(self.bad(start, "unterminated string"));
                };
                self.pos += 1;
                let ch = match escaped {
                    b'n' => '\n',
                    b't' => '\t',
                    b'r' => '\r',
                    b'\\' => '\\',
                    b'"' => '"',
                    _ => {
                        return Err(SyntaxError {
                            span: self.span(escape),
                            message: format!("unknown string escape `\\{}`", escaped as char),
                        });
                    }
                };
                value.push(ch);
                continue;
            }
            let ch = self.source[self.pos..]
                .chars()
                .next()
                .expect("byte starts a char");
            value.push(ch);
            self.pos += ch.len_utf8();
        }
        Err(self.bad(start, "unterminated string"))
    }

    fn skip_trivia(&mut self) -> Result<(), SyntaxError> {
        loop {
            match self.bytes.get(self.pos).copied() {
                Some(byte) if byte.is_ascii_whitespace() => self.pos += 1,
                Some(b'/') if self.bytes.get(self.pos + 1) == Some(&b'/') => {
                    self.pos += 2;
                    while self.bytes.get(self.pos).is_some_and(|byte| *byte != b'\n') {
                        self.pos += 1;
                    }
                }
                Some(b'/') if self.bytes.get(self.pos + 1) == Some(&b'*') => {
                    let start = self.pos;
                    self.pos += 2;
                    let mut closed = false;
                    while self.pos + 1 < self.bytes.len() {
                        if self.bytes[self.pos] == b'*' && self.bytes[self.pos + 1] == b'/' {
                            self.pos += 2;
                            closed = true;
                            break;
                        }
                        self.pos += 1;
                    }
                    if !closed {
                        return Err(self.bad(start, "unterminated block comment"));
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn consume(&mut self, expected: u8) -> bool {
        if self.bytes.get(self.pos) == Some(&expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn token(&self, kind: TokenKind, start: usize) -> Token {
        Token {
            kind,
            span: self.span(start),
        }
    }

    fn span(&self, start: usize) -> Span {
        Span::new(start as u32, self.pos as u32)
    }

    fn bad(&self, start: usize, message: impl Into<String>) -> SyntaxError {
        SyntaxError {
            span: self.span(start),
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexes_a_function() {
        let tokens = lex("fn main() { let n = 1; }").expect("lex");
        let kinds: Vec<_> = tokens.into_iter().map(|token| token.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TokenKind::Fn,
                TokenKind::Ident("main".to_string()),
                TokenKind::LParen,
                TokenKind::RParen,
                TokenKind::LBrace,
                TokenKind::Let,
                TokenKind::Ident("n".to_string()),
                TokenKind::Eq,
                TokenKind::IntLit(1),
                TokenKind::Semicolon,
                TokenKind::RBrace,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn string_escapes_and_comments() {
        let tokens = lex("// hi\n\"a\\n\" /* x */ +").expect("lex");
        assert!(matches!(tokens[0].kind, TokenKind::StrLit(ref value) if value == "a\n"));
        assert!(matches!(tokens[1].kind, TokenKind::Plus));
    }

    #[test]
    fn rejects_an_unterminated_string() {
        let error = lex("\"abc").expect_err("unterminated");
        assert!(error.message.contains("unterminated string"));
    }
}

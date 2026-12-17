//! Lexer tokens.

use crate::span::Span;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Fn,
    Let,
    Return,
    If,
    Else,
    While,
    For,
    In,
    Break,
    Continue,
    Struct,
    Enum,
    Match,
    Import,
    True,
    False,
    Ident(String),
    Int(i64),
    /// Bits of an `f64`.
    Float(u64),
    Str(String),
    /// Interpolated string. The token span covers the original quotes.
    /// The parser splits the text and the `{ ... }` expressions.
    Interp,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Eq,
    EqEq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Bang,
    AndAnd,
    OrOr,
    DotDot,
    Arrow,
    Colon,
    ColonColon,
    Dot,
    Question,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Semicolon,
    Eof,
}

impl TokenKind {
    pub fn keyword(ident: &str) -> Option<Self> {
        Some(match ident {
            "fn" => Self::Fn,
            "let" => Self::Let,
            "return" => Self::Return,
            "if" => Self::If,
            "else" => Self::Else,
            "while" => Self::While,
            "for" => Self::For,
            "in" => Self::In,
            "break" => Self::Break,
            "continue" => Self::Continue,
            "struct" => Self::Struct,
            "enum" => Self::Enum,
            "match" => Self::Match,
            "import" => Self::Import,
            "true" => Self::True,
            "false" => Self::False,
            _ => return None,
        })
    }
}

/// A lexical or syntactic error, before it is rendered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyntaxError {
    pub span: Span,
    pub message: String,
}

impl SyntaxError {
    pub fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
        }
    }
}

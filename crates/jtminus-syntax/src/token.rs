//! Lexer tokens for Seal.

use crate::span::Span;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Task,
    Hold,
    Redo,
    Yield,
    Ask,
    Else,
    Repeat,
    While,
    Each,
    In,
    Skip,
    Leave,
    Form,
    Choice,
    Promise,
    Fulfill,
    For,
    Error,
    Fail,
    Pair,
    Set,
    Bytes,
    Pick,
    Open,
    Shared,
    Show,
    Slot,
    Arm,
    Case,
    Of,
    With,
    Sharing,
    Do,
    When,
    Yes,
    No,
    Or,
    Back,
    To,
    Whole,
    Real,
    Flag,
    Text,
    NoneTy,
    List,
    Table,
    Maybe,
    Outcome,
    Got,
    Miss,
    Done,
    Stuck,
    Ident(String),
    Int(i64),
    /// Bits of an `f64`.
    Float(u64),
    Str(String),
    /// Interpolated string. The token span covers the original quotes.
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
    Colon,
    Comma,
    /// A sentence period. `1.` is an integer and this mark.
    Period,
    /// `.name` with no space, the closer of a clause.
    Closer(String),
    /// `'s` between a value and a field, or a choice and an arm.
    Field,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Eof,
}

impl TokenKind {
    pub fn keyword(ident: &str) -> Option<Self> {
        Some(match ident {
            "task" => Self::Task,
            "hold" => Self::Hold,
            "redo" => Self::Redo,
            "yield" => Self::Yield,
            "ask" => Self::Ask,
            "else" => Self::Else,
            "repeat" => Self::Repeat,
            "while" => Self::While,
            "each" => Self::Each,
            "in" => Self::In,
            "skip" => Self::Skip,
            "leave" => Self::Leave,
            "form" => Self::Form,
            "choice" => Self::Choice,
            "promise" => Self::Promise,
            "fulfill" => Self::Fulfill,
            "for" => Self::For,
            "error" => Self::Error,
            "fail" => Self::Fail,
            "pair" => Self::Pair,
            "set" => Self::Set,
            "bytes" => Self::Bytes,
            "pick" => Self::Pick,
            "open" => Self::Open,
            "shared" => Self::Shared,
            "show" => Self::Show,
            "slot" => Self::Slot,
            "arm" => Self::Arm,
            "case" => Self::Case,
            "of" => Self::Of,
            "with" => Self::With,
            "sharing" => Self::Sharing,
            "do" => Self::Do,
            "when" => Self::When,
            "yes" => Self::Yes,
            "no" => Self::No,
            "or" => Self::Or,
            "back" => Self::Back,
            "to" => Self::To,
            "whole" => Self::Whole,
            "real" => Self::Real,
            "flag" => Self::Flag,
            "text" => Self::Text,
            "none" => Self::NoneTy,
            "list" => Self::List,
            "table" => Self::Table,
            "maybe" => Self::Maybe,
            "outcome" => Self::Outcome,
            "got" => Self::Got,
            "miss" => Self::Miss,
            "done" => Self::Done,
            "stuck" => Self::Stuck,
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

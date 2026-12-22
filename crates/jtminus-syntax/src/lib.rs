//! Lexer, arena-backed AST, parser, and diagnostics for JT-.

#![forbid(unsafe_code)]

mod ast;
mod diag;
mod format;
mod lexer;
mod parser;
mod span;
mod token;

pub use ast::*;
pub use diag::{explain, render, Diagnostic, Severity};
pub use format::format_source;
pub use lexer::lex;
pub use parser::{parse, syntax_errors};
pub use span::{LineMap, Span};
pub use token::{SyntaxError, Token, TokenKind};

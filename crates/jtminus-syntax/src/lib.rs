//! Lexer, arena-backed AST, parser, and diagnostics for JT-.

#![forbid(unsafe_code)]

mod ast;
mod diag;
mod lexer;
mod parser;
mod span;
mod token;

pub use ast::*;
pub use diag::{render, Diagnostic, Severity};
pub use parser::parse;
pub use span::{LineMap, Span};
pub use token::{SyntaxError, Token, TokenKind};

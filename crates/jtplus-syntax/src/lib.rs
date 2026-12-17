//! Lexer and arena-allocated AST for JT+.

#![forbid(unsafe_code)]

mod ast;
mod lexer;
mod parser;
mod token;

pub use ast::*;
pub use parser::parse;
pub use token::{SyntaxError, Token, TokenKind};

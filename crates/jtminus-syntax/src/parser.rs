//! Recursive descent for statements, Pratt parsing for expressions.

use crate::ast::{Ast, BinaryOp, ExprId, ExprKind, Function, StmtId, StmtKind, UnaryOp};
use crate::lexer;
use crate::span::Span;
use crate::token::{SyntaxError, Token, TokenKind};

pub fn parse(source: &str) -> Result<Ast, SyntaxError> {
    let tokens = lexer::lex(source)?;
    Parser {
        tokens,
        index: 0,
        ast: Ast::new(),
        pending_tail: None,
    }
    .parse_program()
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
    ast: Ast,
    /// An expression parsed where a statement was expected, waiting for `;` or end.
    pending_tail: Option<ExprId>,
}

impl Parser {
    fn parse_program(mut self) -> Result<Ast, SyntaxError> {
        let mut functions = Vec::new();
        let mut top_stmts = Vec::new();
        let mut tail = None;
        while !self.at(&TokenKind::Eof) {
            if self.at(&TokenKind::Fn) {
                if tail.is_some() {
                    return Err(self.error("expected `;` after expression"));
                }
                functions.push(self.parse_function()?);
                continue;
            }
            if let Some(stmt) = self.parse_item()? {
                if tail.is_some() {
                    return Err(self.error("expected `;` after expression"));
                }
                top_stmts.push(stmt);
            } else if let Some(expr) = self.pending_tail.take() {
                if self.at(&TokenKind::Eof) {
                    tail = Some(expr);
                } else if self.is_blocky(expr) {
                    let span = self.ast.expr(expr).span;
                    top_stmts.push(self.ast.push_stmt(StmtKind::Expr(expr), span));
                } else {
                    return Err(self.error("expected `;` after expression"));
                }
            } else {
                return Err(self.error("expected statement"));
            }
        }
        self.ast.functions = functions;
        self.ast.top_stmts = top_stmts;
        self.ast.tail = tail;
        Ok(self.ast)
    }

    fn parse_function(&mut self) -> Result<Function, SyntaxError> {
        let start = self.bump().span;
        let name_token = self.expect_ident("expected function name")?;
        let (name, name_span) = match name_token.kind {
            TokenKind::Ident(name) => (name, name_token.span),
            _ => unreachable!("expect_ident returns an identifier"),
        };
        self.expect(&TokenKind::LParen, "expected `(`")?;
        let mut params = Vec::new();
        if !self.at(&TokenKind::RParen) {
            loop {
                let param = self.expect_ident("expected parameter name")?;
                match param.kind {
                    TokenKind::Ident(param_name) => params.push((param_name, param.span)),
                    _ => unreachable!("expect_ident returns an identifier"),
                }
                if self.at(&TokenKind::Comma) {
                    self.bump();
                    continue;
                }
                break;
            }
        }
        self.expect(&TokenKind::RParen, "expected `)`")?;
        let body = self.parse_block()?;
        let end = self.ast.expr(body).span;
        Ok(Function {
            name,
            name_span,
            params,
            body,
            span: start.cover(end),
        })
    }

    /// Parse one statement.
    ///
    /// A bare expression is parked on `pending_tail` so the caller can decide
    /// whether it is the block's value or needs a semicolon.
    fn parse_item(&mut self) -> Result<Option<StmtId>, SyntaxError> {
        if self.at(&TokenKind::Let) {
            return Ok(Some(self.parse_let()?));
        }
        if self.at(&TokenKind::While) {
            return Ok(Some(self.parse_while()?));
        }
        if self.at(&TokenKind::Return) {
            return Ok(Some(self.parse_return()?));
        }
        if self.at_assignment() {
            return Ok(Some(self.parse_assign()?));
        }
        if self.at(&TokenKind::Fn) {
            return Err(self.error("functions must be at the top level"));
        }
        let expr = self.parse_expr(0)?;
        if self.eat(&TokenKind::Semicolon) {
            let span = self.ast.expr(expr).span;
            return Ok(Some(self.ast.push_stmt(StmtKind::Expr(expr), span)));
        }
        self.pending_tail = Some(expr);
        Ok(None)
    }

    fn parse_let(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        let name_token = self.expect_ident("expected binding name")?;
        let (name, name_span) = match name_token.kind {
            TokenKind::Ident(name) => (name, name_token.span),
            _ => unreachable!("expect_ident returns an identifier"),
        };
        self.expect(&TokenKind::Eq, "expected `=`")?;
        let init = self.parse_expr(0)?;
        self.expect(&TokenKind::Semicolon, "expected `;`")?;
        let end = self.previous_span();
        Ok(self.ast.push_stmt(
            StmtKind::Let {
                name,
                name_span,
                init,
            },
            start.cover(end),
        ))
    }

    fn parse_assign(&mut self) -> Result<StmtId, SyntaxError> {
        let name_token = self.bump();
        let (name, name_span) = match name_token.kind {
            TokenKind::Ident(name) => (name, name_token.span),
            _ => unreachable!("assignment starts with an identifier"),
        };
        self.expect(&TokenKind::Eq, "expected `=`")?;
        let value = self.parse_expr(0)?;
        self.expect(&TokenKind::Semicolon, "expected `;`")?;
        let end = self.previous_span();
        Ok(self.ast.push_stmt(
            StmtKind::Assign {
                name,
                name_span,
                value,
            },
            name_span.cover(end),
        ))
    }

    fn parse_while(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        let cond = self.parse_expr(0)?;
        let body = self.parse_block()?;
        let end = self.ast.expr(body).span;
        Ok(self
            .ast
            .push_stmt(StmtKind::While { cond, body }, start.cover(end)))
    }

    fn parse_return(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        let value = self.parse_expr(0)?;
        self.expect(&TokenKind::Semicolon, "expected `;`")?;
        let end = self.previous_span();
        Ok(self
            .ast
            .push_stmt(StmtKind::Return { value }, start.cover(end)))
    }

    fn parse_block(&mut self) -> Result<ExprId, SyntaxError> {
        let start = self.expect(&TokenKind::LBrace, "expected `{`")?.span;
        let mut stmts = Vec::new();
        let mut tail = None;
        while !self.at(&TokenKind::RBrace) && !self.at(&TokenKind::Eof) {
            if let Some(stmt) = self.parse_item()? {
                if tail.is_some() {
                    return Err(self.error("expected `;` after expression"));
                }
                stmts.push(stmt);
            } else if let Some(expr) = self.pending_tail.take() {
                if self.at(&TokenKind::RBrace) {
                    tail = Some(expr);
                    break;
                } else if self.is_blocky(expr) {
                    let span = self.ast.expr(expr).span;
                    stmts.push(self.ast.push_stmt(StmtKind::Expr(expr), span));
                } else {
                    return Err(self.error("expected `;` after expression"));
                }
            } else {
                return Err(self.error("expected statement"));
            }
        }
        let end = self.expect(&TokenKind::RBrace, "expected `}`")?.span;
        Ok(self
            .ast
            .push_expr(ExprKind::Block { stmts, tail }, start.cover(end)))
    }

    fn parse_expr(&mut self, min_bp: u8) -> Result<ExprId, SyntaxError> {
        let mut lhs = self.parse_prefix()?;
        loop {
            if self.at(&TokenKind::LParen) {
                lhs = self.parse_call(lhs)?;
                continue;
            }
            let Some((op, left_bp, right_bp)) = infix_binding(&self.peek().kind) else {
                break;
            };
            if left_bp < min_bp {
                break;
            }
            self.bump();
            let rhs = self.parse_expr(right_bp)?;
            let span = self.ast.expr(lhs).span.cover(self.ast.expr(rhs).span);
            lhs = self.ast.push_expr(ExprKind::Binary { op, lhs, rhs }, span);
        }
        Ok(lhs)
    }

    fn parse_prefix(&mut self) -> Result<ExprId, SyntaxError> {
        let token = self.peek().clone();
        match &token.kind {
            TokenKind::Int(value) => {
                let value = *value;
                self.bump();
                Ok(self.ast.push_expr(ExprKind::Int(value), token.span))
            }
            TokenKind::Str(value) => {
                let value = value.clone();
                self.bump();
                Ok(self.ast.push_expr(ExprKind::Str(value), token.span))
            }
            TokenKind::True => {
                self.bump();
                Ok(self.ast.push_expr(ExprKind::Bool(true), token.span))
            }
            TokenKind::False => {
                self.bump();
                Ok(self.ast.push_expr(ExprKind::Bool(false), token.span))
            }
            TokenKind::Ident(name) => {
                let name = name.clone();
                self.bump();
                Ok(self.ast.push_expr(ExprKind::Ident(name), token.span))
            }
            TokenKind::Minus => {
                self.bump();
                let expr = self.parse_expr(PREFIX_BP)?;
                let span = token.span.cover(self.ast.expr(expr).span);
                Ok(self.ast.push_expr(
                    ExprKind::Unary {
                        op: UnaryOp::Neg,
                        expr,
                    },
                    span,
                ))
            }
            TokenKind::Bang => {
                self.bump();
                let expr = self.parse_expr(PREFIX_BP)?;
                let span = token.span.cover(self.ast.expr(expr).span);
                Ok(self.ast.push_expr(
                    ExprKind::Unary {
                        op: UnaryOp::Not,
                        expr,
                    },
                    span,
                ))
            }
            TokenKind::LParen => {
                self.bump();
                let expr = self.parse_expr(0)?;
                self.expect(&TokenKind::RParen, "expected `)`")?;
                Ok(expr)
            }
            TokenKind::LBrace => self.parse_block(),
            TokenKind::If => self.parse_if(),
            _ => Err(self.error("expected expression")),
        }
    }

    fn parse_if(&mut self) -> Result<ExprId, SyntaxError> {
        let start = self.bump().span;
        let cond = self.parse_expr(0)?;
        let then_branch = self.parse_block()?;
        let else_branch = if self.eat(&TokenKind::Else) {
            if self.at(&TokenKind::If) {
                Some(self.parse_if()?)
            } else {
                Some(self.parse_block()?)
            }
        } else {
            None
        };
        let end = else_branch
            .map(|id| self.ast.expr(id).span)
            .unwrap_or_else(|| self.ast.expr(then_branch).span);
        Ok(self.ast.push_expr(
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            },
            start.cover(end),
        ))
    }

    fn parse_call(&mut self, callee: ExprId) -> Result<ExprId, SyntaxError> {
        let open = self.expect(&TokenKind::LParen, "expected `(`")?.span;
        let mut args = Vec::new();
        if !self.at(&TokenKind::RParen) {
            loop {
                args.push(self.parse_expr(0)?);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        let close = self.expect(&TokenKind::RParen, "expected `)`")?.span;
        let span = self.ast.expr(callee).span.cover(open).cover(close);
        Ok(self.ast.push_expr(ExprKind::Call { callee, args }, span))
    }

    fn is_blocky(&self, id: ExprId) -> bool {
        matches!(
            self.ast.expr(id).kind,
            ExprKind::If { .. } | ExprKind::Block { .. }
        )
    }

    fn at_assignment(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Ident(_))
            && matches!(
                self.tokens.get(self.index + 1).map(|token| &token.kind),
                Some(TokenKind::Eq)
            )
    }

    fn at(&self, kind: &TokenKind) -> bool {
        std::mem::discriminant(&self.peek().kind) == std::mem::discriminant(kind)
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if std::mem::discriminant(&self.peek().kind) == std::mem::discriminant(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind, message: &str) -> Result<Token, SyntaxError> {
        if std::mem::discriminant(&self.peek().kind) == std::mem::discriminant(kind) {
            Ok(self.bump())
        } else {
            Err(self.error(message))
        }
    }

    fn expect_ident(&mut self, message: &str) -> Result<Token, SyntaxError> {
        if matches!(self.peek().kind, TokenKind::Ident(_)) {
            Ok(self.bump())
        } else {
            Err(self.error(message))
        }
    }

    fn bump(&mut self) -> Token {
        let token = self.peek().clone();
        if !matches!(token.kind, TokenKind::Eof) {
            self.index += 1;
        }
        token
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.index]
    }

    fn previous_span(&self) -> Span {
        self.tokens[self.index.saturating_sub(1)].span
    }

    fn error(&self, message: &str) -> SyntaxError {
        SyntaxError::new(self.peek().span, message)
    }
}

/// Binding power of unary `-` and `!`.
const PREFIX_BP: u8 = 13;

/// Left and right binding powers. Left-associative operators use `right = left + 1`.
fn infix_binding(kind: &TokenKind) -> Option<(BinaryOp, u8, u8)> {
    let (op, power) = match kind {
        TokenKind::OrOr => (BinaryOp::Or, 1),
        TokenKind::AndAnd => (BinaryOp::And, 3),
        TokenKind::EqEq => (BinaryOp::Eq, 5),
        TokenKind::NotEq => (BinaryOp::NotEq, 5),
        TokenKind::Lt => (BinaryOp::Lt, 7),
        TokenKind::LtEq => (BinaryOp::LtEq, 7),
        TokenKind::Gt => (BinaryOp::Gt, 7),
        TokenKind::GtEq => (BinaryOp::GtEq, 7),
        TokenKind::Plus => (BinaryOp::Add, 9),
        TokenKind::Minus => (BinaryOp::Sub, 9),
        TokenKind::Star => (BinaryOp::Mul, 11),
        TokenKind::Slash => (BinaryOp::Div, 11),
        TokenKind::Percent => (BinaryOp::Rem, 11),
        _ => return None,
    };
    Some((op, power, power + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binary_op(ast: &Ast, id: ExprId) -> BinaryOp {
        match ast.expr(id).kind {
            ExprKind::Binary { op, .. } => op,
            ref other => panic!("expected binary expr, got {other:?}"),
        }
    }

    #[test]
    fn multiplication_binds_tighter_than_addition() {
        let ast = parse("1 + 2 * 3").unwrap();
        let root = ast.tail.unwrap();
        assert_eq!(binary_op(&ast, root), BinaryOp::Add);
        match ast.expr(root).kind {
            ExprKind::Binary { rhs, .. } => assert_eq!(binary_op(&ast, rhs), BinaryOp::Mul),
            _ => unreachable!(),
        }
    }

    #[test]
    fn parses_else_if_and_a_function() {
        let source = "fn abs(n) { if n < 0 { -n } else if n == 0 { 0 } else { n } }";
        let ast = parse(source).unwrap();
        assert_eq!(ast.functions.len(), 1);
        assert_eq!(ast.functions[0].params.len(), 1);
        assert!(ast.top_stmts.is_empty());
    }

    #[test]
    fn reports_a_syntax_error_span() {
        let source = "let = 1;";
        let error = parse(source).unwrap_err();
        assert!(error.span.start <= error.span.end);
        assert!((error.span.end as usize) <= source.len());
        assert_eq!(error.message, "expected binding name");
    }
}

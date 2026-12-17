//! Recursive-descent parser. The AST lives in arenas on [`Ast`].

use jtplus_span::Span;

use crate::ast::{
    Ast, BinaryOp, ExprId, ExprKind, Function, Param, StmtId, StmtKind, TypeName, UnaryOp,
};
use crate::lexer;
use crate::token::{SyntaxError, Token, TokenKind};

pub fn parse(source: &str) -> Result<Ast, SyntaxError> {
    let tokens = lexer::lex(source)?;
    Parser {
        tokens,
        index: 0,
        ast: Ast::new(),
    }
    .parse_program()
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
    ast: Ast,
}

impl Parser {
    fn parse_program(mut self) -> Result<Ast, SyntaxError> {
        while !matches!(self.peek().kind, TokenKind::Eof) {
            self.parse_function()?;
        }
        Ok(self.ast)
    }

    fn parse_function(&mut self) -> Result<(), SyntaxError> {
        let start = self.peek().span;
        self.expect(&TokenKind::Fn, "`fn`")?;
        let (name, name_span) = self.expect_ident()?;
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut params = Vec::new();
        if !matches!(self.peek().kind, TokenKind::RParen) {
            loop {
                params.push(self.parse_param()?);
                if matches!(self.peek().kind, TokenKind::Comma) {
                    self.bump();
                    if matches!(self.peek().kind, TokenKind::RParen) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        self.expect(&TokenKind::RParen, "`)`")?;
        let ret = if matches!(self.peek().kind, TokenKind::Arrow) {
            self.bump();
            Some(self.parse_type()?)
        } else {
            None
        };
        let body = self.parse_block()?;
        let span = start.merge(self.prev_span());
        self.ast.functions.push(Function {
            name,
            name_span,
            params,
            ret,
            body,
            span,
        });
        Ok(())
    }

    fn parse_param(&mut self) -> Result<Param, SyntaxError> {
        let (name, name_span) = self.expect_ident()?;
        self.expect(&TokenKind::Colon, "`:`")?;
        let (ty, ty_span) = self.parse_type()?;
        Ok(Param {
            name,
            name_span,
            ty,
            ty_span,
            span: name_span.merge(ty_span),
        })
    }

    fn parse_type(&mut self) -> Result<(TypeName, Span), SyntaxError> {
        let token = self.bump();
        let ty = match token.kind {
            TokenKind::IntType => TypeName::Int,
            TokenKind::BoolType => TypeName::Bool,
            TokenKind::StringType => TypeName::String,
            other => {
                return Err(SyntaxError {
                    span: token.span,
                    message: format!("expected type, found {other}"),
                });
            }
        };
        Ok((ty, token.span))
    }

    fn parse_block(&mut self) -> Result<Vec<StmtId>, SyntaxError> {
        self.expect(&TokenKind::LBrace, "`{`")?;
        let mut stmts = Vec::new();
        while !matches!(self.peek().kind, TokenKind::RBrace | TokenKind::Eof) {
            stmts.push(self.parse_stmt()?);
        }
        self.expect(&TokenKind::RBrace, "`}`")?;
        Ok(stmts)
    }

    fn parse_stmt(&mut self) -> Result<StmtId, SyntaxError> {
        match self.peek().kind.clone() {
            TokenKind::Let => self.parse_let(),
            TokenKind::Return => self.parse_return(),
            TokenKind::If => self.parse_if(),
            TokenKind::While => self.parse_while(),
            _ => {
                let expr = self.parse_expr()?;
                let semi = self.expect(&TokenKind::Semicolon, "`;`")?;
                let span = self.ast.expr(expr).span.merge(semi.span);
                Ok(self.push_stmt(StmtKind::Expr { expr }, span))
            }
        }
    }

    fn parse_let(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.peek().span;
        self.bump();
        let (name, name_span) = self.expect_ident()?;
        let ty = if matches!(self.peek().kind, TokenKind::Colon) {
            self.bump();
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(&TokenKind::Eq, "`=`")?;
        let init = self.parse_expr()?;
        let semi = self.expect(&TokenKind::Semicolon, "`;`")?;
        Ok(self.push_stmt(
            StmtKind::Let {
                name,
                name_span,
                ty,
                init,
            },
            start.merge(semi.span),
        ))
    }

    fn parse_return(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.peek().span;
        self.bump();
        let value = if matches!(self.peek().kind, TokenKind::Semicolon) {
            None
        } else {
            Some(self.parse_expr()?)
        };
        let semi = self.expect(&TokenKind::Semicolon, "`;`")?;
        Ok(self.push_stmt(StmtKind::Return { value }, start.merge(semi.span)))
    }

    fn parse_if(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.peek().span;
        self.bump();
        let cond = self.parse_expr()?;
        let then_body = self.parse_block()?;
        let else_body = if matches!(self.peek().kind, TokenKind::Else) {
            self.bump();
            if matches!(self.peek().kind, TokenKind::If) {
                Some(vec![self.parse_if()?])
            } else {
                Some(self.parse_block()?)
            }
        } else {
            None
        };
        Ok(self.push_stmt(
            StmtKind::If {
                cond,
                then_body,
                else_body,
            },
            start.merge(self.prev_span()),
        ))
    }

    fn parse_while(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.peek().span;
        self.bump();
        let cond = self.parse_expr()?;
        let body = self.parse_block()?;
        Ok(self.push_stmt(
            StmtKind::While { cond, body },
            start.merge(self.prev_span()),
        ))
    }

    fn parse_expr(&mut self) -> Result<ExprId, SyntaxError> {
        self.parse_assignment()
    }

    fn parse_assignment(&mut self) -> Result<ExprId, SyntaxError> {
        if matches!(self.peek().kind, TokenKind::Ident(_))
            && matches!(
                self.tokens.get(self.index + 1).map(|token| &token.kind),
                Some(TokenKind::Eq)
            )
        {
            let name_tok = self.bump();
            let (name, name_span) = match name_tok.kind {
                TokenKind::Ident(name) => (name, name_tok.span),
                _ => unreachable!("lookahead was an identifier"),
            };
            self.bump();
            let value = self.parse_assignment()?;
            let span = name_span.merge(self.ast.expr(value).span);
            return Ok(self.push_expr(
                ExprKind::Assign {
                    name,
                    name_span,
                    value,
                },
                span,
            ));
        }
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<ExprId, SyntaxError> {
        let mut lhs = self.parse_and()?;
        while matches!(self.peek().kind, TokenKind::OrOr) {
            self.bump();
            let rhs = self.parse_and()?;
            lhs = self.binary(BinaryOp::Or, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<ExprId, SyntaxError> {
        let mut lhs = self.parse_equality()?;
        while matches!(self.peek().kind, TokenKind::AndAnd) {
            self.bump();
            let rhs = self.parse_equality()?;
            lhs = self.binary(BinaryOp::And, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_equality(&mut self) -> Result<ExprId, SyntaxError> {
        let mut lhs = self.parse_comparison()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::EqEq => BinaryOp::Eq,
                TokenKind::NotEq => BinaryOp::NotEq,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_comparison()?;
            lhs = self.binary(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_comparison(&mut self) -> Result<ExprId, SyntaxError> {
        let mut lhs = self.parse_term()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Lt => BinaryOp::Lt,
                TokenKind::LtEq => BinaryOp::LtEq,
                TokenKind::Gt => BinaryOp::Gt,
                TokenKind::GtEq => BinaryOp::GtEq,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_term()?;
            lhs = self.binary(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_term(&mut self) -> Result<ExprId, SyntaxError> {
        let mut lhs = self.parse_factor()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Plus => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_factor()?;
            lhs = self.binary(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_factor(&mut self) -> Result<ExprId, SyntaxError> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = match self.peek().kind {
                TokenKind::Star => BinaryOp::Mul,
                TokenKind::Slash => BinaryOp::Div,
                _ => break,
            };
            self.bump();
            let rhs = self.parse_unary()?;
            lhs = self.binary(op, lhs, rhs);
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<ExprId, SyntaxError> {
        let op = match self.peek().kind {
            TokenKind::Not => UnaryOp::Not,
            TokenKind::Minus => UnaryOp::Neg,
            _ => return self.parse_call(),
        };
        let start = self.bump().span;
        let expr = self.parse_unary()?;
        let span = start.merge(self.ast.expr(expr).span);
        Ok(self.push_expr(ExprKind::Unary { op, expr }, span))
    }

    fn parse_call(&mut self) -> Result<ExprId, SyntaxError> {
        let mut expr = self.parse_primary()?;
        while matches!(self.peek().kind, TokenKind::LParen) {
            let start = self.ast.expr(expr).span;
            self.bump();
            let mut args = Vec::new();
            if !matches!(self.peek().kind, TokenKind::RParen) {
                loop {
                    args.push(self.parse_expr()?);
                    if matches!(self.peek().kind, TokenKind::Comma) {
                        self.bump();
                        if matches!(self.peek().kind, TokenKind::RParen) {
                            break;
                        }
                        continue;
                    }
                    break;
                }
            }
            let end = self.expect(&TokenKind::RParen, "`)`")?.span;
            expr = self.push_expr(ExprKind::Call { callee: expr, args }, start.merge(end));
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<ExprId, SyntaxError> {
        let token = self.bump();
        match token.kind {
            TokenKind::IntLit(value) => Ok(self.push_expr(ExprKind::Int(value), token.span)),
            TokenKind::StrLit(value) => Ok(self.push_expr(ExprKind::Str(value), token.span)),
            TokenKind::True => Ok(self.push_expr(ExprKind::Bool(true), token.span)),
            TokenKind::False => Ok(self.push_expr(ExprKind::Bool(false), token.span)),
            TokenKind::Ident(name) => Ok(self.push_expr(ExprKind::Ident(name), token.span)),
            TokenKind::LParen => {
                let expr = self.parse_expr()?;
                let end = self.expect(&TokenKind::RParen, "`)`")?.span;
                self.ast.exprs[expr.0 as usize].span = token.span.merge(end);
                Ok(expr)
            }
            other => Err(SyntaxError {
                span: token.span,
                message: format!("expected expression, found {other}"),
            }),
        }
    }

    fn binary(&mut self, op: BinaryOp, lhs: ExprId, rhs: ExprId) -> ExprId {
        let span = self.ast.expr(lhs).span.merge(self.ast.expr(rhs).span);
        self.push_expr(ExprKind::Binary { op, lhs, rhs }, span)
    }

    fn push_expr(&mut self, kind: ExprKind, span: Span) -> ExprId {
        let id = ExprId(self.ast.exprs.len() as u32);
        self.ast.exprs.push(crate::ast::Expr { kind, span });
        id
    }

    fn push_stmt(&mut self, kind: StmtKind, span: Span) -> StmtId {
        let id = StmtId(self.ast.stmts.len() as u32);
        self.ast.stmts.push(crate::ast::Stmt { kind, span });
        id
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.index]
    }

    fn prev_span(&self) -> Span {
        self.tokens[self.index.saturating_sub(1)].span
    }

    fn bump(&mut self) -> Token {
        let token = self.tokens[self.index].clone();
        if !matches!(token.kind, TokenKind::Eof) {
            self.index += 1;
        }
        token
    }

    fn expect(&mut self, expected: &TokenKind, what: &str) -> Result<Token, SyntaxError> {
        if std::mem::discriminant(&self.peek().kind) == std::mem::discriminant(expected) {
            Ok(self.bump())
        } else {
            Err(SyntaxError {
                span: self.peek().span,
                message: format!("expected {what}, found {}", self.peek().kind),
            })
        }
    }

    fn expect_ident(&mut self) -> Result<(String, Span), SyntaxError> {
        let token = self.bump();
        match token.kind {
            TokenKind::Ident(name) => Ok((name, token.span)),
            other => Err(SyntaxError {
                span: token.span,
                message: format!("expected identifier, found {other}"),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::BinaryOp;

    #[test]
    fn multiplication_binds_tighter_than_addition() {
        let ast = parse("fn main() { 1 + 2 * 3; }").expect("parse");
        let StmtKind::Expr { expr } = ast.stmt(ast.functions[0].body[0]).kind.clone() else {
            panic!("expression statement");
        };
        let ExprKind::Binary {
            op: BinaryOp::Add,
            lhs,
            rhs,
        } = ast.expr(expr).kind.clone()
        else {
            panic!("addition");
        };
        assert!(matches!(ast.expr(lhs).kind, ExprKind::Int(1)));
        let ExprKind::Binary {
            op: BinaryOp::Mul,
            lhs,
            rhs,
        } = ast.expr(rhs).kind.clone()
        else {
            panic!("multiplication");
        };
        assert!(matches!(ast.expr(lhs).kind, ExprKind::Int(2)));
        assert!(matches!(ast.expr(rhs).kind, ExprKind::Int(3)));
    }

    #[test]
    fn parses_else_if() {
        let source = "fn main() { if true { } else if false { } else { } }";
        let ast = parse(source).expect("parse");
        let StmtKind::If { else_body, .. } = &ast.stmt(ast.functions[0].body[0]).kind else {
            panic!("if");
        };
        let else_body = else_body.as_ref().expect("else");
        assert!(matches!(ast.stmt(else_body[0]).kind, StmtKind::If { .. }));
    }

    #[test]
    fn reports_a_parse_error_with_a_span() {
        let source = "fn main( { }";
        let error = parse(source).expect_err("parse");
        assert!(error.message.contains("expected"));
        assert!(error.span.start <= error.span.end);
        assert!(error.span.end as usize <= source.len());
    }
}

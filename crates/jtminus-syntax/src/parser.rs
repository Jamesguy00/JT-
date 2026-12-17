//! Recursive descent for statements, Pratt parsing for expressions.

use std::collections::HashSet;

use crate::ast::{
    AssignTarget, Ast, BinaryOp, EnumDecl, ExprId, ExprKind, FieldDecl, FieldInit, FieldPat,
    Function, InterpPart, MatchArm, Method, Param, Pattern, StmtId, StmtKind, StructDecl, TypeExpr,
    UnaryOp, VariantDecl,
};
use crate::lexer::{self, TemplatePiece};
use crate::span::Span;
use crate::token::{SyntaxError, Token, TokenKind};

pub fn parse(source: &str) -> Result<Ast, SyntaxError> {
    let tokens = lexer::lex(source)?;
    let known_types = declared_type_names(&tokens);
    Parser {
        source,
        tokens,
        index: 0,
        ast: Ast::new(),
        pending_tail: None,
        known_types,
        type_params: Vec::new(),
    }
    .parse_program()
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    index: usize,
    ast: Ast,
    /// An expression parsed where a statement was expected, waiting for `;` or end.
    pending_tail: Option<ExprId>,
    /// Struct and enum names declared in this chunk, plus the names the scanner found.
    known_types: HashSet<String>,
    /// Type parameters of the item currently being parsed.
    type_params: Vec<String>,
}

impl<'a> Parser<'a> {
    fn parse_program(mut self) -> Result<Ast, SyntaxError> {
        let mut functions = Vec::new();
        let mut structs = Vec::new();
        let mut enums = Vec::new();
        let mut imports = Vec::new();
        let mut top_stmts = Vec::new();
        let mut tail = None;
        while !self.at(&TokenKind::Eof) {
            if self.at(&TokenKind::Import) {
                if tail.is_some() {
                    return Err(self.error("expected `;` after expression"));
                }
                imports.push(self.parse_import()?);
                continue;
            }
            if self.at(&TokenKind::Fn) {
                if tail.is_some() {
                    return Err(self.error("expected `;` after expression"));
                }
                functions.push(self.parse_function()?);
                continue;
            }
            if self.at(&TokenKind::Struct) {
                if tail.is_some() {
                    return Err(self.error("expected `;` after expression"));
                }
                structs.push(self.parse_struct()?);
                continue;
            }
            if self.at(&TokenKind::Enum) {
                if tail.is_some() {
                    return Err(self.error("expected `;` after expression"));
                }
                enums.push(self.parse_enum()?);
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
        self.ast.structs = structs;
        self.ast.enums = enums;
        self.ast.imports = imports;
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
        let type_params = self.parse_type_params()?;
        let saved = self.type_params.len();
        self.type_params.extend(type_params.iter().cloned());
        let parsed = self.parse_function_rest(start, name, name_span, type_params);
        self.type_params.truncate(saved);
        parsed
    }

    fn parse_import(&mut self) -> Result<crate::ast::Import, SyntaxError> {
        let start = self.bump().span;
        let token = self.bump();
        let path = match token.kind {
            TokenKind::Str(path) => path,
            _ => {
                return Err(SyntaxError::new(token.span, "expected a string path"));
            }
        };
        self.expect(&TokenKind::Semicolon, "expected `;`")?;
        Ok(crate::ast::Import {
            path,
            span: start.cover(self.previous_span()),
        })
    }

    fn parse_type_params(&mut self) -> Result<Vec<String>, SyntaxError> {
        if !self.at(&TokenKind::Lt) {
            return Ok(Vec::new());
        }
        self.bump();
        let mut names = Vec::new();
        if !self.at(&TokenKind::Gt) {
            loop {
                let token = self.expect_ident("expected type parameter")?;
                let (name, span) = ident_of(token)?;
                if names.iter().any(|found| found == &name)
                    || self.type_params.iter().any(|found| found == &name)
                {
                    return Err(SyntaxError::new(
                        span,
                        format!("duplicate type parameter `{name}`"),
                    ));
                }
                names.push(name);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        self.expect(&TokenKind::Gt, "expected `>`")?;
        Ok(names)
    }

    fn parse_function_rest(
        &mut self,
        start: Span,
        name: String,
        name_span: Span,
        type_params: Vec<String>,
    ) -> Result<Function, SyntaxError> {
        self.expect(&TokenKind::LParen, "expected `(`")?;
        let mut params = Vec::new();
        if !self.at(&TokenKind::RParen) {
            loop {
                params.push(self.parse_param()?);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        self.expect(&TokenKind::RParen, "expected `)`")?;
        let ret = if self.eat(&TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let body = self.parse_block()?;
        let end = self.ast.expr(body).span;
        Ok(Function {
            name,
            name_span,
            type_params,
            params,
            ret,
            body,
            span: start.cover(end),
        })
    }

    fn parse_param(&mut self) -> Result<Param, SyntaxError> {
        let token = self.expect_ident("expected parameter name")?;
        let (name, span) = match token.kind {
            TokenKind::Ident(name) => (name, token.span),
            _ => unreachable!("expect_ident returns an identifier"),
        };
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        Ok(Param { name, span, ty })
    }

    /// Types are parsed only after `:` or `->`, so `fn` and `[` here do not
    /// change how expressions are parsed.
    fn parse_type(&mut self) -> Result<TypeExpr, SyntaxError> {
        if self.eat(&TokenKind::Fn) {
            self.expect(&TokenKind::LParen, "expected `(`")?;
            let mut params = Vec::new();
            if !self.at(&TokenKind::RParen) {
                loop {
                    params.push(self.parse_type()?);
                    if self.eat(&TokenKind::Comma) {
                        continue;
                    }
                    break;
                }
            }
            self.expect(&TokenKind::RParen, "expected `)`")?;
            self.expect(&TokenKind::Arrow, "expected `->`")?;
            let ret = Box::new(self.parse_type()?);
            return Ok(TypeExpr::Fun { params, ret });
        }
        if self.eat(&TokenKind::LBracket) {
            let inner = self.parse_type()?;
            self.expect(&TokenKind::RBracket, "expected `]`")?;
            return Ok(TypeExpr::Array(Box::new(inner)));
        }
        if self.eat(&TokenKind::LParen) {
            let inner = self.parse_type()?;
            self.expect(&TokenKind::RParen, "expected `)`")?;
            return Ok(inner);
        }
        let token = self.expect_ident("expected type")?;
        let (name, span) = match token.kind {
            TokenKind::Ident(name) => (name, token.span),
            _ => unreachable!("expect_ident returns an identifier"),
        };
        let known = matches!(
            name.as_str(),
            "int" | "float" | "bool" | "str" | "unit" | "Option" | "Result" | "Map"
        ) || self.known_types.contains(&name)
            || self.type_params.iter().any(|param| param == &name);
        if !known {
            return Err(SyntaxError::new(span, format!("unknown type `{name}`")));
        }
        if !self.at(&TokenKind::Lt) {
            return Ok(TypeExpr::Named(name));
        }
        self.bump();
        let mut args = Vec::new();
        if !self.at(&TokenKind::Gt) {
            loop {
                args.push(self.parse_type()?);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        self.expect(&TokenKind::Gt, "expected `>`")?;
        Ok(TypeExpr::App { name, args })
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
        if self.at(&TokenKind::For) {
            return Ok(Some(self.parse_for()?));
        }
        if self.at(&TokenKind::Break) {
            return Ok(Some(self.parse_break()?));
        }
        if self.at(&TokenKind::Continue) {
            return Ok(Some(self.parse_continue()?));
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
        if self.at(&TokenKind::Struct) || self.at(&TokenKind::Enum) {
            return Err(self.error("structs and enums must be at the top level"));
        }
        if self.at(&TokenKind::Import) {
            return Err(self.error("imports must be at the top level"));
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
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(&TokenKind::Eq, "expected `=`")?;
        let init = self.parse_expr(0)?;
        self.expect(&TokenKind::Semicolon, "expected `;`")?;
        let end = self.previous_span();
        Ok(self.ast.push_stmt(
            StmtKind::Let {
                name,
                name_span,
                ty,
                init,
            },
            start.cover(end),
        ))
    }

    fn parse_assign(&mut self) -> Result<StmtId, SyntaxError> {
        let name_token = self.expect_ident("expected assignment target")?;
        let (name, name_span) = match name_token.kind {
            TokenKind::Ident(name) => (name, name_token.span),
            _ => unreachable!("expect_ident returns an identifier"),
        };
        let mut target = AssignTarget::Name { name, name_span };
        loop {
            if self.at(&TokenKind::LBracket) {
                self.bump();
                let index = self.parse_expr(0)?;
                self.expect(&TokenKind::RBracket, "expected `]`")?;
                target = AssignTarget::Index {
                    target: Box::new(target),
                    index,
                };
                continue;
            }
            if self.at(&TokenKind::Dot) {
                self.bump();
                let field = self.expect_ident("expected field name")?;
                let (field_name, field_span) = match field.kind {
                    TokenKind::Ident(field_name) => (field_name, field.span),
                    _ => unreachable!("expect_ident returns an identifier"),
                };
                target = AssignTarget::Field {
                    target: Box::new(target),
                    name: field_name,
                    name_span: field_span,
                };
                continue;
            }
            break;
        }
        self.expect(&TokenKind::Eq, "expected `=`")?;
        let value = self.parse_expr(0)?;
        self.expect(&TokenKind::Semicolon, "expected `;`")?;
        let end = self.previous_span();
        Ok(self
            .ast
            .push_stmt(StmtKind::Assign { target, value }, name_span.cover(end)))
    }

    fn parse_while(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        let cond = self.parse_cond()?;
        let body = self.parse_block()?;
        let end = self.ast.expr(body).span;
        Ok(self
            .ast
            .push_stmt(StmtKind::While { cond, body }, start.cover(end)))
    }

    fn parse_for(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        let name_token = self.expect_ident("expected binding name")?;
        let (name, name_span) = match name_token.kind {
            TokenKind::Ident(name) => (name, name_token.span),
            _ => unreachable!("expect_ident returns an identifier"),
        };
        self.expect(&TokenKind::In, "expected `in`")?;
        let iter = self.parse_cond()?;
        let body = self.parse_block()?;
        let end = self.ast.expr(body).span;
        Ok(self.ast.push_stmt(
            StmtKind::For {
                name,
                name_span,
                iter,
                body,
            },
            start.cover(end),
        ))
    }

    fn parse_break(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        self.expect(&TokenKind::Semicolon, "expected `;`")?;
        let end = self.previous_span();
        Ok(self.ast.push_stmt(StmtKind::Break, start.cover(end)))
    }

    fn parse_continue(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        self.expect(&TokenKind::Semicolon, "expected `;`")?;
        let end = self.previous_span();
        Ok(self.ast.push_stmt(StmtKind::Continue, start.cover(end)))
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
        self.parse_expr_bp(min_bp, true, true)
    }

    /// The condition of `if`, `while`, `for`, and `match`. A following `{` is a
    /// block, so `name { ... }` is not a struct literal here.
    fn parse_cond(&mut self) -> Result<ExprId, SyntaxError> {
        self.parse_expr_bp(0, true, false)
    }

    /// `allow_range` is false while parsing the start of a slice, so a top-level
    /// `..` stays available as the slice separator. Parentheses still allow it.
    fn parse_expr_bp(
        &mut self,
        min_bp: u8,
        allow_range: bool,
        allow_struct: bool,
    ) -> Result<ExprId, SyntaxError> {
        let mut lhs = self.parse_prefix(allow_range, allow_struct)?;
        loop {
            if self.at(&TokenKind::LParen) {
                lhs = self.parse_call(lhs)?;
                continue;
            }
            if self.at(&TokenKind::LBracket) {
                lhs = self.parse_index_or_slice(lhs)?;
                continue;
            }
            if self.at(&TokenKind::Dot) {
                lhs = self.parse_field(lhs)?;
                continue;
            }
            if self.at(&TokenKind::Question) {
                let mark = self.bump().span;
                let span = self.ast.expr(lhs).span.cover(mark);
                lhs = self.ast.push_expr(ExprKind::Try(lhs), span);
                continue;
            }
            if allow_range && self.at(&TokenKind::DotDot) {
                if RANGE_LEFT < min_bp {
                    break;
                }
                self.bump();
                let end = self.parse_expr_bp(RANGE_RIGHT, true, allow_struct)?;
                let start_span = self.ast.expr(lhs).span;
                let end_span = self.ast.expr(end).span;
                lhs = self.ast.push_expr(
                    ExprKind::Range { start: lhs, end },
                    start_span.cover(end_span),
                );
                continue;
            }
            let Some((op, left_bp, right_bp)) = infix_binding(&self.peek().kind) else {
                break;
            };
            if left_bp < min_bp {
                break;
            }
            self.bump();
            let rhs = self.parse_expr_bp(right_bp, allow_range, allow_struct)?;
            let span = self.ast.expr(lhs).span.cover(self.ast.expr(rhs).span);
            lhs = self.ast.push_expr(ExprKind::Binary { op, lhs, rhs }, span);
        }
        Ok(lhs)
    }

    fn parse_prefix(
        &mut self,
        allow_range: bool,
        allow_struct: bool,
    ) -> Result<ExprId, SyntaxError> {
        let token = self.peek().clone();
        match &token.kind {
            TokenKind::Int(value) => {
                let value = *value;
                self.bump();
                Ok(self.ast.push_expr(ExprKind::Int(value), token.span))
            }
            TokenKind::Float(bits) => {
                let bits = *bits;
                self.bump();
                Ok(self.ast.push_expr(ExprKind::Float(bits), token.span))
            }
            TokenKind::Str(value) => {
                let value = value.clone();
                self.bump();
                Ok(self.ast.push_expr(ExprKind::Str(value), token.span))
            }
            TokenKind::Interp => {
                let span = token.span;
                self.bump();
                self.parse_interp(span)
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
                if self.at(&TokenKind::ColonColon) {
                    return self.parse_qualified(name, token.span);
                }
                if name == "map" && self.at(&TokenKind::LBrace) {
                    return self.parse_map_lit(token.span);
                }
                if allow_struct && self.at(&TokenKind::LBrace) {
                    return self.parse_struct_lit(name, token.span);
                }
                if is_builtin_ctor(&name) {
                    return self.parse_builtin_ctor(name, token.span);
                }
                Ok(self.ast.push_expr(ExprKind::Ident(name), token.span))
            }
            TokenKind::Match => self.parse_match(),
            TokenKind::Fn => self.parse_closure(),
            TokenKind::Minus => {
                self.bump();
                let expr = self.parse_expr_bp(PREFIX_BP, allow_range, allow_struct)?;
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
                let expr = self.parse_expr_bp(PREFIX_BP, allow_range, allow_struct)?;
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
            TokenKind::LBracket => self.parse_array(),
            TokenKind::LBrace => self.parse_block(),
            TokenKind::If => self.parse_if(),
            _ => Err(self.error("expected expression")),
        }
    }

    fn parse_array(&mut self) -> Result<ExprId, SyntaxError> {
        let start = self.bump().span;
        let mut elems = Vec::new();
        if !self.at(&TokenKind::RBracket) {
            loop {
                elems.push(self.parse_expr(0)?);
                if self.eat(&TokenKind::Comma) {
                    if self.at(&TokenKind::RBracket) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        let end = self.expect(&TokenKind::RBracket, "expected `]`")?.span;
        Ok(self.ast.push_expr(ExprKind::Array(elems), start.cover(end)))
    }

    fn parse_index_or_slice(&mut self, target: ExprId) -> Result<ExprId, SyntaxError> {
        let open = self.bump().span;
        let target_span = self.ast.expr(target).span;
        let start = if self.at(&TokenKind::DotDot) || self.at(&TokenKind::RBracket) {
            None
        } else {
            Some(self.parse_expr_bp(0, false, true)?)
        };
        if self.eat(&TokenKind::DotDot) {
            let end = if self.at(&TokenKind::RBracket) {
                None
            } else {
                Some(self.parse_expr(0)?)
            };
            let close = self.expect(&TokenKind::RBracket, "expected `]`")?.span;
            return Ok(self.ast.push_expr(
                ExprKind::Slice { target, start, end },
                target_span.cover(open).cover(close),
            ));
        }
        let Some(index) = start else {
            return Err(self.error("expected index or slice"));
        };
        let close = self.expect(&TokenKind::RBracket, "expected `]`")?.span;
        Ok(self.ast.push_expr(
            ExprKind::Index { target, index },
            target_span.cover(open).cover(close),
        ))
    }

    fn parse_interp(&mut self, span: Span) -> Result<ExprId, SyntaxError> {
        let quoted = lexer::scan_quoted(self.source, span.start as usize, span.end as usize)?;
        let mut parts = Vec::new();
        for piece in quoted.pieces {
            match piece {
                TemplatePiece::Text(text) => parts.push(InterpPart::Text(text)),
                TemplatePiece::Expr(expr_span) => {
                    parts.push(InterpPart::Expr(self.parse_in_span(expr_span)?));
                }
            }
        }
        Ok(self.ast.push_expr(ExprKind::Interp(parts), span))
    }

    /// Parse one expression whose source is `span`, keeping absolute spans.
    fn parse_in_span(&mut self, span: Span) -> Result<ExprId, SyntaxError> {
        let tokens = lexer::lex_range(self.source, span.start as usize, span.end as usize)?;
        let saved_tokens = std::mem::replace(&mut self.tokens, tokens);
        let saved_index = self.index;
        self.index = 0;
        let parsed = self.parse_expr(0);
        let result = match parsed {
            Ok(expr) if matches!(self.peek().kind, TokenKind::Eof) => Ok(expr),
            Ok(_) => Err(self.error("expected `}`")),
            Err(error) => Err(error),
        };
        self.tokens = saved_tokens;
        self.index = saved_index;
        result
    }

    fn parse_if(&mut self) -> Result<ExprId, SyntaxError> {
        let start = self.bump().span;
        let cond = self.parse_cond()?;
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

    fn parse_struct(&mut self) -> Result<StructDecl, SyntaxError> {
        let start = self.bump().span;
        let name_token = self.expect_ident("expected struct name")?;
        let (name, name_span) = ident_of(name_token)?;
        let type_params = self.parse_type_params()?;
        let saved = self.type_params.len();
        self.type_params.extend(type_params.iter().cloned());
        self.known_types.insert(name.clone());
        self.expect(&TokenKind::LBrace, "expected `{`")?;
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at(&TokenKind::Eof) {
            if self.at(&TokenKind::Fn) {
                methods.push(self.parse_method()?);
                continue;
            }
            fields.push(self.parse_field_decl()?);
            if self.eat(&TokenKind::Comma) {
                continue;
            }
            if self.at(&TokenKind::Fn) || self.at(&TokenKind::RBrace) {
                continue;
            }
            return Err(self.error("expected `,`"));
        }
        let end = self.expect(&TokenKind::RBrace, "expected `}`")?.span;
        self.type_params.truncate(saved);
        Ok(StructDecl {
            name,
            name_span,
            type_params,
            fields,
            methods,
            span: start.cover(end),
        })
    }

    fn parse_field_decl(&mut self) -> Result<FieldDecl, SyntaxError> {
        let token = self.expect_ident("expected field name")?;
        let (name, span) = ident_of(token)?;
        self.expect(&TokenKind::Colon, "expected `:`")?;
        let ty = self.parse_type()?;
        Ok(FieldDecl { name, span, ty })
    }

    fn parse_method(&mut self) -> Result<Method, SyntaxError> {
        let start = self.bump().span;
        let name_token = self.expect_ident("expected method name")?;
        let (name, name_span) = ident_of(name_token)?;
        self.expect(&TokenKind::LParen, "expected `(`")?;
        let mut has_self = false;
        let mut params = Vec::new();
        if !self.at(&TokenKind::RParen) {
            if self.at_ident("self") {
                let self_span = self.bump().span;
                if self.at(&TokenKind::Colon) {
                    return Err(SyntaxError::new(self_span, "self does not take a type"));
                }
                has_self = true;
                if self.eat(&TokenKind::Comma) && !self.at(&TokenKind::RParen) {
                    loop {
                        params.push(self.parse_param()?);
                        if self.eat(&TokenKind::Comma) {
                            continue;
                        }
                        break;
                    }
                }
            } else {
                loop {
                    params.push(self.parse_param()?);
                    if self.eat(&TokenKind::Comma) {
                        continue;
                    }
                    break;
                }
            }
        }
        self.expect(&TokenKind::RParen, "expected `)`")?;
        let ret = if self.eat(&TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let body = self.parse_block()?;
        let end = self.ast.expr(body).span;
        Ok(Method {
            name,
            name_span,
            has_self,
            params,
            ret,
            body,
            span: start.cover(end),
        })
    }

    fn parse_enum(&mut self) -> Result<EnumDecl, SyntaxError> {
        let start = self.bump().span;
        let name_token = self.expect_ident("expected enum name")?;
        let (name, name_span) = ident_of(name_token)?;
        let type_params = self.parse_type_params()?;
        let saved = self.type_params.len();
        self.type_params.extend(type_params.iter().cloned());
        self.known_types.insert(name.clone());
        self.expect(&TokenKind::LBrace, "expected `{`")?;
        let mut variants = Vec::new();
        if !self.at(&TokenKind::RBrace) {
            loop {
                variants.push(self.parse_variant()?);
                if self.eat(&TokenKind::Comma) {
                    if self.at(&TokenKind::RBrace) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        let end = self.expect(&TokenKind::RBrace, "expected `}`")?.span;
        self.type_params.truncate(saved);
        Ok(EnumDecl {
            name,
            name_span,
            type_params,
            variants,
            span: start.cover(end),
        })
    }

    fn parse_variant(&mut self) -> Result<VariantDecl, SyntaxError> {
        let token = self.expect_ident("expected variant name")?;
        let (name, span) = ident_of(token)?;
        let mut fields = Vec::new();
        let end = if self.eat(&TokenKind::LParen) {
            if !self.at(&TokenKind::RParen) {
                loop {
                    fields.push(self.parse_type()?);
                    if self.eat(&TokenKind::Comma) {
                        continue;
                    }
                    break;
                }
            }
            self.expect(&TokenKind::RParen, "expected `)`")?.span
        } else {
            span
        };
        Ok(VariantDecl {
            name,
            span: span.cover(end),
            fields,
        })
    }

    fn parse_closure(&mut self) -> Result<ExprId, SyntaxError> {
        let start = self.bump().span;
        let type_params = self.parse_closure_type_params()?;
        let saved_len = self.type_params.len();
        self.type_params.extend(type_params.iter().cloned());
        let result = self.finish_closure(start, type_params);
        self.type_params.truncate(saved_len);
        result
    }

    fn finish_closure(
        &mut self,
        start: Span,
        type_params: Vec<String>,
    ) -> Result<ExprId, SyntaxError> {
        self.expect(&TokenKind::LParen, "expected `(`")?;
        let mut params = Vec::new();
        if !self.at(&TokenKind::RParen) {
            loop {
                params.push(self.parse_param()?);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        self.expect(&TokenKind::RParen, "expected `)`")?;
        let ret = if self.eat(&TokenKind::Arrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        let body = self.parse_block()?;
        let end = self.ast.expr(body).span;
        Ok(self.ast.push_expr(
            ExprKind::Closure {
                type_params,
                params,
                ret,
                body,
            },
            start.cover(end),
        ))
    }

    /// Type parameters on `fn<T>(...)`. They do not consult the enclosing list,
    /// so a closure may reuse a name from the function around it.
    fn parse_closure_type_params(&mut self) -> Result<Vec<String>, SyntaxError> {
        if !self.at(&TokenKind::Lt) {
            return Ok(Vec::new());
        }
        self.bump();
        let mut names = Vec::new();
        if !self.at(&TokenKind::Gt) {
            loop {
                let token = self.expect_ident("expected type parameter")?;
                let (name, span) = ident_of(token)?;
                if names.iter().any(|found| found == &name) {
                    return Err(SyntaxError::new(
                        span,
                        format!("duplicate type parameter `{name}`"),
                    ));
                }
                names.push(name);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        self.expect(&TokenKind::Gt, "expected `>`")?;
        Ok(names)
    }

    fn parse_map_lit(&mut self, start: Span) -> Result<ExprId, SyntaxError> {
        self.expect(&TokenKind::LBrace, "expected `{`")?;
        let mut pairs = Vec::new();
        if !self.at(&TokenKind::RBrace) {
            loop {
                let key = self.parse_expr(0)?;
                self.expect(&TokenKind::Colon, "expected `:`")?;
                let value = self.parse_expr(0)?;
                pairs.push((key, value));
                if self.eat(&TokenKind::Comma) {
                    if self.at(&TokenKind::RBrace) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        let end = self.expect(&TokenKind::RBrace, "expected `}`")?.span;
        Ok(self
            .ast
            .push_expr(ExprKind::MapLit(pairs), start.cover(end)))
    }

    fn parse_field_access_expr(&mut self, target: ExprId) -> Result<ExprId, SyntaxError> {
        self.expect(&TokenKind::Dot, "expected `.`")?;
        let token = self.expect_ident("expected field name")?;
        let (name, name_span) = ident_of(token)?;
        let span = self.ast.expr(target).span.cover(name_span);
        Ok(self.ast.push_expr(
            ExprKind::Field {
                target,
                name,
                name_span,
            },
            span,
        ))
    }

    fn parse_field(&mut self, target: ExprId) -> Result<ExprId, SyntaxError> {
        self.parse_field_access_expr(target)
    }

    fn parse_qualified(&mut self, enum_name: String, start: Span) -> Result<ExprId, SyntaxError> {
        self.expect(&TokenKind::ColonColon, "expected `::`")?;
        let token = self.expect_ident("expected variant name")?;
        let (variant, variant_span) = ident_of(token)?;
        let args = if self.at(&TokenKind::LParen) {
            self.parse_args()?
        } else {
            Vec::new()
        };
        let end = if args.is_empty() {
            variant_span
        } else {
            self.previous_span()
        };
        Ok(self.ast.push_expr(
            ExprKind::Construct {
                enum_name: Some(enum_name),
                variant,
                args,
            },
            start.cover(end),
        ))
    }

    fn parse_builtin_ctor(&mut self, variant: String, start: Span) -> Result<ExprId, SyntaxError> {
        let args = if self.at(&TokenKind::LParen) {
            self.parse_args()?
        } else {
            Vec::new()
        };
        let end = if args.is_empty() {
            start
        } else {
            self.previous_span()
        };
        Ok(self.ast.push_expr(
            ExprKind::Construct {
                enum_name: None,
                variant,
                args,
            },
            start.cover(end),
        ))
    }

    fn parse_args(&mut self) -> Result<Vec<ExprId>, SyntaxError> {
        self.expect(&TokenKind::LParen, "expected `(`")?;
        let mut args = Vec::new();
        if !self.at(&TokenKind::RParen) {
            loop {
                args.push(self.parse_expr(0)?);
                if self.eat(&TokenKind::Comma) {
                    if self.at(&TokenKind::RParen) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        self.expect(&TokenKind::RParen, "expected `)`")?;
        Ok(args)
    }

    fn parse_struct_lit(&mut self, name: String, name_span: Span) -> Result<ExprId, SyntaxError> {
        self.expect(&TokenKind::LBrace, "expected `{`")?;
        let mut fields = Vec::new();
        if !self.at(&TokenKind::RBrace) {
            loop {
                let token = self.expect_ident("expected field name")?;
                let (field, field_span) = ident_of(token)?;
                let value = if self.eat(&TokenKind::Colon) {
                    self.parse_expr(0)?
                } else {
                    self.ast
                        .push_expr(ExprKind::Ident(field.clone()), field_span)
                };
                fields.push(FieldInit {
                    name: field,
                    span: field_span,
                    value,
                });
                if self.eat(&TokenKind::Comma) {
                    if self.at(&TokenKind::RBrace) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        let end = self.expect(&TokenKind::RBrace, "expected `}`")?.span;
        Ok(self.ast.push_expr(
            ExprKind::StructLit {
                name,
                name_span,
                fields,
            },
            name_span.cover(end),
        ))
    }

    fn parse_match(&mut self) -> Result<ExprId, SyntaxError> {
        let start = self.bump().span;
        let scrutinee = self.parse_cond()?;
        self.expect(&TokenKind::LBrace, "expected `{`")?;
        let mut arms = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at(&TokenKind::Eof) {
            let arm_start = self.peek().span;
            let pattern = self.parse_pattern()?;
            let guard = if self.eat(&TokenKind::If) {
                Some(self.parse_expr(0)?)
            } else {
                None
            };
            self.expect(&TokenKind::Eq, "expected `=>`")?;
            self.expect(&TokenKind::Gt, "expected `=>`")?;
            let body = self.parse_expr(0)?;
            self.eat(&TokenKind::Comma);
            let span = arm_start.cover(self.ast.expr(body).span);
            arms.push(MatchArm {
                pattern,
                guard,
                body,
                span,
            });
        }
        if arms.is_empty() {
            return Err(self.error("match must have at least one arm"));
        }
        let end = self.expect(&TokenKind::RBrace, "expected `}`")?.span;
        Ok(self
            .ast
            .push_expr(ExprKind::Match { scrutinee, arms }, start.cover(end)))
    }

    fn parse_pattern(&mut self) -> Result<Pattern, SyntaxError> {
        let token = self.peek().clone();
        match token.kind {
            TokenKind::Ident(name) if name == "_" => {
                self.bump();
                Ok(Pattern::Wild { span: token.span })
            }
            TokenKind::Int(value) => {
                self.bump();
                Ok(Pattern::LitInt {
                    value,
                    span: token.span,
                })
            }
            TokenKind::Float(bits) => {
                self.bump();
                Ok(Pattern::LitFloat {
                    bits,
                    span: token.span,
                })
            }
            TokenKind::True => {
                self.bump();
                Ok(Pattern::LitBool {
                    value: true,
                    span: token.span,
                })
            }
            TokenKind::False => {
                self.bump();
                Ok(Pattern::LitBool {
                    value: false,
                    span: token.span,
                })
            }
            TokenKind::Str(value) => {
                self.bump();
                Ok(Pattern::LitStr {
                    value,
                    span: token.span,
                })
            }
            TokenKind::Ident(name) => {
                self.bump();
                if self.at(&TokenKind::ColonColon) {
                    self.bump();
                    let variant_token = self.expect_ident("expected variant name")?;
                    let (variant, _) = ident_of(variant_token)?;
                    let fields = if self.at(&TokenKind::LParen) {
                        self.parse_pattern_list()?
                    } else {
                        Vec::new()
                    };
                    let end = self.previous_span();
                    return Ok(Pattern::Variant {
                        enum_name: Some(name),
                        variant,
                        fields,
                        span: token.span.cover(end),
                    });
                }
                if self.at(&TokenKind::LBrace) {
                    return self.parse_struct_pattern(name, token.span);
                }
                if is_builtin_ctor(&name) && (self.at(&TokenKind::LParen) || name == "None") {
                    let fields = if self.at(&TokenKind::LParen) {
                        self.parse_pattern_list()?
                    } else {
                        Vec::new()
                    };
                    let end = self.previous_span();
                    return Ok(Pattern::Variant {
                        enum_name: None,
                        variant: name,
                        fields,
                        span: token.span.cover(end),
                    });
                }
                Ok(Pattern::Bind {
                    name,
                    span: token.span,
                })
            }
            _ => Err(self.error("expected pattern")),
        }
    }

    fn parse_struct_pattern(&mut self, name: String, start: Span) -> Result<Pattern, SyntaxError> {
        self.expect(&TokenKind::LBrace, "expected `{`")?;
        let mut fields = Vec::new();
        if !self.at(&TokenKind::RBrace) {
            loop {
                let token = self.expect_ident("expected field name")?;
                let (field, field_span) = ident_of(token)?;
                let pattern = if self.eat(&TokenKind::Colon) {
                    Some(Box::new(self.parse_pattern()?))
                } else {
                    None
                };
                fields.push(FieldPat {
                    name: field,
                    name_span: field_span,
                    pattern,
                });
                if self.eat(&TokenKind::Comma) {
                    if self.at(&TokenKind::RBrace) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        let end = self.expect(&TokenKind::RBrace, "expected `}`")?.span;
        Ok(Pattern::Struct {
            name,
            fields,
            span: start.cover(end),
        })
    }

    fn parse_pattern_list(&mut self) -> Result<Vec<Pattern>, SyntaxError> {
        self.expect(&TokenKind::LParen, "expected `(`")?;
        let mut fields = Vec::new();
        if !self.at(&TokenKind::RParen) {
            loop {
                fields.push(self.parse_pattern()?);
                if self.eat(&TokenKind::Comma) {
                    if self.at(&TokenKind::RParen) {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
        self.expect(&TokenKind::RParen, "expected `)`")?;
        Ok(fields)
    }

    fn at_ident(&self, name: &str) -> bool {
        matches!(&self.peek().kind, TokenKind::Ident(found) if found == name)
    }

    fn is_blocky(&self, id: ExprId) -> bool {
        matches!(
            self.ast.expr(id).kind,
            ExprKind::If { .. } | ExprKind::Block { .. } | ExprKind::Match { .. }
        )
    }

    /// A name followed by zero or more index brackets and then `=`.
    /// A bracket group that contains a top-level `..` is a slice, not an lvalue.
    fn at_assignment(&self) -> bool {
        if !matches!(self.peek().kind, TokenKind::Ident(_)) {
            return false;
        }
        let mut cursor = self.index + 1;
        loop {
            match self.tokens.get(cursor).map(|token| &token.kind) {
                Some(TokenKind::LBracket) => match self.index_group_end(cursor) {
                    Some(end) => cursor = end + 1,
                    None => return false,
                },
                Some(TokenKind::Dot) => {
                    cursor += 1;
                    if !matches!(
                        self.tokens.get(cursor).map(|token| &token.kind),
                        Some(TokenKind::Ident(_))
                    ) {
                        return false;
                    }
                    cursor += 1;
                }
                Some(TokenKind::Eq) => return true,
                _ => return false,
            }
        }
    }

    /// End index of an index bracket, or `None` when the group is a slice or unbalanced.
    fn index_group_end(&self, open: usize) -> Option<usize> {
        let mut stack = Vec::new();
        let mut saw_range = false;
        for (offset, token) in self.tokens[open..].iter().enumerate() {
            let closing = match &token.kind {
                TokenKind::LParen => {
                    stack.push(b')');
                    None
                }
                TokenKind::LBracket => {
                    stack.push(b']');
                    None
                }
                TokenKind::LBrace => {
                    stack.push(b'}');
                    None
                }
                TokenKind::RParen => Some(b')'),
                TokenKind::RBracket => Some(b']'),
                TokenKind::RBrace => Some(b'}'),
                TokenKind::DotDot if stack.len() == 1 => {
                    saw_range = true;
                    None
                }
                TokenKind::Eof => return None,
                _ => None,
            };
            if let Some(expected) = closing {
                if stack.last().copied() != Some(expected) {
                    return None;
                }
                stack.pop();
                if stack.is_empty() {
                    return if saw_range { None } else { Some(open + offset) };
                }
            }
        }
        None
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

fn ident_of(token: Token) -> Result<(String, Span), SyntaxError> {
    match token.kind {
        TokenKind::Ident(name) => Ok((name, token.span)),
        _ => Err(SyntaxError::new(token.span, "expected identifier")),
    }
}

fn is_builtin_ctor(name: &str) -> bool {
    matches!(name, "Some" | "None" | "Ok" | "Err")
}

/// Names introduced by top-level `struct` and `enum` items.
fn declared_type_names(tokens: &[Token]) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut depth = 0i32;
    for (index, token) in tokens.iter().enumerate() {
        match &token.kind {
            TokenKind::LBrace | TokenKind::LParen | TokenKind::LBracket => depth += 1,
            TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket => depth -= 1,
            TokenKind::Struct | TokenKind::Enum if depth == 0 => {
                if let Some(TokenKind::Ident(name)) = tokens.get(index + 1).map(|next| &next.kind) {
                    names.insert(name.clone());
                }
            }
            _ => {}
        }
    }
    names
}

/// Binding power of unary `-` and `!`.
const PREFIX_BP: u8 = 13;

/// `..` is looser than `+` (9) and tighter than comparisons (7) and `||` (1).
const RANGE_LEFT: u8 = 8;
const RANGE_RIGHT: u8 = 9;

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
    use crate::span::Span;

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
        assert!(ast.functions[0].params[0].ty.is_none());
        assert!(ast.functions[0].ret.is_none());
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

    #[test]
    fn parses_an_array_literal() {
        let ast = parse("[1, 2, 3]").unwrap();
        match &ast.expr(ast.tail.unwrap()).kind {
            ExprKind::Array(elems) => {
                assert_eq!(elems.len(), 3);
                assert!(matches!(ast.expr(elems[0]).kind, ExprKind::Int(1)));
                assert!(matches!(ast.expr(elems[2]).kind, ExprKind::Int(3)));
            }
            other => panic!("expected array, got {other:?}"),
        }
        let trailing = parse("[1, 2,]").unwrap();
        match &trailing.expr(trailing.tail.unwrap()).kind {
            ExprKind::Array(elems) => assert_eq!(elems.len(), 2),
            other => panic!("expected array, got {other:?}"),
        }
        let empty = parse("[]").unwrap();
        match &empty.expr(empty.tail.unwrap()).kind {
            ExprKind::Array(elems) => assert!(elems.is_empty()),
            other => panic!("expected array, got {other:?}"),
        }
    }

    #[test]
    fn parses_index_and_keeps_addition_an_expression() {
        let ast = parse("a[i] + 1").unwrap();
        let root = ast.tail.unwrap();
        assert_eq!(binary_op(&ast, root), BinaryOp::Add);
        match &ast.expr(root).kind {
            ExprKind::Binary { lhs, .. } => match &ast.expr(*lhs).kind {
                ExprKind::Index { .. } => {}
                other => panic!("expected index, got {other:?}"),
            },
            other => panic!("expected addition, got {other:?}"),
        }
        let nested = parse("a[i][j]").unwrap();
        match &nested.expr(nested.tail.unwrap()).kind {
            ExprKind::Index { target, .. } => {
                assert!(matches!(nested.expr(*target).kind, ExprKind::Index { .. }));
            }
            other => panic!("expected index, got {other:?}"),
        }
    }

    #[test]
    fn parses_structs_enums_match_and_try() {
        let ast = parse(
            "struct Point { x: int, y: int, fn dist(self) -> int { self.x } }\n\
             enum Shape { Dot, Circle(int), }\n\
             fn area(s: Shape) -> Option<int> {\n\
               match s {\n\
                 Shape::Dot => None,\n\
                 Shape::Circle(r) if r > 0 => Some(r),\n\
                 _ => None,\n\
               }\n\
             }\n\
             let p = Point { x: 1, y };\n\
             p.x = 2;\n\
             let n = area(Shape::Circle(3))?;",
        )
        .unwrap();
        assert_eq!(ast.structs.len(), 1);
        assert_eq!(ast.structs[0].fields.len(), 2);
        assert!(ast.structs[0].methods[0].has_self);
        assert!(ast.structs[0].methods[0].params.is_empty());
        assert_eq!(ast.enums[0].variants.len(), 2);
        assert!(matches!(
            ast.functions[0].ret,
            Some(TypeExpr::App { ref name, .. }) if name == "Option"
        ));
        let self_ty = parse("struct Point { fn f(self: int) { 1 } }").unwrap_err();
        assert_eq!(self_ty.message, "self does not take a type");
        let nested = parse("fn f() { struct Point { x: int } }").unwrap_err();
        assert_eq!(nested.message, "structs and enums must be at the top level");
    }

    #[test]
    fn parses_slices() {
        let both = parse("a[1..2]").unwrap();
        match &both.expr(both.tail.unwrap()).kind {
            ExprKind::Slice {
                start: Some(start),
                end: Some(end),
                ..
            } => {
                assert!(matches!(both.expr(*start).kind, ExprKind::Int(1)));
                assert!(matches!(both.expr(*end).kind, ExprKind::Int(2)));
            }
            other => panic!("expected slice, got {other:?}"),
        }
        let open_end = parse("a[1..]").unwrap();
        assert!(matches!(
            open_end.expr(open_end.tail.unwrap()).kind,
            ExprKind::Slice {
                start: Some(_),
                end: None,
                ..
            }
        ));
        let open_start = parse("a[..2]").unwrap();
        assert!(matches!(
            open_start.expr(open_start.tail.unwrap()).kind,
            ExprKind::Slice {
                start: None,
                end: Some(_),
                ..
            }
        ));
        let all = parse("a[..]").unwrap();
        assert!(matches!(
            all.expr(all.tail.unwrap()).kind,
            ExprKind::Slice {
                start: None,
                end: None,
                ..
            }
        ));
        let with_add = parse("a[1+2..3+4]").unwrap();
        match &with_add.expr(with_add.tail.unwrap()).kind {
            ExprKind::Slice {
                start: Some(start),
                end: Some(end),
                ..
            } => {
                assert_eq!(binary_op(&with_add, *start), BinaryOp::Add);
                assert_eq!(binary_op(&with_add, *end), BinaryOp::Add);
            }
            other => panic!("expected slice, got {other:?}"),
        }
    }

    #[test]
    fn range_binds_looser_than_addition() {
        let ast = parse("1+2..3+4").unwrap();
        match &ast.expr(ast.tail.unwrap()).kind {
            ExprKind::Range { start, end } => {
                assert_eq!(binary_op(&ast, *start), BinaryOp::Add);
                assert_eq!(binary_op(&ast, *end), BinaryOp::Add);
            }
            other => panic!("expected range, got {other:?}"),
        }
        let lower = parse("1 || 2..3").unwrap();
        assert_eq!(binary_op(&lower, lower.tail.unwrap()), BinaryOp::Or);
        match lower.expr(lower.tail.unwrap()).kind {
            ExprKind::Binary { rhs, .. } => {
                assert!(matches!(lower.expr(rhs).kind, ExprKind::Range { .. }));
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn parses_for_break_and_continue() {
        let source = "for x in 0..n { break; continue; }";
        let ast = parse(source).unwrap();
        assert_eq!(ast.top_stmts.len(), 1);
        match &ast.stmt(ast.top_stmts[0]).kind {
            StmtKind::For {
                name, iter, body, ..
            } => {
                assert_eq!(name, "x");
                assert!(matches!(ast.expr(*iter).kind, ExprKind::Range { .. }));
                match &ast.expr(*body).kind {
                    ExprKind::Block { stmts, tail } => {
                        assert!(tail.is_none());
                        assert!(matches!(ast.stmt(stmts[0]).kind, StmtKind::Break));
                        assert!(matches!(ast.stmt(stmts[1]).kind, StmtKind::Continue));
                    }
                    other => panic!("expected block, got {other:?}"),
                }
            }
            other => panic!("expected for, got {other:?}"),
        }
    }

    #[test]
    fn parses_a_typed_let() {
        let ast = parse("let x: int = 1;").unwrap();
        match &ast.stmt(ast.top_stmts[0]).kind {
            StmtKind::Let {
                name,
                ty: Some(TypeExpr::Named(ty)),
                init,
                ..
            } => {
                assert_eq!(name, "x");
                assert_eq!(ty, "int");
                assert!(matches!(ast.expr(*init).kind, ExprKind::Int(1)));
            }
            other => panic!("expected typed let, got {other:?}"),
        }
        let plain = parse("let y = 1;").unwrap();
        assert!(matches!(
            plain.stmt(plain.top_stmts[0]).kind,
            StmtKind::Let { ty: None, .. }
        ));
    }

    #[test]
    fn parses_a_typed_function() {
        let ast = parse("fn f(n: int) -> int { n }").unwrap();
        let function = &ast.functions[0];
        assert_eq!(function.name, "f");
        assert_eq!(function.params.len(), 1);
        assert_eq!(function.params[0].name, "n");
        assert_eq!(function.params[0].span, Span::new(5, 6));
        assert!(matches!(
            &function.params[0].ty,
            Some(TypeExpr::Named(name)) if name == "int"
        ));
        assert!(matches!(
            &function.ret,
            Some(TypeExpr::Named(name)) if name == "int"
        ));
    }

    #[test]
    fn parses_array_and_function_types() {
        let source = "fn f(a: [int], g: fn(int) -> bool) -> [int] { a }";
        let ast = parse(source).unwrap();
        let function = &ast.functions[0];
        assert!(matches!(
            &function.params[0].ty,
            Some(TypeExpr::Array(inner)) if matches!(inner.as_ref(), TypeExpr::Named(name) if name == "int")
        ));
        assert!(matches!(
            &function.params[1].ty,
            Some(TypeExpr::Fun { params, ret })
                if params.len() == 1 && matches!(ret.as_ref(), TypeExpr::Named(name) if name == "bool")
        ));
        assert!(matches!(&function.ret, Some(TypeExpr::Array(_))));
    }

    #[test]
    fn assignment_targets_are_names_and_indexes() {
        let simple = parse("a = 1;").unwrap();
        assert!(matches!(
            simple.stmt(simple.top_stmts[0]).kind,
            StmtKind::Assign {
                target: AssignTarget::Name { ref name, .. },
                ..
            } if name == "a"
        ));
        let one = parse("a[i] = 1;").unwrap();
        match &one.stmt(one.top_stmts[0]).kind {
            StmtKind::Assign {
                target: AssignTarget::Index { target, .. },
                ..
            } => assert!(matches!(
                target.as_ref(),
                AssignTarget::Name { name, .. } if name == "a"
            )),
            other => panic!("expected index assign, got {other:?}"),
        }
        let two = parse("a[i][j] = 1;").unwrap();
        match &two.stmt(two.top_stmts[0]).kind {
            StmtKind::Assign {
                target: AssignTarget::Index { target, .. },
                ..
            } => match target.as_ref() {
                AssignTarget::Index { target, .. } => assert!(matches!(
                    target.as_ref(),
                    AssignTarget::Name { name, .. } if name == "a"
                )),
                other => panic!("expected nested index, got {other:?}"),
            },
            other => panic!("expected index assign, got {other:?}"),
        }
    }

    #[test]
    fn parses_interpolation_structure() {
        let source = "\"a{1}b\"";
        let ast = parse(source).unwrap();
        let root = ast.tail.unwrap();
        assert_eq!(ast.expr(root).span, Span::new(0, source.len() as u32));
        match &ast.expr(root).kind {
            ExprKind::Interp(parts) => {
                assert_eq!(parts.len(), 3);
                assert!(matches!(&parts[0], InterpPart::Text(text) if text == "a"));
                assert!(matches!(&parts[2], InterpPart::Text(text) if text == "b"));
                match &parts[1] {
                    InterpPart::Expr(id) => {
                        assert!(matches!(ast.expr(*id).kind, ExprKind::Int(1)));
                        assert_eq!(ast.expr(*id).span, Span::new(3, 4));
                    }
                    other => panic!("expected expr, got {other:?}"),
                }
            }
            other => panic!("expected interpolation, got {other:?}"),
        }
    }

    #[test]
    fn doubled_braces_become_a_literal_brace() {
        let ast = parse("\"a{{b}}\"").unwrap();
        match &ast.expr(ast.tail.unwrap()).kind {
            ExprKind::Str(value) => assert_eq!(value, "a{b}"),
            other => panic!("expected string, got {other:?}"),
        }
    }

    #[test]
    fn interpolation_nested_string_and_escapes_use_absolute_spans() {
        let source = r#""a{"b{1}c"}d""#;
        let ast = parse(source).unwrap();
        let root = ast.tail.unwrap();
        let ExprKind::Interp(parts) = &ast.expr(root).kind else {
            panic!("expected interpolation");
        };
        assert!(matches!(&parts[0], InterpPart::Text(text) if text == "a"));
        assert!(matches!(&parts[2], InterpPart::Text(text) if text == "d"));
        let InterpPart::Expr(inner_id) = &parts[1] else {
            panic!("expected nested string");
        };
        let ExprKind::Interp(inner) = &ast.expr(*inner_id).kind else {
            panic!(
                "expected nested interpolation, got {:?}",
                ast.expr(*inner_id)
            );
        };
        assert!(matches!(&inner[0], InterpPart::Text(text) if text == "b"));
        assert!(matches!(&inner[2], InterpPart::Text(text) if text == "c"));
        let InterpPart::Expr(digit) = &inner[1] else {
            panic!("expected digit");
        };
        assert!(matches!(ast.expr(*digit).kind, ExprKind::Int(1)));
        let at = source.find('1').unwrap() as u32;
        assert_eq!(ast.expr(*digit).span, Span::new(at, at + 1));

        let escaped = parse(r#""a{"\n"}b""#).unwrap();
        match &escaped.expr(escaped.tail.unwrap()).kind {
            ExprKind::Interp(parts) => {
                assert!(matches!(&parts[0], InterpPart::Text(text) if text == "a"));
                assert!(matches!(&parts[2], InterpPart::Text(text) if text == "b"));
                match &parts[1] {
                    InterpPart::Expr(id) => match &escaped.expr(*id).kind {
                        ExprKind::Str(value) => assert_eq!(value, "\n"),
                        other => panic!("expected string, got {other:?}"),
                    },
                    other => panic!("expected expr, got {other:?}"),
                }
            }
            other => panic!("expected interpolation, got {other:?}"),
        }
    }

    #[test]
    fn fn_and_bracket_in_expression_position_stay_expressions() {
        let source = "fn f() { [1, 2][0] }";
        let ast = parse(source).unwrap();
        let body = ast.functions[0].body;
        match &ast.expr(body).kind {
            ExprKind::Block {
                tail: Some(tail), ..
            } => {
                assert!(matches!(ast.expr(*tail).kind, ExprKind::Index { .. }));
            }
            other => panic!("expected block, got {other:?}"),
        }
        let nested = parse("{ fn g() { 1 } }").unwrap_err();
        assert_eq!(nested.message, "functions must be at the top level");
    }

    #[test]
    fn parses_floats_indexes_that_are_assignments_and_richer_strings() {
        let ast = parse("-1.5").unwrap();
        match &ast.expr(ast.tail.unwrap()).kind {
            ExprKind::Unary {
                op: UnaryOp::Neg,
                expr,
            } => {
                assert_eq!(ast.expr(*expr).kind, ExprKind::Float(1.5f64.to_bits()));
            }
            other => panic!("expected negation, got {other:?}"),
        }

        let assigned = parse("a[1 + 2] = 3;").unwrap();
        match &assigned.stmt(assigned.top_stmts[0]).kind {
            StmtKind::Assign {
                target: AssignTarget::Index { index, .. },
                ..
            } => assert_eq!(binary_op(&assigned, *index), BinaryOp::Add),
            other => panic!("expected index assign, got {other:?}"),
        }
        let not_assign = parse("a[1..2] = 3;").unwrap_err();
        assert_eq!(not_assign.message, "expected `;` after expression");

        let grouped = parse("let x: (int) = 1;").unwrap();
        assert!(matches!(
            grouped.stmt(grouped.top_stmts[0]).kind,
            StmtKind::Let {
                ty: Some(TypeExpr::Named(ref name)),
                ..
            } if name == "int"
        ));
        let unknown = parse("let x: foo = 1;").unwrap_err();
        assert_eq!(unknown.message, "unknown type `foo`");

        let typed = parse("let xs: [int] = [];").unwrap();
        assert!(matches!(
            typed.stmt(typed.top_stmts[0]).kind,
            StmtKind::Let {
                ty: Some(TypeExpr::Array(_)),
                ..
            }
        ));

        let source = "\"a{1}}b\"";
        let interp = parse(source).unwrap();
        match &interp.expr(interp.tail.unwrap()).kind {
            ExprKind::Interp(parts) => {
                assert!(matches!(&parts[0], InterpPart::Text(text) if text == "a"));
                assert!(matches!(&parts[2], InterpPart::Text(text) if text == "}b"));
            }
            other => panic!("expected interpolation, got {other:?}"),
        }

        let commented = parse("\"a{1 // }\n + 2}b\"").unwrap();
        match &commented.expr(commented.tail.unwrap()).kind {
            ExprKind::Interp(parts) => match &parts[1] {
                InterpPart::Expr(id) => assert_eq!(binary_op(&commented, *id), BinaryOp::Add),
                other => panic!("expected expr, got {other:?}"),
            },
            other => panic!("expected interpolation, got {other:?}"),
        }

        let block = parse("\"v{ { let x = 1; x } }\"").unwrap();
        match &block.expr(block.tail.unwrap()).kind {
            ExprKind::Interp(parts) => match &parts[1] {
                InterpPart::Expr(id) => {
                    assert!(matches!(block.expr(*id).kind, ExprKind::Block { .. }));
                }
                other => panic!("expected expr, got {other:?}"),
            },
            other => panic!("expected interpolation, got {other:?}"),
        }

        parse(
            r#"
            fn fib(n) {
              if n <= 1 { n } else { fib(n - 1) + fib(n - 2) }
            }
            let n = 0;
            while n < 10 { n = n + 1; }
            for i in 0..n - 1 { print(i); }
            "#,
        )
        .unwrap();

        let lower = parse("0..n-1").unwrap();
        match &lower.expr(lower.tail.unwrap()).kind {
            ExprKind::Range { end, .. } => assert_eq!(binary_op(&lower, *end), BinaryOp::Sub),
            other => panic!("expected range, got {other:?}"),
        }
    }
}

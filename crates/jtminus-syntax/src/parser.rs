//! Recursive descent for Seal clauses, Pratt parsing for expressions.

use std::collections::HashSet;

use crate::ast::{
    AssignTarget, Ast, BinaryOp, EnumDecl, ExprId, ExprKind, FieldDecl, FieldInit, FieldPat,
    FulfillDecl, Function, InterpPart, MatchArm, Method, Param, Pattern, PromiseDecl,
    PromiseMethod, StmtId, StmtKind, StructDecl, TypeExpr, UnaryOp, VariantDecl,
};
use crate::lexer::{self, TemplatePiece};
use crate::span::Span;
use crate::token::{SyntaxError, Token, TokenKind};

/// Syntax errors in `source`, including later ones after the first.
/// Each recovery step skips the rest of the line that failed, then parses again.
pub fn syntax_errors(source: &str) -> Vec<SyntaxError> {
    let first = match parse(source) {
        Ok(_) => return Vec::new(),
        Err(error) => error,
    };
    let mut errors = Vec::new();
    let mut offset = 0u32;
    for line in source.lines() {
        let trimmed = line.trim_start();
        let sentence = trimmed.starts_with("hold ")
            || trimmed.starts_with("redo ")
            || trimmed.starts_with("show ")
            || trimmed.starts_with("yield ");
        if sentence {
            if let Err(mut error) = parse(line) {
                let lead = (line.len() - trimmed.len()) as u32;
                error.span.start = error.span.start.saturating_add(offset + lead);
                error.span.end = error.span.end.saturating_add(offset + lead);
                errors.push(error);
            }
        }
        offset += line.len() as u32 + 1;
        if errors.len() >= 20 {
            break;
        }
    }
    if errors.is_empty() {
        errors.push(first);
    }
    errors
}

pub fn parse(source: &str) -> Result<Ast, SyntaxError> {
    let tokens = lexer::lex(source)?;
    let known_types = declared_type_names(&tokens);
    Parser {
        source,
        tokens,
        index: 0,
        ast: Ast::new(),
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
    known_types: HashSet<String>,
    type_params: Vec<String>,
}

enum Sentence {
    Stmt(StmtId),
    Value(ExprId),
}

impl<'a> Parser<'a> {
    fn parse_program(mut self) -> Result<Ast, SyntaxError> {
        let mut functions = Vec::new();
        let mut structs = Vec::new();
        let mut enums = Vec::new();
        let mut promises = Vec::new();
        let mut fulfills = Vec::new();
        let mut imports = Vec::new();
        let mut top_stmts = Vec::new();
        let mut tail = None;
        while !self.at(&TokenKind::Eof) {
            if tail.is_some() {
                return Err(self.error("expected `.` after expression"));
            }
            if self.at(&TokenKind::Shared) {
                match self.tokens.get(self.index + 1).map(|token| &token.kind) {
                    Some(TokenKind::Task) => functions.push(self.parse_function()?),
                    Some(TokenKind::Form) => structs.push(self.parse_form()?),
                    Some(TokenKind::Choice) => enums.push(self.parse_choice(false)?),
                    Some(TokenKind::Error) => enums.push(self.parse_choice(true)?),
                    Some(TokenKind::Promise) => promises.push(self.parse_promise()?),
                    _ => {
                        return Err(self.error(
                            "shared belongs on a top-level task, form, choice, error, or promise",
                        ));
                    }
                }
                continue;
            }
            if self.at_task_decl() {
                functions.push(self.parse_function()?);
                continue;
            }
            if self.at(&TokenKind::Form) {
                structs.push(self.parse_form()?);
                continue;
            }
            if self.at(&TokenKind::Choice) {
                enums.push(self.parse_choice(false)?);
                continue;
            }
            if self.at(&TokenKind::Error) {
                enums.push(self.parse_choice(true)?);
                continue;
            }
            if self.at(&TokenKind::Promise) {
                promises.push(self.parse_promise()?);
                continue;
            }
            if self.at(&TokenKind::Fulfill) {
                fulfills.push(self.parse_fulfill()?);
                continue;
            }
            if self.at(&TokenKind::Open) {
                imports.push(self.parse_open()?);
                continue;
            }
            match self.parse_sentence(false, false)? {
                Sentence::Stmt(stmt) => top_stmts.push(stmt),
                Sentence::Value(expr) => {
                    if self.at(&TokenKind::Eof) {
                        tail = Some(expr);
                    } else if self.is_clause(expr) {
                        let span = self.ast.expr(expr).span;
                        top_stmts.push(self.ast.push_stmt(StmtKind::Expr(expr), span));
                    } else {
                        return Err(self.error("expected `.` after expression"));
                    }
                }
            }
        }
        self.ast.functions = functions;
        self.ast.structs = structs;
        self.ast.enums = enums;
        self.ast.promises = promises;
        self.ast.fulfills = fulfills;
        self.ast.imports = imports;
        self.ast.top_stmts = top_stmts;
        self.ast.tail = tail;
        Ok(self.ast)
    }

    fn at_task_decl(&self) -> bool {
        self.at(&TokenKind::Task) && self.looking_at_ident(1)
    }

    fn looking_at_ident(&self, offset: usize) -> bool {
        self.tokens
            .get(self.index + offset)
            .is_some_and(|token| name_word(&token.kind).is_some())
    }

    fn parse_sentence(
        &mut self,
        stop_else: bool,
        stop_case: bool,
    ) -> Result<Sentence, SyntaxError> {
        if self.at_stop(stop_else, stop_case) {
            return Err(self.error("expected statement"));
        }
        if let Some(stmt) = self.parse_fixed(stop_else)? {
            return Ok(Sentence::Stmt(stmt));
        }
        let expr = self.parse_expr(0)?;
        // `n.` before `.name`, `else`, or the end of the file is the result.
        // The same value before another sentence needs the period and is not
        // the result.
        let had_period = self.eat(&TokenKind::Period);
        if self.at_stop(stop_else, stop_case) {
            return Ok(Sentence::Value(expr));
        }
        if !had_period && !self.is_clause(expr) {
            return Err(self.error("expected `.`"));
        }
        let span = self.ast.expr(expr).span;
        Ok(Sentence::Stmt(
            self.ast.push_stmt(StmtKind::Expr(expr), span),
        ))
    }

    fn at_stop(&self, stop_else: bool, stop_case: bool) -> bool {
        self.at(&TokenKind::Eof)
            || matches!(self.peek().kind, TokenKind::Closer(_))
            || (stop_else && self.at(&TokenKind::Else))
            || (stop_case && self.at(&TokenKind::Case))
    }

    /// Statements that are not expression sentences. `None` means "parse an expression".
    fn parse_fixed(&mut self, nested: bool) -> Result<Option<StmtId>, SyntaxError> {
        if self.at(&TokenKind::Hold) {
            return Ok(Some(self.parse_hold()?));
        }
        if self.at(&TokenKind::Redo) {
            return Ok(Some(self.parse_redo()?));
        }
        if self.at(&TokenKind::Yield) {
            return Ok(Some(self.parse_yield()?));
        }
        if self.at(&TokenKind::Fail) {
            return Ok(Some(self.parse_fail()?));
        }
        if self.at(&TokenKind::Show) {
            return Ok(Some(self.parse_show()?));
        }
        if self.at(&TokenKind::Skip) && self.looking_at(1, &TokenKind::Period) {
            return Ok(Some(self.parse_skip()?));
        }
        if self.at(&TokenKind::Leave) && self.looking_at(1, &TokenKind::Period) {
            return Ok(Some(self.parse_leave()?));
        }
        if self.at(&TokenKind::Repeat) {
            return Ok(Some(self.parse_repeat()?));
        }
        if self.at(&TokenKind::Each) {
            return Ok(Some(self.parse_each()?));
        }
        if self.at(&TokenKind::Task) && self.looking_at_ident(1) {
            return Err(self.error("tasks must be at the top level"));
        }
        if self.at(&TokenKind::Form) || self.at(&TokenKind::Choice) {
            return Err(self.error("forms and choices must be at the top level"));
        }
        if self.at(&TokenKind::Open) {
            return Err(self.error("opens must be at the top level"));
        }
        if self.at(&TokenKind::Shared) {
            return Err(self.error("shared belongs on a top-level task, form, or choice"));
        }
        let _ = nested;
        Ok(None)
    }

    fn parse_block(&mut self, stop_else: bool, stop_case: bool) -> Result<ExprId, SyntaxError> {
        let start = self.peek().span;
        let mut stmts = Vec::new();
        let mut tail = None;
        while !self.at_stop(stop_else, stop_case) {
            if tail.is_some() {
                return Err(self.error("expected `.` after expression"));
            }
            match self.parse_sentence(stop_else, stop_case)? {
                Sentence::Stmt(stmt) => stmts.push(stmt),
                Sentence::Value(expr) => tail = Some(expr),
            }
        }
        let end = tail
            .map(|expr| self.ast.expr(expr).span)
            .or_else(|| stmts.last().map(|stmt| self.ast.stmt(*stmt).span))
            .unwrap_or(start);
        Ok(self
            .ast
            .push_expr(ExprKind::Block { stmts, tail }, start.cover(end)))
    }

    fn parse_function(&mut self) -> Result<Function, SyntaxError> {
        let shared = self.eat(&TokenKind::Shared);
        let start = self.bump().span;
        let name_token = self.expect_ident("expected task name")?;
        let (name, name_span) = ident_of(name_token)?;
        let (type_params, bounds) = self.parse_type_params()?;
        let saved = self.type_params.len();
        self.type_params.extend(type_params.iter().cloned());
        let result = self.finish_callable();
        self.type_params.truncate(saved);
        let (params, ret, body) = result?;
        self.expect_closer(&name)?;
        let end = self.previous_span();
        Ok(Function {
            name,
            name_span,
            type_params,
            params,
            ret,
            body,
            shared,
            bounds,
            span: start.cover(end),
        })
    }

    fn finish_callable(&mut self) -> Result<(Vec<Param>, Option<TypeExpr>, ExprId), SyntaxError> {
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
        let ret = if self.at_type() {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(&TokenKind::Period, "expected `.`")?;
        let body = self.parse_block(false, false)?;
        Ok((params, ret, body))
    }

    fn parse_param(&mut self) -> Result<Param, SyntaxError> {
        let token = self.expect_ident("expected parameter name")?;
        let (name, span) = ident_of(token)?;
        if name == "self" {
            return Err(SyntaxError::new(span, "self belongs on a form task"));
        }
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        Ok(Param { name, span, ty })
    }

    fn parse_type_params(&mut self) -> Result<(Vec<String>, Vec<Vec<String>>), SyntaxError> {
        if !self.at(&TokenKind::Lt) {
            return Ok((Vec::new(), Vec::new()));
        }
        self.bump();
        let mut names = Vec::new();
        let mut bounds = Vec::new();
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
                let mut promised = Vec::new();
                if self.eat(&TokenKind::Colon) {
                    loop {
                        let token = self.expect_ident("expected a promise name")?;
                        let (promise, _) = ident_of(token)?;
                        promised.push(promise);
                        if self.eat(&TokenKind::Plus) {
                            continue;
                        }
                        break;
                    }
                }
                bounds.push(promised);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        self.expect(&TokenKind::Gt, "expected `>`")?;
        Ok((names, bounds))
    }

    fn parse_open(&mut self) -> Result<crate::ast::Import, SyntaxError> {
        let start = self.bump().span;
        let token = self.bump();
        let path = match token.kind {
            TokenKind::Str(path) => path,
            _ => return Err(SyntaxError::new(token.span, "expected a string path")),
        };
        let sharing = if self.eat(&TokenKind::Sharing) {
            let mut names = Vec::new();
            loop {
                let token = self.expect_ident("expected a name to share")?;
                let (name, _) = ident_of(token)?;
                names.push(name);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
            Some(names)
        } else {
            None
        };
        self.expect(&TokenKind::Period, "expected `.`")?;
        Ok(crate::ast::Import {
            path,
            span: start.cover(self.previous_span()),
            sharing,
        })
    }

    fn parse_form(&mut self) -> Result<StructDecl, SyntaxError> {
        let shared = self.eat(&TokenKind::Shared);
        let start = self.bump().span;
        let name_token = self.expect_ident("expected form name")?;
        let (name, name_span) = ident_of(name_token)?;
        self.known_types.insert(name.clone());
        let (type_params, bounds) = self.parse_type_params()?;
        if bounds.iter().any(|bound| !bound.is_empty()) {
            return Err(self.error("a form type parameter does not take a promise"));
        }
        let saved = self.type_params.len();
        self.type_params.extend(type_params.iter().cloned());
        self.expect(&TokenKind::Period, "expected `.`")?;
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        while !matches!(self.peek().kind, TokenKind::Closer(_)) && !self.at(&TokenKind::Eof) {
            if self.at(&TokenKind::Slot) {
                fields.push(self.parse_slot()?);
                continue;
            }
            if self.at(&TokenKind::Task) {
                methods.push(self.parse_method()?);
                continue;
            }
            return Err(self.error("expected `slot` or `task`"));
        }
        self.expect_closer(&name)?;
        self.type_params.truncate(saved);
        let end = self.previous_span();
        Ok(StructDecl {
            name,
            name_span,
            type_params,
            fields,
            methods,
            shared,
            span: start.cover(end),
        })
    }

    fn parse_slot(&mut self) -> Result<FieldDecl, SyntaxError> {
        let start = self.bump().span;
        let token = self.expect_ident("expected field name")?;
        let (name, span) = ident_of(token)?;
        self.expect(&TokenKind::Colon, "expected `:`")?;
        let ty = self.parse_type()?;
        self.expect(&TokenKind::Period, "expected `.`")?;
        let _ = start;
        Ok(FieldDecl { name, span, ty })
    }

    fn parse_method(&mut self) -> Result<Method, SyntaxError> {
        let start = self.bump().span;
        let name_token = self.expect_ident("expected method name")?;
        let (name, name_span) = ident_of(name_token)?;
        let (type_params, _) = self.parse_type_params()?;
        if !type_params.is_empty() {
            return Err(self.error("a form task does not take type parameters yet"));
        }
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
        let ret = if self.at_type() {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(&TokenKind::Period, "expected `.`")?;
        let body = self.parse_block(false, false)?;
        self.expect_closer(&name)?;
        let end = self.previous_span();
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

    fn parse_choice(&mut self, is_error: bool) -> Result<EnumDecl, SyntaxError> {
        let shared = self.eat(&TokenKind::Shared);
        let start = self.bump().span;
        let name_token = self.expect_ident(if is_error {
            "expected error name"
        } else {
            "expected choice name"
        })?;
        let (name, name_span) = ident_of(name_token)?;
        self.known_types.insert(name.clone());
        let (type_params, bounds) = self.parse_type_params()?;
        if bounds.iter().any(|bound| !bound.is_empty()) {
            return Err(self.error("a choice type parameter does not take a promise"));
        }
        self.expect(&TokenKind::Period, "expected `.`")?;
        let mut variants = Vec::new();
        while !matches!(self.peek().kind, TokenKind::Closer(_)) && !self.at(&TokenKind::Eof) {
            variants.push(self.parse_arm_decl()?);
        }
        if variants.is_empty() {
            return Err(self.error(if is_error {
                "an error needs at least one arm"
            } else {
                "a choice needs at least one arm"
            }));
        }
        self.expect_closer(&name)?;
        let end = self.previous_span();
        let _ = type_params.clone();
        Ok(EnumDecl {
            name,
            name_span,
            type_params,
            variants,
            shared,
            is_error,
            span: start.cover(end),
        })
    }

    fn parse_promise(&mut self) -> Result<PromiseDecl, SyntaxError> {
        let shared = self.eat(&TokenKind::Shared);
        let start = self.bump().span;
        let name_token = self.expect_ident("expected promise name")?;
        let (name, name_span) = ident_of(name_token)?;
        let (type_params, bounds) = self.parse_type_params()?;
        if bounds.iter().any(|bound| !bound.is_empty()) {
            return Err(self.error("a promise type parameter does not take a promise"));
        }
        let saved = self.type_params.len();
        self.type_params.push("Self".to_string());
        self.type_params.extend(type_params.iter().cloned());
        self.expect(&TokenKind::Period, "expected `.`")?;
        let mut methods = Vec::new();
        while !matches!(self.peek().kind, TokenKind::Closer(_)) && !self.at(&TokenKind::Eof) {
            methods.push(self.parse_promise_method()?);
        }
        if methods.is_empty() {
            return Err(self.error("a promise needs at least one task"));
        }
        self.expect_closer(&name)?;
        self.type_params.truncate(saved);
        let end = self.previous_span();
        Ok(PromiseDecl {
            name,
            name_span,
            type_params,
            methods,
            shared,
            span: start.cover(end),
        })
    }

    fn parse_promise_method(&mut self) -> Result<PromiseMethod, SyntaxError> {
        self.expect(&TokenKind::Task, "expected `task`")?;
        let start = self.previous_span();
        let name_token = self.expect_ident("expected task name")?;
        let (name, name_span) = ident_of(name_token)?;
        self.expect(&TokenKind::LParen, "expected `(`")?;
        if !self.at_ident("self") {
            return Err(self.error("a promise task starts with self"));
        }
        self.bump();
        let mut params = Vec::new();
        if self.eat(&TokenKind::Comma) && !self.at(&TokenKind::RParen) {
            loop {
                params.push(self.parse_param()?);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        self.expect(&TokenKind::RParen, "expected `)`")?;
        let ret = if self.at_type() {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(&TokenKind::Period, "expected `.`")?;
        Ok(PromiseMethod {
            name,
            name_span,
            params,
            ret,
            span: start.cover(self.previous_span()),
        })
    }

    fn parse_fulfill(&mut self) -> Result<FulfillDecl, SyntaxError> {
        let start = self.bump().span;
        let promise_token = self.expect_ident("expected promise name")?;
        let (promise, promise_span) = ident_of(promise_token)?;
        let mut type_args = Vec::new();
        if self.eat(&TokenKind::Of) {
            loop {
                type_args.push(self.parse_ty(false)?);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        self.expect(&TokenKind::For, "expected `for`")?;
        let type_token = self.expect_ident("expected the form this fulfills")?;
        let (type_name, type_span) = ident_of(type_token)?;
        self.expect(&TokenKind::Period, "expected `.`")?;
        let saved = self.type_params.len();
        self.type_params.push("Self".to_string());
        let mut methods = Vec::new();
        while !matches!(self.peek().kind, TokenKind::Closer(_)) && !self.at(&TokenKind::Eof) {
            if !self.at(&TokenKind::Task) {
                return Err(self.error("expected `task`"));
            }
            methods.push(self.parse_method()?);
        }
        if methods.is_empty() {
            return Err(self.error("a fulfillment needs at least one task"));
        }
        self.expect_closer(&promise)?;
        self.type_params.truncate(saved);
        let end = self.previous_span();
        Ok(FulfillDecl {
            promise,
            promise_span,
            type_args,
            type_name,
            type_span,
            methods,
            span: start.cover(end),
        })
    }

    fn parse_fail(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        let value = self.parse_expr(0)?;
        self.expect(&TokenKind::Period, "expected `.`")?;
        let span = start.cover(self.previous_span());
        Ok(self.ast.push_stmt(StmtKind::Fail { value }, span))
    }

    fn parse_arm_decl(&mut self) -> Result<VariantDecl, SyntaxError> {
        self.expect(&TokenKind::Arm, "expected `arm`")?;
        let token = self.expect_ident("expected variant name")?;
        let (name, span) = ident_of(token)?;
        let mut fields = Vec::new();
        if self.eat(&TokenKind::Of) {
            loop {
                fields.push(self.parse_ty(false)?);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        self.expect(&TokenKind::Period, "expected `.`")?;
        Ok(VariantDecl { name, span, fields })
    }

    fn parse_hold(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        let name_token = self.expect_ident("expected binding name")?;
        let (name, name_span) = ident_of(name_token)?;
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(&TokenKind::Eq, "expected `=`")?;
        let init = self.parse_expr(0)?;
        self.end_value(init)?;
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

    fn parse_redo(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        let target = self.parse_target()?;
        self.expect(&TokenKind::Eq, "expected `=`")?;
        let value = self.parse_expr(0)?;
        self.end_value(value)?;
        let end = self.previous_span();
        Ok(self
            .ast
            .push_stmt(StmtKind::Assign { target, value }, start.cover(end)))
    }

    fn parse_target(&mut self) -> Result<AssignTarget, SyntaxError> {
        let name_token = self.expect_ident("expected assignment target")?;
        let (name, name_span) = ident_of(name_token)?;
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
            if self.eat(&TokenKind::Field) {
                let field = self.expect_ident("expected field name")?;
                let (field_name, field_span) = ident_of(field)?;
                target = AssignTarget::Field {
                    target: Box::new(target),
                    name: field_name,
                    name_span: field_span,
                };
                continue;
            }
            break;
        }
        Ok(target)
    }

    fn parse_yield(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        let value = self.parse_expr(0)?;
        self.end_value(value)?;
        let end = self.previous_span();
        Ok(self
            .ast
            .push_stmt(StmtKind::Return { value }, start.cover(end)))
    }

    fn parse_show(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        let arg = self.parse_expr(0)?;
        let arg_span = self.ast.expr(arg).span;
        let callee = self
            .ast
            .push_expr(ExprKind::Ident("show".to_string()), start);
        let call = self.ast.push_expr(
            ExprKind::Call {
                callee,
                args: vec![arg],
            },
            start.cover(arg_span),
        );
        self.end_value(call)?;
        let end = self.previous_span();
        Ok(self.ast.push_stmt(StmtKind::Expr(call), start.cover(end)))
    }

    fn parse_skip(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        self.expect(&TokenKind::Period, "expected `.`")?;
        Ok(self
            .ast
            .push_stmt(StmtKind::Continue, start.cover(self.previous_span())))
    }

    fn parse_leave(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        self.expect(&TokenKind::Period, "expected `.`")?;
        Ok(self
            .ast
            .push_stmt(StmtKind::Break, start.cover(self.previous_span())))
    }

    fn parse_repeat(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        self.expect(&TokenKind::While, "expected `while`")?;
        let cond = self.parse_expr(0)?;
        self.expect(&TokenKind::Period, "expected `.`")?;
        let body = self.parse_block(false, false)?;
        self.expect_closer("repeat")?;
        let end = self.previous_span();
        Ok(self
            .ast
            .push_stmt(StmtKind::While { cond, body }, start.cover(end)))
    }

    fn parse_each(&mut self) -> Result<StmtId, SyntaxError> {
        let start = self.bump().span;
        let name_token = self.expect_ident("expected binding name")?;
        let (name, name_span) = ident_of(name_token)?;
        self.expect(&TokenKind::In, "expected `in`")?;
        let iter = self.parse_expr(0)?;
        self.expect(&TokenKind::Period, "expected `.`")?;
        let body = self.parse_block(false, false)?;
        self.expect_closer("each")?;
        let end = self.previous_span();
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

    fn end_value(&mut self, expr: ExprId) -> Result<(), SyntaxError> {
        if self.eat(&TokenKind::Period) || self.is_clause(expr) {
            return Ok(());
        }
        Err(self.error("expected `.`"))
    }

    fn parse_type(&mut self) -> Result<TypeExpr, SyntaxError> {
        self.parse_ty(true)
    }

    /// `multi` lets a name application eat comma-separated arguments.
    /// Nested applications take one argument so `outcome of Box of whole, text`
    /// is an outcome whose error type is `text`.
    fn parse_ty(&mut self, multi: bool) -> Result<TypeExpr, SyntaxError> {
        if self.eat(&TokenKind::Whole) {
            return Ok(TypeExpr::Named("int".to_string()));
        }
        if self.eat(&TokenKind::Real) {
            return Ok(TypeExpr::Named("float".to_string()));
        }
        if self.eat(&TokenKind::Flag) {
            return Ok(TypeExpr::Named("bool".to_string()));
        }
        if self.eat(&TokenKind::Text) {
            return Ok(TypeExpr::Named("str".to_string()));
        }
        if self.eat(&TokenKind::Bytes) {
            return Ok(TypeExpr::Named("bytes".to_string()));
        }
        if self.eat(&TokenKind::NoneTy) {
            return Ok(TypeExpr::Named("unit".to_string()));
        }
        if self.eat(&TokenKind::List) {
            self.expect(&TokenKind::Of, "expected `of`")?;
            return Ok(TypeExpr::Array(Box::new(self.parse_ty(false)?)));
        }
        if self.eat(&TokenKind::Table) {
            self.expect(&TokenKind::Of, "expected `of`")?;
            let key = self.parse_ty(false)?;
            self.expect(&TokenKind::To, "expected `to`")?;
            let value = self.parse_ty(false)?;
            return Ok(TypeExpr::App {
                name: "Map".to_string(),
                args: vec![key, value],
            });
        }
        if self.eat(&TokenKind::Maybe) {
            self.expect(&TokenKind::Of, "expected `of`")?;
            return Ok(TypeExpr::App {
                name: "Option".to_string(),
                args: vec![self.parse_ty(false)?],
            });
        }
        if self.eat(&TokenKind::Pair) {
            self.expect(&TokenKind::Of, "expected `of`")?;
            let left = self.parse_ty(false)?;
            self.expect(&TokenKind::Comma, "expected `,`")?;
            let right = self.parse_ty(false)?;
            return Ok(TypeExpr::App {
                name: "Pair".to_string(),
                args: vec![left, right],
            });
        }
        if self.eat(&TokenKind::Set) {
            self.expect(&TokenKind::Of, "expected `of`")?;
            return Ok(TypeExpr::App {
                name: "Set".to_string(),
                args: vec![self.parse_ty(false)?],
            });
        }
        if self.eat(&TokenKind::Outcome) {
            self.expect(&TokenKind::Of, "expected `of`")?;
            let ok = self.parse_ty(false)?;
            self.expect(&TokenKind::Comma, "expected `,`")?;
            let err = self.parse_ty(false)?;
            return Ok(TypeExpr::App {
                name: "Result".to_string(),
                args: vec![ok, err],
            });
        }
        if self.eat(&TokenKind::Task) {
            self.expect(&TokenKind::LParen, "expected `(`")?;
            let mut params = Vec::new();
            if !self.at(&TokenKind::RParen) {
                loop {
                    params.push(self.parse_ty(false)?);
                    if self.eat(&TokenKind::Comma) {
                        continue;
                    }
                    break;
                }
            }
            self.expect(&TokenKind::RParen, "expected `)`")?;
            let ret = Box::new(self.parse_ty(false)?);
            return Ok(TypeExpr::Fun { params, ret });
        }
        if self.eat(&TokenKind::LParen) {
            let inner = self.parse_ty(true)?;
            self.expect(&TokenKind::RParen, "expected `)`")?;
            return Ok(inner);
        }
        let token = self.expect_ident("expected type")?;
        let (name, span) = ident_of(token)?;
        if self.eat(&TokenKind::Of) {
            let mut args = vec![self.parse_ty(false)?];
            if multi {
                while self.eat(&TokenKind::Comma) {
                    args.push(self.parse_ty(false)?);
                }
            }
            return Ok(TypeExpr::App { name, args });
        }
        let known =
            self.known_types.contains(&name) || self.type_params.iter().any(|param| param == &name);
        if !known {
            return Err(SyntaxError::new(span, format!("unknown type `{name}`")));
        }
        Ok(TypeExpr::Named(name))
    }

    fn at_type(&self) -> bool {
        matches!(
            self.peek().kind,
            TokenKind::Whole
                | TokenKind::Real
                | TokenKind::Flag
                | TokenKind::Text
                | TokenKind::NoneTy
                | TokenKind::List
                | TokenKind::Table
                | TokenKind::Maybe
                | TokenKind::Outcome
                | TokenKind::Pair
                | TokenKind::Set
                | TokenKind::Bytes
                | TokenKind::Task
                | TokenKind::LParen
                | TokenKind::Ident(_)
        )
    }

    fn parse_expr(&mut self, min_bp: u8) -> Result<ExprId, SyntaxError> {
        self.parse_expr_bp(min_bp, true)
    }

    fn parse_expr_bp(&mut self, min_bp: u8, allow_range: bool) -> Result<ExprId, SyntaxError> {
        let mut lhs = self.parse_prefix()?;
        loop {
            if self.at(&TokenKind::LParen) {
                lhs = self.parse_call(lhs)?;
                continue;
            }
            if self.at(&TokenKind::LBracket) {
                lhs = self.parse_index_or_slice(lhs)?;
                continue;
            }
            if self.at(&TokenKind::Field) {
                lhs = self.parse_field_or_arm(lhs)?;
                continue;
            }
            if self.at(&TokenKind::Or) && self.looking_at(1, &TokenKind::Back) {
                self.bump();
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
                let end = self.parse_expr_bp(RANGE_RIGHT, true)?;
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
            let rhs = self.parse_expr_bp(right_bp, allow_range)?;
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
            TokenKind::Yes => {
                self.bump();
                Ok(self.ast.push_expr(ExprKind::Bool(true), token.span))
            }
            TokenKind::No => {
                self.bump();
                Ok(self.ast.push_expr(ExprKind::Bool(false), token.span))
            }
            TokenKind::Ident(name) => {
                let name = name.clone();
                self.bump();
                if self.at(&TokenKind::With) {
                    return self.parse_struct_lit(name, token.span);
                }
                if self.at(&TokenKind::Of) {
                    return self.parse_construct(None, name, token.span);
                }
                Ok(self.ast.push_expr(ExprKind::Ident(name), token.span))
            }
            TokenKind::Got => self.parse_builtin_ctor("Some", 1, token.span),
            TokenKind::Miss => self.parse_builtin_ctor("miss", 0, token.span),
            TokenKind::Done => self.parse_builtin_ctor("Ok", 1, token.span),
            TokenKind::Stuck => self.parse_builtin_ctor("Err", 1, token.span),
            TokenKind::Whole
            | TokenKind::Text
            | TokenKind::List
            | TokenKind::Table
            | TokenKind::Pair
            | TokenKind::Set
            | TokenKind::Bytes => self.parse_soft_name(&token),
            TokenKind::Skip => self.parse_named("skip", token.span),
            TokenKind::Leave => self.parse_named("leave", token.span),
            TokenKind::Ask => self.parse_ask(),
            TokenKind::Pick => self.parse_pick(),
            TokenKind::Do => self.parse_do(),
            TokenKind::Task => self.parse_closure(),
            TokenKind::Minus => {
                self.bump();
                let expr = self.parse_expr_bp(PREFIX_BP, true)?;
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
                let expr = self.parse_expr_bp(PREFIX_BP, true)?;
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
            _ => Err(self.error("expected expression")),
        }
    }

    fn parse_named(&mut self, name: &str, span: Span) -> Result<ExprId, SyntaxError> {
        self.bump();
        Ok(self.ast.push_expr(ExprKind::Ident(name.to_string()), span))
    }

    fn parse_soft_name(&mut self, token: &Token) -> Result<ExprId, SyntaxError> {
        let name = name_word(&token.kind).unwrap_or("name").to_string();
        let call = matches!(token.kind, TokenKind::Whole | TokenKind::Text)
            && self.looking_at(1, &TokenKind::LParen);
        let list = matches!(
            token.kind,
            TokenKind::List | TokenKind::Table | TokenKind::Pair | TokenKind::Set
        ) && self.looking_at(1, &TokenKind::LBracket);
        if call {
            return self.parse_converter(&name, token.span);
        }
        if list && matches!(token.kind, TokenKind::List) {
            return self.parse_list(token.span);
        }
        if list && matches!(token.kind, TokenKind::Pair) {
            return self.parse_pair(token.span);
        }
        if list && matches!(token.kind, TokenKind::Set) {
            return self.parse_set(token.span);
        }
        if list {
            return self.parse_table(token.span);
        }
        self.bump();
        Ok(self.ast.push_expr(ExprKind::Ident(name), token.span))
    }

    fn parse_converter(&mut self, name: &str, span: Span) -> Result<ExprId, SyntaxError> {
        self.bump();
        let callee = self.ast.push_expr(ExprKind::Ident(name.to_string()), span);
        if !self.at(&TokenKind::LParen) {
            return Err(self.error("expected `(`"));
        }
        self.parse_call(callee)
    }

    fn parse_list(&mut self, start: Span) -> Result<ExprId, SyntaxError> {
        self.bump();
        self.expect(&TokenKind::LBracket, "expected `[`")?;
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

    fn parse_set(&mut self, start: Span) -> Result<ExprId, SyntaxError> {
        self.bump();
        self.expect(&TokenKind::LBracket, "expected `[`")?;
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
        Ok(self
            .ast
            .push_expr(ExprKind::SetLit(elems), start.cover(end)))
    }

    fn parse_pair(&mut self, start: Span) -> Result<ExprId, SyntaxError> {
        self.bump();
        self.expect(&TokenKind::LBracket, "expected `[`")?;
        let left = self.parse_expr(0)?;
        self.expect(&TokenKind::Comma, "expected `,`")?;
        let right = self.parse_expr(0)?;
        if self.eat(&TokenKind::Comma) && !self.at(&TokenKind::RBracket) {
            return Err(self.error("a pair holds two values"));
        }
        let end = self.expect(&TokenKind::RBracket, "expected `]`")?.span;
        Ok(self
            .ast
            .push_expr(ExprKind::Pair(left, right), start.cover(end)))
    }

    fn parse_table(&mut self, start: Span) -> Result<ExprId, SyntaxError> {
        self.bump();
        self.expect(&TokenKind::LBracket, "expected `[`")?;
        let mut pairs = Vec::new();
        if !self.at(&TokenKind::RBracket) {
            loop {
                let key = self.parse_expr(0)?;
                self.expect(&TokenKind::Colon, "expected `:`")?;
                let value = self.parse_expr(0)?;
                pairs.push((key, value));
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
        Ok(self
            .ast
            .push_expr(ExprKind::MapLit(pairs), start.cover(end)))
    }

    fn parse_builtin_ctor(
        &mut self,
        variant: &str,
        arity: usize,
        start: Span,
    ) -> Result<ExprId, SyntaxError> {
        self.bump();
        let mut args = Vec::new();
        if arity > 0 {
            self.expect(&TokenKind::Of, "expected `of`")?;
            args.push(self.parse_expr(0)?);
        }
        let span = args
            .last()
            .map(|id| start.cover(self.ast.expr(*id).span))
            .unwrap_or(start);
        Ok(self.ast.push_expr(
            ExprKind::Construct {
                enum_name: None,
                variant: variant.to_string(),
                args,
            },
            span,
        ))
    }

    fn parse_construct(
        &mut self,
        enum_name: Option<String>,
        variant: String,
        start: Span,
    ) -> Result<ExprId, SyntaxError> {
        let mut args = Vec::new();
        if self.eat(&TokenKind::Of) {
            loop {
                args.push(self.parse_expr(0)?);
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        let end = args
            .last()
            .map(|id| self.ast.expr(*id).span)
            .unwrap_or(start);
        Ok(self.ast.push_expr(
            ExprKind::Construct {
                enum_name,
                variant,
                args,
            },
            start.cover(end),
        ))
    }

    fn parse_struct_lit(&mut self, name: String, name_span: Span) -> Result<ExprId, SyntaxError> {
        self.expect(&TokenKind::With, "expected `with`")?;
        let mut fields = Vec::new();
        if self.at_name() && self.looking_at(1, &TokenKind::Colon) {
            loop {
                let token = self.expect_ident("expected field name")?;
                let (field, span) = ident_of(token)?;
                self.expect(&TokenKind::Colon, "expected `:`")?;
                let value = self.parse_expr(0)?;
                fields.push(FieldInit {
                    name: field,
                    span,
                    value,
                });
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        let end = fields
            .last()
            .map(|field| self.ast.expr(field.value).span)
            .unwrap_or(name_span);
        Ok(self.ast.push_expr(
            ExprKind::StructLit {
                name,
                name_span,
                fields,
            },
            name_span.cover(end),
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

    fn parse_index_or_slice(&mut self, target: ExprId) -> Result<ExprId, SyntaxError> {
        let open = self.bump().span;
        let target_span = self.ast.expr(target).span;
        let start = if self.at(&TokenKind::DotDot) || self.at(&TokenKind::RBracket) {
            None
        } else {
            Some(self.parse_expr_bp(0, false)?)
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

    fn parse_field_or_arm(&mut self, target: ExprId) -> Result<ExprId, SyntaxError> {
        self.bump();
        let token = self.expect_ident("expected field name")?;
        let (name, name_span) = ident_of(token)?;
        let type_name = match &self.ast.expr(target).kind {
            ExprKind::Ident(type_name) => Some(type_name.clone()),
            _ => None,
        };
        let qualified = type_name
            .as_ref()
            .is_some_and(|type_name| self.known_types.contains(type_name));
        if self.at(&TokenKind::Of) || (qualified && !self.at(&TokenKind::LParen)) {
            return self.parse_construct(type_name, name, self.ast.expr(target).span);
        }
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

    fn parse_ask(&mut self) -> Result<ExprId, SyntaxError> {
        let start = self.bump().span;
        let cond = self.parse_expr(0)?;
        self.expect(&TokenKind::Period, "expected `.`")?;
        let then_branch = self.parse_block(true, false)?;
        let else_branch = if self.eat(&TokenKind::Else) {
            if self.at(&TokenKind::Ask) {
                Some(self.parse_ask()?)
            } else {
                self.expect(&TokenKind::Period, "expected `.`")?;
                Some(self.parse_block(false, false)?)
            }
        } else {
            None
        };
        self.expect_closer("ask")?;
        let end = self.previous_span();
        Ok(self.ast.push_expr(
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            },
            start.cover(end),
        ))
    }

    fn parse_do(&mut self) -> Result<ExprId, SyntaxError> {
        let start = self.bump().span;
        self.expect(&TokenKind::Period, "expected `.`")?;
        let body = self.parse_block(false, false)?;
        self.expect_closer("do")?;
        let end = self.previous_span();
        let ExprKind::Block { stmts, tail } = self.ast.expr(body).kind.clone() else {
            return Ok(body);
        };
        Ok(self
            .ast
            .push_expr(ExprKind::Block { stmts, tail }, start.cover(end)))
    }

    fn parse_pick(&mut self) -> Result<ExprId, SyntaxError> {
        let start = self.bump().span;
        let scrutinee = self.parse_expr(0)?;
        self.expect(&TokenKind::Period, "expected `.`")?;
        let mut arms = Vec::new();
        while self.at(&TokenKind::Case) {
            let case_span = self.bump().span;
            let pattern = self.parse_pattern()?;
            let guard = if self.eat(&TokenKind::When) {
                Some(self.parse_expr(0)?)
            } else {
                None
            };
            self.expect(&TokenKind::Period, "expected `.`")?;
            let body = self.parse_block(false, true)?;
            let end = self.ast.expr(body).span;
            arms.push(MatchArm {
                pattern,
                guard,
                body,
                span: case_span.cover(end),
            });
        }
        if arms.is_empty() {
            return Err(self.error("pick must have at least one case"));
        }
        self.expect_closer("pick")?;
        let end = self.previous_span();
        Ok(self
            .ast
            .push_expr(ExprKind::Match { scrutinee, arms }, start.cover(end)))
    }

    fn parse_closure(&mut self) -> Result<ExprId, SyntaxError> {
        let start = self.bump().span;
        let (type_params, bounds) = self.parse_type_params()?;
        let saved = self.type_params.len();
        self.type_params.extend(type_params.iter().cloned());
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
        let ret = if self.at_type() {
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(&TokenKind::Period, "expected `.`")?;
        let body = self.parse_block(false, false)?;
        self.expect_closer("task")?;
        self.type_params.truncate(saved);
        let end = self.previous_span();
        Ok(self.ast.push_expr(
            ExprKind::Closure {
                type_params,
                bounds,
                params,
                ret,
                body,
            },
            start.cover(end),
        ))
    }

    fn parse_pattern(&mut self) -> Result<Pattern, SyntaxError> {
        let token = self.peek().clone();
        match token.kind {
            TokenKind::Ident(name) if name == "_" => {
                self.bump();
                Ok(Pattern::Wild { span: token.span })
            }
            TokenKind::Yes => {
                self.bump();
                Ok(Pattern::LitBool {
                    value: true,
                    span: token.span,
                })
            }
            TokenKind::No => {
                self.bump();
                Ok(Pattern::LitBool {
                    value: false,
                    span: token.span,
                })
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
            TokenKind::Str(value) => {
                self.bump();
                Ok(Pattern::LitStr {
                    value,
                    span: token.span,
                })
            }
            TokenKind::Miss => {
                self.bump();
                Ok(Pattern::Variant {
                    enum_name: None,
                    variant: "miss".to_string(),
                    fields: Vec::new(),
                    span: token.span,
                })
            }
            TokenKind::Got | TokenKind::Done | TokenKind::Stuck => {
                self.bump();
                let variant = match token.kind {
                    TokenKind::Got => "Some",
                    TokenKind::Done => "Ok",
                    _ => "Err",
                };
                self.expect(&TokenKind::Of, "expected `of`")?;
                let field = self.parse_pattern()?;
                let span = token.span.cover(pattern_span(&field));
                Ok(Pattern::Variant {
                    enum_name: None,
                    variant: variant.to_string(),
                    fields: vec![field],
                    span,
                })
            }
            TokenKind::Whole
            | TokenKind::Real
            | TokenKind::Flag
            | TokenKind::Text
            | TokenKind::NoneTy
            | TokenKind::List
            | TokenKind::Table
            | TokenKind::Maybe
            | TokenKind::Outcome
            | TokenKind::Skip
            | TokenKind::Leave => {
                let (name, span) = ident_of(self.bump())?;
                Ok(Pattern::Bind { name, span })
            }
            TokenKind::Ident(name) => {
                self.bump();
                if self.eat(&TokenKind::Field) {
                    let variant = self.expect_ident("expected variant name")?;
                    let (variant, _) = ident_of(variant)?;
                    let fields = self.parse_pattern_payload()?;
                    let end = fields.last().map(pattern_span).unwrap_or(token.span);
                    return Ok(Pattern::Variant {
                        enum_name: Some(name),
                        variant,
                        fields,
                        span: token.span.cover(end),
                    });
                }
                if self.at(&TokenKind::With) {
                    return self.parse_struct_pattern(name, token.span);
                }
                if self.at(&TokenKind::Of) {
                    let fields = self.parse_pattern_payload()?;
                    let end = fields.last().map(pattern_span).unwrap_or(token.span);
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

    fn parse_pattern_payload(&mut self) -> Result<Vec<Pattern>, SyntaxError> {
        if !self.eat(&TokenKind::Of) {
            return Ok(Vec::new());
        }
        let mut fields = Vec::new();
        loop {
            fields.push(self.parse_pattern()?);
            if self.eat(&TokenKind::Comma) {
                continue;
            }
            break;
        }
        Ok(fields)
    }

    fn parse_struct_pattern(&mut self, name: String, start: Span) -> Result<Pattern, SyntaxError> {
        self.expect(&TokenKind::With, "expected `with`")?;
        let mut fields = Vec::new();
        if self.at_name() {
            loop {
                let token = self.expect_ident("expected field name")?;
                let (field, name_span) = ident_of(token)?;
                let pattern = if self.eat(&TokenKind::Colon) {
                    Some(Box::new(self.parse_pattern()?))
                } else {
                    None
                };
                fields.push(FieldPat {
                    name: field,
                    name_span,
                    pattern,
                });
                if self.eat(&TokenKind::Comma) {
                    continue;
                }
                break;
            }
        }
        let end = fields.last().map(|field| field.name_span).unwrap_or(start);
        Ok(Pattern::Struct {
            name,
            fields,
            span: start.cover(end),
        })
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

    fn is_clause(&self, id: ExprId) -> bool {
        matches!(
            self.ast.expr(id).kind,
            ExprKind::If { .. }
                | ExprKind::Block { .. }
                | ExprKind::Match { .. }
                | ExprKind::Closure { .. }
        )
    }

    fn at_name(&self) -> bool {
        name_word(&self.peek().kind).is_some()
    }

    fn at_ident(&self, name: &str) -> bool {
        matches!(&self.peek().kind, TokenKind::Ident(found) if found == name)
    }

    fn looking_at(&self, offset: usize, kind: &TokenKind) -> bool {
        self.tokens
            .get(self.index + offset)
            .is_some_and(|token| &token.kind == kind)
    }

    fn expect_closer(&mut self, name: &str) -> Result<Span, SyntaxError> {
        let token = self.bump();
        match token.kind {
            TokenKind::Closer(found) if found == name => Ok(token.span),
            TokenKind::Closer(found) => Err(SyntaxError::new(
                token.span,
                format!("expected `.{name}` to close this clause, found `.{found}`"),
            )),
            _ => Err(SyntaxError::new(
                token.span,
                format!("expected `.{name}` to close this clause"),
            )),
        }
    }

    fn at(&self, kind: &TokenKind) -> bool {
        &self.peek().kind == kind
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.at(kind) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: &TokenKind, message: &str) -> Result<Token, SyntaxError> {
        if self.at(kind) {
            Ok(self.bump())
        } else {
            Err(self.error(message))
        }
    }

    fn expect_ident(&mut self, message: &str) -> Result<Token, SyntaxError> {
        if self.at_name() {
            Ok(self.bump())
        } else {
            Err(self.error(message))
        }
    }

    fn bump(&mut self) -> Token {
        let token = self.tokens[self.index].clone();
        if self.index + 1 < self.tokens.len() {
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
    match name_word(&token.kind) {
        Some(name) => Ok((name.to_string(), token.span)),
        None => Err(SyntaxError::new(token.span, "expected identifier")),
    }
}

/// Words that name a type, and can also name a value when they are not
/// starting a type, a list, or a table.
fn name_word(kind: &TokenKind) -> Option<&str> {
    match kind {
        TokenKind::Ident(name) => Some(name.as_str()),
        TokenKind::Whole => Some("whole"),
        TokenKind::Real => Some("real"),
        TokenKind::Flag => Some("flag"),
        TokenKind::Text => Some("text"),
        TokenKind::NoneTy => Some("none"),
        TokenKind::List => Some("list"),
        TokenKind::Table => Some("table"),
        TokenKind::Maybe => Some("maybe"),
        TokenKind::Outcome => Some("outcome"),
        TokenKind::Skip => Some("skip"),
        TokenKind::Leave => Some("leave"),
        TokenKind::For => Some("for"),
        TokenKind::Promise => Some("promise"),
        TokenKind::Fulfill => Some("fulfill"),
        TokenKind::Fail => Some("fail"),
        TokenKind::Error => Some("error"),
        TokenKind::Pair => Some("pair"),
        TokenKind::Set => Some("set"),
        TokenKind::Bytes => Some("bytes"),
        TokenKind::Show => Some("show"),
        _ => None,
    }
}

fn pattern_span(pattern: &Pattern) -> Span {
    match pattern {
        Pattern::Wild { span }
        | Pattern::Bind { span, .. }
        | Pattern::LitInt { span, .. }
        | Pattern::LitFloat { span, .. }
        | Pattern::LitBool { span, .. }
        | Pattern::LitStr { span, .. }
        | Pattern::Variant { span, .. }
        | Pattern::Struct { span, .. } => *span,
    }
}

fn declared_type_names(tokens: &[Token]) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut depth = 0i32;
    for (index, token) in tokens.iter().enumerate() {
        match &token.kind {
            TokenKind::LParen | TokenKind::LBracket => depth += 1,
            TokenKind::RParen | TokenKind::RBracket => depth -= 1,
            TokenKind::Form | TokenKind::Choice | TokenKind::Error if depth == 0 => {
                if let Some(TokenKind::Ident(name)) = tokens.get(index + 1).map(|next| &next.kind) {
                    names.insert(name.clone());
                }
            }
            _ => {}
        }
    }
    names
}

const PREFIX_BP: u8 = 13;
const RANGE_LEFT: u8 = 8;
const RANGE_RIGHT: u8 = 9;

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
        let ast = parse("1 + 2 * 3.").unwrap();
        let id = ast.tail.unwrap();
        assert_eq!(binary_op(&ast, id), BinaryOp::Add);
    }

    #[test]
    fn parses_ask_and_a_task() {
        let source = "task fib (n: whole) whole.\n  ask n < 2.\n    yield n.\n  else.\n    yield fib(n - 1) + fib(n - 2).\n  .ask\n.fib\nshow fib(10).\n";
        let ast = parse(source).unwrap();
        assert_eq!(ast.functions.len(), 1);
        assert_eq!(ast.functions[0].name, "fib");
        assert!(ast.functions[0].ret.is_some());
        assert_eq!(ast.top_stmts.len(), 1);
    }

    #[test]
    fn parses_form_choice_and_pick() {
        let source = "\
form Point.\n  slot x: whole.\n  slot y: whole.\n  task moved (self, dx: whole) Point.\n    yield Point with x: self's x + dx, y: self's y.\n  .moved\n.Point\n\
choice Step.\n  arm Halt.\n  arm Walk of whole.\n.Step\n\
task steps (move: Step) whole.\n  pick move.\n    case Halt.\n      yield 0.\n    case Walk of n.\n      yield n.\n  .pick\n.steps\n";
        let ast = parse(source).unwrap();
        assert_eq!(ast.structs.len(), 1);
        assert_eq!(ast.structs[0].methods.len(), 1);
        assert!(ast.structs[0].methods[0].has_self);
        assert_eq!(ast.enums[0].variants.len(), 2);
        assert_eq!(ast.functions.len(), 1);
    }

    #[test]
    fn reports_a_missing_period() {
        let error = parse("hold n = 1").unwrap_err();
        assert_eq!(error.message, "expected `.`");
    }

    #[test]
    fn parses_lists_tables_and_or_back() {
        let ast = parse("hold items = list[1, 2].\nhold m: table of text to whole = table[].\nhold raw = read(path) or back.\n").unwrap();
        assert_eq!(ast.top_stmts.len(), 3);
    }

    #[test]
    fn a_closer_must_name_its_clause() {
        let error = parse("task fib (n: whole) whole.\n  yield n.\n.other\n").unwrap_err();
        assert!(
            error.message.contains("expected `.fib`"),
            "{}",
            error.message
        );
    }
}

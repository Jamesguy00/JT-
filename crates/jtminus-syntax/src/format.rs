//! Reprint a parsed program in a stable Seal layout.
//!
//! `note` comments outside of strings are kept and placed before the next
//! item. The printer does not try to keep the original spacing.

use crate::ast::{
    AssignTarget, Ast, BinaryOp, EnumDecl, ExprId, ExprKind, FieldDecl, FulfillDecl, Function,
    Import, InterpPart, MatchArm, Param, Pattern, PromiseDecl, StmtId, StmtKind, StructDecl,
    TypeExpr, UnaryOp, VariantDecl,
};
use crate::parse;
use crate::token::SyntaxError;

/// Parse `source` and print it in canonical form.
pub fn format_source(source: &str) -> Result<String, SyntaxError> {
    let ast = parse(source)?;
    Ok(print_ast(&ast, source))
}

fn print_ast(ast: &Ast, source: &str) -> String {
    let mut printer = Printer {
        ast,
        comments: comments(source),
        comment_at: 0,
        out: String::new(),
        indent: 0,
        at_line_start: true,
    };
    let mut items = Vec::new();
    for import in &ast.imports {
        items.push((import.span.start, Item::Import(import)));
    }
    for decl in &ast.structs {
        items.push((decl.span.start, Item::Struct(decl)));
    }
    for decl in &ast.enums {
        items.push((decl.span.start, Item::Enum(decl)));
    }
    for function in &ast.functions {
        items.push((function.span.start, Item::Function(function)));
    }
    for promise in &ast.promises {
        items.push((promise.span.start, Item::Promise(promise)));
    }
    for fulfill in &ast.fulfills {
        items.push((fulfill.span.start, Item::Fulfill(fulfill)));
    }
    for stmt in &ast.top_stmts {
        let span = ast.stmt(*stmt).span.start;
        items.push((span, Item::Stmt(*stmt)));
    }
    if let Some(tail) = ast.tail {
        items.push((ast.expr(tail).span.start, Item::Tail(tail)));
    }
    items.sort_by_key(|(start, _)| *start);
    for (start, item) in items {
        printer.flush_before(start);
        if !printer.out.is_empty() && !printer.out.ends_with("\n\n") {
            printer.newline();
        }
        match item {
            Item::Import(import) => printer.import(import),
            Item::Struct(decl) => printer.struct_decl(decl),
            Item::Enum(decl) => printer.enum_decl(decl),
            Item::Function(function) => printer.function(function),
            Item::Promise(promise) => printer.promise(promise),
            Item::Fulfill(fulfill) => printer.fulfill(fulfill),
            Item::Stmt(stmt) => printer.stmt(stmt),
            Item::Tail(expr) => printer.expr(expr, 0),
        }
        printer.newline();
    }
    printer.flush_before(u32::MAX);
    if !printer.out.ends_with('\n') {
        printer.out.push('\n');
    }
    printer.out
}

enum Item<'a> {
    Import(&'a Import),
    Struct(&'a StructDecl),
    Enum(&'a EnumDecl),
    Function(&'a Function),
    Promise(&'a PromiseDecl),
    Fulfill(&'a FulfillDecl),
    Stmt(StmtId),
    Tail(ExprId),
}

struct Printer<'a> {
    ast: &'a Ast,
    comments: Vec<(u32, String)>,
    comment_at: usize,
    out: String,
    indent: usize,
    at_line_start: bool,
}

impl Printer<'_> {
    fn flush_before(&mut self, pos: u32) {
        while self.comment_at < self.comments.len() && self.comments[self.comment_at].0 < pos {
            let text = self.comments[self.comment_at].1.clone();
            self.comment_at += 1;
            self.newline();
            self.push(&text);
            self.newline();
        }
    }

    fn newline(&mut self) {
        if self.out.is_empty() {
            return;
        }
        if !self.out.ends_with('\n') {
            self.out.push('\n');
        }
        self.at_line_start = true;
    }

    fn push(&mut self, text: &str) {
        if self.at_line_start {
            for _ in 0..self.indent {
                self.out.push_str("  ");
            }
            self.at_line_start = false;
        }
        self.out.push_str(text);
    }

    fn import(&mut self, import: &Import) {
        self.push("open ");
        self.push(&escape(&import.path));
        if let Some(names) = &import.sharing {
            self.push(" sharing ");
            for (index, name) in names.iter().enumerate() {
                if index > 0 {
                    self.push(", ");
                }
                self.push(name);
            }
        }
        self.push(".");
    }

    fn function(&mut self, function: &Function) {
        if function.shared {
            self.push("shared ");
        }
        self.push("task ");
        self.push(&function.name);
        self.type_params(&function.type_params, &function.bounds);
        self.params(&function.params);
        self.result_type(function.ret.as_ref());
        self.push(".");
        self.write_body(function.body);
        self.newline();
        self.push(".");
        self.push(&function.name);
    }

    fn struct_decl(&mut self, decl: &StructDecl) {
        if decl.shared {
            self.push("shared ");
        }
        self.push("form ");
        self.push(&decl.name);
        self.type_params(&decl.type_params, &[]);
        self.push(".");
        self.indent += 1;
        for field in &decl.fields {
            self.newline();
            self.field_decl(field);
            self.push(".");
        }
        for method in &decl.methods {
            self.newline();
            self.push("task ");
            self.push(&method.name);
            self.push("(");
            if method.has_self {
                self.push("self");
                if !method.params.is_empty() {
                    self.push(", ");
                }
            }
            self.param_list(&method.params);
            self.push(")");
            self.result_type(method.ret.as_ref());
            self.push(".");
            self.write_body(method.body);
            self.newline();
            self.push(".");
            self.push(&method.name);
        }
        self.indent -= 1;
        self.newline();
        self.push(".");
        self.push(&decl.name);
    }

    fn field_decl(&mut self, field: &FieldDecl) {
        self.push("slot ");
        self.push(&field.name);
        self.push(": ");
        self.ty(&field.ty);
    }

    fn enum_decl(&mut self, decl: &EnumDecl) {
        if decl.shared {
            self.push("shared ");
        }
        self.push(if decl.is_error { "error " } else { "choice " });
        self.push(&decl.name);
        self.type_params(&decl.type_params, &[]);
        self.push(".");
        self.indent += 1;
        for variant in &decl.variants {
            self.newline();
            self.push("arm ");
            self.variant(variant);
            self.push(".");
        }
        self.indent -= 1;
        self.newline();
        self.push(".");
        self.push(&decl.name);
    }

    fn variant(&mut self, variant: &VariantDecl) {
        self.push(&variant.name);
        if !variant.fields.is_empty() {
            self.push(" of ");
            for (index, ty) in variant.fields.iter().enumerate() {
                if index > 0 {
                    self.push(", ");
                }
                self.ty(ty);
            }
        }
    }

    fn type_params(&mut self, params: &[String], bounds: &[Vec<String>]) {
        if params.is_empty() {
            return;
        }
        self.push("<");
        for (index, param) in params.iter().enumerate() {
            if index > 0 {
                self.push(", ");
            }
            self.push(param);
            if let Some(promised) = bounds.get(index).filter(|promised| !promised.is_empty()) {
                self.push(": ");
                for (bound_at, promise) in promised.iter().enumerate() {
                    if bound_at > 0 {
                        self.push(" + ");
                    }
                    self.push(promise);
                }
            }
        }
        self.push(">");
    }

    fn promise(&mut self, decl: &PromiseDecl) {
        if decl.shared {
            self.push("shared ");
        }
        self.push("promise ");
        self.push(&decl.name);
        self.type_params(&decl.type_params, &[]);
        self.push(".");
        self.indent += 1;
        for method in &decl.methods {
            self.newline();
            self.push("task ");
            self.push(&method.name);
            self.push(" (self");
            for param in &method.params {
                self.push(", ");
                self.push(&param.name);
                if let Some(ty) = &param.ty {
                    self.push(": ");
                    self.ty(ty);
                }
            }
            self.push(")");
            self.result_type(method.ret.as_ref());
            self.push(".");
        }
        self.indent -= 1;
        self.newline();
        self.push(".");
        self.push(&decl.name);
    }

    fn fulfill(&mut self, decl: &FulfillDecl) {
        self.push("fulfill ");
        self.push(&decl.promise);
        if !decl.type_args.is_empty() {
            self.push(" of ");
            for (index, ty) in decl.type_args.iter().enumerate() {
                if index > 0 {
                    self.push(", ");
                }
                self.ty(ty);
            }
        }
        self.push(" for ");
        self.push(&decl.type_name);
        self.push(".");
        self.indent += 1;
        for method in &decl.methods {
            self.newline();
            self.push("task ");
            self.push(&method.name);
            self.push(" (self");
            for param in &method.params {
                self.push(", ");
                self.push(&param.name);
                if let Some(ty) = &param.ty {
                    self.push(": ");
                    self.ty(ty);
                }
            }
            self.push(")");
            self.result_type(method.ret.as_ref());
            self.push(".");
            self.write_body(method.body);
            self.newline();
            self.push(".");
            self.push(&method.name);
        }
        self.indent -= 1;
        self.newline();
        self.push(".");
        self.push(&decl.promise);
    }

    fn params(&mut self, params: &[Param]) {
        self.push("(");
        self.param_list(params);
        self.push(")");
    }

    fn param_list(&mut self, params: &[Param]) {
        for (index, param) in params.iter().enumerate() {
            if index > 0 {
                self.push(", ");
            }
            self.push(&param.name);
            if let Some(ty) = &param.ty {
                self.push(": ");
                self.ty(ty);
            }
        }
    }

    fn result_type(&mut self, ty: Option<&TypeExpr>) {
        if let Some(ty) = ty {
            self.push(" ");
            self.ty(ty);
        }
    }

    fn ty(&mut self, ty: &TypeExpr) {
        match ty {
            TypeExpr::Named(name) => self.push(seal_type(name)),
            TypeExpr::App { name, args } => match (name.as_str(), args.as_slice()) {
                ("Option", [inner]) => {
                    self.push("maybe of ");
                    self.ty(inner);
                }
                ("Result", [ok, err]) => {
                    self.push("outcome of ");
                    self.ty(ok);
                    self.push(", ");
                    self.ty(err);
                }
                ("Map", [key, value]) => {
                    self.push("table of ");
                    self.ty(key);
                    self.push(" to ");
                    self.ty(value);
                }
                ("Pair", [left, right]) => {
                    self.push("pair of ");
                    self.ty(left);
                    self.push(", ");
                    self.ty(right);
                }
                ("Set", [inner]) => {
                    self.push("set of ");
                    self.ty(inner);
                }
                _ => {
                    self.push(name);
                    if !args.is_empty() {
                        self.push(" of ");
                        for (index, arg) in args.iter().enumerate() {
                            if index > 0 {
                                self.push(", ");
                            }
                            self.ty(arg);
                        }
                    }
                }
            },
            TypeExpr::Array(inner) => {
                self.push("list of ");
                self.ty(inner);
            }
            TypeExpr::Fun { params, ret } => {
                self.push("task(");
                for (index, param) in params.iter().enumerate() {
                    if index > 0 {
                        self.push(", ");
                    }
                    self.ty(param);
                }
                self.push(") ");
                self.ty(ret);
            }
        }
    }

    fn write_body(&mut self, id: ExprId) {
        let ExprKind::Block { stmts, tail } = &self.ast.expr(id).kind else {
            self.indent += 1;
            self.newline();
            self.expr(id, 0);
            self.push(".");
            self.indent -= 1;
            return;
        };
        let stmts = stmts.clone();
        let tail = *tail;
        self.indent += 1;
        for stmt in stmts {
            let start = self.ast.stmt(stmt).span.start;
            self.flush_before(start);
            self.newline();
            self.stmt(stmt);
        }
        if let Some(tail) = tail {
            let start = self.ast.expr(tail).span.start;
            self.flush_before(start);
            self.newline();
            self.expr(tail, 0);
            if !self.is_clause(tail) {
                self.push(".");
            }
        }
        self.indent -= 1;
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

    fn stmt(&mut self, id: StmtId) {
        match &self.ast.stmt(id).kind {
            StmtKind::Let { name, ty, init, .. } => {
                self.push("hold ");
                self.push(name);
                if let Some(ty) = ty {
                    self.push(": ");
                    self.ty(ty);
                }
                self.push(" = ");
                self.expr(*init, 0);
                if !self.is_clause(*init) {
                    self.push(".");
                }
            }
            StmtKind::Assign { target, value } => {
                self.push("redo ");
                self.assign(target);
                self.push(" = ");
                self.expr(*value, 0);
                if !self.is_clause(*value) {
                    self.push(".");
                }
            }
            StmtKind::While { cond, body } => {
                self.push("repeat while ");
                self.expr(*cond, 0);
                self.push(".");
                self.write_body(*body);
                self.newline();
                self.push(".repeat");
            }
            StmtKind::For {
                name, iter, body, ..
            } => {
                self.push("each ");
                self.push(name);
                self.push(" in ");
                self.expr(*iter, 0);
                self.push(".");
                self.write_body(*body);
                self.newline();
                self.push(".each");
            }
            StmtKind::Break => self.push("leave."),
            StmtKind::Continue => self.push("skip."),
            StmtKind::Fail { value } => {
                self.push("fail ");
                self.expr(*value, 0);
                if !self.is_clause(*value) {
                    self.push(".");
                }
            }
            StmtKind::Return { value } => {
                self.push("yield ");
                self.expr(*value, 0);
                if !self.is_clause(*value) {
                    self.push(".");
                }
            }
            StmtKind::Expr(expr) => {
                if let ExprKind::Call { callee, args } = &self.ast.expr(*expr).kind {
                    if let ExprKind::Ident(name) = &self.ast.expr(*callee).kind {
                        if name == "show" && args.len() == 1 {
                            let arg = args[0];
                            self.push("show ");
                            self.expr(arg, 0);
                            if !self.is_clause(arg) {
                                self.push(".");
                            }
                            return;
                        }
                    }
                }
                self.expr(*expr, 0);
                if !self.is_clause(*expr) {
                    self.push(".");
                }
            }
        }
    }

    fn assign(&mut self, target: &AssignTarget) {
        match target {
            AssignTarget::Name { name, .. } => self.push(name),
            AssignTarget::Index { target, index } => {
                self.assign(target);
                self.push("[");
                self.expr(*index, 0);
                self.push("]");
            }
            AssignTarget::Field { target, name, .. } => {
                self.assign(target);
                self.push("'s ");
                self.push(name);
            }
        }
    }

    fn expr(&mut self, id: ExprId, min: u8) {
        match &self.ast.expr(id).kind {
            ExprKind::Int(value) => self.push(&value.to_string()),
            ExprKind::Float(bits) => self.push(&format_float(*bits)),
            ExprKind::Bool(value) => self.push(if *value { "yes" } else { "no" }),
            ExprKind::Str(value) => self.push(&escape(value)),
            ExprKind::Interp(parts) => self.interp(parts),
            ExprKind::Ident(name) => self.push(name),
            ExprKind::Array(items) => {
                let items = items.clone();
                self.push("list[");
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        self.push(", ");
                    }
                    self.expr(*item, 0);
                }
                self.push("]");
            }
            ExprKind::Index { target, index } => {
                self.expr(*target, 15);
                self.push("[");
                self.expr(*index, 0);
                self.push("]");
            }
            ExprKind::Slice { target, start, end } => {
                self.expr(*target, 15);
                self.push("[");
                if let Some(start) = start {
                    self.expr(*start, 9);
                }
                self.push("..");
                if let Some(end) = end {
                    self.expr(*end, 9);
                }
                self.push("]");
            }
            ExprKind::Range { start, end } => {
                self.wrap(8, min, |printer| {
                    printer.expr(*start, 8);
                    printer.push("..");
                    printer.expr(*end, 9);
                });
            }
            ExprKind::Unary { op, expr } => {
                self.wrap(13, min, |printer| {
                    printer.push(match op {
                        UnaryOp::Neg => "-",
                        UnaryOp::Not => "!",
                    });
                    printer.expr(*expr, 13);
                });
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let power = binary_power(*op);
                self.wrap(power, min, |printer| {
                    printer.expr(*lhs, power);
                    printer.push(" ");
                    printer.push(binary_text(*op));
                    printer.push(" ");
                    printer.expr(*rhs, power + 1);
                });
            }
            ExprKind::Call { callee, args } => {
                self.expr(*callee, 15);
                self.push("(");
                for (index, arg) in args.iter().enumerate() {
                    if index > 0 {
                        self.push(", ");
                    }
                    self.expr(*arg, 0);
                }
                self.push(")");
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let cond = *cond;
                let then_branch = *then_branch;
                let else_branch = *else_branch;
                self.push("ask ");
                self.expr(cond, 0);
                self.push(".");
                self.write_body(then_branch);
                if let Some(else_branch) = else_branch {
                    self.newline();
                    if matches!(self.ast.expr(else_branch).kind, ExprKind::If { .. }) {
                        self.push("else ");
                        self.expr(else_branch, 0);
                    } else {
                        self.push("else.");
                        self.write_body(else_branch);
                    }
                }
                self.newline();
                self.push(".ask");
            }
            ExprKind::Block { .. } => {
                self.push("do.");
                self.write_body(id);
                self.newline();
                self.push(".do");
            }
            ExprKind::StructLit { name, fields, .. } => {
                let name = name.clone();
                let fields = fields.clone();
                self.push(&name);
                self.push(" with");
                for (index, field) in fields.iter().enumerate() {
                    if index > 0 {
                        self.push(",");
                    }
                    self.push(" ");
                    self.push(&field.name);
                    self.push(": ");
                    self.expr(field.value, 0);
                }
            }
            ExprKind::Field { target, name, .. } => {
                let target = *target;
                let name = name.clone();
                self.expr(target, 15);
                self.push("'s ");
                self.push(&name);
            }
            ExprKind::Construct {
                enum_name,
                variant,
                args,
            } => {
                let enum_name = enum_name.clone();
                let variant = seal_variant(variant);
                let args = args.clone();
                if let Some(enum_name) = enum_name {
                    self.push(&enum_name);
                    self.push("'s ");
                }
                self.push(variant);
                if !args.is_empty() {
                    self.push(" of ");
                    for (index, arg) in args.iter().enumerate() {
                        if index > 0 {
                            self.push(", ");
                        }
                        self.expr(*arg, 0);
                    }
                }
            }
            ExprKind::Match { scrutinee, arms } => {
                let scrutinee = *scrutinee;
                let arms = arms.clone();
                self.push("pick ");
                self.expr(scrutinee, 0);
                self.push(".");
                self.indent += 1;
                for arm in &arms {
                    self.newline();
                    self.arm(arm);
                }
                self.indent -= 1;
                self.newline();
                self.push(".pick");
            }
            ExprKind::Try(inner) => {
                let inner = *inner;
                self.expr(inner, 15);
                self.push(" or back");
            }
            ExprKind::Pair(left, right) => {
                let left = *left;
                let right = *right;
                self.push("pair[");
                self.expr(left, 0);
                self.push(", ");
                self.expr(right, 0);
                self.push("]");
            }
            ExprKind::Closure {
                type_params,
                bounds,
                params,
                ret,
                body,
            } => {
                let type_params = type_params.clone();
                let bounds = bounds.clone();
                let params = params.clone();
                let ret = ret.clone();
                let body = *body;
                self.push("task");
                self.type_params(&type_params, &bounds);
                if type_params.is_empty() {
                    self.push(" ");
                }
                self.params(&params);
                self.result_type(ret.as_ref());
                self.push(".");
                self.write_body(body);
                self.newline();
                self.push(".task");
            }
            ExprKind::SetLit(items) => {
                let items = items.clone();
                self.push("set[");
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        self.push(", ");
                    }
                    self.expr(*item, 0);
                }
                self.push("]");
            }
            ExprKind::MapLit(pairs) => {
                let pairs = pairs.clone();
                self.push("table[");
                for (index, (key, value)) in pairs.iter().enumerate() {
                    if index > 0 {
                        self.push(", ");
                    }
                    self.expr(*key, 0);
                    self.push(": ");
                    self.expr(*value, 0);
                }
                self.push("]");
            }
        }
    }

    fn arm(&mut self, arm: &MatchArm) {
        self.push("case ");
        self.pattern(&arm.pattern);
        if let Some(guard) = arm.guard {
            self.push(" when ");
            self.expr(guard, 0);
        }
        self.push(".");
        self.write_body(arm.body);
    }

    fn pattern(&mut self, pattern: &Pattern) {
        match pattern {
            Pattern::Wild { .. } => self.push("_"),
            Pattern::Bind { name, .. } => self.push(name),
            Pattern::LitInt { value, .. } => self.push(&value.to_string()),
            Pattern::LitFloat { bits, .. } => self.push(&format_float(*bits)),
            Pattern::LitBool { value, .. } => self.push(if *value { "yes" } else { "no" }),
            Pattern::LitStr { value, .. } => self.push(&escape(value)),
            Pattern::Variant {
                enum_name,
                variant,
                fields,
                ..
            } => {
                if let Some(enum_name) = enum_name {
                    self.push(enum_name);
                    self.push("'s ");
                }
                self.push(seal_variant(variant));
                if !fields.is_empty() {
                    self.push(" of ");
                    for (index, field) in fields.iter().enumerate() {
                        if index > 0 {
                            self.push(", ");
                        }
                        self.pattern(field);
                    }
                }
            }
            Pattern::Struct { name, fields, .. } => {
                self.push(name);
                self.push(" with");
                for (index, field) in fields.iter().enumerate() {
                    if index > 0 {
                        self.push(",");
                    }
                    self.push(" ");
                    self.push(&field.name);
                    if let Some(pattern) = &field.pattern {
                        self.push(": ");
                        self.pattern(pattern);
                    }
                }
            }
        }
    }

    fn interp(&mut self, parts: &[InterpPart]) {
        self.push("\"");
        for part in parts {
            match part {
                InterpPart::Text(text) => {
                    for ch in text.chars() {
                        match ch {
                            '\\' => self.push("\\\\"),
                            '"' => self.push("\\\""),
                            '\n' => self.push("\\n"),
                            '\r' => self.push("\\r"),
                            '\t' => self.push("\\t"),
                            '{' => self.push("{{"),
                            '}' => self.push("}}"),
                            other => self.push(&other.to_string()),
                        }
                    }
                }
                InterpPart::Expr(expr) => {
                    self.push("{");
                    self.expr(*expr, 0);
                    self.push("}");
                }
            }
        }
        self.push("\"");
    }

    fn wrap(&mut self, power: u8, min: u8, body: impl FnOnce(&mut Self)) {
        let paren = power < min;
        if paren {
            self.push("(");
        }
        body(self);
        if paren {
            self.push(")");
        }
    }
}

fn binary_power(op: BinaryOp) -> u8 {
    match op {
        BinaryOp::Or => 1,
        BinaryOp::And => 3,
        BinaryOp::Eq | BinaryOp::NotEq => 5,
        BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq => 7,
        BinaryOp::Add | BinaryOp::Sub => 9,
        BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem => 11,
    }
}

fn binary_text(op: BinaryOp) -> &'static str {
    match op {
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Rem => "%",
        BinaryOp::Eq => "==",
        BinaryOp::NotEq => "!=",
        BinaryOp::Lt => "<",
        BinaryOp::LtEq => "<=",
        BinaryOp::Gt => ">",
        BinaryOp::GtEq => ">=",
        BinaryOp::And => "&&",
        BinaryOp::Or => "||",
    }
}

fn seal_type(name: &str) -> &str {
    match name {
        "int" => "whole",
        "float" => "real",
        "bool" => "flag",
        "str" => "text",
        "unit" => "none",
        other => other,
    }
}

fn seal_variant(name: &str) -> &str {
    match name {
        "Some" => "got",
        "None" => "miss",
        "Ok" => "done",
        "Err" => "stuck",
        other => other,
    }
}

fn format_float(bits: u64) -> String {
    let text = format!("{}", f64::from_bits(bits));
    if text.contains('.') || text.contains('e') || text.contains('E') {
        text
    } else {
        format!("{text}.0")
    }
}

fn escape(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '{' => out.push_str("{{"),
            '}' => out.push_str("}}"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn comments(source: &str) -> Vec<(u32, String)> {
    let bytes = source.as_bytes();
    let mut index = 0;
    let mut found = Vec::new();
    while index < bytes.len() {
        if bytes[index] == b'"' {
            index += 1;
            while index < bytes.len() {
                if bytes[index] == b'\\' {
                    index += 2;
                    continue;
                }
                if bytes[index] == b'"' {
                    index += 1;
                    break;
                }
                index += 1;
            }
            continue;
        }
        if source[index..].starts_with("note")
            && (index == 0 || !source.as_bytes()[index - 1].is_ascii_alphanumeric())
            && source
                .as_bytes()
                .get(index + 4)
                .is_none_or(|byte| !byte.is_ascii_alphanumeric() && *byte != b'_')
        {
            let start = index;
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            let text = source[start..index].trim_end().to_string();
            found.push((start as u32, text));
            continue;
        }
        index += 1;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_is_stable_and_keeps_comments() {
        let source = "note total\nhold a = 20.\nhold b = 22.\nshow a + b * 2.\n";
        let once = format_source(source).unwrap();
        assert!(once.contains("note total"), "{once}");
        assert_eq!(format_source(&once).unwrap(), once);
        let nested = format_source("show (1 + 2) * 3.\n").unwrap();
        assert!(nested.contains("(1 + 2) * 3"), "{nested}");
    }

    #[test]
    fn formatting_keeps_a_literal_brace() {
        let once = format_source("show \"{{\".\n").unwrap();
        assert!(once.contains("\"{{\""), "{once}");
        assert_eq!(format_source(&once).unwrap(), once);
    }
}

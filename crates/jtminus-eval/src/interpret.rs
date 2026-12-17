//! Tree walk over a resolved chunk.
//!
//! `return` leaves the current function immediately. `break` and `continue`
//! leave the innermost `while` or `for` and propagate through blocks and
//! `if` expressions. A function that sees either one reports a runtime error.

use jtminus_resolve::{
    Callee, ExprId, ExprKind, Hir, InterpPart, LValue, Place, ResolvedChunk, ResolvedFunction,
    StmtId, StmtKind,
};
use jtminus_syntax::{BinaryOp, Span, UnaryOp};

use crate::{ExecEnv, RuntimeError, RuntimeErrorKind, Value};

/// The walker recurses on the native stack, so this stays small enough to
/// report a structured error before the thread stack itself overflows.
const MAX_CALL_DEPTH: usize = 64;

/// Where `print` writes. Tests capture bytes; the CLI inherits the terminal.
#[derive(Debug)]
pub enum Output {
    Capture(Vec<u8>),
    Inherit,
}

/// Executes a resolved, type-checked chunk.
pub trait Backend {
    fn execute(
        &mut self,
        chunk: &ResolvedChunk,
        session: &mut ExecEnv,
    ) -> Result<Value, RuntimeError>;
}

/// Reference tree-walk interpreter.
#[derive(Debug, Default)]
pub struct TreeWalk;

impl Backend for TreeWalk {
    fn execute(
        &mut self,
        chunk: &ResolvedChunk,
        session: &mut ExecEnv,
    ) -> Result<Value, RuntimeError> {
        let mut vm = Vm {
            functions: &session.functions,
            top: &chunk.top,
            globals: &mut session.globals,
            output: &mut session.output,
            frames: Vec::new(),
        };
        match vm.run(&chunk.body, chunk.tail) {
            Ok(value) | Err(Early::Return(value)) => Ok(value),
            Err(Early::Break(span)) => Err(outside_loop(span, "break outside of a loop")),
            Err(Early::Continue(span)) => Err(outside_loop(span, "continue outside of a loop")),
            Err(Early::Error(error)) => Err(error),
        }
    }
}

enum Early {
    Return(Value),
    Break(Span),
    Continue(Span),
    Error(RuntimeError),
}

impl From<RuntimeError> for Early {
    fn from(error: RuntimeError) -> Self {
        Early::Error(error)
    }
}

#[derive(Clone, Copy)]
enum Which {
    Top,
    Func(usize),
}

struct Vm<'a> {
    functions: &'a [ResolvedFunction],
    top: &'a Hir,
    globals: &'a mut Vec<Value>,
    output: &'a mut Output,
    frames: Vec<Vec<Value>>,
}

impl Vm<'_> {
    fn run(&mut self, body: &[StmtId], tail: Option<ExprId>) -> Result<Value, Early> {
        for stmt in body {
            self.exec_stmt(Which::Top, *stmt)?;
        }
        match tail {
            Some(expr) => self.eval(Which::Top, expr),
            None => Ok(Value::Unit),
        }
    }

    fn exec_stmt(&mut self, which: Which, id: StmtId) -> Result<(), Early> {
        let (kind, span) = self.stmt(which, id);
        match kind {
            StmtKind::Let { place, init, .. } => {
                let value = self.eval(which, init)?;
                self.set_place(place, value);
            }
            StmtKind::Assign { target, value } => {
                let value = self.eval(which, value)?;
                self.assign_lvalue(which, &target, value, span)?;
            }
            StmtKind::While { cond, body } => loop {
                let cond_value = match self.eval(which, cond) {
                    Ok(value) => value,
                    Err(Early::Break(_)) => break,
                    Err(Early::Continue(_)) => continue,
                    Err(other) => return Err(other),
                };
                match cond_value {
                    Value::Bool(true) => {}
                    Value::Bool(false) => break,
                    other => {
                        return Err(type_error(
                            span,
                            format!("condition must be a bool, found {}", other.type_name()),
                        )
                        .into());
                    }
                }
                if self.loop_body(which, body)? {
                    break;
                }
            },
            StmtKind::For { place, iter, body } => {
                self.exec_for(which, place, iter, body, span)?;
            }
            StmtKind::Break => return Err(Early::Break(span)),
            StmtKind::Continue => return Err(Early::Continue(span)),
            StmtKind::Return { value } => {
                let value = self.eval(which, value)?;
                return Err(Early::Return(value));
            }
            StmtKind::Expr(expr) => {
                self.eval(which, expr)?;
            }
        }
        Ok(())
    }

    /// Runs one loop body. Returns true when `break` ended the loop.
    fn loop_body(&mut self, which: Which, body: ExprId) -> Result<bool, Early> {
        match self.eval(which, body) {
            Ok(_) | Err(Early::Continue(_)) => Ok(false),
            Err(Early::Break(_)) => Ok(true),
            Err(other) => Err(other),
        }
    }

    fn exec_for(
        &mut self,
        which: Which,
        place: Place,
        iter: ExprId,
        body: ExprId,
        span: Span,
    ) -> Result<(), Early> {
        match self.eval(which, iter)? {
            Value::Array(items) => {
                for item in items {
                    self.set_place(place, item);
                    if self.loop_body(which, body)? {
                        break;
                    }
                }
            }
            Value::Str(text) => {
                for ch in text.chars() {
                    self.set_place(place, Value::Str(ch.to_string()));
                    if self.loop_body(which, body)? {
                        break;
                    }
                }
            }
            Value::Range { start, end } => {
                let mut cursor = start;
                while cursor < end {
                    self.set_place(place, Value::Int(cursor));
                    if self.loop_body(which, body)? {
                        break;
                    }
                    match cursor.checked_add(1) {
                        Some(next) => cursor = next,
                        None => break,
                    }
                }
            }
            other => {
                return Err(
                    type_error(span, format!("cannot iterate over {}", other.type_name())).into(),
                );
            }
        }
        Ok(())
    }

    fn eval(&mut self, which: Which, id: ExprId) -> Result<Value, Early> {
        let (kind, span) = self.expr(which, id);
        match kind {
            ExprKind::Int(value) => Ok(Value::Int(value)),
            ExprKind::Float(bits) => Ok(Value::Float(bits)),
            ExprKind::Bool(value) => Ok(Value::Bool(value)),
            ExprKind::Str(value) => Ok(Value::Str(value)),
            ExprKind::Array(exprs) => {
                let mut items = Vec::with_capacity(exprs.len());
                for expr in exprs {
                    items.push(self.eval(which, expr)?);
                }
                Ok(Value::Array(items))
            }
            ExprKind::Place(place) => Ok(self.get_place(place)),
            ExprKind::Unary { op, expr } => {
                let value = self.eval(which, expr)?;
                Ok(self.apply_unary(op, value, span)?)
            }
            ExprKind::Binary { op, lhs, rhs } => self.eval_binary(which, op, lhs, rhs, span),
            ExprKind::Call { callee, args } => self.eval_call(which, callee, &args, span),
            ExprKind::Index { target, index } => {
                let container = self.eval(which, target)?;
                let index = self.eval(which, index)?;
                Ok(self.read_index(&container, &index, span)?)
            }
            ExprKind::Slice { target, start, end } => {
                let container = self.eval(which, target)?;
                let start = match start {
                    Some(expr) => Some(self.eval(which, expr)?),
                    None => None,
                };
                let end = match end {
                    Some(expr) => Some(self.eval(which, expr)?),
                    None => None,
                };
                Ok(self.read_slice(&container, start.as_ref(), end.as_ref(), span)?)
            }
            ExprKind::Range { start, end } => {
                let start = expect_int(self.eval(which, start)?, span, "range start")?;
                let end = expect_int(self.eval(which, end)?, span, "range end")?;
                Ok(Value::Range { start, end })
            }
            ExprKind::Interp(parts) => self.eval_interp(which, &parts),
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => match self.eval(which, cond)? {
                Value::Bool(true) => self.eval(which, then_branch),
                Value::Bool(false) => match else_branch {
                    Some(expr) => self.eval(which, expr),
                    None => Ok(Value::Unit),
                },
                other => Err(type_error(
                    span,
                    format!("condition must be a bool, found {}", other.type_name()),
                )
                .into()),
            },
            ExprKind::Block { stmts, tail } => {
                for stmt in stmts {
                    self.exec_stmt(which, stmt)?;
                }
                match tail {
                    Some(expr) => self.eval(which, expr),
                    None => Ok(Value::Unit),
                }
            }
            ExprKind::StructLit { .. }
            | ExprKind::Field { .. }
            | ExprKind::Construct { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::Match { .. }
            | ExprKind::Try(_) => {
                Err(type_error(span, "struct, enum, and match are not evaluated yet").into())
            }
        }
    }

    fn eval_interp(&mut self, which: Which, parts: &[InterpPart]) -> Result<Value, Early> {
        let mut rendered = String::new();
        for part in parts {
            match part {
                InterpPart::Text(text) => rendered.push_str(text),
                InterpPart::Expr(expr) => {
                    let value = self.eval(which, *expr)?;
                    rendered.push_str(&value.to_string());
                }
            }
        }
        Ok(Value::Str(rendered))
    }

    fn eval_binary(
        &mut self,
        which: Which,
        op: BinaryOp,
        lhs: ExprId,
        rhs: ExprId,
        span: Span,
    ) -> Result<Value, Early> {
        if matches!(op, BinaryOp::And | BinaryOp::Or) {
            return self.eval_logic(which, op, lhs, rhs, span);
        }
        let left = self.eval(which, lhs)?;
        let right = self.eval(which, rhs)?;
        Ok(self.apply_binary(op, &left, &right, span)?)
    }

    fn eval_logic(
        &mut self,
        which: Which,
        op: BinaryOp,
        lhs: ExprId,
        rhs: ExprId,
        span: Span,
    ) -> Result<Value, Early> {
        let left = expect_bool(self.eval(which, lhs)?, span)?;
        let done = matches!((op, left), (BinaryOp::And, false) | (BinaryOp::Or, true));
        if done {
            return Ok(Value::Bool(left));
        }
        let right = expect_bool(self.eval(which, rhs)?, span)?;
        Ok(Value::Bool(right))
    }

    fn eval_call(
        &mut self,
        which: Which,
        callee: Callee,
        args: &[ExprId],
        span: Span,
    ) -> Result<Value, Early> {
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval(which, *arg)?);
        }
        match callee {
            Callee::Builtin => {
                let value = values.first().cloned().unwrap_or(Value::Unit);
                self.print_value(&value);
                Ok(Value::Unit)
            }
            Callee::Function(index) => self.call(index as usize, values, span),
        }
    }

    fn call(&mut self, index: usize, args: Vec<Value>, span: Span) -> Result<Value, Early> {
        if self.frames.len() >= MAX_CALL_DEPTH {
            return Err(RuntimeError {
                span,
                kind: RuntimeErrorKind::CallStackOverflow,
            }
            .into());
        }
        let local_count = self.functions[index].local_count as usize;
        let body = self.functions[index].body;
        let mut locals = vec![Value::Unit; local_count];
        for (slot, arg) in args.into_iter().enumerate() {
            if let Some(local) = locals.get_mut(slot) {
                *local = arg;
            }
        }
        self.frames.push(locals);
        let result = self.eval(Which::Func(index), body);
        self.frames.pop();
        match result {
            Ok(value) | Err(Early::Return(value)) => Ok(value),
            Err(Early::Break(break_span)) => {
                Err(outside_loop(break_span, "break outside of a loop").into())
            }
            Err(Early::Continue(continue_span)) => {
                Err(outside_loop(continue_span, "continue outside of a loop").into())
            }
            Err(Early::Error(error)) => Err(Early::Error(error)),
        }
    }

    fn apply_unary(&self, op: UnaryOp, value: Value, span: Span) -> Result<Value, RuntimeError> {
        match (op, value) {
            (UnaryOp::Neg, Value::Int(value)) => value
                .checked_neg()
                .map(Value::Int)
                .ok_or_else(|| overflow(span)),
            (UnaryOp::Neg, Value::Float(bits)) => {
                Ok(Value::Float((-f64::from_bits(bits)).to_bits()))
            }
            (UnaryOp::Not, Value::Bool(value)) => Ok(Value::Bool(!value)),
            (UnaryOp::Neg, other) => Err(type_error(
                span,
                format!(
                    "unary minus expects an int or a float, found {}",
                    other.type_name()
                ),
            )),
            (UnaryOp::Not, other) => Err(type_error(
                span,
                format!("`!` expects a bool, found {}", other.type_name()),
            )),
        }
    }

    fn apply_binary(
        &self,
        op: BinaryOp,
        left: &Value,
        right: &Value,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        if let Some(value) = self.apply_int(op, left, right, span)? {
            return Ok(value);
        }
        if let Some(value) = self.apply_float(op, left, right, span)? {
            return Ok(value);
        }
        match (op, left, right) {
            (BinaryOp::Add, Value::Str(left), Value::Str(right)) => {
                Ok(Value::Str(format!("{left}{right}")))
            }
            (BinaryOp::Eq, left, right) if same_type(left, right) => Ok(Value::Bool(left == right)),
            (BinaryOp::NotEq, left, right) if same_type(left, right) => {
                Ok(Value::Bool(left != right))
            }
            _ => Err(type_error(span, binary_detail(op, left, right))),
        }
    }

    /// Integer arithmetic and ordering. `Ok(None)` means this pair is not two ints.
    fn apply_int(
        &self,
        op: BinaryOp,
        left: &Value,
        right: &Value,
        span: Span,
    ) -> Result<Option<Value>, RuntimeError> {
        let (Value::Int(left), Value::Int(right)) = (left, right) else {
            return Ok(None);
        };
        let value = match op {
            BinaryOp::Add => left
                .checked_add(*right)
                .map(Value::Int)
                .ok_or_else(|| overflow(span))?,
            BinaryOp::Sub => left
                .checked_sub(*right)
                .map(Value::Int)
                .ok_or_else(|| overflow(span))?,
            BinaryOp::Mul => left
                .checked_mul(*right)
                .map(Value::Int)
                .ok_or_else(|| overflow(span))?,
            BinaryOp::Div => {
                if *right == 0 {
                    return Err(RuntimeError {
                        span,
                        kind: RuntimeErrorKind::DivisionByZero,
                    });
                }
                left.checked_div(*right)
                    .map(Value::Int)
                    .ok_or_else(|| overflow(span))?
            }
            BinaryOp::Rem => {
                if *right == 0 {
                    return Err(RuntimeError {
                        span,
                        kind: RuntimeErrorKind::RemainderByZero,
                    });
                }
                left.checked_rem(*right)
                    .map(Value::Int)
                    .ok_or_else(|| overflow(span))?
            }
            BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq => {
                Value::Bool(compare_int(op, *left, *right))
            }
            BinaryOp::Eq | BinaryOp::NotEq | BinaryOp::And | BinaryOp::Or => return Ok(None),
        };
        Ok(Some(value))
    }

    /// Float arithmetic and comparisons. An int paired with a float is promoted.
    /// `%` stays integer-only, so it never succeeds here.
    fn apply_float(
        &self,
        op: BinaryOp,
        left: &Value,
        right: &Value,
        span: Span,
    ) -> Result<Option<Value>, RuntimeError> {
        if !involves_float(left, right) {
            return Ok(None);
        }
        let (Some(left), Some(right)) = (as_float(left), as_float(right)) else {
            return Ok(None);
        };
        let value = match op {
            BinaryOp::Add => Value::Float((left + right).to_bits()),
            BinaryOp::Sub => Value::Float((left - right).to_bits()),
            BinaryOp::Mul => Value::Float((left * right).to_bits()),
            BinaryOp::Div => {
                if right == 0.0 {
                    return Err(RuntimeError {
                        span,
                        kind: RuntimeErrorKind::DivisionByZero,
                    });
                }
                Value::Float((left / right).to_bits())
            }
            BinaryOp::Lt
            | BinaryOp::LtEq
            | BinaryOp::Gt
            | BinaryOp::GtEq
            | BinaryOp::Eq
            | BinaryOp::NotEq => Value::Bool(compare_float(op, left, right)),
            BinaryOp::Rem | BinaryOp::And | BinaryOp::Or => return Ok(None),
        };
        Ok(Some(value))
    }

    fn read_index(
        &self,
        container: &Value,
        index: &Value,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let index = expect_index(index, span)?;
        match container {
            Value::Array(items) => {
                let slot = offset(index, items.len(), false, span)?;
                Ok(items[slot].clone())
            }
            Value::Str(text) => {
                let len = text.chars().count();
                let slot = offset(index, len, false, span)?;
                let ch = text.chars().nth(slot).ok_or_else(|| index_oob(span))?;
                Ok(Value::Str(ch.to_string()))
            }
            other => Err(type_error(
                span,
                format!("cannot index {}", other.type_name()),
            )),
        }
    }

    fn read_slice(
        &self,
        container: &Value,
        start: Option<&Value>,
        end: Option<&Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        match container {
            Value::Array(items) => {
                let (start, end) = slice_bounds(start, end, items.len(), span)?;
                Ok(Value::Array(items[start..end].to_vec()))
            }
            Value::Str(text) => {
                let chars: Vec<char> = text.chars().collect();
                let (start, end) = slice_bounds(start, end, chars.len(), span)?;
                Ok(Value::Str(chars[start..end].iter().collect()))
            }
            other => Err(type_error(
                span,
                format!("cannot slice {}", other.type_name()),
            )),
        }
    }

    fn assign_lvalue(
        &mut self,
        which: Which,
        target: &LValue,
        value: Value,
        span: Span,
    ) -> Result<(), Early> {
        match target {
            LValue::Place(place) => {
                self.set_place(*place, value);
                Ok(())
            }
            LValue::Index { .. } => {
                let (place, path) = self.flatten_lvalue(which, target)?;
                let mut root = self.get_place(place);
                self.write_path(&mut root, &path, value, span)?;
                self.set_place(place, root);
                Ok(())
            }
            LValue::Field { .. } => {
                Err(type_error(span, "field assignment is not evaluated yet").into())
            }
        }
    }

    /// Evaluates indexes from the outside in and returns the root place.
    fn flatten_lvalue(
        &mut self,
        which: Which,
        target: &LValue,
    ) -> Result<(Place, Vec<Value>), Early> {
        match target {
            LValue::Place(place) => Ok((*place, Vec::new())),
            LValue::Index { target, index } => {
                let (place, mut path) = self.flatten_lvalue(which, target)?;
                path.push(self.eval(which, *index)?);
                Ok((place, path))
            }
            LValue::Field { .. } => {
                Err(type_error(Span::new(0, 0), "field assignment is not evaluated yet").into())
            }
        }
    }

    fn write_path(
        &self,
        container: &mut Value,
        indexes: &[Value],
        value: Value,
        span: Span,
    ) -> Result<(), RuntimeError> {
        let Some((index, rest)) = indexes.split_first() else {
            return Ok(());
        };
        let index = expect_index(index, span)?;
        let items = match container {
            Value::Array(items) => items,
            other => {
                return Err(type_error(
                    span,
                    format!("cannot assign to an index of {}", other.type_name()),
                ));
            }
        };
        let slot = offset(index, items.len(), false, span)?;
        if rest.is_empty() {
            items[slot] = value;
            Ok(())
        } else {
            self.write_path(&mut items[slot], rest, value, span)
        }
    }

    fn print_value(&mut self, value: &Value) {
        let text = format!("{value}\n");
        match self.output {
            Output::Capture(buffer) => buffer.extend_from_slice(text.as_bytes()),
            Output::Inherit => {
                print!("{text}");
                let _ = std::io::Write::flush(&mut std::io::stdout());
            }
        }
    }

    fn get_place(&self, place: Place) -> Value {
        match place {
            Place::Global(slot) => self.globals[slot as usize].clone(),
            Place::Local(slot) => self.frames.last().expect("local slot")[slot as usize].clone(),
        }
    }

    fn set_place(&mut self, place: Place, value: Value) {
        match place {
            Place::Global(slot) => self.globals[slot as usize] = value,
            Place::Local(slot) => {
                self.frames.last_mut().expect("local slot")[slot as usize] = value;
            }
        }
    }

    fn expr(&self, which: Which, id: ExprId) -> (ExprKind, Span) {
        let expr = match which {
            Which::Top => self.top.expr(id),
            Which::Func(index) => self.functions[index].hir.expr(id),
        };
        (expr.kind.clone(), expr.span)
    }

    fn stmt(&self, which: Which, id: StmtId) -> (StmtKind, Span) {
        let stmt = match which {
            Which::Top => self.top.stmt(id),
            Which::Func(index) => self.functions[index].hir.stmt(id),
        };
        (stmt.kind.clone(), stmt.span)
    }
}

fn same_type(left: &Value, right: &Value) -> bool {
    std::mem::discriminant(left) == std::mem::discriminant(right)
}

fn involves_float(left: &Value, right: &Value) -> bool {
    matches!(left, Value::Float(_)) || matches!(right, Value::Float(_))
}

fn as_float(value: &Value) -> Option<f64> {
    match value {
        Value::Float(bits) => Some(f64::from_bits(*bits)),
        Value::Int(value) => Some(*value as f64),
        _ => None,
    }
}

fn compare_int(op: BinaryOp, left: i64, right: i64) -> bool {
    match op {
        BinaryOp::Lt => left < right,
        BinaryOp::LtEq => left <= right,
        BinaryOp::Gt => left > right,
        BinaryOp::GtEq => left >= right,
        _ => false,
    }
}

fn compare_float(op: BinaryOp, left: f64, right: f64) -> bool {
    match op {
        BinaryOp::Lt => left < right,
        BinaryOp::LtEq => left <= right,
        BinaryOp::Gt => left > right,
        BinaryOp::GtEq => left >= right,
        BinaryOp::Eq => left == right,
        BinaryOp::NotEq => left != right,
        _ => false,
    }
}

fn expect_bool(value: Value, span: Span) -> Result<bool, RuntimeError> {
    match value {
        Value::Bool(value) => Ok(value),
        other => Err(type_error(
            span,
            format!("condition must be a bool, found {}", other.type_name()),
        )),
    }
}

fn expect_int(value: Value, span: Span, role: &str) -> Result<i64, RuntimeError> {
    match value {
        Value::Int(value) => Ok(value),
        other => Err(type_error(
            span,
            format!("{role} must be an int, found {}", other.type_name()),
        )),
    }
}

fn expect_index(value: &Value, span: Span) -> Result<i64, RuntimeError> {
    match value {
        Value::Int(value) => Ok(*value),
        other => Err(type_error(
            span,
            format!("index must be an int, found {}", other.type_name()),
        )),
    }
}

/// `at_end` allows the index to equal `len`, which is a valid slice boundary.
fn offset(index: i64, len: usize, at_end: bool, span: Span) -> Result<usize, RuntimeError> {
    if index < 0 {
        return Err(index_oob(span));
    }
    let Some(slot) = usize::try_from(index).ok() else {
        return Err(index_oob(span));
    };
    let in_range = if at_end { slot <= len } else { slot < len };
    if in_range {
        Ok(slot)
    } else {
        Err(index_oob(span))
    }
}

fn slice_bounds(
    start: Option<&Value>,
    end: Option<&Value>,
    len: usize,
    span: Span,
) -> Result<(usize, usize), RuntimeError> {
    let start = match start {
        Some(value) => offset(expect_index(value, span)?, len, true, span)?,
        None => 0,
    };
    let end = match end {
        Some(value) => offset(expect_index(value, span)?, len, true, span)?,
        None => len,
    };
    if start > end {
        return Err(index_oob(span));
    }
    Ok((start, end))
}

fn type_error(span: Span, detail: impl Into<String>) -> RuntimeError {
    RuntimeError {
        span,
        kind: RuntimeErrorKind::TypeError(format!("type error: {}", detail.into())),
    }
}

fn overflow(span: Span) -> RuntimeError {
    RuntimeError {
        span,
        kind: RuntimeErrorKind::Overflow,
    }
}

fn index_oob(span: Span) -> RuntimeError {
    RuntimeError {
        span,
        kind: RuntimeErrorKind::IndexOutOfBounds,
    }
}

fn outside_loop(span: Span, message: &str) -> RuntimeError {
    RuntimeError {
        span,
        kind: RuntimeErrorKind::TypeError(message.to_string()),
    }
}

fn binary_detail(op: BinaryOp, left: &Value, right: &Value) -> String {
    let action = match op {
        BinaryOp::Add => "add",
        BinaryOp::Sub => "subtract",
        BinaryOp::Mul => "multiply",
        BinaryOp::Div => "divide",
        BinaryOp::Rem => "take the remainder of",
        BinaryOp::Eq | BinaryOp::NotEq => "compare",
        BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq => "order",
        BinaryOp::And | BinaryOp::Or => "combine",
    };
    format!(
        "cannot {action} {} and {}",
        left.type_name(),
        right.type_name()
    )
}

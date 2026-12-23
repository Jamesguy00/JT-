//! Tree walk over a resolved chunk.
//!
//! `return` leaves the current function immediately. `break` and `continue`
//! leave the innermost `while` or `for` and propagate through blocks and
//! `if` expressions. A function that sees either one reports a runtime error.

use jtminus_resolve::{
    Adt, Builtin, Callee, EnumDef, ExprId, ExprKind, FulfillDef, Hir, InterpPart, LValue, MatchArm,
    Pattern, Place, ResolvedChunk, ResolvedFunction, StmtId, StmtKind, StructDef,
};
use jtminus_syntax::{BinaryOp, Span, UnaryOp};

use std::path::{Path, PathBuf};

use crate::{cursor_step, witness, ExecEnv, RuntimeError, RuntimeErrorKind, Value};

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
            closures: &mut session.closures,
            structs: &chunk.structs,
            enums: &chunk.enums,
            fulfills: &chunk.fulfills,
            top: &chunk.top,
            globals: &mut session.globals,
            output: &mut session.output,
            base: &session.base_dir,
            args: &session.args,
            rng: &mut session.rng,
            frames: Vec::new(),
        };
        match vm.run(&chunk.body, chunk.tail) {
            Ok(value) | Err(Early::Return(value)) => Ok(value),
            Err(Early::Break(span)) => Err(outside_loop(span, "leave outside of a loop")),
            Err(Early::Continue(span)) => Err(outside_loop(span, "skip outside of a loop")),
            Err(Early::Error(error)) => Err(error),
        }
    }
}

impl TreeWalk {
    /// Call a function that is already installed in `env`. `index` is its slot.
    pub fn call_function(
        &mut self,
        index: usize,
        env: &mut ExecEnv,
        structs: &[StructDef],
        enums: &[EnumDef],
    ) -> Result<Value, RuntimeError> {
        let top = Hir {
            exprs: Vec::new(),
            stmts: Vec::new(),
            symbols: Vec::new(),
        };
        let span = env.functions[index].span;
        let fulfills: &[FulfillDef] = &[];
        let mut vm = Vm {
            functions: &env.functions,
            closures: &mut env.closures,
            structs,
            enums,
            fulfills,
            top: &top,
            globals: &mut env.globals,
            output: &mut env.output,
            base: &env.base_dir,
            args: &env.args,
            rng: &mut env.rng,
            frames: Vec::new(),
        };
        match vm.call(index, Vec::new(), span) {
            Ok(value) | Err(Early::Return(value)) => Ok(value),
            Err(Early::Break(span)) => Err(outside_loop(span, "leave outside of a loop")),
            Err(Early::Continue(span)) => Err(outside_loop(span, "skip outside of a loop")),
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
    Method { struct_index: usize, method: usize },
    Closure(usize),
}

enum Step {
    Index(i64),
    Field(u32),
}

struct Vm<'a> {
    functions: &'a [ResolvedFunction],
    closures: &'a mut Vec<crate::ClosureData>,
    structs: &'a [StructDef],
    enums: &'a [EnumDef],
    fulfills: &'a [FulfillDef],
    top: &'a Hir,
    globals: &'a mut Vec<Value>,
    output: &'a mut Output,
    base: &'a Path,
    args: &'a [String],
    rng: &'a mut u64,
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
            StmtKind::Fail { value } => {
                let value = self.eval(which, value)?;
                return Err(Early::Return(Value::Enum {
                    name: "Result".to_string(),
                    variant: "Err".to_string(),
                    fields: (vec![value]).into(),
                }));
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
                    self.set_place(place, Value::Str((ch.to_string()).into()));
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
            Value::Map(pairs) => {
                for (key, _) in pairs {
                    self.set_place(place, key);
                    if self.loop_body(which, body)? {
                        break;
                    }
                }
            }
            Value::Set(items) => {
                for item in items {
                    self.set_place(place, item);
                    if self.loop_body(which, body)? {
                        break;
                    }
                }
            }
            value @ Value::Struct { .. } => {
                let name = match &value {
                    Value::Struct { name, .. } => name.clone(),
                    _ => unreachable!(),
                };
                let Some(func) = witness(self.fulfills, &name, "next") else {
                    return Err(type_error(span, format!("cannot iterate over {name}")).into());
                };
                let mut cursor = value;
                loop {
                    let step = self.call(func as usize, vec![cursor], span)?;
                    match cursor_step(step) {
                        Ok(Some((item, next))) => {
                            self.set_place(place, item);
                            if self.loop_body(which, body)? {
                                break;
                            }
                            cursor = next;
                        }
                        Ok(None) => break,
                        Err(detail) => return Err(type_error(span, detail).into()),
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
            ExprKind::Str(value) => Ok(Value::Str((value).into())),
            ExprKind::Array(exprs) => {
                let mut items = Vec::with_capacity(exprs.len());
                for expr in exprs {
                    items.push(self.eval(which, expr)?);
                }
                Ok(Value::Array((items).into()))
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
            ExprKind::StructLit { index, fields } => self.struct_lit(which, index, &fields),
            ExprKind::Field { target, index } => self.read_field(which, target, index, span),
            ExprKind::Construct { adt, variant, args } => {
                self.construct(which, adt, variant, &args)
            }
            ExprKind::MethodCall {
                receiver,
                struct_index,
                method,
                args,
            } => self.method_call(which, receiver, struct_index, method, &args, span),
            ExprKind::Match { scrutinee, arms } => self.match_expr(which, scrutinee, &arms, span),
            ExprKind::Try(inner) => self.try_value(which, inner, span),
            ExprKind::Function(index) => Ok(Value::Function(index)),
            ExprKind::MethodValue {
                receiver,
                struct_index,
                method,
            } => {
                let receiver = self.eval(which, receiver)?;
                Ok(Value::BoundMethod {
                    struct_index,
                    method,
                    receiver: Box::new(receiver),
                })
            }
            ExprKind::MapLit(pairs) => {
                let mut built = Vec::with_capacity(pairs.len());
                for (key, value) in pairs {
                    built.push((self.eval(which, key)?, self.eval(which, value)?));
                }
                Ok(Value::Map((merge_pairs(built)).into()))
            }
            ExprKind::Pair(left, right) => {
                let left = self.eval(which, left)?;
                let right = self.eval(which, right)?;
                Ok(Value::Pair(Box::new(left), Box::new(right)))
            }
            ExprKind::SetLit(items) => {
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    values.push(self.eval(which, item)?);
                }
                Ok(crate::stdlib::build_set(values))
            }
            ExprKind::PairField { target, second } => {
                let value = self.eval(which, target)?;
                match value {
                    Value::Pair(left, right) => Ok(if second { *right } else { *left }),
                    other => Err(type_error(
                        span,
                        format!("cannot read a field of {}", other.type_name()),
                    )
                    .into()),
                }
            }
            ExprKind::PromiseCall {
                receiver,
                method,
                args,
            } => {
                let receiver = self.eval(which, receiver)?;
                let mut values = Vec::with_capacity(args.len());
                for arg in args {
                    values.push(self.eval(which, arg)?);
                }
                self.promise_call(receiver, &method, values, span)
            }
            ExprKind::Closure {
                body,
                captures,
                local_count,
                ..
            } => self.make_closure(which, body, &captures, local_count),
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
        Ok(Value::Str((rendered).into()))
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
            Callee::Builtin(which) => self.builtin(which, values, span),
            Callee::Function(index) => self.call(index as usize, values, span),
            Callee::Value(callee) => {
                let callee = self.eval(which, callee)?;
                match callee {
                    Value::Closure(index) => self.call_closure(index as usize, values, span),
                    Value::Function(index) => self.call(index as usize, values, span),
                    Value::BoundMethod {
                        struct_index,
                        method,
                        receiver,
                    } => self.call_bound(struct_index, method, *receiver, values, span),
                    other => {
                        Err(type_error(span, format!("cannot call {}", other.type_name())).into())
                    }
                }
            }
        }
    }

    fn promise_call(
        &mut self,
        receiver: Value,
        method: &str,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, Early> {
        let name = match &receiver {
            Value::Struct { name, .. } => name.clone(),
            other => {
                return Err(type_error(
                    span,
                    format!("cannot call `{method}` on {}", other.type_name()),
                )
                .into());
            }
        };
        let Some(func) = witness(self.fulfills, &name, method) else {
            return Err(type_error(span, format!("unknown method `{method}` on {name}")).into());
        };
        let mut all = vec![receiver];
        all.extend(args);
        self.call(func as usize, all, span)
    }

    fn call(&mut self, index: usize, args: Vec<Value>, span: Span) -> Result<Value, Early> {
        if self.frames.len() >= MAX_CALL_DEPTH {
            return Err(RuntimeError {
                span,
                kind: RuntimeErrorKind::CallStackOverflow,
            }
            .into());
        }
        if std::env::var_os("JTMINUS_TRACE").is_some() {
            eprintln!("trace {}", self.functions[index].name);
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
                Err(outside_loop(break_span, "leave outside of a loop").into())
            }
            Err(Early::Continue(continue_span)) => {
                Err(outside_loop(continue_span, "skip outside of a loop").into())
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
                Ok(Value::Str(format!("{left}{right}").into()))
            }
            (BinaryOp::Lt, Value::Str(left), Value::Str(right)) => Ok(Value::Bool(left < right)),
            (BinaryOp::LtEq, Value::Str(left), Value::Str(right)) => Ok(Value::Bool(left <= right)),
            (BinaryOp::Gt, Value::Str(left), Value::Str(right)) => Ok(Value::Bool(left > right)),
            (BinaryOp::GtEq, Value::Str(left), Value::Str(right)) => Ok(Value::Bool(left >= right)),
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
                Ok(Value::Str((ch.to_string()).into()))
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
                Ok(Value::Array((items[start..end].to_vec()).into()))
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
            LValue::Index { .. } | LValue::Field { .. } => {
                let (place, path) = self.flatten_lvalue(which, target, span)?;
                let mut root = self.get_place(place);
                self.write_path(&mut root, &path, value, span)?;
                self.set_place(place, root);
                Ok(())
            }
        }
    }

    /// Evaluates indexes from the outside in and returns the root place.
    fn flatten_lvalue(
        &mut self,
        which: Which,
        target: &LValue,
        span: Span,
    ) -> Result<(Place, Vec<Step>), Early> {
        match target {
            LValue::Place(place) => Ok((*place, Vec::new())),
            LValue::Index { target, index } => {
                let (place, mut path) = self.flatten_lvalue(which, target, span)?;
                let index = expect_index(&self.eval(which, *index)?, span)?;
                path.push(Step::Index(index));
                Ok((place, path))
            }
            LValue::Field { target, index } => {
                let (place, mut path) = self.flatten_lvalue(which, target, span)?;
                path.push(Step::Field(*index));
                Ok((place, path))
            }
        }
    }

    fn write_path(
        &self,
        container: &mut Value,
        steps: &[Step],
        value: Value,
        span: Span,
    ) -> Result<(), RuntimeError> {
        let Some((step, rest)) = steps.split_first() else {
            return Ok(());
        };
        match step {
            Step::Index(index) => {
                let items = match container {
                    Value::Array(items) => items,
                    other => {
                        return Err(type_error(
                            span,
                            format!("cannot assign to an index of {}", other.type_name()),
                        ));
                    }
                };
                let slot = offset(*index, items.len(), false, span)?;
                if rest.is_empty() {
                    items.make_mut()[slot] = value;
                    Ok(())
                } else {
                    self.write_path(&mut items.make_mut()[slot], rest, value, span)
                }
            }
            Step::Field(index) => {
                let fields = match container {
                    Value::Struct { fields, .. } => fields,
                    other => {
                        return Err(type_error(
                            span,
                            format!("cannot assign to a field of {}", other.type_name()),
                        ));
                    }
                };
                let Some(field) = fields.make_mut().get_mut(*index as usize) else {
                    return Err(type_error(span, "unknown field"));
                };
                if rest.is_empty() {
                    field.1 = value;
                    Ok(())
                } else {
                    self.write_path(&mut field.1, rest, value, span)
                }
            }
        }
    }

    fn builtin(&mut self, which: Builtin, values: Vec<Value>, span: Span) -> Result<Value, Early> {
        match which {
            Builtin::Print => {
                let value = values.first().cloned().unwrap_or(Value::Unit);
                self.print_value(&value);
                Ok(Value::Unit)
            }
            Builtin::Len => {
                let Some(value) = values.first() else {
                    return Err(type_error(span, "len needs a value").into());
                };
                let len = match value {
                    Value::Array(items) => items.len() as i64,
                    Value::Str(text) => text.chars().count() as i64,
                    Value::Set(items) => items.len() as i64,
                    Value::Bytes(bytes) => bytes.len() as i64,
                    other => {
                        return Err(type_error(
                            span,
                            format!("cannot take the length of {}", other.type_name()),
                        )
                        .into());
                    }
                };
                Ok(Value::Int(len))
            }
            Builtin::Abs => self.abs_value(values.first(), span),
            Builtin::Floor
            | Builtin::Ceil
            | Builtin::Round
            | Builtin::Sqrt
            | Builtin::Pow
            | Builtin::Sin
            | Builtin::Cos
            | Builtin::Log
            | Builtin::Exp
            | Builtin::Pi
            | Builtin::E => crate::float_math(which, &values, span).map_err(Early::from),
            Builtin::Min => self.extreme(values, span, true),
            Builtin::Max => self.extreme(values, span, false),
            Builtin::Push => match (values.first(), values.get(1)) {
                (Some(Value::Array(items)), Some(elem)) => {
                    let mut next = items.clone();
                    next.push(elem.clone());
                    Ok(Value::Array(next))
                }
                (Some(other), _) => {
                    Err(type_error(span, format!("cannot push onto {}", other.type_name())).into())
                }
                _ => Err(type_error(span, "push needs an array and a value").into()),
            },
            Builtin::Str => {
                let value = values.first().cloned().unwrap_or(Value::Unit);
                Ok(Value::Str((value.to_string()).into()))
            }
            Builtin::Int => self.to_int(values.first(), span),
            Builtin::Assert => match values.first() {
                Some(Value::Bool(true)) => Ok(Value::Unit),
                Some(Value::Bool(false)) => Err(RuntimeError {
                    span,
                    kind: RuntimeErrorKind::AssertionFailed,
                }
                .into()),
                Some(other) => {
                    Err(type_error(span, format!("cannot assert {}", other.type_name())).into())
                }
                None => Err(type_error(span, "assert needs a condition").into()),
            },
            Builtin::Read => self.read_file(values.first(), span, false),
            Builtin::Lines => self.read_file(values.first(), span, true),
            Builtin::Write => self.write_file(values.first(), values.get(1), span),
            Builtin::Split => self.split_text(values.first(), values.get(1), span),
            Builtin::Join => self.join_text(values.first(), values.get(1), span),
            Builtin::Contains => self.contains_text(values.first(), values.get(1), span),
            Builtin::Trim => self.trim_text(values.first(), span),
            Builtin::MapNew => Ok(Value::Map((Vec::new()).into())),
            Builtin::Insert => self.insert_map(values.first(), values.get(1), values.get(2), span),
            Builtin::Get => self.get_map(values.first(), values.get(1), span),
            Builtin::Keys => self.keys_map(values.first(), span),
            Builtin::SortBy => self.sort_by(values, span),
            which if crate::stdlib::handles(which) => {
                let mut host = crate::stdlib::Host {
                    base: self.base,
                    args: self.args,
                    rng: self.rng,
                };
                crate::stdlib::call(which, values, &mut host, span).map_err(Into::into)
            }
            other => Err(type_error(span, format!("unhandled builtin {other:?}")).into()),
        }
    }

    fn sort_by(&mut self, values: Vec<Value>, span: Span) -> Result<Value, Early> {
        let Some(Value::Array(mut items)) = values.first().cloned() else {
            return Err(type_error(span, "sort_by needs a list").into());
        };
        let Some(compare) = values.get(1).cloned() else {
            return Err(type_error(span, "sort_by needs a task").into());
        };
        for i in 1..items.len() {
            let mut j = i;
            while j > 0 {
                let order = self.call_value(
                    compare.clone(),
                    vec![items[j].clone(), items[j - 1].clone()],
                    span,
                )?;
                match order {
                    Value::Int(order) if order < 0 => {
                        items.make_mut().swap(j, j - 1);
                        j -= 1;
                    }
                    Value::Int(_) => break,
                    other => {
                        return Err(type_error(
                            span,
                            format!("sort_by needs a whole result, found {}", other.type_name()),
                        )
                        .into());
                    }
                }
            }
        }
        Ok(Value::Array(items))
    }

    fn call_value(&mut self, callee: Value, args: Vec<Value>, span: Span) -> Result<Value, Early> {
        match callee {
            Value::Closure(index) => self.call_closure(index as usize, args, span),
            Value::Function(index) => self.call(index as usize, args, span),
            Value::BoundMethod {
                struct_index,
                method,
                receiver,
            } => self.call_bound(struct_index, method, *receiver, args, span),
            other => Err(type_error(span, format!("cannot call {}", other.type_name())).into()),
        }
    }

    fn split_text(
        &self,
        text: Option<&Value>,
        sep: Option<&Value>,
        span: Span,
    ) -> Result<Value, Early> {
        let (Some(Value::Str(text)), Some(Value::Str(sep))) = (text, sep) else {
            return Err(type_error(span, "split needs two strings").into());
        };
        let parts: Vec<Value> = if sep.is_empty() {
            text.chars()
                .map(|ch| Value::Str((ch.to_string()).into()))
                .collect()
        } else {
            text.split(&**sep)
                .map(|part| Value::Str(part.to_string().into()))
                .collect()
        };
        Ok(Value::Array(parts.into()))
    }

    fn join_text(
        &self,
        parts: Option<&Value>,
        sep: Option<&Value>,
        span: Span,
    ) -> Result<Value, Early> {
        let (Some(Value::Array(parts)), Some(Value::Str(sep))) = (parts, sep) else {
            return Err(type_error(span, "join needs an array of strings and a separator").into());
        };
        let mut text = String::new();
        for (index, part) in parts.iter().enumerate() {
            let Value::Str(part) = part else {
                return Err(type_error(span, "join needs an array of strings").into());
            };
            if index > 0 {
                text.push_str(sep);
            }
            text.push_str(part);
        }
        Ok(Value::Str((text).into()))
    }

    fn contains_text(
        &self,
        text: Option<&Value>,
        part: Option<&Value>,
        span: Span,
    ) -> Result<Value, Early> {
        let (Some(Value::Str(text)), Some(Value::Str(part))) = (text, part) else {
            return Err(type_error(span, "contains needs two strings").into());
        };
        Ok(Value::Bool(text.contains(&**part)))
    }

    fn trim_text(&self, text: Option<&Value>, span: Span) -> Result<Value, Early> {
        let Some(Value::Str(text)) = text else {
            return Err(type_error(span, "trim needs a string").into());
        };
        Ok(Value::Str((text.trim().to_string()).into()))
    }

    fn insert_map(
        &self,
        map: Option<&Value>,
        key: Option<&Value>,
        value: Option<&Value>,
        span: Span,
    ) -> Result<Value, Early> {
        let (Some(Value::Map(pairs)), Some(key), Some(value)) = (map, key, value) else {
            return Err(type_error(span, "insert needs a map, a key, and a value").into());
        };
        let mut pairs = pairs.clone();
        if let Some((_, slot)) = pairs.make_mut().iter_mut().find(|(found, _)| found == key) {
            *slot = value.clone();
        } else {
            pairs.push((key.clone(), value.clone()));
        }
        Ok(Value::Map(pairs))
    }

    fn get_map(
        &self,
        map: Option<&Value>,
        key: Option<&Value>,
        span: Span,
    ) -> Result<Value, Early> {
        let (Some(Value::Map(pairs)), Some(key)) = (map, key) else {
            return Err(type_error(span, "get needs a map and a key").into());
        };
        match pairs.iter().find(|(found, _)| found == key) {
            Some((_, value)) => Ok(Value::Enum {
                name: "Option".to_string(),
                variant: "Some".to_string(),
                fields: (vec![value.clone()]).into(),
            }),
            None => Ok(Value::Enum {
                name: "Option".to_string(),
                variant: "None".to_string(),
                fields: (Vec::new()).into(),
            }),
        }
    }

    fn keys_map(&self, map: Option<&Value>, span: Span) -> Result<Value, Early> {
        let Some(Value::Map(pairs)) = map else {
            return Err(type_error(span, "keys needs a map").into());
        };
        Ok(Value::Array(
            pairs.iter().map(|(key, _)| key.clone()).collect(),
        ))
    }

    fn read_file(&self, path: Option<&Value>, span: Span, as_lines: bool) -> Result<Value, Early> {
        let Value::Str(path) = path.unwrap_or(&Value::Unit) else {
            return Err(type_error(span, "read and lines need a string path").into());
        };
        let path = resolve_path(self.base, path);
        match std::fs::read_to_string(&path) {
            Ok(text) if as_lines => {
                if text.is_empty() {
                    return Ok(ok_result(Value::Array((Vec::new()).into())));
                }
                let mut rows: Vec<Value> = text
                    .split('\n')
                    .map(|line| Value::Str((line.to_string()).into()))
                    .collect();
                if text.ends_with('\n') {
                    rows.pop();
                }
                Ok(ok_result(Value::Array((rows).into())))
            }
            Ok(text) => Ok(ok_result(Value::Str((text).into()))),
            Err(error) => Ok(err_result(Value::Str((error.to_string()).into()))),
        }
    }

    fn write_file(
        &self,
        path: Option<&Value>,
        text: Option<&Value>,
        span: Span,
    ) -> Result<Value, Early> {
        let (Some(Value::Str(path)), Some(Value::Str(text))) = (path, text) else {
            return Err(type_error(span, "write needs a path and a string").into());
        };
        let path = resolve_path(self.base, path);
        match std::fs::write(path, text) {
            Ok(()) => Ok(ok_result(Value::Unit)),
            Err(error) => Ok(err_result(Value::Str((error.to_string()).into()))),
        }
    }

    fn abs_value(&self, value: Option<&Value>, span: Span) -> Result<Value, Early> {
        match value {
            Some(Value::Int(number)) => number
                .checked_abs()
                .map(Value::Int)
                .ok_or_else(|| overflow(span).into()),
            Some(Value::Float(bits)) => Ok(Value::Float(f64::from_bits(*bits).abs().to_bits())),
            Some(other) => Err(type_error(
                span,
                format!("cannot take the absolute value of {}", other.type_name()),
            )
            .into()),
            None => Err(type_error(span, "abs needs a number").into()),
        }
    }

    fn extreme(&self, values: Vec<Value>, span: Span, want_min: bool) -> Result<Value, Early> {
        let (Some(left), Some(right)) = (values.first(), values.get(1)) else {
            return Err(type_error(span, "min and max need two numbers").into());
        };
        if involves_float(left, right) {
            let (Some(left_n), Some(right_n)) = (as_float(left), as_float(right)) else {
                return Err(type_error(span, "min and max need two numbers").into());
            };
            let pick_left = if want_min {
                left_n <= right_n
            } else {
                left_n >= right_n
            };
            let chosen = if pick_left { left_n } else { right_n };
            return Ok(Value::Float(chosen.to_bits()));
        }
        match (left, right) {
            (Value::Int(left_n), Value::Int(right_n)) => {
                let chosen = if want_min {
                    (*left_n).min(*right_n)
                } else {
                    (*left_n).max(*right_n)
                };
                Ok(Value::Int(chosen))
            }
            _ => Err(type_error(span, "min and max need two numbers").into()),
        }
    }

    fn to_int(&self, value: Option<&Value>, span: Span) -> Result<Value, Early> {
        match value {
            Some(Value::Int(number)) => Ok(Value::Int(*number)),
            Some(Value::Float(bits)) => float_to_int(f64::from_bits(*bits), span).map(Value::Int),
            Some(Value::Str(text)) => text.parse::<i64>().map(Value::Int).map_err(|_| {
                RuntimeError {
                    span,
                    kind: RuntimeErrorKind::InvalidInteger,
                }
                .into()
            }),
            Some(other) => Err(type_error(
                span,
                format!("cannot convert {} to whole", other.type_name()),
            )
            .into()),
            None => Err(type_error(span, "int needs a value").into()),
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

    fn active_hir(&self, which: Which) -> &Hir {
        match which {
            Which::Top => self.top,
            Which::Func(index) => &self.functions[index].hir,
            Which::Method {
                struct_index,
                method,
            } => &self.structs[struct_index].methods[method].hir,
            Which::Closure(index) => &self.closures[index].hir,
        }
    }

    fn make_closure(
        &mut self,
        which: Which,
        body: ExprId,
        captures: &[Place],
        local_count: u32,
    ) -> Result<Value, Early> {
        let mut values = Vec::with_capacity(captures.len());
        for place in captures {
            values.push(self.get_place(*place));
        }
        let hir = self.active_hir(which).clone();
        let index = self.closures.len() as u32;
        self.closures.push(crate::ClosureData {
            hir,
            body,
            local_count,
            captures: values,
        });
        Ok(Value::Closure(index))
    }

    fn call_closure(&mut self, index: usize, args: Vec<Value>, span: Span) -> Result<Value, Early> {
        if self.frames.len() >= MAX_CALL_DEPTH {
            return Err(RuntimeError {
                span,
                kind: RuntimeErrorKind::CallStackOverflow,
            }
            .into());
        }
        let local_count = self.closures[index].local_count as usize;
        let body = self.closures[index].body;
        let captures = self.closures[index].captures.clone();
        let mut locals = vec![Value::Unit; local_count];
        for (slot, value) in captures.into_iter().enumerate() {
            if let Some(local) = locals.get_mut(slot) {
                *local = value;
            }
        }
        let first_arg = self.closures[index].captures.len();
        for (slot, arg) in (first_arg..).zip(args) {
            if let Some(local) = locals.get_mut(slot) {
                *local = arg;
            }
        }
        self.frames.push(locals);
        let result = self.eval(Which::Closure(index), body);
        self.frames.pop();
        match result {
            Ok(value) | Err(Early::Return(value)) => Ok(value),
            Err(Early::Break(break_span)) => {
                Err(outside_loop(break_span, "leave outside of a loop").into())
            }
            Err(Early::Continue(continue_span)) => {
                Err(outside_loop(continue_span, "skip outside of a loop").into())
            }
            Err(Early::Error(error)) => Err(Early::Error(error)),
        }
    }

    fn expr(&self, which: Which, id: ExprId) -> (ExprKind, Span) {
        let expr = self.active_hir(which).expr(id);
        (expr.kind.clone(), expr.span)
    }

    fn stmt(&self, which: Which, id: StmtId) -> (StmtKind, Span) {
        let stmt = self.active_hir(which).stmt(id);
        (stmt.kind.clone(), stmt.span)
    }

    fn struct_lit(&mut self, which: Which, index: u32, fields: &[ExprId]) -> Result<Value, Early> {
        let name = self.structs[index as usize].name.clone();
        let field_names: Vec<String> = self.structs[index as usize]
            .fields
            .iter()
            .map(|field| field.name.clone())
            .collect();
        let mut values = Vec::with_capacity(fields.len());
        for (expr, field) in fields.iter().zip(field_names) {
            values.push((field, self.eval(which, *expr)?));
        }
        Ok(Value::Struct {
            name,
            fields: (values).into(),
        })
    }

    fn read_field(
        &mut self,
        which: Which,
        target: ExprId,
        index: u32,
        span: Span,
    ) -> Result<Value, Early> {
        match self.eval(which, target)? {
            Value::Struct { fields, .. } => fields
                .get(index as usize)
                .map(|(_, value)| value.clone())
                .ok_or_else(|| type_error(span, "unknown field").into()),
            other => Err(type_error(
                span,
                format!("cannot read a field of {}", other.type_name()),
            )
            .into()),
        }
    }

    fn construct(
        &mut self,
        which: Which,
        adt: Adt,
        variant: u32,
        args: &[ExprId],
    ) -> Result<Value, Early> {
        let mut fields = Vec::with_capacity(args.len());
        for arg in args {
            fields.push(self.eval(which, *arg)?);
        }
        let (name, variant) = self.variant_name(adt, variant);
        Ok(Value::Enum {
            name,
            variant,
            fields: (fields).into(),
        })
    }

    fn variant_name(&self, adt: Adt, variant: u32) -> (String, String) {
        match adt {
            Adt::Option => (
                "Option".to_string(),
                if variant == 0 { "Some" } else { "None" }.to_string(),
            ),
            Adt::Result => (
                "Result".to_string(),
                if variant == 0 { "Ok" } else { "Err" }.to_string(),
            ),
            Adt::Enum(index) => {
                let def = &self.enums[index as usize];
                let name = def
                    .variants
                    .get(variant as usize)
                    .map(|variant| variant.name.clone())
                    .unwrap_or_else(|| variant.to_string());
                (def.name.clone(), name)
            }
            Adt::Struct(index) => (self.structs[index as usize].name.clone(), String::new()),
        }
    }

    fn call_bound(
        &mut self,
        struct_index: u32,
        method: u32,
        receiver: Value,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, Early> {
        if self.frames.len() >= MAX_CALL_DEPTH {
            return Err(RuntimeError {
                span,
                kind: RuntimeErrorKind::CallStackOverflow,
            }
            .into());
        }
        let def = &self.structs[struct_index as usize].methods[method as usize];
        let local_count = def.local_count as usize;
        let body = def.body;
        let has_self = def.has_self;
        let mut locals = vec![Value::Unit; local_count];
        let mut slot = 0;
        if has_self {
            if let Some(local) = locals.get_mut(slot) {
                *local = receiver;
            }
            slot += 1;
        }
        for arg in args {
            if let Some(local) = locals.get_mut(slot) {
                *local = arg;
            }
            slot += 1;
        }
        self.frames.push(locals);
        let result = self.eval(
            Which::Method {
                struct_index: struct_index as usize,
                method: method as usize,
            },
            body,
        );
        self.frames.pop();
        match result {
            Ok(value) | Err(Early::Return(value)) => Ok(value),
            Err(Early::Break(break_span)) => {
                Err(outside_loop(break_span, "leave outside of a loop").into())
            }
            Err(Early::Continue(continue_span)) => {
                Err(outside_loop(continue_span, "skip outside of a loop").into())
            }
            Err(Early::Error(error)) => Err(Early::Error(error)),
        }
    }

    fn method_call(
        &mut self,
        which: Which,
        receiver: ExprId,
        struct_index: u32,
        method: u32,
        args: &[ExprId],
        span: Span,
    ) -> Result<Value, Early> {
        let receiver = self.eval(which, receiver)?;
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval(which, *arg)?);
        }
        if self.frames.len() >= MAX_CALL_DEPTH {
            return Err(RuntimeError {
                span,
                kind: RuntimeErrorKind::CallStackOverflow,
            }
            .into());
        }
        let def = &self.structs[struct_index as usize].methods[method as usize];
        let local_count = def.local_count as usize;
        let body = def.body;
        let has_self = def.has_self;
        let mut locals = vec![Value::Unit; local_count];
        let mut slot = 0;
        if has_self {
            if let Some(local) = locals.get_mut(slot) {
                *local = receiver;
            }
            slot += 1;
        }
        for arg in values {
            if let Some(local) = locals.get_mut(slot) {
                *local = arg;
            }
            slot += 1;
        }
        self.frames.push(locals);
        let result = self.eval(
            Which::Method {
                struct_index: struct_index as usize,
                method: method as usize,
            },
            body,
        );
        self.frames.pop();
        match result {
            Ok(value) | Err(Early::Return(value)) => Ok(value),
            Err(Early::Break(break_span)) => {
                Err(outside_loop(break_span, "leave outside of a loop").into())
            }
            Err(Early::Continue(continue_span)) => {
                Err(outside_loop(continue_span, "skip outside of a loop").into())
            }
            Err(Early::Error(error)) => Err(Early::Error(error)),
        }
    }

    fn match_expr(
        &mut self,
        which: Which,
        scrutinee: ExprId,
        arms: &[MatchArm],
        span: Span,
    ) -> Result<Value, Early> {
        let value = self.eval(which, scrutinee)?;
        for arm in arms {
            let Some(bindings) = self.match_pattern(&arm.pattern, &value)? else {
                continue;
            };
            for (place, bound) in bindings {
                self.set_place(place, bound);
            }
            if let Some(guard) = arm.guard {
                match self.eval(which, guard)? {
                    Value::Bool(true) => {}
                    Value::Bool(false) => continue,
                    other => {
                        return Err(type_error(
                            span,
                            format!("guard must be a bool, found {}", other.type_name()),
                        )
                        .into());
                    }
                }
            }
            return self.eval(which, arm.body);
        }
        Err(type_error(span, "non-exhaustive match").into())
    }

    fn match_pattern(
        &self,
        pattern: &Pattern,
        value: &Value,
    ) -> Result<Option<Vec<(Place, Value)>>, Early> {
        match pattern {
            Pattern::Wild => Ok(Some(Vec::new())),
            Pattern::Bind(place) => Ok(Some(vec![(*place, value.clone())])),
            Pattern::LitInt(expected) => {
                Ok(matches!(value, Value::Int(found) if found == expected).then(Vec::new))
            }
            Pattern::LitFloat(expected) => {
                Ok(matches!(value, Value::Float(found) if found == expected).then(Vec::new))
            }
            Pattern::LitBool(expected) => {
                Ok(matches!(value, Value::Bool(found) if found == expected).then(Vec::new))
            }
            Pattern::LitStr(expected) => {
                Ok(matches!(value, Value::Str(found) if found == expected).then(Vec::new))
            }
            Pattern::Variant {
                adt,
                variant,
                fields,
            } => {
                let Value::Enum {
                    name,
                    variant: found,
                    fields: values,
                } = value
                else {
                    return Ok(None);
                };
                let (type_name, variant_name) = self.variant_name(*adt, *variant);
                if name != &type_name || found != &variant_name {
                    return Ok(None);
                }
                let mut bindings = Vec::new();
                for (field, value) in fields.iter().zip(values) {
                    let Some(nested) = self.match_pattern(field, value)? else {
                        return Ok(None);
                    };
                    bindings.extend(nested);
                }
                Ok(Some(bindings))
            }
            Pattern::Struct { index, fields } => {
                let Value::Struct {
                    name,
                    fields: values,
                } = value
                else {
                    return Ok(None);
                };
                if name != &self.structs[*index as usize].name {
                    return Ok(None);
                }
                let mut bindings = Vec::new();
                for (slot, field) in fields {
                    let Some((_, value)) = values.get(*slot as usize) else {
                        return Ok(None);
                    };
                    let Some(nested) = self.match_pattern(field, value)? else {
                        return Ok(None);
                    };
                    bindings.extend(nested);
                }
                Ok(Some(bindings))
            }
        }
    }

    fn try_value(&mut self, which: Which, inner: ExprId, span: Span) -> Result<Value, Early> {
        let value = self.eval(which, inner)?;
        match &value {
            Value::Enum {
                name,
                variant,
                fields,
            } if name == "Option" && variant == "Some" => {
                Ok(fields.first().cloned().unwrap_or(Value::Unit))
            }
            Value::Enum { name, variant, .. } if name == "Option" && variant == "None" => {
                Err(Early::Return(value))
            }
            Value::Enum {
                name,
                variant,
                fields,
            } if name == "Result" && variant == "Ok" => {
                Ok(fields.first().cloned().unwrap_or(Value::Unit))
            }
            Value::Enum { name, variant, .. } if name == "Result" && variant == "Err" => {
                Err(Early::Return(value))
            }
            other => Err(type_error(
                span,
                format!("cannot use `or back` on {}", other.type_name()),
            )
            .into()),
        }
    }
}

fn merge_pairs(pairs: Vec<(Value, Value)>) -> Vec<(Value, Value)> {
    let mut merged = Vec::new();
    for (key, value) in pairs {
        if let Some((_, slot)) = merged.iter_mut().find(|(found, _)| found == &key) {
            *slot = value;
        } else {
            merged.push((key, value));
        }
    }
    merged
}

fn same_type(left: &Value, right: &Value) -> bool {
    std::mem::discriminant(left) == std::mem::discriminant(right)
}

fn involves_float(left: &Value, right: &Value) -> bool {
    matches!(left, Value::Float(_)) || matches!(right, Value::Float(_))
}

fn resolve_path(base: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

fn ok_result(value: Value) -> Value {
    Value::Enum {
        name: "Result".to_string(),
        variant: "Ok".to_string(),
        fields: (vec![value]).into(),
    }
}

fn err_result(value: Value) -> Value {
    Value::Enum {
        name: "Result".to_string(),
        variant: "Err".to_string(),
        fields: (vec![value]).into(),
    }
}

fn float_to_int(number: f64, span: Span) -> Result<i64, Early> {
    let truncated = number.trunc();
    if !truncated.is_finite() || truncated < i64::MIN as f64 || truncated >= 9223372036854775808.0 {
        return Err(overflow(span).into());
    }
    Ok(truncated as i64)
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

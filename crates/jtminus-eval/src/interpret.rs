//! Tree walk over a resolved chunk.
//!
//! `return` leaves the current function immediately, including when it sits
//! inside a block that is being evaluated as a value.

use jtminus_resolve::{Callee, ExprId, ExprKind, Hir, Place, ResolvedFunction, StmtId, StmtKind};
use jtminus_syntax::{BinaryOp, Span, UnaryOp};

use crate::{RuntimeError, RuntimeErrorKind, Value};

/// The walker recurses on the native stack, so this stays small enough to
/// report a structured error before the thread stack itself overflows.
const MAX_CALL_DEPTH: usize = 64;

/// Where `print` writes. Tests capture bytes; the CLI inherits the terminal.
#[derive(Debug)]
pub enum Output {
    Capture(Vec<u8>),
    Inherit,
}

enum Early {
    Return(Value),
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

pub(crate) fn execute(
    functions: &[ResolvedFunction],
    globals: &mut Vec<Value>,
    output: &mut Output,
    top: &Hir,
    body: &[StmtId],
    tail: Option<ExprId>,
) -> Result<Value, RuntimeError> {
    let mut vm = Vm {
        functions,
        top,
        globals,
        output,
        frames: Vec::new(),
    };
    match vm.run(body, tail) {
        Ok(value) | Err(Early::Return(value)) => Ok(value),
        Err(Early::Error(error)) => Err(error),
    }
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
            StmtKind::Let { place, init } => {
                let value = self.eval(which, init)?;
                self.set_place(place, value);
            }
            StmtKind::Assign { place, value } => {
                let value = self.eval(which, value)?;
                self.set_place(place, value);
            }
            StmtKind::While { cond, body } => loop {
                match self.eval(which, cond)? {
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
                self.eval(which, body)?;
            },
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

    fn eval(&mut self, which: Which, id: ExprId) -> Result<Value, Early> {
        let (kind, span) = self.expr(which, id);
        match kind {
            ExprKind::Int(value) => Ok(Value::Int(value)),
            ExprKind::Bool(value) => Ok(Value::Bool(value)),
            ExprKind::Str(value) => Ok(Value::Str(value)),
            ExprKind::Place(place) => Ok(self.get_place(place)),
            ExprKind::Unary { op, expr } => {
                let value = self.eval(which, expr)?;
                Ok(self.apply_unary(op, value, span)?)
            }
            ExprKind::Binary { op, lhs, rhs } => self.eval_binary(which, op, lhs, rhs, span),
            ExprKind::Call { callee, args } => self.eval_call(which, callee, &args, span),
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
        }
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
            Err(Early::Return(value)) => Ok(value),
            other => other,
        }
    }

    fn apply_unary(&self, op: UnaryOp, value: Value, span: Span) -> Result<Value, RuntimeError> {
        match (op, value) {
            (UnaryOp::Neg, Value::Int(value)) => value
                .checked_neg()
                .map(Value::Int)
                .ok_or_else(|| overflow(span)),
            (UnaryOp::Not, Value::Bool(value)) => Ok(Value::Bool(!value)),
            (UnaryOp::Neg, other) => Err(type_error(
                span,
                format!(
                    "unary minus expects an integer, found {}",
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
        match (op, left, right) {
            (BinaryOp::Add, Value::Int(left), Value::Int(right)) => left
                .checked_add(*right)
                .map(Value::Int)
                .ok_or_else(|| overflow(span)),
            (BinaryOp::Sub, Value::Int(left), Value::Int(right)) => left
                .checked_sub(*right)
                .map(Value::Int)
                .ok_or_else(|| overflow(span)),
            (BinaryOp::Mul, Value::Int(left), Value::Int(right)) => left
                .checked_mul(*right)
                .map(Value::Int)
                .ok_or_else(|| overflow(span)),
            (BinaryOp::Div, Value::Int(left), Value::Int(right)) => {
                if *right == 0 {
                    return Err(RuntimeError {
                        span,
                        kind: RuntimeErrorKind::DivisionByZero,
                    });
                }
                left.checked_div(*right)
                    .map(Value::Int)
                    .ok_or_else(|| overflow(span))
            }
            (BinaryOp::Rem, Value::Int(left), Value::Int(right)) => {
                if *right == 0 {
                    return Err(RuntimeError {
                        span,
                        kind: RuntimeErrorKind::RemainderByZero,
                    });
                }
                left.checked_rem(*right)
                    .map(Value::Int)
                    .ok_or_else(|| overflow(span))
            }
            (BinaryOp::Add, Value::Str(left), Value::Str(right)) => {
                Ok(Value::Str(format!("{left}{right}")))
            }
            (
                BinaryOp::Lt | BinaryOp::LtEq | BinaryOp::Gt | BinaryOp::GtEq,
                Value::Int(left),
                Value::Int(right),
            ) => Ok(Value::Bool(compare(op, *left, *right))),
            (BinaryOp::Eq, left, right) if same_type(left, right) => Ok(Value::Bool(left == right)),
            (BinaryOp::NotEq, left, right) if same_type(left, right) => {
                Ok(Value::Bool(left != right))
            }
            _ => Err(type_error(span, binary_detail(op, left, right))),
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

fn compare(op: BinaryOp, left: i64, right: i64) -> bool {
    match op {
        BinaryOp::Lt => left < right,
        BinaryOp::LtEq => left <= right,
        BinaryOp::Gt => left > right,
        BinaryOp::GtEq => left >= right,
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

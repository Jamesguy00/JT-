//! Tree-walk interpreter. Values live in per-call slots, not in the AST.

use std::io::Write;

use jtplus_resolve::{
    Builtin, Callee, ExprId, FunctionId, Hir, HirExprKind, HirStmtKind, StmtId, Type,
};
use jtplus_span::Span;
use jtplus_syntax::BinaryOp;

const MAX_CALL_DEPTH: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Int(i64),
    Bool(bool),
    String(String),
    Unit,
}

impl std::fmt::Display for Value {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Int(value) => write!(formatter, "{value}"),
            Value::Bool(value) => write!(formatter, "{value}"),
            Value::String(value) => write!(formatter, "{value}"),
            Value::Unit => write!(formatter, "()"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeError {
    pub span: Span,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct TreeWalkBackend;

pub(crate) fn execute(program: &Hir, stdout: &mut dyn Write) -> Result<Value, RuntimeError> {
    let Some(main) = program.main else {
        return Err(RuntimeError {
            span: Span::new(0, 0),
            message: "program has no `main` function".to_string(),
        });
    };
    let mut vm = Vm {
        program,
        stdout,
        frames: Vec::new(),
    };
    let span = program.function(main).span;
    vm.call(main, Vec::new(), span)
}

struct Vm<'a> {
    program: &'a Hir,
    stdout: &'a mut dyn Write,
    frames: Vec<Frame>,
}

struct Frame {
    slots: Vec<Value>,
}

enum Flow {
    Next,
    Return(Value),
}

impl<'a> Vm<'a> {
    fn call(
        &mut self,
        function: FunctionId,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        if self.frames.len() >= MAX_CALL_DEPTH {
            return Err(RuntimeError {
                span,
                message: "call stack overflow".to_string(),
            });
        }
        let local_count = self.program.function(function).local_count as usize;
        let ret = self.program.function(function).ret;
        let body = self.program.function(function).body.clone();
        if args.len() > local_count {
            return Err(self.bug(span));
        }
        let mut slots = vec![Value::Unit; local_count];
        for (index, arg) in args.into_iter().enumerate() {
            slots[index] = arg;
        }
        self.frames.push(Frame { slots });
        let flow = self.exec_block(&body)?;
        self.frames.pop();
        match flow {
            Flow::Return(value) => Ok(value),
            Flow::Next if ret == Type::Unit => Ok(Value::Unit),
            Flow::Next => Err(RuntimeError {
                span,
                message: "function ended without returning a value".to_string(),
            }),
        }
    }

    fn exec_block(&mut self, stmts: &[StmtId]) -> Result<Flow, RuntimeError> {
        for stmt in stmts {
            if let Flow::Return(value) = self.exec_stmt(*stmt)? {
                return Ok(Flow::Return(value));
            }
        }
        Ok(Flow::Next)
    }

    fn exec_stmt(&mut self, id: StmtId) -> Result<Flow, RuntimeError> {
        let stmt = self.program.stmt(id).clone();
        match stmt.kind {
            HirStmtKind::Let { slot, init } => {
                let value = self.eval_expr(init)?;
                self.set_slot(slot, value);
                Ok(Flow::Next)
            }
            HirStmtKind::Return { value } => {
                let value = match value {
                    Some(expr) => self.eval_expr(expr)?,
                    None => Value::Unit,
                };
                Ok(Flow::Return(value))
            }
            HirStmtKind::Expr { expr } => {
                let _ = self.eval_expr(expr)?;
                Ok(Flow::Next)
            }
            HirStmtKind::If {
                cond,
                then_body,
                else_body,
            } => {
                if self.eval_bool(cond, stmt.span)? {
                    self.exec_block(&then_body)
                } else if let Some(else_body) = else_body {
                    self.exec_block(&else_body)
                } else {
                    Ok(Flow::Next)
                }
            }
            HirStmtKind::While { cond, body } => {
                while self.eval_bool(cond, stmt.span)? {
                    if let Flow::Return(value) = self.exec_block(&body)? {
                        return Ok(Flow::Return(value));
                    }
                }
                Ok(Flow::Next)
            }
        }
    }

    fn eval_bool(&mut self, expr: ExprId, span: Span) -> Result<bool, RuntimeError> {
        match self.eval_expr(expr)? {
            Value::Bool(value) => Ok(value),
            _ => Err(self.bug(span)),
        }
    }

    fn eval_expr(&mut self, id: ExprId) -> Result<Value, RuntimeError> {
        let expr = self.program.expr(id).clone();
        match expr.kind {
            HirExprKind::Int(value) => Ok(Value::Int(value)),
            HirExprKind::Bool(value) => Ok(Value::Bool(value)),
            HirExprKind::Str(value) => Ok(Value::String(value)),
            HirExprKind::Local(slot) => Ok(self.get_slot(slot)),
            HirExprKind::Unary { op, expr } => {
                let value = self.eval_expr(expr)?;
                match (op, value) {
                    (jtplus_syntax::UnaryOp::Not, Value::Bool(flag)) => Ok(Value::Bool(!flag)),
                    (jtplus_syntax::UnaryOp::Neg, Value::Int(value)) => match value.checked_neg() {
                        Some(value) => Ok(Value::Int(value)),
                        None => Err(RuntimeError {
                            span: expr_span(self.program, id),
                            message: "negation overflowed".to_string(),
                        }),
                    },
                    _ => Err(self.bug(expr_span(self.program, id))),
                }
            }
            HirExprKind::Binary { op, lhs, rhs } => self.eval_binary(op, lhs, rhs, id),
            HirExprKind::Call { callee, args } => {
                let mut values = Vec::with_capacity(args.len());
                for arg in &args {
                    values.push(self.eval_expr(*arg)?);
                }
                match callee {
                    Callee::Builtin(Builtin::Print) => {
                        let Some(value) = values.pop() else {
                            return Err(self.bug(expr.span));
                        };
                        if !values.is_empty() {
                            return Err(self.bug(expr.span));
                        }
                        self.print_value(&value, expr.span)?;
                        Ok(Value::Unit)
                    }
                    Callee::Function(function) => self.call(function, values, expr.span),
                }
            }
            HirExprKind::Assign { slot, value } => {
                let value = self.eval_expr(value)?;
                self.set_slot(slot, value.clone());
                Ok(value)
            }
        }
    }

    fn eval_binary(
        &mut self,
        op: BinaryOp,
        lhs: ExprId,
        rhs: ExprId,
        id: ExprId,
    ) -> Result<Value, RuntimeError> {
        let span = expr_span(self.program, id);
        match op {
            BinaryOp::And => {
                if !self.eval_bool(lhs, span)? {
                    return Ok(Value::Bool(false));
                }
                Ok(Value::Bool(self.eval_bool(rhs, span)?))
            }
            BinaryOp::Or => {
                if self.eval_bool(lhs, span)? {
                    return Ok(Value::Bool(true));
                }
                Ok(Value::Bool(self.eval_bool(rhs, span)?))
            }
            _ => {
                let left = self.eval_expr(lhs)?;
                let right = self.eval_expr(rhs)?;
                match (op, left, right) {
                    (BinaryOp::Add, Value::Int(a), Value::Int(b)) => {
                        self.arith(span, "addition", a, b, i64::checked_add)
                    }
                    (BinaryOp::Add, Value::String(a), Value::String(b)) => {
                        Ok(Value::String(a + &b))
                    }
                    (BinaryOp::Sub, Value::Int(a), Value::Int(b)) => {
                        self.arith(span, "subtraction", a, b, i64::checked_sub)
                    }
                    (BinaryOp::Mul, Value::Int(a), Value::Int(b)) => {
                        self.arith(span, "multiplication", a, b, i64::checked_mul)
                    }
                    (BinaryOp::Div, Value::Int(a), Value::Int(b)) => {
                        if b == 0 {
                            return Err(RuntimeError {
                                span,
                                message: "division by zero".to_string(),
                            });
                        }
                        self.arith(span, "division", a, b, i64::checked_div)
                    }
                    (BinaryOp::Eq, left, right) => Ok(Value::Bool(values_equal(&left, &right))),
                    (BinaryOp::NotEq, left, right) => Ok(Value::Bool(!values_equal(&left, &right))),
                    (BinaryOp::Lt, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a < b)),
                    (BinaryOp::LtEq, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a <= b)),
                    (BinaryOp::Gt, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a > b)),
                    (BinaryOp::GtEq, Value::Int(a), Value::Int(b)) => Ok(Value::Bool(a >= b)),
                    _ => Err(self.bug(span)),
                }
            }
        }
    }

    fn arith(
        &self,
        span: Span,
        name: &str,
        left: i64,
        right: i64,
        op: fn(i64, i64) -> Option<i64>,
    ) -> Result<Value, RuntimeError> {
        match op(left, right) {
            Some(value) => Ok(Value::Int(value)),
            None => Err(RuntimeError {
                span,
                message: format!("{name} overflowed"),
            }),
        }
    }

    fn print_value(&mut self, value: &Value, span: Span) -> Result<(), RuntimeError> {
        let wrote = match value {
            Value::Int(value) => writeln!(self.stdout, "{value}"),
            Value::Bool(value) => writeln!(self.stdout, "{value}"),
            Value::String(value) => writeln!(self.stdout, "{value}"),
            Value::Unit => writeln!(self.stdout, "()"),
        };
        wrote.map_err(|err| RuntimeError {
            span,
            message: format!("failed to write stdout: {err}"),
        })
    }

    fn get_slot(&self, slot: u32) -> Value {
        self.frames
            .last()
            .expect("call frame")
            .slots
            .get(slot as usize)
            .cloned()
            .expect("local slot")
    }

    fn set_slot(&mut self, slot: u32, value: Value) {
        let slots = &mut self.frames.last_mut().expect("call frame").slots;
        let slot = slots.get_mut(slot as usize).expect("local slot");
        *slot = value;
    }

    fn bug(&self, span: Span) -> RuntimeError {
        RuntimeError {
            span,
            message: "internal error: value has the wrong type".to_string(),
        }
    }
}

fn expr_span(program: &Hir, id: ExprId) -> Span {
    program.expr(id).span
}

fn values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Int(left), Value::Int(right)) => left == right,
        (Value::Bool(left), Value::Bool(right)) => left == right,
        (Value::String(left), Value::String(right)) => left == right,
        (Value::Unit, Value::Unit) => true,
        _ => false,
    }
}

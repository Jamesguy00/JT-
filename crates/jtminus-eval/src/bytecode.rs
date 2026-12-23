//! Stack bytecode VM.
//!
//! Each function, method, closure, and chunk is compiled from its HIR into
//! jumps, loads, and value operations. The tree walk remains the reference:
//! differential tests run both and compare the result.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use jtminus_resolve::{
    Adt, Builtin, Callee, EnumDef, ExprId, ExprKind, FulfillDef, Hir, InterpPart, LValue, Pattern,
    Place, ResolvedChunk, ResolvedFunction, StmtId, StmtKind, StructDef,
};
use jtminus_syntax::{BinaryOp, Span, UnaryOp};

use crate::interpret::{Backend, Output};
use crate::{cursor_step, witness, ClosureData, RuntimeError, RuntimeErrorKind, Value};

const MAX_CALL_DEPTH: usize = 64;

/// Bytecode backend. It is stateless; compiled code lives for one run.
#[derive(Debug, Default)]
pub struct Bytecode;

impl Backend for Bytecode {
    fn execute(
        &mut self,
        chunk: &ResolvedChunk,
        session: &mut crate::ExecEnv,
    ) -> Result<Value, RuntimeError> {
        let code = compile_top(&chunk.top, &chunk.body, chunk.tail);
        let mut machine = Machine::new(
            &session.functions,
            &mut session.closures,
            &chunk.structs,
            &chunk.enums,
            &chunk.fulfills,
            &chunk.top,
            &mut session.globals,
            &mut session.output,
            &session.base_dir,
            &session.args,
            &mut session.rng,
        );
        machine.run(&code, Source::Top)
    }
}

impl Bytecode {
    pub fn call_function(
        index: usize,
        env: &mut crate::ExecEnv,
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
        let mut machine = Machine::new(
            &env.functions,
            &mut env.closures,
            structs,
            enums,
            fulfills,
            &top,
            &mut env.globals,
            &mut env.output,
            &env.base_dir,
            &env.args,
            &mut env.rng,
        );
        machine.call_function(index, Vec::new(), span)
    }
}

#[derive(Clone, Copy)]
enum Source {
    Top,
    Func(usize),
    Method { struct_index: usize, method: usize },
    Closure(usize),
}

#[derive(Clone, Debug)]
enum PathStep {
    Index,
    Field(u32),
}

#[derive(Clone, Debug)]
enum Op {
    Const(u32),
    Unit,
    Load(Place),
    Store(Place),
    Pop,
    Unary {
        op: UnaryOp,
        span: Span,
    },
    Binary {
        op: BinaryOp,
        span: Span,
    },
    Jump {
        to: usize,
    },
    JumpIfFalse {
        to: usize,
        span: Span,
    },
    JumpIfFalseKeep {
        to: usize,
        span: Span,
    },
    JumpIfTrueKeep {
        to: usize,
        span: Span,
    },
    Call {
        index: u32,
        argc: u32,
        span: Span,
    },
    Builtin {
        which: Builtin,
        argc: u32,
        span: Span,
    },
    CallValue {
        argc: u32,
        span: Span,
    },
    CallMethod {
        struct_index: u32,
        method: u32,
        argc: u32,
        span: Span,
    },
    Array(u32),
    Index {
        span: Span,
    },
    Slice {
        has_start: bool,
        has_end: bool,
        span: Span,
    },
    Range {
        span: Span,
    },
    AppendConst(u32),
    AppendShow,
    EnsureBool {
        span: Span,
    },
    MakeStruct {
        index: u32,
        count: u32,
    },
    Field {
        index: u32,
        span: Span,
    },
    Construct {
        adt: Adt,
        variant: u32,
        count: u32,
    },
    Try {
        span: Span,
    },
    BuildClosure {
        body: ExprId,
        local_count: u32,
        captures: u32,
    },
    Function(u32),
    BoundMethod {
        struct_index: u32,
        method: u32,
    },
    MakeMap {
        count: u32,
    },
    MakePair,
    MakeSet {
        count: u32,
    },
    PairField {
        second: bool,
        span: Span,
    },
    PromiseCall {
        method: String,
        argc: u32,
        span: Span,
    },
    /// Build `stuck of` the top value and return it from the current task.
    FailValue,
    Return,
    PushSubject,
    PopSubject,
    MatchArm {
        pattern: Pattern,
        to: usize,
    },
    Fail(RuntimeError),
    ForOpen {
        span: Span,
    },
    ForNext {
        place: Place,
        to: usize,
    },
    ForStop,
    AssignPath {
        place: Place,
        steps: Vec<PathStep>,
        span: Span,
    },
}

#[derive(Clone)]
struct Code {
    ops: Vec<Op>,
    consts: Vec<Value>,
}

struct Compiler<'a> {
    hir: &'a Hir,
    ops: Vec<Op>,
    consts: Vec<Value>,
    loops: Vec<LoopFix>,
}

struct LoopFix {
    continue_to: usize,
    breaks: Vec<usize>,
}

fn compile_top(hir: &Hir, body: &[StmtId], tail: Option<ExprId>) -> Code {
    let mut compiler = Compiler::new(hir);
    for stmt in body {
        compiler.stmt(*stmt);
    }
    match tail {
        Some(expr) => compiler.expr(expr),
        None => {
            compiler.emit(Op::Unit);
        }
    }
    compiler.finish()
}

fn compile_expr(hir: &Hir, body: ExprId) -> Code {
    let mut compiler = Compiler::new(hir);
    compiler.expr(body);
    compiler.finish()
}

impl<'a> Compiler<'a> {
    fn new(hir: &'a Hir) -> Self {
        Self {
            hir,
            ops: Vec::new(),
            consts: Vec::new(),
            loops: Vec::new(),
        }
    }

    fn finish(self) -> Code {
        Code {
            ops: self.ops,
            consts: self.consts,
        }
    }

    fn emit(&mut self, op: Op) -> usize {
        let index = self.ops.len();
        self.ops.push(op);
        index
    }

    fn constant(&mut self, value: Value) -> u32 {
        let index = self.consts.len() as u32;
        self.consts.push(value);
        index
    }

    fn patch(&mut self, at: usize, to: usize) {
        let slot = match &mut self.ops[at] {
            Op::Jump { to }
            | Op::JumpIfFalse { to, .. }
            | Op::JumpIfFalseKeep { to, .. }
            | Op::JumpIfTrueKeep { to, .. }
            | Op::ForNext { to, .. }
            | Op::MatchArm { to, .. } => to,
            other => panic!("cannot patch {other:?}"),
        };
        *slot = to;
    }

    fn jump_break(&mut self, span: Span) {
        if self.loops.is_empty() {
            self.emit(Op::Fail(outside_loop(span, "leave outside of a loop")));
            return;
        }
        let at = self.emit(Op::Jump { to: 0 });
        self.loops.last_mut().expect("loop").breaks.push(at);
    }

    fn jump_continue(&mut self, span: Span) {
        if self.loops.is_empty() {
            self.emit(Op::Fail(outside_loop(span, "skip outside of a loop")));
            return;
        }
        let to = self.loops.last().expect("loop").continue_to;
        self.emit(Op::Jump { to });
    }

    fn close_loop(&mut self, to: usize) {
        let fixes = self.loops.pop().expect("loop");
        for at in fixes.breaks {
            self.patch(at, to);
        }
    }

    fn stmt(&mut self, id: StmtId) {
        let span = self.hir.stmt(id).span;
        match self.hir.stmt(id).kind.clone() {
            StmtKind::Let { place, init, .. } => {
                self.expr(init);
                self.emit(Op::Store(place));
            }
            StmtKind::Assign { target, value } => self.assign(&target, value, span),
            StmtKind::While { cond, body } => {
                let start = self.ops.len();
                self.loops.push(LoopFix {
                    continue_to: start,
                    breaks: Vec::new(),
                });
                self.expr(cond);
                let skip = self.emit(Op::JumpIfFalse { to: 0, span });
                self.expr(body);
                self.emit(Op::Pop);
                self.emit(Op::Jump { to: start });
                let end = self.ops.len();
                self.patch(skip, end);
                self.close_loop(end);
            }
            StmtKind::For {
                place, iter, body, ..
            } => {
                self.expr(iter);
                self.emit(Op::ForOpen { span });
                let next = self.emit(Op::ForNext { place, to: 0 });
                self.loops.push(LoopFix {
                    continue_to: next,
                    breaks: Vec::new(),
                });
                self.expr(body);
                self.emit(Op::Pop);
                self.emit(Op::Jump { to: next });
                let end = self.ops.len();
                self.patch(next, end);
                self.close_loop(end);
                self.emit(Op::ForStop);
            }
            StmtKind::Break => self.jump_break(span),
            StmtKind::Continue => self.jump_continue(span),
            StmtKind::Return { value } => {
                self.expr(value);
                self.emit(Op::Return);
            }
            StmtKind::Fail { value } => {
                self.expr(value);
                self.emit(Op::FailValue);
            }
            StmtKind::Expr(expr) => {
                self.expr(expr);
                self.emit(Op::Pop);
            }
        }
    }

    fn assign(&mut self, target: &LValue, value: ExprId, span: Span) {
        match target {
            LValue::Place(place) => {
                self.expr(value);
                self.emit(Op::Store(*place));
            }
            LValue::Index { .. } | LValue::Field { .. } => {
                let (place, steps) = path_of(target);
                self.expr(value);
                let mut encoded = Vec::new();
                for step in steps {
                    match step {
                        EmitStep::Index(index) => {
                            self.expr(index);
                            encoded.push(PathStep::Index);
                        }
                        EmitStep::Field(index) => encoded.push(PathStep::Field(index)),
                    }
                }
                self.emit(Op::AssignPath {
                    place,
                    steps: encoded,
                    span,
                });
            }
        }
    }

    fn expr(&mut self, id: ExprId) {
        let span = self.hir.expr(id).span;
        match self.hir.expr(id).kind.clone() {
            ExprKind::Int(value) => {
                let index = self.constant(Value::Int(value));
                self.emit(Op::Const(index));
            }
            ExprKind::Float(bits) => {
                let index = self.constant(Value::Float(bits));
                self.emit(Op::Const(index));
            }
            ExprKind::Bool(value) => {
                let index = self.constant(Value::Bool(value));
                self.emit(Op::Const(index));
            }
            ExprKind::Str(value) => {
                let index = self.constant(Value::Str((value).into()));
                self.emit(Op::Const(index));
            }
            ExprKind::Array(items) => {
                let count = items.len() as u32;
                for item in items {
                    self.expr(item);
                }
                self.emit(Op::Array(count));
            }
            ExprKind::Place(place) => {
                self.emit(Op::Load(place));
            }
            ExprKind::Unary { op, expr } => {
                self.expr(expr);
                self.emit(Op::Unary { op, span });
            }
            ExprKind::Binary { op, lhs, rhs } if matches!(op, BinaryOp::And | BinaryOp::Or) => {
                self.expr(lhs);
                let skip = if op == BinaryOp::And {
                    self.emit(Op::JumpIfFalseKeep { to: 0, span })
                } else {
                    self.emit(Op::JumpIfTrueKeep { to: 0, span })
                };
                self.expr(rhs);
                self.emit(Op::EnsureBool { span });
                self.patch(skip, self.ops.len());
            }
            ExprKind::Binary { op, lhs, rhs } => {
                self.expr(lhs);
                self.expr(rhs);
                self.emit(Op::Binary { op, span });
            }
            ExprKind::Call { callee, args } => self.call(callee, &args, span),
            ExprKind::Index { target, index } => {
                self.expr(target);
                self.expr(index);
                self.emit(Op::Index { span });
            }
            ExprKind::Slice { target, start, end } => {
                self.expr(target);
                if let Some(start) = start {
                    self.expr(start);
                }
                if let Some(end) = end {
                    self.expr(end);
                }
                self.emit(Op::Slice {
                    has_start: start.is_some(),
                    has_end: end.is_some(),
                    span,
                });
            }
            ExprKind::Range { start, end } => {
                self.expr(start);
                self.expr(end);
                self.emit(Op::Range { span });
            }
            ExprKind::Interp(parts) => {
                let empty = self.constant(Value::Str((String::new()).into()));
                self.emit(Op::Const(empty));
                for part in parts {
                    match part {
                        InterpPart::Text(text) => {
                            let index = self.constant(Value::Str((text).into()));
                            self.emit(Op::AppendConst(index));
                        }
                        InterpPart::Expr(expr) => {
                            self.expr(expr);
                            self.emit(Op::AppendShow);
                        }
                    }
                }
            }
            ExprKind::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.expr(cond);
                let skip = self.emit(Op::JumpIfFalse { to: 0, span });
                self.expr(then_branch);
                let done = self.emit(Op::Jump { to: 0 });
                let else_at = self.ops.len();
                self.patch(skip, else_at);
                match else_branch {
                    Some(expr) => self.expr(expr),
                    None => {
                        self.emit(Op::Unit);
                    }
                }
                self.patch(done, self.ops.len());
            }
            ExprKind::Block { stmts, tail } => {
                for stmt in stmts {
                    self.stmt(stmt);
                }
                match tail {
                    Some(expr) => self.expr(expr),
                    None => {
                        self.emit(Op::Unit);
                    }
                }
            }
            ExprKind::StructLit { index, fields } => {
                let count = fields.len() as u32;
                for field in fields {
                    self.expr(field);
                }
                self.emit(Op::MakeStruct { index, count });
            }
            ExprKind::Field { target, index } => {
                self.expr(target);
                self.emit(Op::Field { index, span });
            }
            ExprKind::Construct { adt, variant, args } => {
                let count = args.len() as u32;
                for arg in args {
                    self.expr(arg);
                }
                self.emit(Op::Construct {
                    adt,
                    variant,
                    count,
                });
            }
            ExprKind::MethodCall {
                receiver,
                struct_index,
                method,
                args,
            } => {
                self.expr(receiver);
                for arg in &args {
                    self.expr(*arg);
                }
                self.emit(Op::CallMethod {
                    struct_index,
                    method,
                    argc: args.len() as u32,
                    span,
                });
            }
            ExprKind::Match { scrutinee, arms } => {
                self.expr(scrutinee);
                self.emit(Op::PushSubject);
                let mut ends = Vec::new();
                for arm in arms {
                    let arm_at = self.emit(Op::MatchArm {
                        pattern: arm.pattern,
                        to: 0,
                    });
                    let guard_jump = if let Some(guard) = arm.guard {
                        self.expr(guard);
                        Some(self.emit(Op::JumpIfFalse { to: 0, span }))
                    } else {
                        None
                    };
                    self.expr(arm.body);
                    ends.push(self.emit(Op::Jump { to: 0 }));
                    let fail = self.ops.len();
                    self.patch(arm_at, fail);
                    if let Some(guard_jump) = guard_jump {
                        self.patch(guard_jump, fail);
                    }
                }
                self.emit(Op::Fail(type_error(span, "non-exhaustive match")));
                let end = self.ops.len();
                for at in ends {
                    self.patch(at, end);
                }
                self.emit(Op::PopSubject);
            }
            ExprKind::Try(inner) => {
                self.expr(inner);
                self.emit(Op::Try { span });
            }
            ExprKind::Function(index) => {
                self.emit(Op::Function(index));
            }
            ExprKind::MethodValue {
                receiver,
                struct_index,
                method,
            } => {
                self.expr(receiver);
                self.emit(Op::BoundMethod {
                    struct_index,
                    method,
                });
            }
            ExprKind::MapLit(pairs) => {
                let count = pairs.len() as u32;
                for (key, value) in pairs {
                    self.expr(key);
                    self.expr(value);
                }
                self.emit(Op::MakeMap { count });
            }
            ExprKind::Pair(left, right) => {
                self.expr(left);
                self.expr(right);
                self.emit(Op::MakePair);
            }
            ExprKind::SetLit(items) => {
                let count = items.len() as u32;
                for item in items {
                    self.expr(item);
                }
                self.emit(Op::MakeSet { count });
            }
            ExprKind::PairField { target, second } => {
                self.expr(target);
                self.emit(Op::PairField { second, span });
            }
            ExprKind::PromiseCall {
                receiver,
                method,
                args,
            } => {
                self.expr(receiver);
                for arg in &args {
                    self.expr(*arg);
                }
                self.emit(Op::PromiseCall {
                    method,
                    argc: args.len() as u32,
                    span,
                });
            }
            ExprKind::Closure {
                body,
                captures,
                local_count,
                ..
            } => {
                for place in &captures {
                    self.emit(Op::Load(*place));
                }
                self.emit(Op::BuildClosure {
                    body,
                    local_count,
                    captures: captures.len() as u32,
                });
            }
        }
    }

    fn call(&mut self, callee: Callee, args: &[ExprId], span: Span) {
        match callee {
            Callee::Builtin(which) => {
                for arg in args {
                    self.expr(*arg);
                }
                self.emit(Op::Builtin {
                    which,
                    argc: args.len() as u32,
                    span,
                });
            }
            Callee::Function(index) => {
                for arg in args {
                    self.expr(*arg);
                }
                self.emit(Op::Call {
                    index,
                    argc: args.len() as u32,
                    span,
                });
            }
            Callee::Value(callee) => {
                for arg in args {
                    self.expr(*arg);
                }
                self.expr(callee);
                self.emit(Op::CallValue {
                    argc: args.len() as u32,
                    span,
                });
            }
        }
    }
}

enum EmitStep {
    Index(ExprId),
    Field(u32),
}

fn path_of(target: &LValue) -> (Place, Vec<EmitStep>) {
    match target {
        LValue::Place(place) => (*place, Vec::new()),
        LValue::Index { target, index } => {
            let (place, mut steps) = path_of(target);
            steps.push(EmitStep::Index(*index));
            (place, steps)
        }
        LValue::Field { target, index } => {
            let (place, mut steps) = path_of(target);
            steps.push(EmitStep::Field(*index));
            (place, steps)
        }
    }
}

enum Iter {
    Array { items: Vec<Value>, at: usize },
    Chars { chars: Vec<char>, at: usize },
    Range { cursor: i64, end: i64, done: bool },
    Keys { keys: Vec<Value>, at: usize },
    Cursor { value: Value, func: u32, span: Span },
}

struct Machine<'a> {
    functions: &'a [ResolvedFunction],
    closures: &'a mut Vec<ClosureData>,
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
    stack: Vec<Value>,
    subjects: Vec<Value>,
    iters: Vec<Iter>,
    fn_cache: HashMap<usize, Rc<Code>>,
    method_cache: HashMap<(usize, usize), Rc<Code>>,
    closure_cache: HashMap<usize, Rc<Code>>,
    calls: Vec<Active>,
    /// `drive` returns when a frame unwinds to this depth. Zero is the outermost run.
    nest: usize,
    trace: bool,
}

struct Active {
    code: Rc<Code>,
    ip: usize,
    stack_base: usize,
    source: Source,
    has_locals: bool,
    iter_base: usize,
    subject_base: usize,
}

impl<'a> Machine<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        functions: &'a [ResolvedFunction],
        closures: &'a mut Vec<ClosureData>,
        structs: &'a [StructDef],
        enums: &'a [EnumDef],
        fulfills: &'a [FulfillDef],
        top: &'a Hir,
        globals: &'a mut Vec<Value>,
        output: &'a mut Output,
        base: &'a Path,
        args: &'a [String],
        rng: &'a mut u64,
    ) -> Self {
        Self {
            functions,
            closures,
            structs,
            enums,
            fulfills,
            top,
            globals,
            output,
            base,
            args,
            rng,
            frames: Vec::new(),
            stack: Vec::new(),
            subjects: Vec::new(),
            iters: Vec::new(),
            fn_cache: HashMap::new(),
            method_cache: HashMap::new(),
            closure_cache: HashMap::new(),
            calls: Vec::new(),
            nest: 0,
            trace: std::env::var_os("JTMINUS_TRACE").is_some(),
        }
    }

    fn run(&mut self, code: &Code, source: Source) -> Result<Value, RuntimeError> {
        self.calls.push(Active {
            code: Rc::new(code.clone()),
            ip: 0,
            stack_base: self.stack.len(),
            source,
            has_locals: false,
            iter_base: self.iters.len(),
            subject_base: self.subjects.len(),
        });
        self.drive()
    }

    fn call_function(
        &mut self,
        index: usize,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        self.push_func(index, args, span)?;
        self.drive()
    }

    fn drive(&mut self) -> Result<Value, RuntimeError> {
        loop {
            let next = {
                let frame = self.calls.last().expect("frame");
                if frame.ip >= frame.code.ops.len() {
                    None
                } else {
                    Some((frame.ip, Rc::clone(&frame.code)))
                }
            };
            let Some((ip, code)) = next else {
                let value = self.leave();
                if self.calls.len() <= self.nest {
                    return Ok(value);
                }
                self.push(value);
                continue;
            };
            self.calls.last_mut().expect("frame").ip = ip + 1;
            match &code.ops[ip] {
                Op::Const(index) => self.push(self.konst(*index)),
                Op::Unit => self.push(Value::Unit),
                Op::Load(place) => self.push(self.get_place(*place)),
                Op::Store(place) => {
                    let value = self.pop();
                    self.set_place(*place, value);
                }
                Op::Pop => {
                    self.pop();
                }
                Op::Unary { op, span } => {
                    let value = self.pop();
                    self.push(apply_unary(*op, value, *span)?);
                }
                Op::Binary { op, span } => {
                    let right = self.pop();
                    let left = self.pop();
                    self.push(apply_binary(*op, &left, &right, *span)?);
                }
                Op::Jump { to } => self.jump(*to),
                Op::JumpIfFalse { to, span } => {
                    if !expect_bool(self.pop(), *span)? {
                        self.jump(*to);
                    }
                }
                Op::JumpIfFalseKeep { to, span } => {
                    let value = self.pop();
                    if !expect_bool(value.clone(), *span)? {
                        self.push(value);
                        self.jump(*to);
                    }
                }
                Op::JumpIfTrueKeep { to, span } => {
                    let value = self.pop();
                    if expect_bool(value.clone(), *span)? {
                        self.push(value);
                        self.jump(*to);
                    }
                }
                Op::Call { index, argc, span } => {
                    let args = self.pop_args(*argc);
                    self.push_func(*index as usize, args, *span)?;
                }
                Op::Builtin { which, argc, span } => {
                    let args = self.pop_args(*argc);
                    let value = self.builtin(*which, args, *span)?;
                    self.push(value);
                }
                Op::CallValue { argc, span } => {
                    let callee = self.pop();
                    let args = self.pop_args(*argc);
                    match callee {
                        Value::Closure(index) => {
                            self.push_closure(index as usize, args, *span)?;
                        }
                        Value::Function(index) => {
                            self.push_func(index as usize, args, *span)?;
                        }
                        Value::BoundMethod {
                            struct_index,
                            method,
                            receiver,
                        } => {
                            self.push_method(
                                struct_index as usize,
                                method as usize,
                                *receiver,
                                args,
                                *span,
                            )?;
                        }
                        other => {
                            return Err(type_error(
                                *span,
                                format!("cannot call {}", other.type_name()),
                            ));
                        }
                    }
                }
                Op::Function(index) => self.push(Value::Function(*index)),
                Op::BoundMethod {
                    struct_index,
                    method,
                } => {
                    let receiver = self.pop();
                    self.push(Value::BoundMethod {
                        struct_index: *struct_index,
                        method: *method,
                        receiver: Box::new(receiver),
                    });
                }
                Op::MakeMap { count } => {
                    let mut pairs = Vec::with_capacity(*count as usize);
                    for _ in 0..*count {
                        let value = self.pop();
                        let key = self.pop();
                        pairs.push((key, value));
                    }
                    pairs.reverse();
                    self.push(Value::Map((merge_pairs(pairs)).into()));
                }
                Op::CallMethod {
                    struct_index,
                    method,
                    argc,
                    span,
                } => {
                    let args = self.pop_args(*argc);
                    let receiver = self.pop();
                    self.push_method(
                        *struct_index as usize,
                        *method as usize,
                        receiver,
                        args,
                        *span,
                    )?;
                }
                Op::Array(count) => {
                    let items = self.pop_args(*count);
                    self.push(Value::Array((items).into()));
                }
                Op::Index { span } => {
                    let index = self.pop();
                    let container = self.pop();
                    self.push(read_index(&container, &index, *span)?);
                }
                Op::Slice {
                    has_start,
                    has_end,
                    span,
                } => {
                    let end = if *has_end { Some(self.pop()) } else { None };
                    let start = if *has_start { Some(self.pop()) } else { None };
                    let container = self.pop();
                    self.push(read_slice(&container, start.as_ref(), end.as_ref(), *span)?);
                }
                Op::Range { span } => {
                    let end = expect_int(self.pop(), *span, "range end")?;
                    let start = expect_int(self.pop(), *span, "range start")?;
                    self.push(Value::Range { start, end });
                }
                Op::AppendConst(index) => {
                    let Value::Str(text) = self.konst(*index) else {
                        unreachable!("text constant");
                    };
                    let Value::Str(mut built) = self.pop() else {
                        unreachable!("interpolation");
                    };
                    built.push_str(&text);
                    self.push(Value::Str(built));
                }
                Op::AppendShow => {
                    let value = self.pop();
                    let Value::Str(mut built) = self.pop() else {
                        unreachable!("interpolation");
                    };
                    built.push_str(&value.to_string());
                    self.push(Value::Str(built));
                }
                Op::EnsureBool { span } => {
                    let value = self.pop();
                    expect_bool(value.clone(), *span)?;
                    self.push(value);
                }
                Op::MakeStruct { index, count } => {
                    let values = self.pop_args(*count);
                    let def = &self.structs[*index as usize];
                    let fields = def
                        .fields
                        .iter()
                        .zip(values)
                        .map(|(field, value)| (field.name.clone(), value))
                        .collect();
                    self.push(Value::Struct {
                        name: def.name.clone(),
                        fields,
                    });
                }
                Op::Field { index, span } => {
                    let value = self.pop();
                    self.push(read_field(value, *index, *span)?);
                }
                Op::Construct {
                    adt,
                    variant,
                    count,
                } => {
                    let fields = self.pop_args(*count);
                    let (name, variant) = self.variant_name(*adt, *variant);
                    self.push(Value::Enum {
                        name,
                        variant,
                        fields: (fields).into(),
                    });
                }
                Op::Try { span } => match try_value(self.pop(), *span)? {
                    TryOut::Value(value) => self.push(value),
                    TryOut::Return(value) => {
                        if let Some(value) = self.unwind_to_caller(value)? {
                            return Ok(value);
                        }
                    }
                },
                Op::BuildClosure {
                    body,
                    local_count,
                    captures,
                } => {
                    let captured = self.pop_args(*captures);
                    let source = self.calls.last().expect("frame").source;
                    let hir = self.hir(source).clone();
                    let index = self.closures.len() as u32;
                    self.closures.push(ClosureData {
                        hir,
                        body: *body,
                        local_count: *local_count,
                        captures: captured,
                    });
                    self.push(Value::Closure(index));
                }
                Op::Return => {
                    let value = self.pop();
                    self.unwind();
                    if self.calls.len() <= self.nest {
                        return Ok(value);
                    }
                    self.push(value);
                }
                Op::FailValue => {
                    let value = self.pop();
                    let err = Value::Enum {
                        name: "Result".to_string(),
                        variant: "Err".to_string(),
                        fields: (vec![value]).into(),
                    };
                    self.unwind();
                    if self.calls.len() <= self.nest {
                        return Ok(err);
                    }
                    self.push(err);
                }
                Op::MakePair => {
                    let right = self.pop();
                    let left = self.pop();
                    self.push(Value::Pair(Box::new(left), Box::new(right)));
                }
                Op::MakeSet { count } => {
                    let mut items = Vec::with_capacity(*count as usize);
                    for _ in 0..*count {
                        items.push(self.pop());
                    }
                    items.reverse();
                    self.push(crate::stdlib::build_set(items));
                }
                Op::PairField { second, span } => {
                    let value = self.pop();
                    match value {
                        Value::Pair(left, right) => {
                            self.push(if *second { *right } else { *left });
                        }
                        other => {
                            return Err(type_error(
                                *span,
                                format!("cannot read a field of {}", other.type_name()),
                            ));
                        }
                    }
                }
                Op::PromiseCall { method, argc, span } => {
                    let args = self.pop_args(*argc);
                    let receiver = self.pop();
                    let name = match &receiver {
                        Value::Struct { name, .. } => name.clone(),
                        other => {
                            return Err(type_error(
                                *span,
                                format!("cannot call `{method}` on {}", other.type_name()),
                            ));
                        }
                    };
                    let Some(func) = witness(self.fulfills, &name, method) else {
                        return Err(type_error(
                            *span,
                            format!("unknown method `{method}` on {name}"),
                        ));
                    };
                    let mut all = vec![receiver];
                    all.extend(args);
                    self.push_func(func as usize, all, *span)?;
                }
                Op::PushSubject => {
                    let value = self.pop();
                    self.subjects.push(value);
                }
                Op::PopSubject => {
                    self.subjects.pop();
                }
                Op::MatchArm { pattern, to } => {
                    let subject = self.subjects.last().expect("match subject").clone();
                    match self.match_pattern(pattern, &subject) {
                        Some(bindings) => {
                            for (place, bound) in bindings {
                                self.set_place(place, bound);
                            }
                        }
                        None => self.jump(*to),
                    }
                }
                Op::Fail(error) => return Err(error.clone()),
                Op::ForOpen { span } => {
                    let value = self.pop();
                    self.iters.push(self.open_iter(value, *span)?);
                }
                Op::ForNext { place, to } => {
                    if !self.iter_next(*place)? {
                        self.jump(*to);
                    }
                }
                Op::ForStop => {
                    self.iters.pop();
                }
                Op::AssignPath { place, steps, span } => {
                    self.assign_path(*place, steps, *span)?;
                }
            }
        }
    }

    fn push_func(
        &mut self,
        index: usize,
        args: Vec<Value>,
        span: Span,
    ) -> Result<(), RuntimeError> {
        self.guard_depth(span)?;
        if self.trace {
            eprintln!("trace {}", self.functions[index].name);
        }
        let local_count = self.functions[index].local_count as usize;
        let cached = self.fn_cache.get(&index).cloned();
        let code = if let Some(code) = cached {
            code
        } else {
            let code = Rc::new(compile_expr(
                &self.functions[index].hir,
                self.functions[index].body,
            ));
            self.fn_cache.insert(index, Rc::clone(&code));
            code
        };
        let mut locals = vec![Value::Unit; local_count];
        for (slot, arg) in args.into_iter().enumerate() {
            if let Some(local) = locals.get_mut(slot) {
                *local = arg;
            }
        }
        self.activate(locals, code, Source::Func(index));
        Ok(())
    }

    fn push_method(
        &mut self,
        struct_index: usize,
        method: usize,
        receiver: Value,
        args: Vec<Value>,
        span: Span,
    ) -> Result<(), RuntimeError> {
        self.guard_depth(span)?;
        let local_count = self.structs[struct_index].methods[method].local_count as usize;
        let has_self = self.structs[struct_index].methods[method].has_self;
        let key = (struct_index, method);
        let cached = self.method_cache.get(&key).cloned();
        let code = if let Some(code) = cached {
            code
        } else {
            let def = &self.structs[struct_index].methods[method];
            let code = Rc::new(compile_expr(&def.hir, def.body));
            self.method_cache.insert(key, Rc::clone(&code));
            code
        };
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
        self.activate(
            locals,
            code,
            Source::Method {
                struct_index,
                method,
            },
        );
        Ok(())
    }

    fn push_closure(
        &mut self,
        index: usize,
        args: Vec<Value>,
        span: Span,
    ) -> Result<(), RuntimeError> {
        self.guard_depth(span)?;
        let local_count = self.closures[index].local_count as usize;
        let captures = self.closures[index].captures.clone();
        let cached = self.closure_cache.get(&index).cloned();
        let code = if let Some(code) = cached {
            code
        } else {
            let code = Rc::new(compile_expr(
                &self.closures[index].hir,
                self.closures[index].body,
            ));
            self.closure_cache.insert(index, Rc::clone(&code));
            code
        };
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
        self.activate(locals, code, Source::Closure(index));
        Ok(())
    }

    fn guard_depth(&self, span: Span) -> Result<(), RuntimeError> {
        if self.frames.len() >= MAX_CALL_DEPTH {
            Err(RuntimeError {
                span,
                kind: RuntimeErrorKind::CallStackOverflow,
            })
        } else {
            Ok(())
        }
    }

    fn activate(&mut self, locals: Vec<Value>, code: Rc<Code>, source: Source) {
        let stack_base = self.stack.len();
        let iter_base = self.iters.len();
        let subject_base = self.subjects.len();
        self.frames.push(locals);
        self.calls.push(Active {
            code,
            ip: 0,
            stack_base,
            source,
            has_locals: true,
            iter_base,
            subject_base,
        });
    }

    fn jump(&mut self, to: usize) {
        self.calls.last_mut().expect("frame").ip = to;
    }

    fn konst(&self, index: u32) -> Value {
        self.calls.last().expect("frame").code.consts[index as usize].clone()
    }

    fn leave(&mut self) -> Value {
        let base = self.calls.last().expect("frame").stack_base;
        let value = if self.stack.len() > base {
            self.pop()
        } else {
            Value::Unit
        };
        self.unwind();
        value
    }

    /// Pops the current frame. `Some` is the result when it was the outermost frame.
    fn unwind_to_caller(&mut self, value: Value) -> Result<Option<Value>, RuntimeError> {
        self.unwind();
        if self.calls.is_empty() {
            Ok(Some(value))
        } else {
            self.push(value);
            Ok(None)
        }
    }

    fn unwind(&mut self) {
        let frame = self.calls.pop().expect("frame");
        self.stack.truncate(frame.stack_base);
        if frame.has_locals {
            self.frames.pop();
        }
        self.iters.truncate(frame.iter_base);
        self.subjects.truncate(frame.subject_base);
    }

    fn hir(&self, source: Source) -> &Hir {
        match source {
            Source::Top => self.top,
            Source::Func(index) => &self.functions[index].hir,
            Source::Method {
                struct_index,
                method,
            } => &self.structs[struct_index].methods[method].hir,
            Source::Closure(index) => &self.closures[index].hir,
        }
    }

    fn push(&mut self, value: Value) {
        self.stack.push(value);
    }

    fn pop(&mut self) -> Value {
        self.stack.pop().expect("bytecode stack")
    }

    fn pop_args(&mut self, argc: u32) -> Vec<Value> {
        let mut args = Vec::with_capacity(argc as usize);
        for _ in 0..argc {
            args.push(self.pop());
        }
        args.reverse();
        args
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

    fn call_nested(
        &mut self,
        index: usize,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let saved = self.nest;
        self.nest = self.calls.len();
        self.push_func(index, args, span)?;
        let value = self.drive()?;
        self.nest = saved;
        Ok(value)
    }

    fn iter_next(&mut self, place: Place) -> Result<bool, RuntimeError> {
        let cursor = match self.iters.last() {
            Some(Iter::Cursor { value, func, span }) => Some((value.clone(), *func, *span)),
            _ => None,
        };
        if let Some((value, func, span)) = cursor {
            let step = self.call_nested(func as usize, vec![value], span)?;
            return match cursor_step(step) {
                Ok(Some((item, next))) => {
                    if let Some(Iter::Cursor { value, .. }) = self.iters.last_mut() {
                        *value = next;
                    }
                    self.set_place(place, item);
                    Ok(true)
                }
                Ok(None) => Ok(false),
                Err(detail) => Err(type_error(span, detail)),
            };
        }
        let yielded = {
            let iter = self.iters.last_mut().expect("iterator");
            match iter {
                Iter::Array { items, at } => {
                    if *at >= items.len() {
                        None
                    } else {
                        let value = items[*at].clone();
                        *at += 1;
                        Some(value)
                    }
                }
                Iter::Chars { chars, at } => {
                    if *at >= chars.len() {
                        None
                    } else {
                        let value = Value::Str((chars[*at].to_string()).into());
                        *at += 1;
                        Some(value)
                    }
                }
                Iter::Range { cursor, end, done } => {
                    if *done || *cursor >= *end {
                        None
                    } else {
                        let value = Value::Int(*cursor);
                        match cursor.checked_add(1) {
                            Some(next) => *cursor = next,
                            None => *done = true,
                        }
                        Some(value)
                    }
                }
                Iter::Keys { keys, at } => {
                    if *at >= keys.len() {
                        None
                    } else {
                        let value = keys[*at].clone();
                        *at += 1;
                        Some(value)
                    }
                }
                Iter::Cursor { .. } => None,
            }
        };
        if let Some(value) = yielded {
            self.set_place(place, value);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn assign_path(
        &mut self,
        place: Place,
        steps: &[PathStep],
        span: Span,
    ) -> Result<(), RuntimeError> {
        let indexes = steps
            .iter()
            .filter(|step| matches!(step, PathStep::Index))
            .count();
        let mut raw = Vec::with_capacity(indexes);
        for _ in 0..indexes {
            raw.push(self.pop());
        }
        raw.reverse();
        let value = self.pop();
        let mut raw = raw.into_iter();
        let mut concrete = Vec::with_capacity(steps.len());
        for step in steps {
            match step {
                PathStep::Index => {
                    let index = expect_index(&raw.next().expect("index"), span)?;
                    concrete.push(Step::Index(index));
                }
                PathStep::Field(index) => concrete.push(Step::Field(*index)),
            }
        }
        let mut root = self.get_place(place);
        write_path(&mut root, &concrete, value, span)?;
        self.set_place(place, root);
        Ok(())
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

    fn match_pattern(&self, pattern: &Pattern, value: &Value) -> Option<Vec<(Place, Value)>> {
        match pattern {
            Pattern::Wild => Some(Vec::new()),
            Pattern::Bind(place) => Some(vec![(*place, value.clone())]),
            Pattern::LitInt(expected) => {
                matches!(value, Value::Int(found) if found == expected).then(Vec::new)
            }
            Pattern::LitFloat(expected) => {
                matches!(value, Value::Float(found) if found == expected).then(Vec::new)
            }
            Pattern::LitBool(expected) => {
                matches!(value, Value::Bool(found) if found == expected).then(Vec::new)
            }
            Pattern::LitStr(expected) => {
                matches!(value, Value::Str(found) if found == expected).then(Vec::new)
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
                    return None;
                };
                let (type_name, variant_name) = self.variant_name(*adt, *variant);
                if name != &type_name || found != &variant_name {
                    return None;
                }
                let mut bindings = Vec::new();
                for (field, value) in fields.iter().zip(values) {
                    bindings.extend(self.match_pattern(field, value)?);
                }
                Some(bindings)
            }
            Pattern::Struct { index, fields } => {
                let Value::Struct {
                    name,
                    fields: values,
                } = value
                else {
                    return None;
                };
                if name != &self.structs[*index as usize].name {
                    return None;
                }
                let mut bindings = Vec::new();
                for (slot, field) in fields {
                    let (_, value) = values.get(*slot as usize)?;
                    bindings.extend(self.match_pattern(field, value)?);
                }
                Some(bindings)
            }
        }
    }

    fn builtin(
        &mut self,
        which: Builtin,
        values: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        match which {
            Builtin::Print => {
                let value = values.first().cloned().unwrap_or(Value::Unit);
                let text = format!("{value}\n");
                match self.output {
                    Output::Capture(buffer) => buffer.extend_from_slice(text.as_bytes()),
                    Output::Inherit => {
                        print!("{text}");
                        let _ = std::io::Write::flush(&mut std::io::stdout());
                    }
                }
                Ok(Value::Unit)
            }
            Builtin::Len => {
                let Some(value) = values.first() else {
                    return Err(type_error(span, "len needs a value"));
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
                        ));
                    }
                };
                Ok(Value::Int(len))
            }
            Builtin::Abs => abs_value(values.first(), span),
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
            | Builtin::E => crate::float_math(which, &values, span),
            Builtin::Min => extreme(&values, span, true),
            Builtin::Max => extreme(&values, span, false),
            Builtin::Push => match (values.first(), values.get(1)) {
                (Some(Value::Array(items)), Some(elem)) => {
                    let mut next = items.clone();
                    next.push(elem.clone());
                    Ok(Value::Array(next))
                }
                (Some(other), _) => Err(type_error(
                    span,
                    format!("cannot push onto {}", other.type_name()),
                )),
                _ => Err(type_error(span, "push needs an array and a value")),
            },
            Builtin::Str => {
                let value = values.first().cloned().unwrap_or(Value::Unit);
                Ok(Value::Str((value.to_string()).into()))
            }
            Builtin::Int => to_int(values.first(), span),
            Builtin::Assert => match values.first() {
                Some(Value::Bool(true)) => Ok(Value::Unit),
                Some(Value::Bool(false)) => Err(RuntimeError {
                    span,
                    kind: RuntimeErrorKind::AssertionFailed,
                }),
                Some(other) => Err(type_error(
                    span,
                    format!("cannot assert {}", other.type_name()),
                )),
                None => Err(type_error(span, "assert needs a condition")),
            },
            Builtin::Read => read_file(self.base, values.first(), span, false),
            Builtin::Lines => read_file(self.base, values.first(), span, true),
            Builtin::Write => write_file(self.base, values.first(), values.get(1), span),
            Builtin::Split => split_text(values.first(), values.get(1), span),
            Builtin::Join => join_text(values.first(), values.get(1), span),
            Builtin::Contains => contains_text(values.first(), values.get(1), span),
            Builtin::Trim => trim_text(values.first(), span),
            Builtin::MapNew => Ok(Value::Map((Vec::new()).into())),
            Builtin::Insert => insert_map(values.first(), values.get(1), values.get(2), span),
            Builtin::Get => get_map(values.first(), values.get(1), span),
            Builtin::Keys => keys_map(values.first(), span),
            Builtin::SortBy => self.sort_by(values, span),
            which if crate::stdlib::handles(which) => {
                let mut host = crate::stdlib::Host {
                    base: self.base,
                    args: self.args,
                    rng: self.rng,
                };
                crate::stdlib::call(which, values, &mut host, span)
            }
            other => Err(type_error(span, format!("unhandled builtin {other:?}"))),
        }
    }

    fn sort_by(&mut self, values: Vec<Value>, span: Span) -> Result<Value, RuntimeError> {
        let Some(Value::Array(mut items)) = values.first().cloned() else {
            return Err(type_error(span, "sort_by needs a list"));
        };
        let Some(compare) = values.get(1).cloned() else {
            return Err(type_error(span, "sort_by needs a task"));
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
                        ));
                    }
                }
            }
        }
        Ok(Value::Array(items))
    }

    fn call_value(
        &mut self,
        callee: Value,
        args: Vec<Value>,
        span: Span,
    ) -> Result<Value, RuntimeError> {
        let saved = self.nest;
        self.nest = self.calls.len();
        match callee {
            Value::Closure(index) => self.push_closure(index as usize, args, span)?,
            Value::Function(index) => self.push_func(index as usize, args, span)?,
            Value::BoundMethod {
                struct_index,
                method,
                receiver,
            } => self.push_method(
                struct_index as usize,
                method as usize,
                *receiver,
                args,
                span,
            )?,
            other => {
                self.nest = saved;
                return Err(type_error(
                    span,
                    format!("cannot call {}", other.type_name()),
                ));
            }
        }
        let value = self.drive()?;
        self.nest = saved;
        Ok(value)
    }
}

enum Step {
    Index(i64),
    Field(u32),
}

enum TryOut {
    Value(Value),
    Return(Value),
}

fn try_value(value: Value, span: Span) -> Result<TryOut, RuntimeError> {
    match &value {
        Value::Enum {
            name,
            variant,
            fields,
        } if name == "Option" && variant == "Some" => Ok(TryOut::Value(
            fields.first().cloned().unwrap_or(Value::Unit),
        )),
        Value::Enum { name, variant, .. } if name == "Option" && variant == "None" => {
            Ok(TryOut::Return(value))
        }
        Value::Enum {
            name,
            variant,
            fields,
        } if name == "Result" && variant == "Ok" => Ok(TryOut::Value(
            fields.first().cloned().unwrap_or(Value::Unit),
        )),
        Value::Enum { name, variant, .. } if name == "Result" && variant == "Err" => {
            Ok(TryOut::Return(value))
        }
        other => Err(type_error(
            span,
            format!("cannot use `or back` on {}", other.type_name()),
        )),
    }
}

impl<'a> Machine<'a> {
    fn open_iter(&self, value: Value, span: Span) -> Result<Iter, RuntimeError> {
        if let Value::Struct { ref name, .. } = value {
            if let Some(func) = witness(self.fulfills, name, "next") {
                return Ok(Iter::Cursor { value, func, span });
            }
        }
        open_plain(value, span)
    }
}

fn open_plain(value: Value, span: Span) -> Result<Iter, RuntimeError> {
    match value {
        Value::Array(items) => Ok(Iter::Array {
            items: (items).to_vec(),
            at: 0,
        }),
        Value::Str(text) => Ok(Iter::Chars {
            chars: text.chars().collect(),
            at: 0,
        }),
        Value::Range { start, end } => Ok(Iter::Range {
            cursor: start,
            end,
            done: false,
        }),
        Value::Map(pairs) => Ok(Iter::Keys {
            keys: pairs.into_iter().map(|(key, _)| key).collect(),
            at: 0,
        }),
        Value::Set(items) => Ok(Iter::Keys {
            keys: (items).to_vec(),
            at: 0,
        }),
        other => Err(type_error(
            span,
            format!("cannot iterate over {}", other.type_name()),
        )),
    }
}

fn read_field(value: Value, index: u32, span: Span) -> Result<Value, RuntimeError> {
    match value {
        Value::Struct { fields, .. } => fields
            .get(index as usize)
            .map(|(_, value)| value.clone())
            .ok_or_else(|| type_error(span, "unknown field")),
        other => Err(type_error(
            span,
            format!("cannot read a field of {}", other.type_name()),
        )),
    }
}

fn write_path(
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
                write_path(&mut items.make_mut()[slot], rest, value, span)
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
                write_path(&mut field.1, rest, value, span)
            }
        }
    }
}

fn read_index(container: &Value, index: &Value, span: Span) -> Result<Value, RuntimeError> {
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

fn apply_unary(op: UnaryOp, value: Value, span: Span) -> Result<Value, RuntimeError> {
    match (op, value) {
        (UnaryOp::Neg, Value::Int(value)) => value
            .checked_neg()
            .map(Value::Int)
            .ok_or_else(|| overflow(span)),
        (UnaryOp::Neg, Value::Float(bits)) => Ok(Value::Float((-f64::from_bits(bits)).to_bits())),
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
    op: BinaryOp,
    left: &Value,
    right: &Value,
    span: Span,
) -> Result<Value, RuntimeError> {
    if let Some(value) = apply_int(op, left, right, span)? {
        return Ok(value);
    }
    if let Some(value) = apply_float(op, left, right, span)? {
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
        (BinaryOp::NotEq, left, right) if same_type(left, right) => Ok(Value::Bool(left != right)),
        _ => Err(type_error(span, binary_detail(op, left, right))),
    }
}

fn apply_int(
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

fn apply_float(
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

fn abs_value(value: Option<&Value>, span: Span) -> Result<Value, RuntimeError> {
    match value {
        Some(Value::Int(number)) => number
            .checked_abs()
            .map(Value::Int)
            .ok_or_else(|| overflow(span)),
        Some(Value::Float(bits)) => Ok(Value::Float(f64::from_bits(*bits).abs().to_bits())),
        Some(other) => Err(type_error(
            span,
            format!("cannot take the absolute value of {}", other.type_name()),
        )),
        None => Err(type_error(span, "abs needs a number")),
    }
}

fn extreme(values: &[Value], span: Span, want_min: bool) -> Result<Value, RuntimeError> {
    let (Some(left), Some(right)) = (values.first(), values.get(1)) else {
        return Err(type_error(span, "min and max need two numbers"));
    };
    if involves_float(left, right) {
        let (Some(left_n), Some(right_n)) = (as_float(left), as_float(right)) else {
            return Err(type_error(span, "min and max need two numbers"));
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
        _ => Err(type_error(span, "min and max need two numbers")),
    }
}

fn to_int(value: Option<&Value>, span: Span) -> Result<Value, RuntimeError> {
    match value {
        Some(Value::Int(number)) => Ok(Value::Int(*number)),
        Some(Value::Float(bits)) => float_to_int(f64::from_bits(*bits), span).map(Value::Int),
        Some(Value::Str(text)) => text
            .parse::<i64>()
            .map(Value::Int)
            .map_err(|_| RuntimeError {
                span,
                kind: RuntimeErrorKind::InvalidInteger,
            }),
        Some(other) => Err(type_error(
            span,
            format!("cannot convert {} to whole", other.type_name()),
        )),
        None => Err(type_error(span, "int needs a value")),
    }
}

fn split_text(
    text: Option<&Value>,
    sep: Option<&Value>,
    span: Span,
) -> Result<Value, RuntimeError> {
    let (Some(Value::Str(text)), Some(Value::Str(sep))) = (text, sep) else {
        return Err(type_error(span, "split needs two strings"));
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
    parts: Option<&Value>,
    sep: Option<&Value>,
    span: Span,
) -> Result<Value, RuntimeError> {
    let (Some(Value::Array(parts)), Some(Value::Str(sep))) = (parts, sep) else {
        return Err(type_error(
            span,
            "join needs an array of strings and a separator",
        ));
    };
    let mut text = String::new();
    for (index, part) in parts.iter().enumerate() {
        let Value::Str(part) = part else {
            return Err(type_error(span, "join needs an array of strings"));
        };
        if index > 0 {
            text.push_str(sep);
        }
        text.push_str(part);
    }
    Ok(Value::Str((text).into()))
}

fn contains_text(
    text: Option<&Value>,
    part: Option<&Value>,
    span: Span,
) -> Result<Value, RuntimeError> {
    let (Some(Value::Str(text)), Some(Value::Str(part))) = (text, part) else {
        return Err(type_error(span, "contains needs two strings"));
    };
    Ok(Value::Bool(text.contains(&**part)))
}

fn trim_text(text: Option<&Value>, span: Span) -> Result<Value, RuntimeError> {
    let Some(Value::Str(text)) = text else {
        return Err(type_error(span, "trim needs a string"));
    };
    Ok(Value::Str((text.trim().to_string()).into()))
}

fn insert_map(
    map: Option<&Value>,
    key: Option<&Value>,
    value: Option<&Value>,
    span: Span,
) -> Result<Value, RuntimeError> {
    let (Some(Value::Map(pairs)), Some(key), Some(value)) = (map, key, value) else {
        return Err(type_error(span, "insert needs a map, a key, and a value"));
    };
    let mut pairs = pairs.clone();
    if let Some((_, slot)) = pairs.make_mut().iter_mut().find(|(found, _)| found == key) {
        *slot = value.clone();
    } else {
        pairs.push((key.clone(), value.clone()));
    }
    Ok(Value::Map(pairs))
}

fn get_map(map: Option<&Value>, key: Option<&Value>, span: Span) -> Result<Value, RuntimeError> {
    let (Some(Value::Map(pairs)), Some(key)) = (map, key) else {
        return Err(type_error(span, "get needs a map and a key"));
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

fn keys_map(map: Option<&Value>, span: Span) -> Result<Value, RuntimeError> {
    let Some(Value::Map(pairs)) = map else {
        return Err(type_error(span, "keys needs a map"));
    };
    Ok(Value::Array(
        pairs.iter().map(|(key, _)| key.clone()).collect(),
    ))
}

fn read_file(
    base: &Path,
    path: Option<&Value>,
    span: Span,
    as_lines: bool,
) -> Result<Value, RuntimeError> {
    let Value::Str(path) = path.unwrap_or(&Value::Unit) else {
        return Err(type_error(span, "read and lines need a string path"));
    };
    let path = resolve_path(base, path);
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
    base: &Path,
    path: Option<&Value>,
    text: Option<&Value>,
    span: Span,
) -> Result<Value, RuntimeError> {
    let (Some(Value::Str(path)), Some(Value::Str(text))) = (path, text) else {
        return Err(type_error(span, "write needs a path and a string"));
    };
    let path = resolve_path(base, path);
    match std::fs::write(path, text) {
        Ok(()) => Ok(ok_result(Value::Unit)),
        Err(error) => Ok(err_result(Value::Str((error.to_string()).into()))),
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

fn float_to_int(number: f64, span: Span) -> Result<i64, RuntimeError> {
    let truncated = number.trunc();
    if !truncated.is_finite() || truncated < i64::MIN as f64 || truncated >= 9223372036854775808.0 {
        return Err(overflow(span));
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

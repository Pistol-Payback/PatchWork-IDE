//! The bounded VM and runs (Nif Kit `scripts.rs`). A run binds its arguments, compiles the
//! script with the functions it calls, and steps it over a private candidate of one ACF; it
//! never touches disk and returns the candidate for the caller to admit. Every step checks the
//! cancel flag and the run's budgets: steps, storage, calls, walks, reports and edits.
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pw_core::acf::{ConceptFile, ACF_SCHEMA_VERSION};

use crate::compiler::{
    self, compile, Expression, ExpressionNode, Function, Instruction, Linker, Step, StructInfo,
};
use crate::document::{Document, Op, WalkLimits};
use crate::inputs::{self, Arguments};
use crate::parser::{self, Type};
use crate::value::{runtime_error, RuntimeValue};
use crate::{error, functions, Diagnostic, Env};

/// What a run works on. `Blocks` and `File` are a copy of one ACF of the Work Space with its
/// path and selected blocks; `Scratch` is an empty document, for `Scope Run` scripts.
#[derive(Debug, Clone)]
pub enum Target {
    /// The selected blocks of an ACF: a `Scope Block` script runs once per selected block, a
    /// `Scope File` script once with `SelectedBlocks` = these blocks.
    Blocks {
        acf: ConceptFile,
        path: String,
        selected: Vec<String>,
    },
    /// A whole ACF: `SelectedBlocks` is `selected`, or every block when it is empty.
    File {
        acf: ConceptFile,
        path: String,
        selected: Vec<String>,
    },
    /// An empty scratch document (path `""`).
    Scratch,
}

/// A run's budgets (Nif Kit's limits). Exceeding one fails the run with `script.limit`.
#[derive(Debug, Clone)]
pub struct Limits {
    /// VM steps per document.
    pub steps: u32,
    /// Registered function calls and walks per document.
    pub calls: u32,
    /// Variable and loop storage, and any one expression value, in bytes.
    pub storage: usize,
    /// `walk` visits, edges and depth.
    pub walk_visits: usize,
    pub walk_edges: usize,
    pub walk_depth: usize,
    /// Report lines a document keeps; later lines are counted in `reports_dropped`.
    pub report_lines: usize,
    /// Bytes the run's edits may write into the candidate.
    pub edit_bytes: usize,
    /// Wall-clock time per document, checked before every step; `None` for no limit.
    pub time: Option<Duration>,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            steps: 1_000_000,
            calls: 50_000,
            storage: 4 * 1024 * 1024,
            walk_visits: 10_000,
            walk_edges: 100_000,
            walk_depth: 256,
            report_lines: 200,
            edit_bytes: 64 * 1024 * 1024,
            time: None,
        }
    }
}

/// One registered-function call a run made: what it read and whether the answer was complete
/// (S0, read dependencies). A result that says it was cut (`truncated: true`) or incomplete
/// (`complete: false`) is incomplete; a mutation that may depend on it is refused at Apply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadRecord {
    pub function: String,
    /// The candidate's edit generation when it was called.
    pub generation: u64,
    pub complete: bool,
}

/// What a run produced: the candidate (the target's document unchanged when it failed),
/// whether it changed, its report lines and the first error.
#[derive(Debug, Clone)]
pub struct RunResult {
    pub candidate: ConceptFile,
    pub changed: bool,
    /// Registered-function calls, in order (read dependencies).
    pub reads: Vec<ReadRecord>,
    /// Renames, in order: `(from, to)`.
    pub renames: Vec<(String, String)>,
    /// Ids removed and created again during the run.
    pub recreated: Vec<String>,
    /// `print` and `report` lines, at most [`Limits::report_lines`]; kept on failure too.
    pub reports: Vec<String>,
    pub reports_dropped: usize,
    pub error: Option<Diagnostic>,
    pub steps: u32,
    pub calls: u32,
}

/// Report lines one run may write at all (kept or dropped), each at most 16 KiB, 1 MiB in total.
const MAX_REPORTS: usize = 10_000;
const MAX_REPORT_LINE: usize = 16 * 1024;
const MAX_REPORT_BYTES: usize = 1024 * 1024;

pub(crate) enum Frame {
    /// A function call: the caller's variables, restored on return, and where the result goes.
    Call {
        function: Arc<Function>,
        caller: Vec<Option<RuntimeValue>>,
        result: Option<usize>,
        /// The caller's variables' storage, counted while they wait.
        bytes: usize,
    },
    Body {
        instructions: Arc<[Instruction]>,
        index: usize,
    },
    Loop {
        slot: usize,
        values: Vec<RuntimeValue>,
        index: usize,
        body: Arc<[Instruction]>,
        /// The collection's storage, counted while the loop runs.
        bytes: usize,
    },
}
/// The storage a loop's collection holds.
fn collection_bytes(values: &[RuntimeValue]) -> usize {
    values.iter().fold(0usize, |total, v| {
        total.saturating_add(v.bytes()).saturating_add(32)
    })
}

/// A struct value with every field at its declared default.
fn new_record(info: &StructInfo) -> RuntimeValue {
    RuntimeValue::Record(info.names.clone(), info.defaults.clone())
}

/// One script running over one document.
pub(crate) struct Script<'a> {
    env: &'a Env<'a>,
    limits: &'a Limits,
    pub doc: Document,
    pub stack: Vec<Frame>,
    bindings: Vec<Option<RuntimeValue>>,
    pub steps: u32,
    pub calls: u32,
    pub reports: Vec<String>,
    pub reports_dropped: usize,
    report_count: usize,
    report_bytes: usize,
    /// `set(Input, value)` in a configuration handler, in order.
    pub configured: Vec<(String, RuntimeValue)>,
    /// `choices(Input, values, labels)` in a configuration handler.
    pub choices: Vec<(String, Vec<String>, Vec<String>)>,
    /// Registered-function calls, in order.
    pub reads: Vec<ReadRecord>,
    started: Instant,
}

impl<'a> Script<'a> {
    pub fn new(
        env: &'a Env<'a>,
        limits: &'a Limits,
        doc: Document,
        frame: Frame,
        bindings: Vec<Option<RuntimeValue>>,
    ) -> Self {
        Script {
            env,
            limits,
            doc,
            stack: vec![frame],
            bindings,
            steps: 0,
            calls: 0,
            reports: Vec::new(),
            reports_dropped: 0,
            report_count: 0,
            report_bytes: 0,
            configured: Vec::new(),
            choices: Vec::new(),
            reads: Vec::new(),
            started: Instant::now(),
        }
    }

    /// Steps the script to its end, checking `cancel` before every step.
    pub fn finish(&mut self, cancel: &AtomicBool) -> Result<(), Diagnostic> {
        while !self.stack.is_empty() {
            if cancel.load(Ordering::Relaxed) {
                return Err(error("script.cancelled", "The script run was cancelled"));
            }
            self.tick()?;
        }
        Ok(())
    }

    fn limit(message: impl Into<String>) -> Diagnostic {
        error("script.limit", message)
    }

    fn report(&mut self, value: RuntimeValue) -> Result<(), Diagnostic> {
        let mut line = functions::display(&value)?;
        if line.len() > MAX_REPORT_LINE {
            let mut end = MAX_REPORT_LINE;
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            line.truncate(end);
        }
        if self.report_count >= MAX_REPORTS || self.report_bytes + line.len() > MAX_REPORT_BYTES {
            return Err(Self::limit("Reports exceed 10000 lines or 1 MiB"));
        }
        self.report_count += 1;
        self.report_bytes += line.len();
        if self.reports.len() < self.limits.report_lines {
            self.reports.push(line);
        } else {
            self.reports_dropped += 1;
        }
        Ok(())
    }

    /// A value reached from a variable through indexes and fields, borrowed along the way
    /// and cloned only at the end, so reading `rows[i].Name` does not copy `rows`. Index
    /// expressions are evaluated innermost first, the order a plain resolve uses. Returns
    /// None when the chain does not start at a variable.
    fn resolve_place(&mut self, e: &Expression) -> Result<Option<RuntimeValue>, Diagnostic> {
        let mut chain = Vec::new();
        let mut node = e;
        let slot = loop {
            match &node.node {
                ExpressionNode::Index(inner, _) | ExpressionNode::Field(inner, _) => {
                    chain.push(node);
                    node = inner;
                }
                ExpressionNode::Slot(slot) => break *slot,
                _ => return Ok(None),
            }
        };
        // Check each receiver before evaluating the next index, so the first failing step
        // reports first, as a plain resolve would. Chains are short (a few steps).
        let mut steps = Vec::with_capacity(chain.len());
        self.walk(slot, &steps)?;
        for step in chain.iter().rev() {
            steps.push(match &step.node {
                ExpressionNode::Index(_, index) => {
                    Ok(usize::try_from(self.resolve(index)?.integer()?)
                        .map_err(|_| runtime_error("Array index is negative"))?)
                }
                ExpressionNode::Field(_, field) => Err(*field),
                _ => unreachable!("chains hold indexes and fields"),
            });
            self.walk(slot, &steps)?;
        }
        Ok(Some(self.walk(slot, &steps)?.clone()))
    }
    /// The value at a variable's path of indexes (`Ok`) and fields (`Err`), by reference.
    fn walk(
        &self,
        slot: usize,
        steps: &[Result<usize, usize>],
    ) -> Result<&RuntimeValue, Diagnostic> {
        let mut value = self
            .bindings
            .get(slot)
            .and_then(Option::as_ref)
            .ok_or_else(|| runtime_error("Variable is uninitialized"))?;
        for step in steps {
            value = match (step, value) {
                (Ok(index), RuntimeValue::Array(items)) => items
                    .get(*index)
                    .ok_or_else(|| runtime_error("Array index is out of bounds"))?,
                (Err(field), RuntimeValue::Record(_, values)) => values
                    .get(*field)
                    .ok_or_else(|| runtime_error("Expected a struct value"))?,
                // The compiler admits indexes only on arrays and fields only on structs.
                (Ok(_), _) => return Err(runtime_error("Expected array")),
                (Err(_), _) => return Err(runtime_error("Expected a struct value")),
            };
        }
        Ok(value)
    }
    fn checked(&self, value: RuntimeValue) -> Result<RuntimeValue, Diagnostic> {
        if value.bytes() > self.limits.storage {
            return Err(Self::limit(format!(
                "Expression value exceeds {} bytes",
                self.limits.storage
            )));
        }
        Ok(value)
    }
    fn resolve(&mut self, e: &Expression) -> Result<RuntimeValue, Diagnostic> {
        if matches!(
            e.node,
            ExpressionNode::Index(..) | ExpressionNode::Field(..)
        ) {
            if let Some(value) = self.resolve_place(e)? {
                return self.checked(value);
            }
        }
        let value = match &e.node {
            ExpressionNode::Literal(v) => v.clone(),
            ExpressionNode::NewStruct(info) => new_record(info),
            ExpressionNode::Field(receiver, index) => match self.resolve(receiver)? {
                RuntimeValue::Record(_, mut values) if *index < values.len() => {
                    values.swap_remove(*index)
                }
                _ => return Err(runtime_error("Expected a struct value")),
            },
            ExpressionNode::Slot(slot) => self
                .bindings
                .get(*slot)
                .and_then(Option::as_ref)
                .cloned()
                .ok_or_else(|| runtime_error("Variable is uninitialized"))?,
            ExpressionNode::Array(items) => {
                let mut values = Vec::new();
                let mut bytes = 0usize;
                for item in items {
                    let value = self.resolve(item)?;
                    bytes = bytes.saturating_add(value.bytes()).saturating_add(32);
                    if bytes > self.limits.storage {
                        return Err(Self::limit(format!(
                            "Array value exceeds {} bytes",
                            self.limits.storage
                        )));
                    }
                    values.push(value);
                }
                RuntimeValue::Array(values)
            }
            ExpressionNode::Index(array, index) => {
                let array = self.resolve(array)?;
                let index = self.resolve(index)?.integer()?;
                let RuntimeValue::Array(items) = array else {
                    return Err(runtime_error("Expected array"));
                };
                let index =
                    usize::try_from(index).map_err(|_| runtime_error("Array index is negative"))?;
                items
                    .get(index)
                    .cloned()
                    .ok_or_else(|| runtime_error("Array index is out of bounds"))?
            }
            ExpressionNode::Member { receiver, op, args } => self.member(receiver, *op, args)?,
            ExpressionNode::Function(name, args) => {
                let values = args
                    .iter()
                    .map(|a| self.resolve(a))
                    .collect::<Result<Vec<_>, _>>()?;
                functions::call(name, values)?
            }
            ExpressionNode::Unary(op, expr) => {
                let value = self.resolve(expr)?;
                match op.as_str() {
                    "~" => RuntimeValue::Int(!value.integer()?),
                    "!" => RuntimeValue::Bool(!value.boolean()?),
                    "-" if expr.ty == Type::Int => RuntimeValue::Int(
                        value
                            .integer()?
                            .checked_neg()
                            .ok_or_else(|| runtime_error("Integer negation overflow"))?,
                    ),
                    "-" => finite(-value.number()?)?,
                    _ => return Err(runtime_error("Unknown unary operator")),
                }
            }
            ExpressionNode::Binary(left, op, right) => {
                let lhs = self.resolve(left)?;
                if op == "&&" && !lhs.boolean()? {
                    RuntimeValue::Bool(false)
                } else if op == "||" && lhs.boolean()? {
                    RuntimeValue::Bool(true)
                } else {
                    let rhs = self.resolve(right)?;
                    binary(lhs, op, rhs, &left.ty)?
                }
            }
            ExpressionNode::Walk(root, kind) => {
                let root = match self.resolve(root)? {
                    RuntimeValue::Str(id) | RuntimeValue::Block(id) => id,
                    _ => return Err(runtime_error("walk root must be a block handle or id")),
                };
                self.count_call()?;
                let ids = self.doc.walk(
                    self.env.registry,
                    &root,
                    kind,
                    WalkLimits {
                        visits: self.limits.walk_visits,
                        edges: self.limits.walk_edges,
                        depth: self.limits.walk_depth,
                    },
                )?;
                RuntimeValue::Array(ids.into_iter().map(RuntimeValue::Block).collect())
            }
        };
        self.checked(value)
    }
    fn count_call(&mut self) -> Result<(), Diagnostic> {
        if self.calls >= self.limits.calls {
            return Err(Self::limit(format!(
                "Script exceeds {} function calls and walks",
                self.limits.calls
            )));
        }
        self.calls += 1;
        Ok(())
    }
    /// Runs a handle member; after `Rename`, every handle the script holds follows the block.
    fn member(
        &mut self,
        receiver: &Expression,
        op: Op,
        args: &[Expression],
    ) -> Result<RuntimeValue, Diagnostic> {
        let receiver = self.resolve(receiver)?;
        let args = args
            .iter()
            .map(|a| self.resolve(a))
            .collect::<Result<Vec<_>, _>>()?;
        let (value, renamed) = self.doc.call(self.env.registry, op, &receiver, args)?;
        if let Some((from, to)) = renamed {
            self.retarget(&from, &to);
        }
        Ok(value)
    }
    fn retarget(&mut self, from: &str, to: &str) {
        for value in self.bindings.iter_mut().flatten() {
            value.retarget(from, to);
        }
        for frame in &mut self.stack {
            match frame {
                Frame::Loop { values, bytes, .. } => {
                    for value in values.iter_mut() {
                        value.retarget(from, to);
                    }
                    *bytes = collection_bytes(values);
                }
                Frame::Call { caller, bytes, .. } => {
                    for value in caller.iter_mut().flatten() {
                        value.retarget(from, to);
                    }
                    *bytes = caller.iter().flatten().map(RuntimeValue::bytes).sum();
                }
                Frame::Body { .. } => {}
            }
        }
    }
    /// Calls a registered function: one step, counted against the call budget; its result
    /// is a `json` value counted against storage like any other.
    fn register(
        &mut self,
        name: &str,
        args: &[(String, Expression)],
    ) -> Result<RuntimeValue, Diagnostic> {
        let mut map = serde_json::Map::new();
        for (param, value) in args {
            map.insert(param.clone(), self.resolve(value)?.to_json()?);
        }
        self.count_call()?;
        let view = crate::DocView {
            path: &self.doc.path,
            acf: &self.doc.acf,
            generation: self.doc.generation,
        };
        let result = self
            .env
            .functions
            .call_on(name, map, view)
            .map_err(|e| error("script.function", format!("{name}: {e}")))?;
        let incomplete = |v: &serde_json::Value| {
            v.get("truncated") == Some(&serde_json::Value::Bool(true))
                || v.get("complete") == Some(&serde_json::Value::Bool(false))
        };
        self.reads.push(ReadRecord {
            function: name.to_owned(),
            generation: self.doc.generation,
            complete: !incomplete(&result),
        });
        functions::json_value(result)
    }

    pub fn tick(&mut self) -> Result<(), Diagnostic> {
        if self.steps >= self.limits.steps {
            return Err(Self::limit(format!(
                "Script exceeds {} VM steps",
                self.limits.steps
            )));
        }
        if let Some(time) = self.limits.time {
            if self.started.elapsed() > time {
                return Err(Self::limit(format!(
                    "Script exceeds {} ms",
                    time.as_millis()
                )));
            }
        }
        self.steps += 1;
        match self.stack.pop().expect("step checks stack") {
            Frame::Body {
                instructions,
                index,
            } => {
                if index >= instructions.len() {
                    return Ok(());
                }
                let instruction = instructions[index].clone();
                self.stack.push(Frame::Body {
                    instructions,
                    index: index + 1,
                });
                self.execute(instruction)?;
            }
            // The function's body ended without `return`.
            Frame::Call {
                function, caller, ..
            } => {
                if function.returns.is_some() {
                    return Err(runtime_error(format!(
                        "Function {} ended without returning a value",
                        function.name
                    )));
                }
                self.bindings = caller;
            }
            Frame::Loop {
                slot,
                values,
                index,
                body,
                bytes,
            } => {
                if index < values.len() {
                    self.bindings[slot] = Some(values[index].clone());
                    self.stack.push(Frame::Loop {
                        slot,
                        values,
                        index: index + 1,
                        body: body.clone(),
                        bytes,
                    });
                    self.stack.push(Frame::Body {
                        instructions: body,
                        index: 0,
                    });
                }
            }
        }
        self.check_storage()
    }

    fn execute(&mut self, instruction: Instruction) -> Result<(), Diagnostic> {
        match instruction {
            Instruction::Declare { slot, value } => {
                self.bindings[slot] = value.as_ref().map(|v| self.resolve(v)).transpose()?;
            }
            Instruction::Assign { slot, value } => {
                self.bindings[slot] = Some(self.resolve(&value)?);
            }
            Instruction::PathAssign { slot, steps, value } => {
                let value = self.resolve(&value)?;
                let mut indexes = Vec::with_capacity(steps.len());
                for step in &steps {
                    indexes.push(match step {
                        Step::Field(i) => Err(*i),
                        Step::Index(e) => Ok(usize::try_from(self.resolve(e)?.integer()?)
                            .map_err(|_| runtime_error("Array index is negative"))?),
                    });
                }
                let mut target = self.bindings[slot]
                    .as_mut()
                    .ok_or_else(|| runtime_error("Variable is uninitialized"))?;
                for step in indexes {
                    target = match (step, target) {
                        (Err(field), RuntimeValue::Record(_, values)) => values
                            .get_mut(field)
                            .ok_or_else(|| runtime_error("Struct field is missing"))?,
                        (Ok(index), RuntimeValue::Array(values)) => values
                            .get_mut(index)
                            .ok_or_else(|| runtime_error("Array index is out of bounds"))?,
                        _ => return Err(runtime_error("Assignment path does not match its value")),
                    };
                }
                *target = value;
            }
            Instruction::IndexAssign { slot, index, value } => {
                let index = usize::try_from(self.resolve(&index)?.integer()?)
                    .map_err(|_| runtime_error("Array index is negative"))?;
                let value = self.resolve(&value)?;
                let Some(RuntimeValue::Array(values)) = &mut self.bindings[slot] else {
                    return Err(runtime_error("Array is uninitialized"));
                };
                let target = values
                    .get_mut(index)
                    .ok_or_else(|| runtime_error("Array index is out of bounds"))?;
                *target = value;
            }
            Instruction::Member { receiver, op, args } => {
                self.member(&receiver, op, &args)?;
            }
            Instruction::Register { name, args, result } => {
                let value = self.register(&name, &args)?;
                self.bindings[result] = Some(value);
            }
            Instruction::Fail(message) => {
                let message = self.resolve(&message)?;
                return Err(error(
                    "script.failed",
                    message.text().unwrap_or_default().to_string(),
                ));
            }
            Instruction::Report(value) => {
                let value = self.resolve(&value)?;
                self.report(value)?;
            }
            Instruction::SetInput { input, value } => {
                let value = self.resolve(&value)?;
                self.configured.retain(|(name, _)| *name != input);
                self.configured.push((input, value));
            }
            Instruction::Choices {
                input,
                values,
                labels,
            } => {
                let texts = |value: RuntimeValue| -> Result<Vec<String>, Diagnostic> {
                    match value {
                        RuntimeValue::Array(items) if items.len() <= 1000 => items
                            .into_iter()
                            .map(|v| v.text().map(str::to_owned))
                            .collect(),
                        _ => Err(runtime_error("choices takes at most 1000 strings")),
                    }
                };
                let values = texts(self.resolve(&values)?)?;
                let labels = match labels {
                    Some(labels) => texts(self.resolve(&labels)?)?,
                    None => Vec::new(),
                };
                self.choices.retain(|(name, _, _)| *name != input);
                self.choices.push((input, values, labels));
            }
            Instruction::Invoke {
                function,
                args,
                result,
            } => {
                let depth = self
                    .stack
                    .iter()
                    .filter(|f| matches!(f, Frame::Call { .. }))
                    .count();
                if depth >= compiler::MAX_CALL_DEPTH {
                    return Err(Self::limit(format!(
                        "Function calls nest deeper than {}",
                        compiler::MAX_CALL_DEPTH
                    )));
                }
                let mut frame = vec![None; function.slots];
                for (slot, arg) in args.iter().enumerate() {
                    frame[slot] = Some(self.resolve(arg)?);
                }
                let caller = std::mem::replace(&mut self.bindings, frame);
                let bytes = caller.iter().flatten().map(RuntimeValue::bytes).sum();
                let body = function.body.clone();
                self.stack.push(Frame::Call {
                    function,
                    caller,
                    result,
                    bytes,
                });
                self.stack.push(Frame::Body {
                    instructions: body,
                    index: 0,
                });
            }
            Instruction::Return(value) => {
                let value = value.as_ref().map(|v| self.resolve(v)).transpose()?;
                // Leave the function's loops and branches, then its call.
                while let Some(frame) = self.stack.pop() {
                    if let Frame::Call { caller, result, .. } = frame {
                        self.bindings = caller;
                        if let (Some(slot), Some(value)) = (result, value) {
                            self.bindings[slot] = Some(value);
                        }
                        break;
                    }
                }
            }
            Instruction::For { slot, source, body } => {
                let RuntimeValue::Array(values) = self.resolve(&source)? else {
                    return Err(runtime_error("For requires an array"));
                };
                let bytes = collection_bytes(&values);
                self.stack.push(Frame::Loop {
                    slot,
                    values,
                    index: 0,
                    body,
                    bytes,
                });
            }
            Instruction::If {
                condition,
                then_body,
                else_body,
            } => {
                let instructions = if self.resolve(&condition)?.boolean()? {
                    then_body
                } else {
                    else_body
                };
                self.stack.push(Frame::Body {
                    instructions,
                    index: 0,
                });
            }
        }
        Ok(())
    }

    fn check_storage(&self) -> Result<(), Diagnostic> {
        let binding_bytes: usize = self
            .bindings
            .iter()
            .flatten()
            .map(RuntimeValue::bytes)
            .sum();
        let loop_bytes: usize = self
            .stack
            .iter()
            .filter_map(|f| match f {
                // Callers' variables wait on the stack while their functions run.
                Frame::Loop { bytes, .. } | Frame::Call { bytes, .. } => Some(*bytes),
                _ => None,
            })
            .sum();
        if binding_bytes + loop_bytes > self.limits.storage {
            return Err(Self::limit(format!(
                "Script variable and loop storage exceeds {} bytes",
                self.limits.storage
            )));
        }
        Ok(())
    }
}

fn finite(value: f64) -> Result<RuntimeValue, Diagnostic> {
    if !value.is_finite() {
        Err(runtime_error("Floating-point result must be finite"))
    } else {
        Ok(RuntimeValue::Float(value))
    }
}

/// A binary operator on two values; `ty` is the left operand's type.
pub(crate) fn binary(
    a: RuntimeValue,
    op: &str,
    b: RuntimeValue,
    ty: &Type,
) -> Result<RuntimeValue, Diagnostic> {
    if op == "==" || op == "!=" {
        let equal = a == b;
        return Ok(RuntimeValue::Bool(if op == "==" { equal } else { !equal }));
    }
    if op == "&&" || op == "||" {
        return Ok(RuntimeValue::Bool(if op == "&&" {
            a.boolean()? && b.boolean()?
        } else {
            a.boolean()? || b.boolean()?
        }));
    }
    if *ty == Type::String && op == "+" {
        let (RuntimeValue::Str(mut a), RuntimeValue::Str(b)) = (a, b) else {
            return Err(runtime_error("Expected string"));
        };
        if a.len() + b.len() > 1024 * 1024 {
            return Err(error("script.limit", "String exceeds 1 MiB"));
        }
        a.push_str(&b);
        return Ok(RuntimeValue::Str(a));
    }
    if *ty == Type::Int {
        let a = a.integer()?;
        let b = b.integer()?;
        if ["<", "<=", ">", ">="].contains(&op) {
            return Ok(RuntimeValue::Bool(match op {
                "<" => a < b,
                "<=" => a <= b,
                ">" => a > b,
                _ => a >= b,
            }));
        }
        if op == "<<" || op == ">>" {
            if !(0..64).contains(&b) {
                return Err(runtime_error("Shift amount must be 0..63"));
            }
            return Ok(RuntimeValue::Int(if op == "<<" {
                ((a as u64) << b) as i64
            } else {
                a >> b
            }));
        }
        let result = match op {
            "+" => a.checked_add(b),
            "-" => a.checked_sub(b),
            "*" => a.checked_mul(b),
            "/" => a.checked_div(b),
            "%" => a.checked_rem(b),
            "&" => Some(a & b),
            "|" => Some(a | b),
            "^" => Some(a ^ b),
            _ => None,
        }
        .ok_or_else(|| runtime_error("Integer arithmetic overflow or division by zero"))?;
        Ok(RuntimeValue::Int(result))
    } else {
        let a = a.number()?;
        let b = b.number()?;
        if ["<", "<=", ">", ">="].contains(&op) {
            return Ok(RuntimeValue::Bool(match op {
                "<" => a < b,
                "<=" => a <= b,
                ">" => a > b,
                _ => a >= b,
            }));
        }
        finite(match op {
            "+" => a + b,
            "-" => a - b,
            "*" => a * b,
            "/" => a / b,
            "%" => a % b,
            _ => return Err(runtime_error("Unknown arithmetic operator")),
        })
    }
}

/// An empty ACF: what `Scope Run` scripts and configuration handlers run on.
pub fn scratch() -> ConceptFile {
    ConceptFile {
        schema_version: ACF_SCHEMA_VERSION,
        roots: Vec::new(),
        blocks: Vec::new(),
    }
}

/// Binds `arguments` to the inputs of `program` (checking they were bound for this schema)
/// and compiles it: the program's code and its input values.
fn prepare(
    source: &str,
    arguments: &Arguments,
    env: &Env,
) -> Result<(compiler::Compiled, Vec<RuntimeValue>), Diagnostic> {
    let program = parser::parse(source)?;
    let metadata = inputs::metadata(&program)?;
    if metadata.schema_fingerprint != arguments.schema_fingerprint {
        return Err(error(
            "script.arguments-stale",
            "The arguments were bound for another version of the script's inputs; bind them again",
        ));
    }
    let (_, values) = inputs::bind(&metadata, arguments.values.clone())?;
    let compiled = compile(program, &Linker::new(env))?;
    Ok((compiled, values))
}

/// Problems as identities (rule, subject, message), with the run's renames applied to subjects
/// and messages, so a problem that only followed a renamed block keeps its identity.
pub fn problem_identities(
    problems: &[pw_core::registry::Diagnostic],
    renames: &[(String, String)],
) -> std::collections::HashSet<(&'static str, String, String)> {
    let rename = |text: &str| {
        let mut t = text.to_owned();
        for (from, to) in renames {
            if t == *from {
                t = to.clone();
            } else {
                t = t.replace(&format!("`{from}`"), &format!("`{to}`"));
            }
        }
        t
    };
    problems
        .iter()
        .map(|d| (d.rule, rename(&d.subject), rename(&d.message)))
        .collect()
}

/// Runs `source` with `arguments` (from [`crate::bind_arguments`]) over `target`. Never
/// touches disk: the result carries the candidate, and the caller admits it. An invalid
/// script loads nothing; a failed, cancelled or invalid run returns the document unchanged.
/// A changed candidate must have no block-model problem the original did not have, compared
/// by identity with renames applied (`script.invalid-candidate`).
pub fn run(
    source: &str,
    arguments: &Arguments,
    target: Target,
    env: &Env,
    limits: &Limits,
    cancel: &AtomicBool,
) -> RunResult {
    let (acf, path, selected, all, scratch_target) = match target {
        Target::Blocks {
            acf,
            path,
            selected,
        } => (acf, path, selected, false, false),
        Target::File {
            acf,
            path,
            selected,
        } => {
            let all = selected.is_empty();
            (acf, path, selected, all, false)
        }
        Target::Scratch => (scratch(), String::new(), Vec::new(), false, true),
    };
    let mut result = RunResult {
        candidate: acf,
        changed: false,
        reads: Vec::new(),
        renames: Vec::new(),
        recreated: Vec::new(),
        reports: Vec::new(),
        reports_dropped: 0,
        error: None,
        steps: 0,
        calls: 0,
    };
    let (compiled, values) = match prepare(source, arguments, env) {
        Ok(prepared) => prepared,
        Err(d) => {
            result.error = Some(d);
            return result;
        }
    };
    if compiled.scope == parser::Scope::Run && !scratch_target {
        result.error = Some(error(
            "script.target",
            "A Scope Run script runs once on a scratch document (Target::Scratch)",
        ));
        return result;
    }
    if cancel.load(Ordering::Relaxed) {
        result.error = Some(error("script.cancelled", "The script run was cancelled"));
        return result;
    }
    let base = result.candidate.clone();
    let selected = if all {
        base.blocks.iter().map(|b| b.id.clone()).collect()
    } else {
        selected
    };
    let doc = Document::new(result.candidate.clone(), path, selected, limits.edit_bytes);
    let mut bindings = vec![None; compiled.slots];
    for (index, value) in values.into_iter().enumerate() {
        bindings[index + 1] = Some(value);
    }
    let frame = match compiled.scope {
        parser::Scope::Block => {
            if doc.selected.len() > 10_000 {
                result.error = Some(error(
                    "script.limit",
                    "Scope collection exceeds 10000 blocks",
                ));
                return result;
            }
            let values: Vec<RuntimeValue> = doc
                .selected
                .iter()
                .cloned()
                .map(RuntimeValue::Block)
                .collect();
            Frame::Loop {
                slot: 0,
                bytes: collection_bytes(&values),
                values,
                index: 0,
                body: compiled.body,
            }
        }
        _ => {
            bindings[0] = Some(RuntimeValue::File);
            Frame::Body {
                instructions: compiled.body,
                index: 0,
            }
        }
    };
    let mut script = Script::new(env, limits, doc, frame, bindings);
    let outcome = script.finish(cancel);
    result.steps = script.steps;
    result.calls = script.calls;
    result.reports = std::mem::take(&mut script.reports);
    result.reports_dropped = script.reports_dropped;
    result.reads = std::mem::take(&mut script.reads);
    result.renames = std::mem::take(&mut script.doc.renames);
    result.recreated = std::mem::take(&mut script.doc.recreated);
    if let Err(d) = outcome {
        result.error = Some(d);
        return result;
    }
    let candidate = script.doc.acf;
    if candidate == base {
        return result;
    }
    // A problem the candidate has that the original did not is new (S0: compared by identity,
    // rule, subject and message, with renames applied to the original's, so trading one
    // problem for another of the same rule is caught).
    let before = problem_identities(&base.validate(env.registry), &result.renames);
    let after = candidate.validate(env.registry);
    if let Some(d) = after
        .iter()
        .find(|d| !before.contains(&(d.rule, d.subject.clone(), d.message.clone())))
    {
        result.error = Some(error(
            "script.invalid-candidate",
            format!("{} {}: {}", d.rule, d.subject, d.message),
        ));
        return result;
    }
    result.candidate = candidate;
    result.changed = true;
    result
}

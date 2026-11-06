//! The bounded VM (Nif Kit `scripts.rs`). One job steps over a private candidate of one ACF; it
//! never touches disk. Every step checks the cancel flag and the job's budgets: steps, storage,
//! calls, walks, reports, edits, function input and output, and time. [`crate::schedule`] runs
//! the jobs.
use serde::Serialize;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pw_core::acf::{ConceptFile, ACF_SCHEMA_VERSION};

use crate::compiler::{
    self, CallFacts, Expression, ExpressionNode, Function, Instruction, Step, StructInfo,
};
use crate::console::{Counts, Message, Outcome, Severity};
use crate::document::{Document, Op, WalkLimits};
use crate::parser::Type;
use crate::schedule::Aggregate;
use crate::value::{runtime_error, RuntimeValue};
use crate::{error, functions, Diagnostic, Effect, Env, HandleRole};

/// What a run works on. `Blocks` and `File` are a copy of one ACF of the Work Space with its
/// path and selected blocks; `Scratch` is an empty document, for `Scope Run` scripts.
#[derive(Debug, Clone)]
pub enum Target {
    /// The selected blocks of an ACF: a `Scope Block` script has one job per selected block, a
    /// `Scope File` script one job with `SelectedBlocks` = these blocks.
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
    /// A whole ACF already in rows, or `selected` of it. Nothing makes a draft until a write or a
    /// registered function needs one, and a run that changes nothing never does.
    Rows {
        doc: Arc<pw_core::document::Document>,
        path: String,
        selected: Vec<String>,
        /// `Scope File`'s capture: empty `selected` is every block.
        file: bool,
    },
    /// An empty scratch document (path `""`).
    Scratch,
}

/// A job's budgets (Nif Kit's limits), and in [`Limits::run`] what all a run's jobs may spend
/// together. Exceeding one stops that job with `script.limit`.
#[derive(Debug, Clone)]
pub struct Limits {
    /// VM steps per job.
    pub steps: u32,
    /// Registered function calls and walks per job.
    pub calls: u32,
    /// Variable and loop storage, and any one expression value, in bytes.
    pub storage: usize,
    /// `walk` visits, edges and depth.
    pub walk_visits: usize,
    pub walk_edges: usize,
    pub walk_depth: usize,
    /// Console lines a document keeps; later lines are counted in `reports_dropped`.
    pub report_lines: usize,
    /// Bytes the run's edits may write into the candidate.
    pub edit_bytes: usize,
    /// Cumulative input, and output, of a job's registered function calls, in bytes each.
    pub io_bytes: usize,
    /// `execute` calls per job, apart from `calls`: a tool's run isn't the script's work.
    pub execute_calls: u32,
    /// Wall-clock time per job, checked before every step and when a call returns; the time a
    /// job waits for an `execute` function isn't the script's work and doesn't count. A call
    /// in this process can't be interrupted: a worker's deadline is `pw-run`'s.
    pub time: Option<Duration>,
    /// What all of a run's jobs may spend together.
    pub run: Aggregate,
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
            io_bytes: 64 * 1024 * 1024,
            execute_calls: 10_000,
            time: Some(Duration::from_secs(300)),
            run: Aggregate::default(),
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
    /// Preview reached this `execute` call and didn't make it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skipped: bool,
    /// It came after a skipped call, so a real run might never reach it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub conditional: bool,
    pub line: u32,
}

/// A document a `Scope Run` script emitted, for the host to keep.
#[derive(Debug, Clone, PartialEq)]
pub struct EmittedDocument {
    /// Its file name, ending in `.acf`.
    pub name: String,
    pub acf: ConceptFile,
}

/// What a run produced for one document: the candidate (the target's document unchanged when it
/// failed), whether it changed, its console and the first error.
#[derive(Debug, Clone)]
pub struct RunResult {
    pub candidate: ConceptFile,
    pub changed: bool,
    /// Registered-function calls, in order (read dependencies): the first of them, and every
    /// incomplete one up to the same bound.
    pub reads: Vec<ReadRecord>,
    /// Renames, in order: `(from, to)`.
    pub renames: Vec<(String, String)>,
    /// Ids removed and created again during the run.
    pub recreated: Vec<String>,
    /// Console messages in captured job order, at most [`Limits::report_lines`]; kept on
    /// failure too.
    pub messages: Vec<Message>,
    pub reports_dropped: usize,
    /// Every message, whether a line was kept for it or not.
    pub counts: Counts,
    pub error: Option<Diagnostic>,
    /// The document's one outcome: its jobs', and whether its candidate was refused.
    pub outcome: Outcome,
    /// Its jobs, in captured order.
    pub jobs: Vec<crate::console::JobRecord>,
    /// `(suite, root)` of everything its jobs started.
    pub started: BTreeSet<(String, String)>,
    pub outputs: Vec<EmittedDocument>,
    pub steps: u64,
    pub calls: u64,
}

impl RunResult {
    /// The console's lines as text.
    pub fn reports(&self) -> Vec<String> {
        self.messages.iter().map(|m| m.text.clone()).collect()
    }
}

/// Report lines one job may write at all (kept or dropped), each at most 16 KiB, 1 MiB in total.
const MAX_REPORTS: usize = 10_000;
const MAX_REPORT_LINE: usize = 16 * 1024;
const MAX_REPORT_BYTES: usize = 1024 * 1024;
/// A Cancel that never fires, for a script nothing can cancel.
static NEVER: AtomicBool = AtomicBool::new(false);
/// Function calls a job records at most, and what one holds, roughly.
const MAX_READS: usize = 1000;
const READ_RECORD_BYTES: usize = 128;
/// A run's emitted documents, and their encoded bytes.
const MAX_OUTPUTS: usize = 16;
pub(crate) const MAX_OUTPUT_BYTES: usize = 64 * 1024 * 1024;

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

/// A job's console: the lines it keeps within its share, and what it wrote.
#[derive(Default)]
pub(crate) struct Console {
    pub messages: Vec<Message>,
    pub dropped: usize,
    pub counts: Counts,
    written_lines: usize,
    written_bytes: usize,
    kept_bytes: usize,
}

/// What a job ran under, beyond its budgets.
#[derive(Clone, Copy, Default)]
pub(crate) struct JobContext {
    /// Preview: `execute` functions aren't called.
    pub preview: bool,
    /// When the run's wall clock runs out.
    pub deadline: Option<Instant>,
    /// `emit` belongs to a `Scope Run` job.
    pub scratch: bool,
    /// Console bytes this job may keep: its share of the run's.
    pub keep_bytes: usize,
}

impl JobContext {
    /// Call records this job may keep, within the same share.
    fn keep_reads(&self) -> usize {
        (self.keep_bytes / READ_RECORD_BYTES).clamp(16, MAX_READS)
    }
}

/// One job's script over its document.
pub(crate) struct Script<'a> {
    env: &'a Env<'a>,
    limits: &'a Limits,
    pub doc: &'a mut Document,
    pub stack: Vec<Frame>,
    bindings: Vec<Option<RuntimeValue>>,
    pub steps: u32,
    pub calls: u32,
    pub console: Console,
    /// `set(Input, value)` in a configuration handler, in order.
    pub configured: Vec<(String, RuntimeValue)>,
    /// `choices(Input, values, labels)` in a configuration handler.
    pub choices: Vec<(String, Vec<String>, Vec<String>)>,
    /// Registered-function calls, in order.
    pub reads: Vec<ReadRecord>,
    /// `pass()` ran.
    pub passed: bool,
    /// Handles started and not waited for.
    pub open: BTreeSet<String>,
    /// `(suite, root)` of what it started.
    pub suites: BTreeSet<(String, String)>,
    /// The run's Cancel, for a call that blocks; `None` where nothing can cancel.
    pub cancel: Option<&'a AtomicBool>,
    execute_calls: u32,
    /// A preview skipped a call, so what follows is conditional.
    pub conditional: bool,
    pub outputs: Vec<EmittedDocument>,
    output_bytes: usize,
    pub context: JobContext,
    /// What the outermost function returned, when a function runs on its own.
    pub returned: Option<serde_json::Value>,
    line: u32,
    io_in: usize,
    io_out: usize,
    started: Instant,
    /// Time spent waiting for what a script started: not the script's work.
    waited: Duration,
}

impl<'a> Script<'a> {
    pub fn new(
        env: &'a Env<'a>,
        limits: &'a Limits,
        doc: &'a mut Document,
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
            console: Console::default(),
            configured: Vec::new(),
            choices: Vec::new(),
            reads: Vec::new(),
            passed: false,
            open: BTreeSet::new(),
            suites: BTreeSet::new(),
            cancel: None,
            execute_calls: 0,
            conditional: false,
            outputs: Vec::new(),
            output_bytes: 0,
            context: JobContext {
                keep_bytes: MAX_REPORT_BYTES,
                ..JobContext::default()
            },
            returned: None,
            line: 0,
            io_in: 0,
            io_out: 0,
            started: Instant::now(),
            waited: Duration::ZERO,
        }
    }

    /// Steps the script to its end, checking `cancel` before every step. An error says the line
    /// it stopped on.
    pub fn finish(&mut self, cancel: &AtomicBool) -> Result<(), Diagnostic> {
        let run = (|| {
            while !self.stack.is_empty() {
                if cancel.load(Ordering::Relaxed) {
                    return Err(error("script.cancelled", "The script run was cancelled"));
                }
                self.tick()?;
            }
            Ok(())
        })();
        run.map_err(|mut d| {
            if self.line > 0 {
                d.line.get_or_insert(self.line);
            }
            d
        })
    }

    /// `where`: whether `this` is an entry of the captured scope. Reads only; spends no step.
    pub fn accepts(
        &mut self,
        condition: &Expression,
        this: RuntimeValue,
    ) -> Result<bool, Diagnostic> {
        self.bindings[0] = Some(this);
        self.resolve(condition)?.boolean()
    }

    /// The value of `expression` here.
    pub fn evaluate(&mut self, expression: &Expression) -> Result<RuntimeValue, Diagnostic> {
        self.resolve(expression)
    }
    /// The frame's variables, for a function run on its own.
    pub fn bind(&mut self, bindings: Vec<Option<RuntimeValue>>) {
        self.bindings = bindings;
    }

    /// How the job ended, from what happened to it.
    pub fn outcome(&self, stop: Option<&Diagnostic>) -> Outcome {
        Outcome::of_job(
            stop,
            self.console.counts.errors,
            self.passed,
            self.open.len(),
            self.conditional,
        )
    }

    fn limit(message: impl Into<String>) -> Diagnostic {
        error("script.limit", message)
    }

    /// Writes a console message. It's counted first, so whatever the cap keeps, the count holds.
    fn report(&mut self, severity: Severity, value: RuntimeValue) -> Result<(), Diagnostic> {
        match severity {
            Severity::Info => self.console.counts.info += 1,
            Severity::Warning => self.console.counts.warnings += 1,
            Severity::Error => self.console.counts.errors += 1,
        }
        let mut line = functions::display(&value)?;
        if line.len() > MAX_REPORT_LINE {
            let mut end = MAX_REPORT_LINE;
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            line.truncate(end);
        }
        let console = &mut self.console;
        if console.written_lines >= MAX_REPORTS
            || console.written_bytes + line.len() > MAX_REPORT_BYTES
        {
            return Err(Self::limit("Reports exceed 10000 lines or 1 MiB"));
        }
        console.written_lines += 1;
        console.written_bytes += line.len();
        if console.messages.len() < self.limits.report_lines
            && console.kept_bytes + line.len() <= self.context.keep_bytes
        {
            console.kept_bytes += line.len();
            console.messages.push(Message {
                severity,
                text: line,
                line: (self.line > 0).then_some(self.line),
                job: None,
            });
        } else {
            console.dropped += 1;
        }
        Ok(())
    }

    /// `emit`: the scratch document as it is now, validated, kept as an output.
    fn emit(&mut self, name: &str) -> Result<(), Diagnostic> {
        if !self.context.scratch {
            return Err(runtime_error("emit belongs to Scope Run"));
        }
        let bad = name.is_empty()
            || name.len() > 256
            || name.chars().any(|c| "/\\:".contains(c) || c.is_control())
            || name == "."
            || name == "..";
        if bad {
            return Err(runtime_error(format!(
                "emit: {name:?} is 1 to 256 bytes with no path separators, colons or control characters"
            )));
        }
        let name = if name.ends_with(".acf") {
            name.to_owned()
        } else {
            format!("{name}.acf")
        };
        if self.outputs.iter().any(|o| o.name == name) {
            return Err(runtime_error(format!("emit: {name} was already emitted")));
        }
        if self.outputs.len() >= MAX_OUTPUTS {
            return Err(Self::limit(format!(
                "A run emits at most {MAX_OUTPUTS} documents"
            )));
        }
        let acf = self.doc.view()?.clone();
        if let Some(d) = acf.validate(self.env.registry).first() {
            return Err(error(
                "script.invalid-candidate",
                format!("{name}: {} {}: {}", d.rule, d.subject, d.message),
            ));
        }
        let bytes = serde_json::to_string(&acf).map_or(0, |t| t.len());
        self.output_bytes = self.output_bytes.saturating_add(bytes);
        if self.output_bytes > MAX_OUTPUT_BYTES {
            return Err(Self::limit("Emitted documents exceed 64 MiB"));
        }
        self.outputs.push(EmittedDocument { name, acf });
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
                if op == "??" {
                    if lhs == RuntimeValue::Null {
                        self.resolve(right)?
                    } else {
                        lhs
                    }
                } else if op == "&&" && !lhs.boolean()? {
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
    /// Records a call, keeping the first ones and every incomplete one within the bound.
    fn record(&mut self, function: &str, complete: bool, skipped: bool) {
        let record = ReadRecord {
            function: function.to_owned(),
            generation: self.doc.generation,
            complete,
            skipped,
            conditional: self.conditional && !skipped,
            line: self.line,
        };
        if self.reads.len() < self.context.keep_reads() {
            self.reads.push(record);
        } else if !complete && self.reads.iter().all(|r| r.complete) {
            // An incomplete read refuses a change, so one always stays.
            *self.reads.last_mut().expect("at least one record") = record;
        }
    }
    /// Charges a call's bytes against one direction of the job's budget.
    fn charge_io(&self, total: usize, what: &str) -> Result<usize, Diagnostic> {
        if total > self.limits.io_bytes {
            return Err(Self::limit(format!(
                "Function {what} exceeds {} bytes",
                self.limits.io_bytes
            )));
        }
        Ok(total)
    }
    /// Calls a registered function: one step, counted against the call budget; its result
    /// is a `json` value counted against storage like any other. A failed `execute` call is a
    /// result the script can read (`{ ok: false, error }`), so a gate can say what it couldn't
    /// run; preview makes no `execute` call at all, and what follows it is conditional.
    fn register(
        &mut self,
        name: &str,
        args: &[(String, Expression)],
        facts: &CallFacts,
    ) -> Result<RuntimeValue, Diagnostic> {
        let mut map = serde_json::Map::new();
        for (param, value) in args {
            map.insert(param.clone(), self.resolve(value)?.to_json()?);
        }
        let sent = serde_json::to_string(&map).map_or(0, |t| t.len());
        self.io_in = self.charge_io(self.io_in.saturating_add(sent), "input")?;
        let execute = facts.effect == Effect::Execute;
        if execute {
            if self.execute_calls >= self.limits.execute_calls {
                return Err(Self::limit(format!(
                    "Script exceeds {} execute calls",
                    self.limits.execute_calls
                )));
            }
            self.execute_calls += 1;
        } else {
            self.count_call()?;
        }
        if execute && self.context.preview {
            self.record(name, true, true);
            self.conditional = true;
            return Ok(RuntimeValue::Null);
        }
        let handle = map
            .get("handle")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        let view = crate::DocView {
            path: &self.doc.path,
            acf: self.doc.view()?,
            generation: self.doc.generation,
            cancel: self.cancel.unwrap_or(&NEVER),
        };
        let began = Instant::now();
        let answered = self.env.functions.call_on(name, map, view);
        if execute {
            self.waited += began.elapsed();
        }
        let result = match answered {
            Ok(result) => result,
            Err(e) if execute => serde_json::json!({ "ok": false, "error": e }),
            Err(e) => return Err(error("script.function", format!("{name}: {e}"))),
        };
        let received = serde_json::to_string(&result).map_or(0, |t| t.len());
        self.io_out = self.charge_io(self.io_out.saturating_add(received), "output")?;
        let incomplete = |v: &serde_json::Value| {
            v.get("truncated") == Some(&serde_json::Value::Bool(true))
                || v.get("complete") == Some(&serde_json::Value::Bool(false))
        };
        self.record(name, !incomplete(&result), false);
        match facts.handle {
            Some(HandleRole::Start) => {
                if let Some(h) = result.get("handle").and_then(serde_json::Value::as_str) {
                    self.open.insert(h.to_owned());
                }
                let text = |k: &str| result.get(k).and_then(serde_json::Value::as_str);
                if let (Some(suite), Some(root)) = (text("suite"), text("root")) {
                    self.suites.insert((suite.to_owned(), root.to_owned()));
                }
            }
            Some(role @ (HandleRole::Wait | HandleRole::Expect)) => {
                // A wait is the tool's time, not the script's work.
                self.steps = self.steps.saturating_sub(1);
                // Only an explicit answer closes a handle or satisfies an expectation.
                match result.get("lifecycle").and_then(serde_json::Value::as_str) {
                    Some("terminal") => {
                        if let Some(h) = &handle {
                            self.open.remove(h);
                        }
                        if role == HandleRole::Expect {
                            let matched = result.get("matched");
                            if matched == Some(&serde_json::Value::Bool(true)) {
                                self.console.counts.expected += 1;
                            } else {
                                let text = format!("{name}: the result isn't the one expected");
                                self.report(Severity::Error, RuntimeValue::Str(text))?;
                            }
                        }
                    }
                    Some("pending" | "cancelled") => {}
                    _ => {
                        let text = format!("{name}: it didn't say how the work ended");
                        self.report(Severity::Error, RuntimeValue::Str(text))?;
                    }
                }
            }
            None => {}
        }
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
            if self.started.elapsed().saturating_sub(self.waited) > time {
                return Err(Self::limit(format!(
                    "Script exceeds {} ms",
                    time.as_millis()
                )));
            }
        }
        if self.context.deadline.is_some_and(|d| Instant::now() > d) {
            return Err(Self::limit("The run's wall clock ran out"));
        }
        self.steps += 1;
        match self.stack.pop().expect("step checks stack") {
            Frame::Body {
                instructions,
                mut index,
            } => {
                while let Some(Instruction::Line(line)) = instructions.get(index) {
                    self.line = *line;
                    index += 1;
                }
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
            Instruction::Register {
                name,
                args,
                result,
                facts,
            } => {
                let value = self.register(&name, &args, &facts)?;
                self.bindings[result] = Some(value);
            }
            Instruction::Line(line) => self.line = line,
            Instruction::Pass => self.passed = true,
            Instruction::Emit(name) => {
                let name = self.resolve(&name)?;
                self.emit(name.text()?)?;
            }
            Instruction::Fail(message) => {
                let message = self.resolve(&message)?;
                return Err(error(
                    "script.failed",
                    message.text().unwrap_or_default().to_string(),
                ));
            }
            Instruction::Output(severity, value) => {
                let value = self.resolve(&value)?;
                self.report(severity, value)?;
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
                let mut value = value;
                while let Some(frame) = self.stack.pop() {
                    if let Frame::Call { caller, result, .. } = frame {
                        self.bindings = caller;
                        if let (Some(slot), Some(value)) = (result, value.take()) {
                            self.bindings[slot] = Some(value);
                        }
                        break;
                    }
                }
                // No caller: a function run on its own, returning to the host.
                if let Some(v) = value {
                    self.returned = Some(v.to_json()?);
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

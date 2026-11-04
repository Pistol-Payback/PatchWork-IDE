//! Scopes as jobs (Nif Kit `docs/specs/script-scope-scheduling.md`, ADR 0025 decision 14).
//! `Scope File` and `Scope Block` are the parallel boundaries; `Scope Run` is one job, and a
//! function runs inside its caller's. A job has its own VM state and a private candidate.
//!
//! The law: **a run's result doesn't depend on timing.** So everything a job may spend is fixed
//! before anything starts (its share of the run's budgets), work that can't be shown isolated
//! runs sequentially in captured order, and results come back in captured order, whichever
//! finished first. One worker gives the same result as many.
//!
//! - A file's candidate is private by construction, so file jobs need only their effects shown.
//! - Block jobs share a document. Those shown isolated ([`crate::access`]) copy only the block
//!   they change, and their changes compose once into one owning candidate, in captured order.
//!   The rest run in sequence on one candidate, each seeing the one before it, as Nif Kit's
//!   sequential fallback does; a job that fails is taken back out.
//! - One job's failure stops only that job. A document with a failed job publishes nothing.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use pw_core::acf::{Block, ConceptFile};
use serde::Serialize;

use crate::access;
use crate::catalogue::ALL;
use crate::compiler::{compile, Compiled, Linker};
use crate::console::{Counts, JobRecord, Message, Outcome};
use crate::document::{self, Document};
use crate::inputs::{self, Arguments};
use crate::parser;
use crate::value::RuntimeValue;
use crate::vm::{
    problem_identities, scratch, Console, EmittedDocument, Frame, JobContext, Limits, ReadRecord,
    RunResult, Script, Target,
};
use crate::{error, Diagnostic, Env};

/// What all of a run's jobs may spend together. Each is reserved before work starts: a job's
/// share is fixed from the number of jobs, so which job runs out doesn't depend on timing.
#[derive(Debug, Clone)]
pub struct Aggregate {
    /// Jobs at once, at most; a run's `jobs` option narrows it.
    pub concurrency: usize,
    pub steps: u64,
    pub calls: u64,
    pub execute_calls: u64,
    /// Bytes of candidates, VM storage and kept output held at once.
    pub memory: usize,
    /// Console bytes the run's jobs may keep.
    pub output_bytes: usize,
    pub wall_clock: Option<Duration>,
}

impl Default for Aggregate {
    fn default() -> Self {
        Aggregate {
            concurrency: 4,
            steps: 100_000_000,
            calls: 5_000_000,
            execute_calls: 100_000,
            memory: 1024 * 1024 * 1024,
            output_bytes: 64 * 1024 * 1024,
            wall_clock: Some(Duration::from_secs(3600)),
        }
    }
}

/// How a run is run.
#[derive(Clone, Copy)]
pub struct Options<'a> {
    pub limits: &'a Limits,
    pub cancel: &'a AtomicBool,
    /// Calls no `execute` function, and marks what follows one as conditional.
    pub preview: bool,
    /// Workers; 0 is `min(cores, Aggregate::concurrency)`.
    pub jobs: usize,
    /// Told after each job, from whichever worker ran it.
    pub progress: Option<&'a (dyn Fn(&Progress) + Sync)>,
    /// `(suite, root)` pairs the action requires: one never started leaves the run
    /// `inconclusive` (`run.required-covered`).
    pub requires: &'a [(String, String)],
    /// An `execute` action's `blockTypes`, which are authority at block scope: a selected block
    /// of another type refuses its document (`script.execute-scope`). `All` is any block.
    pub block_types: Option<&'a [String]>,
}

impl<'a> Options<'a> {
    pub fn new(limits: &'a Limits, cancel: &'a AtomicBool) -> Self {
        Options {
            limits,
            cancel,
            preview: false,
            jobs: 0,
            progress: None,
            requires: &[],
            block_types: None,
        }
    }
}

/// A run's progress. Aggregate only, so it says nothing that depends on completion order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub finished: usize,
    pub total: usize,
}

/// How a run was scheduled, and why not in parallel when it wasn't.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub workers: usize,
    pub jobs: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequential_because: Option<String>,
}

/// A run over its captured scope: one result per document, in captured order, and one outcome.
#[derive(Debug, Clone)]
pub struct Batch {
    pub documents: Vec<RunResult>,
    /// Required `(suite, root)` pairs nothing started.
    pub missing: Vec<(String, String)>,
    pub outcome: Outcome,
    pub schedule: Schedule,
}

/// One captured document, and the jobs it has.
struct Captured {
    base: Arc<ConceptFile>,
    index: Arc<HashMap<String, usize>>,
    path: String,
    selected: Arc<Vec<String>>,
    /// Block ids in `Scope Block`, or one empty id for a file's or a run's job.
    jobs: Vec<String>,
    /// Isolated jobs share `base`; otherwise they run in sequence on one candidate.
    isolated: bool,
    /// Whether the captured scope is the whole document.
    whole: bool,
    scratch: bool,
    /// Why it has no jobs: the capture itself failed.
    failed: Option<Diagnostic>,
    bytes: usize,
}

/// What one job left behind.
struct Finished {
    id: String,
    outcome: Outcome,
    stop: Option<Diagnostic>,
    steps: u32,
    calls: u32,
    console: Console,
    reads: Vec<ReadRecord>,
    outputs: Vec<EmittedDocument>,
    started: BTreeSet<(String, String)>,
    /// A shared job's changed blocks, by position.
    changes: BTreeMap<usize, Block>,
}

impl Finished {
    fn stopped(id: &str, d: Diagnostic) -> Finished {
        Finished {
            id: id.to_owned(),
            outcome: Outcome::of_job(Some(&d), 0, false, 0, false),
            stop: Some(d),
            steps: 0,
            calls: 0,
            console: Console::default(),
            reads: Vec::new(),
            outputs: Vec::new(),
            started: BTreeSet::new(),
            changes: BTreeMap::new(),
        }
    }
}

/// One document's jobs, as they came back.
enum Work {
    Isolated(Vec<Option<Finished>>),
    Sequence(Vec<Finished>, Option<ConceptFile>, Renamed),
}

/// What a sequence of jobs did to identities.
#[derive(Default)]
struct Renamed {
    renames: Vec<(String, String)>,
    recreated: Vec<String>,
}

/// An item of work: an isolated job, or a document's whole sequence of jobs.
#[derive(Clone, Copy)]
struct Item {
    document: usize,
    job: Option<usize>,
    /// Bytes reserved while it runs.
    bytes: usize,
}

/// What every job needs: fixed once, shared by reference.
struct Plan<'a> {
    compiled: Compiled,
    values: Vec<RuntimeValue>,
    env: &'a Env<'a>,
    /// A job's budgets, with its shares of the run's applied.
    limits: Limits,
    cancel: &'a AtomicBool,
    context: JobContext,
    progress: Option<&'a (dyn Fn(&Progress) + Sync)>,
    finished: AtomicUsize,
    total: usize,
}

/// Binds `arguments` to the inputs of `source` (checking they were bound for this schema) and
/// compiles it: the program's code and its input values.
fn prepare(
    source: &str,
    arguments: &Arguments,
    env: &Env,
) -> Result<(Compiled, Vec<RuntimeValue>), Diagnostic> {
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

/// A document's bytes in memory: its strings and values, and a block's bookkeeping. An estimate
/// of the payload, as Nif Kit's admission charges measured payload times one slack factor.
fn document_bytes(acf: &ConceptFile) -> usize {
    const PER_BLOCK: usize = 256;
    acf.blocks.iter().fold(0usize, |total, b| {
        let fields: usize = b
            .fields
            .iter()
            .map(|(k, v)| k.len() + v.to_string().len())
            .sum();
        let links: usize = b
            .links
            .iter()
            .map(|(l, ts)| l.len() + ts.iter().map(String::len).sum::<usize>())
            .sum();
        total
            .saturating_add(PER_BLOCK)
            .saturating_add(b.id.len() + b.ty.len())
            .saturating_add(fields + links)
    })
}

/// What a whole document holds while it runs: the shared base, its candidate and validation.
const DOCUMENT_SLACK: usize = 3;

/// One result for a document nothing ran on.
fn untouched(candidate: ConceptFile, d: Diagnostic) -> RunResult {
    RunResult {
        candidate,
        changed: false,
        reads: Vec::new(),
        renames: Vec::new(),
        recreated: Vec::new(),
        messages: Vec::new(),
        reports_dropped: 0,
        counts: Counts::default(),
        outcome: Outcome::of_job(Some(&d), 0, false, 0, false),
        error: Some(d),
        jobs: Vec::new(),
        started: BTreeSet::new(),
        outputs: Vec::new(),
        steps: 0,
        calls: 0,
    }
}

/// Runs `source` with `arguments` (from [`crate::bind_arguments`]) over one `target`.
pub fn run(
    source: &str,
    arguments: &Arguments,
    target: Target,
    env: &Env,
    limits: &Limits,
    cancel: &AtomicBool,
) -> RunResult {
    run_batch(
        source,
        arguments,
        vec![target],
        env,
        Options::new(limits, cancel),
    )
    .documents
    .pop()
    .expect("one result per target")
}

/// Runs `source` with `arguments` over the captured `targets`. Never touches disk: each result
/// carries its candidate, and the caller admits it. An invalid script loads nothing; a failed,
/// cancelled or invalid document comes back unchanged. A changed candidate must have no
/// block-model problem the original did not have, compared by identity with renames applied
/// (`script.invalid-candidate`).
pub fn run_batch(
    source: &str,
    arguments: &Arguments,
    targets: Vec<Target>,
    env: &Env,
    options: Options,
) -> Batch {
    let limits = options.limits;
    let started = Instant::now();
    let refuse = |targets: Vec<Target>, d: Diagnostic| {
        let documents: Vec<RunResult> = targets
            .into_iter()
            .map(|t| {
                let acf = match t {
                    Target::Blocks { acf, .. } | Target::File { acf, .. } => acf,
                    Target::Scratch => scratch(),
                };
                untouched(acf, d.clone())
            })
            .collect();
        Batch {
            outcome: Outcome::merge(documents.iter().map(|r| r.outcome)),
            documents,
            missing: Vec::new(),
            schedule: Schedule {
                workers: 0,
                jobs: 0,
                sequential_because: None,
            },
        }
    };
    let (compiled, values) = match prepare(source, arguments, env) {
        Ok(prepared) => prepared,
        Err(d) => return refuse(targets, d),
    };
    let is_run = compiled.scope == parser::Scope::Run;
    if is_run && targets.iter().any(|t| !matches!(t, Target::Scratch)) {
        return refuse(
            targets,
            error(
                "script.target",
                "A Scope Run script runs once on a scratch document (Target::Scratch)",
            ),
        );
    }
    let cancelled = || error("script.cancelled", "The script run was cancelled");
    if options.cancel.load(Ordering::Relaxed) {
        return refuse(targets, cancelled());
    }
    let block_reason = access::block_reason(&compiled.access);
    let mut captured: Vec<Captured> = targets
        .into_iter()
        .map(|t| capture(t, &compiled, &values, env, limits, block_reason.is_none()))
        .collect();
    if let Some(types) = options.block_types.filter(|_| !is_run) {
        if compiled.scope == parser::Scope::Block && !types.iter().any(|t| t == ALL) {
            for d in &mut captured {
                refuse_outside(d, types, env);
            }
        }
    }
    // Shares, from the number of jobs: fixed before anything starts.
    let total: usize = captured.iter().map(|d| d.jobs.len()).sum();
    let count = total.max(1) as u64;
    let share = |all: u64, one: u32| one.min(u32::try_from(all / count).unwrap_or(u32::MAX));
    let aggregate = &limits.run;
    let job_limits = Limits {
        steps: share(aggregate.steps, limits.steps),
        calls: share(aggregate.calls, limits.calls),
        execute_calls: share(aggregate.execute_calls, limits.execute_calls),
        ..limits.clone()
    };
    let keep_bytes = aggregate.output_bytes / total.max(1);
    let effects = access::effects_reason(&compiled.access);
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let wanted = match options.jobs {
        0 => cores.min(aggregate.concurrency),
        n => n.min(aggregate.concurrency),
    }
    .max(1);
    let mut items = Vec::new();
    for (document, d) in captured.iter().enumerate() {
        if d.jobs.is_empty() {
            continue;
        }
        if d.isolated {
            let bytes = limits.storage.saturating_add(keep_bytes);
            for job in 0..d.jobs.len() {
                items.push(Item {
                    document,
                    job: Some(job),
                    bytes,
                });
            }
        } else {
            let jobs = d.jobs.len();
            let bytes = d
                .bytes
                .saturating_mul(DOCUMENT_SLACK)
                .saturating_add(limits.storage)
                .saturating_add(keep_bytes.saturating_mul(jobs));
            items.push(Item {
                document,
                job: None,
                bytes,
            });
        }
    }
    let parallel_work = items.len() > 1;
    let workers = if effects.is_some() || !parallel_work {
        1
    } else {
        wanted.min(items.len())
    };
    let sequential_because = effects.or_else(|| {
        let sequence = captured.iter().any(|d| !d.isolated && d.jobs.len() > 1);
        if sequence {
            block_reason.clone()
        } else {
            None
        }
    });
    let plan = Plan {
        values,
        env,
        limits: job_limits,
        cancel: options.cancel,
        context: JobContext {
            preview: options.preview,
            deadline: aggregate.wall_clock.map(|t| started + t),
            scratch: is_run,
            keep_bytes,
        },
        progress: options.progress,
        finished: AtomicUsize::new(0),
        total,
        compiled,
    };
    let mut results = dispatch(&items, workers, aggregate.memory, &captured, &plan);
    let mut work: Vec<Option<Work>> = captured
        .iter()
        .map(|d| {
            d.isolated
                .then(|| Work::Isolated((0..d.jobs.len()).map(|_| None).collect()))
        })
        .collect();
    for (item, result) in items.iter().zip(results.drain(..)) {
        match (item.job, result) {
            (Some(job), Done::One(f)) => {
                if let Some(Work::Isolated(slots)) = &mut work[item.document] {
                    slots[job] = Some(f);
                }
            }
            (_, Done::Sequence(jobs, candidate, renamed)) => {
                work[item.document] = Some(Work::Sequence(jobs, candidate, renamed));
            }
            (None, Done::One(f)) => {
                work[item.document] = Some(Work::Sequence(vec![f], None, Renamed::default()));
            }
        }
    }
    let documents: Vec<RunResult> = captured
        .into_iter()
        .zip(work)
        .map(|(d, w)| compose(d, w, env, &plan.limits))
        .collect();
    let ran = documents
        .iter()
        .filter(|d| !d.jobs.is_empty() || d.error.is_some());
    let mut outcome = Outcome::merge(ran.map(|d| d.outcome));
    let started: BTreeSet<&(String, String)> = documents.iter().flat_map(|d| &d.started).collect();
    let missing: Vec<(String, String)> = options
        .requires
        .iter()
        .filter(|r| !started.contains(r))
        .cloned()
        .collect();
    if !missing.is_empty() {
        outcome = outcome.worst(Outcome::Inconclusive);
    }
    Batch {
        outcome,
        missing,
        schedule: Schedule {
            workers,
            jobs: total,
            sequential_because,
        },
        documents,
    }
}

/// An `execute` action's authority at block scope: a selected block its `blockTypes` don't cover
/// refuses the document before anything runs.
fn refuse_outside(d: &mut Captured, types: &[String], env: &Env) {
    let by_id = |id: &String| d.index.get(id).map(|i| &d.base.blocks[*i]);
    let outside = d.jobs.iter().filter_map(by_id).find(|b| {
        !types
            .iter()
            .any(|t| b.ty == *t || env.registry.is_a(&b.ty, t))
    });
    if let Some(b) = outside {
        d.failed = Some(error(
            "script.execute-scope",
            format!(
                "This action may run on {types:?}, and {} is a {}",
                b.id, b.ty
            ),
        ));
        d.jobs.clear();
        d.isolated = false;
    }
}

/// A target's capture: once, before any job. `where` decides which entries are jobs at all, read
/// against the document as it was captured.
fn capture(
    target: Target,
    compiled: &Compiled,
    values: &[RuntimeValue],
    env: &Env,
    limits: &Limits,
    blocks_isolated: bool,
) -> Captured {
    let (acf, path, selected, all, is_scratch) = match target {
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
    let selected = if all {
        acf.blocks.iter().map(|b| b.id.clone()).collect()
    } else {
        document::in_document_order(&acf, selected)
    };
    let whole = selected.len() == acf.blocks.len();
    let bytes = document_bytes(&acf);
    let index = Arc::new(document::index_of(&acf));
    let base = Arc::new(acf);
    let selected = Arc::new(selected);
    let mut d = Captured {
        base,
        index,
        path,
        selected,
        jobs: Vec::new(),
        isolated: false,
        whole,
        scratch: is_scratch,
        failed: None,
        bytes,
    };
    let entries: Vec<String> = match compiled.scope {
        parser::Scope::Block => {
            if d.selected.len() > 10_000 {
                d.failed = Some(error(
                    "script.limit",
                    "Scope collection exceeds 10000 blocks",
                ));
                return d;
            }
            d.selected.to_vec()
        }
        _ => vec![String::new()],
    };
    let Some(filter) = &compiled.filter else {
        d.isolated = compiled.scope == parser::Scope::Block && blocks_isolated;
        d.jobs = entries;
        return d;
    };
    let mut view = Document::shared(
        d.base.clone(),
        d.index.clone(),
        d.path.clone(),
        d.selected.clone(),
        0,
    );
    let frame = Frame::Body {
        instructions: Vec::new().into(),
        index: 0,
    };
    let bindings = job_bindings(compiled, values);
    let mut script = Script::new(env, limits, &mut view, frame, bindings);
    for id in entries {
        let this = if compiled.scope == parser::Scope::Block {
            RuntimeValue::Block(id.clone())
        } else {
            RuntimeValue::File
        };
        match script.accepts(filter, this) {
            Ok(true) => d.jobs.push(id),
            Ok(false) => {}
            Err(e) => {
                d.failed = Some(e);
                d.jobs.clear();
                break;
            }
        }
    }
    d.isolated = compiled.scope == parser::Scope::Block && blocks_isolated;
    d
}

/// What one item of work came back as.
enum Done {
    One(Finished),
    Sequence(Vec<Finished>, Option<ConceptFile>, Renamed),
}

/// One scheduler for the whole run: workers take the next item in captured order, once the
/// memory it reserves is free and it's within the dispatch window of the oldest unfinished
/// item, so waiting changes when a job runs and never what it does. A job that can't fit even
/// alone fails on its own, whatever else ran.
fn dispatch(
    items: &[Item],
    workers: usize,
    memory: usize,
    captured: &[Captured],
    plan: &Plan,
) -> Vec<Done> {
    struct State {
        next: usize,
        used: usize,
        /// Finished items, and the oldest not finished.
        done: Vec<Option<Done>>,
        oldest: usize,
    }
    let state = Mutex::new(State {
        next: 0,
        used: 0,
        done: items.iter().map(|_| None).collect(),
        oldest: 0,
    });
    let changed = Condvar::new();
    let window = workers.saturating_mul(2).max(1);
    let run_item = |at: usize| -> Done {
        let item = items[at];
        let d = &captured[item.document];
        if item.bytes > memory {
            let e = error(
                "script.limit",
                format!(
                    "Its job needs {} bytes, and a run holds {memory}",
                    item.bytes
                ),
            );
            return not_started(d, item, e);
        }
        if plan.cancel.load(Ordering::Relaxed) {
            let e = error("script.cancelled", "The script run was cancelled");
            return not_started(d, item, e);
        }
        if plan.context.deadline.is_some_and(|t| Instant::now() > t) {
            return not_started(
                d,
                item,
                error("script.limit", "The run's wall clock ran out"),
            );
        }
        match item.job {
            Some(job) => Done::One(guarded(&d.jobs[job], || run_isolated(d, job, plan))),
            None => run_sequence(d, plan),
        }
    };
    let worker = || loop {
        let (at, reserved) = {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if s.next >= items.len() {
                    return;
                }
                let item = items[s.next];
                // Anything that stops the item stops it at once: it needs no room.
                let stopped = item.bytes > memory || plan.cancel.load(Ordering::Relaxed);
                let fits = s.used == 0 || s.used.saturating_add(item.bytes) <= memory;
                if stopped || (fits && s.next - s.oldest < window) {
                    let reserved = if stopped { 0 } else { item.bytes };
                    s.used += reserved;
                    s.next += 1;
                    break (s.next - 1, reserved);
                }
                let (next, _) = changed
                    .wait_timeout(s, Duration::from_millis(50))
                    .unwrap_or_else(|e| e.into_inner());
                s = next;
            }
        };
        let result = run_item(at);
        let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
        s.used -= reserved;
        s.done[at] = Some(result);
        while s.oldest < items.len() && s.done[s.oldest].is_some() {
            s.oldest += 1;
        }
        changed.notify_all();
    };
    if workers <= 1 {
        worker();
    } else {
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(worker);
            }
        });
    }
    let done = state.into_inner().unwrap_or_else(|e| e.into_inner()).done;
    done.into_iter()
        .map(|d| d.expect("every item finishes"))
        .collect()
}

/// An item that never started: each of its jobs says why.
fn not_started(d: &Captured, item: Item, e: Diagnostic) -> Done {
    match item.job {
        Some(job) => Done::One(Finished::stopped(&d.jobs[job], e)),
        None => Done::Sequence(
            d.jobs
                .iter()
                .map(|id| Finished::stopped(id, e.clone()))
                .collect(),
            None,
            Renamed::default(),
        ),
    }
}

/// A job that panicked crashed: the panic ends with it, and the others carry on.
fn guarded(id: &str, job: impl FnOnce() -> Finished) -> Finished {
    catch_unwind(AssertUnwindSafe(job)).unwrap_or_else(|panic| {
        let text = panic
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic".to_owned());
        Finished::stopped(
            id,
            error("script.crashed", format!("The job crashed: {text}")),
        )
    })
}

fn told(plan: &Plan) {
    let finished = plan.finished.fetch_add(1, Ordering::Relaxed) + 1;
    if let Some(progress) = plan.progress {
        progress(&Progress {
            finished,
            total: plan.total,
        });
    }
}

/// A job's variables: `this` left to its caller, then the inputs.
fn job_bindings(compiled: &Compiled, values: &[RuntimeValue]) -> Vec<Option<RuntimeValue>> {
    let mut bindings = vec![None; compiled.slots];
    for (index, value) in values.iter().enumerate() {
        bindings[index + 1] = Some(value.clone());
    }
    bindings
}

/// One job on `doc`: its own VM state, its share of the budgets.
fn run_job(d: &Captured, id: &str, doc: &mut Document, plan: &Plan) -> Finished {
    let compiled = &plan.compiled;
    let mut bindings = job_bindings(compiled, &plan.values);
    bindings[0] = Some(if compiled.scope == parser::Scope::Block {
        RuntimeValue::Block(id.to_owned())
    } else {
        RuntimeValue::File
    });
    let frame = Frame::Body {
        instructions: compiled.body.clone(),
        index: 0,
    };
    let mut script = Script::new(plan.env, &plan.limits, doc, frame, bindings);
    script.cancel = Some(plan.cancel);
    script.context = JobContext {
        scratch: d.scratch,
        ..plan.context
    };
    let stop = script.finish(plan.cancel).err();
    let outcome = script.outcome(stop.as_ref());
    if outcome == Outcome::Cancelled && !script.open.is_empty() {
        let open: Vec<String> = script.open.iter().cloned().collect();
        plan.env.functions.cancel_handles(&open);
    }
    let job = (compiled.scope == parser::Scope::Block).then(|| id.to_owned());
    let mut console = std::mem::take(&mut script.console);
    for m in &mut console.messages {
        m.job.clone_from(&job);
    }
    let finished = Finished {
        id: id.to_owned(),
        outcome,
        stop,
        steps: script.steps,
        calls: script.calls,
        console,
        reads: std::mem::take(&mut script.reads),
        outputs: std::mem::take(&mut script.outputs),
        started: std::mem::take(&mut script.suites),
        changes: BTreeMap::new(),
    };
    told(plan);
    finished
}

/// An isolated job, on a candidate that shares the captured document.
fn run_isolated(d: &Captured, job: usize, plan: &Plan) -> Finished {
    let mut doc = Document::shared(
        d.base.clone(),
        d.index.clone(),
        d.path.clone(),
        d.selected.clone(),
        plan.limits.edit_bytes,
    );
    doc.whole = d.whole;
    let mut finished = run_job(d, &d.jobs[job], &mut doc, plan);
    finished.changes = doc.take_changes();
    finished
}

/// A document's jobs in captured order on one candidate: each sees the ones before it, and a job
/// that fails or panics is taken back out. Handles a job renames follow into the later jobs.
fn run_sequence(d: &Captured, plan: &Plan) -> Done {
    let mut doc = Document::owned(
        (*d.base).clone(),
        d.path.clone(),
        d.selected.to_vec(),
        plan.limits.edit_bytes,
    );
    doc.whole = d.whole;
    let mut ids = d.jobs.clone();
    let mut jobs = Vec::with_capacity(ids.len());
    for i in 0..ids.len() {
        let stopped = if plan.cancel.load(Ordering::Relaxed) {
            Some(error("script.cancelled", "The script run was cancelled"))
        } else if plan.context.deadline.is_some_and(|t| Instant::now() > t) {
            Some(error("script.limit", "The run's wall clock ran out"))
        } else {
            None
        };
        if let Some(e) = stopped {
            jobs.push(Finished::stopped(&ids[i], e));
            continue;
        }
        let renames = doc.renames.len();
        doc.begin_job();
        let id = ids[i].clone();
        let finished = guarded(&id, || run_job(d, &id, &mut doc, plan));
        if finished.outcome.stops_publication() {
            doc.rollback();
        } else {
            for (from, to) in doc.renames[renames..].iter() {
                for later in &mut ids[i + 1..] {
                    if later == from {
                        later.clone_from(to);
                    }
                }
            }
        }
        jobs.push(finished);
    }
    let renamed = Renamed {
        renames: std::mem::take(&mut doc.renames),
        recreated: std::mem::take(&mut doc.recreated),
    };
    Done::Sequence(jobs, doc.into_owned(), renamed)
}

/// One document's result from its jobs, in captured order. Its candidate is composed once and
/// validated once; a document with a failed job publishes nothing.
fn compose(d: Captured, work: Option<Work>, env: &Env, limits: &Limits) -> RunResult {
    let (finished, sequence, renamed): (Vec<Finished>, Option<ConceptFile>, Renamed) = match work {
        Some(Work::Isolated(slots)) => (
            slots.into_iter().flatten().collect(),
            None,
            Renamed::default(),
        ),
        Some(Work::Sequence(jobs, candidate, renamed)) => (jobs, candidate, renamed),
        None => (Vec::new(), None, Renamed::default()),
    };
    let base = Arc::try_unwrap(d.base).unwrap_or_else(|shared| (*shared).clone());
    if let Some(e) = d.failed {
        return untouched(base, e);
    }
    let mut result = RunResult {
        candidate: base,
        changed: false,
        reads: Vec::new(),
        renames: Vec::new(),
        recreated: Vec::new(),
        messages: Vec::new(),
        reports_dropped: 0,
        counts: Counts::default(),
        error: None,
        outcome: Outcome::Inconclusive,
        jobs: Vec::with_capacity(finished.len()),
        started: BTreeSet::new(),
        outputs: Vec::new(),
        steps: 0,
        calls: 0,
    };
    let mut changes: Vec<(usize, Block)> = Vec::new();
    for job in finished {
        result.steps += u64::from(job.steps);
        result.calls += u64::from(job.calls);
        result.counts.add(job.console.counts);
        result.reports_dropped += job.console.dropped;
        keep_messages(&mut result, job.console.messages, limits.report_lines);
        result.reads.extend(job.reads);
        result.outputs.extend(job.outputs);
        result.started.extend(job.started);
        changes.extend(job.changes);
        if result.error.is_none() {
            result.error.clone_from(&job.stop);
        }
        result.jobs.push(JobRecord {
            id: job.id,
            outcome: job.outcome,
            steps: job.steps,
            counts: job.console.counts,
            error: job.stop,
        });
    }
    result.outcome = Outcome::merge(result.jobs.iter().map(|j| j.outcome));
    if result.outcome.stops_publication() {
        return result;
    }
    let mut candidate = match sequence {
        Some(owned) => owned,
        None => result.candidate.clone(),
    };
    let mut touched = std::collections::BTreeSet::new();
    for (position, block) in changes {
        // Each job wrote only its own block; two writing one would be a hole in the proof.
        if !touched.insert(position) {
            result.error = Some(error(
                "script.isolation",
                format!("Two isolated jobs changed {}", block.id),
            ));
            result.outcome = Outcome::Crashed;
            return result;
        }
        candidate.blocks[position] = block;
    }
    if candidate == result.candidate {
        return result;
    }
    // A problem the candidate has that the original did not is new (S0: compared by identity,
    // rule, subject and message, with renames applied to the original's, so trading one
    // problem for another of the same rule is caught).
    let before = problem_identities(&result.candidate.validate(env.registry), &renamed.renames);
    let after = candidate.validate(env.registry);
    if let Some(p) = after
        .iter()
        .find(|p| !before.contains(&(p.rule, p.subject.clone(), p.message.clone())))
    {
        result.error = Some(error(
            "script.invalid-candidate",
            format!("{} {}: {}", p.rule, p.subject, p.message),
        ));
        result.outcome = result.outcome.worst(Outcome::Failed);
        result.renames = renamed.renames;
        result.recreated = renamed.recreated;
        return result;
    }
    result.candidate = candidate;
    result.changed = true;
    result.renames = renamed.renames;
    result.recreated = renamed.recreated;
    result
}

/// A document keeps its first lines, in captured order; the rest are counted.
fn keep_messages(result: &mut RunResult, messages: Vec<Message>, cap: usize) {
    for m in messages {
        if result.messages.len() < cap {
            result.messages.push(m);
        } else {
            result.reports_dropped += 1;
        }
    }
}

/// Runs a `Scope Function` on a scratch document with `args` by input name (a missing one takes
/// its default): an event's handler. It reads, and changes nothing. Returns what it returned.
pub fn run_function(
    name: &str,
    args: &serde_json::Map<String, serde_json::Value>,
    env: &Env,
    limits: &Limits,
    cancel: &AtomicBool,
) -> Result<serde_json::Value, Diagnostic> {
    let linker = Linker::new(env);
    let (function, defaults) = linker.compiled(name)?;
    let mut bindings = vec![None; function.slots];
    let frame = Frame::Body {
        instructions: function.body.clone(),
        index: 0,
    };
    let mut doc = Document::owned(scratch(), String::new(), Vec::new(), limits.edit_bytes);
    let mut script = Script::new(env, limits, &mut doc, frame, Vec::new());
    for (slot, (input, ty)) in function.inputs.iter().enumerate() {
        let value = match (args.get(input), defaults.get(slot).and_then(Option::as_ref)) {
            (Some(v), _) => RuntimeValue::of_argument(v, ty).ok_or_else(|| {
                error("script.type", format!("{name}: {input} is the wrong type"))
            })?,
            (None, Some(default)) => script.evaluate(default)?,
            (None, None) => {
                return Err(error(
                    "script.type",
                    format!("{name} needs its input {input}"),
                ))
            }
        };
        bindings[slot] = Some(value);
    }
    script.bind(bindings);
    script.finish(cancel)?;
    Ok(script.returned.take().unwrap_or(serde_json::Value::Null))
}

/// The namespace functions `source` loads, transitively, as `(name, origin, source)`: what an
/// action's `execute` consent is bound to, so changing a helper is undecided again.
pub fn loaded_functions(
    source: &str,
    env: &Env,
) -> Result<Vec<(String, String, String)>, Diagnostic> {
    let program = parser::parse(source)?;
    let linker = Linker::new(env);
    compile(program, &linker)?;
    Ok(linker
        .loaded()
        .into_iter()
        .filter_map(|name| {
            let (origin, text) = env.namespace.entry(&name)?;
            Some((name, origin.to_owned(), text.to_owned()))
        })
        .collect())
}

//! Test fixtures: a small block type pack, an ACF over it, registered functions and run helpers.
//! They stand in for Nif Kit's NIF fixtures (`fnv-container`, `fnv-scene`).
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use pw_core::acf::ConceptFile;
use pw_core::registry::{BlockPack, Registry};
use pw_script::{
    bind_arguments, run, run_batch, Batch, Effect, Env, FunctionSig, Functions, HandleRole, Limits,
    Namespace, Options, ParamKind, RunResult, Target, Validation,
};
use serde_json::{json, Map, Value};

/// `code.unit` (fields `threshold`, `declared`, `label`, `tags`; forward `members`, back
/// `calls` and `uses`), and `code.function` / `code.module` extending it.
pub const PACK: &str = r#"{
  "namespace": "code",
  "types": [
    { "id": "unit", "title": "Unit",
      "fields": [
        { "name": "threshold", "type": "int" },
        { "name": "declared", "type": "bool" },
        { "name": "label", "type": "string" },
        { "name": "labels", "type": "stringList" },
        { "name": "extra", "type": "json" }
      ],
      "links": [
        { "label": "members", "kind": "child", "targets": ["*"], "role": "forward", "delete": "owned" },
        { "label": "calls", "kind": "call", "targets": ["code.unit"], "role": "back", "delete": "back" },
        { "label": "uses", "kind": "reference", "targets": ["*"], "role": "back", "delete": "back" }
      ] },
    { "id": "function", "title": "Function", "tags": ["code.unit"],
      "fields": [
        { "name": "threshold", "type": "int" },
        { "name": "declared", "type": "bool" },
        { "name": "label", "type": "string" },
        { "name": "labels", "type": "stringList" },
        { "name": "extra", "type": "json" }
      ],
      "links": [
        { "label": "members", "kind": "child", "targets": ["*"], "role": "forward", "delete": "owned" },
        { "label": "calls", "kind": "call", "targets": ["code.unit"], "role": "back", "delete": "back" },
        { "label": "uses", "kind": "reference", "targets": ["*"], "role": "back", "delete": "back" }
      ] },
    { "id": "module", "title": "Module", "tags": ["code.unit"],
      "fields": [
        { "name": "threshold", "type": "int" },
        { "name": "declared", "type": "bool" },
        { "name": "label", "type": "string" },
        { "name": "labels", "type": "stringList" },
        { "name": "extra", "type": "json" }
      ],
      "links": [
        { "label": "members", "kind": "child", "targets": ["*"], "role": "forward", "delete": "owned" },
        { "label": "calls", "kind": "call", "targets": ["code.unit"], "role": "back", "delete": "back" },
        { "label": "uses", "kind": "reference", "targets": ["*"], "role": "back", "delete": "back" }
      ] }
  ]
}"#;

pub fn registry() -> Registry {
    let pack: BlockPack = serde_json::from_str(PACK).unwrap();
    let (registry, diagnostics) = Registry::build([("code".to_owned(), pack)]);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    registry
}

/// The container fixture: module `m0` holds function `f1` and unit `u2`; `f1` calls `u2`,
/// and `u2` uses a block of a mounted ACF.
pub fn container() -> ConceptFile {
    serde_json::from_value(json!({
        "schemaVersion": 1,
        "roots": ["m0"],
        "blocks": [
            { "id": "m0", "type": "code.module", "name": "root", "links": { "members": ["f1", "u2"] } },
            { "id": "f1", "type": "code.function", "name": "alpha", "fields": { "threshold": 0 },
              "links": { "calls": ["u2"] } },
            { "id": "u2", "type": "code.unit", "name": "beta", "fields": { "declared": false },
              "links": { "uses": ["other/x9", "f1"] } }
        ]
    }))
    .unwrap()
}

/// Registered functions: `acf:info(path)` and `test:echo(text, count?, flag?, items?)` read;
/// `acf:set(path)` writes; `test:fail()` always fails.
#[derive(Default)]
pub struct TestFunctions {
    /// What `test:stop` sets: a job cancelling its own run mid-way.
    pub cancel: Arc<AtomicBool>,
    met: AtomicUsize,
    /// Whether `test:start` reports a suite and a root, as `run:start` will.
    pub suite: bool,
    /// Handles the run's cancellation asked to stop.
    pub stopped: Mutex<Vec<String>>,
}
/// Calls of `test:meet` that must overlap.
pub const MEET: usize = 2;
impl Functions for TestFunctions {
    fn cancel_handles(&self, handles: &[String]) {
        self.stopped.lock().unwrap().extend_from_slice(handles);
    }
    fn signature(&self, name: &str) -> Option<FunctionSig> {
        let p = |n: &str, k, r| (n.to_owned(), k, r);
        Some(match name {
            "acf:info" => FunctionSig {
                params: vec![p("path", ParamKind::Text, true)],
                effect: Effect::Read,
                shares: Some(vec![]),
                handle: None,
            },
            "test:echo" => FunctionSig {
                params: vec![
                    p("text", ParamKind::Text, true),
                    p("count", ParamKind::Int, false),
                    p("flag", ParamKind::Bool, false),
                    p("items", ParamKind::List, false),
                ],
                effect: Effect::Read,
                shares: Some(vec![]),
                handle: None,
            },
            "acf:set" => FunctionSig {
                params: vec![p("path", ParamKind::Text, true)],
                effect: Effect::Write,
                shares: Some(vec![]),
                handle: None,
            },
            "test:fail" => FunctionSig {
                params: vec![],
                effect: Effect::Read,
                shares: Some(vec![]),
                handle: None,
            },
            "test:meet" | "test:panic" | "test:stop" => FunctionSig {
                params: vec![],
                effect: Effect::Read,
                shares: Some(vec![]),
                handle: None,
            },
            "test:undeclared" => FunctionSig {
                params: vec![],
                effect: Effect::Read,
                shares: None,
                handle: None,
            },
            "test:run" | "test:refused" | "test:blocked" => FunctionSig {
                params: vec![],
                effect: Effect::Execute,
                shares: Some(vec![]),
                handle: None,
            },
            "test:port" => FunctionSig {
                params: vec![],
                effect: Effect::Execute,
                shares: Some(vec!["port 8080".to_owned()]),
                handle: None,
            },
            "test:start" => FunctionSig {
                params: vec![p("text", ParamKind::Text, true)],
                effect: Effect::Execute,
                shares: Some(vec![]),
                handle: Some(HandleRole::Start),
            },
            "test:wait" => FunctionSig {
                params: vec![p("handle", ParamKind::Text, true)],
                effect: Effect::Execute,
                shares: Some(vec![]),
                handle: Some(HandleRole::Wait),
            },
            "test:expect" => FunctionSig {
                params: vec![
                    p("handle", ParamKind::Text, true),
                    p("outcome", ParamKind::Text, true),
                ],
                effect: Effect::Execute,
                shares: Some(vec![]),
                handle: Some(HandleRole::Expect),
            },
            "test:view" | "test:cut" => FunctionSig {
                params: vec![],
                effect: Effect::Read,
                shares: Some(vec![]),
                handle: None,
            },
            _ => return None,
        })
    }
    fn call(&self, name: &str, args: Map<String, Value>) -> Result<Value, String> {
        match name {
            "acf:info" => Ok(json!({ "path": args["path"], "blocks": 3 })),
            "test:echo" => Ok(Value::Object(args)),
            "test:fail" | "test:refused" => Err("it failed".into()),
            "test:run" | "test:port" | "test:undeclared" => Ok(json!({ "ok": true })),
            "test:start" if self.suite => {
                Ok(json!({ "handle": args["text"], "suite": "rust:test", "root": args["text"] }))
            }
            "test:start" => Ok(json!({ "handle": args["text"] })),
            "test:wait" if args["handle"] == "running" => Ok(json!({ "lifecycle": "pending" })),
            "test:wait" if args["handle"] == "silent" => Ok(json!({ "outcome": "failed" })),
            "test:wait" => Ok(json!({ "lifecycle": "terminal", "outcome": "failed" })),
            "test:expect" if args["handle"] == "silent" => Ok(json!({ "lifecycle": "terminal" })),
            "test:expect" => {
                Ok(json!({ "lifecycle": "terminal", "matched": args["outcome"] == "failed" }))
            }
            "test:panic" => panic!("the host fell over"),
            "test:stop" => {
                self.cancel.store(true, Ordering::Relaxed);
                Ok(json!({}))
            }
            // Answers once `MEET` calls are in here at once, or says it gave up.
            "test:meet" => {
                self.met.fetch_add(1, Ordering::SeqCst);
                let start = std::time::Instant::now();
                while self.met.load(Ordering::SeqCst) < MEET {
                    if start.elapsed() > std::time::Duration::from_secs(10) {
                        return Ok(json!({ "met": false }));
                    }
                    std::thread::yield_now();
                }
                Ok(json!({ "met": true }))
            }
            _ => Err(format!("{name} is not registered")),
        }
    }
    /// `test:view` reads the run's candidate (its path, generation and `f1`'s name);
    /// `test:cut` answers incompletely.
    fn call_on(
        &self,
        name: &str,
        args: Map<String, Value>,
        doc: pw_script::DocView<'_>,
    ) -> Result<Value, String> {
        match name {
            "test:view" => Ok(json!({
                "path": doc.path,
                "generation": doc.generation,
                "f1": doc.acf.blocks.iter().find(|b| b.id == "f1").and_then(|b| b.name.clone()),
            })),
            "test:cut" => Ok(json!({ "truncated": true })),
            // Blocks until the run's Cancel fires, as `run:wait` does.
            "test:blocked" => {
                self.cancel.store(true, Ordering::Relaxed);
                while !doc.cancel.load(Ordering::Relaxed) {
                    std::thread::yield_now();
                }
                Ok(json!({ "outcome": "cancelled" }))
            }
            _ => self.call(name, args),
        }
    }
}

/// What a test runs against: the registry, the functions and a namespace.
pub struct Fixture {
    pub registry: Registry,
    pub functions: TestFunctions,
    pub namespace: Namespace,
    /// What the script's action declared.
    pub execute: bool,
}
impl Fixture {
    pub fn new() -> Self {
        Self::with(&[])
    }
    /// A fixture whose namespace holds `functions` (each must insert).
    pub fn with(functions: &[&str]) -> Self {
        let sources: Vec<(String, String)> = functions
            .iter()
            .enumerate()
            .map(|(i, s)| (format!("test/f{i}.pws"), (*s).to_owned()))
            .collect();
        let (namespace, diagnostics) = Namespace::new(&sources);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        Fixture {
            registry: registry(),
            functions: TestFunctions::default(),
            namespace,
            execute: false,
        }
    }
    pub fn env(&self) -> Env<'_> {
        Env {
            registry: &self.registry,
            functions: &self.functions,
            namespace: &self.namespace,
            execute: self.execute,
        }
    }
    /// `source` over `targets` on at most `jobs` workers; panics if it won't bind.
    pub fn batch(
        &self,
        source: &str,
        targets: Vec<Target>,
        limits: &Limits,
        jobs: usize,
        preview: bool,
    ) -> Batch {
        let env = self.env();
        let args = bind_arguments(source, "{}", &env).unwrap();
        let cancel = self.functions.cancel.clone();
        let mut options = Options::new(limits, &cancel);
        options.jobs = jobs;
        options.preview = preview;
        run_batch(source, &args, targets, &env, options)
    }
    pub fn validate(&self, source: &str) -> Validation {
        pw_script::validate(source, &self.env())
    }
    /// Binds `arguments` and runs `source` over `target` with default limits.
    pub fn run(&self, source: &str, arguments: Value, target: Target) -> RunResult {
        self.run_limited(source, arguments, target, &Limits::default())
    }
    pub fn run_limited(
        &self,
        source: &str,
        arguments: Value,
        target: Target,
        limits: &Limits,
    ) -> RunResult {
        let env = self.env();
        let args = match bind_arguments(source, &arguments.to_string(), &env) {
            Ok(args) => args,
            Err(d) => {
                // What `run` returns for a script that does not load: the document unchanged.
                let candidate = match target {
                    Target::Blocks { acf, .. } | Target::File { acf, .. } => acf,
                    Target::Rows { doc, .. } => doc.to_concept_file(),
                    Target::Scratch => pw_script::vm::scratch(),
                };
                return RunResult {
                    candidate,
                    changed: false,
                    reads: vec![],
                    renames: vec![],
                    recreated: vec![],
                    messages: vec![],
                    reports_dropped: 0,
                    counts: Default::default(),
                    error: Some(d[0].clone()),
                    outcome: pw_script::Outcome::Crashed,
                    jobs: vec![],
                    started: Default::default(),
                    outputs: vec![],
                    steps: 0,
                    calls: 0,
                };
            }
        };
        run(source, &args, target, &env, limits, &AtomicBool::new(false))
    }
    /// Runs over the whole container fixture; its reports, or the error message.
    pub fn reports(&self, source: &str, arguments: Value) -> Result<Vec<String>, String> {
        let result = self.run(source, arguments, file());
        match result.error {
            Some(d) => Err(d.message),
            None => Ok(result.reports()),
        }
    }
}

/// The container fixture as a whole file.
pub fn file() -> Target {
    Target::File {
        acf: container(),
        path: "concepts/container.acf".into(),
        selected: vec![],
    }
}
/// The container fixture with `ids` selected.
pub fn blocks(ids: &[&str]) -> Target {
    Target::Blocks {
        acf: container(),
        path: "concepts/container.acf".into(),
        selected: ids.iter().map(|s| (*s).to_owned()).collect(),
    }
}
/// A block of a run's candidate, by id.
pub fn block<'a>(acf: &'a ConceptFile, id: &str) -> &'a pw_core::acf::Block {
    acf.blocks.iter().find(|b| b.id == id).unwrap()
}

/// `count` units under a module root, each named after its index; `f0` calls `f1`, and so on.
pub fn many(count: usize) -> ConceptFile {
    let ids: Vec<String> = (0..count).map(|i| format!("f{i}")).collect();
    let mut blocks = vec![json!({ "id": "m", "type": "code.module", "links": { "members": ids } })];
    for i in 0..count {
        let mut b = json!({ "id": format!("f{i}"), "type": "code.unit", "name": format!("n{i}"),
            "fields": { "threshold": i } });
        if i + 1 < count {
            b["links"] = json!({ "calls": [format!("f{}", i + 1)] });
        }
        blocks.push(b);
    }
    serde_json::from_value(json!({ "schemaVersion": 1, "roots": ["m"], "blocks": blocks })).unwrap()
}
/// `many(count)` with every unit selected.
pub fn many_blocks(count: usize) -> Target {
    let acf = many(count);
    Target::Blocks {
        selected: (0..count).map(|i| format!("f{i}")).collect(),
        acf,
        path: "concepts/many.acf".into(),
    }
}
/// `count` files, one job each in `Scope File`.
pub fn files(count: usize) -> Vec<Target> {
    (0..count)
        .map(|i| Target::File {
            acf: container(),
            path: format!("concepts/{i}.acf"),
            selected: vec![],
        })
        .collect()
}
/// What a run says, with timing out of it, so two runs can be compared.
pub fn shape(b: &Batch) -> String {
    let documents: Vec<Value> = b
        .documents
        .iter()
        .map(|d| {
            json!({
                "candidate": serde_json::to_value(&d.candidate).unwrap(), "changed": d.changed,
                "messages": d.messages, "dropped": d.reports_dropped, "counts": d.counts,
                "error": d.error, "outcome": d.outcome, "jobs": d.jobs,
            })
        })
        .collect();
    json!({ "documents": documents, "outcome": b.outcome }).to_string()
}

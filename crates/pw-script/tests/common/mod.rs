//! Test fixtures: a small block type pack, an ACF over it, registered functions and run helpers.
//! They stand in for Nif Kit's NIF fixtures (`fnv-container`, `fnv-scene`).
#![allow(dead_code)]

use std::sync::atomic::AtomicBool;

use pw_core::acf::ConceptFile;
use pw_core::registry::{BlockPack, Registry};
use pw_script::{
    bind_arguments, run, Env, FunctionSig, Functions, Limits, Namespace, ParamKind, RunResult,
    Target, Validation,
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
        { "name": "tags", "type": "stringList" },
        { "name": "extra", "type": "json" }
      ],
      "links": [
        { "label": "members", "kind": "child", "targets": ["core.abstract"], "role": "forward", "delete": "owned" },
        { "label": "calls", "kind": "call", "targets": ["code.unit"], "role": "back", "delete": "back" },
        { "label": "uses", "kind": "reference", "targets": ["core.abstract"], "role": "back", "delete": "back" }
      ] },
    { "id": "function", "title": "Function", "extends": "code.unit" },
    { "id": "module", "title": "Module", "extends": "code.unit" }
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
pub struct TestFunctions;
impl Functions for TestFunctions {
    fn signature(&self, name: &str) -> Option<FunctionSig> {
        let p = |n: &str, k, r| (n.to_owned(), k, r);
        Some(match name {
            "acf:info" => FunctionSig {
                params: vec![p("path", ParamKind::Text, true)],
                write: false,
            },
            "test:echo" => FunctionSig {
                params: vec![
                    p("text", ParamKind::Text, true),
                    p("count", ParamKind::Int, false),
                    p("flag", ParamKind::Bool, false),
                    p("items", ParamKind::List, false),
                ],
                write: false,
            },
            "acf:set" => FunctionSig {
                params: vec![p("path", ParamKind::Text, true)],
                write: true,
            },
            "test:fail" => FunctionSig {
                params: vec![],
                write: false,
            },
            "test:view" | "test:cut" => FunctionSig {
                params: vec![],
                write: false,
            },
            _ => return None,
        })
    }
    fn call(&self, name: &str, args: Map<String, Value>) -> Result<Value, String> {
        match name {
            "acf:info" => Ok(json!({ "path": args["path"], "blocks": 3 })),
            "test:echo" => Ok(Value::Object(args)),
            "test:fail" => Err("it failed".into()),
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
            _ => self.call(name, args),
        }
    }
}

/// What a test runs against: the registry, the functions and a namespace.
pub struct Fixture {
    pub registry: Registry,
    pub functions: TestFunctions,
    pub namespace: Namespace,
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
            functions: TestFunctions,
            namespace,
        }
    }
    pub fn env(&self) -> Env<'_> {
        Env {
            registry: &self.registry,
            functions: &self.functions,
            namespace: &self.namespace,
        }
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
                    Target::Scratch => pw_script::vm::scratch(),
                };
                return RunResult {
                    candidate,
                    changed: false,
                    reads: vec![],
                    renames: vec![],
                    recreated: vec![],
                    reports: vec![],
                    reports_dropped: 0,
                    error: Some(d[0].clone()),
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
            None => Ok(result.reports),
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

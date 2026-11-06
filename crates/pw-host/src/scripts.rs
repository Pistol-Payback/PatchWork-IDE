//! PatchScript in the host (`docs/contracts/patchscript.md`, ADR 0017): the master registry's
//! functions as a script's [`pw_script::Functions`], the plugins' script catalogue and
//! namespace, and running a script on ACF files through their mounts, so a run's changes are
//! admitted like any other edit — revision-checked, validated as a whole, saved only if the file
//! on disk is still the one read.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use pw_core::acf::ConceptFile;
use pw_core::registry::Diagnostic;
use pw_plugins::{Component, Loaded};
use pw_script::catalogue::{self, Action, ActionScope, Catalogue, Problem};
use pw_script::{
    Effect, Env, FunctionSig, Functions, Namespace, Outcome, ParamKind, ScriptMetadata,
};
use pw_store::mount::{Edit, Mount};
use pw_store::workspace::Workspace;
use serde_json::{Map, Value};

use crate::{Capability, Context, Effects, Host, ParamType};

/// The registry's functions as a script sees them: signatures for compiling, and calls through
/// [`Host::call`] when a context is given (runs); without one (validation) a call is refused.
pub struct HostFunctions<'a> {
    pub host: &'a Host,
    pub ctx: Option<&'a Context<'a>>,
}

impl pw_script::Functions for HostFunctions<'_> {
    fn signature(&self, name: &str) -> Option<FunctionSig> {
        // The newest version of the name (scripts compile against it).
        let f = self
            .host
            .functions()
            .into_iter()
            .find(|f| f.decl.name == name)?;
        Some(FunctionSig {
            params: f
                .decl
                .params
                .iter()
                .map(|p| {
                    let kind = match p.ty {
                        ParamType::Text | ParamType::Path | ParamType::Block => ParamKind::Text,
                        ParamType::Int => ParamKind::Int,
                        ParamType::Bool => ParamKind::Bool,
                        ParamType::List => ParamKind::List,
                    };
                    (p.name.clone(), kind, p.required)
                })
                .collect(),
            effect: match f.decl.effects.capability() {
                Capability::Navigation => Effect::Read,
                Capability::Execute => Effect::Execute,
                _ => Effect::Write,
            },
            shares: f.decl.shares.clone().or_else(|| match f.decl.effects {
                // A read in this process is a `Send + Sync` handler over files; native code
                // says nothing about its threads until it declares so.
                Effects::Read if !self.native(&f.plugin) => Some(Vec::new()),
                // Writes the fact catalogue beside its readers.
                Effects::Derive => Some(vec!["fact-catalogue".to_owned()]),
                _ => None,
            }),
            handle: f.decl.handle,
        })
    }

    fn call(&self, name: &str, args: Map<String, Value>) -> Result<Value, String> {
        let ctx = self
            .ctx
            .ok_or_else(|| format!("`{name}` cannot be called while validating"))?;
        self.host.call(name, &args, ctx)
    }

    /// The run's document reads as its candidate (S0): a host function that reads the run's
    /// file through `Context::acf` gets the candidate at this generation.
    fn call_on(
        &self,
        name: &str,
        args: Map<String, Value>,
        doc: pw_script::DocView<'_>,
    ) -> Result<Value, String> {
        let Some(ctx) = self.ctx else {
            return self.call(name, args);
        };
        if doc.path.is_empty() {
            return self.host.call(name, &args, ctx);
        }
        let path = doc_path(ctx.workspace, doc.path);
        crate::candidate::with(path, doc.generation, doc.acf, || {
            self.host.call(name, &args, ctx)
        })
    }
}

impl HostFunctions<'_> {
    fn native(&self, plugin: &str) -> bool {
        self.host.natives().iter().any(|n| n.plugin == plugin)
    }
}

/// A run's document path (`<root id>/<path in the root>`, or a plain path) on disk.
fn doc_path(ws: &Workspace, rel: &str) -> PathBuf {
    if let Some((id, rest)) = rel.split_once('/') {
        if let Some(r) = ws.roots.iter().find(|r| r.id == id) {
            return r.path.join(rest);
        }
    }
    PathBuf::from(rel)
}

/// The scripts PatchWork knows: the plugins' actions and the user's saved copies, the
/// namespace every script compiles against, each action's metadata, and what could not be used.
#[derive(Default)]
pub struct Scripts {
    pub catalogue: Catalogue,
    pub namespace: Namespace,
    /// By action id: what its validation reported (name, scope, inputs, form…).
    pub metadata: BTreeMap<String, ScriptMetadata>,
}

/// The plugins' `scripts` components, as the catalogue reads them.
fn components(loaded: &Loaded) -> Vec<catalogue::Component<'_>> {
    loaded
        .plugins
        .iter()
        .flat_map(|p| {
            p.manifest.components.iter().filter_map(move |c| match c {
                Component::Scripts {
                    id,
                    title,
                    functions,
                    actions,
                    handlers,
                } => Some(catalogue::Component {
                    plugin: &p.manifest.id,
                    folder: &p.path,
                    id,
                    title,
                    functions,
                    actions,
                    handlers,
                }),
                _ => None,
            })
        })
        .collect()
}

/// Read and validate every script: the plugins' (the namespace from their `Scope Function`
/// sources) and, when `saved` names the data folder's `scripts/`, the user's copies, whose
/// `Scope Function` copies join the namespace. A script that does not validate is left out of
/// the catalogue with a problem, except a saved copy, which stays so it can be fixed (its
/// metadata is missing then).
pub fn load(loaded: &Loaded, host: &Host, saved: Option<&Path>) -> Scripts {
    let mut catalogue = catalogue::read(&components(loaded));
    let (mut namespace, diags) = Namespace::new(&catalogue.functions);
    catalogue
        .problems
        .extend(diags.into_iter().map(|d| Problem {
            plugin: "namespace".into(),
            message: d.message,
        }));
    let mut copies = Vec::new();
    if let Some(dir) = saved {
        let (read, problems) = catalogue::saved(dir);
        catalogue.problems.extend(problems);
        copies = read;
        for a in &copies {
            let is_function = pw_script::parser::parse(&a.source)
                .is_ok_and(|p| p.scope == pw_script::parser::Scope::Function);
            if is_function {
                if let Err(d) = namespace.insert_saved(&a.id, &a.source) {
                    catalogue.problems.push(Problem {
                        plugin: a.plugin.clone(),
                        message: format!("`{}`: {}", a.id, d.message),
                    });
                }
            }
        }
    }
    let functions = HostFunctions { host, ctx: None };
    let env = |execute: bool| Env {
        registry: &loaded.registry,
        functions: &functions,
        namespace: &namespace,
        execute,
    };
    let mut metadata = BTreeMap::new();
    let scope_word = |m: &ScriptMetadata| match m.scope {
        pw_script::ScopeKind::Block => "block",
        pw_script::ScopeKind::File => "file",
        pw_script::ScopeKind::Run => "run",
        pw_script::ScopeKind::Function => "function",
    };
    catalogue.check(
        |a| {
            let v = pw_script::validate(&a.source, &env(a.execute));
            match v.metadata {
                Some(m) if v.valid => Ok(scope_word(&m).to_owned()),
                _ => Err(first_error(&v.diagnostics)),
            }
        },
        |t| {
            let reg = &loaded.registry;
            t == pw_core::registry::ANY
                || reg.get(t).is_some()
                || reg.template(t).is_some()
                || reg.tag_exists(t)
        },
    );
    for a in &catalogue.actions {
        if let Some(m) = pw_script::validate(&a.source, &env(a.execute)).metadata {
            metadata.insert(a.id.clone(), m);
        }
    }
    // An action whose form does not check against its inputs is left out too (Nif Kit).
    let mut kept = vec![];
    for a in std::mem::take(&mut catalogue.actions) {
        let bad = match (&a.form, metadata.get(&a.id)) {
            (Some(form), Some(m)) => pw_script::form_html::html_form(m, form).err(),
            _ => None,
        };
        match bad {
            Some(d) => catalogue.problems.push(Problem {
                plugin: a.plugin.clone(),
                message: format!("`{}`: form: {}", a.id, describe(&d)),
            }),
            None => kept.push(a),
        }
    }
    catalogue.actions = kept;
    // A handler listens to a declared event, and calls something that exists.
    let mut handlers = std::mem::take(&mut catalogue.handlers);
    handlers.retain(|h| {
        let registered = h
            .function
            .contains(':')
            .then(|| functions.signature(&h.function));
        let exists = match &registered {
            Some(signature) => signature.is_some(),
            None => namespace.names().any(|n| n == h.function),
        };
        let reads = registered
            .flatten()
            .is_none_or(|signature| signature.effect == Effect::Read);
        let why = if host.event(&h.event).is_none() {
            Some(format!("handler `{}`: no event `{}`", h.function, h.event))
        } else if !exists {
            Some(format!("handler: no function `{}`", h.function))
        } else if !reads {
            Some(format!(
                "handler `{}`: a handler reads and changes nothing",
                h.function
            ))
        } else {
            None
        };
        if let Some(message) = &why {
            catalogue.problems.push(Problem {
                plugin: h.plugin.clone(),
                message: message.clone(),
            });
        }
        why.is_none()
    });
    catalogue.handlers = handlers;
    for mut a in copies {
        let v = pw_script::validate(&a.source, &env(false));
        if let Some(m) = v.metadata.filter(|_| v.valid) {
            a.scope = match m.scope {
                pw_script::ScopeKind::Block => ActionScope::Block,
                pw_script::ScopeKind::Run => ActionScope::Run,
                _ => ActionScope::File,
            };
            metadata.insert(a.id.clone(), m);
        }
        catalogue.actions.push(a);
    }
    Scripts {
        catalogue,
        namespace,
        metadata,
    }
}

/// The first diagnostic as one line (`line 3:7: …`).
pub fn first_error(d: &[pw_script::Diagnostic]) -> String {
    d.first().map_or_else(|| "invalid".to_owned(), describe)
}

/// A diagnostic as one line, with its position or input when it has one.
pub fn describe(d: &pw_script::Diagnostic) -> String {
    match (d.line, d.column, &d.input) {
        (Some(l), Some(c), _) => format!("line {l}:{c}: {}", d.message),
        (Some(l), None, _) => format!("line {l}: {}", d.message),
        (_, _, Some(i)) => format!("{i}: {}", d.message),
        _ => d.message.clone(),
    }
}

/// One document's run, waiting to be applied: the mount it was read from (at its revision and
/// disk baseline) and what the script made of it.
pub struct DocumentRun {
    pub path: PathBuf,
    /// `None` for a `Scope Run` script's scratch document.
    pub mount: Option<Mount>,
    pub result: pw_script::RunResult,
    /// Why the candidate cannot be applied (S0): changes outside the run's write authority
    /// (`script.scope-violation`), or a mutation after an incomplete read
    /// (`script.incomplete-read`). Empty when it can be offered for Apply.
    pub refused: Vec<Diagnostic>,
    /// What ran (an action id or a script file), as the change log names it at Apply.
    pub label: String,
}

impl DocumentRun {
    /// What changed, in words (`2 changed, 1 added, 1 removed`); empty when nothing did.
    pub fn summary(&self) -> String {
        let Some(m) = self.mount.as_ref().filter(|_| self.result.changed) else {
            return String::new();
        };
        let (changed, added, removed) =
            diff_counts(&m.acf.to_concept_file(), &self.result.candidate);
        let mut parts = vec![];
        if changed > 0 {
            parts.push(format!("{changed} changed"));
        }
        if added > 0 {
            parts.push(format!("{added} added"));
        }
        if removed > 0 {
            parts.push(format!("{removed} removed"));
        }
        if parts.is_empty() && self.result.changed {
            parts.push("roots changed".into());
        }
        parts.join(", ")
    }
}

fn diff_counts(before: &ConceptFile, after: &ConceptFile) -> (usize, usize, usize) {
    let old: BTreeMap<&str, _> = before.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let new: BTreeMap<&str, _> = after.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let changed = new
        .iter()
        .filter(|(k, b)| old.get(*k).is_some_and(|o| o != *b))
        .count();
    let added = new.keys().filter(|k| !old.contains_key(*k)).count();
    let removed = old.keys().filter(|k| !new.contains_key(*k)).count();
    (changed, added, removed)
}

/// The edit that turns `before` into `after`: changed and new blocks upserted (with new roots),
/// vanished blocks removed.
pub fn edit_between(before: &ConceptFile, after: &ConceptFile) -> Vec<Edit> {
    let old: BTreeMap<&str, _> = before.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let new_keys: BTreeSet<&str> = after.blocks.iter().map(|b| b.id.as_str()).collect();
    let upsert: Vec<_> = after
        .blocks
        .iter()
        .filter(|b| old.get(b.id.as_str()) != Some(b))
        .cloned()
        .collect();
    let roots: Vec<String> = after
        .roots
        .iter()
        .filter(|r| !before.roots.contains(r))
        .cloned()
        .collect();
    let removed: Vec<String> = before
        .blocks
        .iter()
        .filter(|b| !new_keys.contains(b.id.as_str()))
        .map(|b| b.id.clone())
        .collect();
    let mut edits = vec![];
    if !removed.is_empty() {
        edits.push(Edit::Remove { keys: removed });
    }
    if !upsert.is_empty() || !roots.is_empty() {
        edits.push(Edit::Upsert {
            blocks: upsert,
            roots,
        });
    }
    edits
}

/// What a run may run on: one file's blocks, a whole file, or the scratch document. The host
/// never widens a selection (S0): `Blocks` with nothing selected runs on nothing; callers that
/// mean every block say `AllBlocks`.
pub enum RunOn<'a> {
    /// These blocks (`Selected(keys)`): the run may change only them.
    Blocks {
        path: &'a Path,
        selected: &'a [String],
    },
    /// Every block of the file (`AllBlocks`).
    AllBlocks {
        path: &'a Path,
    },
    /// A whole file; `selected` is its `SelectedBlocks` (every block when empty).
    File {
        path: &'a Path,
        selected: &'a [String],
    },
    Scratch,
}

/// One run over its captured scope: a result per target, in captured order (`Err` for a
/// document that couldn't be read), one outcome over them all and how it was scheduled.
pub struct BatchRun {
    pub documents: Vec<Result<DocumentRun, String>>,
    /// Required `(suite, root)` pairs nothing started.
    pub missing: Vec<(String, String)>,
    pub outcome: Outcome,
    pub schedule: pw_script::Schedule,
}

/// A type `header` binds that's frozen in `m`.
fn frozen_type(header: &pw_script::ScriptHeader, m: &Mount) -> Option<String> {
    let frozen = |key: &String| m.acf.get(key).map(|b| b.ty);
    (header.types.keys())
        .find(|t| m.frozen.iter().any(|k| frozen(k) == Some(t.as_str())))
        .cloned()
}

/// Run `source` (already bound to `arguments`) on one document: mount it, run on a copy, and
/// keep the mount for [`apply`]. Nothing is written.
#[allow(clippy::too_many_arguments)]
pub fn run_document(
    source: &str,
    arguments: &pw_script::Arguments,
    on: RunOn,
    env: &Env,
    loaded: &Loaded,
    ws: &Workspace,
    limits: &pw_script::Limits,
    cancel: &AtomicBool,
    structural: bool,
) -> Result<DocumentRun, String> {
    let options = pw_script::Options::new(limits, cancel);
    run_documents(
        source,
        arguments,
        vec![on],
        env,
        loaded,
        ws,
        options,
        structural,
    )
    .documents
    .pop()
    .expect("one result per target")
}

/// Run `source` on the captured `targets`: each read once from the process's session for its
/// file (H1), at that session's revision, so Apply admits into the same session; then the
/// scheduler's jobs, then each candidate checked against the run's write authority. Nothing is
/// written.
#[allow(clippy::too_many_arguments)]
pub fn run_documents(
    source: &str,
    arguments: &pw_script::Arguments,
    targets: Vec<RunOn>,
    env: &Env,
    loaded: &Loaded,
    ws: &Workspace,
    options: pw_script::Options,
    structural: bool,
) -> BatchRun {
    let rel = |p: &Path| {
        ws.roots
            .iter()
            .find_map(|r| p.strip_prefix(&r.path).ok().map(|x| (r, x)))
            .map_or_else(
                || p.display().to_string(),
                |(r, x)| format!("{}/{}", r.id, x.to_string_lossy().replace('\\', "/")),
            )
    };
    // A frozen block keeps offsets the installed type doesn't share, so a script that binds that
    // type doesn't run on the file. Everything else about it was settled when the session started.
    let header = pw_script::header(source, env).ok();
    let snapshot = |path: &Path| -> Result<Mount, String> {
        let m = crate::acf::sessions().with(path, &loaded.registry, |m| Ok(m.clone()))?;
        match header.as_ref().and_then(|h| frozen_type(h, &m)) {
            Some(t) => Err(format!(
                "script.frozen-type: `{t}` is frozen in {}, so this script doesn't run on it",
                path.display()
            )),
            None => Ok(m),
        }
    };
    /// What a target needs after its jobs: its mount and its write authority.
    struct Read {
        path: PathBuf,
        mount: Option<Mount>,
        /// `None` = every block (`AllBlocks`).
        scope: Option<BTreeSet<String>>,
    }
    let mut reads = Vec::with_capacity(targets.len());
    let mut captured = Vec::with_capacity(targets.len());
    for on in targets {
        let read = (|| -> Result<(Read, pw_script::Target), String> {
            Ok(match on {
                RunOn::Scratch => (
                    Read {
                        path: PathBuf::new(),
                        mount: None,
                        scope: None,
                    },
                    pw_script::Target::Scratch,
                ),
                RunOn::Blocks { path, selected } => {
                    let m = snapshot(path)?;
                    let t = pw_script::Target::Rows {
                        doc: Arc::new(m.acf.clone()),
                        path: rel(path),
                        selected: selected.to_vec(),
                        file: false,
                    };
                    let scope = Some(selected.iter().cloned().collect());
                    (
                        Read {
                            path: path.to_path_buf(),
                            mount: Some(m),
                            scope,
                        },
                        t,
                    )
                }
                RunOn::AllBlocks { path } => {
                    let m = snapshot(path)?;
                    let t = pw_script::Target::Rows {
                        selected: m.acf.blocks().map(|b| b.id.to_owned()).collect(),
                        doc: Arc::new(m.acf.clone()),
                        path: rel(path),
                        file: false,
                    };
                    (
                        Read {
                            path: path.to_path_buf(),
                            mount: Some(m),
                            scope: None,
                        },
                        t,
                    )
                }
                RunOn::File { path, selected } => {
                    let m = snapshot(path)?;
                    let t = pw_script::Target::Rows {
                        doc: Arc::new(m.acf.clone()),
                        path: rel(path),
                        selected: selected.to_vec(),
                        file: true,
                    };
                    let scope = (!selected.is_empty()).then(|| selected.iter().cloned().collect());
                    (
                        Read {
                            path: path.to_path_buf(),
                            mount: Some(m),
                            scope,
                        },
                        t,
                    )
                }
            })
        })();
        match read {
            Ok((r, t)) => {
                reads.push(Ok(r));
                captured.push(t);
            }
            Err(e) => reads.push(Err(e)),
        }
    }
    crate::candidate::clear();
    let batch = pw_script::run_batch(source, arguments, captured, env, options);
    crate::candidate::clear();
    let mut results = batch.documents.into_iter();
    let mut outcome = batch.outcome;
    let documents = reads
        .into_iter()
        .map(|read| {
            let Read { path, mount, scope } = match read {
                Ok(r) => r,
                Err(e) => {
                    outcome = outcome.worst(Outcome::Crashed);
                    return Err(e);
                }
            };
            let mut result = results.next().expect("a result per captured target");
            let mut refused = Vec::new();
            if let (Some(m), true) = (&mount, result.changed) {
                refused = scope_violations(
                    &loaded.registry,
                    &m.acf.to_concept_file(),
                    &result,
                    scope.as_ref(),
                    structural,
                );
                if let Some(r) = result.reads.iter().find(|r| !r.complete) {
                    refused.push(Diagnostic {
                        rule: "script.incomplete-read",
                        subject: r.function.clone(),
                        message: format!(
                            "`{}` answered incompletely (truncated) at edit {}; a change that may depend on it is not applied (S0, v1)",
                            r.function, r.generation
                        ),
                    });
                }
            }
            // An `execute` job's results leave through evidence: it has nothing to Apply.
            if env.execute && result.changed {
                refused.push(Diagnostic {
                    rule: "script.execute-edit",
                    subject: path.display().to_string(),
                    message: "an action that runs programs changes no document: its results are evidence"
                        .to_owned(),
                });
            }
            if !refused.is_empty() {
                result.outcome = result.outcome.worst(Outcome::Failed);
                outcome = outcome.worst(Outcome::Failed);
            }
            Ok(DocumentRun {
                path,
                mount,
                result,
                refused,
                label: String::new(),
            })
        })
        .collect();
    BatchRun {
        documents,
        missing: batch.missing,
        outcome,
        schedule: batch.schedule,
    }
}

/// Apply a run's documents in captured order, each all or nothing (Nif Kit's publication rule).
/// The check of `cancel` before each commit is the one linearization point: a document
/// committed before it's seen stays committed and undoable, and a later one isn't touched.
/// Returns a result per document: what was committed, or why not.
pub fn apply_all(
    runs: &mut [DocumentRun],
    ws: &Workspace,
    loaded: &Loaded,
    cancel: &AtomicBool,
) -> Vec<Result<CommitReceipt, String>> {
    runs.iter_mut()
        .map(|run| {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("cancelled before it was applied".to_owned());
            }
            apply(run, ws, loaded)
        })
        .collect()
}

/// What an action's `execute` consent is bound to (ADR 0025 decision 5): its declaration and the
/// exact bytes of the script and every function source it loads, so changing a helper is
/// undecided again.
pub fn execution_digest(action: &Action, env: &Env) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let functions = pw_script::loaded_functions(&action.source, env).map_err(|d| describe(&d))?;
    let declaration = serde_json::json!({
        "id": action.id, "scope": action.scope, "blockTypes": action.block_types,
        "structural": action.structural, "execute": action.execute,
        "requires": action.requires, "limits": action.limits,
        "source": action.source,
        "functions": functions,
    });
    Ok(Sha256::digest(declaration.to_string().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// The most `execute` calls an action may ask for, and its longest wall clock.
pub const MAX_EXECUTE_CALLS: u32 = 1_000_000;
pub const MAX_WALL_CLOCK_SECONDS: u64 = 24 * 60 * 60;

/// A run's limits for this action: what its manifest asks, bounded by the host's maxima.
pub fn action_limits(action: &Action) -> pw_script::Limits {
    let mut limits = pw_script::Limits::default();
    if let Some(n) = action.limits.execute_calls {
        limits.execute_calls = n.min(MAX_EXECUTE_CALLS);
        limits.run.execute_calls = u64::from(limits.execute_calls);
    }
    if let Some(s) = action.limits.wall_clock_seconds {
        let seconds = s.min(MAX_WALL_CLOCK_SECONDS);
        limits.run.wall_clock = Some(std::time::Duration::from_secs(seconds));
    }
    limits
}

/// What an action requires, per root: `(suite, root id)`. `primary` is every primary root.
pub fn required(action: &Action, ws: &Workspace) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for r in &action.requires {
        if r.roots == "primary" {
            out.extend(ws.primary().map(|root| (r.suite.clone(), root.id.clone())));
        } else {
            out.push((r.suite.clone(), r.roots.clone()));
        }
    }
    out
}

/// The record of approvals an unattended host honours (ADR 0025 decision 5), beside the Work
/// Space's definition.
pub const APPROVALS: &str = "patchwork.approvals.json";

/// One approval: an action, its digest and the person who approved it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Approval {
    pub action: String,
    pub sha256: String,
    pub approved_by: String,
}

fn approvals_folder(ws: &Workspace) -> Option<PathBuf> {
    ws.file
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .or_else(|| ws.primary().next().map(|r| r.path.clone()))
}

/// The approvals as committed at `HEAD`: never the working file, so an uncommitted edit grants
/// nothing. No environment variable does either. It's only as strong as the repository's review.
pub fn committed_approvals(ws: &Workspace) -> Vec<Approval> {
    let Some(dir) = approvals_folder(ws) else {
        return Vec::new();
    };
    let shown = std::process::Command::new("git")
        .arg("-C")
        .arg(&dir)
        .args(["show", &format!("HEAD:./{APPROVALS}")])
        .output();
    match shown {
        Ok(out) if out.status.success() => serde_json::from_slice(&out.stdout).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Adds this action, as it is now, to the working record, for a person to review and commit.
/// Only a person's own command calls this: `by` must be `user:<name>`.
pub fn record_approval(
    loaded: &Loaded,
    host: &Host,
    ws: &Workspace,
    action: &str,
    by: &str,
) -> Result<PathBuf, String> {
    if !by.starts_with("user:") {
        return Err("an approval is a person's: PW_CALLER must be user:<name>".into());
    }
    let s = load(
        loaded,
        host,
        Some(&pw_store::prefs::data_dir().join("scripts")),
    );
    let a = s
        .catalogue
        .get(action)
        .ok_or_else(|| format!("no script `{action}`"))?;
    let functions = HostFunctions { host, ctx: None };
    let env = Env {
        registry: &loaded.registry,
        functions: &functions,
        namespace: &s.namespace,
        execute: true,
    };
    let sha256 = execution_digest(a, &env)?;
    let dir = approvals_folder(ws).ok_or("this Work Space has no folder")?;
    let path = dir.join(APPROVALS);
    let mut list: Vec<Approval> = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    list.retain(|x| x.action != action);
    list.push(Approval {
        action: action.to_owned(),
        sha256,
        approved_by: by.to_owned(),
    });
    let text = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
    std::fs::write(&path, text + "\n").map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// Why this action can't run yet: `Ok` when the action doesn't execute, the user allowed exactly
/// this source, or, on a headless host (`record`), a committed approval holds this digest. A
/// user's denial wins. An agent never decides: only the user's own command or the desktop's
/// Allow button writes an `allow`.
pub fn execution_allowed(
    action: &Action,
    env: &Env,
    record: Option<&Workspace>,
) -> Result<(), crate::Failure> {
    if !action.execute {
        return Ok(());
    }
    let digest =
        execution_digest(action, env).map_err(|e| crate::Failure::new("script.invalid", e))?;
    let how = format!(
        "allow it in the Scripts tab, or run `patchwork scripts allow {}` yourself",
        action.id
    );
    match crate::admission::Store::load().script_decision(&action.id, &digest) {
        Some(crate::admission::Decision::Allow) => Ok(()),
        None if record.is_some_and(|ws| {
            committed_approvals(ws)
                .iter()
                .any(|a| a.action == action.id && a.sha256 == digest)
        }) =>
        {
            Ok(())
        }
        Some(crate::admission::Decision::Deny) => Err(crate::Failure::new(
            "script.execute-denied",
            format!("you denied `{}`'s execution as it is now", action.id),
        )
        .recovery(how)),
        None => Err(crate::Failure::new(
            "script.execute-undecided",
            format!(
                "`{}` runs programs, and was never allowed as it is now (or a script or function it loads changed since)",
                action.id
            ),
        )
        .recovery(how)),
    }
}

/// Record the user's decision on an action's execution, as it is now. An agent never decides:
/// allowing needs `by` to be `user:<name>`, as a committed approval does. Refusing needs nobody.
pub fn decide(
    loaded: &Loaded,
    host: &Host,
    action: &str,
    allow: bool,
    by: &str,
) -> Result<String, String> {
    if allow && !by.starts_with("user:") {
        return Err("allowing an action is a person's: PW_CALLER must be user:<name>".into());
    }
    let s = load(
        loaded,
        host,
        Some(&pw_store::prefs::data_dir().join("scripts")),
    );
    let a = s
        .catalogue
        .get(action)
        .ok_or_else(|| format!("no script `{action}`"))?;
    if !a.execute {
        return Err(format!("`{action}` doesn't declare `execute: true`"));
    }
    let functions = HostFunctions { host, ctx: None };
    let env = Env {
        registry: &loaded.registry,
        functions: &functions,
        namespace: &s.namespace,
        execute: true,
    };
    let digest = execution_digest(a, &env)?;
    let mut store = crate::admission::Store::load();
    let decision = if allow {
        crate::admission::Decision::Allow
    } else {
        crate::admission::Decision::Deny
    };
    store.decide_script(action, &digest, decision);
    store.save()?;
    Ok(digest)
}

/// The blocks a run changed, for a preview: what each was and is, by key, bounded.
pub fn changes(before: &ConceptFile, after: &ConceptFile, max: usize) -> Value {
    const MAX_BLOCK_BYTES: usize = 16 * 1024;
    let old: BTreeMap<&str, _> = before.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let new: BTreeMap<&str, _> = after.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let keys: BTreeSet<&str> = old.keys().chain(new.keys()).copied().collect();
    let show = |b: Option<&&pw_core::acf::Block>| -> Value {
        let Some(b) = b else { return Value::Null };
        let v = serde_json::to_value(b).unwrap_or(Value::Null);
        if v.to_string().len() > MAX_BLOCK_BYTES {
            serde_json::json!({ "id": b.id, "truncated": true })
        } else {
            v
        }
    };
    let mut list = Vec::new();
    let mut total = 0usize;
    for k in keys {
        let (a, b) = (old.get(k), new.get(k));
        if a == b {
            continue;
        }
        total += 1;
        if list.len() < max {
            list.push(serde_json::json!({ "key": k, "before": show(a), "after": show(b) }));
        }
    }
    serde_json::json!({ "blocks": list, "total": total, "truncated": total > list.len() })
}

/// Keeps a run's emitted documents as new files in `dir`, each under a name no earlier output
/// took: an output never replaces a file. Returns the paths it saved and, if it stopped, why:
/// a run whose outputs couldn't be kept isn't a run that passed.
pub fn keep_outputs(
    outputs: &[pw_script::EmittedDocument],
    dir: &Path,
) -> (Vec<PathBuf>, Option<String>) {
    let mut kept = Vec::with_capacity(outputs.len());
    for o in outputs {
        match keep_output(o, dir) {
            Ok(path) => kept.push(path),
            Err(e) => return (kept, Some(e)),
        }
    }
    (kept, None)
}

fn keep_output(o: &pw_script::EmittedDocument, dir: &Path) -> Result<PathBuf, String> {
    {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let text = serde_json::to_string_pretty(&o.acf).map_err(|e| e.to_string())?;
        let stem = o.name.trim_end_matches(".acf");
        let mut n = 0u32;
        let path = loop {
            let name = if n == 0 {
                o.name.clone()
            } else {
                format!("{stem}-{n}.acf")
            };
            let path = dir.join(name);
            let created = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path);
            match created {
                Ok(mut f) => {
                    use std::io::Write;
                    f.write_all(text.as_bytes())
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    break path;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 10_000 => n += 1,
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
        };
        Ok(path)
    }
}

/// A run's console as a session of the Work Space's log, so `console:read` reads it (contract
/// `console.md`). Best effort: a log that can't be written never changes a run.
pub fn record_console(ws: &Workspace, script: &str, run: &BatchRun, cwd: &Path) {
    let Some(root) = pw_store::console::dir_for(ws) else {
        return;
    };
    let Ok(mut rec) = pw_store::console::Recorder::start(&root, "script", script, cwd) else {
        return;
    };
    for r in run.documents.iter() {
        match r {
            Ok(doc) => {
                for m in &doc.result.messages {
                    let level = match m.severity {
                        pw_script::Severity::Info => "output",
                        pw_script::Severity::Warning => "warning",
                        pw_script::Severity::Error => "error",
                    };
                    let line = match (&m.job, m.line) {
                        (Some(j), Some(l)) => format!("{j}:{l}: {}", m.text),
                        (None, Some(l)) => format!("{l}: {}", m.text),
                        _ => m.text.clone(),
                    };
                    rec.line(m.severity == pw_script::Severity::Error, level, &line);
                }
                if let Some(e) = &doc.result.error {
                    rec.line(true, "error", &describe(e));
                }
            }
            Err(e) => rec.line(true, "error", e),
        }
    }
    rec.line(false, "output", &format!("outcome: {}", run.outcome.word()));
    let passed = run.outcome == Outcome::Passed;
    rec.finish("exited", Some(i32::from(!passed)));
}

/// What a run may change (S0, design §2 decision 1). Under `Selected(keys)` (`selected` is
/// `Some`): fields and names of selected blocks. With `structural`, also: adding blocks owned
/// (directly, or through other added blocks) by a selected block, removing or rekeying selected
/// blocks, and changing selected blocks' links and types; roots only under `AllBlocks`. A block
/// removed and created again under its key is a new block, never the removed one. Another
/// block may change only as the consequence of an authorized removal or rekey (links to the
/// removed block dropped, links to the rekeyed block renamed, and likewise in the roots); any
/// other change to the roots needs the whole file. Under `AllBlocks`: any field or
/// name; structural changes need `structural`.
pub fn scope_violations(
    reg: &pw_core::registry::Registry,
    base: &ConceptFile,
    run: &pw_script::RunResult,
    selected: Option<&std::collections::BTreeSet<String>>,
    structural: bool,
) -> Vec<Diagnostic> {
    const MAX: usize = 50;
    let cand = &run.candidate;
    // Original id → final id, through every rename in order.
    let mut fwd: BTreeMap<String, String> = BTreeMap::new();
    for (from, to) in &run.renames {
        let orig = fwd
            .iter()
            .find(|(_, v)| *v == from)
            .map(|(k, _)| k.clone())
            .unwrap_or_else(|| from.clone());
        fwd.insert(orig, to.clone());
    }
    let recreated: std::collections::BTreeSet<&str> =
        run.recreated.iter().map(String::as_str).collect();
    let final_of = |id: &str| fwd.get(id).cloned().unwrap_or_else(|| id.to_owned());
    let cand_by: HashMap<&str, &pw_core::acf::Block> =
        cand.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let allowed = |orig: &str| selected.is_none_or(|s| s.contains(orig));
    let mut out: Vec<Diagnostic> = Vec::new();
    let mut push = |subject: &str, message: String| {
        if out.len() < MAX {
            out.push(Diagnostic {
                rule: "script.scope-violation",
                subject: subject.to_owned(),
                message,
            });
        }
    };
    let structural_ok = |orig: &str| structural && allowed(orig);
    let removed: std::collections::BTreeSet<String> = base
        .blocks
        .iter()
        .filter(|b| {
            recreated.contains(b.id.as_str()) || !cand_by.contains_key(final_of(&b.id).as_str())
        })
        .map(|b| b.id.clone())
        .collect();
    let why = |orig: &str| {
        if !allowed(orig) {
            "it is outside the run's selection"
        } else {
            "the action does not declare `structural: true`"
        }
    };
    for b in &base.blocks {
        let orig = b.id.as_str();
        if removed.contains(orig) {
            if !structural_ok(orig) {
                let what = if recreated.contains(orig) {
                    "removes and creates again"
                } else {
                    "removes"
                };
                push(orig, format!("the run {what} `{orig}`, but {}", why(orig)));
            }
            continue;
        }
        let fin = final_of(orig);
        let Some(c) = cand_by.get(fin.as_str()) else {
            continue;
        };
        if fin != orig && !structural_ok(orig) {
            push(
                orig,
                format!("the run rekeys `{orig}` to `{fin}`, but {}", why(orig)),
            );
        }
        if (c.name != b.name || c.fields != b.fields) && !allowed(orig) {
            push(
                orig,
                format!("the run changes `{orig}`'s fields or name, but it is outside the run's selection"),
            );
        }
        if c.ty != b.ty && !structural_ok(orig) {
            push(
                orig,
                format!("the run changes `{orig}`'s type, but {}", why(orig)),
            );
        }
        // Links, with the consequences of authorized removals and rekeys applied to the base.
        let normalized: BTreeMap<String, Vec<String>> = b
            .links
            .iter()
            .map(|(label, targets)| {
                let ts: Vec<String> = targets
                    .iter()
                    .filter(|t| !removed.contains(t.as_str()) || !structural_ok(t))
                    .map(|t| {
                        if structural_ok(t) {
                            final_of(t)
                        } else {
                            t.clone()
                        }
                    })
                    .collect();
                (label.clone(), ts)
            })
            .filter(|(_, ts)| !ts.is_empty())
            .collect();
        if normalized != c.links && !structural_ok(orig) {
            push(
                orig,
                format!("the run changes `{orig}`'s links, but {}", why(orig)),
            );
        }
    }
    // Added blocks: owned, through other added blocks, by a selected block.
    let from_base: std::collections::BTreeSet<String> = base
        .blocks
        .iter()
        .filter(|b| !removed.contains(&b.id))
        .map(|b| final_of(&b.id))
        .collect();
    let back: HashMap<String, String> = fwd.iter().map(|(k, v)| (v.clone(), k.clone())).collect();
    let rows = cand.document(reg);
    let owners = rows
        .as_ref()
        .map(|r| pw_core::acf::owners(reg, r))
        .unwrap_or_default();
    for c in cand.blocks.iter().filter(|c| !from_base.contains(&c.id)) {
        if !structural {
            push(
                &c.id,
                format!(
                    "the run adds `{}`, but the action does not declare `structural: true`",
                    c.id
                ),
            );
            continue;
        }
        if selected.is_none() {
            continue;
        }
        let mut cur = c.id.as_str();
        let mut ok = false;
        for _ in 0..=cand.blocks.len() {
            let Some(o) = owners.get(cur) else { break };
            if from_base.contains(*o) {
                let orig = back.get(*o).map(String::as_str).unwrap_or(o);
                ok = allowed(orig);
                break;
            }
            cur = o;
        }
        if !ok {
            push(
                &c.id,
                format!(
                    "the run adds `{}`, which is not owned by a selected block",
                    c.id
                ),
            );
        }
    }
    // The roots, with the consequences of authorized removals and rekeys applied.
    let base_roots: Vec<String> = base
        .roots
        .iter()
        .filter(|r| !(removed.contains(*r) && structural_ok(r)))
        .map(|r| {
            if structural_ok(r) {
                final_of(r)
            } else {
                r.clone()
            }
        })
        .collect();
    if base_roots != cand.roots && !(structural && selected.is_none()) {
        push(
            "acf",
            "the run changes the file's roots, which needs `structural: true` and the whole file"
                .to_owned(),
        );
    }
    out
}

/// What Apply committed: the exact bytes the save replaced and wrote, from inside its lock, so
/// Undo never takes another writer's save for the run's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitReceipt {
    pub path: PathBuf,
    pub prior: Vec<u8>,
    pub written: Vec<u8>,
}

/// Admit a run's candidate through its mount in **one** step (S0): refused if the run was
/// refused (scope, incomplete reads); otherwise the revision it was read at must be current,
/// the candidate must have no problem the base did not have (compared by identity, the run's
/// renames applied), and the file on disk must still be the one read. All or nothing. Returns
/// what was committed, for Undo.
pub fn apply(
    run: &mut DocumentRun,
    ws: &Workspace,
    loaded: &Loaded,
) -> Result<CommitReceipt, String> {
    if !run.refused.is_empty() {
        return Err(run
            .refused
            .iter()
            .take(5)
            .map(|x| format!("{}: {} — {}", x.rule, x.subject, x.message))
            .collect::<Vec<_>>()
            .join("; "));
    }
    let m = run
        .mount
        .as_ref()
        .ok_or("a scratch document has nothing to apply")?;
    if !run.result.changed {
        return Err("nothing changed".into());
    }
    let reg = &loaded.registry;
    // Mounted ACFs are read once for this Apply.
    let mut cache = pw_store::mount::MountCache::new();
    let base_problems = m.acf.validate_mounted(reg, &cache.mounts_for(ws, &m.acf));
    let before = pw_script::vm::problem_identities(&base_problems, &run.result.renames);
    let mounts = cache.mounts_for(ws, &run.result.candidate);
    let check = |acf: &pw_core::document::Document| -> Vec<Diagnostic> {
        acf.validate_mounted(reg, &mounts)
            .into_iter()
            .filter(|x| !before.contains(&(x.rule, x.subject.clone(), x.message.clone())))
            .collect()
    };
    // One admission into the file's session (H1): refused when anything in this process edited
    // the file since the run read it (another revision), or another process did (the save's
    // baseline check).
    // Pending influence proposals on the blocks the run changes must be decided first (D10).
    let base = m.acf.to_concept_file();
    pending_admits(ws, &m.path, &base, &run.result.candidate)?;
    let packs = loaded.pack_identities();
    let read_at = m.revision;
    let candidate = stamped(reg, &base, &run.result.candidate)?;
    let actor = pw_store::changes::Actor::Script(run.label.clone());
    let (saved, log) = crate::acf::sessions().edit(&m.path, reg, actor, None, |s| {
        s.admit(read_at, candidate, reg, check).map_err(|d| {
            d.iter()
                .take(5)
                .map(|x| format!("{}: {} — {}", x.rule, x.subject, x.message))
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        s.save_receipted(ws, reg, &packs)
    })?;
    if let Some(e) = log {
        eprintln!("[script] {}: {e}", m.path.display());
    }
    Ok(CommitReceipt {
        path: m.path.clone(),
        prior: saved.prior,
        written: saved.written,
    })
}

/// The candidate with its changed notes stamped, as every edit is: the host sets `author`,
/// `created` and `updated`, and a script never supplies a time.
fn stamped(
    reg: &pw_core::registry::Registry,
    base: &ConceptFile,
    candidate: &ConceptFile,
) -> Result<ConceptFile, String> {
    let mut out = candidate.clone();
    let rows = base.document(reg)?;
    for edit in edit_between(base, candidate) {
        if let Edit::Upsert { blocks, .. } = crate::acf::stamp_notes(reg, &rows, edit)? {
            for b in blocks {
                if let Some(slot) = out.blocks.iter_mut().find(|x| x.id == b.id) {
                    *slot = b;
                }
            }
        }
    }
    Ok(out)
}

/// Refused when a pending influence proposal (ADR 0022 D10) anchors a block `after` changes
/// from `before` in `path`: a script writes without considerations, so they are decided first.
fn pending_admits(
    ws: &Workspace,
    path: &Path,
    before: &ConceptFile,
    after: &ConceptFile,
) -> Result<(), String> {
    if ws.is_edits_acf(path) {
        return Ok(());
    }
    // A configured edits ACF that is missing refuses (influence state unavailable).
    let all = pw_store::influence::proposals(ws)?;
    let keys = pw_store::influence::changed_keys(before, after);
    pw_store::influence::admit_acf(&all, &ws.acf_identity(path), &keys, &[], None)
}

/// Undo an applied run: write `prior` back, only while the file is still exactly what the run
/// wrote (`written`), so a later change is never lost. Under the file's save lock, through a
/// temporary file of this process's own, and refused like any write over a block a pending
/// influence proposal anchors (D10).
pub fn undo(ws: &Workspace, path: &Path, prior: &[u8], written: &[u8]) -> Result<(), String> {
    let _lock = pw_store::mount::SaveLock::take(path)?;
    let now = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if now != written {
        return Err(format!(
            "{} changed after the run: Undo would lose that change",
            path.display()
        ));
    }
    if let (Ok(w), Ok(p)) = (
        pw_core::encoding::read_acf(written),
        pw_core::encoding::read_acf(prior),
    ) {
        pending_admits(ws, path, &w, &p)?;
    }
    pw_store::files::replace_bytes_locked(path, prior)
}

/// An action by id, or a script file (`.pws`) read bounded, as source text.
pub fn source_of(
    scripts: &Scripts,
    script: &str,
    cwd: &Path,
) -> Result<(String, Option<Action>), String> {
    if let Some(a) = scripts.catalogue.get(script) {
        return Ok((a.source.clone(), Some(a.clone())));
    }
    let p = if Path::new(script).is_absolute() {
        PathBuf::from(script)
    } else {
        cwd.join(script)
    };
    let len = std::fs::metadata(&p)
        .map_err(|_| format!("no script `{script}`: neither an action id nor a .pws file"))?
        .len();
    if len > catalogue::MAX_FILE_BYTES {
        return Err(format!(
            "{}: {len} bytes (at most {})",
            p.display(),
            catalogue::MAX_FILE_BYTES
        ));
    }
    let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok((text, None))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_script_binding_a_type_frozen_in_a_file_is_refused_there() {
        let pack = |ty: &str| {
            let text = format!(
                r#"{{"namespace":"p","types":[{{"id":"t","number":1,"title":"T","fields":[
                    {{"name":"a","number":1,"type":"{ty}"}}]}}]}}"#
            );
            let (reg, d) = pw_core::registry::Registry::build([(
                "p".to_owned(),
                serde_json::from_str(&text).unwrap(),
            )]);
            assert!(d.is_empty(), "{d:?}");
            reg
        };
        let cf: pw_core::acf::ConceptFile = serde_json::from_str(
            r#"{"schemaVersion":1,"blocks":[{"id":"x","type":"p.t","fields":{"a":1}}]}"#,
        )
        .unwrap();
        let bytes =
            pw_core::encoding::encode(&cf, &pack("int"), &Default::default(), None).unwrap();
        let dir = std::env::temp_dir().join(format!("pw-frozen-type-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("f.acf");
        std::fs::write(&path, bytes).unwrap();
        let bound = pw_script::ScriptHeader {
            types: [("p.t".to_owned(), String::new())].into(),
            ..Default::default()
        };
        // Retyped, the block is frozen, and a script binding the type is refused.
        let m = Mount::open(&path, &pack("string")).unwrap();
        assert_eq!(frozen_type(&bound, &m).as_deref(), Some("p.t"));
        assert_eq!(frozen_type(&Default::default(), &m), None);
        // The same file under its own type isn't.
        let m = Mount::open(&path, &pack("int")).unwrap();
        assert_eq!(frozen_type(&bound, &m), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;
    use pw_core::acf::Block;

    fn block(id: &str, name: &str) -> Block {
        Block {
            id: id.into(),
            ty: "t".into(),
            template: None,
            name: Some(name.into()),
            fields: Default::default(),
            links: Default::default(),
        }
    }

    #[test]
    fn edits_upsert_changes_and_remove_what_vanished() {
        let before = ConceptFile {
            schema_version: 1,
            roots: vec!["a".into()],
            blocks: vec![block("a", "A"), block("b", "B"), block("c", "C")],
        };
        let after = ConceptFile {
            schema_version: 1,
            roots: vec!["a".into(), "d".into()],
            blocks: vec![block("a", "A"), block("b", "B2"), block("d", "D")],
        };
        let edits = edit_between(&before, &after);
        assert_eq!(edits.len(), 2);
        assert_eq!(
            edits[0],
            Edit::Remove {
                keys: vec!["c".into()]
            }
        );
        match &edits[1] {
            Edit::Upsert { blocks, roots } => {
                let ids: Vec<&str> = blocks.iter().map(|b| b.id.as_str()).collect();
                assert_eq!(ids, ["b", "d"]);
                assert_eq!(roots, &["d".to_owned()]);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(diff_counts(&before, &after), (1, 1, 1));
        assert!(edit_between(&before, &before).is_empty());
    }

    #[test]
    fn undo_restores_only_what_the_run_wrote() {
        let dir = std::env::temp_dir().join(format!("pw-script-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.acf");
        std::fs::write(&f, b"after").unwrap();
        let ws = Workspace::implicit(&dir);
        undo(&ws, &f, b"before", b"after").unwrap();
        let restored = std::fs::read(&f).unwrap();
        std::fs::write(&f, b"edited later").unwrap();
        let refused = undo(&ws, &f, b"before", b"after");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(restored, b"before");
        assert!(refused.unwrap_err().contains("changed after the run"));
    }
}

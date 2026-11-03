//! PatchScript in the host (`docs/contracts/patchscript.md`, ADR 0017): the master registry's
//! functions as a script's [`pw_script::Functions`], the plugins' script catalogue and
//! namespace, and running a script on ACF files through their mounts, so a run's changes are
//! admitted like any other edit — revision-checked, validated as a whole, saved only if the file
//! on disk is still the one read.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use pw_core::acf::ConceptFile;
use pw_core::registry::Diagnostic;
use pw_plugins::{Component, Loaded};
use pw_script::catalogue::{self, Action, ActionScope, Catalogue, Problem};
use pw_script::{Env, FunctionSig, Namespace, ParamKind, ScriptMetadata};
use pw_store::mount::{Edit, Mount};
use pw_store::workspace::Workspace;
use serde_json::{Map, Value};

use crate::{Context, Effects, Host, ParamType};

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
            write: f.decl.effects == Effects::Write,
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
                } => Some(catalogue::Component {
                    plugin: &p.manifest.id,
                    folder: &p.path,
                    id,
                    title,
                    functions,
                    actions,
                }),
                _ => None,
            })
        })
        .collect()
}

/// Read and validate every script: the plugins' (the namespace from their `Scope Function`
/// sources) and, when `saved` names the data folder's `scripts/`, the user's copies. A script
/// that does not validate is left out of the catalogue with a problem, except a saved copy,
/// which stays so it can be fixed (its metadata is missing then).
pub fn load(loaded: &Loaded, host: &Host, saved: Option<&Path>) -> Scripts {
    let mut catalogue = catalogue::read(&components(loaded));
    let (namespace, diags) = Namespace::new(&catalogue.functions);
    catalogue
        .problems
        .extend(diags.into_iter().map(|d| Problem {
            plugin: "namespace".into(),
            message: d.message,
        }));
    let functions = HostFunctions { host, ctx: None };
    let env = Env {
        registry: &loaded.registry,
        functions: &functions,
        namespace: &namespace,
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
            let v = pw_script::validate(&a.source, &env);
            match v.metadata {
                Some(m) if v.valid => Ok(scope_word(&m).to_owned()),
                _ => Err(first_error(&v.diagnostics)),
            }
        },
        |t| loaded.registry.get(t).is_some(),
    );
    for a in &catalogue.actions {
        if let Some(m) = pw_script::validate(&a.source, &env).metadata {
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
    if let Some(dir) = saved {
        let (copies, problems) = catalogue::saved(dir);
        catalogue.problems.extend(problems);
        for mut a in copies {
            let v = pw_script::validate(&a.source, &env);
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
        let Some(m) = &self.mount else {
            return String::new();
        };
        let (changed, added, removed) = diff_counts(&m.acf, &self.result.candidate);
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
    let rel = |p: &Path| {
        ws.roots
            .iter()
            .find_map(|r| p.strip_prefix(&r.path).ok().map(|x| (r, x)))
            .map_or_else(
                || p.display().to_string(),
                |(r, x)| format!("{}/{}", r.id, x.to_string_lossy().replace('\\', "/")),
            )
    };
    let packs = loaded.pack_identities();
    // The run reads its document from the process's session for it (H1), at that session's
    // revision; Apply admits into the same session.
    let snapshot = |path: &Path| {
        crate::acf::sessions().with(path, &loaded.registry, &packs, |m| Ok(m.clone()))
    };
    // The write authority: `None` = every block (`AllBlocks`).
    let mut scope: Option<std::collections::BTreeSet<String>> = None;
    let (path, mount, target) = match on {
        RunOn::Scratch => (PathBuf::new(), None, pw_script::Target::Scratch),
        RunOn::Blocks { path, selected } => {
            let m = snapshot(path)?;
            scope = Some(selected.iter().cloned().collect());
            let t = pw_script::Target::Blocks {
                acf: m.acf.clone(),
                path: rel(path),
                selected: selected.to_vec(),
            };
            (path.to_path_buf(), Some(m), t)
        }
        RunOn::AllBlocks { path } => {
            let m = snapshot(path)?;
            let t = pw_script::Target::Blocks {
                selected: m.acf.blocks.iter().map(|b| b.id.clone()).collect(),
                acf: m.acf.clone(),
                path: rel(path),
            };
            (path.to_path_buf(), Some(m), t)
        }
        RunOn::File { path, selected } => {
            let m = snapshot(path)?;
            if !selected.is_empty() {
                scope = Some(selected.iter().cloned().collect());
            }
            let t = pw_script::Target::File {
                acf: m.acf.clone(),
                path: rel(path),
                selected: selected.to_vec(),
            };
            (path.to_path_buf(), Some(m), t)
        }
    };
    crate::candidate::clear();
    let result = pw_script::run(source, arguments, target, env, limits, cancel);
    crate::candidate::clear();
    let mut refused = Vec::new();
    if let (Some(m), true) = (&mount, result.changed) {
        refused = scope_violations(
            &loaded.registry,
            &m.acf,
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
    Ok(DocumentRun {
        path,
        mount,
        result,
        refused,
        label: String::new(),
    })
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
    let owners = pw_core::acf::owners(reg, cand);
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

/// Admit a run's candidate through its mount in **one** step (S0): refused if the run was
/// refused (scope, incomplete reads); otherwise the revision it was read at must be current,
/// the candidate must have no problem the base did not have (compared by identity, the run's
/// renames applied), and the file on disk must still be the one read. All or nothing. Returns
/// the document's prior bytes, for Undo.
pub fn apply(run: &mut DocumentRun, ws: &Workspace, loaded: &Loaded) -> Result<Vec<u8>, String> {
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
    let prior = std::fs::read(&m.path).map_err(|e| format!("{}: {e}", m.path.display()))?;
    let reg = &loaded.registry;
    // Mounted ACFs are read once for this Apply.
    let mut cache = pw_store::mount::MountCache::new();
    let base_problems = m.acf.validate_mounted(reg, &cache.mounts_for(ws, &m.acf));
    let before = pw_script::vm::problem_identities(&base_problems, &run.result.renames);
    let mounts = cache.mounts_for(ws, &run.result.candidate);
    let check = |acf: &ConceptFile| -> Vec<Diagnostic> {
        acf.validate_mounted(reg, &mounts)
            .into_iter()
            .filter(|x| !before.contains(&(x.rule, x.subject.clone(), x.message.clone())))
            .collect()
    };
    // One admission into the file's session (H1): refused when anything in this process edited
    // the file since the run read it (another revision), or another process did (the save's
    // baseline check).
    // Pending influence proposals on the blocks the run changes must be decided first (D10).
    pending_admits(ws, &m.path, &m.acf, &run.result.candidate)?;
    let packs = loaded.pack_identities();
    let read_at = m.revision;
    let candidate = run.result.candidate.clone();
    let actor = pw_store::changes::Actor::Script(run.label.clone());
    let (_, log) = crate::acf::sessions().edit(&m.path, reg, &packs, actor, None, |s| {
        s.admit(read_at, candidate, check).map_err(|d| {
            d.iter()
                .take(5)
                .map(|x| format!("{}: {} — {}", x.rule, x.subject, x.message))
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        s.save(ws, reg, &packs)
    })?;
    if let Some(e) = log {
        eprintln!("[script] {}: {e}", m.path.display());
    }
    Ok(prior)
}

/// Refused when a pending influence proposal (ADR 0022 D10) anchors a block `after` changes
/// from `before` in `path`: a script writes without considerations, so they are decided first.
fn pending_admits(
    ws: &Workspace,
    path: &Path,
    before: &ConceptFile,
    after: &ConceptFile,
) -> Result<(), String> {
    let Some(edits) = ws
        .edits
        .as_deref()
        .filter(|e| e.is_file() && !ws.is_edits_acf(path))
    else {
        return Ok(());
    };
    let all = pw_store::influence::read(&pw_store::mount::View::open(edits)?)?;
    let old: BTreeMap<&str, &pw_core::acf::Block> =
        before.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let new: BTreeMap<&str, &pw_core::acf::Block> =
        after.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let keys: BTreeSet<String> = old
        .keys()
        .chain(new.keys())
        .filter(|k| old.get(*k) != new.get(*k))
        .map(|k| (*k).to_owned())
        .collect();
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
    use super::*;
    use pw_core::acf::Block;

    fn block(id: &str, name: &str) -> Block {
        Block {
            id: id.into(),
            ty: "t".into(),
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

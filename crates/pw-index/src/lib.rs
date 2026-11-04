//! Code graph indexer (`sys.index`, ADR 0006): hosts language packs over the pack protocol and
//! turns their output into **facts** about a primary root: build units, entities (items with
//! spans and fingerprints), references and the pack's declared limits. Nothing here knows Rust;
//! a pack does. Without a pack the facts are absent and callers fall back to the syntax tier
//! in `pw_isolate::code` (whole files, manifest lines), saying so.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub mod blocks;
pub mod generations;
pub mod pack;
pub mod query;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// What a template's tags mean to core code: the language-neutral classes of the pack protocol
/// ([language-packs](../../docs/design/language-packs.md)). A pack's plugin declares them on its
/// templates; nothing here names a language's items.
pub mod class {
    /// Can be called: a function, however its language spells it.
    pub const CALLABLE: &str = "code.callable";
    /// Called through a receiver or a type, so the syntax tier can't resolve its callers.
    pub const METHOD: &str = "code.method";
    /// A contract other types implement: calls through it are dispatched.
    pub const INTERFACE: &str = "code.interface";
    /// A type with members, which change with it.
    pub const CONTAINER: &str = "code.container";
    pub const MODULE: &str = "code.module";
    /// An implementation block: it stands for the type it's written for.
    pub const IMPL: &str = "code.impl";
    /// Another name for an item elsewhere: its `target`.
    pub const REEXPORT: &str = "code.reexport";
    pub const MACRO: &str = "code.macro";
    pub const TEST: &str = "code.test";
    /// Structure under an item (a field, a variant, a parameter, a closure), not an item itself:
    /// no path, selector or impact report resolves to one.
    pub const PART: &str = "code.part";
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub start_line: u32,
    pub end_line: u32,
    pub start_byte: usize,
    pub end_byte: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Entity {
    pub file: String,
    pub krate: String,
    pub path: String,
    pub name: String,
    /// What it is: a registered template (ADR 0024). A fact stores this and its base type, and
    /// reads its label and tags from the registry.
    pub template: String,
    /// The block type it's stored as, which the template classifies.
    pub base: String,
    /// The template's tags, as the pack declared them or the registry resolved them. Read with
    /// [`Entity::is`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The template isn't registered, so its tags are unknown: `tags` being empty doesn't mean
    /// it has none. `check` lists these.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unresolved: bool,
    pub span: Span,
    pub fingerprint: String,
    /// Its header as written: a function's parameters, a type's generics, a field's type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    pub public: bool,
    /// The qualified path of what it's written in, when that isn't its module: the type a field
    /// or method belongs to, the trait of a trait item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// A narrower visibility than `public`, as written (`pub(crate)`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
    /// Attributes that change what it means, as written (`cfg(windows)`, `derive(Clone)`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attrs: Vec<String>,
    /// How a callable takes its receiver (`&self`), when it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver: Option<String>,
    /// A callable's modifiers (`async`, `unsafe`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub qualifiers: Vec<String>,
    /// What a re-export names: the qualified path, when syntax resolution succeeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// The type an implementation is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_type: Option<String>,
    /// The interface an implementation implements.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implements: Option<String>,
}

impl Entity {
    /// Whether its template carries `tag` (see [`class`]).
    pub fn is(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub file: String,
    pub line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub kind: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UnitTarget {
    pub kind: Vec<String>,
    pub name: String,
    pub krate: String,
    pub src: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Dep {
    pub package: String,
    pub name: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub optional: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Unit {
    pub package: String,
    pub version: String,
    pub manifest: String,
    pub dir: String,
    pub workspace: String,
    pub targets: Vec<UnitTarget>,
    pub deps: Vec<Dep>,
}

/// What a pack reported about a primary root.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Facts {
    /// `rust 0.1.0 (syntax)`: which pack, version and analysis tier produced these.
    #[serde(default)]
    pub pack: String,
    pub units: Vec<Unit>,
    pub entities: Vec<Entity>,
    pub references: Vec<Reference>,
    pub files: Vec<String>,
    pub unsupported: Vec<String>,
    pub problems: Vec<String>,
    /// The same limits, structured (protocol `limits`): each names the root-relative `file` or
    /// the `krate` it is about, or neither (the whole inventory). Absent from older packs.
    #[serde(default)]
    pub limits: Vec<FactLimit>,
    /// Paths to entities, built on the first lookup: every reference of a check asks.
    #[serde(skip)]
    #[schemars(skip)]
    by_path: PathIndex,
}

/// Each path's first entity that's an item ([`class::PART`] isn't), with the entity list it was
/// built from: replaced entities make it stale, and it's rebuilt.
#[derive(Debug, Default)]
struct PathIndex(Mutex<Option<IndexedPaths>>);

#[derive(Debug)]
struct IndexedPaths {
    /// The list's address and length.
    list: (usize, usize),
    first: Arc<HashMap<String, usize>>,
}

impl Clone for PathIndex {
    fn clone(&self) -> PathIndex {
        PathIndex::default()
    }
}

/// One pack limit, structured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FactLimit {
    pub problem: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub krate: Option<String>,
    pub text: String,
}

impl Facts {
    /// The entity a qualified path names, following re-exports (bounded). A re-export whose
    /// target the pack could not resolve names nothing it knows (`None`), never its own `use`
    /// line: callers report such a path as unresolved instead of binding to the re-export.
    pub fn entity(&self, path: &str) -> Option<&Entity> {
        let first = self.paths();
        let mut p = path.to_owned();
        for _ in 0..8 {
            let e = &self.entities[*first.get(&p)?];
            match (e.is(class::REEXPORT), &e.target) {
                (true, Some(t)) => p = t.clone(),
                (true, None) => return None,
                _ => return Some(e),
            }
        }
        None
    }

    fn paths(&self) -> Arc<HashMap<String, usize>> {
        let list = (self.entities.as_ptr() as usize, self.entities.len());
        let mut index = self.by_path.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = index.as_ref().filter(|i| i.list == list) {
            return i.first.clone();
        }
        let mut first = HashMap::with_capacity(self.entities.len());
        for (i, e) in self.entities.iter().enumerate() {
            if !e.is(class::PART) {
                first.entry(e.path.clone()).or_insert(i);
            }
        }
        let first = Arc::new(first);
        *index = Some(IndexedPaths {
            list,
            first: first.clone(),
        });
        first
    }

    /// Entities whose template isn't registered, with how many of each (ADR 0024).
    pub fn unresolved_templates(&self) -> std::collections::BTreeMap<String, usize> {
        let mut out = std::collections::BTreeMap::new();
        for e in self.entities.iter().filter(|e| e.unresolved) {
            *out.entry(e.template.clone()).or_default() += 1;
        }
        out
    }

    /// Marks entities whose template `reg` doesn't hold as unresolved, for facts that came straight
    /// from a pack rather than through the registry. Their tags were the pack's; a registry that
    /// doesn't know the template can't say them.
    pub fn resolve_templates(&mut self, reg: &pw_core::registry::Registry) {
        for e in self.entities.iter_mut() {
            if !e.template.is_empty() && reg.template(&e.template).is_none() {
                e.unresolved = true;
                e.tags.clear();
            }
        }
    }

    /// How many entities of each template, by id.
    pub fn templates(&self) -> std::collections::BTreeMap<String, usize> {
        let mut out = std::collections::BTreeMap::new();
        for e in &self.entities {
            *out.entry(e.template.clone()).or_default() += 1;
        }
        out
    }
}

/// Where a persistent name (an item selector or a Stitch symbol) was bound in a snapshot:
/// remembered so the next snapshot can say a name was lost and suggest candidates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub path: String,
    pub file: String,
    pub line: u32,
    pub kind: String,
    pub fingerprint: String,
    /// The claim it was observed for (the selector or symbol as written): history is used for a
    /// name only while its claim is unchanged (H3, compatibility per claim). Empty in histories
    /// written before.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub claim: String,
}

/// A binding history as stored: whose it is, what it was observed with, and the bindings.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct History {
    /// The ACF's identity.
    acf: String,
    /// The pack that made the observations (`rust 0.1.0 (syntax)`).
    #[serde(default)]
    pack: String,
    /// A digest of the claims they were observed against.
    #[serde(default)]
    claims: String,
    /// Bumped by every save: an analysis publishes only over the generation it read.
    #[serde(default)]
    generation: u64,
    bindings: std::collections::BTreeMap<String, Binding>,
}

/// An ACF's binding history as read, with what a reader should know about it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRead {
    pub bindings: std::collections::BTreeMap<String, Binding>,
    pub file: PathBuf,
    /// The generation read (0: none yet); a save names it.
    pub generation: u64,
    /// Seeded from the shared history, unreadable, another ACF's file, another pack, claims
    /// changed since: never silent (rule 5).
    pub notes: Vec<String>,
}

/// `acf`'s bindings from its last snapshot, kept in `file` (one file per ACF, named by
/// `pw_store::siblings::binding_history`; H3). `pack` and `claims` (a digest of the ACF's claims)
/// are what the caller observes with now: history from another pack is reported and not used
/// (its paths and fingerprints are another tier's); claims changed since are reported, and each
/// binding is still used for its own claim while that claim is unchanged (`Binding::claim`). With
/// no history of its own, there is none.
pub fn load_bindings(file: &Path, acf: &str, pack: &str, claims: &str) -> HistoryRead {
    let file = file.to_path_buf();
    let mut notes = Vec::new();
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            notes.push(format!(
                "{}: unreadable ({e}); no rename memory used",
                file.display()
            ));
            return HistoryRead {
                bindings: Default::default(),
                file,
                generation: 0,
                notes,
            };
        }
    };
    let Some(text) = text else {
        return HistoryRead {
            bindings: Default::default(),
            file,
            generation: 0,
            notes,
        };
    };
    let h: History = match serde_json::from_str(&text) {
        Ok(h) => h,
        Err(e) => {
            notes.push(format!(
                "{}: does not parse ({e}); no rename memory used, and the next save sets it aside as .corrupt",
                file.display()
            ));
            return HistoryRead {
                bindings: Default::default(),
                file,
                generation: 0,
                notes,
            };
        }
    };
    if h.acf != acf {
        notes.push(format!(
            "{}: holds the history of `{}`, not `{acf}`; not used and not overwritten",
            file.display(),
            h.acf
        ));
        return HistoryRead {
            bindings: Default::default(),
            file,
            generation: h.generation,
            notes,
        };
    }
    if !pack.is_empty() && !h.pack.is_empty() && h.pack != pack {
        notes.push(format!(
            "observed with `{}`, now `{pack}`: another tier's paths and fingerprints, not used",
            h.pack
        ));
        return HistoryRead {
            bindings: Default::default(),
            file,
            generation: h.generation,
            notes,
        };
    }
    if !claims.is_empty() && !h.claims.is_empty() && h.claims != claims {
        notes.push(
            "the ACF's claims changed since this history was saved; it is used per claim".into(),
        );
    }
    HistoryRead {
        bindings: h.bindings,
        file,
        generation: h.generation,
        notes,
    }
}

/// Serializes history saves within this process (a desktop mapping and a script run).
static SAVING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// How long a save waits for another process's save of the same history.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Remember this snapshot's bindings for `acf` (observed with `pack` against `claims`), keeping
/// names lost now so a later snapshot can still offer candidates for them. Fail-closed: within
/// the process one save at a time; across processes a lock file taken with `create_new` and never
/// stolen (a lock still held after [`LOCK_WAIT`] fails the save, naming the lock and its age, and
/// nothing is written); under it the history is re-read, and a save that started from an older
/// generation (`read_at`) than the one there is refused, so an older analysis never overwrites a
/// newer one; then it is written to a sibling temporary file renamed into place. A history holding another
/// ACF's identity is never overwritten; an unreadable one is set aside as `.corrupt` first.
pub fn save_bindings(
    file: &Path,
    acf: &str,
    pack: &str,
    claims: &str,
    read_at: u64,
    current: &std::collections::BTreeMap<String, Binding>,
    lost: &[String],
) -> Result<(), String> {
    let _in_process = SAVING
        .lock()
        .map_err(|_| "a binding save panicked earlier")?;
    let path = file.to_path_buf();
    let dir = path.parent().ok_or("no folder for bindings")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let lock = path.with_extension("lock");
    let started = std::time::Instant::now();
    loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock)
        {
            Ok(mut f) => {
                use std::io::Write as _;
                let _ = writeln!(f, "{}", std::process::id());
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if started.elapsed() > LOCK_WAIT {
                    let age = std::fs::metadata(&lock)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .map_or_else(|| "unknown".to_owned(), |d| format!("{}s", d.as_secs()));
                    return Err(format!(
                        "{} is held (age {age}): another save of this history is running, or one stopped without finishing (delete the lock if no PatchWork is running); this snapshot's rename memory was not written",
                        lock.display()
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => return Err(format!("{}: {e}", lock.display())),
        }
    }
    let result = (|| {
        let before = load_bindings(&path, acf, pack, claims);
        if before
            .notes
            .iter()
            .any(|n| n.contains("holds the history of"))
        {
            return Err(before.notes.join("; "));
        }
        // An older analysis never overwrites a newer one's observations.
        if before.generation > read_at {
            return Err(format!(
                "{}: a newer analysis saved this history (generation {}) after this one read it (generation {read_at}); this snapshot's rename memory was not written",
                path.display(),
                before.generation
            ));
        }
        if before.notes.iter().any(|n| n.contains("does not parse")) {
            let _ = std::fs::rename(&path, path.with_extension("json.corrupt"));
        }
        let mut all = before.bindings;
        all.retain(|k, _| lost.contains(k));
        all.extend(current.iter().map(|(k, v)| (k.clone(), v.clone())));
        let text = serde_json::to_string_pretty(&History {
            acf: acf.to_owned(),
            pack: pack.to_owned(),
            claims: claims.to_owned(),
            generation: before.generation + 1,
            bindings: all,
        })
        .map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("{}: {e}", path.display())
        })
    })();
    let _ = std::fs::remove_file(&lock);
    result
}

/// A connection to a language pack.
pub trait Transport {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String>;
}

/// One answer's bound: past it the pack is reported, never read on (rule 6).
pub const MAX_RESPONSE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// How long a pack may take over `method`: past it the process is killed and the call fails.
/// `symbols` runs a whole semantic analysis; the others read files and write a projection.
fn time_limit(method: &str) -> Duration {
    Duration::from_secs(match method {
        "initialize" => 30,
        "symbols" => 30 * 60,
        _ => 10 * 60,
    })
}

/// A pack running as a child process (the normal case: packs are native packages).
pub struct ProcessPack {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<std::io::Result<String>>,
    next: u64,
}

impl ProcessPack {
    pub fn spawn(exe: &Path) -> Result<ProcessPack, String> {
        let mut child = Command::new(exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{}: {e}", exe.display()))?;
        let stdin = child.stdin.take().ok_or("pack: no stdin")?;
        let stdout = child.stdout.take().ok_or("pack: no stdout")?;
        // Read on a thread, so a pack that never answers can be timed out.
        let (send, lines) = mpsc::channel();
        std::thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                let read = (&mut stdout)
                    .take(MAX_RESPONSE_BYTES)
                    .read_line(&mut line)
                    .map(|_| line);
                let stop = !matches!(&read, Ok(l) if !l.is_empty());
                if send.send(read).is_err() || stop {
                    return;
                }
            }
        });
        Ok(ProcessPack {
            child,
            stdin,
            lines,
            next: 1,
        })
    }
}

impl Drop for ProcessPack {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Transport for ProcessPack {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        let req = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(self.stdin, "{req}").map_err(|e| format!("pack: {e}"))?;
        self.stdin.flush().map_err(|e| format!("pack: {e}"))?;
        let limit = time_limit(method);
        let line = self
            .lines
            .recv_timeout(limit)
            .map_err(|_| format!("pack: `{method}` gave no answer in {}s", limit.as_secs()))?
            .map_err(|e| format!("pack: {e}"))?;
        if line.is_empty() {
            let code = self.child.wait().ok().and_then(|s| s.code());
            return Err(format!("pack: exited during `{method}` (code {code:?})"));
        }
        let resp: Value = serde_json::from_str(&line).map_err(|e| format!("pack response: {e}"))?;
        if resp["id"] != json!(id) {
            return Err(format!("pack answered request {} for {id}", resp["id"]));
        }
        match resp.get("error") {
            Some(err) => Err(err["message"].as_str().unwrap_or("pack error").to_owned()),
            None => Ok(resp["result"].clone()),
        }
    }
}

/// Ask a pack for the facts of `root`, given its files (root-relative).
pub fn index(pack: &mut dyn Transport, root: &Path, files: &[String]) -> Result<Facts, String> {
    let info = pack.call("initialize", json!({}))?;
    let mut facts: Facts =
        serde_json::from_value(pack.call("cut", json!({ "root": root, "files": files }))?)
            .map_err(|e| format!("pack cut result: {e}"))?;
    facts.pack = format!(
        "{} {} ({})",
        info["name"].as_str().unwrap_or("?"),
        info["version"].as_str().unwrap_or("?"),
        info["capabilities"]["cut"]["tier"].as_str().unwrap_or("?")
    );
    Ok(facts)
}

/// A pack's protocol handler called in process (the same JSON requests and responses as a pack
/// process, without the process).
pub struct InProcess(pub fn(&Value) -> Value);

impl Transport for InProcess {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let r = (self.0)(&json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }));
        match r.get("error") {
            Some(e) => Err(e["message"].as_str().unwrap_or("pack error").to_owned()),
            None => Ok(r["result"].clone()),
        }
    }
}

/// The unit owning `file`: the longest folder prefix (`""` is the root unit).
fn unit_dir<'a>(units: &'a [Unit], file: &str) -> Option<&'a str> {
    units
        .iter()
        .map(|u| u.dir.as_str())
        // A unit at a root's top: `""`, or `plugins:` once qualified.
        .filter(|d| {
            d.is_empty()
                || (d.ends_with(':') && file.starts_with(*d))
                || file.starts_with(&format!("{d}/"))
        })
        .max_by_key(|d| d.len())
}

/// One primary root to index for a Work Space ACF: its folder, its files (root-relative) and
/// the prefix its files carry in the combined facts (`""` for the home root, `plugins:` for
/// another; ADR 0018 amendment 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootFiles {
    pub prefix: String,
    pub root: PathBuf,
    pub files: Vec<String>,
}

impl Facts {
    /// Every file path in these facts prefixed (`plugins:`): entity, reference, file and limit
    /// files and unit folders. Qualified paths (`pw_core::acf::owners`) are crate paths, unique
    /// across roots, and stay as they are.
    pub fn qualify(mut self, prefix: &str) -> Facts {
        if prefix.is_empty() {
            return self;
        }
        let q = |f: &mut String| *f = format!("{prefix}{f}");
        self.entities.iter_mut().for_each(|e| q(&mut e.file));
        self.references.iter_mut().for_each(|r| q(&mut r.file));
        self.files.iter_mut().for_each(q);
        self.limits
            .iter_mut()
            .filter_map(|l| l.file.as_mut())
            .for_each(q);
        for u in &mut self.units {
            q(&mut u.dir);
            q(&mut u.manifest);
        }
        // Their texts name root-relative files too (`Cargo.toml: …`).
        self.unsupported.iter_mut().for_each(q);
        self.problems.iter_mut().for_each(q);
        self
    }

    /// The part of combined facts whose files carry `prefix`, with the prefix removed: what
    /// indexing that root alone gave (for an incremental re-cut). Limits on no file stay with
    /// the home root (`""`).
    pub fn part(&self, prefix: &str, prefixes: &[&str]) -> Facts {
        let mine = |f: &str| -> Option<String> {
            if prefix.is_empty() {
                (!prefixes.iter().any(|p| !p.is_empty() && f.starts_with(p))).then(|| f.to_owned())
            } else {
                f.strip_prefix(prefix).map(str::to_owned)
            }
        };
        let mut out = Facts {
            pack: self.pack.clone(),
            ..Facts::default()
        };
        for e in &self.entities {
            if let Some(f) = mine(&e.file) {
                out.entities.push(Entity {
                    file: f,
                    ..e.clone()
                });
            }
        }
        for r in &self.references {
            if let Some(f) = mine(&r.file) {
                out.references.push(Reference {
                    file: f,
                    ..r.clone()
                });
            }
        }
        out.files = self.files.iter().filter_map(|f| mine(f)).collect();
        for u in &self.units {
            if let (Some(dir), Some(manifest)) = (mine(&u.dir), mine(&u.manifest)) {
                out.units.push(Unit {
                    dir,
                    manifest,
                    ..u.clone()
                });
            }
        }
        for l in &self.limits {
            match &l.file {
                Some(f) => {
                    if let Some(f) = mine(f) {
                        out.limits.push(FactLimit {
                            file: Some(f),
                            ..l.clone()
                        });
                    }
                }
                None if prefix.is_empty() => out.limits.push(l.clone()),
                None => {}
            }
        }
        out.unsupported = self.unsupported.iter().filter_map(|t| mine(t)).collect();
        out.problems = self.problems.iter().filter_map(|t| mine(t)).collect();
        out
    }

    /// Facts of several roots as one: entities, references, files, units and limits joined
    /// (already qualified), unsupported and problems kept once each.
    ///
    /// A crate found in two roots (the same package name in both) has ambiguous item paths
    /// (`common::util::run` names either): its items are left out of the joined facts and the
    /// crate is a problem, so a reference to it is an unknown, never bound to one side.
    pub fn combine(parts: Vec<Facts>) -> Facts {
        let norm = |n: &str| n.replace('-', "_");
        let mut seen: std::collections::BTreeMap<String, usize> = Default::default();
        let mut twice = std::collections::BTreeSet::new();
        for (i, p) in parts.iter().enumerate() {
            let mine: std::collections::BTreeSet<String> =
                p.units.iter().map(|u| norm(&u.package)).collect();
            for k in mine {
                match seen.get(&k) {
                    Some(j) if *j != i => {
                        twice.insert(k);
                    }
                    _ => {
                        seen.insert(k, i);
                    }
                }
            }
        }
        let mut out = Facts::default();
        for k in &twice {
            let text = format!(
                "crate `{k}` is in two roots: its item paths are ambiguous, so its items are not bound"
            );
            out.problems.push(text.clone());
            out.limits.push(FactLimit {
                problem: true,
                file: None,
                krate: Some(k.clone()),
                text,
            });
        }
        for mut p in parts {
            p.entities.retain(|e| !twice.contains(&norm(&e.krate)));
            if out.pack.is_empty() {
                out.pack = p.pack;
            }
            out.units.extend(p.units);
            out.entities.extend(p.entities);
            out.references.extend(p.references);
            out.files.extend(p.files);
            out.unsupported.extend(p.unsupported);
            out.problems.extend(p.problems);
            out.limits.extend(p.limits);
        }
        out.unsupported.sort();
        out.unsupported.dedup();
        out.problems.sort();
        out.problems.dedup();
        out.limits
            .sort_by(|a, b| (&a.krate, &a.file, &a.text).cmp(&(&b.krate, &b.file, &b.text)));
        out.limits.dedup();
        out
    }
}

/// Facts of every root a Work Space ACF describes, indexed together (ADR 0018 amendment 2):
/// each root by the pack, its files qualified by its prefix, then joined, so a call from one
/// repository into another resolves to the other's item like any call. The home root (the
/// first) must index; another root that cannot is a problem on the inventory (so nothing
/// concludes from its absence), never silently left out.
pub fn workspace_facts(parts: &[RootFiles]) -> Result<Facts, String> {
    let mut out = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        match pack_facts(&p.root, &p.files) {
            Ok(f) => out.push(f.qualify(&p.prefix)),
            Err(e) if i == 0 => return Err(e),
            Err(e) => {
                let text = format!("{}: not indexed: {e}", p.prefix.trim_end_matches(':'));
                out.push(Facts {
                    problems: vec![text.clone()],
                    limits: vec![FactLimit {
                        problem: true,
                        file: None,
                        krate: None,
                        text,
                    }],
                    ..Facts::default()
                });
            }
        }
    }
    Ok(Facts::combine(out))
}

/// [`workspace_facts`] after `changed` files changed (qualified as in the facts): each root
/// whose files changed is re-cut on its own ([`pack_facts_update`]) and joined again; the
/// others keep their facts.
pub fn workspace_facts_update(
    parts: &[RootFiles],
    old: &Facts,
    changed: &[String],
) -> Result<Facts, String> {
    if parts.len() <= 1 {
        let p = parts.first().ok_or("no root to index")?;
        return pack_facts_update(&p.root, &p.files, old, changed);
    }
    let prefixes: Vec<&str> = parts.iter().map(|p| p.prefix.as_str()).collect();
    let mut out = Vec::new();
    for p in parts {
        let mine: Vec<String> = changed
            .iter()
            .filter_map(|c| {
                if p.prefix.is_empty() {
                    (!prefixes.iter().any(|x| !x.is_empty() && c.starts_with(x))).then(|| c.clone())
                } else {
                    c.strip_prefix(&p.prefix).map(str::to_owned)
                }
            })
            .collect();
        let before = old.part(&p.prefix, &prefixes);
        let after = if mine.is_empty() {
            before
        } else {
            pack_facts_update(&p.root, &p.files, &before, &mine)?
        };
        out.push(after.qualify(&p.prefix));
    }
    Ok(Facts::combine(out))
}

impl Facts {
    /// Replace the facts of the units in `dirs` with `cut`'s (an incremental re-cut).
    fn merge(mut self, cut: Facts, dirs: &[String]) -> Facts {
        let units = cut.units.clone();
        let replaced =
            |file: &str| unit_dir(&units, file).is_some_and(|d| dirs.iter().any(|x| x == d));
        self.entities.retain(|e| !replaced(&e.file));
        self.references.retain(|r| !replaced(&r.file));
        self.files.retain(|f| !replaced(f));
        self.entities.extend(cut.entities);
        self.references.extend(cut.references);
        self.files.extend(cut.files);
        self.files.sort();
        self.files.dedup();
        self.unsupported.extend(cut.unsupported);
        self.unsupported.sort();
        self.unsupported.dedup();
        self.limits
            .retain(|l| !l.file.as_deref().is_some_and(replaced));
        self.limits.extend(cut.limits);
        self.limits.dedup();
        self.units = units;
        self
    }
}

/// Facts after `changed` files changed: only the units owning changed source files (the pack's
/// `inputs.sources`) are re-cut, with `old`'s build units, and merged into `old` (live
/// activity). Another input changing (a manifest) re-cuts everything; a file the pack doesn't
/// read leaves the facts as they are.
pub fn pack_facts_update(
    root: &Path,
    files: &[String],
    old: &Facts,
    changed: &[String],
) -> Result<Facts, String> {
    let pack = pack::active()?;
    let caps = pack.capabilities()?;
    let inputs = generations::PackInputs::of(caps);
    let sources: Vec<&str> = caps["inputs"]["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let source = |f: &String| sources.iter().any(|s| f.ends_with(s));
    if changed.iter().any(|f| !source(f) && inputs.admits(f)) {
        return pack_facts(root, files);
    }
    let changed: Vec<&String> = changed.iter().filter(|f| source(f)).collect();
    if changed.is_empty() {
        return Ok(old.clone());
    }
    let params = json!({ "root": root, "files": files, "changed": changed, "units": old.units });
    let r = pack.call("cut", params)?;
    let dirs: Vec<String> = serde_json::from_value(r["cutUnits"].clone()).unwrap_or_default();
    let cut: Facts = serde_json::from_value(r).map_err(|e| format!("pack cut result: {e}"))?;
    Ok(old.clone().merge(cut, &dirs))
}

/// One item that changed between two facts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ItemChange {
    /// Qualified path (the new one for a move).
    pub path: String,
    pub file: String,
    pub line: u32,
    /// `added`, `removed`, `body`, `signature` or `moved` (same fingerprint, new path).
    pub change: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// A reference from a function to an item, present on one side only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CallChange {
    pub from: String,
    pub to: String,
    pub file: String,
    pub line: u32,
    pub added: bool,
}

/// What changed in `files` between two facts (live activity).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Changes {
    pub items: Vec<ItemChange>,
    pub calls: Vec<CallChange>,
    /// Changed files where no item or call changed (comments, layout, other languages).
    pub text_only: Vec<String>,
}

/// Items and calls that differ between `old` and `new` within `files`.
pub fn diff(old: &Facts, new: &Facts, files: &[String]) -> Changes {
    use std::collections::{BTreeMap, BTreeSet};
    let within = |f: &str| files.iter().any(|x| x == f);
    fn items<'a>(f: &'a Facts, files: &[String]) -> BTreeMap<String, &'a Entity> {
        f.entities
            .iter()
            .filter(|e| files.iter().any(|x| x == &e.file))
            .filter(|e| !e.is(class::IMPL) && !e.is(class::PART))
            .map(|e| (e.path.clone(), e))
            .collect()
    }
    let (a, b) = (items(old, files), items(new, files));
    let mut out = Changes::default();
    let removed: Vec<&Entity> = a
        .iter()
        .filter(|(p, _)| !b.contains_key(*p))
        .map(|(_, e)| *e)
        .collect();
    let mut moved_from: BTreeSet<String> = BTreeSet::new();
    for (p, e) in &b {
        let change = match a.get(p) {
            None => {
                // Same fingerprint and kind as a removed item: a rename or move.
                match removed
                    .iter()
                    .find(|r| r.fingerprint == e.fingerprint && r.template == e.template)
                {
                    Some(r) => {
                        moved_from.insert(r.path.clone());
                        out.items.push(ItemChange {
                            path: p.clone(),
                            file: e.file.clone(),
                            line: e.span.start_line,
                            change: "moved".into(),
                            from: Some(r.path.clone()),
                        });
                        continue;
                    }
                    None => "added",
                }
            }
            Some(o) if o.signature != e.signature => "signature",
            Some(o) if o.fingerprint != e.fingerprint => "body",
            Some(_) => continue,
        };
        out.items.push(ItemChange {
            path: p.clone(),
            file: e.file.clone(),
            line: e.span.start_line,
            change: change.into(),
            from: None,
        });
    }
    for r in removed.iter().filter(|r| !moved_from.contains(&r.path)) {
        out.items.push(ItemChange {
            path: r.path.clone(),
            file: r.file.clone(),
            line: r.span.start_line,
            change: "removed".into(),
            from: None,
        });
    }
    let calls = |f: &Facts| -> BTreeMap<(String, String), (String, u32)> {
        f.references
            .iter()
            .filter(|r| within(&r.file) && r.kind != "use")
            .filter_map(|r| {
                Some((
                    (r.from.clone()?, r.resolved.clone()?),
                    (r.file.clone(), r.line),
                ))
            })
            .collect()
    };
    let (ca, cb) = (calls(old), calls(new));
    for ((from, to), (file, line)) in &cb {
        if !ca.contains_key(&(from.clone(), to.clone())) {
            out.calls.push(CallChange {
                from: from.clone(),
                to: to.clone(),
                file: file.clone(),
                line: *line,
                added: true,
            });
        }
    }
    for ((from, to), (file, line)) in &ca {
        if !cb.contains_key(&(from.clone(), to.clone())) {
            out.calls.push(CallChange {
                from: from.clone(),
                to: to.clone(),
                file: file.clone(),
                line: *line,
                added: false,
            });
        }
    }
    let touched: BTreeSet<&str> = out
        .items
        .iter()
        .map(|i| i.file.as_str())
        .chain(out.calls.iter().map(|c| c.file.as_str()))
        .collect();
    out.text_only = files
        .iter()
        .filter(|f| !touched.contains(f.as_str()))
        .cloned()
        .collect();
    out
}

/// Facts from the active language pack.
pub fn pack_facts(root: &Path, files: &[String]) -> Result<Facts, String> {
    index(&mut *pack::active()?.open()?, root, files)
}

/// The active pack's `initialize` answer: name, version, protocol and declared capabilities.
pub fn pack_capabilities() -> Result<Value, String> {
    pack::active()?.capabilities().cloned()
}

/// Ask the active pack what calls in `root` resolve to (`symbols` method, the semantic tier). It
/// runs the Work Space's build scripts, with `target` as their build directory.
pub fn pack_symbols(root: &Path, target: &Path) -> Result<Value, String> {
    let params = json!({ "root": root, "target": target });
    pack::active()?.call("symbols", params)
}

/// Ask the active pack to plan an isolated build (`build` method): it writes a projection and
/// returns the commands to run and every limit it met.
pub fn pack_build(root: &Path, files: &[String], plan: Value) -> Result<Value, String> {
    let params = json!({ "root": root, "files": files, "plan": plan });
    pack::active()?.call("build", params)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two Cargo workspaces side by side: `home` (crate `b`) and `other` (crate `a`, which
    /// calls `b` by a path dependency).
    pub(crate) fn two_roots(name: &str) -> (PathBuf, Vec<RootFiles>) {
        let dir = std::env::temp_dir().join(format!("pw-index-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let w = |rel: &str, body: &str| {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        w(
            "home/Cargo.toml",
            "[workspace]\nmembers = [\"crates/b\"]\nresolver = \"2\"\n",
        );
        w(
            "home/crates/b/Cargo.toml",
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        );
        w(
            "home/crates/b/src/lib.rs",
            "pub fn write(x: u8) -> u8 { x }\n",
        );
        w(
            "other/Cargo.toml",
            "[workspace]\nmembers = [\"crates/a\"]\nresolver = \"2\"\n",
        );
        w("other/crates/a/Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nb = { path = \"../../../home/crates/b\" }\n");
        w(
            "other/crates/a/src/lib.rs",
            "pub fn run() { b::write(1); }\n",
        );
        let dir = dir.canonicalize().unwrap();
        let files = |v: &[&str]| v.iter().map(|f| (*f).to_owned()).collect::<Vec<_>>();
        let parts = vec![
            RootFiles {
                prefix: String::new(),
                root: dir.join("home"),
                files: files(&["Cargo.toml", "crates/b/Cargo.toml", "crates/b/src/lib.rs"]),
            },
            RootFiles {
                prefix: "other:".into(),
                root: dir.join("other"),
                files: files(&["Cargo.toml", "crates/a/Cargo.toml", "crates/a/src/lib.rs"]),
            },
        ];
        (dir, parts)
    }

    fn binding(path: &str) -> Binding {
        Binding {
            path: path.into(),
            file: "src/lib.rs".into(),
            line: 1,
            kind: "fn".into(),
            fingerprint: format!("fp-{path}"),
            claim: String::new(),
        }
    }

    fn bmap(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, Binding> {
        pairs
            .iter()
            .map(|(k, p)| ((*k).to_owned(), binding(p)))
            .collect()
    }

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("pw-index-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    const PACK: &str = "rust 0.1.0 (syntax)";

    /// The history file the tests use for `acf` under `root` (the real rule is
    /// `pw_store::siblings::binding_history`).
    fn bindings_path(root: &Path, acf: &str) -> PathBuf {
        let name: String = acf
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '.' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        root.join(format!(".patchwork/index/bindings/{name}.json"))
    }

    /// Read, then save from what was read (one analysis).
    fn save(
        root: &Path,
        acf: &str,
        claims: &str,
        current: &std::collections::BTreeMap<String, Binding>,
        lost: &[&str],
    ) -> Result<(), String> {
        let file = bindings_path(root, acf);
        let read = load_bindings(&file, acf, PACK, claims);
        let lost: Vec<String> = lost.iter().map(|l| (*l).to_owned()).collect();
        save_bindings(&file, acf, PACK, claims, read.generation, current, &lost)
    }

    #[test]
    fn each_acf_keeps_its_own_binding_history() {
        // Astra's sequence: check A, check B, rename what A describes, check A again.
        let root = scratch("bindings");
        let (a, b) = ("me:architecture/a.acf", "me:docs/architecture.acf");
        let first = load_bindings(&bindings_path(&root, a), a, PACK, "c1");
        assert!(first.bindings.is_empty() && first.notes.is_empty());
        save(&root, a, "c1", &bmap(&[("symbol:ep.a", "x::write")]), &[]).unwrap();
        // The same block id in another ACF is that ACF's own.
        save(&root, b, "c2", &bmap(&[("symbol:ep.a", "y::other")]), &[]).unwrap();
        let read_a = load_bindings(&bindings_path(&root, a), a, PACK, "c1");
        assert_eq!(read_a.bindings["symbol:ep.a"].path, "x::write");
        assert!(read_a.notes.is_empty(), "{:?}", read_a.notes);
        assert_eq!(
            load_bindings(&bindings_path(&root, b), b, PACK, "c2").bindings["symbol:ep.a"].path,
            "y::other"
        );
        // A's item is renamed: the lost name keeps its last binding through B's saves.
        save(&root, a, "c1", &bmap(&[]), &["symbol:ep.a"]).unwrap();
        save(&root, b, "c2", &bmap(&[("symbol:ep.b", "y::b")]), &[]).unwrap();
        assert_eq!(
            load_bindings(&bindings_path(&root, a), a, PACK, "c1").bindings["symbol:ep.a"].path,
            "x::write"
        );
        // Two paths with one file name are two identities, and the file says whose it is.
        assert_ne!(
            bindings_path(&root, a),
            bindings_path(&root, "me:other/a.acf")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_history_that_cannot_be_trusted_is_reported_never_silently_dropped() {
        let root = scratch("untrusted");
        let a = "me:a.acf";
        save(&root, a, "c1", &bmap(&[("symbol:e", "x::e")]), &[]).unwrap();
        // Claims edited since: still used per claim, and said.
        let r = load_bindings(&bindings_path(&root, a), a, PACK, "c2");
        assert!(r.bindings.contains_key("symbol:e"));
        assert!(r.notes[0].contains("claims changed"), "{:?}", r.notes);
        // Another pack observed it: not used, and said.
        let r = load_bindings(&bindings_path(&root, a), a, "rust 0.2.0 (semantic)", "c1");
        assert!(
            r.bindings.is_empty() && r.notes[0].contains("another tier"),
            "{:?}",
            r.notes
        );
        // A file holding another identity is never read or overwritten.
        let file = bindings_path(&root, a);
        let other = std::fs::read_to_string(&file)
            .unwrap()
            .replace("me:a.acf", "me:b.acf");
        std::fs::write(&file, &other).unwrap();
        let r = load_bindings(&bindings_path(&root, a), a, PACK, "c1");
        assert!(
            r.notes[0].contains("holds the history of `me:b.acf`"),
            "{:?}",
            r.notes
        );
        assert!(save(&root, a, "c1", &bmap(&[]), &[]).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), other);
        // A corrupt file is reported, set aside on the next save and replaced.
        std::fs::write(&file, "{ broken").unwrap();
        let r = load_bindings(&bindings_path(&root, a), a, PACK, "c1");
        assert!(r.notes[0].contains("does not parse"), "{:?}", r.notes);
        save(&root, a, "c1", &bmap(&[("symbol:e", "x::e")]), &[]).unwrap();
        assert!(file.with_extension("json.corrupt").exists());
        assert!(load_bindings(&bindings_path(&root, a), a, PACK, "c1")
            .notes
            .is_empty());
        // A lock left by another process is never stolen: the save fails and says why.
        let lock = file.with_extension("lock");
        std::fs::write(&lock, "999999").unwrap();
        let e = save(&root, a, "c1", &bmap(&[]), &[]).unwrap_err();
        assert!(
            e.contains("is held") && e.contains("was not written"),
            "{e}"
        );
        assert!(lock.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_older_analysis_never_overwrites_a_newer_ones_history() {
        let root = scratch("race");
        let acf = "me:a.acf";
        save(&root, acf, "c", &bmap(&[("symbol:e", "x::v1")]), &[]).unwrap();
        // Eight analyses read the same generation, then race to publish: one wins, the others
        // are refused as stale and say so; the winner's observations stand.
        let read = load_bindings(&bindings_path(&root, acf), acf, PACK, "c").generation;
        let results: Vec<Result<(), String>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8)
                .map(|i| {
                    let root = &root;
                    s.spawn(move || {
                        let current = bmap(&[("symbol:e", &format!("x::v{}", i + 2))]);
                        save_bindings(
                            &bindings_path(root, acf),
                            acf,
                            PACK,
                            "c",
                            read,
                            &current,
                            &[],
                        )
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(
            results.iter().filter(|r| r.is_ok()).count(),
            1,
            "{results:?}"
        );
        assert!(results
            .iter()
            .filter_map(|r| r.as_ref().err())
            .all(|e| e.contains("a newer analysis saved")));
        let after = load_bindings(&bindings_path(&root, acf), acf, PACK, "c");
        assert_eq!(after.generation, read + 1);
        assert_ne!(after.bindings["symbol:e"].path, "x::v1");
        assert!(!bindings_path(&root, acf).with_extension("lock").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_crate_in_two_roots_is_ambiguous_and_never_bound_to_one() {
        let (dir, mut parts) = two_roots("twice");
        // `other` gets a crate `b` of its own beside `a`.
        let w = |rel: &str, body: &str| {
            let p = dir.join("other").join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        w(
            "Cargo.toml",
            "[workspace]
members = [\"crates/a\", \"crates/b\"]
resolver = \"2\"
",
        );
        w(
            "crates/a/Cargo.toml",
            "[package]
name = \"a\"
version = \"0.1.0\"
edition = \"2021\"
[dependencies]
b = { path = \"../b\" }
",
        );
        w(
            "crates/b/Cargo.toml",
            "[package]
name = \"b\"
version = \"0.1.0\"
edition = \"2021\"
",
        );
        w(
            "crates/b/src/lib.rs",
            "pub fn write(x: u8) -> u8 { x + 1 }
",
        );
        parts[1].files.extend([
            "crates/b/Cargo.toml".to_owned(),
            "crates/b/src/lib.rs".to_owned(),
        ]);
        let facts = workspace_facts(&parts).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            facts.entity("b::write").is_none(),
            "neither root's `b::write` is chosen"
        );
        assert!(facts.entity("a::run").is_some());
        assert!(facts
            .limits
            .iter()
            .any(|l| l.problem && l.krate.as_deref() == Some("b")));
    }

    #[test]
    fn roots_are_indexed_together_with_other_roots_files_qualified() {
        let (dir, parts) = two_roots("join");
        let facts = workspace_facts(&parts).unwrap();
        // Every file of `other` carries its qualifier; the call into `b` names `b`'s item,
        // which the joined facts hold.
        assert!(facts.files.iter().any(|f| f == "other:crates/a/src/lib.rs"));
        assert!(facts.files.iter().any(|f| f == "crates/b/src/lib.rs"));
        let call = facts
            .references
            .iter()
            .find(|r| {
                r.file == "other:crates/a/src/lib.rs" && r.resolved.as_deref() == Some("b::write")
            })
            .expect("the call into the other root");
        assert_eq!(call.from.as_deref(), Some("a::run"));
        assert_eq!(
            facts.entity("b::write").unwrap().file,
            "crates/b/src/lib.rs"
        );
        assert!(facts.units.iter().any(|u| u.dir == "other:crates/a"));
        // A root's part, unqualified, is what indexing it alone gives.
        let alone = pack_facts(&parts[1].root, &parts[1].files).unwrap();
        let part = facts.part("other:", &["", "other:"]);
        assert_eq!(part.files, alone.files);
        assert_eq!(part.entities, alone.entities);
        assert_eq!(part.references, alone.references);
        // A change in one root re-cuts that root only and joins again.
        std::fs::write(
            parts[1].root.join("crates/a/src/lib.rs"),
            "pub fn run() { b::write(2); }\npub fn more() {}\n",
        )
        .unwrap();
        let after =
            workspace_facts_update(&parts, &facts, &["other:crates/a/src/lib.rs".into()]).unwrap();
        assert!(after
            .entities
            .iter()
            .any(|e| e.path == "a::more" && e.file == "other:crates/a/src/lib.rs"));
        assert!(
            after.entity("b::write").is_some(),
            "the home root's facts are kept"
        );
        // A root that cannot be indexed is a problem on the whole inventory, never dropped.
        let mut broken = parts.clone();
        broken[1].root = dir.join("missing");
        let partial = workspace_facts(&broken).unwrap();
        assert!(partial
            .limits
            .iter()
            .any(|l| l.problem && l.file.as_deref() == Some("other:Cargo.toml")));
        assert!(
            partial.problems.iter().all(|p| p.starts_with("other:")),
            "{:?}",
            partial.problems
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pack_that_cannot_run_or_stops_answering_is_an_error() {
        let gone = Path::new("no-such-pack-program");
        assert!(ProcessPack::spawn(gone).is_err());
        assert_eq!(time_limit("initialize"), Duration::from_secs(30));
        assert!(time_limit("symbols") > time_limit("cut"));
    }

    #[test]
    fn a_source_change_recuts_a_unit_and_a_manifest_change_recuts_everything() {
        let (dir, parts) = two_roots("update-kinds");
        let p = &parts[1];
        let old = pack_facts(&p.root, &p.files).unwrap();
        // Nothing the pack reads: the facts stay as they are, no process, no read.
        let same = pack_facts_update(&p.root, &p.files, &old, &["notes.md".into()]).unwrap();
        assert_eq!(same.entities, old.entities);
        std::fs::write(
            p.root.join("crates/a/src/lib.rs"),
            "pub fn more() {}
",
        )
        .unwrap();
        for changed in ["crates/a/src/lib.rs", "Cargo.toml"] {
            let new = pack_facts_update(&p.root, &p.files, &old, &[changed.into()]).unwrap();
            assert!(
                new.entities.iter().any(|e| e.path == "a::more"),
                "{changed}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unresolvable_reexport_names_nothing_never_its_use_line() {
        let e = |path: &str, tags: &[&str], target: Option<&str>| Entity {
            file: "b/src/lib.rs".into(),
            krate: "b".into(),
            path: path.into(),
            name: path.rsplit("::").next().unwrap().into(),
            tags: tags.iter().map(|t| (*t).to_owned()).collect(),
            public: true,
            target: target.map(Into::into),
            ..Entity::default()
        };
        let facts = Facts {
            entities: vec![
                e("b::real", &[class::CALLABLE], None),
                e("b::alias", &[class::REEXPORT], Some("b::real")),
                e("b::lost", &[class::REEXPORT], None),
            ],
            ..Default::default()
        };
        assert_eq!(
            facts.entity("b::alias").map(|x| x.path.as_str()),
            Some("b::real")
        );
        assert!(
            facts.entity("b::lost").is_none(),
            "an unresolvable `pub use` is unresolved, not the `use` line"
        );
    }

    #[test]
    fn facts_follow_reexports_and_carry_the_pack_tier() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let facts = index(
            &mut InProcess(pw_pack_rust::rpc::handle),
            &root,
            &["Cargo.toml".into()],
        )
        .unwrap();
        assert!(facts.pack.starts_with("rust ") && facts.pack.ends_with("(syntax)"));
        let parse = facts.entity("pw_serve::parse_request").unwrap();
        assert_eq!(
            (parse.path.as_str(), parse.template.as_str()),
            ("pw_serve::http::parse_request", "rust.fn")
        );
        assert_eq!(parse.file, "crates/pw-serve/src/http.rs");
        assert!(facts.entity("pw_isolate::plan").is_some());
        assert!(facts.units.iter().any(|u| u.package == "pw-index"));
    }

    #[test]
    fn an_incremental_update_equals_a_full_cut_and_names_what_changed() {
        let root = std::env::temp_dir().join(format!("pw-index-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let w = |rel: &str, body: &str| {
            let f = root.join(rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, body).unwrap();
        };
        w(
            "Cargo.toml",
            "[workspace]\nmembers = [\"a\", \"b\"]\nresolver = \"2\"\n",
        );
        w("a/Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nb = { path = \"../b\" }\n");
        w(
            "a/src/lib.rs",
            "pub fn run() { b::write(1); }\npub fn old_name() -> u8 { 7 }\n",
        );
        w(
            "b/Cargo.toml",
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        );
        w(
            "b/src/lib.rs",
            "pub fn write(x: u8) -> u8 { x }\npub fn read() {}\n",
        );
        let files: Vec<String> = [
            "Cargo.toml",
            "a/Cargo.toml",
            "a/src/lib.rs",
            "b/Cargo.toml",
            "b/src/lib.rs",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let before = pack_facts(&root, &files).unwrap();

        // A new call, a renamed function (same body) and a new function in `a`.
        w("a/src/lib.rs", "pub fn run() { b::write(1); b::read(); }\npub fn new_name() -> u8 { 7 }\npub fn extra() {}\n");
        let changed = vec!["a/src/lib.rs".to_owned()];
        let after = pack_facts_update(&root, &files, &before, &changed).unwrap();
        let full = pack_facts(&root, &files).unwrap();
        let paths = |f: &Facts| {
            let mut p: Vec<(String, String)> = f
                .entities
                .iter()
                .map(|e| (e.path.clone(), e.fingerprint.clone()))
                .collect();
            p.sort();
            p
        };
        assert_eq!(paths(&after), paths(&full), "same facts as a full cut");
        assert_eq!(after.references.len(), full.references.len());

        let d = diff(&before, &after, &changed);
        let kinds: Vec<(&str, &str)> = d
            .items
            .iter()
            .map(|i| (i.path.as_str(), i.change.as_str()))
            .collect();
        assert!(kinds.contains(&("a::new_name", "moved")), "{kinds:?}");
        assert!(kinds.contains(&("a::extra", "added")), "{kinds:?}");
        assert!(kinds.contains(&("a::run", "body")), "{kinds:?}");
        assert!(d
            .calls
            .iter()
            .any(|c| c.from == "a::run" && c.to == "b::read" && c.added));
        assert!(d.text_only.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}

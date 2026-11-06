//! Mounted ACFs (ADR 0019, E2): the session machinery every reader and editor of ACF files
//! shares — the desktop, the CLI and the `acf` plugin's registered functions. A Nif Kit
//! `DocumentSession` for ACF files.
//!
//! - A [`View`] is a bounded read-only look at a file: decoded and indexed by key, with incoming links, and no further verification.
//! - A [`Mount`] is an editable session: a file must round-trip to the same document under the pack
//!   identities it recorded before it is promoted (`encoding.fidelity`); every [`Edit`] names the revision it was based on, is
//!   validated as a whole candidate, and is admitted atomically or not at all; a file with a type
//!   the installed plugins can't read is read-only (ADR 0034).
//! - Saving is two-phase: [`Mount::prepare_save`] encodes the bytes into a [`SaveToken`] bound to
//!   the revision and the disk baseline; [`Mount::complete_save`] writes them only if the file
//!   on disk is still the baseline, atomically, and then makes them the new baseline. Edits made
//!   after a prepare stay unsaved when it completes.
//!
//! An ACF is binary (ADR 0019): a save re-encodes it with its recorded tables, and the installed
//! packs' identities.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use pw_core::acf::{Block, ConceptFile, Qualified};
use pw_core::document::Document;
use pw_core::encoding::{self, Decoded, PackIdentity};
use pw_core::registry::{Diagnostic, Registry};
use pw_core::view::BlockRef;

use crate::files::fingerprint;
use crate::workspace::{Role, Workspace};

/// ACF files larger than this are not mounted.
pub const MAX_ACF_BYTES: u64 = encoding::limits::FILE_BYTES as u64;

pub(crate) fn read_bounded(path: &Path) -> Result<Vec<u8>, String> {
    let len = std::fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if len > MAX_ACF_BYTES {
        return Err(format!(
            "{}: {len} bytes exceeds the {MAX_ACF_BYTES}-byte limit",
            path.display()
        ));
    }
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn joined(d: &[Diagnostic]) -> String {
    d.iter()
        .map(|x| format!("{} {}: {}", x.rule, x.subject, x.message))
        .collect::<Vec<_>>()
        .join("; ")
}

/// The repository ACFs `acf`'s links reach by qualifier (ADR 0018): each named root's own ACFs as
/// one file. Only those named are read (mounts are lazy); unreadable ones are left out, so links
/// into them are reported (`acf.mount-known`).
pub fn mounts_for(
    ws: &Workspace,
    acf: &impl Qualified,
    reg: &Registry,
) -> BTreeMap<String, ConceptFile> {
    let mut out = BTreeMap::new();
    for q in acf.mounts_named() {
        let Some(root) = ws.root(q) else { continue };
        let mut file: Option<ConceptFile> = None;
        for path in &root.architecture {
            let Some(part) = read_bounded(path)
                .ok()
                .and_then(|b| encoding::read_composed(&b, reg).ok())
            else {
                continue;
            };
            match &mut file {
                None => file = Some(part),
                Some(f) => {
                    f.roots.extend(part.roots);
                    f.blocks.extend(part.blocks);
                }
            }
        }
        if let Some(f) = file {
            out.insert(q.to_owned(), f);
        }
    }
    out
}

/// The files `acf`'s mounts read (each linked repository's architecture ACFs): with the ACF
/// itself, the claims a fact generation binds (ADR 0021 decision 5).
pub fn mounted_files(ws: &Workspace, acf: &impl Qualified) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for q in acf.mounts_named() {
        if let Some(root) = ws.root(q) {
            out.extend(root.architecture.iter().cloned());
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Mounted ACFs kept between checks (S4a): a file is read and decoded again only when its size
/// or modification time changed, so validating every edit of a session does not re-read every
/// repository it links into.
#[derive(Debug, Default)]
pub struct MountCache {
    files: HashMap<std::path::PathBuf, (u64, Option<std::time::SystemTime>, ConceptFile)>,
}

impl MountCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// The same as [`mounts_for`], reading only files that changed since they were cached.
    pub fn mounts_for(
        &mut self,
        ws: &Workspace,
        acf: &impl Qualified,
        reg: &Registry,
    ) -> BTreeMap<String, ConceptFile> {
        let mut out = BTreeMap::new();
        for q in acf.mounts_named() {
            let Some(root) = ws.root(q) else { continue };
            let mut file: Option<ConceptFile> = None;
            for path in &root.architecture {
                let Some(part) = self.read(path, reg) else {
                    continue;
                };
                match &mut file {
                    None => file = Some(part),
                    Some(f) => {
                        f.roots.extend(part.roots);
                        f.blocks.extend(part.blocks);
                    }
                }
            }
            if let Some(f) = file {
                out.insert(q.to_owned(), f);
            }
        }
        out
    }

    fn read(&mut self, path: &Path, reg: &Registry) -> Option<ConceptFile> {
        let meta = std::fs::metadata(path).ok()?;
        let (len, modified) = (meta.len(), meta.modified().ok());
        if let Some((l, m, acf)) = self.files.get(path) {
            if *l == len && *m == modified {
                return Some(acf.clone());
            }
        }
        let acf = read_bounded(path)
            .ok()
            .and_then(|b| encoding::read_composed(&b, reg).ok())?;
        self.files
            .insert(path.to_path_buf(), (len, modified, acf.clone()));
        Some(acf)
    }

    /// How many files are cached.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

// ---------------------------------------------------------------------------------------------
// Read-only views

/// A bounded, read-only look at an ACF: decoded and indexed by key. Not verified beyond decoding;
/// never the basis of a save.
#[derive(Debug, Clone)]
pub struct View {
    pub path: PathBuf,
    pub acf: std::sync::Arc<Document>,
    pub bytes: usize,
    /// Per key: `(source key, link label)` of every link that targets it.
    incoming: HashMap<String, Vec<(String, String)>>,
}

impl View {
    pub fn open(path: &Path, reg: &Registry) -> Result<View, String> {
        let bytes = read_bounded(path)?;
        let acf =
            encoding::read_document(&bytes, reg).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(View::of(path, std::sync::Arc::new(acf), bytes.len()))
    }

    /// A view of a document already in memory (a session's revision, a run's candidate).
    pub fn of(path: &Path, acf: std::sync::Arc<Document>, bytes: usize) -> View {
        let mut incoming: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for b in acf.blocks() {
            for (label, targets) in b.links {
                for t in targets {
                    incoming
                        .entry(t.to_owned())
                        .or_default()
                        .push((b.id.to_owned(), label.to_owned()));
                }
            }
        }
        View {
            path: path.to_path_buf(),
            acf,
            bytes,
            incoming,
        }
    }

    pub fn get(&self, key: &str) -> Option<BlockRef<'_>> {
        self.acf.get(key)
    }

    /// Every `(source key, link label)` pointing at `key`.
    pub fn incoming(&self, key: &str) -> &[(String, String)] {
        self.incoming.get(key).map(Vec::as_slice).unwrap_or(&[])
    }
}

// ---------------------------------------------------------------------------------------------
// Editable mounts

/// A change to a mounted ACF, validated and admitted as a whole.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Create or replace blocks by key, and add roots.
    Upsert {
        blocks: Vec<Block>,
        roots: Vec<String>,
    },
    /// Remove blocks (and their root entries) by key.
    Remove { keys: Vec<String> },
}

/// A live view's handle on a block (ADR 0019's session handle): it survives saves and other
/// blocks' removal, and goes stale (`resolve` → `None`) when its own block is removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
pub struct Handle {
    pub slot: u32,
    pub generation: u32,
}

/// Prepared bytes, bound to the revision they encode and the disk baseline they replace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveToken {
    pub bytes: Vec<u8>,
    pub revision: u64,
    baseline: u64,
}

/// How many documents [`Documents`] keeps. A reader holds its own `Arc`, so one that goes is read
/// again next time and nothing else changes.
const MAX_DOCUMENTS: usize = 64;

/// Documents as rows (ADR 0030), one per file and plugin session, read again only when its size or
/// time changed. A file reads here as it does in a [`Mount`], in the session's installed layouts.
/// Bounded: the current session's latest [`MAX_DOCUMENTS`].
#[derive(Debug, Default)]
pub struct Documents {
    files: std::sync::Mutex<DocumentMap>,
}

type DocumentMap = HashMap<
    (PathBuf, u64),
    (
        u64,
        Option<std::time::SystemTime>,
        std::sync::Arc<pw_core::document::Document>,
    ),
>;

impl Documents {
    /// The document at `path` in the plugin session `session`, whose registry is `reg`.
    pub fn open(
        &self,
        path: &Path,
        reg: &Registry,
        session: u64,
    ) -> Result<std::sync::Arc<pw_core::document::Document>, String> {
        let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (len, modified) = (meta.len(), meta.modified().ok());
        let mut files = self
            .files
            .lock()
            .map_err(|_| "the document table is poisoned")?;
        let key = (path.to_path_buf(), session);
        if let Some((l, m, doc)) = files.get(&key) {
            if *l == len && *m == modified {
                return Ok(std::sync::Arc::clone(doc));
            }
        }
        let bytes = read_bounded(path)?;
        let doc =
            encoding::read_document(&bytes, reg).map_err(|e| format!("{}: {e}", path.display()))?;
        let doc = std::sync::Arc::new(doc);
        files.retain(|k, _| k.1 == session);
        if files.len() >= MAX_DOCUMENTS && !files.contains_key(&key) {
            let oldest = (files.iter())
                .min_by_key(|(_, (_, _, d))| d.generation)
                .map(|(k, _)| k.clone());
            oldest.map(|k| files.remove(&k));
        }
        files.insert(key, (len, modified, std::sync::Arc::clone(&doc)));
        Ok(doc)
    }
}

/// An editable ACF session.
#[derive(Debug, Clone)]
pub struct Mount {
    pub path: PathBuf,
    /// The current snapshot. An edit publishes a new one, and leaves this alive for whoever holds it.
    pub acf: std::sync::Arc<Document>,
    /// Decoding notes (`encoding.type-missing`, …).
    pub notes: Vec<Diagnostic>,
    /// Bumped by every admitted edit.
    pub revision: u64,
    /// The revision last saved (or opened).
    pub saved_revision: u64,
    /// Fingerprint of the file's bytes as last read or written.
    baseline: u64,
    decoded: Option<Decoded>,
    /// Session handles: slot → (key, generation).
    slots: Vec<(Option<String>, u32)>,
    by_key: HashMap<String, u32>,
}

impl Mount {
    /// Mount a file: decode it; it must round-trip to the same document under the pack identities
    /// it recorded (`encoding.fidelity`), so nothing is lost when it is saved and neither a
    /// compatible pack update nor a new encoder revision locks a file. A save then records the
    /// installed packs. A file with a locked type is never saved, so that check doesn't apply.
    pub fn open(path: &Path, reg: &Registry) -> Result<Mount, String> {
        let bytes = read_bounded(path)?;
        let baseline = fingerprint(&bytes);
        let mut d = encoding::decode(&bytes, Some(reg))
            .map_err(|d| format!("{}: {}", path.display(), joined(&d)))?;
        let recorded: BTreeMap<String, PackIdentity> = d
            .plugins
            .iter()
            .map(|p| (p.id.clone(), p.pack.clone()))
            .collect();
        if d.locked.is_empty() {
            encoding::check_fidelity(&bytes, &d, reg, &recorded)
                .map_err(|d| format!("{}: {}", path.display(), joined(&d)))?;
        }
        let mut acf = Document::of(&d).map_err(|e| format!("{}: {e}", path.display()))?;
        acf.bind(reg)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        // The encoder reads only the previous decode's plugin and template tables: the document
        // itself is rows now, and isn't kept twice.
        d.acf.blocks = vec![];
        d.acf.roots = vec![];
        let notes = d.notes.clone();
        let decoded = Some(d);
        let mut m = Mount {
            path: path.to_path_buf(),
            acf: std::sync::Arc::new(acf),
            notes,
            revision: 0,
            saved_revision: 0,
            baseline,
            decoded,
            slots: Vec::new(),
            by_key: HashMap::new(),
        };
        let ids: Vec<String> = m.acf.blocks().map(|b| b.id.to_owned()).collect();
        for id in &ids {
            m.slot_for(id);
        }
        Ok(m)
    }

    /// Refused while a locked type makes this file read-only, naming it and why (ADR 0034).
    fn writable(&self) -> Result<(), Vec<Diagnostic>> {
        let Some(t) = self.acf.locked_types().next() else {
            return Ok(());
        };
        let why = self.notes.iter().find(|n| n.subject == t);
        Err(vec![Diagnostic {
            rule: "session.read-only",
            subject: t.to_owned(),
            message: match why {
                Some(n) => format!("this file is read-only: {}", n.message),
                None => format!("this file is read-only: `{t}` can't be read"),
            },
        }])
    }

    pub fn dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    /// Admit a whole candidate in one step (S0): one revision for the whole change. The
    /// file must not be read-only, the revision it was based on must be current, and `check` must
    /// accept it.
    /// Handles of removed blocks are retired; new blocks get handles.
    pub fn admit(
        &mut self,
        expected: u64,
        candidate: ConceptFile,
        reg: &Registry,
        check: impl Fn(&Document) -> Vec<Diagnostic>,
    ) -> Result<u64, Vec<Diagnostic>> {
        self.writable()?;
        let refuse = |rule: &'static str, subject: &str, m: String| {
            Err(vec![Diagnostic {
                rule,
                subject: subject.to_owned(),
                message: m,
            }])
        };
        if expected != self.revision {
            return refuse(
                "session.stale-revision",
                "acf",
                format!(
                    "the change is based on revision {expected}; the mount is at {}",
                    self.revision
                ),
            );
        }
        let after: HashMap<&str, &Block> = candidate
            .blocks
            .iter()
            .map(|b| (b.id.as_str(), b))
            .collect();
        let removed: Vec<String> = self
            .acf
            .blocks()
            .filter(|b| !after.contains_key(b.id))
            .map(|b| b.id.to_owned())
            .collect();
        let rows = self.rows_of(&candidate, reg)?;
        let problems = check(&rows);
        if !problems.is_empty() {
            return Err(problems);
        }
        let added: Vec<String> = rows
            .blocks()
            .filter(|b| self.acf.find(b.id).is_none())
            .map(|b| b.id.to_owned())
            .collect();
        self.acf = std::sync::Arc::new(rows);
        for k in removed {
            if let Some(s) = self.by_key.remove(&k) {
                let slot = &mut self.slots[s as usize];
                slot.0 = None;
                slot.1 += 1;
            }
        }
        for k in &added {
            self.slot_for(k);
        }
        self.revision += 1;
        Ok(self.revision)
    }

    /// A candidate in rows, over this session's pool.
    fn rows_of(&self, draft: &ConceptFile, reg: &Registry) -> Result<Document, Vec<Diagnostic>> {
        Document::of_edit(draft, reg, &self.acf).map_err(|e| {
            vec![Diagnostic {
                rule: "encoding.bounds",
                subject: "acf".to_owned(),
                message: e,
            }]
        })
    }

    fn slot_for(&mut self, key: &str) -> u32 {
        if let Some(s) = self.by_key.get(key) {
            return *s;
        }
        let s = self.slots.len() as u32;
        self.slots.push((Some(key.to_owned()), 0));
        self.by_key.insert(key.to_owned(), s);
        s
    }

    /// A handle on the block with `key`.
    pub fn handle(&self, key: &str) -> Option<Handle> {
        let slot = *self.by_key.get(key)?;
        Some(Handle {
            slot,
            generation: self.slots[slot as usize].1,
        })
    }

    /// The block a handle names, while it still exists.
    pub fn resolve(&self, h: Handle) -> Option<BlockRef<'_>> {
        let (key, generation) = self.slots.get(h.slot as usize)?;
        if *generation != h.generation {
            return None;
        }
        self.acf.get(key.as_ref()?)
    }

    /// Apply `edit` if `expected` is the current revision and the resulting document passes
    /// `check` (the block model; the caller supplies the registry and mounts). All or nothing.
    pub fn apply(
        &mut self,
        expected: u64,
        edit: Edit,
        reg: &Registry,
        check: impl Fn(&Document) -> Vec<Diagnostic>,
    ) -> Result<u64, Vec<Diagnostic>> {
        self.writable()?;
        let refuse = |rule: &'static str, subject: &str, m: String| {
            Err(vec![Diagnostic {
                rule,
                subject: subject.to_owned(),
                message: m,
            }])
        };
        if expected != self.revision {
            return refuse(
                "session.stale-revision",
                "acf",
                format!(
                    "the edit is based on revision {expected}; the mount is at {}",
                    self.revision
                ),
            );
        }
        let mut candidate = self.acf.to_concept_file();
        match &edit {
            Edit::Upsert { blocks, roots } => {
                let mut at: HashMap<String, usize> = candidate
                    .blocks
                    .iter()
                    .enumerate()
                    .map(|(i, b)| (b.id.clone(), i))
                    .collect();
                for b in blocks {
                    match at.get(&b.id) {
                        Some(&i) => candidate.blocks[i] = b.clone(),
                        None => {
                            at.insert(b.id.clone(), candidate.blocks.len());
                            candidate.blocks.push(b.clone());
                        }
                    }
                }
                for r in roots {
                    if !candidate.roots.contains(r) {
                        candidate.roots.push(r.clone());
                    }
                }
            }
            Edit::Remove { keys } => {
                for k in keys {
                    if !candidate.blocks.iter().any(|b| &b.id == k) {
                        return refuse("session.unknown-key", k, format!("no block `{k}`"));
                    }
                }
                candidate.blocks.retain(|b| !keys.contains(&b.id));
                candidate.roots.retain(|r| !keys.contains(r));
            }
        }
        let rows = self.rows_of(&candidate, reg)?;
        let problems = check(&rows);
        if !problems.is_empty() {
            return Err(problems);
        }
        self.acf = std::sync::Arc::new(rows);
        match edit {
            Edit::Upsert { blocks, .. } => {
                for b in blocks {
                    self.slot_for(&b.id);
                }
            }
            Edit::Remove { keys } => {
                for k in keys {
                    if let Some(s) = self.by_key.remove(&k) {
                        let slot = &mut self.slots[s as usize];
                        slot.0 = None;
                        slot.1 += 1;
                    }
                }
            }
        }
        self.revision += 1;
        Ok(self.revision)
    }

    /// Encode the current revision, bound to that revision and the disk baseline it replaces.
    pub fn prepare_save(
        &self,
        reg: &Registry,
        packs: &BTreeMap<String, PackIdentity>,
    ) -> Result<SaveToken, String> {
        self.writable().map_err(|d| joined(&d))?;
        let bytes = encoding::encode(
            &self.acf.to_concept_file(),
            reg,
            packs,
            self.decoded.as_ref(),
        )
        .map_err(|d| joined(&d))?;
        Ok(SaveToken {
            bytes,
            revision: self.revision,
            baseline: self.baseline,
        })
    }

    /// Write prepared bytes: refused in a read-only root, or when the file on disk is no longer
    /// the baseline the token was prepared against (changed elsewhere). Written to a sibling
    /// temporary file and renamed into place; then the bytes are the new baseline. The mount
    /// stays dirty if it was edited after the token was prepared.
    pub fn complete_save(
        &mut self,
        ws: &Workspace,
        token: SaveToken,
        reg: &Registry,
    ) -> Result<(), String> {
        self.publish(ws, token, reg).map(|_| ())
    }

    /// [`Mount::complete_save`], saying exactly what it replaced and wrote, as seen under the
    /// save's lock: rereading the file afterwards could read another writer's save.
    fn publish(
        &mut self,
        ws: &Workspace,
        token: SaveToken,
        reg: &Registry,
    ) -> Result<SaveReceipt, String> {
        let path = &self.path;
        if let Some(root) = ws
            .owner_of(path)
            .or_else(|| path.canonicalize().ok().and_then(|p| ws.owner_of(&p)))
        {
            if root.read_only || root.role == Role::Reference {
                return Err(format!(
                    "{} is in the read-only reference root `{}`",
                    path.display(),
                    root.id
                ));
            }
        }
        // Publication (P1): one save of this file at a time across processes, holding the lock
        // across the baseline check, the write and the rename, so a save never puts its bytes
        // over a file another save changed after the check.
        let _lock = SaveLock::take(path)?;
        let current = read_bounded(path)?;
        if fingerprint(&current) != token.baseline {
            return Err(format!(
                "conflict: {} changed on disk since it was mounted; mount it again to see the change",
                path.display()
            ));
        }
        let name = path
            .file_name()
            .ok_or_else(|| format!("{} has no file name", path.display()))?;
        // A temporary name of this process and this save: no other save can rename it.
        static SAVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = path.with_file_name(format!(
            ".{}.{}-{n}.patchwork-save",
            name.to_string_lossy(),
            std::process::id()
        ));
        std::fs::write(&tmp, &token.bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("{}: {e}", path.display())
        })?;
        self.baseline = fingerprint(&token.bytes);
        self.decoded = encoding::decode(&token.bytes, Some(reg)).ok();
        self.saved_revision = token.revision;
        Ok(SaveReceipt {
            prior: current,
            written: token.bytes,
        })
    }

    /// Prepare and complete in one step, with the save's receipt.
    pub fn save_receipted(
        &mut self,
        ws: &Workspace,
        reg: &Registry,
        packs: &BTreeMap<String, PackIdentity>,
    ) -> Result<SaveReceipt, String> {
        let token = self.prepare_save(reg, packs)?;
        self.publish(ws, token, reg)
    }

    /// Prepare and complete in one step.
    pub fn save(
        &mut self,
        ws: &Workspace,
        reg: &Registry,
        packs: &BTreeMap<String, PackIdentity>,
    ) -> Result<(), String> {
        let token = self.prepare_save(reg, packs)?;
        self.complete_save(ws, token, reg)
    }

    /// A read-only view of the current revision.
    pub fn view(&self) -> View {
        View::of(&self.path, self.acf.clone(), 0)
    }

    /// The fingerprint of the file's bytes as last read or written.
    pub fn fingerprint(&self) -> u64 {
        self.baseline
    }

    /// Whether the file on disk is no longer the one this mount last read or wrote (changed
    /// by another process); an unreadable file counts as changed.
    pub fn stale(&self) -> bool {
        read_bounded(&self.path).map_or(true, |b| fingerprint(&b) != self.baseline)
    }
}

/// What one save did to its file, read inside its lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveReceipt {
    pub prior: Vec<u8>,
    pub written: Vec<u8>,
}

/// How long a save waits for another process's save of the same file.
const SAVE_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// A save's hold on its file across processes (P1): `.<name>.patchwork-lock` beside it, taken
/// with `create_new` (holding this process's id) and removed when dropped. Never stolen: a lock
/// still held after [`SAVE_LOCK_WAIT`] fails the save, naming the lock and its age, so a crashed
/// save is a visible lock to delete, never a silent overwrite.
pub struct SaveLock(PathBuf);

impl SaveLock {
    pub fn take(path: &Path) -> Result<SaveLock, String> {
        let name = path
            .file_name()
            .ok_or_else(|| format!("{} has no file name", path.display()))?;
        let lock = path.with_file_name(format!(".{}.patchwork-lock", name.to_string_lossy()));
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
                    return Ok(SaveLock(lock));
                }
                // On Windows a lock its holder is deleting refuses `create_new` with access
                // denied, not "already exists": it is still held, so wait for it the same way.
                Err(e)
                    if e.kind() == std::io::ErrorKind::AlreadyExists
                        || (cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied) =>
                {
                    if started.elapsed() > SAVE_LOCK_WAIT {
                        let age = std::fs::metadata(&lock)
                            .and_then(|m| m.modified())
                            .ok()
                            .and_then(|t| t.elapsed().ok())
                            .map_or_else(|| "unknown".to_owned(), |d| format!("{}s", d.as_secs()));
                        return Err(format!(
                            "{} is held (age {age}): another save of this file is running, or one stopped without finishing (delete the lock if no PatchWork is running); nothing was written",
                            lock.display()
                        ));
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(e) => return Err(format!("{}: {e}", lock.display())),
            }
        }
    }
}

impl Drop for SaveLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Every editable ACF of this process, one [`Mount`] per file (H1: one session owner). The
/// host's `acf:*` functions, the CLI's `acf set` / `remove` and script Apply all edit through
/// it, so two writers in one process never hold two copies of a file. Between processes the
/// guard stays [`Mount::save`]'s baseline check: a save over a file changed elsewhere is refused.
#[derive(Default)]
pub struct Sessions {
    open: std::sync::Mutex<HashMap<PathBuf, Mount>>,
}

/// Record a change made outside PatchWork (L1): when `path` has a change log whose last entry
/// is not the file now open as `m`, something that does not log changed it. With the state this
/// process held before (`previous`), the entry lists the difference; without, it says the change
/// is unknown. A file with no log has no history to keep and is left alone.
fn note_outside(path: &Path, previous: Option<&Document>, m: &Mount) {
    let now = crate::changes::fingerprint_text(m.fingerprint());
    let Some(last) = crate::changes::last_fingerprint(path) else {
        return;
    };
    if last == now {
        return;
    }
    let (changes, truncated, unknown) = match previous {
        Some(p) => {
            let (c, t) = crate::changes::diff(p, &m.acf);
            (c, t, false)
        }
        None => (Vec::new(), 0, true),
    };
    let entry = crate::changes::Entry {
        v: crate::changes::LOG_VERSION,
        at: crate::changes::now_ms(),
        actor: crate::changes::Actor::Outside,
        revision: (0, 0),
        fingerprint: now,
        changes,
        truncated,
        unknown,
        note: None,
    };
    if let Err(e) = crate::changes::append(path, &entry) {
        eprintln!("[changes] {e}");
    }
}

/// At most this many files are kept open; the least recently opened unsaved-free one is closed.
pub const MAX_SESSIONS: usize = 256;

impl Sessions {
    pub fn new() -> Self {
        Self::default()
    }

    fn key(path: &Path) -> PathBuf {
        path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
    }

    /// `f` on `path`'s session, opened when there is none, and opened again when the file changed
    /// on disk while the session held no unsaved edit (another process wrote it). A session
    /// with unsaved edits keeps them; its next save is refused as stale. When `f` fails the
    /// session is closed if it was left with unsaved edits, so the next call starts from the
    /// file and nothing half-applied is saved later.
    pub fn with<R>(
        &self,
        path: &Path,
        reg: &Registry,
        f: impl FnOnce(&mut Mount) -> Result<R, String>,
    ) -> Result<R, String> {
        let key = Self::key(path);
        let mut open = self
            .open
            .lock()
            .map_err(|_| "the session table is poisoned")?;
        let fresh = match open.get(&key) {
            Some(m) => !m.dirty() && m.stale(),
            None => true,
        };
        if fresh {
            let mut m = Mount::open(path, reg)?;
            // Reopened over a change made elsewhere: the revision keeps counting, so anything
            // read at an older revision is stale, never mistaken for current.
            if let Some(old) = open.get(&key) {
                m.revision = old.revision + 1;
                m.saved_revision = m.revision;
            }
            note_outside(path, open.get(&key).map(|o| &*o.acf), &m);
            if open.len() >= MAX_SESSIONS && !open.contains_key(&key) {
                if let Some(k) = open
                    .iter()
                    .find(|(_, m)| !m.dirty())
                    .map(|(k, _)| k.clone())
                {
                    open.remove(&k);
                }
            }
            open.insert(key.clone(), m);
        }
        let m = open.get_mut(&key).ok_or("the session vanished")?;
        let out = f(m);
        if out.is_err() && m.dirty() {
            open.remove(&key);
        }
        out
    }

    /// [`Sessions::with`] for an edit that is logged (L1): `f` applies and saves; when it saved,
    /// the change is appended to the file's change log ([`crate::changes`]) with `actor` and
    /// `note`. The save stands even if the log cannot be written: then the second value says so
    /// (saved, not logged), for the caller to report; a log entry is never written for a save
    /// that did not happen.
    pub fn edit<R>(
        &self,
        path: &Path,
        reg: &Registry,
        actor: crate::changes::Actor,
        note: Option<&str>,
        f: impl FnOnce(&mut Mount) -> Result<R, String>,
    ) -> Result<(R, Option<String>), String> {
        self.with(path, reg, |m| {
            let before = m.acf.clone();
            let (revision, saved) = (m.revision, m.saved_revision);
            let out = f(m)?;
            if m.saved_revision != saved {
                let (changes, truncated) = crate::changes::diff(&before, &m.acf);
                let entry = crate::changes::Entry {
                    v: crate::changes::LOG_VERSION,
                    at: crate::changes::now_ms(),
                    actor,
                    revision: (revision, m.revision),
                    fingerprint: crate::changes::fingerprint_text(m.fingerprint()),
                    changes,
                    truncated,
                    unknown: false,
                    note: note.map(str::to_owned),
                };
                if let Err(e) = crate::changes::append(path, &entry) {
                    return Ok((
                        out,
                        Some(format!("saved, but its change log was not written: {e}")),
                    ));
                }
            }
            Ok((out, None))
        })
    }

    /// The document at `path` as this process sees it: its session's revision when one is open
    /// and current, else the file.
    pub fn read(&self, path: &Path, reg: &Registry) -> Result<View, String> {
        self.open_view(path)
            .map_or_else(|| View::open(path, reg), Ok)
    }

    /// `path`'s open session's revision, if one is open and current.
    pub fn open_view(&self, path: &Path) -> Option<View> {
        let open = self.open.lock().ok()?;
        (open.get(&Self::key(path)))
            .filter(|m| m.dirty() || !m.stale())
            .map(Mount::view)
    }

    /// The revision of `path`'s open session, if any.
    pub fn revision(&self, path: &Path) -> Option<u64> {
        let open = self.open.lock().ok()?;
        open.get(&Self::key(path)).map(|m| m.revision)
    }

    /// Whether `path`'s open session holds edits not yet saved.
    pub fn dirty(&self, path: &Path) -> bool {
        self.open
            .lock()
            .is_ok_and(|o| o.get(&Self::key(path)).is_some_and(|m| m.dirty()))
    }

    /// Close `path`'s session (its unsaved edits are dropped).
    pub fn close(&self, path: &Path) {
        if let Ok(mut open) = self.open.lock() {
            open.remove(&Self::key(path));
        }
    }

    pub fn len(&self) -> usize {
        self.open.lock().map_or(0, |o| o.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_grown_type_mounts_and_its_next_save_records_the_installed_descriptor() {
        let pack = |fields: &str| {
            let text = format!(
                r#"{{"namespace":"p","types":[{{"id":"t","number":1,"title":"T","fields":[{fields}]}}]}}"#
            );
            let (reg, d) =
                Registry::build([("p".to_owned(), serde_json::from_str(&text).unwrap())]);
            assert!(d.is_empty(), "{d:?}");
            reg
        };
        let a = r#"{"name":"a","number":1,"type":"int"}"#;
        let (old, new) = (
            pack(a),
            pack(&format!(r#"{a},{{"name":"b","number":2,"type":"string"}}"#)),
        );
        let cf: ConceptFile = serde_json::from_str(
            r#"{"schemaVersion":1,"blocks":[{"id":"x","type":"p.t","fields":{"a":1}}]}"#,
        )
        .unwrap();
        let bytes = encoding::encode(&cf, &old, &BTreeMap::new(), None).unwrap();
        let dir = std::env::temp_dir().join(format!("pw-mount-grown-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("g.acf");
        std::fs::write(&path, &bytes).unwrap();
        // The file's bytes no longer re-encode exactly, and it mounts anyway.
        let m = Mount::open(&path, &new).unwrap();
        assert!(!m.acf.read_only());
        assert_eq!(m.notes[0].rule, "encoding.type-grown");
        let token = m.prepare_save(&new, &BTreeMap::new()).unwrap();
        let saved = encoding::decode(&token.bytes, Some(&new)).unwrap();
        assert!(
            saved.notes.is_empty(),
            "the installed type is recorded: {:?}",
            saved.notes
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    /// A JSON projection as the binary ACF a test starts from.
    fn encoded(text: &str) -> Vec<u8> {
        encoding::import_json(text.as_bytes(), &Registry::with_core(), &BTreeMap::new()).unwrap()
    }

    /// What the file holds, with `from` replaced in its JSON projection, written back.
    fn rewrite(path: &Path, from: &str, to: &str) {
        let acf = encoding::read_acf(&std::fs::read(path).unwrap()).unwrap();
        let text = pw_core::edit::canonical(&acf).replace(from, to);
        std::fs::write(path, encoded(&text)).unwrap();
    }

    #[test]
    fn the_mount_cache_rereads_a_file_only_when_it_changed() {
        let dir = std::env::temp_dir().join(format!("pw-mount-cache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("m.acf");
        std::fs::write(&path, encoded(DOC)).unwrap();
        let mut cache = MountCache::new();
        let reg = Registry::with_core();
        assert_eq!(cache.read(&path, &reg).unwrap().blocks.len(), 2);
        assert_eq!(cache.len(), 1);
        // Unchanged: served from the cache (the same document again).
        assert_eq!(cache.read(&path, &reg).unwrap().blocks.len(), 2);
        // Changed (another size): read again.
        let three = DOC.replace(
            r#"{"id": "b", "type": "core.abstract", "name": "B"}"#,
            r#"{"id": "b", "type": "core.abstract", "name": "B"},
    {"id": "c", "type": "core.abstract", "name": "C"}"#,
        );
        std::fs::write(&path, encoded(&three)).unwrap();
        assert_eq!(cache.read(&path, &reg).unwrap().blocks.len(), 3);
        assert_eq!(cache.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    const DOC: &str = r#"{
  "schemaVersion": 1,
  "roots": ["a"],
  "blocks": [
    {"id": "a", "type": "core.abstract", "name": "A", "links": {"children": ["b"]}},
    {"id": "b", "type": "core.abstract", "name": "B"}
  ]
}
"#;

    struct Fx {
        dir: PathBuf,
        ws: Workspace,
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn fx(name: &str) -> Fx {
        let dir = std::env::temp_dir().join(format!("pw-mount-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("doc.acf"), encoded(DOC)).unwrap();
        let ws = Workspace::implicit(&dir);
        Fx { dir, ws }
    }

    fn block(json: &str) -> Block {
        serde_json::from_str(json).unwrap()
    }

    fn check(reg: &Registry) -> impl Fn(&Document) -> Vec<Diagnostic> + '_ {
        move |acf| acf.validate(reg)
    }

    #[test]
    fn a_view_indexes_keys_and_incoming_links() {
        let f = fx("view");
        let v = View::open(&f.dir.join("doc.acf"), &Registry::with_core()).unwrap();
        assert_eq!(v.get("b").unwrap().name, Some("B"));
        assert_eq!(v.incoming("b"), [("a".to_owned(), "children".to_owned())]);
    }

    #[test]
    fn edits_are_admitted_whole_against_a_revision_and_saved() {
        let f = fx("edit");
        let reg = Registry::with_core();
        let packs = BTreeMap::new();
        let path = f.dir.join("doc.acf");
        let mut m = Mount::open(&path, &reg).unwrap();
        let hb = m.handle("b").unwrap();
        // An edit leaving a dangling link is refused as a whole.
        let bad = Edit::Upsert {
            blocks: vec![block(
                r#"{"id":"c","type":"core.abstract","links":{"children":["nope"]}}"#,
            )],
            roots: vec![],
        };
        assert!(m.apply(0, bad, &reg, check(&reg)).is_err());
        assert_eq!((m.revision, m.acf.len()), (0, 2));
        let add = Edit::Upsert {
            blocks: vec![block(r#"{"id":"c","type":"core.abstract","name":"C"}"#)],
            roots: vec!["c".into()],
        };
        assert_eq!(m.apply(0, add.clone(), &reg, check(&reg)).unwrap(), 1);
        // A stale revision is refused.
        assert_eq!(
            m.apply(0, add, &reg, check(&reg)).unwrap_err()[0].rule,
            "session.stale-revision"
        );
        assert!(m.dirty());
        m.save(&f.ws, &reg, &packs).unwrap();
        assert!(!m.dirty());
        let saved = encoding::read_acf(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.blocks.len(), 3);
        assert_eq!(saved.roots, ["a", "c"]);
        // Handles survive other blocks' removal; a removed block's handle goes stale.
        let hc = m.handle("c").unwrap();
        m.apply(
            1,
            Edit::Remove {
                keys: vec!["c".into()],
            },
            &reg,
            check(&reg),
        )
        .unwrap();
        assert!(m.resolve(hc).is_none());
        assert_eq!(m.resolve(hb).unwrap().id, "b");
    }

    #[test]
    fn one_session_per_file_follows_other_writers_and_drops_failed_edits() {
        let f = fx("sessions");
        let reg = Registry::with_core();
        let packs = BTreeMap::new();
        let path = f.dir.join("doc.acf");
        let s = Sessions::new();
        let add = |id: &str| Edit::Upsert {
            blocks: vec![block(&format!(r#"{{"id":"{id}","type":"core.abstract"}}"#))],
            roots: vec![id.into()],
        };
        // Two edits through the table share one session: the revision counts both.
        for id in ["c", "d"] {
            s.with(&path, &reg, |m| {
                m.apply(m.revision, add(id), &reg, check(&reg))
                    .map_err(|d| d[0].message.clone())?;
                m.save(&f.ws, &reg, &packs)
            })
            .unwrap();
        }
        assert_eq!((s.len(), s.revision(&path)), (1, Some(2)));
        // Another process writes the file: the next read and edit see its bytes.
        rewrite(&path, r#""name": "B""#, r#""name": "B2""#);
        assert_eq!(
            s.read(&path, &reg).unwrap().get("b").unwrap().name,
            Some("B2")
        );
        s.with(&path, &reg, |m| {
            assert_eq!(m.revision, 3, "opened again from the file, counting on");
            Ok(())
        })
        .unwrap();
        // An edit that fails after applying (here: the save) leaves nothing half-applied behind.
        let r = s.with(&path, &reg, |m| {
            m.apply(m.revision, add("e"), &reg, check(&reg))
                .map_err(|d| d[0].message.clone())?;
            Err::<(), _>("the save failed".to_owned())
        });
        assert!(r.is_err());
        assert_eq!(s.len(), 0);
        assert!(s.read(&path, &reg).unwrap().get("e").is_none());
    }

    #[test]
    fn saved_edits_are_logged_beside_the_file_and_outside_changes_are_noticed() {
        use crate::changes::{read, Actor, Change};
        let f = fx("changes");
        let reg = Registry::with_core();
        let packs = BTreeMap::new();
        let path = f.dir.join("doc.acf");
        let s = Sessions::new();
        let rename = |m: &mut Mount, name: &str| {
            let mut b = m.acf.at(1).to_block();
            b.name = Some(name.into());
            m.apply(
                m.revision,
                Edit::Upsert {
                    blocks: vec![b],
                    roots: vec![],
                },
                &reg,
                check(&reg),
            )
            .map_err(|d| d[0].message.clone())?;
            m.save(&f.ws, &reg, &packs)
        };
        s.edit(&path, &reg, Actor::User, Some("clearer name"), |m| {
            rename(m, "B2")
        })
        .unwrap();
        // An edit that does not save is not logged.
        s.edit(&path, &reg, Actor::User, None, |_| Ok(())).unwrap();
        let (log, _, _) = read(&path, 100);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].actor, Actor::User);
        assert_eq!(log[0].note.as_deref(), Some("clearer name"));
        assert_eq!(
            log[0].changes,
            [Change::Renamed {
                key: "b".into(),
                from: Some("B".into()),
                to: Some("B2".into())
            }]
        );
        assert_eq!(
            log[0].fingerprint,
            crate::changes::fingerprint_text(fingerprint(&std::fs::read(&path).unwrap()))
        );
        // Another writer changes the file: the session sees it and logs the difference.
        rewrite(&path, "B2", "B3");
        s.with(&path, &reg, |_| Ok(())).unwrap();
        let (log, _, _) = read(&path, 100);
        assert_eq!(log.len(), 2);
        assert_eq!((&log[1].actor, log[1].unknown), (&Actor::Outside, false));
        assert!(
            matches!(&log[1].changes[..], [Change::Renamed { to, .. }] if to.as_deref() == Some("B3"))
        );
        // Another process with no previous state: the change is recorded as unknown.
        rewrite(&path, "B3", "B4");
        Sessions::new().with(&path, &reg, |_| Ok(())).unwrap();
        let (log, _, _) = read(&path, 100);
        assert_eq!((log.len(), log[2].unknown), (3, true));
        // Seen once, recorded once.
        Sessions::new().with(&path, &reg, |_| Ok(())).unwrap();
        assert_eq!(read(&path, 100).0.len(), 3);
    }

    #[test]
    fn two_saves_of_one_file_publish_one_and_refuse_the_other() {
        // P1: two processes (two mounts of one file) save at once. The lock spans the baseline
        // check, the write and the rename: one publishes, the other is refused as a conflict,
        // and the file holds exactly the winner's bytes.
        let f = fx("race-save");
        let reg = Registry::with_core();
        let packs = BTreeMap::new();
        let path = f.dir.join("doc.acf");
        let renamed = |name: &str| {
            let mut m = Mount::open(&path, &reg).unwrap();
            let mut b = m.acf.at(1).to_block();
            b.name = Some(name.into());
            m.apply(
                0,
                Edit::Upsert {
                    blocks: vec![b],
                    roots: vec![],
                },
                &reg,
                check(&reg),
            )
            .unwrap();
            m
        };
        let mut mounts: Vec<Mount> = (0..6).map(|i| renamed(&format!("B{i}"))).collect();
        let results: Vec<(String, Result<(), String>)> = std::thread::scope(|s| {
            let handles: Vec<_> = mounts
                .iter_mut()
                .map(|m| {
                    let (ws, reg, packs) = (&f.ws, &reg, &packs);
                    s.spawn(move || {
                        let name = m.acf.at(1).name.unwrap().to_owned();
                        (name, m.save(ws, reg, packs))
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let won: Vec<&String> = results
            .iter()
            .filter(|(_, r)| r.is_ok())
            .map(|(n, _)| n)
            .collect();
        assert_eq!(won.len(), 1, "{results:?}");
        assert!(
            results
                .iter()
                .filter_map(|(_, r)| r.as_ref().err())
                .all(|e| e.starts_with("conflict:")),
            "{results:?}"
        );
        let on_disk = std::fs::read(&path).unwrap();
        assert_eq!(
            encoding::read_acf(&on_disk).unwrap().blocks[1].name,
            Some(won[0].clone())
        );
        // Nothing left behind: no temporary files, no lock.
        let left: Vec<String> = std::fs::read_dir(&f.dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("patchwork-save") || n.contains("patchwork-lock"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        // A lock another save holds is never stolen: the save fails, the file is untouched.
        let lock = f.dir.join(".doc.acf.patchwork-lock");
        std::fs::write(&lock, "999999").unwrap();
        let mut late = Mount::open(&path, &reg).unwrap();
        let mut b = late.acf.at(1).to_block();
        b.name = Some("Late".into());
        late.apply(
            0,
            Edit::Upsert {
                blocks: vec![b],
                roots: vec![],
            },
            &reg,
            check(&reg),
        )
        .unwrap();
        let e = late.save(&f.ws, &reg, &packs).unwrap_err();
        assert!(
            e.contains("is held") && e.contains("nothing was written"),
            "{e}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), on_disk);
        let _ = std::fs::remove_file(&lock);
    }

    #[test]
    fn a_candidate_is_admitted_in_one_step_or_not_at_all() {
        let f = fx("admit");
        let reg = Registry::with_core();
        let mut m = Mount::open(&f.dir.join("doc.acf"), &reg).unwrap();
        let hb = m.handle("b").unwrap();
        // Rename `a`, drop `b`, add `c`: one revision for the whole change.
        let mut cand = m.acf.to_concept_file();
        cand.blocks[0].name = Some("A2".into());
        cand.blocks[0].links.clear();
        cand.blocks.retain(|b| b.id != "b");
        cand.blocks
            .push(block(r#"{"id":"c","type":"core.abstract","name":"C"}"#));
        cand.roots.push("c".into());
        // A problem `check` reports refuses it whole.
        let mut bad = cand.clone();
        bad.blocks[0]
            .links
            .insert("children".into(), vec!["nope".into()]);
        assert!(m.admit(0, bad, &reg, check(&reg)).is_err());
        assert_eq!((m.revision, m.acf.len()), (0, 2));
        assert_eq!(m.admit(0, cand.clone(), &reg, check(&reg)).unwrap(), 1);
        assert!(
            m.resolve(hb).is_none(),
            "the removed block's handle is retired"
        );
        let hc = m.handle("c").unwrap();
        assert_eq!(m.resolve(hc).unwrap().id, "c");
        // A candidate read at an older revision is stale.
        assert_eq!(
            m.admit(0, cand.clone(), &reg, check(&reg)).unwrap_err()[0].rule,
            "session.stale-revision"
        );
        assert_eq!(m.revision, 1);
    }

    #[test]
    fn documents_keeps_the_latest_of_one_session() {
        let f = fx("documents-bound");
        let reg = Registry::with_core();
        let bytes = std::fs::read(f.dir.join("doc.acf")).unwrap();
        let documents = Documents::default();
        let first = f.dir.join("0.acf");
        for at in 0..=MAX_DOCUMENTS {
            let path = f.dir.join(format!("{at}.acf"));
            std::fs::write(&path, &bytes).unwrap();
            documents.open(&path, &reg, 1).unwrap();
        }
        let kept = || documents.files.lock().unwrap().len();
        assert_eq!(kept(), MAX_DOCUMENTS);
        assert!(!documents.files.lock().unwrap().contains_key(&(first, 1)));
        // A new session keeps nothing of the last.
        documents.open(&f.dir.join("doc.acf"), &reg, 2).unwrap();
        assert_eq!(kept(), 1);
    }

    #[test]
    fn a_link_into_a_locked_type_is_not_judged_through_its_installed_definition() {
        let pack = |ty: &str, tags: serde_json::Value| {
            let pack = serde_json::json!({ "namespace": "p", "types": [
                { "id": "t", "number": 1, "title": "T", "tags": tags,
                  "fields": [{ "name": "a", "number": 1, "type": ty }] },
                { "id": "o", "number": 2, "title": "O", "tags": ["p.mark"] },
                { "id": "s", "number": 3, "title": "S", "links": [
                    { "label": "to", "number": 1, "kind": "use", "targets": ["p.mark"],
                      "role": "back", "delete": "back" }] }] });
            let (reg, d) =
                Registry::build([("p".to_owned(), serde_json::from_value(pack).unwrap())]);
            assert!(d.is_empty(), "{d:?}");
            reg
        };
        let then = pack("int", serde_json::json!(["p.mark"]));
        let now = pack("string", serde_json::json!([]));
        let mounted: ConceptFile = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1, "blocks": [{ "id": "x", "type": "p.t", "fields": { "a": 1 } }] }))
        .unwrap();
        let bytes = encoding::encode(&mounted, &then, &BTreeMap::new(), None).unwrap();
        let local: ConceptFile = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1, "blocks": [{ "id": "l", "type": "p.s", "links": { "to": ["q/x"] } }] }))
        .unwrap();
        let local = local.document(&now).unwrap();
        let with = |file: ConceptFile| BTreeMap::from([("q".to_owned(), file)]);
        // Its true name would answer from the installed type, which no longer carries the tag.
        let wrong = local.validate_mounted(&now, &with(encoding::read_acf(&bytes).unwrap()));
        assert_eq!(wrong[0].rule, "block.link-target-type");
        let composed = encoding::read_composed(&bytes, &now).unwrap();
        assert_eq!(local.validate_mounted(&now, &with(composed)), []);
    }

    #[test]
    fn a_file_with_a_locked_type_is_read_only_until_its_plugin_is_back() {
        let pack = |ty: &str| {
            let text = format!(
                r#"{{"namespace":"p","types":[{{"id":"t","number":1,"title":"T","fields":[
                    {{"name":"a","number":1,"type":"{ty}"}}]}}],
                    "templates":[{{"id":"tag","number":1,"base":"p.t","label":"Tag",
                    "tags":["p.mark"]}}]}}"#
            );
            let (reg, d) =
                Registry::build([("p".to_owned(), serde_json::from_str(&text).unwrap())]);
            assert!(d.is_empty(), "{d:?}");
            reg
        };
        let cf: ConceptFile = serde_json::from_str(
            r#"{"schemaVersion":1,"blocks":[
                {"id":"x","type":"p.t","template":"p.tag","fields":{"a":1}},
                {"id":"y","type":"core.abstract","name":"Y"}]}"#,
        )
        .unwrap();
        let own = pack("int");
        let bytes = encoding::encode(&cf, &own, &BTreeMap::new(), None).unwrap();
        let dir = std::env::temp_dir().join(format!("pw-mount-locked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("l.acf");
        std::fs::write(&path, &bytes).unwrap();
        let none = |_: &Document| Vec::new();

        // Its type changed, or its plugin is gone: it reads, and nothing writes.
        for (reg, why) in [
            (pack("string"), "encoding.type-changed"),
            (Registry::with_core(), "encoding.type-missing"),
        ] {
            let mut m = Mount::open(&path, &reg).unwrap();
            assert_eq!(m.notes[0].rule, why);
            let x = m.acf.get("x").unwrap();
            assert_eq!(x.fields.get("a").and_then(|v| v.as_i64()), Some(1));
            // Nothing installed applies, and the true name stays for an export.
            assert_eq!(x.ty, "p.t (locked)");
            assert!(reg.get(x.ty).is_none() && reg.fields(x.ty).is_empty());
            assert_eq!(reg.label(x), "p.t (locked)");
            assert!(!reg.matches(x.ty, pw_core::registry::ANY));
            assert_eq!(x.template, None);
            assert!(!reg.matches_block(x.ty, x.template, "p.mark"));
            let kept = &m.acf.to_concept_file().blocks[0];
            assert_eq!(
                (kept.ty.as_str(), kept.template.as_deref()),
                ("p.t", Some("p.tag"))
            );
            // The cause, once, and none of what a wrong definition would say.
            let found = m.acf.validate(&reg);
            assert_eq!(found.len(), 1, "{found:?}");
            assert_eq!(
                (found[0].rule, found[0].subject.as_str()),
                ("acf.read-only", "p.t")
            );

            let mut other = m.acf.to_concept_file();
            other.blocks[1].name = Some("Z".into());
            let e = m.admit(0, other, &reg, none).unwrap_err();
            assert_eq!(
                (e[0].rule, e[0].subject.as_str()),
                ("session.read-only", "p.t")
            );
            assert!(e[0].message.contains("read-only: "), "{}", e[0].message);
            let edit = Edit::Remove {
                keys: vec!["y".into()],
            };
            let e = m.apply(0, edit, &reg, none).unwrap_err();
            assert_eq!(e[0].rule, "session.read-only");
            assert!(m.prepare_save(&reg, &BTreeMap::new()).is_err());
            assert_eq!(m.revision, 0);
        }
        assert_eq!(std::fs::read(&path).unwrap(), bytes);

        // With its plugin back, the same file edits as any other.
        let mut m = Mount::open(&path, &own).unwrap();
        assert!(!m.acf.read_only());
        let mut other = m.acf.to_concept_file();
        other.blocks[1].name = Some("Z".into());
        assert_eq!(m.admit(0, other, &own, none), Ok(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_is_refused_when_the_file_changed_on_disk_and_late_edits_stay_unsaved() {
        let f = fx("conflict");
        let reg = Registry::with_core();
        let packs = BTreeMap::new();
        let path = f.dir.join("doc.acf");
        let mut m = Mount::open(&path, &reg).unwrap();
        let rename = |n: &str| Edit::Upsert {
            blocks: vec![block(&format!(
                r#"{{"id":"b","type":"core.abstract","name":"{n}"}}"#
            ))],
            roots: vec![],
        };
        m.apply(0, rename("B1"), &reg, check(&reg)).unwrap();
        let token = m.prepare_save(&reg, &packs).unwrap();
        // Edited after the prepare: still dirty once the earlier save completes.
        m.apply(1, rename("B2"), &reg, check(&reg)).unwrap();
        m.complete_save(&f.ws, token, &reg).unwrap();
        assert!(m.dirty());
        // Someone else writes the file: the next save is refused, nothing is overwritten.
        std::fs::write(&path, encoded(DOC)).unwrap();
        let err = m.save(&f.ws, &reg, &packs).unwrap_err();
        assert!(err.starts_with("conflict:"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), encoded(DOC));
    }

    #[test]
    fn a_file_written_with_other_packs_still_mounts_and_its_save_records_the_installed_ones() {
        let f = fx("packs");
        let reg = Registry::with_core();
        let path = f.dir.join("doc.acf");
        let old = BTreeMap::from([(
            "core".to_owned(),
            encoding::pack_identity("0.0.1", b"an older core pack"),
        )]);
        let acf: ConceptFile = serde_json::from_str(DOC).unwrap();
        std::fs::write(&path, encoding::encode(&acf, &reg, &old, None).unwrap()).unwrap();
        let installed = BTreeMap::from([(
            "core".to_owned(),
            encoding::pack_identity("0.0.2", b"the installed core pack"),
        )]);
        let mut m = Mount::open(&path, &reg).unwrap();
        m.save(&f.ws, &reg, &installed).unwrap();
        let d = encoding::decode(&std::fs::read(&path).unwrap(), Some(&reg)).unwrap();
        assert_eq!(d.plugins[0].pack, installed["core"]);
    }

    #[test]
    fn a_binary_file_mounts_only_when_it_re_encodes_exactly_and_stays_binary() {
        let f = fx("binary");
        let reg = Registry::with_core();
        let packs = BTreeMap::new();
        let path = f.dir.join("doc.acf");
        let mut m = Mount::open(&path, &reg).unwrap();
        m.apply(
            0,
            Edit::Upsert {
                blocks: vec![block(r#"{"id":"b","type":"core.abstract","name":"Bee"}"#)],
                roots: vec![],
            },
            &reg,
            check(&reg),
        )
        .unwrap();
        m.save(&f.ws, &reg, &packs).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(encoding::is_binary(&bytes));
        assert_eq!(
            encoding::read_acf(&bytes).unwrap().blocks[1]
                .name
                .as_deref(),
            Some("Bee")
        );
        // JSON is not an ACF.
        std::fs::write(&path, DOC).unwrap();
        assert!(Mount::open(&path, &reg).is_err());
        // Corrupted bytes do not mount.
        let mut bad = bytes.clone();
        let n = bad.len() - 1;
        bad[n] ^= 1;
        std::fs::write(&path, bad).unwrap();
        assert!(Mount::open(&path, &reg).is_err());
    }

    /// A file read with no session open reads as a mount does: a compatibly grown type is laid out
    /// as installed, and its table knows its type.
    #[test]
    fn a_plain_read_lays_a_grown_type_out_as_installed() {
        let pack = |fields: serde_json::Value| {
            let pack = serde_json::json!({ "namespace": "p", "types": [
                { "id": "t", "number": 1, "title": "T", "fields": fields }] });
            let pack = serde_json::from_value(pack).unwrap();
            let (reg, d) = Registry::build([("p".to_owned(), pack)]);
            assert!(d.is_empty(), "{d:?}");
            reg
        };
        let then = pack(serde_json::json!([{ "name": "a", "number": 1, "type": "int" }]));
        let now = pack(serde_json::json!([
            { "name": "a", "number": 1, "type": "int" },
            { "name": "b", "number": 2, "type": "int" }
        ]));
        let text = r#"{ "schemaVersion": 1, "blocks": [
            { "id": "x", "type": "p.t", "fields": { "a": 1 } }] }"#;
        let bytes = encoding::import_json(text.as_bytes(), &then, &Default::default()).unwrap();
        let dir = std::env::temp_dir().join(format!("pw-plain-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("grown.acf");
        std::fs::write(&path, bytes).unwrap();
        let documents = Documents::default();
        let doc = documents.open(&path, &now, 1).unwrap();
        let x = doc.find("x").unwrap();
        assert_eq!(now.at(doc.type_ix(x).unwrap()).id, "p.t");
        assert!(doc.slot_of(x, "p", 1, 2).is_some(), "the installed layout");
        assert_eq!(
            doc.get("x").unwrap().fields.get("a").unwrap().as_i64(),
            Some(1)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

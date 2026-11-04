//! Fact generations (ADR 0021): the Work Space's one catalogue of derived facts, published as
//! sealed, content-addressed segment files named by numbered, immutable manifests.
//!
//! - **Inputs** are content digests of the bytes analysed (never length and time), the pack's
//!   identity and source digest, the tools it runs and the build configuration; each claims
//!   file's digest is recorded too. Consumers depend on **projections**: the facts on
//!   [`Inputs::analysis`] (never on claims), claim resolution on [`Inputs::resolution`].
//! - **Publication point:** a manifest `gen-<n>.json`, written to a private temporary file,
//!   flushed, then renamed into place, after every segment it names is durable. A crash at any
//!   point leaves the previous complete generation readable.
//! - **One publisher at a time:** the catalogue lock (an operating-system file lock, released
//!   if its holder dies) is held exclusively to publish or retire and shared to pin.
//! - **Stale analyses are refused:** under the lock the inputs are hashed again; a candidate
//!   whose inputs are not the current ones (an older analysis finishing later, a tier computed
//!   against obsolete inputs, a file that changed while the pack read it) is refused.
//! - **Pins:** a reader holds a shared lock on its generation's pin file for as long as it reads;
//!   retirement takes the catalogue lock, then **tries** each old generation's pin without
//!   waiting, skips a pinned one, and keeps every segment a retained generation names.
//! - **Recovery:** each publication first removes temporary files (the lock proves their writer
//!   is gone) and files no retained manifest names, and reports what it removed.
//! - **Claims are retained:** a generation keeps the exact bytes of every claims file it binds,
//!   so every page of a query against it sees the same claims.
//!
//! Facts are local derived data under `.patchwork/facts`, never committed.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::blocks::{Codec, Scope};
use crate::{FactLimit, Facts, RootFiles};
use std::sync::Arc;

/// The manifest's format name and version.
pub const FORMAT: &str = "patchwork.facts.generation";
pub const VERSION: u32 = 1;

/// The tier name of the eager syntax cut.
pub const SYNTAX: &str = "syntax";

/// Bounds the store admits before opening anything (rule 6).
#[derive(Debug, Clone)]
pub struct Limits {
    /// Newest distinct sets of segments kept besides pinned generations: every generation naming
    /// one of them is kept, so recording a resolution (the same segments) never pushes a
    /// cursor's generation out.
    pub keep: usize,
    /// Most generations kept that way (pinned ones aside).
    pub max_kept: usize,
    /// Segments one generation may name.
    pub max_segments: usize,
    /// Bytes of one segment, one claims file or one manifest.
    pub max_file_bytes: u64,
    /// Bytes of every segment and claims file one generation names.
    pub max_generation_bytes: u64,
    /// Bytes of one input file read for its digest.
    pub max_input_bytes: u64,
    /// How long to wait for the catalogue lock.
    pub lock_wait: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            keep: 3,
            max_kept: 64,
            max_segments: 4096,
            max_file_bytes: 256 << 20,
            max_generation_bytes: 2 << 30,
            max_input_bytes: 64 << 20,
            lock_wait: Duration::from_secs(30),
        }
    }
}

/// One input file: its root-relative path and the digest of the bytes read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInput {
    pub path: String,
    /// Hex SHA-256 of its bytes, or `unreadable: <why>`.
    pub sha256: String,
    pub bytes: u64,
}

/// One root's inputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootInputs {
    /// `""` for the home root, `plugins:` for another.
    pub prefix: String,
    /// Where it was read (for messages; not part of any token).
    pub root: String,
    pub files: Vec<FileInput>,
}

/// Everything a generation was derived from (the input catalogue).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inputs {
    /// The pack's name and version (`rust 0.1.0`).
    pub pack: String,
    /// The pack's source digest and the external tools it runs, each with its version.
    pub tools: Vec<String>,
    /// Build configuration (target, features).
    pub config: BTreeMap<String, String>,
    pub roots: Vec<RootInputs>,
    /// Claims files (the ACF and what it composes or mounts) by Work Space path.
    pub claims: Vec<FileInput>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Hex SHA-256 of `bytes`.
pub fn digest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

impl Inputs {
    fn tool_part(&self, h: &mut Sha256) {
        h.update(b"pack\0");
        h.update(self.pack.as_bytes());
        for t in &self.tools {
            h.update(b"\0tool\0");
            h.update(t.as_bytes());
        }
        for (k, v) in &self.config {
            h.update(b"\0config\0");
            h.update(k.as_bytes());
            h.update(b"=");
            h.update(v.as_bytes());
        }
    }

    fn root_part(r: &RootInputs, h: &mut Sha256) {
        h.update(b"\0root\0");
        h.update(r.prefix.as_bytes());
        for f in &r.files {
            h.update(b"\0");
            h.update(f.path.as_bytes());
            h.update(b"\0");
            h.update(f.sha256.as_bytes());
        }
    }

    /// The analysis projection: pack, tools, configuration and every root's file digests;
    /// never the claims, so a claim-only edit does not re-run analysis.
    pub fn analysis(&self) -> String {
        let mut h = Sha256::new();
        self.tool_part(&mut h);
        for r in &self.roots {
            Self::root_part(r, &mut h);
        }
        hex(&h.finalize())
    }

    /// One root's analysis projection: what its syntax segment depends on.
    pub fn root_analysis(&self, prefix: &str) -> Option<String> {
        let r = self.roots.iter().find(|r| r.prefix == prefix)?;
        let mut h = Sha256::new();
        self.tool_part(&mut h);
        Self::root_part(r, &mut h);
        Some(hex(&h.finalize()))
    }

    /// The resolution projection: the analysis plus every claims file's digest.
    pub fn resolution(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.analysis().as_bytes());
        for c in &self.claims {
            h.update(b"\0claim\0");
            h.update(c.path.as_bytes());
            h.update(b"\0");
            h.update(c.sha256.as_bytes());
        }
        hex(&h.finalize())
    }

    /// Paths (qualified) whose digests differ between `self` and `other`, added or removed.
    pub fn changed_files(&self, other: &Inputs) -> Vec<String> {
        let mut out = Vec::new();
        for r in &self.roots {
            let was: BTreeMap<&str, &str> = other
                .roots
                .iter()
                .find(|o| o.prefix == r.prefix)
                .map(|o| {
                    o.files
                        .iter()
                        .map(|f| (f.path.as_str(), f.sha256.as_str()))
                        .collect()
                })
                .unwrap_or_default();
            let now: BTreeSet<&str> = r.files.iter().map(|f| f.path.as_str()).collect();
            for f in &r.files {
                if was.get(f.path.as_str()) != Some(&f.sha256.as_str()) {
                    out.push(format!("{}{}", r.prefix, f.path));
                }
            }
            for p in was.keys().filter(|p| !now.contains(*p)) {
                out.push(format!("{}{p}", r.prefix));
            }
        }
        out
    }
}

fn read_input(path: &Path, max: u64) -> FileInput {
    let name = String::new();
    match std::fs::metadata(path) {
        Ok(m) if m.len() > max => FileInput {
            path: name,
            sha256: format!(
                "unreadable: {} bytes, over the {max}-byte input bound",
                m.len()
            ),
            bytes: m.len(),
        },
        _ => match std::fs::read(path) {
            Ok(b) => FileInput {
                path: name,
                sha256: digest(&b),
                bytes: b.len() as u64,
            },
            Err(e) => FileInput {
                path: name,
                sha256: format!("unreadable: {e}"),
                bytes: 0,
            },
        },
    }
}

/// Digests of `root`'s `files`, read in parallel.
fn digest_files(root: &Path, files: &[String], max: u64) -> Vec<FileInput> {
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(1, 16);
    let chunk = files.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|c| {
                s.spawn(move || {
                    c.iter()
                        .map(|f| FileInput {
                            path: f.clone(),
                            ..read_input(&root.join(f), max)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    })
}

/// A claims file to bind: its Work Space path (`plugins:core.acf`) and where it is on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimFile {
    pub path: String,
    pub file: PathBuf,
}

/// The active pack's identity and tools, as `initialize` reports them.
pub fn active_pack_identity() -> (String, Vec<String>) {
    match crate::pack_capabilities() {
        Ok(i) => {
            let pack = format!(
                "{} {}",
                i["name"].as_str().unwrap_or("?"),
                i["version"].as_str().unwrap_or("?")
            );
            let mut tools = vec![format!("source {}", i["source"].as_str().unwrap_or("?"))];
            tools.extend(
                i["tools"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| t.as_str().map(str::to_owned)),
            );
            // Which files are inputs is part of the analysis: another declaration re-cuts.
            tools.push(format!("inputs {}", i["inputs"]));
            (pack, tools)
        }
        Err(e) => (format!("unavailable: {e}"), Vec::new()),
    }
}

/// The files a pack's cut reads, as it declares them (`initialize`'s `inputs`): by file name or
/// path suffix. A pack declaring none reads every file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackInputs {
    pub declared: bool,
    pub names: Vec<String>,
    pub suffixes: Vec<String>,
}

impl PackInputs {
    pub fn of(caps: &serde_json::Value) -> PackInputs {
        let list = |k: &str| -> Vec<String> {
            caps["inputs"][k]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        };
        PackInputs {
            declared: caps["inputs"].is_object(),
            names: list("names"),
            suffixes: list("suffixes"),
        }
    }

    /// The active pack's.
    pub fn active() -> PackInputs {
        crate::pack_capabilities()
            .map(|c| PackInputs::of(&c))
            .unwrap_or_default()
    }

    pub fn admits(&self, rel: &str) -> bool {
        if !self.declared {
            return true;
        }
        let name = rel.rsplit('/').next().unwrap_or(rel);
        self.names.iter().any(|n| n == name)
            || self.suffixes.iter().any(|s| rel.ends_with(s.as_str()))
    }

    /// `parts` with only the files the pack reads: what it is handed and what is digested, so
    /// claims, notes, docs and scripts are never analysis inputs.
    pub fn filter(&self, parts: &[RootFiles]) -> Vec<RootFiles> {
        parts
            .iter()
            .map(|p| RootFiles {
                files: p.files.iter().filter(|f| self.admits(f)).cloned().collect(),
                ..p.clone()
            })
            .collect()
    }
}

/// The input catalogue of `parts` and `claims` as they are on disk now, with the claims'
/// bytes (retained by the generation).
pub fn read_inputs(
    pack: &(String, Vec<String>),
    parts: &[RootFiles],
    claims: &[ClaimFile],
    limits: &Limits,
) -> (Inputs, Vec<Vec<u8>>) {
    let roots = parts
        .iter()
        .map(|p| RootInputs {
            prefix: p.prefix.clone(),
            root: p.root.display().to_string(),
            files: digest_files(&p.root, &p.files, limits.max_input_bytes),
        })
        .collect();
    let mut bytes = Vec::new();
    let claims = claims
        .iter()
        .map(|c| {
            // An unreadable claims file is recorded as such, never as empty bytes with a valid
            // digest: `open` refuses it, and a recheck that meets one refuses publication.
            let (sha256, b) = match std::fs::read(&c.file) {
                Ok(b) => (digest(&b), b),
                Err(e) => (format!("unreadable: {e}"), Vec::new()),
            };
            let f = FileInput {
                path: c.path.clone(),
                sha256,
                bytes: b.len() as u64,
            };
            bytes.push(b);
            f
        })
        .collect();
    let mut config = BTreeMap::new();
    config.insert(
        "target".to_owned(),
        format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
    );
    config.insert(
        "features".to_owned(),
        "none resolved (cargo metadata --no-deps)".to_owned(),
    );
    (
        Inputs {
            pack: pack.0.clone(),
            tools: pack.1.clone(),
            config,
            roots,
            claims,
        },
        bytes,
    )
}

/// A segment a manifest names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentRef {
    /// The root it is about.
    pub prefix: String,
    /// [`SYNTAX`] or a demand-driven tier.
    pub tier: String,
    /// The unit a demand-driven layer covers; none for a root's syntax cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// File name under `segments/` (its digest): an ACF of fact blocks ([`crate::blocks`]).
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
    /// The projection it depends on (the root's analysis token).
    pub inputs: String,
}

/// A retained claims file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaimRef {
    pub path: String,
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
}

/// What one root's facts cover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootCoverage {
    pub prefix: String,
    pub indexed: bool,
    pub files: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

/// What a generation covers: each root, each tier's units, and whether that is everything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    pub roots: Vec<RootCoverage>,
    /// Demand-driven tiers and the units each was computed for.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tiers: BTreeMap<String, Vec<String>>,
    /// Every root indexed with no pack problem, every input readable, and discovery not cut
    /// short by its file bound.
    pub complete: bool,
    /// Discovery hit its file bound: files beyond it were never listed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

/// One published generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub format: String,
    pub version: u32,
    pub generation: u64,
    /// The generation the analysis started from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<u64>,
    /// UTC milliseconds.
    pub published: u64,
    pub inputs: Inputs,
    pub analysis: String,
    pub resolution: String,
    pub segments: Vec<SegmentRef>,
    pub claims: Vec<ClaimRef>,
    pub coverage: Coverage,
    /// Claim-to-fact resolutions recorded against this generation, one per ACF (decision 3):
    /// what each claim resolved to, or that it did not. A generation with other inputs or other
    /// segments starts without them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resolutions: Vec<ResolutionRef>,
}

/// A recorded resolution: the ACF (its Work Space identity) and its sealed record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolutionRef {
    pub acf: String,
    /// File name under `resolutions/` (its digest).
    pub file: String,
    pub sha256: String,
    pub bytes: u64,
}

/// New content for a candidate generation.
#[derive(Debug, Clone)]
pub enum Part {
    /// A segment the current generation already names, unchanged.
    Keep(SegmentRef),
    /// A root's (unqualified) facts for a tier, to be sealed.
    New {
        prefix: String,
        tier: String,
        unit: Option<String>,
        inputs: String,
        facts: Facts,
    },
}

/// A generation to publish.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub base: Option<u64>,
    pub inputs: Inputs,
    pub parts: Vec<Part>,
    /// The claims files' bytes, in `inputs.claims` order.
    pub claims: Vec<Vec<u8>>,
    pub coverage: Coverage,
}

/// What publication did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Published {
        generation: u64,
        cleanup: Cleanup,
    },
    /// The current generation already has these exact inputs.
    Unchanged {
        generation: u64,
    },
    /// Not published: the reason (stale inputs, a bound).
    Refused {
        reason: String,
    },
}

/// What recovery or retirement removed, and what it could not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cleanup {
    pub retired: Vec<u64>,
    /// Generations kept because a reader pins them.
    pub pinned: Vec<u64>,
    pub removed: Vec<String>,
    /// Files a delete failed on (on Windows, one open elsewhere): retried next time.
    pub failed: Vec<String>,
    /// Manifests that do not parse or name a missing file: skipped, kept for inspection.
    pub invalid: Vec<String>,
}

/// The catalogue directory of one Work Space.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    pub limits: Limits,
    codec: Option<Arc<Codec>>,
    /// This catalogue's incarnation: written once when it is created, carried by cursors, so a
    /// cursor is never resumed against another catalogue whose generation numbers coincide.
    id: String,
}

/// A reader's hold on one generation: while it lives, retirement skips that generation.
#[derive(Debug)]
pub struct Pinned {
    pub manifest: Manifest,
    dir: PathBuf,
    max_file_bytes: u64,
    codec: Option<Arc<Codec>>,
    _pin: File,
}

#[cfg(test)]
fn crash_point(name: &str) {
    if std::env::var("PW_FACTS_CRASH").as_deref() == Ok(name) {
        std::process::abort();
    }
}

#[cfg(not(test))]
fn crash_point(_: &str) {}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn temp_name(stem: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    format!(
        "{stem}.tmp-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

/// Flush a directory's entries (a rename's durability) where the platform allows it.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Write `bytes` to `dir/name` durably: a private temporary file, flushed and closed, then
/// renamed into place. A content-addressed name that already exists is left as it is.
fn write_sealed(dir: &Path, name: &str, bytes: &[u8], point: &str) -> Result<(), String> {
    let path = dir.join(name);
    if path.exists() {
        return Ok(());
    }
    let tmp = dir.join(temp_name(name));
    let written = (|| {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", tmp.display()));
    }
    crash_point(point);
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })?;
    sync_dir(dir);
    Ok(())
}

fn manifest_name(g: u64) -> String {
    format!("gen-{g:010}.json")
}

fn generation_of(name: &str) -> Option<u64> {
    name.strip_prefix("gen-")?
        .strip_suffix(".json")?
        .parse()
        .ok()
}

/// Lock `f` within `wait`, shared or exclusive, polling (a hung holder never blocks forever).
fn lock_within(f: &File, shared: bool, wait: Duration) -> Result<(), String> {
    let until = Instant::now() + wait;
    loop {
        let r = if shared {
            f.try_lock_shared()
        } else {
            f.try_lock()
        };
        match r {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                return Err(format!(
                    "the fact catalogue is locked by another process for over {}s",
                    wait.as_secs()
                ))
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e.to_string()),
        }
    }
}

/// The catalogue lock, held while it lives.
struct CatalogueLock(File);

impl Drop for CatalogueLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

impl Store {
    /// The catalogue at `dir` (created when missing).
    pub fn open(dir: &Path) -> Result<Store, String> {
        for d in [
            dir.to_path_buf(),
            dir.join("segments"),
            dir.join("claims"),
            dir.join("resolutions"),
            dir.join("pins"),
        ] {
            std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let id_file = dir.join("catalogue.id");
        let fresh = digest(
            format!(
                "{:?}\0{}\0{}",
                std::time::SystemTime::now(),
                std::process::id(),
                dir.display()
            )
            .as_bytes(),
        )[..16]
            .to_owned();
        // Created once, never rewritten: the first writer wins and everyone reads its id.
        if let Ok(mut f) = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&id_file)
        {
            let _ = f.write_all(fresh.as_bytes());
            let _ = f.sync_all();
        }
        let id = std::fs::read_to_string(&id_file)
            .map(|t| t.trim().to_owned())
            .ok()
            .filter(|t| !t.is_empty() && t.len() <= 64 && t.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| format!("{}: not a catalogue id", id_file.display()))?;
        Ok(Store {
            dir: dir.to_path_buf(),
            limits: Limits::default(),
            codec: None,
            id,
        })
    }

    /// This catalogue's incarnation id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The store writing and reading segments with `codec` (the predicate types facts are
    /// blocks of). Without one, generations can be pinned and their claims read, but no
    /// segment is written or decoded.
    pub fn with_codec(mut self, codec: Codec) -> Store {
        self.codec = Some(Arc::new(codec));
        self
    }

    /// The catalogue of the Work Space whose home root is `home`.
    pub fn for_home(home: &Path) -> Result<Store, String> {
        Store::open(&home.join(".patchwork/facts"))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn lock(&self, shared: bool) -> Result<CatalogueLock, String> {
        let p = self.dir.join("catalogue.lock");
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&p)
            .map_err(|e| format!("{}: {e}", p.display()))?;
        lock_within(&f, shared, self.limits.lock_wait)?;
        Ok(CatalogueLock(f))
    }

    /// Every manifest's generation number, valid or not, ascending.
    fn numbers(&self) -> Vec<u64> {
        let mut n: Vec<u64> = std::fs::read_dir(&self.dir)
            .map(|d| {
                d.flatten()
                    .filter_map(|e| generation_of(&e.file_name().to_string_lossy()))
                    .collect()
            })
            .unwrap_or_default();
        n.sort_unstable();
        n
    }

    /// The manifest of generation `g`, checked: its format, its number, and that every file
    /// it names exists with the recorded length.
    fn manifest(&self, g: u64) -> Result<Manifest, String> {
        let p = self.dir.join(manifest_name(g));
        let len = std::fs::metadata(&p)
            .map_err(|e| format!("{}: {e}", p.display()))?
            .len();
        if len > self.limits.max_file_bytes {
            return Err(format!("{}: {len} bytes, over the bound", p.display()));
        }
        let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        let m: Manifest =
            serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", p.display()))?;
        if m.format != FORMAT || m.version != VERSION || m.generation != g {
            return Err(format!(
                "{}: not generation {g} of {FORMAT} v{VERSION}",
                p.display()
            ));
        }
        let files = m
            .segments
            .iter()
            .map(|s| ("segments", &s.file, s.bytes))
            .chain(m.claims.iter().map(|c| ("claims", &c.file, c.bytes)))
            .chain(
                m.resolutions
                    .iter()
                    .map(|r| ("resolutions", &r.file, r.bytes)),
            );
        for (sub, f, bytes) in files {
            let fp = self.dir.join(sub).join(f);
            match std::fs::metadata(&fp) {
                Ok(md) if md.len() == bytes => {}
                Ok(md) => {
                    return Err(format!(
                        "{}: {} bytes, the manifest says {bytes}",
                        fp.display(),
                        md.len()
                    ))
                }
                Err(e) => return Err(format!("{}: {e}", fp.display())),
            }
        }
        Ok(m)
    }

    /// The newest valid manifest, and the invalid ones newer than it.
    fn newest(&self) -> (Option<Manifest>, Vec<String>) {
        let mut invalid = Vec::new();
        for g in self.numbers().into_iter().rev() {
            match self.manifest(g) {
                Ok(m) => return (Some(m), invalid),
                Err(e) => invalid.push(e),
            }
        }
        (None, invalid)
    }

    /// The newest published generation's number.
    pub fn current(&self) -> Result<Option<u64>, String> {
        let _l = self.lock(true)?;
        Ok(self.newest().0.map(|m| m.generation))
    }

    /// Pin generation `g` (the newest when `None`) for reading. A retired generation is an
    /// error naming it, never another generation's facts.
    pub fn pin(&self, g: Option<u64>) -> Result<Pinned, String> {
        let _l = self.lock(true)?;
        let manifest = match g {
            Some(g) => self
                .manifest(g)
                .map_err(|e| format!("generation {g} is not available (retired?): {e}"))?,
            None => self
                .newest()
                .0
                .ok_or("no fact generation is published yet")?,
        };
        let p = self
            .dir
            .join("pins")
            .join(format!("{:010}.pin", manifest.generation));
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&p)
            .map_err(|e| format!("{}: {e}", p.display()))?;
        // Retirement only locks a pin exclusively while it holds the catalogue lock, which this
        // reader shares: the shared lock is free.
        f.try_lock_shared()
            .map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(Pinned {
            manifest,
            dir: self.dir.clone(),
            max_file_bytes: self.limits.max_file_bytes,
            codec: self.codec.clone(),
            _pin: f,
        })
    }

    /// Publish `c` if its inputs are still the current ones. `recheck` reads the inputs again
    /// (under the catalogue lock); a candidate whose analysis or resolution projection differs
    /// from what is on disk now is refused.
    ///
    /// A candidate is assembled over its `base` generation: it is refused when a generation with
    /// other segments was published since (another unit's layer, another root's re-cut would be
    /// lost by replacing it). A generation that only recorded a resolution names the same
    /// segments as its base, so the candidate re-bases over it.
    pub fn publish(&self, c: Candidate, recheck: &dyn Fn() -> Inputs) -> Result<Outcome, String> {
        if c.parts.len() > self.limits.max_segments {
            return Ok(Outcome::Refused {
                reason: format!(
                    "{} segments, over the {} bound",
                    c.parts.len(),
                    self.limits.max_segments
                ),
            });
        }
        // Encoding is pure work, done before the lock: publishers queue only for the I/O.
        let mut sealed: Vec<(SegmentRef, Option<Vec<u8>>)> = Vec::new();
        for p in c.parts {
            match p {
                Part::Keep(r) => sealed.push((r, None)),
                Part::New {
                    prefix,
                    tier,
                    unit,
                    inputs,
                    facts,
                } => {
                    let codec = self
                        .codec
                        .as_ref()
                        .ok_or("the fact store has no codec: segments cannot be written")?;
                    let bytes = codec.encode(
                        &facts,
                        &Scope {
                            prefix: prefix.clone(),
                            tier: tier.clone(),
                            unit: unit.clone(),
                        },
                    )?;
                    if bytes.len() as u64 > self.limits.max_file_bytes {
                        return Ok(Outcome::Refused {
                            reason: format!("a segment of {prefix:?} is over the file bound"),
                        });
                    }
                    let sha = digest(&bytes);
                    let r = SegmentRef {
                        prefix,
                        tier,
                        unit,
                        file: format!("{sha}.acf"),
                        sha256: sha,
                        bytes: bytes.len() as u64,
                        inputs,
                    };
                    sealed.push((r, Some(bytes)));
                }
            }
        }
        let _l = self.lock(false)?;
        let (newest, _) = self.newest();
        // The current generation already is this candidate (the same resolution and the same
        // sealed segments, as another publisher's identical analysis gives): nothing to do.
        if let Some(n) = &newest {
            let same = n.segments.len() == sealed.len()
                && n.segments.iter().zip(&sealed).all(|(a, (b, _))| a == b);
            if n.resolution == c.inputs.resolution() && same {
                return Ok(Outcome::Unchanged {
                    generation: n.generation,
                });
            }
        }
        let mut cleanup = self.clean_locked();
        let now = recheck();
        if now.analysis() != c.inputs.analysis() {
            let changed = now.changed_files(&c.inputs);
            return Ok(Outcome::Refused {
                reason: format!(
                    "inputs changed during analysis ({} file(s), first {}): the analysis is stale",
                    changed.len(),
                    changed.first().map_or("a pack or tool", String::as_str)
                ),
            });
        }
        if now.resolution() != c.inputs.resolution() {
            return Ok(Outcome::Refused {
                reason: "a claims file changed during analysis: the resolution is stale".into(),
            });
        }
        if let Some(n) = &newest {
            let rebased = match c.base {
                Some(b) if b == n.generation => true,
                Some(b) => self.manifest(b).is_ok_and(|m| m.segments == n.segments),
                None => false,
            };
            if !rebased {
                return Ok(Outcome::Refused {
                    reason: format!(
                        "assembled over {}; generation {} has other segments since: assemble it again",
                        c.base
                            .map_or_else(|| "no generation".to_owned(), |b| format!("generation {b}")),
                        n.generation
                    ),
                });
            }
        }
        let mut segments = Vec::new();
        let mut total = 0u64;
        for (r, bytes) in sealed {
            if let Some(bytes) = bytes {
                write_sealed(
                    &self.dir.join("segments"),
                    &r.file,
                    &bytes,
                    "segment-written",
                )?;
            }
            total += r.bytes;
            segments.push(r);
        }
        let mut claims = Vec::new();
        for (f, bytes) in c.inputs.claims.iter().zip(&c.claims) {
            let file = format!("{}.bin", f.sha256);
            write_sealed(&self.dir.join("claims"), &file, bytes, "claims-written")?;
            total += bytes.len() as u64;
            claims.push(ClaimRef {
                path: f.path.clone(),
                file,
                sha256: f.sha256.clone(),
                bytes: bytes.len() as u64,
            });
        }
        if total > self.limits.max_generation_bytes {
            return Ok(Outcome::Refused {
                reason: format!("{total} bytes, over the generation bound"),
            });
        }
        crash_point("segments-renamed");
        let generation = self.numbers().last().copied().unwrap_or(0) + 1;
        let m = Manifest {
            format: FORMAT.into(),
            version: VERSION,
            generation,
            base: c.base,
            published: now_ms(),
            analysis: c.inputs.analysis(),
            resolution: c.inputs.resolution(),
            inputs: c.inputs,
            segments,
            claims,
            coverage: c.coverage,
            resolutions: Vec::new(),
        };
        let bytes = serde_json::to_vec_pretty(&m).map_err(|e| e.to_string())?;
        write_sealed(
            &self.dir,
            &manifest_name(generation),
            &bytes,
            "manifest-written",
        )?;
        crash_point("manifest-renamed");
        let retired = self.retire_locked();
        cleanup.retired = retired.retired;
        cleanup.pinned = retired.pinned;
        cleanup.removed.extend(retired.removed);
        cleanup.failed.extend(retired.failed);
        Ok(Outcome::Published {
            generation,
            cleanup,
        })
    }

    /// Recovery on its own: temporary and unreferenced files removed, old unpinned
    /// generations retired, what was found reported.
    pub fn recover(&self) -> Result<Cleanup, String> {
        let _l = self.lock(false)?;
        let mut c = self.clean_locked();
        let r = self.retire_locked();
        c.retired = r.retired;
        c.pinned = r.pinned;
        c.removed.extend(r.removed);
        c.failed.extend(r.failed);
        Ok(c)
    }

    /// Under the exclusive lock: temporary files (their writer is gone, since writers hold the
    /// lock) and files no valid manifest names are removed; invalid manifests are reported.
    fn clean_locked(&self) -> Cleanup {
        let mut c = Cleanup::default();
        let mut living: BTreeSet<PathBuf> = BTreeSet::new();
        for g in self.numbers() {
            match self.manifest(g) {
                Ok(m) => {
                    living.extend(
                        m.segments
                            .iter()
                            .map(|s| self.dir.join("segments").join(&s.file)),
                    );
                    living.extend(
                        m.claims
                            .iter()
                            .map(|s| self.dir.join("claims").join(&s.file)),
                    );
                    living.extend(
                        m.resolutions
                            .iter()
                            .map(|r| self.dir.join("resolutions").join(&r.file)),
                    );
                    living.insert(self.dir.join("pins").join(format!("{g:010}.pin")));
                }
                Err(e) => c.invalid.push(e),
            }
        }
        for sub in ["", "segments", "claims", "resolutions", "pins"] {
            let d = self.dir.join(sub);
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in rd.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                let temp = name.contains(".tmp-");
                let managed = !sub.is_empty() && p.is_file();
                if temp || (managed && !living.contains(&p)) {
                    match std::fs::remove_file(&p) {
                        Ok(()) => c.removed.push(format!("{sub}/{name}")),
                        Err(_) => c.failed.push(format!("{sub}/{name}")),
                    }
                }
            }
        }
        c
    }

    /// Under the exclusive lock: every generation whose segments are not among the newest
    /// `keep` distinct sets (or past `max_kept`) and whose pin is free is retired (its manifest
    /// and pin removed), then the files it alone named.
    fn retire_locked(&self) -> Cleanup {
        let mut c = Cleanup::default();
        let mut sets: Vec<Vec<String>> = Vec::new();
        let mut kept = 0usize;
        let mut old = Vec::new();
        for g in self.numbers().into_iter().rev() {
            let Ok(m) = self.manifest(g) else { continue };
            let set: Vec<String> = m.segments.iter().map(|s| s.sha256.clone()).collect();
            if !sets.contains(&set) {
                sets.push(set);
            }
            if sets.len() <= self.limits.keep.max(1) && kept < self.limits.max_kept.max(1) {
                kept += 1;
            } else {
                old.push(g);
            }
        }
        old.reverse();
        for &g in &old {
            let pin = self.dir.join("pins").join(format!("{g:010}.pin"));
            let f = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&pin);
            let Ok(f) = f else {
                c.failed.push(format!("pins/{g:010}.pin"));
                continue;
            };
            // Never wait for a reader: a pinned generation is skipped, tried again next time.
            if f.try_lock().is_err() {
                c.pinned.push(g);
                continue;
            }
            match std::fs::remove_file(self.dir.join(manifest_name(g))) {
                Ok(()) => c.retired.push(g),
                Err(_) => c.failed.push(manifest_name(g)),
            }
            let _ = f.unlock();
            drop(f);
            let _ = std::fs::remove_file(&pin);
        }
        let swept = self.clean_locked();
        c.removed = swept.removed;
        c.failed.extend(swept.failed);
        c
    }

    /// Record `acf`'s claim-to-fact resolution (`record`: what each claim resolved to, or that it
    /// did not), computed against generation `generation`, as a new generation naming the same
    /// segments. Refused when that generation's resolution projection is no longer the current
    /// one's (its claims or facts changed since); unchanged when the same record is there.
    pub fn record_resolution(
        &self,
        generation: u64,
        acf: &str,
        record: &serde_json::Value,
    ) -> Result<Outcome, String> {
        let bytes = serde_json::to_vec(record).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > self.limits.max_file_bytes {
            return Ok(Outcome::Refused {
                reason: "the resolution record is over the file bound".into(),
            });
        }
        let sha = digest(&bytes);
        let _l = self.lock(false)?;
        let (newest, _) = self.newest();
        let Some(mut m) = newest else {
            return Ok(Outcome::Refused {
                reason: "no generation is published".into(),
            });
        };
        let was = match self.manifest(generation) {
            Ok(w) => w,
            Err(_) => {
                return Ok(Outcome::Refused {
                    reason: format!("generation {generation} is retired: the resolution is stale"),
                })
            }
        };
        if was.resolution != m.resolution || was.segments != m.segments {
            return Ok(Outcome::Refused {
                reason: format!(
                    "resolved against generation {generation}; generation {} has other claims or facts",
                    m.generation
                ),
            });
        }
        if m.resolutions
            .iter()
            .any(|r| r.acf == acf && r.sha256 == sha)
        {
            return Ok(Outcome::Unchanged {
                generation: m.generation,
            });
        }
        let mut cleanup = self.clean_locked();
        let file = format!("{sha}.json");
        write_sealed(
            &self.dir.join("resolutions"),
            &file,
            &bytes,
            "resolution-written",
        )?;
        m.resolutions.retain(|r| r.acf != acf);
        m.resolutions.push(ResolutionRef {
            acf: acf.to_owned(),
            file,
            sha256: sha,
            bytes: bytes.len() as u64,
        });
        m.resolutions.sort_by(|a, b| a.acf.cmp(&b.acf));
        m.base = Some(m.generation);
        m.generation = self.numbers().last().copied().unwrap_or(0) + 1;
        m.published = now_ms();
        let out = serde_json::to_vec_pretty(&m).map_err(|e| e.to_string())?;
        write_sealed(
            &self.dir,
            &manifest_name(m.generation),
            &out,
            "manifest-written",
        )?;
        let retired = self.retire_locked();
        cleanup.retired = retired.retired;
        cleanup.pinned = retired.pinned;
        cleanup.removed.extend(retired.removed);
        cleanup.failed.extend(retired.failed);
        Ok(Outcome::Published {
            generation: m.generation,
            cleanup,
        })
    }

    /// Publish a demand-driven tier's facts for one unit, computed against generation `base`.
    /// Refused when `base`'s analysis is no longer the current one's (the tier finished against
    /// obsolete inputs) or the inputs changed since.
    pub fn publish_layer(
        &self,
        base: u64,
        prefix: &str,
        tier: &str,
        unit: &str,
        facts: Facts,
        recheck: &dyn Fn() -> Inputs,
    ) -> Result<Outcome, String> {
        let current = self.pin(None)?;
        let was = match self.manifest(base) {
            Ok(m) => m,
            Err(_) => {
                return Ok(Outcome::Refused {
                    reason: format!("generation {base} is retired: the tier's inputs are unknown"),
                })
            }
        };
        if was.analysis != current.manifest.analysis {
            return Ok(Outcome::Refused {
                reason: format!(
                    "the {tier} tier for {unit} was computed against generation {base}, whose inputs are obsolete"
                ),
            });
        }
        let m = current.manifest.clone();
        let claims = m
            .claims
            .iter()
            .map(|c| current.claim_bytes(&c.path))
            .collect::<Result<Vec<_>, _>>()?;
        drop(current);
        let inputs = m.inputs.root_analysis(prefix).unwrap_or_default();
        let mut parts: Vec<Part> = m
            .segments
            .iter()
            .filter(|s| !(s.prefix == prefix && s.tier == tier && s.unit.as_deref() == Some(unit)))
            .cloned()
            .map(Part::Keep)
            .collect();
        parts.push(Part::New {
            prefix: prefix.into(),
            tier: tier.into(),
            unit: Some(unit.into()),
            inputs,
            facts,
        });
        let mut coverage = m.coverage.clone();
        let units = coverage.tiers.entry(tier.into()).or_default();
        if !units.iter().any(|u| u == unit) {
            units.push(unit.into());
            units.sort();
        }
        self.publish(
            Candidate {
                base: Some(m.generation),
                inputs: m.inputs,
                parts,
                claims,
                coverage,
            },
            recheck,
        )
    }
}

/// Segment bytes whose decoded facts one process keeps (decision 8's in-memory indexes).
pub const MAX_CACHED_BYTES: u64 = 512 << 20;

/// This process's limit, at most [`MAX_CACHED_BYTES`].
static CACHE_LIMIT: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(MAX_CACHED_BYTES);

/// Lower this process's decoded-segment cache: every AI session runs its own server beside the
/// desktop, so its share of the machine is the bound that matters.
pub fn limit_cache(bytes: u64) {
    CACHE_LIMIT.store(
        bytes.min(MAX_CACHED_BYTES),
        std::sync::atomic::Ordering::Relaxed,
    );
}

type Decoded = (u64, std::collections::HashMap<String, (u64, Arc<Facts>)>);

/// Decoded segments by digest, for a resident process (the desktop, `patchwork mcp`): a sealed
/// segment never changes, so its digest names its facts, verified when first read. Bounded by
/// [`MAX_CACHED_BYTES`] of segment bytes; over it the cache is emptied, which costs one decode
/// per segment again.
fn decoded() -> &'static std::sync::Mutex<Decoded> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Decoded>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn cached(sha: &str) -> Option<Facts> {
    let c = decoded().lock().ok()?;
    c.1.get(sha).map(|(_, f)| Facts::clone(f))
}

fn remember(sha: &str, bytes: u64, facts: &Facts) {
    let Ok(mut c) = decoded().lock() else { return };
    let limit = CACHE_LIMIT.load(std::sync::atomic::Ordering::Relaxed);
    if bytes > limit {
        return;
    }
    if c.0 + bytes > limit {
        *c = Decoded::default();
    }
    c.0 += bytes;
    c.1.insert(sha.to_owned(), (bytes, Arc::new(facts.clone())));
}

impl Pinned {
    pub fn generation(&self) -> u64 {
        self.manifest.generation
    }

    fn sealed(&self, sub: &str, file: &str, sha: &str) -> Result<Vec<u8>, String> {
        let p = self.dir.join(sub).join(file);
        let len = std::fs::metadata(&p)
            .map_err(|e| format!("{}: {e}", p.display()))?
            .len();
        if len > self.max_file_bytes {
            return Err(format!("{}: {len} bytes, over the bound", p.display()));
        }
        let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        if digest(&bytes) != sha {
            return Err(format!(
                "{}: its bytes do not match the manifest's digest",
                p.display()
            ));
        }
        Ok(bytes)
    }

    fn segment(&self, s: &SegmentRef) -> Result<Facts, String> {
        if let Some(f) = cached(&s.sha256) {
            return Ok(f);
        }
        let bytes = self.sealed("segments", &s.file, &s.sha256)?;
        let codec = self
            .codec
            .as_ref()
            .ok_or("the fact store has no codec: segments cannot be read")?;
        let (facts, scope) = codec
            .decode(&bytes)
            .map_err(|e| format!("{}: {e}", s.file))?;
        if scope.prefix != s.prefix || scope.tier != s.tier || scope.unit != s.unit {
            return Err(format!("{}: not the segment the manifest names", s.file));
        }
        remember(&s.sha256, s.bytes, &facts);
        Ok(facts)
    }

    /// One root's facts for one tier in this generation (unqualified): its segments of that tier.
    pub fn tier_facts(&self, prefix: &str, tier: &str) -> Result<Option<Facts>, String> {
        let mut out: Option<Facts> = None;
        for s in self
            .manifest
            .segments
            .iter()
            .filter(|s| s.prefix == prefix && s.tier == tier)
        {
            let seg = self.segment(s)?;
            out = Some(match out {
                Some(f) => f.layer(seg),
                None => seg,
            });
        }
        Ok(out)
    }

    /// One root's facts in this generation (unqualified): its syntax segment with every tier
    /// layer over it.
    pub fn root_facts(&self, prefix: &str) -> Result<Option<Facts>, String> {
        let mut out: Option<Facts> = None;
        for s in self.manifest.segments.iter().filter(|s| s.prefix == prefix) {
            let seg = self.segment(s)?;
            out = Some(match out {
                Some(f) => f.layer(seg),
                None => seg,
            });
        }
        Ok(out)
    }

    /// Every root's facts, qualified and joined ([`Facts::combine`]).
    pub fn facts(&self) -> Result<Facts, String> {
        let mut prefixes: Vec<&str> = Vec::new();
        for s in &self.manifest.segments {
            if !prefixes.contains(&s.prefix.as_str()) {
                prefixes.push(&s.prefix);
            }
        }
        let mut parts = Vec::new();
        for p in prefixes {
            if let Some(f) = self.root_facts(p)? {
                parts.push(f.qualify(p));
            }
        }
        Ok(Facts::combine(parts))
    }

    /// The resolution recorded for `acf` in this generation, if any.
    pub fn resolution(&self, acf: &str) -> Result<Option<serde_json::Value>, String> {
        let Some(r) = self.manifest.resolutions.iter().find(|r| r.acf == acf) else {
            return Ok(None);
        };
        let bytes = self.sealed("resolutions", &r.file, &r.sha256)?;
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| format!("{}: {e}", r.file))
    }

    /// The exact bytes of a claims file as this generation bound it.
    pub fn claim_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        let c = self
            .manifest
            .claims
            .iter()
            .find(|c| c.path == path)
            .ok_or_else(|| {
                format!(
                    "generation {} binds no claims file {path}",
                    self.generation()
                )
            })?;
        self.sealed("claims", &c.file, &c.sha256)
    }
}

impl Facts {
    /// `layer` over these facts: its entities, references and limits added (a deep tier adds
    /// what the syntax tier could not see), its units replacing none.
    pub fn layer(mut self, layer: Facts) -> Facts {
        self.entities.extend(layer.entities);
        self.references.extend(layer.references);
        self.files.extend(layer.files);
        self.files.sort();
        self.files.dedup();
        self.limits.extend(layer.limits);
        self.limits.dedup();
        self.problems.extend(layer.problems);
        self.problems.sort();
        self.problems.dedup();
        self.unsupported.extend(layer.unsupported);
        self.unsupported.sort();
        self.unsupported.dedup();
        if self.units.is_empty() {
            self.units = layer.units;
        }
        self
    }
}

/// What discovery found: the roots' files, and whether a file bound cut the list short (then
/// coverage is incomplete: an absent item may be in a file never listed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    pub parts: Vec<RootFiles>,
    pub truncated: bool,
}

/// What [`open`] returned.
#[derive(Debug)]
pub struct Opened {
    pub facts: Facts,
    /// The generation these facts are, pinned; none when publication was refused (the facts
    /// are fresh but unpublished) or the store is unusable.
    pub pinned: Option<Pinned>,
    /// Roots whose syntax segment was reused without re-cutting.
    pub reused: Vec<String>,
    /// Roots re-cut, with the files that changed.
    pub recut: Vec<(String, usize)>,
    pub notes: Vec<String>,
    /// Milliseconds per phase: `inputs` (reading and digesting them), `facts` (reused segments
    /// decoded, changed roots re-cut), `publish`.
    pub timings: Vec<(&'static str, u64)>,
}

fn not_indexed(prefix: &str, e: &str) -> Facts {
    let text = format!("{}: not indexed: {e}", prefix.trim_end_matches(':'));
    Facts {
        problems: vec![text.clone()],
        limits: vec![FactLimit {
            problem: true,
            file: None,
            krate: None,
            text,
        }],
        ..Facts::default()
    }
}

/// The Work Space's facts for `parts`, through the catalogue at `store`: the current
/// generation when its analysis projection matches the inputs on disk (no pack runs), else
/// each changed root re-cut (only its changed files when the generation has its facts), the
/// rest reused, and the result published. `claims` are bound and retained. `rediscover`
/// lists the roots' files again under the catalogue lock, so a file added or removed while
/// the pack cut refuses publication like a changed one.
pub fn open(
    store: &Store,
    found: &Discovery,
    claims: &[ClaimFile],
    rediscover: &dyn Fn() -> Discovery,
) -> Result<Opened, String> {
    // Only the files the pack reads are analysis inputs (and what it is handed).
    let inputs_of = PackInputs::active();
    let admitted = inputs_of.filter(&found.parts);
    let parts = &admitted[..];
    let started = Instant::now();
    let mut timings = Vec::new();
    let mut lap = |name: &'static str, t: &mut Instant| {
        timings.push((name, t.elapsed().as_millis() as u64));
        *t = Instant::now();
    };
    let mut t = started;
    let pack = active_pack_identity();
    let (inputs, claim_bytes) = read_inputs(&pack, parts, claims, &store.limits);
    if let Some(c) = inputs
        .claims
        .iter()
        .find(|c| c.sha256.starts_with("unreadable"))
    {
        return Err(format!("claims file {}: {}", c.path, c.sha256));
    }
    let current = store.pin(None).ok();
    lap("inputs", &mut t);
    let mut notes = Vec::new();
    let mut out_parts = Vec::new();
    let mut reused = Vec::new();
    let mut recut = Vec::new();
    let mut coverage = Coverage {
        complete: !found.truncated,
        truncated: found.truncated,
        ..Coverage::default()
    };
    let mut joined = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let token = inputs.root_analysis(&p.prefix).unwrap_or_default();
        let unreadable = inputs.roots[i]
            .files
            .iter()
            .filter(|f| f.sha256.starts_with("unreadable"))
            .count();
        let kept = current.as_ref().and_then(|c| {
            let segs: Vec<&SegmentRef> = c
                .manifest
                .segments
                .iter()
                .filter(|s| s.prefix == p.prefix)
                .collect();
            (!segs.is_empty() && segs.iter().all(|s| s.inputs == token))
                .then(|| segs.into_iter().cloned().collect::<Vec<_>>())
        });
        let (facts, indexed) = match (kept, &current) {
            (Some(segs), Some(c)) => {
                let f = c.root_facts(&p.prefix)?.unwrap_or_default();
                out_parts.extend(segs.into_iter().map(Part::Keep));
                reused.push(p.prefix.clone());
                let indexed = c
                    .manifest
                    .coverage
                    .roots
                    .iter()
                    .find(|r| r.prefix == p.prefix)
                    .is_none_or(|r| r.indexed);
                (f, indexed)
            }
            _ => {
                // The syntax tier alone is what the syntax cut updates: a deep tier's facts
                // are never written back as syntax (its layers, computed on the old bytes, are
                // dropped with the re-cut).
                let old = current
                    .as_ref()
                    .and_then(|c| c.tier_facts(&p.prefix, SYNTAX).ok().flatten())
                    .filter(|f| !f.units.is_empty());
                let cut = match (&old, &current) {
                    (Some(old), Some(c)) => {
                        let changed: Vec<String> = inputs
                            .changed_files(&c.manifest.inputs)
                            .into_iter()
                            .filter_map(|f| {
                                if p.prefix.is_empty() {
                                    (!parts
                                        .iter()
                                        .any(|o| !o.prefix.is_empty() && f.starts_with(&o.prefix)))
                                    .then_some(f)
                                } else {
                                    f.strip_prefix(&p.prefix).map(str::to_owned)
                                }
                            })
                            .collect();
                        let same_tools = c.manifest.inputs.pack == inputs.pack
                            && c.manifest.inputs.tools == inputs.tools
                            && c.manifest.inputs.config == inputs.config;
                        recut.push((p.prefix.clone(), changed.len()));
                        if same_tools {
                            crate::pack_facts_update(&p.root, &p.files, old, &changed)
                        } else {
                            crate::pack_facts(&p.root, &p.files)
                        }
                    }
                    _ => {
                        recut.push((p.prefix.clone(), p.files.len()));
                        crate::pack_facts(&p.root, &p.files)
                    }
                };
                let (f, indexed) = match cut {
                    Ok(f) => (f, true),
                    Err(e) if i == 0 => return Err(e),
                    Err(e) => (not_indexed(&p.prefix, &e), false),
                };
                out_parts.push(Part::New {
                    prefix: p.prefix.clone(),
                    tier: SYNTAX.into(),
                    unit: None,
                    inputs: token,
                    facts: f.clone(),
                });
                (f, indexed)
            }
        };
        // Complete only when every file was read and indexed with no pack problem: a problem
        // (an unresolved build unit, a root not indexed) means facts may be missing.
        let mut problems = Vec::new();
        if unreadable > 0 {
            problems.push(format!("{unreadable} file(s) unreadable"));
        }
        if !facts.problems.is_empty() {
            problems.push(format!("{} pack problem(s)", facts.problems.len()));
        }
        coverage.complete &= indexed && problems.is_empty();
        coverage.roots.push(RootCoverage {
            prefix: p.prefix.clone(),
            indexed,
            files: p.files.len(),
            problems,
        });
        joined.push(facts.qualify(&p.prefix));
    }
    let facts = Facts::combine(joined);
    lap("facts", &mut t);
    let base = current.as_ref().map(Pinned::generation);
    // Every root reused and the same claims: the current generation answers, no lock taken.
    if let Some(c) = current.filter(|c| {
        c.manifest.resolution == inputs.resolution()
            && out_parts.len() == c.manifest.segments.len()
            && out_parts.iter().all(|p| matches!(p, Part::Keep(_)))
    }) {
        return Ok(Opened {
            facts,
            pinned: Some(c),
            reused,
            recut,
            notes,
            timings,
        });
    }
    let candidate = Candidate {
        base,
        inputs,
        parts: out_parts,
        claims: claim_bytes,
        coverage,
    };
    let recheck = || {
        read_inputs(
            &pack,
            &inputs_of.filter(&rediscover().parts),
            claims,
            &store.limits,
        )
        .0
    };
    let pinned = match store.publish(candidate, &recheck)? {
        Outcome::Published {
            generation,
            cleanup,
        } => {
            if !cleanup.removed.is_empty() || !cleanup.invalid.is_empty() {
                notes.push(format!(
                    "facts: generation {generation}; removed {} file(s), retired {:?}, {} invalid manifest(s)",
                    cleanup.removed.len(),
                    cleanup.retired,
                    cleanup.invalid.len()
                ));
            }
            store.pin(Some(generation)).ok()
        }
        Outcome::Unchanged { generation } => store.pin(Some(generation)).ok(),
        Outcome::Refused { reason } => {
            notes.push(format!("facts not published: {reason}"));
            None
        }
    };
    lap("publish", &mut t);
    Ok(Opened {
        facts,
        pinned,
        reused,
        recut,
        notes,
        timings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pw-facts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// Synthetic inputs: the home root's one file has digest `v`, `other:`'s is fixed, and the
    /// claims file holds `c`.
    fn inputs(v: &str, c: &str) -> Inputs {
        let root = |prefix: &str, sha: &str| RootInputs {
            prefix: prefix.into(),
            root: prefix.into(),
            files: vec![FileInput {
                path: "lib.rs".into(),
                sha256: sha.into(),
                bytes: 1,
            }],
        };
        Inputs {
            pack: "test 1".into(),
            tools: vec!["source t".into()],
            config: BTreeMap::new(),
            roots: vec![root("", v), root("other:", "fixed")],
            claims: vec![FileInput {
                path: "workspace.acf".into(),
                sha256: digest(c.as_bytes()),
                bytes: c.len() as u64,
            }],
        }
    }

    fn facts(entity: &str) -> Facts {
        Facts {
            pack: "test 1".into(),
            entities: vec![crate::Entity {
                file: "lib.rs".into(),
                krate: "k".into(),
                path: format!("k::{entity}"),
                name: entity.into(),
                template: "rust.fn".into(),
                base: "code.callable".into(),
                // Its own place in the file: another item is another logical fact.
                span: crate::Span {
                    start_line: 1,
                    end_line: 1,
                    start_byte: entity.bytes().map(usize::from).sum(),
                    end_byte: 1,
                },
                fingerprint: entity.into(),
                public: true,
                ..crate::Entity::default()
            }],
            files: vec!["lib.rs".into()],
            ..Facts::default()
        }
    }

    /// A full candidate: both roots new, the home root's facts naming `entity`.
    fn candidate(i: &Inputs, entity: &str, claims: &str, base: Option<u64>) -> Candidate {
        let part = |prefix: &str, e: &str| Part::New {
            prefix: prefix.into(),
            tier: SYNTAX.into(),
            unit: None,
            inputs: i.root_analysis(prefix).unwrap(),
            facts: facts(e),
        };
        Candidate {
            base,
            inputs: i.clone(),
            parts: vec![part("", entity), part("other:", "other")],
            claims: vec![claims.as_bytes().to_vec()],
            coverage: Coverage {
                complete: true,
                ..Coverage::default()
            },
        }
    }

    fn published(o: Outcome) -> u64 {
        match o {
            Outcome::Published { generation, .. } => generation,
            o => panic!("not published: {o:?}"),
        }
    }

    fn paths(f: &Facts) -> Vec<String> {
        let mut p: Vec<String> = f.entities.iter().map(|e| e.path.clone()).collect();
        p.sort();
        p
    }

    #[test]
    fn a_stale_analysis_is_refused() {
        // A starts at input 7, B at input 8 and finishes first; then A tries to publish.
        let s = Store::open(&scratch("stale"))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        let disk = RefCell::new(inputs("7", "c"));
        let a = candidate(&disk.borrow(), "seven", "c", None);
        *disk.borrow_mut() = inputs("8", "c");
        let b = candidate(&disk.borrow(), "eight", "c", None);
        let g = published(s.publish(b, &|| disk.borrow().clone()).unwrap());
        match s.publish(a, &|| disk.borrow().clone()).unwrap() {
            Outcome::Refused { reason } => assert!(reason.contains("stale"), "{reason}"),
            o => panic!("{o:?}"),
        }
        let p = s.pin(None).unwrap();
        assert_eq!(p.generation(), g);
        assert_eq!(paths(&p.facts().unwrap()), ["k::eight", "k::other"]);
        drop(p);
        // A claims file that changed while analysing refuses too. (A candidate identical to the
        // current generation is answered unchanged instead: nothing would be published.)
        let c = candidate(&inputs("8", "c"), "eight-again", "c", Some(g));
        *disk.borrow_mut() = inputs("8", "d");
        assert!(matches!(
            s.publish(c, &|| disk.borrow().clone()).unwrap(),
            Outcome::Refused { .. }
        ));
    }

    #[test]
    fn a_tier_finishing_against_obsolete_inputs_is_refused() {
        let s = Store::open(&scratch("tier"))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        let disk = RefCell::new(inputs("1", "c"));
        let recheck = || disk.borrow().clone();
        let g1 = published(
            s.publish(candidate(&disk.borrow(), "one", "c", None), &recheck)
                .unwrap(),
        );
        // A deep tier computed against generation 1 while the inputs stay: published as a
        // layer, its facts over the syntax facts, its unit in the coverage.
        let g2 = published(
            s.publish_layer(g1, "", "semantic", "k", facts("deep"), &recheck)
                .unwrap(),
        );
        let p = s.pin(None).unwrap();
        assert_eq!(p.generation(), g2);
        assert_eq!(p.manifest.coverage.tiers["semantic"], ["k"]);
        assert_eq!(
            paths(&p.facts().unwrap()),
            ["k::deep", "k::one", "k::other"]
        );
        drop(p);
        // The inputs change and a new generation is published; a tier that started against
        // generation 2 then finishes: refused.
        *disk.borrow_mut() = inputs("2", "c");
        published(
            s.publish(candidate(&disk.borrow(), "two", "c", Some(g2)), &recheck)
                .unwrap(),
        );
        match s
            .publish_layer(g2, "", "semantic", "k", facts("late"), &recheck)
            .unwrap()
        {
            Outcome::Refused { reason } => assert!(reason.contains("obsolete"), "{reason}"),
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn a_reader_pinning_a_generation_keeps_it_through_retirement() {
        let mut s = Store::open(&scratch("pins"))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        s.limits.keep = 1;
        let disk = RefCell::new(inputs("1", "c"));
        let g1 = published(
            s.publish(candidate(&disk.borrow(), "one", "c", None), &|| {
                disk.borrow().clone()
            })
            .unwrap(),
        );
        let reader = s.pin(Some(g1)).unwrap();
        for (i, v) in ["2", "3"].iter().enumerate() {
            *disk.borrow_mut() = inputs(v, "c");
            match s
                .publish(
                    candidate(&disk.borrow(), v, "c", s.current().unwrap()),
                    &|| disk.borrow().clone(),
                )
                .unwrap()
            {
                Outcome::Published { cleanup, .. } => {
                    assert!(cleanup.pinned.contains(&g1), "{cleanup:?}");
                    // Generation 2 is not pinned: retired when 3 is published.
                    if i == 1 {
                        assert_eq!(cleanup.retired, [g1 + 1]);
                    }
                }
                o => panic!("{o:?}"),
            }
        }
        // The pinned generation still reads, with its own facts.
        assert_eq!(paths(&reader.facts().unwrap()), ["k::one", "k::other"]);
        assert!(s.pin(Some(g1 + 1)).unwrap_err().contains("retired"));
        drop(reader);
        let c = s.recover().unwrap();
        assert_eq!(c.retired, [g1]);
        assert!(s.pin(Some(g1)).is_err());
        // Readers racing retirement from threads: every pin that succeeds reads its facts.
        let disk = std::sync::Mutex::new(inputs("3", "c"));
        let s = &s;
        std::thread::scope(|t| {
            for _ in 0..4 {
                t.spawn(move || {
                    for _ in 0..20 {
                        if let Ok(p) = s.pin(None) {
                            assert_eq!(p.facts().unwrap().entities.len(), 2);
                        }
                    }
                });
            }
            for v in 4..12 {
                let i = inputs(&v.to_string(), "c");
                *disk.lock().unwrap() = i.clone();
                let _ = s.publish(candidate(&i, "n", "c", s.current().unwrap()), &|| {
                    disk.lock().unwrap().clone()
                });
            }
        });
    }

    #[test]
    fn a_cursor_survives_resolution_records() {
        // Page one pins nothing past its call; resolution records then publish generations
        // naming the same segments, which must not retire the cursor's generation.
        let mut s = Store::open(&scratch("cursor"))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        s.limits.keep = 1;
        let disk = RefCell::new(inputs("1", "c"));
        let recheck = || disk.borrow().clone();
        let g = published(
            s.publish(candidate(&disk.borrow(), "one", "c", None), &recheck)
                .unwrap(),
        );
        let mut at = g;
        for i in 0..6 {
            at = published(
                s.record_resolution(at, "workspace.acf", &serde_json::json!({ "n": i }))
                    .unwrap(),
            );
        }
        assert!(
            s.pin(Some(g)).is_ok(),
            "the cursor's generation is still there"
        );
        // New facts: with keep 1 the old segments' generations go.
        *disk.borrow_mut() = inputs("2", "c");
        published(
            s.publish(candidate(&disk.borrow(), "two", "c", Some(at)), &recheck)
                .unwrap(),
        );
        assert!(s.pin(Some(g)).is_err());
    }

    #[test]
    fn a_segment_shared_by_two_generations_is_retained_while_either_names_it() {
        let mut s = Store::open(&scratch("shared"))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        s.limits.keep = 1;
        let disk = RefCell::new(inputs("1", "c"));
        let g1 = published(
            s.publish(candidate(&disk.borrow(), "one", "c", None), &|| {
                disk.borrow().clone()
            })
            .unwrap(),
        );
        let other = s.pin(None).unwrap().manifest.segments[1].clone();
        // Generation 2 changes only the home root: `other:` is kept, the same file.
        *disk.borrow_mut() = inputs("2", "c");
        let i = disk.borrow().clone();
        let c = Candidate {
            parts: vec![
                Part::New {
                    prefix: String::new(),
                    tier: SYNTAX.into(),
                    unit: None,
                    inputs: i.root_analysis("").unwrap(),
                    facts: facts("two"),
                },
                Part::Keep(other.clone()),
            ],
            ..candidate(&i, "two", "c", Some(g1))
        };
        match s.publish(c, &|| disk.borrow().clone()).unwrap() {
            Outcome::Published { cleanup, .. } => assert_eq!(cleanup.retired, [g1]),
            o => panic!("{o:?}"),
        }
        assert!(s.dir().join("segments").join(&other.file).exists());
        assert_eq!(
            paths(&s.pin(None).unwrap().facts().unwrap()),
            ["k::other", "k::two"]
        );
    }

    #[test]
    fn a_generation_retains_the_claims_it_bound() {
        // Page one of a query against generation G, then the mounted ACF changes and a new
        // generation is published; page two, against G, sees G's claims.
        let s = Store::open(&scratch("claims"))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        let disk = RefCell::new(inputs("1", "first claims"));
        let recheck = || disk.borrow().clone();
        let g = published(
            s.publish(
                candidate(&disk.borrow(), "one", "first claims", None),
                &recheck,
            )
            .unwrap(),
        );
        let page_one = s
            .pin(Some(g))
            .unwrap()
            .claim_bytes("workspace.acf")
            .unwrap();
        *disk.borrow_mut() = inputs("1", "second claims");
        let kept: Vec<Part> = s
            .pin(None)
            .unwrap()
            .manifest
            .segments
            .iter()
            .cloned()
            .map(Part::Keep)
            .collect();
        let c = Candidate {
            parts: kept,
            ..candidate(&disk.borrow(), "one", "second claims", Some(g))
        };
        let g2 = published(s.publish(c, &recheck).unwrap());
        let page_two = s
            .pin(Some(g))
            .unwrap()
            .claim_bytes("workspace.acf")
            .unwrap();
        assert_eq!(page_one, page_two);
        assert_eq!(page_two, b"first claims");
        // A claim-only edit re-ran no analysis: the new generation names the same segments.
        assert_eq!(
            s.pin(Some(g2)).unwrap().manifest.segments,
            s.pin(Some(g)).unwrap().manifest.segments
        );
        assert_eq!(
            s.pin(Some(g2))
                .unwrap()
                .claim_bytes("workspace.acf")
                .unwrap(),
            b"second claims"
        );
    }

    #[test]
    fn a_resolution_lives_in_its_generation_and_follows_the_facts() {
        let s = Store::open(&scratch("resolution"))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        let disk = RefCell::new(inputs("1", "c"));
        let recheck = || disk.borrow().clone();
        let g1 = published(
            s.publish(candidate(&disk.borrow(), "one", "c", None), &recheck)
                .unwrap(),
        );
        let record =
            serde_json::json!({ "bindings": { "sys.a": "k::one" }, "unresolved": ["sys.b"] });
        let g2 = published(s.record_resolution(g1, "workspace.acf", &record).unwrap());
        let p = s.pin(Some(g2)).unwrap();
        assert_eq!(p.resolution("workspace.acf").unwrap(), Some(record.clone()));
        assert_eq!(
            p.manifest.segments,
            s.pin(Some(g1)).unwrap().manifest.segments
        );
        assert!(s
            .pin(Some(g1))
            .unwrap()
            .resolution("workspace.acf")
            .unwrap()
            .is_none());
        drop(p);
        // The same record again: nothing new.
        assert!(matches!(
            s.record_resolution(g2, "workspace.acf", &record).unwrap(),
            Outcome::Unchanged { .. }
        ));
        // A layer is other facts: its generation starts without the record.
        let g3 = published(
            s.publish_layer(g2, "", "semantic", "k", facts("deep"), &recheck)
                .unwrap(),
        );
        assert!(s
            .pin(Some(g3))
            .unwrap()
            .resolution("workspace.acf")
            .unwrap()
            .is_none());
        let g4 = published(s.record_resolution(g3, "workspace.acf", &record).unwrap());
        // New inputs: a new generation starts without it, and a resolution computed against the
        // old one is refused.
        *disk.borrow_mut() = inputs("2", "c");
        let g6 = published(
            s.publish(candidate(&disk.borrow(), "two", "c", Some(g4)), &recheck)
                .unwrap(),
        );
        assert!(s
            .pin(Some(g6))
            .unwrap()
            .resolution("workspace.acf")
            .unwrap()
            .is_none());
        match s.record_resolution(g4, "workspace.acf", &record).unwrap() {
            Outcome::Refused { reason } => {
                assert!(reason.contains("other claims or facts"), "{reason}")
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn concurrent_publishers_over_one_base_never_lose_each_others_work() {
        // Two jobs start from G: one adds unit A's layer, the other unit B's. The second must not
        // replace G+A with G+B (its candidate was assembled over G).
        let s = Store::open(&scratch("bases"))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        let disk = RefCell::new(inputs("1", "c"));
        let recheck = || disk.borrow().clone();
        let g = published(
            s.publish(candidate(&disk.borrow(), "one", "c", None), &recheck)
                .unwrap(),
        );
        let over_g = |unit: &str, entity: &str| {
            let m = s.pin(Some(g)).unwrap().manifest.clone();
            let mut parts: Vec<Part> = m.segments.iter().cloned().map(Part::Keep).collect();
            parts.push(Part::New {
                prefix: String::new(),
                tier: "semantic".into(),
                unit: Some(unit.into()),
                inputs: m.inputs.root_analysis("").unwrap(),
                facts: facts(entity),
            });
            Candidate {
                base: Some(g),
                parts,
                ..candidate(&disk.borrow(), "one", "c", Some(g))
            }
        };
        let (a, b) = (over_g("a", "from-a"), over_g("b", "from-b"));
        published(s.publish(a, &recheck).unwrap());
        match s.publish(b, &recheck).unwrap() {
            Outcome::Refused { reason } => {
                assert!(reason.contains("assemble it again"), "{reason}")
            }
            o => panic!("{o:?}"),
        }
        assert!(paths(&s.pin(None).unwrap().facts().unwrap()).contains(&"k::from-a".to_owned()));
        // A resolution recorded meanwhile names the same segments: a candidate over G re-bases.
        let ga = s.current().unwrap().unwrap();
        published(
            s.record_resolution(ga, "workspace.acf", &serde_json::json!({}))
                .unwrap(),
        );
        let m = s.pin(Some(ga)).unwrap().manifest.clone();
        let mut parts: Vec<Part> = m.segments.iter().cloned().map(Part::Keep).collect();
        parts.push(Part::New {
            prefix: String::new(),
            tier: "semantic".into(),
            unit: Some("b".into()),
            inputs: m.inputs.root_analysis("").unwrap(),
            facts: facts("from-b"),
        });
        let c = Candidate {
            parts,
            ..candidate(&disk.borrow(), "one", "c", Some(ga))
        };
        published(s.publish(c, &recheck).unwrap());
        let all = paths(&s.pin(None).unwrap().facts().unwrap());
        assert!(all.contains(&"k::from-a".to_owned()) && all.contains(&"k::from-b".to_owned()));
    }

    #[test]
    fn catalogues_have_their_own_ids() {
        let a = Store::open(&scratch("id-a")).unwrap();
        let b = Store::open(&scratch("id-b")).unwrap();
        assert_ne!(a.id(), b.id());
        // Reopening keeps it.
        assert_eq!(Store::open(a.dir()).unwrap().id(), a.id());
    }

    #[test]
    fn a_file_added_while_cutting_refuses_publication_and_truncation_is_incomplete() {
        let (dir, parts) = crate::tests::two_roots("rediscover");
        let s = Store::open(&dir.join("facts"))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        let found = Discovery {
            parts: parts.clone(),
            truncated: false,
        };
        // Discovery under the lock finds one more file than the cut was given.
        let mut more = parts.clone();
        std::fs::write(
            more[0].root.join("crates/b/src/extra.rs"),
            "pub fn x() {}\n",
        )
        .unwrap();
        more[0].files.push("crates/b/src/extra.rs".into());
        let o = open(&s, &found, &[], &|| Discovery {
            parts: more.clone(),
            truncated: false,
        })
        .unwrap();
        assert!(o.pinned.is_none());
        assert!(o.notes.iter().any(|n| n.contains("stale")), "{:?}", o.notes);
        // Discovery cut short by its file bound: published, but not complete.
        let short = Discovery {
            parts: parts.clone(),
            truncated: true,
        };
        let o = open(&s, &short, &[], &|| short.clone()).unwrap();
        let p = o.pinned.unwrap();
        assert!(p.manifest.coverage.truncated && !p.manifest.coverage.complete);
        drop(p);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_syntax_refresh_after_a_layer_never_writes_deep_facts_as_syntax() {
        let (dir, parts) = crate::tests::two_roots("tiers");
        let s = Store::open(&dir.join("facts"))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        let found = Discovery {
            parts: parts.clone(),
            truncated: false,
        };
        let o = open(&s, &found, &[], &|| found.clone()).unwrap();
        let g = o.pinned.unwrap().generation();
        let recheck = || read_inputs(&active_pack_identity(), &parts, &[], &s.limits).0;
        let deep = Facts {
            entities: vec![crate::Entity {
                file: "crates/b/src/lib.rs".into(),
                path: "b::deep_only".into(),
                ..facts("deep_only").entities[0].clone()
            }],
            ..Facts::default()
        };
        published(
            s.publish_layer(g, "", "semantic", "b", deep, &recheck)
                .unwrap(),
        );
        // A source edit re-cuts the home root's syntax incrementally.
        std::fs::write(
            parts[0].root.join("crates/b/src/lib.rs"),
            "pub fn write(x: u8) -> u8 { x + 2 }\npub fn more() {}\n",
        )
        .unwrap();
        let o = open(&s, &found, &[], &|| found.clone()).unwrap();
        let p = o.pinned.unwrap();
        let syntax = p.tier_facts("", SYNTAX).unwrap().unwrap();
        assert!(syntax.entity("b::more").is_some());
        assert!(
            syntax.entity("b::deep_only").is_none(),
            "a deep fact written as syntax"
        );
        // The layer was computed on the old bytes: it is gone with the re-cut.
        assert!(p.manifest.segments.iter().all(|s| s.tier == SYNTAX));
        drop(p);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_corrupted_segment_is_an_error_never_other_facts() {
        let s = Store::open(&scratch("corrupt"))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        let disk = RefCell::new(inputs("1", "c"));
        published(
            s.publish(
                candidate(&disk.borrow(), "corrupted-only-here", "c", None),
                &|| disk.borrow().clone(),
            )
            .unwrap(),
        );
        let p = s.pin(None).unwrap();
        let seg = s.dir().join("segments").join(&p.manifest.segments[0].file);
        let mut b = std::fs::read(&seg).unwrap();
        let last = b.len() - 2;
        b[last] ^= 1;
        std::fs::write(&seg, b).unwrap();
        assert!(p.facts().unwrap_err().contains("digest"));
    }

    /// The child side of the crash matrix: publish into the store the parent prepared, with
    /// `PW_FACTS_CRASH` naming where to abort.
    #[test]
    #[ignore = "run as a child process by the crash matrix"]
    fn crash_child() {
        let Some(dir) = std::env::var_os("PW_FACTS_CHILD_DIR") else {
            return;
        };
        let s = Store::open(Path::new(&dir))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        let what = std::env::var("PW_FACTS_CRASH").unwrap_or_default();
        if what == "resolution-written" {
            let _ = s.record_resolution(1, "workspace.acf", &serde_json::json!({ "n": 1 }));
        } else {
            // New claims too, so a claims file is written (the same bytes would be kept).
            let i = inputs("2", "c2");
            let _ = s.publish(candidate(&i, "two", "c2", Some(1)), &|| i.clone());
        }
    }

    fn walk(d: &Path) -> Vec<String> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() {
                out.extend(walk(&e.path()));
            } else {
                out.push(e.path().display().to_string());
            }
        }
        out
    }

    #[test]
    fn a_publisher_killed_anywhere_leaves_a_complete_generation() {
        let exe = std::env::current_exe().unwrap();
        for point in [
            "segment-written",
            "claims-written",
            "segments-renamed",
            "manifest-written",
            "manifest-renamed",
            "resolution-written",
        ] {
            let dir = scratch(&format!("crash-{point}"));
            let s = Store::open(&dir)
                .unwrap()
                .with_codec(crate::blocks::test_codec());
            let one = inputs("1", "c");
            published(
                s.publish(candidate(&one, "one", "c", None), &|| one.clone())
                    .unwrap(),
            );
            let before = paths(&s.pin(None).unwrap().facts().unwrap());
            let status = std::process::Command::new(&exe)
                .args([
                    "--exact",
                    "generations::tests::crash_child",
                    "--ignored",
                    "--nocapture",
                ])
                .env("PW_FACTS_CHILD_DIR", &dir)
                .env("PW_FACTS_CRASH", point)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(!status.success(), "{point}: the child should have aborted");
            // A complete generation reads: the previous one, or the new one once its manifest
            // was in place.
            let p = s.pin(None).unwrap();
            let want = if point == "manifest-renamed" {
                vec!["k::other".to_owned(), "k::two".to_owned()]
            } else {
                before
            };
            assert_eq!(paths(&p.facts().unwrap()), want, "{point}");
            drop(p);
            // Recovery removes what the dead publisher left, and publication goes on.
            let c = s.recover().unwrap();
            assert!(c.invalid.is_empty(), "{point}: {c:?}");
            let leftovers: Vec<_> = walk(&dir)
                .into_iter()
                .filter(|f| f.contains(".tmp-"))
                .collect();
            assert!(leftovers.is_empty(), "{point}: {leftovers:?}");
            let three = inputs("3", "c");
            published(
                s.publish(
                    candidate(&three, "three", "c", s.current().unwrap()),
                    &|| three.clone(),
                )
                .unwrap(),
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn claims_docs_and_scripts_beside_the_code_are_not_analysis_inputs() {
        // ADR 0021: a claim-only edit never re-runs analysis. The Work Space ACF, its change log
        // and a README live among the code; editing them re-cuts nothing.
        let (dir, mut parts) = crate::tests::two_roots("not-inputs");
        for (f, body) in [
            ("architecture/workspace.acf", "{}"),
            ("architecture/workspace.changes.jsonl", ""),
            ("README.md", "# one"),
        ] {
            let p = parts[0].root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
            parts[0].files.push(f.into());
        }
        let s = Store::open(&dir.join("facts"))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        let found = Discovery {
            parts: parts.clone(),
            truncated: false,
        };
        let first = open(&s, &found, &[], &|| found.clone()).unwrap();
        let g = first.pinned.as_ref().unwrap().generation();
        assert!(first.pinned.as_ref().unwrap().manifest.inputs.roots[0]
            .files
            .iter()
            .all(|f| f.path.ends_with(".rs") || f.path.ends_with("Cargo.toml")));
        drop(first);
        std::fs::write(
            parts[0].root.join("architecture/workspace.acf"),
            "{\"edited\": 1}",
        )
        .unwrap();
        std::fs::write(parts[0].root.join("README.md"), "# two").unwrap();
        let again = open(&s, &found, &[], &|| found.clone()).unwrap();
        assert!(again.recut.is_empty(), "{:?}", again.recut);
        assert_eq!(again.pinned.as_ref().unwrap().generation(), g);
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reopening_reuses_and_a_same_length_same_time_edit_is_seen() {
        let (dir, parts) = crate::tests::two_roots("generations");
        let s = Store::open(&dir.join("facts"))
            .unwrap()
            .with_codec(crate::blocks::test_codec());
        let found = Discovery {
            parts: parts.clone(),
            truncated: false,
        };
        let again_found = || found.clone();
        let first = open(&s, &found, &[], &again_found).unwrap();
        assert_eq!(first.recut.len(), 2);
        let g = first.pinned.as_ref().unwrap().generation();
        assert_eq!(
            paths(&first.facts),
            paths(&crate::workspace_facts(&parts).unwrap())
        );
        drop(first);
        // Unchanged: no root is re-cut, the same generation answers.
        let again = open(&s, &found, &[], &again_found).unwrap();
        assert!(again.recut.is_empty(), "{:?}", again.recut);
        assert_eq!(again.pinned.as_ref().unwrap().generation(), g);
        drop(again);
        // An edit that keeps the file's length and modified time (F1's cache missed this).
        let f = parts[1].root.join("crates/a/src/lib.rs");
        let old = std::fs::read(&f).unwrap();
        let when = std::fs::metadata(&f).unwrap().modified().unwrap();
        let new = b"pub fn ran() { b::write(1); }\n";
        assert_eq!(old.len(), new.len());
        std::fs::write(&f, new).unwrap();
        File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(when)
            .unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().modified().unwrap(), when);
        let after = open(&s, &found, &[], &again_found).unwrap();
        assert_eq!(after.recut, [("other:".to_owned(), 1)]);
        assert_eq!(after.reused, [String::new()]);
        assert!(after.facts.entity("a::ran").is_some());
        assert!(after.facts.entity("a::run").is_none());
        assert_eq!(
            paths(&after.facts),
            paths(&crate::workspace_facts(&parts).unwrap())
        );
        drop(after);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

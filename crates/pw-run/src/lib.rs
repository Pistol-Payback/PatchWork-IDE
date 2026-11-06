//! Runs (ADR 0008): evidence about Systems from real executions. A run takes a selection of
//! Systems and suites, executes them against the primary root, maps every result back to a
//! System (and Stitch, where one applies) through code membership, computes per-System
//! statistics, rolls them up the System tree (a Bend kernel, checked by a Rust mirror) and
//! stores everything under `.patchwork/runs/<id>/run.json`.
//!
//! Suites:
//! - [`tests`] — each System's crates' tests, repeated; failures and flaky tests (reliability).
//! - [`fuzz`] — structured fuzz targets (`pw-fuzz-targets`), one process per target.
//! - [`zap`] — ZAP's Automation Framework against `patchwork serve` (OpenAPI import, passive
//!   and active scan).
//! - [`faults`] — fault injection at `patchwork serve`'s outbound Stitches (reliability).

pub mod capture;
pub mod faults;
pub mod fuzz;
pub mod island;
pub mod proofs;
pub mod session;
pub mod stats;
pub mod tests;
pub mod tree;
pub mod zap;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use pw_core::registry::Registry;
use pw_isolate::code::Membership;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Suite {
    Tests,
    Fuzz,
    Zap,
    Faults,
    Proofs,
}

impl Suite {
    pub const ALL: [Suite; 5] = [
        Suite::Tests,
        Suite::Fuzz,
        Suite::Zap,
        Suite::Faults,
        Suite::Proofs,
    ];
    pub fn parse(s: &str) -> Option<Suite> {
        match s {
            "tests" => Some(Suite::Tests),
            "fuzz" => Some(Suite::Fuzz),
            "zap" => Some(Suite::Zap),
            "faults" => Some(Suite::Faults),
            "proofs" => Some(Suite::Proofs),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Suite::Tests => "tests",
            Suite::Fuzz => "fuzz",
            Suite::Zap => "zap",
            Suite::Faults => "faults",
            Suite::Proofs => "proofs",
        }
    }
}

/// One problem found by a run, on the System (and Stitch) it belongs to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub suite: Suite,
    pub system: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stitch: Option<String>,
    pub severity: Severity,
    pub title: String,
    pub detail: String,
    /// Root-relative file and 1-based line, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SuiteResult {
    pub suite: Suite,
    /// `ran`, `skipped` (with `note`), or `failed` (the suite itself could not run).
    pub status: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub seconds: f64,
}

#[derive(Debug, Clone)]
pub struct Options {
    /// Primary root holding the code (and `Cargo.toml`).
    pub root: PathBuf,
    pub acf_path: PathBuf,
    pub plugin_dirs: Vec<PathBuf>,
    /// Systems to run (with their sub-Systems); empty = every System with code.
    pub systems: Vec<String>,
    pub suites: Vec<Suite>,
    /// Test repetitions (reliability).
    pub repeat: usize,
    pub fuzz_seconds: f64,
    pub zap_minutes: u32,
    /// `zap.bat` / `zap.sh`; `None` = `PW_ZAP` or the default install location.
    pub zap: Option<PathBuf>,
    /// Cargo target directory for run builds (kept apart from development builds).
    pub target_dir: PathBuf,
    /// Where runs are stored.
    pub runs_dir: PathBuf,
}

/// A path without the Windows verbatim prefix (`\\?\`), which external tools such as Java
/// reject.
pub fn plain(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\UNC\") {
        Some(rest) => PathBuf::from(format!(r"\\{rest}")),
        None => PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s)),
    }
}

impl Options {
    pub fn new(root: &Path, acf_path: &Path, plugin_dirs: Vec<PathBuf>) -> Options {
        let root = plain(root);
        Options {
            acf_path: plain(acf_path),
            plugin_dirs: plugin_dirs.iter().map(|d| plain(d)).collect(),
            systems: vec![],
            suites: Suite::ALL.to_vec(),
            repeat: 5,
            fuzz_seconds: 10.0,
            zap_minutes: 3,
            zap: None,
            target_dir: root.join("target/patchwork-run"),
            runs_dir: root.join(".patchwork/runs"),
            root,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    /// The git commit the run ran against, `+dirty` when the working tree had changes
    /// (`evidence.revision-stamped`); `unknown` outside git.
    #[serde(default)]
    pub revision: String,
    /// Digest of the run's effective inputs: every tracked and untracked (not ignored) file's
    /// path and bytes in the primary root. Different working trees never share it, unlike
    /// `revision`'s `+dirty` label. FNV-1a 128: an identity, not a security hash.
    #[serde(default)]
    pub snapshot: String,
    /// `rustc -V` and `cargo -V` the run used (evidence names its tools).
    #[serde(default)]
    pub toolchain: Vec<String>,
    pub acf: String,
    pub systems: Vec<String>,
    pub suites: Vec<SuiteResult>,
    pub findings: Vec<Finding>,
    /// Per System, its own evidence.
    pub stats: Vec<stats::SystemStats>,
    /// Per System, its subtree's totals (what the graph shows at each level).
    pub rollup: Vec<stats::Rollup>,
    /// `bend` when the Bend kernel produced the roll-up and the Rust mirror agreed.
    pub rollup_engine: String,
    /// The session this run executed (ADR 0010), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// Per island of the session: boundary policies and what each crate's isolated build did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub islands: Vec<session::IslandEvidence>,
    /// Lean proofs graded for the run's Systems and Stitches.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proofs: Vec<proofs::ProofResult>,
    /// Per System, a digest of its own files (paths and bytes) when the run was made: once they
    /// differ, the System's evidence from this run is stale (`evidence.stale-visible`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub digests: BTreeMap<String, String>,
    pub seconds: f64,
}

/// FNV-1a 128 of each owner's files (sorted paths and their bytes), as hex. `files`: owner →
/// root-relative paths, as code membership maps them.
pub fn system_digests(
    root: &Path,
    files: &BTreeMap<String, Vec<String>>,
) -> BTreeMap<String, String> {
    const OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
    files
        .iter()
        .map(|(owner, fs)| {
            let mut sorted: Vec<&String> = fs.iter().collect();
            sorted.sort();
            let mut h = OFFSET;
            for f in sorted {
                h = fnv128(h, f.as_bytes());
                h = fnv128(h, &[0]);
                h = fnv128(h, &std::fs::read(root.join(f)).unwrap_or_default());
                h = fnv128(h, &[0xff]);
            }
            (owner.clone(), format!("{h:032x}"))
        })
        .collect()
}

/// Systems whose own files differ now from when `run` was made (including Systems that gained
/// or lost all their files). Empty for runs made before digests were recorded: their staleness
/// is unknown, never assumed.
pub fn stale(run: &Run, root: &Path, files: &BTreeMap<String, Vec<String>>) -> BTreeSet<String> {
    if run.digests.is_empty() {
        return BTreeSet::new();
    }
    let now = system_digests(root, files);
    now.keys()
        .chain(run.digests.keys())
        .filter(|s| now.get(*s) != run.digests.get(*s))
        .cloned()
        .collect()
}

impl Run {
    /// Findings on `id` or any block it contains.
    pub fn findings_under<'a>(
        &'a self,
        ids: &'a BTreeSet<String>,
    ) -> impl Iterator<Item = &'a Finding> {
        self.findings.iter().filter(|f| ids.contains(&f.system))
    }
    pub fn rollup_of(&self, id: &str) -> Option<&stats::Rollup> {
        self.rollup.iter().find(|r| r.system == id)
    }
}

/// What every suite needs: the ACF, registry, code membership and the System tree.
pub struct Context {
    pub acf: pw_core::document::Document,
    pub registry: Registry,
    pub membership: Membership,
    /// System → the sub-Systems it owns (`acf::ownerships`).
    pub children: BTreeMap<String, Vec<String>>,
    pub roots: Vec<String>,
    /// Selected Systems and everything they contain.
    pub selected: BTreeSet<String>,
    /// Root-relative file → owning System.
    pub owner: BTreeMap<String, String>,
    /// Functions from the language pack: (file, first line, last line, owning System), so a
    /// location inside an item carved out of its file lands on the item's System.
    pub entities: Vec<(String, u32, u32, String)>,
}

impl Context {
    pub fn load(opts: &Options, ws: &pw_store::workspace::Workspace) -> Result<Context, String> {
        let bytes = std::fs::read(&opts.acf_path)
            .map_err(|e| format!("{}: {e}", opts.acf_path.display()))?;
        let registry = pw_plugins::load(&opts.plugin_dirs).registry;
        let acf = pw_core::encoding::read_document(&bytes, &registry)
            .map_err(|e| format!("{}: {e}", opts.acf_path.display()))?;
        // The code the ACF describes: its home root and every root its claims name; every
        // primary root for the Work Space ACF (ADR 0018 amendment 2).
        let (files, truncated, parts) = pw_store::search::code_files_for(
            ws,
            &opts.acf_path,
            &pw_store::search::claimed_roots(&acf, &registry),
            pw_store::search::MAX_FILES_PER_ROOT,
        );
        let files: Vec<_> = files
            .into_iter()
            .map(|f| pw_isolate::code::SourceFile {
                rel: f.rel,
                abs: f.abs,
            })
            .collect();
        let roots: Vec<pw_index::RootFiles> = parts
            .iter()
            .enumerate()
            .map(|(i, p)| pw_index::RootFiles {
                prefix: p.prefix.clone(),
                // The home root is the one the Run was asked to build.
                root: if i == 0 {
                    opts.root.clone()
                } else {
                    plain(&p.path)
                },
                files: p.rels.clone(),
            })
            .collect();
        let facts = pw_index::workspace_facts(&roots).ok();
        // The Run's ACF's own binding history (H3), keyed by the ACF, not the Run's root.
        let identity = ws.acf_identity(&opts.acf_path);
        let pack = facts.as_ref().map(|f| f.pack.clone()).unwrap_or_default();
        let claims = pw_store::search::claims_digest(&acf);
        let history = pw_store::siblings::binding_history(&opts.root, &identity);
        let previous = pw_index::load_bindings(&history, &identity, &pack, &claims);
        for n in &previous.notes {
            eprintln!("[run] bindings: {n}");
        }
        let membership = pw_isolate::code::membership(
            &acf,
            &registry,
            &files,
            truncated,
            facts.as_ref(),
            &previous.bindings,
        );
        // A Run remembers bindings as `check` does, so a rename it sees first is reported lost
        // with candidates next time, not as missing with none. Only with the pack's facts.
        if facts.is_some() {
            let lost: Vec<String> = membership.lost.iter().map(|l| l.key.clone()).collect();
            if let Err(e) = pw_index::save_bindings(
                &history,
                &identity,
                &pack,
                &claims,
                previous.generation,
                &membership.bindings,
                &lost,
            ) {
                eprintln!("[run] bindings not saved: {e}");
            }
        }
        let entities: Vec<(String, u32, u32, String)> = facts
            .iter()
            .flat_map(|f| &f.entities)
            .filter(|e| e.is(pw_index::class::CALLABLE))
            .filter_map(|e| {
                let owner = membership.entity_owner.get(&e.path)?;
                Some((
                    e.file.clone(),
                    e.span.start_line,
                    e.span.end_line,
                    owner.clone(),
                ))
            })
            .collect();
        let systems: BTreeSet<&str> = membership.mappable.iter().map(String::as_str).collect();
        // The System tree is ownership (`acf::ownerships`), not placement: a System placed
        // in a Group is still its owner's sub-System.
        let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut has_parent = BTreeSet::new();
        for (owned, owner) in pw_core::acf::ownerships(&registry, &acf) {
            if systems.contains(owned) && systems.contains(owner) && has_parent.insert(owned) {
                children
                    .entry(owner.to_owned())
                    .or_default()
                    .push(owned.to_owned());
            }
        }
        let has_parent: BTreeSet<String> = has_parent.into_iter().map(str::to_owned).collect();
        let roots = acf
            .blocks()
            .filter(|b| systems.contains(b.id) && !has_parent.contains(b.id))
            .map(|b| b.id.to_owned())
            .collect();
        let mut selected = BTreeSet::new();
        let picks: Vec<&str> = if opts.systems.is_empty() {
            systems.iter().copied().collect()
        } else {
            opts.systems.iter().map(String::as_str).collect()
        };
        for s in picks {
            selected.extend(
                pw_isolate::island(&acf, &registry, &[s])
                    .into_iter()
                    .filter(|b| systems.contains(b.as_str())),
            );
        }
        let owner = membership
            .files
            .iter()
            .flat_map(|(sys, files)| files.iter().map(move |f| (f.clone(), sys.clone())))
            .collect();
        Ok(Context {
            entities,
            acf,
            registry,
            membership,
            children,
            roots,
            selected,
            owner,
        })
    }

    /// The System owning a file path as a panic or tool reports it (absolute or relative,
    /// either slash).
    pub fn system_of_file(&self, file: &str, root: &Path) -> Option<(String, String)> {
        self.system_of_location(file, None, root)
    }

    /// The System owning `file` at `line`: the innermost function containing the line (from
    /// the language pack, so carved-out items count), else the file's owner.
    pub fn system_of_location(
        &self,
        file: &str,
        line: Option<u32>,
        root: &Path,
    ) -> Option<(String, String)> {
        let norm = file.replace('\\', "/");
        let norm = norm.trim_start_matches("//?/");
        let root_s = root.to_string_lossy().replace('\\', "/");
        let root_s = root_s.trim_start_matches("//?/");
        let rel = norm
            .strip_prefix(root_s)
            .map(|r| r.trim_start_matches('/'))
            .unwrap_or(norm)
            .trim_start_matches("./")
            .to_owned();
        let item = line.and_then(|l| {
            self.entities
                .iter()
                .filter(|(f, a, b, _)| *f == rel && *a <= l && l <= *b)
                .min_by_key(|(_, a, b, _)| b - a)
                .map(|(_, _, _, o)| o.clone())
        });
        item.or_else(|| self.owner.get(&rel).cloned())
            .map(|s| (s, rel))
    }

    /// Where a Stitch's symbol is defined, when code membership resolved it.
    pub fn stitch_location(&self, stitch: &str) -> Option<(String, u32)> {
        self.membership
            .symbols
            .iter()
            .find(|s| s.block == stitch)
            .and_then(|s| match &s.status {
                pw_isolate::code::SymbolStatus::Resolved { file, line } => {
                    Some((file.clone(), *line as u32))
                }
                _ => None,
            })
    }

    /// Crates owned by selected Systems.
    pub fn crates(&self) -> Vec<&pw_isolate::code::Crate> {
        self.membership
            .crates
            .iter()
            .filter(|c| self.selected.contains(&c.owner))
            .collect()
    }
}

/// Run the cargo of the current toolchain in `root` with a separate target directory.
pub(crate) fn cargo(opts: &Options) -> Command {
    let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    c.current_dir(&opts.root)
        .env("CARGO_TARGET_DIR", &opts.target_dir)
        .env_remove("RUSTFLAGS");
    c
}

/// `YYYYMMDD-HHMMSS` (UTC) from the system clock.
pub fn run_id() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// `git rev-parse HEAD`, plus `+dirty` when tracked files changed.
pub fn revision(root: &Path) -> String {
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
    };
    match git(&["rev-parse", "HEAD"]) {
        Some(head) => {
            let dirty = git(&["status", "--porcelain", "--untracked-files=no"])
                .is_some_and(|s| !s.is_empty());
            if dirty {
                format!("{head}+dirty")
            } else {
                head
            }
        }
        None => "unknown".into(),
    }
}

/// FNV-1a 128 over `bytes`, continuing from `h`.
fn fnv128(mut h: u128, bytes: &[u8]) -> u128 {
    for b in bytes {
        h ^= u128::from(*b);
        h = h.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
    }
    h
}

/// Digest of the effective inputs in `root`: git's tracked and untracked-but-not-ignored files
/// when `root` is a git work tree, else every file the Work Space lists. Each file contributes
/// its path and bytes, in path order.
pub fn snapshot(root: &Path, ws: &pw_store::workspace::Workspace) -> Result<String, String> {
    let listed = Command::new("git")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(root)
        .output()
        .ok()
        .filter(|o| o.status.success());
    let mut files: Vec<String> = match listed {
        Some(o) => String::from_utf8_lossy(&o.stdout)
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        None => {
            let (files, truncated) =
                pw_store::search::code_files(ws, pw_store::search::MAX_FILES_PER_ROOT);
            if truncated {
                return Err("too many files to digest".into());
            }
            files.into_iter().map(|f| f.rel).collect()
        }
    };
    files.sort();
    files.dedup();
    let mut h: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    for f in &files {
        h = fnv128(h, f.as_bytes());
        h = fnv128(h, &[0]);
        // A listed file that is gone (deleted, not yet staged) contributes its absence.
        let bytes = std::fs::read(root.join(f)).unwrap_or_default();
        h = fnv128(h, &(bytes.len() as u64).to_le_bytes());
        h = fnv128(h, &bytes);
    }
    Ok(format!("{h:032x}"))
}

/// Progress lines for a UI or log.
pub type Progress<'a> = &'a mut dyn FnMut(&str);

/// Each run's progress lines, written as they happen next to its `run.json` (which marks the
/// end), so another process — the desktop following a run started from the CLI — can show it.
pub const PROGRESS_LOG: &str = "progress.log";
/// A progress log untouched this long belongs to a run that stopped without finishing.
const STALE_PROGRESS: std::time::Duration = std::time::Duration::from_secs(600);
/// Bytes and lines of a progress log `in_progress` reads (its tail).
const PROGRESS_TAIL_BYTES: u64 = 64 * 1024;
const PROGRESS_TAIL_LINES: usize = 200;

/// The run still in progress, if any: the newest run folder with a progress log, no
/// `run.json`, and a log written within the last ten minutes. Its id and the last lines of its
/// log (at most 200, read from the last 64 KiB).
pub fn in_progress(runs_dir: &Path) -> Option<(String, Vec<String>)> {
    use std::io::{Read, Seek, SeekFrom};
    let id = std::fs::read_dir(runs_dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().join(PROGRESS_LOG).is_file() && !e.path().join("run.json").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .max()?;
    let path = runs_dir.join(&id).join(PROGRESS_LOG);
    let mut f = std::fs::File::open(&path).ok()?;
    let meta = f.metadata().ok()?;
    if meta.modified().ok()?.elapsed().unwrap_or_default() > STALE_PROGRESS {
        return None;
    }
    let start = meta.len().saturating_sub(PROGRESS_TAIL_BYTES);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut text = String::new();
    f.take(PROGRESS_TAIL_BYTES).read_to_string(&mut text).ok()?;
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    // A first line cut by the tail is dropped; only the last lines are kept.
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    let keep = lines.len().saturating_sub(PROGRESS_TAIL_LINES);
    Some((id, lines.split_off(keep)))
}

/// Execute a run and store it. Suites that cannot run (e.g. ZAP not installed) are recorded
/// as `skipped` with the reason; nothing is silently left out.
pub fn run(
    opts: &Options,
    ws: &pw_store::workspace::Workspace,
    progress: Progress,
) -> Result<Run, String> {
    run_inner(opts, ws, None, progress)
}

/// Run a session (ADR 0010): its selection, mode, policies and suites, each suite inside the
/// session's islands. Suites default to `tests` and `proofs` when the session names none.
pub fn run_session(
    opts: &Options,
    ws: &pw_store::workspace::Workspace,
    id: &str,
    progress: Progress,
) -> Result<Run, String> {
    let bytes =
        std::fs::read(&opts.acf_path).map_err(|e| format!("{}: {e}", opts.acf_path.display()))?;
    let registry = pw_plugins::load(&opts.plugin_dirs).registry;
    let acf = pw_core::encoding::read_document(&bytes, &registry)
        .map_err(|e| format!("{}: {e}", opts.acf_path.display()))?;
    let s = pw_isolate::session::session(&acf, id).ok_or_else(|| format!("no session `{id}`"))?;
    let mut o = opts.clone();
    o.systems = s.selects.clone();
    o.suites = if s.suites.is_empty() {
        vec![Suite::Tests, Suite::Proofs]
    } else {
        s.suites
            .iter()
            .map(|x| Suite::parse(x).ok_or_else(|| format!("unknown suite `{x}`")))
            .collect::<Result<_, _>>()?
    };
    run_inner(&o, ws, Some(&s), progress)
}

fn run_inner(
    opts: &Options,
    ws: &pw_store::workspace::Workspace,
    session: Option<&pw_isolate::session::Session>,
    progress: Progress,
) -> Result<Run, String> {
    let started = Instant::now();
    let id = run_id();
    let dir = opts.runs_dir.join(&id);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Every progress line also goes to the run's progress log (`in_progress` reads it).
    let mut log = std::fs::File::create(dir.join(PROGRESS_LOG)).ok();
    let outer = progress;
    let mut tee = |line: &str| {
        if let Some(f) = log.as_mut() {
            use std::io::Write;
            let _ = writeln!(f, "{line}");
        }
        outer(line);
    };
    let progress: Progress = &mut tee;
    progress(&format!("run {id}: mapping Systems to code"));
    let ctx = Context::load(opts, ws)?;
    let mut findings = Vec::new();
    let mut suites = Vec::new();
    let mut raw = stats::Raw::default();
    let mut islands = Vec::new();
    let mut proof_results = Vec::new();
    let files: Vec<String> = pw_store::search::code_files(ws, pw_store::search::MAX_FILES_PER_ROOT)
        .0
        .into_iter()
        .map(|f| f.rel)
        .collect();
    // What contracts may constrain: the islands' members and Stitches, or the selection.
    let proof_blocks: BTreeSet<String> = match session {
        Some(s) => s
            .plan(&ctx.acf, &ctx.registry)
            .islands
            .iter()
            .flat_map(session::island_blocks)
            .collect(),
        None => pw_isolate::plan(
            &ctx.acf,
            &ctx.registry,
            &ctx.selected.iter().cloned().collect::<Vec<_>>(),
            pw_isolate::Mode::Together,
        )
        .islands
        .iter()
        .flat_map(session::island_blocks)
        .collect(),
    };
    for suite in &opts.suites {
        let t = Instant::now();
        progress(&format!("{}: starting", suite.name()));
        let result = match (suite, session) {
            (Suite::Tests, Some(s)) => {
                session::tests(opts, &ctx, &files, s, &mut raw, &mut islands, progress)
            }
            (Suite::Tests, None) => tests::run(opts, &ctx, &mut raw, progress),
            (Suite::Fuzz, _) => fuzz::run(opts, &ctx, &dir, &mut raw, progress),
            (Suite::Zap, _) => zap::run(opts, &ctx, &dir, &mut raw, progress),
            (Suite::Faults, Some(s)) => {
                let rules = session::fault_rules(s);
                if rules.is_empty() {
                    Ok(Outcome::Skipped(
                        "no Stitch in this session has a fault policy".into(),
                    ))
                } else {
                    faults::run(opts, &ctx, &mut raw, progress, Some(&rules))
                }
            }
            (Suite::Faults, None) => faults::run(opts, &ctx, &mut raw, progress, None),
            (Suite::Proofs, _) => proofs::run(
                opts,
                &ctx,
                &proof_blocks,
                &mut raw,
                &mut proof_results,
                progress,
            ),
        };
        let (status, note) = match result {
            Ok(Outcome::Ran(mut f)) => {
                findings.append(&mut f);
                ("ran", String::new())
            }
            Ok(Outcome::Skipped(why)) => ("skipped", why),
            Err(e) => ("failed", e),
        };
        progress(&format!("{}: {status} {note}", suite.name()));
        suites.push(SuiteResult {
            suite: *suite,
            status: status.into(),
            note,
            seconds: t.elapsed().as_secs_f64(),
        });
    }
    let stats = stats::per_system(&ctx, &raw, &findings);
    let (mut rollup, engine) = stats::rollup(&ctx, &stats, &dir);
    rollup.extend(stats::group_rollups(&ctx.acf, &ctx.registry, &stats));
    let run = Run {
        id,
        revision: revision(&opts.root),
        snapshot: snapshot(&opts.root, ws).unwrap_or_else(|e| format!("unknown ({e})")),
        toolchain: ["rustc", "cargo"]
            .iter()
            .filter_map(|t| {
                let o = Command::new(t).arg("-V").output().ok()?;
                Some(String::from_utf8_lossy(&o.stdout).trim().to_owned())
            })
            .collect(),
        acf: opts.acf_path.to_string_lossy().into_owned(),
        systems: ctx.selected.iter().cloned().collect(),
        suites,
        findings,
        stats,
        rollup,
        rollup_engine: engine,
        session: session.map(|s| s.id.to_owned()),
        islands,
        proofs: proof_results,
        digests: system_digests(&opts.root, &ctx.membership.files),
        seconds: started.elapsed().as_secs_f64(),
    };
    let json = serde_json::to_string_pretty(&run).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("run.json"), json).map_err(|e| format!("{}: {e}", dir.display()))?;
    progress(&format!(
        "run {} stored ({} findings)",
        run.id,
        run.findings.len()
    ));
    Ok(run)
}

pub enum Outcome {
    Ran(Vec<Finding>),
    Skipped(String),
}

/// Stored run ids, newest first.
pub fn list(runs_dir: &Path) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(runs_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("run.json").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    ids.reverse();
    ids
}

pub fn load(runs_dir: &Path, id: &str) -> Result<Run, String> {
    let path = runs_dir.join(id).join("run.json");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn latest(runs_dir: &Path) -> Option<Run> {
    list(runs_dir)
        .first()
        .and_then(|id| load(runs_dir, id).ok())
}

#[cfg(test)]
mod tests_lib {
    use super::*;

    #[test]
    fn a_run_remembers_bindings_as_check_does() {
        let root = std::env::temp_dir().join(format!("pw-run-bindings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let w = |rel: &str, body: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        w("stub.unit", "");
        w("crates/a/stub.unit", "package a\ndep b\n");
        w("crates/a/src/lib.stub", "fn run call:b::write\n");
        w("crates/b/stub.unit", "package b\n");
        w("crates/b/src/lib.stub", "fn write body=x+1\n");
        let acf_at = |rel: &str, body: &str| {
            let reg = pw_plugins::load(&[
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins")
            ])
            .registry;
            let bytes =
                pw_core::encoding::import_json(body.as_bytes(), &reg, &Default::default()).unwrap();
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        acf_at(
            "architecture.acf",
            &serde_json::json!({ "schemaVersion": 1, "roots": ["sys.root"], "blocks": [
                { "id": "sys.root", "type": "fx.system", "name": "Root", "fields": { "kind": "abstract", "paths": ["stub.unit"] }, "links": { "subsystems": ["sys.a", "sys.b"], "stitches": ["stitch.a.b"] } },
                { "id": "sys.a", "type": "fx.system", "name": "A", "fields": { "kind": "crate", "paths": ["crates/a/**"] }, "links": { "owner": ["sys.root"] } },
                { "id": "sys.b", "type": "fx.system", "name": "B", "fields": { "kind": "crate", "paths": ["crates/b/**"] }, "links": { "owner": ["sys.root"], "endpoints": ["ep.b.write"] } },
                { "id": "ep.b.write", "type": "fx.endpoint", "name": "Write", "fields": { "symbol": "b::write" } },
                { "id": "stitch.a.b", "type": "fx.stitch", "name": "A ↔ B", "links": { "systems": ["sys.a", "sys.b"], "endpoints": ["ep.b.write"] } }
            ] })
            .to_string(),
        );
        let root = root.canonicalize().unwrap();
        let opts = Options {
            root: root.clone(),
            acf_path: root.join("architecture.acf"),
            plugin_dirs: vec![
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins")
            ],
            systems: vec![],
            suites: vec![],
            repeat: 1,
            fuzz_seconds: 0.0,
            zap_minutes: 0,
            zap: None,
            target_dir: root.join("target"),
            runs_dir: root.join(".patchwork/runs"),
        };
        let ws = pw_store::workspace::Workspace::discover(&root);
        let identity = ws.acf_identity(&opts.acf_path);
        let history = pw_store::siblings::binding_history(&root, &identity);
        assert!(!history.exists());
        pw_index::pack::in_process(pw_pack_stub::handle);
        Context::load(&opts, &ws).unwrap();
        let saved = pw_index::load_bindings(&history, &identity, "", "").bindings;
        assert!(
            saved.contains_key("symbol:ep.b.write"),
            "the Endpoint's binding is remembered: {saved:#?}"
        );
    }

    #[test]
    fn system_digests_follow_their_files_and_old_runs_are_never_assumed_stale() {
        let root = std::env::temp_dir().join(format!("pw-run-digests-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("a/x.rs"), "fn x() {}").unwrap();
        std::fs::write(root.join("b.rs"), "fn b() {}").unwrap();
        let files: BTreeMap<String, Vec<String>> = [
            ("sys.a".to_owned(), vec!["a/x.rs".to_owned()]),
            ("sys.b".to_owned(), vec!["b.rs".to_owned()]),
        ]
        .into();
        let mut run: Run = serde_json::from_value(serde_json::json!({
            "id": "r", "acf": "x.acf", "systems": [], "suites": [], "findings": [], "stats": [],
            "rollup": [], "rollupEngine": "rust", "seconds": 0.0
        }))
        .unwrap();
        assert!(
            stale(&run, &root, &files).is_empty(),
            "no digests: unknown, not stale"
        );
        run.digests = system_digests(&root, &files);
        assert!(stale(&run, &root, &files).is_empty());
        std::fs::write(root.join("a/x.rs"), "fn x() { 1; }").unwrap();
        assert_eq!(
            stale(&run, &root, &files).into_iter().collect::<Vec<_>>(),
            ["sys.a"]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn snapshots_differ_when_any_effective_input_differs() {
        let dir = std::env::temp_dir().join(format!("pw-run-snapshot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.rs"), "fn a() {}").unwrap();
        let ws = pw_store::workspace::Workspace::implicit(&dir);
        let s1 = snapshot(&dir, &ws).unwrap();
        assert_eq!(
            s1,
            snapshot(&dir, &ws).unwrap(),
            "stable for the same inputs"
        );
        std::fs::write(dir.join("src/a.rs"), "fn a() { 1; }").unwrap();
        let s2 = snapshot(&dir, &ws).unwrap();
        std::fs::write(dir.join("src/new.rs"), "").unwrap();
        let s3 = snapshot(&dir, &ws).unwrap();
        assert!(
            s1 != s2 && s2 != s3,
            "an edit and an untracked file both change it"
        );
        assert_eq!(s1.len(), 32);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_paths_drop_the_verbatim_prefix() {
        assert_eq!(
            plain(Path::new(r"\\?\J:\PatchWork")),
            PathBuf::from(r"J:\PatchWork")
        );
        assert_eq!(
            plain(Path::new(r"\\?\UNC\host\share")),
            PathBuf::from(r"\\host\share")
        );
        assert_eq!(plain(Path::new("a/b")), PathBuf::from("a/b"));
    }

    #[test]
    fn a_run_without_run_json_is_in_progress_with_its_last_lines() {
        let dir = std::env::temp_dir().join(format!("pw-run-progress-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("20261101-000001")).unwrap();
        std::fs::write(dir.join("20261101-000001/run.json"), "{}").unwrap();
        assert_eq!(in_progress(&dir), None, "finished runs are not in progress");
        let live = dir.join("20261101-000002");
        std::fs::create_dir_all(&live).unwrap();
        let log: String = (0..250)
            .map(|i| {
                format!(
                    "line {i}
"
                )
            })
            .collect();
        std::fs::write(live.join(PROGRESS_LOG), log).unwrap();
        let (id, lines) = in_progress(&dir).unwrap();
        assert_eq!(id, "20261101-000002");
        assert_eq!(lines.len(), PROGRESS_TAIL_LINES);
        assert_eq!(lines.last().map(String::as_str), Some("line 249"));
        std::fs::write(live.join("run.json"), "{}").unwrap();
        assert_eq!(in_progress(&dir), None, "run.json marks the end");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn run_ids_are_sortable_utc_timestamps() {
        let id = run_id();
        assert_eq!(id.len(), 15);
        assert!(id.starts_with("20") && id.as_bytes()[8] == b'-');
    }

    #[test]
    fn context_maps_files_and_selects_subtrees() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let mut opts = Options::new(
            &root,
            &pw_store::workspace::Workspace::discover(&root).acf.unwrap(),
            pw_store::workspace::plugin_dirs_near(&root),
        );
        opts.systems = vec!["sys.ui".into()];
        let ws = pw_store::workspace::Workspace::discover(&root);
        let ctx = Context::load(&opts, &ws).unwrap();
        assert!(ctx.selected.contains("sys.ui.editor") && !ctx.selected.contains("sys.core"));
        // The project, everything it uses from outside, and the plugins repository: one Work
        // Space ACF (ADR 0018 amendment 2).
        assert_eq!(
            ctx.roots,
            ["sys.patchwork", "sys.external", "sys.plugins-repo"]
        );
        let (sys, rel) = ctx
            .system_of_file(
                &root.join("crates/pw-isolate/src/code.rs").to_string_lossy(),
                &root,
            )
            .unwrap();
        assert_eq!(
            (sys.as_str(), rel.as_str()),
            ("sys.isolate", "crates/pw-isolate/src/code.rs")
        );
        assert_eq!(
            ctx.system_of_file("crates\\pw-core\\src\\acf.rs", &root)
                .unwrap()
                .0,
            "sys.core"
        );
    }
}

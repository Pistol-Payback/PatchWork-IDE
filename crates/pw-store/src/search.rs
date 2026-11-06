//! Bounded search across a Work Space's roots: one query over a project and its reference
//! material. Paths match when every whitespace-separated term appears in the root-relative path;
//! content matches the whole query per line. Smart case: case-insensitive unless the query has
//! an uppercase letter. Binary and large files, VCS folders and build output are skipped; files
//! that hold credentials (`is_secret`) are never read, so their lines never reach a result; every
//! limit that cuts results is reported (`truncated`), never silent.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use schemars::JsonSchema;
use serde::Serialize;

use pw_core::document::PwDocument;
use pw_core::registry::Registry;

use crate::workspace::{Role, Root, Workspace};

pub const DEFAULT_MAX_HITS: usize = 200;
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
pub const MAX_FILES_PER_ROOT: usize = 200_000;
pub const MAX_HITS_PER_FILE: usize = 20;
/// How long one search runs before it stops and says so: a large reference root must not outlast
/// the tool call that asked.
pub const DEFAULT_TIME: std::time::Duration = std::time::Duration::from_secs(20);
const MAX_LINE_CHARS: usize = 240;
const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", ".lake", ".patchwork"];

/// A file that conventionally holds credentials: `.env` and its variants (`.env.local`,
/// `.env copy.local`, `.envrc`), `.npmrc`, `.netrc`, private keys and certificate bundles.
/// Search matches its path but never reads its contents.
pub fn is_secret(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with(".env")
        || matches!(lower.as_str(), ".npmrc" | ".netrc" | ".pgpass")
        || lower.starts_with("id_rsa")
        || lower.starts_with("id_ed25519")
        || [".pem", ".key", ".pfx", ".p12", ".crt"]
            .iter()
            .any(|ext| lower.ends_with(ext))
}

#[derive(Debug, Clone)]
pub struct Query {
    pub text: String,
    pub paths: bool,
    pub content: bool,
    /// Only roots of this role (`None`: all).
    pub role: Option<Role>,
    /// Only these root ids (empty: all).
    pub roots: Vec<String>,
    pub max_hits: usize,
    /// Only files whose root-relative path contains this.
    pub path: Option<String>,
    /// When to stop: what was found by then comes back, `timed_out`.
    pub time: std::time::Duration,
    /// Only files this says to keep, as (root id, root-relative path): skipped unread.
    pub keep: Option<Keep>,
    /// Match lines as grep does, against this, not words: file names aren't matched.
    pub grep: Option<Grep>,
    /// Most hits from one file; more sets `truncated`.
    pub per_file: usize,
}

/// A line matcher as grep has it.
#[derive(Debug, Clone)]
pub enum Grep {
    /// This exact text.
    Literal {
        text: String,
        ignore_case: bool,
    },
    Regex(regex::Regex),
}

impl Grep {
    /// A regular expression, or why it isn't one.
    pub fn pattern(pattern: &str, ignore_case: bool) -> Result<Grep, String> {
        regex::RegexBuilder::new(pattern)
            .case_insensitive(ignore_case)
            .build()
            .map(Grep::Regex)
            .map_err(|e| e.to_string())
    }

    fn matches(&self, line: &str) -> bool {
        match self {
            Grep::Literal {
                text,
                ignore_case: false,
            } => line.contains(text.as_str()),
            Grep::Literal { text, .. } => line.to_lowercase().contains(&text.to_lowercase()),
            Grep::Regex(r) => r.is_match(line),
        }
    }
}

/// A caller's file predicate: this crate doesn't know Systems.
#[derive(Clone)]
pub struct Keep(pub std::sync::Arc<KeepFile>);

/// Whether to keep a file, by root id and root-relative path.
pub type KeepFile = dyn Fn(&str, &str) -> bool + Send + Sync;

impl std::fmt::Debug for Keep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keep")
    }
}

impl Query {
    pub fn new(text: &str) -> Query {
        Query {
            text: text.to_owned(),
            paths: true,
            content: true,
            role: None,
            roots: vec![],
            max_hits: DEFAULT_MAX_HITS,
            time: DEFAULT_TIME,
            keep: None,
            grep: None,
            per_file: MAX_HITS_PER_FILE,
            path: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub root: String,
    /// Root-relative, `/`-separated.
    pub path: String,
    /// 1-based line for content hits; `None` for path hits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Results {
    pub query: String,
    pub hits: Vec<Hit>,
    /// Some limit stopped the search; more matches may exist.
    pub truncated: bool,
    /// That limit was time: roots may not have been read to the end.
    pub timed_out: bool,
    pub files_scanned: usize,
    pub roots_searched: Vec<String>,
    /// Requested roots that do not exist on disk (e.g. references not cloned).
    pub roots_missing: Vec<String>,
}

struct Matcher {
    terms: Vec<String>,
    whole: String,
    fold: bool,
    grep: Option<Grep>,
}

impl Matcher {
    fn new(query: &Query) -> Matcher {
        let q = query.text.as_str();
        let fold = !q.chars().any(char::is_uppercase);
        let norm = |s: &str| if fold { s.to_lowercase() } else { s.to_owned() };
        Matcher {
            terms: q.split_whitespace().map(norm).collect(),
            whole: norm(q.trim()),
            fold,
            grep: query.grep.clone(),
        }
    }
    fn path(&self, rel: &str) -> bool {
        let hay = if self.fold {
            rel.to_lowercase()
        } else {
            rel.to_owned()
        };
        !self.terms.is_empty() && self.terms.iter().all(|t| hay.contains(t.as_str()))
    }
    fn line(&self, line: &str) -> bool {
        if let Some(g) = &self.grep {
            g.matches(line)
        } else if self.fold {
            line.to_lowercase().contains(&self.whole)
        } else {
            line.contains(&self.whole)
        }
    }
}

fn clip(line: &str) -> String {
    let t = line.trim();
    if t.chars().count() <= MAX_LINE_CHARS {
        t.to_owned()
    } else {
        format!("{}…", t.chars().take(MAX_LINE_CHARS).collect::<String>())
    }
}

fn search_root(
    root: &Root,
    m: &Matcher,
    q: &Query,
    budget: &AtomicUsize,
    out: &Mutex<Vec<Hit>>,
    truncated: &Mutex<bool>,
    timed_out: &AtomicBool,
) -> usize {
    let mut files = 0usize;
    let started = std::time::Instant::now();
    let mut stack: Vec<PathBuf> = vec![root.path.clone()];
    let full = |budget: &AtomicUsize| budget.load(Ordering::Relaxed) >= q.max_hits;
    while let Some(dir) = stack.pop() {
        if full(budget) {
            *truncated.lock().unwrap() = true;
            return files;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(ft) = e.file_type() else { continue };
            if root.excludes(&p) {
                continue;
            }
            if ft.is_dir() {
                if !SKIP_DIRS.contains(&name.as_str()) {
                    stack.push(p);
                }
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            files += 1;
            if started.elapsed() > q.time {
                timed_out.store(true, Ordering::Relaxed);
                *truncated.lock().unwrap() = true;
                return files;
            }
            if files > MAX_FILES_PER_ROOT {
                *truncated.lock().unwrap() = true;
                return files;
            }
            let rel = p
                .strip_prefix(&root.path)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            if q.path.as_ref().is_some_and(|f| !rel.contains(f.as_str())) {
                continue;
            }
            if q.keep.as_ref().is_some_and(|k| !(k.0)(&root.id, &rel)) {
                continue;
            }
            let push = |h: Hit| {
                if budget.fetch_add(1, Ordering::Relaxed) < q.max_hits {
                    out.lock().unwrap().push(h);
                } else {
                    *truncated.lock().unwrap() = true;
                }
            };
            if q.paths && m.path(&rel) {
                push(Hit {
                    root: root.id.to_owned(),
                    path: rel.clone(),
                    line: None,
                    text: None,
                });
            }
            if q.content && !is_secret(&name) {
                let cut = content_hits(&p, m, q.per_file, |line, text| {
                    push(Hit {
                        root: root.id.to_owned(),
                        path: rel.clone(),
                        line: Some(line),
                        text: Some(text),
                    })
                });
                if cut {
                    *truncated.lock().unwrap() = true;
                }
            }
        }
    }
    files
}

/// A file's matching lines, up to `most`: whether it stopped there with more to read.
fn content_hits(path: &Path, m: &Matcher, most: usize, mut hit: impl FnMut(usize, String)) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() > MAX_FILE_BYTES {
        return false;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    if bytes[..bytes.len().min(8000)].contains(&0) {
        return false; // binary
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut n = 0;
    for (i, line) in text.lines().enumerate() {
        if m.line(line) {
            hit(i + 1, clip(line));
            n += 1;
            if n >= most {
                return true;
            }
        }
    }
    false
}

/// A file in a Work Space root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileRef {
    pub root: String,
    /// Root-relative, `/`-separated.
    pub rel: String,
    pub abs: PathBuf,
}

/// The code an architecture describes: the files of the first primary root (the Work Space's
/// own repository). Other primary roots — a plugins repository in the Plugins group — have their
/// own architecture and are not mapped onto this one. Bounded like [`list_files`].
pub fn code_files(ws: &Workspace, max: usize) -> (Vec<FileRef>, bool) {
    match ws.primary().next().map(|r| r.id.to_owned()) {
        Some(first) => code_files_in(ws, &first, max),
        None => (Vec::new(), false),
    }
}

/// One primary root's part of the code an ACF describes: its files as the root sees them
/// (root-relative) and the prefix they carry in the mapping (`""` for the ACF's home root,
/// `"<id>:"` for another primary root of a Work Space ACF).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeRoot {
    pub id: String,
    pub path: PathBuf,
    pub prefix: String,
    pub rels: Vec<String>,
}

/// A digest of an ACF's content (its claims among it), as a binding history records what it was
/// observed against (H3).
pub fn claims_digest(acf: &PwDocument) -> String {
    let text = serde_json::to_string(acf).unwrap_or_default();
    format!("{:016x}", crate::files::fingerprint(text.as_bytes()))
}

/// The primary roots `acf`'s code claims name by qualifier (`acf:**`), read by role
/// (the field its types give the `code` role), in first-claimed order.
pub fn claimed_roots(acf: &PwDocument, reg: &Registry) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for b in acf.blocks() {
        for c in reg.role_strings(b, pw_core::registry::FieldRole::Code) {
            if let (Some(q), _) = crate::workspace::split_qualified(&c) {
                if !out.iter().any(|x| x == q) {
                    out.push(q.to_owned());
                }
            }
        }
    }
    out
}

/// The code `acf` describes: its home root ([`Workspace::code_root`]: the root holding it), plus
/// every other primary root its claims name (`claimed`, from [`claimed_roots`]: a claim decides
/// what a graph describes, not where the file lives). The Work Space ACF (ADR 0018 amendment 2)
/// describes every primary root. The home root's files keep their root-relative paths, other
/// roots' files are qualified by root id (`acf:native/src/lib.rs`), as the claims are.
/// Each root is bounded by `max`; `true` when one was cut. The home root comes first.
pub fn code_files_for(
    ws: &Workspace,
    acf: &Path,
    claimed: &[String],
    max: usize,
) -> (Vec<FileRef>, bool, Vec<CodeRoot>) {
    let Some(home) = ws.code_root(acf).map(|r| r.id.to_owned()) else {
        return (Vec::new(), false, Vec::new());
    };
    let mut ids = vec![home.clone()];
    let others: Vec<String> = if ws.is_workspace_acf(acf) {
        ws.primary().map(|r| r.id.to_owned()).collect()
    } else {
        claimed
            .iter()
            .filter(|id| ws.root(id).is_some_and(|r| r.role == Role::Primary))
            .cloned()
            .collect()
    };
    for id in others {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let (mut files, mut parts, mut truncated) = (Vec::new(), Vec::new(), false);
    for id in ids {
        let Some(root) = ws.root(&id) else { continue };
        let (fs, cut) = code_files_in(ws, &id, max);
        truncated |= cut;
        let prefix = if id == home {
            String::new()
        } else {
            format!("{id}{}", crate::workspace::ROOT_SEP)
        };
        parts.push(CodeRoot {
            id: id.clone(),
            path: root.path.clone(),
            prefix: prefix.clone(),
            rels: fs.iter().map(|f| f.rel.clone()).collect(),
        });
        files.extend(fs.into_iter().map(|mut f| {
            f.rel = format!("{prefix}{}", f.rel);
            f
        }));
    }
    (files, truncated, parts)
}

/// The files of one primary root (`root` is its id): the code of the architecture that root owns
/// (`Workspace::code_root`). Bounded like [`list_files`].
pub fn code_files_in(ws: &Workspace, root: &str, max: usize) -> (Vec<FileRef>, bool) {
    let (files, truncated) = list_files(ws, Some(Role::Primary), max);
    (
        files.into_iter().filter(|f| f.root == root).collect(),
        truncated,
    )
}

/// Every file in the roots of `role` (all roots when `None`), in root then path order. Skips the
/// same folders as search plus each root's excludes; stops at `max` files (`true` = truncated).
pub fn list_files(ws: &Workspace, role: Option<Role>, max: usize) -> (Vec<FileRef>, bool) {
    let mut out = Vec::new();
    for root in ws
        .roots
        .iter()
        .filter(|r| r.exists && role.is_none_or(|role| r.role == role))
    {
        let mut stack = vec![root.path.clone()];
        let mut files = Vec::new();
        while let Some(dir) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in rd.flatten() {
                let p = e.path();
                let Ok(ft) = e.file_type() else { continue };
                if root.excludes(&p) {
                    continue;
                }
                let name = e.file_name();
                if ft.is_dir() {
                    if !SKIP_DIRS.contains(&name.to_string_lossy().as_ref()) {
                        stack.push(p);
                    }
                } else if ft.is_file() {
                    let rel = p
                        .strip_prefix(&root.path)
                        .unwrap_or(&p)
                        .to_string_lossy()
                        .replace('\\', "/");
                    files.push(FileRef {
                        root: root.id.to_owned(),
                        rel,
                        abs: p,
                    });
                    if out.len() + files.len() >= max {
                        files.sort_by(|a, b| a.rel.cmp(&b.rel));
                        out.extend(files);
                        return (out, true);
                    }
                }
            }
        }
        files.sort_by(|a, b| a.rel.cmp(&b.rel));
        out.extend(files);
    }
    (out, false)
}

/// Search the Work Space. Roots are searched in parallel; hits come back in root order, then
/// path order, then line order.
pub fn search(ws: &Workspace, q: &Query) -> Results {
    let m = Matcher::new(q);
    let selected: Vec<&Root> = ws
        .roots
        .iter()
        .filter(|r| q.role.is_none_or(|role| r.role == role))
        .filter(|r| q.roots.is_empty() || q.roots.contains(&r.id))
        .collect();
    let (present, missing): (Vec<&Root>, Vec<&Root>) = selected.into_iter().partition(|r| r.exists);
    let budget = AtomicUsize::new(0);
    let out = Mutex::new(Vec::new());
    let truncated = Mutex::new(false);
    let files = AtomicUsize::new(0);
    let timed_out = AtomicBool::new(false);
    if !m.whole.is_empty() || m.grep.is_some() {
        std::thread::scope(|s| {
            for root in &present {
                let (m, budget, out, truncated, files, timed_out) =
                    (&m, &budget, &out, &truncated, &files, &timed_out);
                s.spawn(move || {
                    let n = search_root(root, m, q, budget, out, truncated, timed_out);
                    files.fetch_add(n, Ordering::Relaxed);
                });
            }
        });
    }
    let order: Vec<&str> = present.iter().map(|r| r.id.as_str()).collect();
    let mut hits = out.into_inner().unwrap();
    hits.sort_by(|a, b| {
        let ra = order.iter().position(|r| *r == a.root);
        let rb = order.iter().position(|r| *r == b.root);
        (ra, &a.path, a.line).cmp(&(rb, &b.path, b.line))
    });
    let truncated = truncated.into_inner().unwrap();
    Results {
        query: q.text.clone(),
        hits,
        truncated,
        timed_out: timed_out.into_inner(),
        files_scanned: files.into_inner(),
        roots_searched: order.iter().map(|s| (*s).to_owned()).collect(),
        roots_missing: missing.iter().map(|r| r.id.to_owned()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws() -> Workspace {
        Workspace::discover(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
    }

    #[test]
    fn finds_primary_content_and_path_hits_but_not_excluded_folders() {
        let ws = ws();
        let mut q = Query::new("pub fn is_crossing_side");
        q.role = Some(Role::Primary);
        let r = search(&ws, &q);
        assert!(
            r.hits
                .iter()
                .any(|h| h.path == "crates/pw-core/src/registry.rs" && h.line.is_some()),
            "{:?}",
            r.hits
        );
        assert!(r
            .hits
            .iter()
            .all(|h| h.root == "patchwork" && !h.path.starts_with("references/")));

        let mut q = Query::new("isolation.lean");
        q.content = false;
        q.role = Some(Role::Primary);
        let r = search(&ws, &q);
        assert_eq!(r.hits.len(), 1);
        assert_eq!(r.hits[0].path, "proofs/PatchWorkProofs/Isolation.lean");
    }

    #[test]
    fn grep_matches_lines_exactly_and_by_pattern() {
        let ws = ws();
        let mut q = Query::new("");
        q.role = Some(Role::Primary);
        q.paths = false;
        q.path = Some("crates/pw-core".into()); // not this test's own text
        q.grep = Some(Grep::Literal {
            text: "pub fn is_crossing_side(".into(),
            ignore_case: false,
        });
        let r = search(&ws, &q);
        assert_eq!(r.hits.len(), 1, "{:?}", r.hits);
        assert_eq!(r.hits[0].path, "crates/pw-core/src/registry.rs");

        q.grep = Some(Grep::Regex(
            regex::Regex::new(r"fn is_crossing_\w+\(").unwrap(),
        ));
        assert_eq!(search(&ws, &q).hits.len(), 1);

        q.grep = Some(Grep::Literal {
            text: "fn".into(),
            ignore_case: false,
        });
        q.per_file = 1;
        q.max_hits = 100_000;
        assert!(search(&ws, &q).truncated, "a file's cut is reported");
    }

    #[test]
    fn a_search_out_of_time_stops_and_says_so() {
        let ws = ws();
        let mut q = Query::new("fingerprint");
        q.role = Some(Role::Primary);
        q.time = std::time::Duration::ZERO;
        let r = search(&ws, &q);
        assert!(r.timed_out && r.truncated, "{r:?}");
    }

    #[test]
    fn one_query_reaches_reference_roots_with_their_ids() {
        let ws = ws();
        let Some(scip) = ws.root("scip").filter(|r| r.exists) else {
            return;
        }; // not cloned here
        let mut q = Query::new("message Occurrence");
        q.roots = vec![scip.id.clone()];
        let r = search(&ws, &q);
        assert!(
            r.hits
                .iter()
                .any(|h| h.root == "scip" && h.path == "scip.proto"),
            "{:?}",
            r.hits
        );
    }

    #[test]
    fn list_files_covers_primary_code_but_not_excluded_or_skipped_folders() {
        let ws = ws();
        let (files, truncated) = list_files(&ws, Some(Role::Primary), 100_000);
        assert!(!truncated);
        let rels: Vec<&str> = files.iter().map(|f| f.rel.as_str()).collect();
        assert!(rels.contains(&"crates/pw-store/src/search.rs"));
        assert!(rels
            .iter()
            .all(|r| !r.starts_with("references/") && !r.starts_with("target/")));
        let (few, truncated) = list_files(&ws, Some(Role::Primary), 3);
        assert_eq!(few.len(), 3);
        assert!(truncated);
    }

    #[test]
    fn credential_files_are_never_read() {
        let dir = std::env::temp_dir().join(format!("pw-secret-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".env.local"), "TOKEN=needle-secret\n").unwrap();
        std::fs::write(dir.join("notes.md"), "needle-secret appears here\n").unwrap();
        let ws = Workspace::discover(&dir);
        let r = search(&ws, &Query::new("needle-secret"));
        std::fs::remove_dir_all(&dir).ok();
        let paths: Vec<&str> = r.hits.iter().map(|h| h.path.as_str()).collect();
        assert_eq!(paths, ["notes.md"], "{:?}", r.hits);
        for name in [
            ".env",
            ".env copy.local",
            ".npmrc",
            "server.KEY",
            "ca.pem",
            "id_rsa",
        ] {
            assert!(is_secret(name), "{name}");
        }
        for name in ["environment.rs", "README.md", "keys.rs"] {
            assert!(!is_secret(name), "{name}");
        }
    }

    #[test]
    fn limits_are_reported_and_smart_case_applies() {
        let ws = ws();
        let mut q = Query::new("fn");
        q.role = Some(Role::Primary);
        q.max_hits = 5;
        let r = search(&ws, &q);
        assert_eq!(r.hits.len(), 5);
        assert!(r.truncated);
        assert!(Matcher::new(&Query::new("occurrence")).line("message Occurrence {"));
        assert!(!Matcher::new(&Query::new("OCCURRENCE")).line("message Occurrence {"));
    }
}

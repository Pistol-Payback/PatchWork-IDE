//! An island's tree and history (ADR 0026, `docs/design/island-branches.md`): a new folder with a
//! new history, holding one selection and its closure and nothing else. It's made through the same
//! capture as a run, so sibling paths resolve, and `.patchwork/clone.json` says where every file
//! came from and how it came (ADR 0018 C2).
//!
//! The history is one git repository at the tree's top, whatever the Work Space's repositories
//! are, and it shares no object with them: a file outside the closure isn't in it to read.
//! Landing goes by each entry's mark and origin, never by a path alone. Lean: `Island.lean`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use pw_store::workspace::{Workspace, FILE_NAME, WORKSPACE_ENV};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::capture::{self, sha256_hex, Placed};

/// The record in a tree, relative to its top.
pub const RECORD: &str = ".patchwork/clone.json";

/// How a file came into an island. Landing acts on this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mark {
    /// Inside what the island is for: the selection's own files.
    Own,
    /// Brought along, with the origin path it can only ever land at.
    Carried,
    /// A subset of an origin file, which merges back block by block.
    Cut,
    /// Made for this island, or rewritten for it. It never lands.
    Island,
}

/// One file of a tree. `sha256` and `byteLength` are the bytes it was made from, in the Work
/// Space it was branched from; `treeSha256` and `treeByteLength` are there when the tree's differ.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// Relative to the tree's top.
    pub path: String,
    pub mark: Mark,
    /// The outermost root and path: an island inside an island keeps them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byte_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_byte_length: Option<u64>,
}

/// What a landing does with a file. Lean `Island.landing`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Landing {
    /// Nothing lands.
    Nothing,
    /// It merges to its one origin path.
    Merge { root: String, path: String },
    /// It merges into its origin block by block.
    ByBlock { root: String, path: String },
    /// It stops the landing.
    Refused(String),
}

/// What a landing does with the file at `path`, whose entry is `entry`, by its mark and never by
/// where it sits. `island.landed-by-mark`; the landing itself is a later step.
pub fn landing(entry: Option<&Entry>, changed: bool, path: &str) -> Landing {
    let Some(e) = entry else {
        return Landing::Refused(format!("`{path}` has no entry, so it can't land"));
    };
    let origin = || match (&e.root, &e.origin_path) {
        (Some(root), Some(path)) => Some((root.clone(), path.clone())),
        _ => None,
    };
    match (e.mark, changed, origin()) {
        (Mark::Island, _, _) | (_, false, _) => Landing::Nothing,
        (Mark::Own | Mark::Carried, true, Some((root, path))) => Landing::Merge { root, path },
        (Mark::Cut, true, Some((root, path))) => Landing::ByBlock { root, path },
        (_, true, None) => Landing::Refused(format!("`{path}` has no origin")),
    }
}

/// A file as an island inside another sees it, from the entry `outer` recorded: the outermost
/// origin stays, and an island's file stays one. Lean `Island.descend`.
fn descend(outer: Option<&Entry>, mark: Mark, root: &str, path: &str) -> (Mark, String, String) {
    let Some(o) = outer else {
        return (mark, root.to_owned(), path.to_owned());
    };
    (
        if o.mark == Mark::Island {
            Mark::Island
        } else {
            mark
        },
        o.root.clone().unwrap_or_else(|| root.to_owned()),
        o.origin_path.clone().unwrap_or_else(|| path.to_owned()),
    )
}

/// `.patchwork/clone.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub clone_version: u32,
    pub island: String,
    /// The island this one was branched from, when it's nested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub selection: Vec<String>,
    /// Every root it holds and the commit it came from: the base of a landing.
    pub base: BTreeMap<String, String>,
    pub manifest_digest: Value,
    pub entries: Vec<Entry>,
    /// What came along as a stub, not as itself.
    pub stubs: Vec<String>,
    /// What the pack took out of the tree's manifests.
    pub dropped: Vec<Value>,
    pub unknowns: Vec<Value>,
    pub limits: Vec<capture::Limit>,
    /// What's left out on purpose, by identity.
    pub left_out: Value,
}

/// One planned file: where it is, and how it comes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub root: String,
    pub path: String,
    pub mark: Mark,
}
/// A file changed for the tree: `bytes` replaces the origin's.
pub struct CutFile {
    pub root: String,
    pub path: String,
    pub bytes: Vec<u8>,
}

pub struct Request<'a> {
    pub ws: &'a Workspace,
    pub id: String,
    pub into: PathBuf,
    pub selection: Vec<String>,
    pub files: Vec<Planned>,
    pub cut: Option<CutFile>,
    /// Files rewritten for the tree, which never land.
    pub made: Vec<CutFile>,
    pub stubs: Vec<String>,
    /// The closure's units, as the pack answered them.
    pub units: Value,
    pub unknowns: Vec<Value>,
}

/// Where a Work Space keeps its trees, under its root (ADR 0028).
pub const TREES: &str = ".patchwork/trees";

/// The record of the tree this Work Space is, when it is one.
pub fn outer(ws: &Workspace) -> Option<Record> {
    let folder = ws.file.as_ref()?.parent()?;
    let text = std::fs::read_to_string(folder.join(RECORD)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Refuse a folder a tree can't be made in: inside a root, a package manager would take the
/// root's manifest for its own, and the origin would hold the tree.
fn check_into(ws: &Workspace, into: &Path) -> Result<(), String> {
    let trees = ws.home().map(|home| home.join(TREES));
    if !trees.is_some_and(|trees| into.starts_with(trees)) {
        outside_every_root(ws, into)?;
    }
    let empty = std::fs::read_dir(into).map_or(true, |mut d| d.next().is_none());
    if empty {
        Ok(())
    } else {
        Err(format!("{} already holds something", into.display()))
    }
}

fn outside_every_root(ws: &Workspace, into: &Path) -> Result<(), String> {
    let top = crate::plain(
        &into
            .ancestors()
            .find(|a| a.exists())
            .unwrap_or(into)
            .canonicalize()
            .map_err(|e| format!("{}: {e}", into.display()))?,
    );
    if let Some(r) = ws
        .roots
        .iter()
        .find(|r| top.starts_with(crate::plain(&r.path)))
    {
        return Err(format!(
            "{} is inside the `{}` root: a tree goes outside every root",
            into.display(),
            r.id
        ));
    }
    Ok(())
}

/// A git command in the tree, with the bytes kept as they are and no hook or user configuration.
fn git(top: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(["-c", "core.autocrlf=false", "-c", "core.safecrlf=false"])
        .args([
            "-c",
            "user.name=PatchWork island",
            "-c",
            "user.email=island@patchwork.invalid",
        ])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(top)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "git {}: {}",
            args.first().unwrap_or(&""),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

fn file_bytes(top: &Path, at: &str) -> Result<(String, u64), String> {
    let bytes = std::fs::read(top.join(at)).map_err(|e| format!("{at}: {e}"))?;
    Ok((sha256_hex(&bytes), bytes.len() as u64))
}

fn write_file(top: &Path, at: &str, bytes: &[u8]) -> Result<(), String> {
    let p = top.join(at);
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(&p, bytes).map_err(|e| format!("{}: {e}", p.display()))
}

/// The first change's message: which island, from what.
fn message(req: &Request, base: &BTreeMap<String, String>) -> String {
    let from: Vec<String> = base
        .iter()
        .map(|(root, commit)| format!("{root} {commit}"))
        .collect();
    format!(
        "Island {} from {}\n\n{}\n",
        req.id,
        req.selection.join(", "),
        from.join("\n")
    )
}

/// What's left out on purpose: every other primary root and reference root, by commit.
fn left_out(ws: &Workspace, held: &BTreeSet<&str>, layout: &BTreeMap<String, Placed>) -> Value {
    let by_commit = |path: &Path| capture::state(path).map(|(commit, _)| commit);
    let roots: Vec<Value> = layout
        .iter()
        .filter(|(id, _)| !held.contains(id.as_str()))
        .map(|(id, p)| json!({ "root": id, "commit": by_commit(&p.source) }))
        .collect();
    let references: Vec<Value> = ws
        .roots
        .iter()
        .filter(|r| r.role == pw_store::workspace::Role::Reference && r.exists)
        .map(|r| json!({ "root": r.id, "commit": by_commit(&r.path) }))
        .collect();
    json!({
        "roots": roots,
        "references": references,
        "not": "evidence and runs: they belong to the origin's revisions",
    })
}

/// Make the tree: capture, stand it up with the pack, commit it as its own history, and write its
/// record. A failure takes the folder with it, so a tree that exists is a whole one.
pub fn create(req: &Request) -> Result<Record, String> {
    check_into(req.ws, &req.into)?;
    std::fs::create_dir_all(&req.into).map_err(|e| format!("{}: {e}", req.into.display()))?;
    let made = make(req);
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&req.into);
    }
    made
}

fn make(req: &Request) -> Result<Record, String> {
    let top = crate::plain(&req.into.canonicalize().map_err(|e| e.to_string())?);
    let layout = capture::layout(req.ws)?;
    let mut by_root: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut marks: BTreeMap<(&str, &str), Mark> = BTreeMap::new();
    for f in &req.files {
        by_root
            .entry(f.root.clone())
            .or_default()
            .push(f.path.clone());
        marks.insert((&f.root, &f.path), f.mark);
    }
    for files in by_root.values_mut() {
        files.sort();
    }
    let captured = capture::capture(&layout, &by_root, &top)?;

    // A landing's base has to be in history, so a file with no commit behind it can't start one.
    let mut base = BTreeMap::new();
    for root in by_root.keys() {
        let (commit, dirty) = capture::state(&layout[root].source)
            .ok_or_else(|| format!("`{root}` isn't a git repository, so it has no base"))?;
        let held: Vec<&String> = dirty
            .iter()
            .filter(|d| by_root[root].binary_search(d).is_ok())
            .take(8)
            .collect();
        if !held.is_empty() {
            return Err(format!(
                "`{root}` has changes a commit doesn't hold, in the island's files: commit them first ({})",
                held.iter().map(|d| d.as_str()).collect::<Vec<_>>().join(", ")
            ));
        }
        base.insert(root.clone(), commit);
    }

    let parent = outer(req.ws);
    let outer_entry = |root: &str, rel: &str| {
        let at = format!("{}/{rel}", layout.get(root)?.dir);
        parent.as_ref()?.entries.iter().find(|e| e.path == at)
    };
    let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
    for c in &captured.files {
        let planned = marks.get(&(c.root.as_str(), c.path.as_str()));
        let (mark, root, origin_path) = descend(
            outer_entry(&c.root, &c.path),
            planned.copied().unwrap_or(Mark::Carried),
            &c.root,
            &c.path,
        );
        entries.insert(
            c.at.clone(),
            Entry {
                path: c.at.clone(),
                mark,
                root: Some(root),
                origin_path: Some(origin_path),
                sha256: Some(c.sha256.clone()),
                byte_length: Some(c.byte_length),
                tree_sha256: None,
                tree_byte_length: None,
            },
        );
    }

    // Each change after capture goes on its entry, so nothing in the tree is unaccounted for.
    let mut changed = |at: &str, mark: Mark| -> Result<(), String> {
        let (sha, len) = file_bytes(&top, at)?;
        let e = entries.entry(at.to_owned()).or_insert_with(|| Entry {
            path: at.to_owned(),
            mark,
            root: None,
            origin_path: None,
            sha256: None,
            byte_length: None,
            tree_sha256: None,
            tree_byte_length: None,
        });
        e.mark = mark;
        if e.sha256.as_deref() != Some(&sha) {
            e.tree_sha256 = Some(sha);
            e.tree_byte_length = Some(len);
        }
        Ok(())
    };

    let held: BTreeSet<&str> = by_root.keys().map(String::as_str).collect();
    let placed: BTreeMap<String, String> = held
        .iter()
        .map(|id| ((*id).to_owned(), layout[*id].dir.clone()))
        .collect();
    let mut acf_at = None;
    if let Some(c) = &req.cut {
        let at = capture::at(&layout[&c.root], &c.path);
        write_file(&top, &at, &c.bytes)?;
        changed(&at, Mark::Cut)?;
        acf_at = Some(at);
    }
    for m in &req.made {
        let at = capture::at(&layout[&m.root], &m.path);
        write_file(&top, &at, &m.bytes)?;
        changed(&at, Mark::Island)?;
    }
    let definition = req
        .ws
        .definition
        .as_ref()
        .ok_or("this Work Space has no definition to merge down")?
        .merged_down(&placed, acf_at);
    let text = serde_json::to_string_pretty(&definition).map_err(|e| e.to_string())? + "\n";
    write_file(&top, FILE_NAME, text.as_bytes())?;
    changed(FILE_NAME, Mark::Island)?;

    let roots: Vec<Value> = placed
        .iter()
        .filter(|(id, _)| id.as_str() != capture::WORKSPACE_ROOT)
        .map(|(id, dir)| json!({ "id": id, "dir": dir }))
        .collect();
    let stood = pw_index::pack_tree(json!({
        "top": top,
        "roots": roots,
        "units": req.units,
        "env": { WORKSPACE_ENV: FILE_NAME },
    }))?;
    let problems: Vec<String> = stood["problems"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().map(str::to_owned))
        .collect();
    if !problems.is_empty() {
        return Err(format!(
            "the tree doesn't stand on its own: {}",
            problems.join("; ")
        ));
    }
    let outside: Vec<&str> = stood["outside"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if !outside.is_empty() {
        return Err(format!(
            "the tree resolves packages outside itself (island.closure-complete): {}",
            outside.join(", ")
        ));
    }
    for at in stood["rewritten"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        changed(at, Mark::Island)?;
    }

    git(
        &top,
        &["init", "--quiet", "--template=", "--initial-branch=island"],
    )?;
    write_file(&top, ".git/info/exclude", b".patchwork/\ntarget/\n")?;
    // Forced: a file a repository's `.gitignore` matches is here because the closure needs it.
    git(&top, &["add", "--all", "--force"])?;
    git(
        &top,
        &[
            "-c",
            "core.hooksPath=",
            "commit",
            "--quiet",
            "--no-verify",
            "-m",
            &message(req, &base),
        ],
    )?;
    let tracked = git(&top, &["ls-files", "-z"])?;
    let tracked: BTreeSet<&str> = tracked.split('\0').filter(|s| !s.is_empty()).collect();
    if let Some(stray) = tracked.iter().find(|f| !entries.contains_key(**f)) {
        return Err(format!("`{stray}` is in the tree with no entry"));
    }
    if let Some(lost) = entries.keys().find(|f| !tracked.contains(f.as_str())) {
        return Err(format!("`{lost}` has an entry and isn't in the history"));
    }

    let entries: Vec<Entry> = entries.into_values().collect();
    let triples: Vec<(String, &str, u64)> = entries
        .iter()
        .filter_map(|e| {
            let origin = format!("{}/{}", e.root.as_ref()?, e.origin_path.as_ref()?);
            Some((origin, e.sha256.as_deref()?, e.byte_length?))
        })
        .collect();
    let triples: Vec<(&str, &str, u64)> = triples
        .iter()
        .map(|(p, s, l)| (p.as_str(), *s, *l))
        .collect();
    let record = Record {
        clone_version: 1,
        island: req.id.clone(),
        parent: parent.map(|p| p.island),
        selection: req.selection.clone(),
        base,
        manifest_digest: json!({
            "format": capture::SNAPSHOT_FORMAT,
            "sha256": capture::snapshot_json_v1(&triples),
        }),
        entries,
        stubs: req.stubs.clone(),
        dropped: stood["dropped"].as_array().cloned().unwrap_or_default(),
        unknowns: req.unknowns.clone(),
        limits: captured.limits,
        left_out: left_out(req.ws, &held, &layout),
    };
    let text = serde_json::to_string_pretty(&record).map_err(|e| e.to_string())? + "\n";
    write_file(&top, RECORD, text.as_bytes())?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(mark: Mark, origin: Option<(&str, &str)>) -> Entry {
        Entry {
            path: "Deep/er/AGENTS.md".to_owned(),
            mark,
            root: origin.map(|o| o.0.to_owned()),
            origin_path: origin.map(|o| o.1.to_owned()),
            sha256: None,
            byte_length: None,
            tree_sha256: None,
            tree_byte_length: None,
        }
    }

    #[test]
    fn a_landing_goes_by_mark_and_never_by_where_a_file_sits() {
        let at = "Deep/er/AGENTS.md";
        let to = || Landing::Merge {
            root: "a".to_owned(),
            path: "AGENTS.md".to_owned(),
        };
        let o = Some(("a", "AGENTS.md"));
        assert_eq!(landing(Some(&entry(Mark::Carried, o)), true, at), to());
        assert_eq!(landing(Some(&entry(Mark::Own, o)), true, at), to());
        assert_eq!(
            landing(Some(&entry(Mark::Cut, o)), true, at),
            Landing::ByBlock {
                root: "a".to_owned(),
                path: "AGENTS.md".to_owned()
            }
        );
        for mark in [Mark::Own, Mark::Carried, Mark::Cut, Mark::Island] {
            assert_eq!(landing(Some(&entry(mark, o)), false, at), Landing::Nothing);
        }
        assert_eq!(
            landing(Some(&entry(Mark::Island, o)), true, at),
            Landing::Nothing
        );
        assert_eq!(
            landing(Some(&entry(Mark::Island, None)), true, at),
            Landing::Nothing
        );
        assert!(matches!(landing(None, true, at), Landing::Refused(_)));
        assert!(matches!(
            landing(Some(&entry(Mark::Carried, None)), true, at),
            Landing::Refused(_)
        ));
    }

    /// Two repositories side by side, each with a commit, and a definition beside them. `b` holds
    /// a secret no island asks for.
    fn fixture(name: &str) -> (PathBuf, Workspace) {
        pw_index::pack::in_process(pw_pack_stub::handle);
        let d = std::env::temp_dir().join(format!("pw-tree-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let w = |rel: &str, body: &str| write_file(&d, rel, body.as_bytes()).unwrap();
        w("Root/a/AGENTS.md", "How to work.\n");
        w("Root/a/src/lib.txt", "a\n");
        w("Root/b/src/lib.txt", "b\n");
        w("Root/b/secret.txt", "not for the island\n");
        w(
            "Root/patchwork.workspace.json",
            r#"{ "workspaceVersion": 1, "name": "W", "tests": "../Tests", "groups": [{ "name": "G", "roots": [
                { "id": "a", "path": "a", "role": "primary", "vcs": "git" },
                { "id": "b", "path": "b", "role": "primary", "vcs": "git" }
            ] }] }"#,
        );
        for r in ["a", "b"] {
            let at = d.join("Root").join(r);
            git(&at, &["init", "--quiet", "--template="]).unwrap();
            git(&at, &["add", "--all"]).unwrap();
            git(&at, &["commit", "--quiet", "-m", "start"]).unwrap();
        }
        let ws = Workspace::load(&d.join("Root/patchwork.workspace.json")).unwrap();
        (d, ws)
    }

    fn planned(list: &[(&str, &str, Mark)]) -> Vec<Planned> {
        list.iter()
            .map(|(root, path, mark)| Planned {
                root: (*root).to_owned(),
                path: (*path).to_owned(),
                mark: *mark,
            })
            .collect()
    }

    fn request<'a>(ws: &'a Workspace, into: PathBuf, files: Vec<Planned>) -> Request<'a> {
        Request {
            ws,
            id: "island-1".to_owned(),
            into,
            selection: vec!["sys.a".to_owned()],
            files,
            cut: None,
            made: vec![],
            stubs: vec![],
            units: json!([]),
            unknowns: vec![],
        }
    }

    fn usual() -> Vec<Planned> {
        planned(&[
            ("a", "src/lib.txt", Mark::Own),
            ("a", "AGENTS.md", Mark::Carried),
            ("b", "src/lib.txt", Mark::Carried),
        ])
    }

    #[test]
    fn a_tree_holds_the_selection_and_nothing_else_in_a_history_of_its_own() {
        let (d, ws) = fixture("holds");
        let into = d.join("trees/one");
        let r = create(&request(&ws, into.clone(), usual())).unwrap();

        let paths: Vec<&str> = r.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            paths,
            ["a/AGENTS.md", "a/src/lib.txt", "b/src/lib.txt", FILE_NAME]
        );
        let objects = git(&into, &["rev-list", "--objects", "--all"]).unwrap();
        assert!(objects.contains("b/src/lib.txt"), "{objects}");
        assert!(!objects.contains("secret"), "{objects}");
        assert!(git(&into, &["show", "HEAD:b/secret.txt"]).is_err());
        assert!(!into.join("b/secret.txt").exists());
        assert!(!into.join(".git/objects/info/alternates").exists());
        assert_eq!(git(&into, &["status", "--porcelain"]).unwrap(), "");

        let log = git(&into, &["log", "--format=%B"]).unwrap();
        assert!(log.contains("Island island-1 from sys.a"), "{log}");
        assert!(log.contains(&format!("a {}", r.base["a"])), "{log}");

        let read: Record =
            serde_json::from_str(&std::fs::read_to_string(into.join(RECORD)).unwrap()).unwrap();
        assert_eq!(read, r);
    }

    #[test]
    fn every_file_says_where_it_came_from_with_its_exact_bytes() {
        let (d, ws) = fixture("marks");
        let r = create(&request(&ws, d.join("trees/one"), usual())).unwrap();
        for e in &r.entries {
            if e.path == FILE_NAME {
                assert_eq!(e.mark, Mark::Island);
                assert_eq!(e.origin_path, None);
                continue;
            }
            let (root, path) = e.path.split_once('/').unwrap();
            assert_eq!(e.root.as_deref(), Some(root));
            assert_eq!(e.origin_path.as_deref(), Some(path));
            let bytes = std::fs::read(d.join("Root").join(&e.path)).unwrap();
            assert_eq!(e.sha256.as_deref(), Some(sha256_hex(&bytes).as_str()));
            assert_eq!(e.byte_length, Some(bytes.len() as u64));
        }
        assert_eq!(r.entries[1].mark, Mark::Own);
        assert_eq!(r.entries[0].mark, Mark::Carried);
    }

    #[test]
    fn the_tree_opens_as_a_work_space_of_only_what_it_holds() {
        let (d, ws) = fixture("opens");
        let into = d.join("trees/one");
        let r = create(&request(
            &ws,
            into.clone(),
            planned(&[("a", "src/lib.txt", Mark::Own)]),
        ))
        .unwrap();
        let inner = Workspace::discover(&into.join("a/src"));
        let ids: Vec<&str> = inner.primary().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["a"]);
        assert!(inner
            .root("a")
            .unwrap()
            .path
            .starts_with(into.canonicalize().unwrap()));
        assert_eq!(inner.tests, None);
        assert_eq!(r.left_out["roots"][0]["root"], "b");
        assert!(r.left_out["roots"][0]["commit"].is_string());
    }

    #[test]
    fn making_a_tree_writes_nothing_to_the_origin() {
        let (d, ws) = fixture("origin");
        let head = |r: &str| git(&d.join("Root").join(r), &["rev-parse", "HEAD"]).unwrap();
        let before = (head("a"), head("b"));
        create(&request(&ws, d.join("trees/one"), usual())).unwrap();
        assert_eq!((head("a"), head("b")), before);
        for r in ["a", "b"] {
            let at = d.join("Root").join(r);
            assert_eq!(git(&at, &["status", "--porcelain"]).unwrap(), "");
        }
        assert!(!d.join("Root/.patchwork").exists());
    }

    #[test]
    fn a_dirty_file_in_the_closure_is_refused_and_one_outside_it_isnt() {
        let (d, ws) = fixture("dirty");
        std::fs::write(d.join("Root/b/secret.txt"), "edited\n").unwrap();
        let into = d.join("trees/one");
        create(&request(&ws, into.clone(), usual())).unwrap();

        std::fs::write(d.join("Root/b/src/lib.txt"), "edited\n").unwrap();
        let into = d.join("trees/two");
        let e = create(&request(&ws, into.clone(), usual())).unwrap_err();
        assert!(e.contains("src/lib.txt"), "{e}");
        assert!(!into.exists(), "a failure takes the folder with it");
    }

    #[test]
    fn a_new_file_with_no_commit_has_no_base_and_is_refused() {
        let (d, ws) = fixture("new");
        std::fs::write(d.join("Root/a/new.txt"), "new\n").unwrap();
        let e = create(&request(
            &ws,
            d.join("trees/one"),
            planned(&[("a", "new.txt", Mark::Own)]),
        ))
        .unwrap_err();
        assert!(e.contains("new.txt"), "{e}");
    }

    #[test]
    fn a_tree_that_doesnt_stand_on_its_own_leaves_nothing() {
        let (d, ws) = fixture("fails");
        std::fs::write(d.join("Root/a/tree.fail"), "no").unwrap();
        git(&d.join("Root/a"), &["add", "--all"]).unwrap();
        git(&d.join("Root/a"), &["commit", "--quiet", "-m", "fails"]).unwrap();
        let into = d.join("trees/one");
        let e = create(&request(
            &ws,
            into.clone(),
            planned(&[("a", "tree.fail", Mark::Own)]),
        ))
        .unwrap_err();
        assert!(e.contains("stand on its own"), "{e}");
        assert!(!into.exists());
    }

    #[test]
    fn a_file_a_repository_ignores_still_reaches_the_history() {
        let (d, ws) = fixture("ignored");
        let at = d.join("Root/a");
        std::fs::write(at.join(".gitignore"), "*.txt\n").unwrap();
        git(&at, &["add", "--all"]).unwrap();
        git(&at, &["commit", "--quiet", "-m", "ignores"]).unwrap();
        let into = d.join("trees/one");
        create(&request(
            &ws,
            into.clone(),
            planned(&[
                ("a", ".gitignore", Mark::Carried),
                ("a", "src/lib.txt", Mark::Own),
            ]),
        ))
        .unwrap();
        assert_eq!(git(&into, &["show", "HEAD:a/src/lib.txt"]).unwrap(), "a\n");
    }

    #[test]
    fn the_same_base_gives_the_same_digest() {
        let (d, ws) = fixture("digest");
        let one = create(&request(&ws, d.join("trees/one"), usual())).unwrap();
        let two = create(&request(&ws, d.join("trees/two"), usual())).unwrap();
        assert_eq!(one.manifest_digest, two.manifest_digest);
        assert_eq!(one.manifest_digest["format"], capture::SNAPSHOT_FORMAT);
    }

    #[test]
    fn a_carried_file_through_nested_islands_keeps_its_one_origin() {
        let (d, ws) = fixture("nested");
        let first = d.join("trees/first");
        let outer_tree = create(&request(&ws, first.clone(), usual())).unwrap();
        // The outer island makes a file of its own.
        std::fs::write(first.join("a/src/new.txt"), "made in the island\n").unwrap();
        git(&first, &["add", "--all"]).unwrap();
        git(&first, &["commit", "--quiet", "-m", "work"]).unwrap();

        let inner_ws = Workspace::load(&first.join(FILE_NAME)).unwrap();
        let second = d.join("trees/second");
        let mut req = request(
            &inner_ws,
            second.clone(),
            planned(&[
                ("a", "AGENTS.md", Mark::Carried),
                ("a", "src/new.txt", Mark::Own),
            ]),
        );
        req.id = "island-2".to_owned();
        let inner = create(&req).unwrap();
        assert_eq!(inner.parent.as_deref(), Some(outer_tree.island.as_str()));

        let agents = inner
            .entries
            .iter()
            .find(|e| e.path == "a/AGENTS.md")
            .unwrap();
        assert_eq!(agents.root.as_deref(), Some("a"));
        assert_eq!(agents.origin_path.as_deref(), Some("AGENTS.md"));
        // Whatever level it's edited at, it lands at one place, and no second copy exists.
        assert_eq!(
            landing(Some(agents), true, &agents.path),
            Landing::Merge {
                root: "a".to_owned(),
                path: "AGENTS.md".to_owned()
            }
        );
        let copies = inner
            .entries
            .iter()
            .filter(|e| e.origin_path.as_deref() == Some("AGENTS.md"))
            .count();
        assert_eq!(copies, 1);
        let new = inner
            .entries
            .iter()
            .find(|e| e.path == "a/src/new.txt")
            .unwrap();
        assert_eq!(new.origin_path.as_deref(), Some("src/new.txt"));
        assert_eq!(new.mark, Mark::Own);
    }

    #[test]
    fn an_island_file_stays_an_island_file_through_a_nested_island() {
        let (d, ws) = fixture("island-mark");
        let first = d.join("trees/first");
        create(&request(&ws, first.clone(), usual())).unwrap();
        let mut outer_record: Record =
            serde_json::from_str(&std::fs::read_to_string(first.join(RECORD)).unwrap()).unwrap();
        outer_record.entries[1].mark = Mark::Island;
        write_file(
            &first,
            RECORD,
            serde_json::to_string(&outer_record).unwrap().as_bytes(),
        )
        .unwrap();
        let inner_ws = Workspace::load(&first.join(FILE_NAME)).unwrap();
        let inner = create(&request(
            &inner_ws,
            d.join("trees/second"),
            planned(&[("a", "src/lib.txt", Mark::Own)]),
        ))
        .unwrap();
        let e = inner
            .entries
            .iter()
            .find(|e| e.path == "a/src/lib.txt")
            .unwrap();
        assert_eq!(e.mark, Mark::Island);
        assert_eq!(landing(Some(e), true, &e.path), Landing::Nothing);
    }

    #[test]
    fn a_tree_inside_a_root_is_refused() {
        let d = std::env::temp_dir().join(format!("pw-tree-into-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let ws = Workspace::implicit(&d);
        assert!(check_into(&ws, &d.join("trees/one"))
            .unwrap_err()
            .contains("inside"));
        let other = std::env::temp_dir().join(format!("pw-tree-busy-{}", std::process::id()));
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("x"), "").unwrap();
        assert!(check_into(&ws, &other).unwrap_err().contains("holds"));
    }
}

//! A capture (ADR 0025, `docs/design/cross-repo-testing.md` §2): exact copies of a Work Space's
//! files, laid out as its definition places its roots, so sibling paths resolve to the selected
//! checkouts wherever they really are, and what's recorded is what's there.
//!
//! The bytes hashed are the bytes written, read once, and a file that can't be read fails the
//! capture. A link is kept as a link, never followed: one that dangles or leaves its root is a
//! stated limit. Runs don't execute a capture yet; an island's tree does (ADR 0026).

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use pw_store::workspace::{Role, Workspace};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Files one capture copies; past it, it fails rather than copy a part.
pub const MAX_FILES: usize = 200_000;
/// `snapshot-json-v1`'s format identifier, carried alongside its digest.
pub const SNAPSHOT_FORMAT: &str = "snapshot-json-v1";

/// A root's place in a capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    /// The checkout it's read from.
    pub source: PathBuf,
    /// `/`-separated, relative to the capture's top.
    pub dir: String,
}

/// The Work Space root in a layout: its top, which no System claims code in by default (ADR 0028).
pub const WORKSPACE_ROOT: &str = "workspace";

/// Every primary root's place, from what the definition declares and not from the disk. The top
/// stands for the deepest folder above all of them, so a root keeps its name and its siblings.
pub fn layout(ws: &Workspace) -> Result<BTreeMap<String, Placed>, String> {
    let declared: Vec<(&str, &Path, PathBuf)> = ws
        .primary()
        .map(|r| {
            let at = ws.declared(&r.id).unwrap_or_else(|| r.path.clone());
            (r.id.as_str(), r.path.as_path(), at)
        })
        .collect();
    let parents: Vec<Vec<Component>> = declared
        .iter()
        .map(|(_, _, at)| at.parent().unwrap_or(at).components().collect())
        .collect();
    let Some(first) = parents.first() else {
        return Err("the Work Space has no primary root".to_owned());
    };
    let shared = parents.iter().fold(first.len(), |n, p| {
        n.min(first.iter().zip(p).take_while(|(a, b)| a == b).count())
    });
    if !declared.iter().all(|(_, _, at)| at.has_root()) || shared == 0 {
        return Err("the Work Space's roots share no folder, so they have no layout".to_owned());
    }
    // Places are relative to the definition, so its folder is where they start (ADR 0028).
    let folder = ws
        .file
        .as_ref()
        .and_then(|f| f.parent())
        .filter(|f| declared.iter().all(|(_, _, at)| at.starts_with(f)));
    let shared = folder.map_or(shared, |f| f.components().count());
    let mut placed: BTreeMap<String, Placed> = declared
        .iter()
        .map(|(id, source, at)| {
            let dir: Vec<String> = at
                .components()
                .skip(shared)
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            if dir.is_empty() {
                return Err(format!("`{id}` has no folder of its own to be placed at"));
            }
            let placed = Placed {
                source: crate::plain(source),
                dir: dir.join("/"),
            };
            Ok(((*id).to_owned(), placed))
        })
        .collect::<Result<_, String>>()?;
    if let Some(folder) = ws.file.as_ref().and_then(|f| f.parent()) {
        placed.insert(
            WORKSPACE_ROOT.to_owned(),
            Placed {
                source: crate::plain(folder),
                dir: String::new(),
            },
        );
    }
    Ok(placed)
}

/// `path` of `placed`, from the top of a tree.
pub fn at(placed: &Placed, path: &str) -> String {
    if placed.dir.is_empty() {
        path.to_owned()
    } else {
        format!("{}/{path}", placed.dir)
    }
}

/// What `id` holds: git's tracked files and its untracked ones that aren't ignored, less what's
/// been deleted, dirty edits included. A root that isn't a git work tree lists what the Work
/// Space lists.
pub fn listed(ws: &Workspace, id: &str) -> Result<Vec<String>, String> {
    let folder = match ws.file.as_ref().and_then(|f| f.parent()) {
        Some(folder) if id == WORKSPACE_ROOT => folder.to_path_buf(),
        _ => ws
            .root(id)
            .ok_or_else(|| format!("no root `{id}`"))?
            .path
            .clone(),
    };
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(&folder)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .split('\0')
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
    };
    let all = git(&[
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ]);
    let Some(mut files) = all else {
        let (found, truncated) = pw_store::search::list_files(
            ws,
            Some(Role::Primary),
            pw_store::search::MAX_FILES_PER_ROOT,
        );
        if truncated {
            return Err(format!("`{id}` has too many files to list"));
        }
        return Ok(found
            .into_iter()
            .filter(|f| f.root == id)
            .map(|f| f.rel)
            .collect());
    };
    let gone = git(&["ls-files", "-z", "--deleted"]).unwrap_or_default();
    files.retain(|f| !gone.contains(f));
    files.sort();
    files.dedup();
    Ok(files)
}

/// The commit a checkout is at, and the files that differ from it, relative to `source`: a
/// tracked edit, or a file git doesn't hold yet. `None` when it isn't a git work tree with a
/// commit.
pub fn state(source: &Path) -> Option<(String, Vec<String>)> {
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(source)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let commit = git(&["rev-parse", "HEAD"])?.trim().to_owned();
    let tracked = git(&["diff", "--name-only", "-z", "--relative", "HEAD"])?;
    let new = git(&["ls-files", "-z", "--others", "--exclude-standard"])?;
    let dirty = tracked
        .split('\0')
        .chain(new.split('\0'))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    Some((commit, dirty))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Captured {
    pub root: String,
    /// Root-relative.
    pub path: String,
    /// Relative to the capture's top.
    pub at: String,
    pub sha256: String,
    pub byte_length: u64,
}

/// What a capture can't carry, stated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    pub root: String,
    pub path: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capture {
    /// In `at` order.
    pub files: Vec<Captured>,
    pub limits: Vec<Limit>,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Copy `files` (root id → root-relative paths) to `into`, each at its root's place. A file
/// already there with these bytes isn't written, so its time stays and a build stays incremental.
pub fn capture(
    layout: &BTreeMap<String, Placed>,
    files: &BTreeMap<String, Vec<String>>,
    into: &Path,
) -> Result<Capture, String> {
    let total: usize = files.values().map(Vec::len).sum();
    if total > MAX_FILES {
        return Err(format!(
            "{total} files is more than a capture takes ({MAX_FILES})"
        ));
    }
    let mut out = Capture::default();
    for (root, paths) in files {
        let placed = layout
            .get(root)
            .ok_or_else(|| format!("`{root}` isn't a primary root"))?;
        for path in paths {
            if path.split('/').any(|p| p == ".." || p == ".git") || Path::new(path).has_root() {
                return Err(format!("`{root}:{path}` can't be captured"));
            }
            let from = placed.source.join(path);
            let at = at(placed, path);
            let to = into.join(&at);
            let parent = to.parent().unwrap_or(into);
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            let meta = std::fs::symlink_metadata(&from)
                .map_err(|e| format!("{root}:{path}: can't capture it: {e}"))?;
            let bytes = if meta.file_type().is_symlink() {
                match link(&placed.source, &from, &to) {
                    Ok(target) => target.into_bytes(),
                    Err(text) => {
                        out.limits.push(Limit {
                            root: root.clone(),
                            path: path.clone(),
                            text,
                        });
                        continue;
                    }
                }
            } else {
                let bytes = std::fs::read(&from)
                    .map_err(|e| format!("{root}:{path}: can't capture it: {e}"))?;
                if std::fs::read(&to).ok().as_ref() != Some(&bytes) {
                    std::fs::write(&to, &bytes).map_err(|e| format!("{}: {e}", to.display()))?;
                }
                bytes
            };
            out.files.push(Captured {
                root: root.clone(),
                path: path.clone(),
                at,
                sha256: sha256_hex(&bytes),
                byte_length: bytes.len() as u64,
            });
        }
    }
    out.files.sort_by(|a, b| a.at.cmp(&b.at));
    Ok(out)
}

/// Keep the link at `from` in `to`, when it stays inside `root`. Its target, as written.
fn link(root: &Path, from: &Path, to: &Path) -> Result<String, String> {
    let target = std::fs::read_link(from).map_err(|e| format!("an unreadable link: {e}"))?;
    let lands = from.parent().unwrap_or(root).join(&target);
    let real = lands
        .canonicalize()
        .map_err(|_| format!("a link that dangles: {}", target.display()))?;
    let home = root.canonicalize().map_err(|e| e.to_string())?;
    if !real.starts_with(&home) {
        return Err(format!("a link out of its root: {}", target.display()));
    }
    let _ = std::fs::remove_file(to);
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(&target, to);
    #[cfg(windows)]
    let made = if real.is_dir() {
        std::os::windows::fs::symlink_dir(&target, to)
    } else {
        std::os::windows::fs::symlink_file(&target, to)
    };
    made.map_err(|e| format!("a link this system can't make here: {e}"))?;
    Ok(target.to_string_lossy().replace('\\', "/"))
}

/// A string as `snapshot-json-v1` encodes it.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The SHA-256 of `[path, sha256, byteLength]` triples in Modfolio's `snapshot-json-v1` canonical
/// bytes, so a host can verify a base without PatchWork: sorted by the path's UTF-8 bytes, with
/// `, ` between elements and nothing else.
pub fn snapshot_json_v1(entries: &[(&str, &str, u64)]) -> String {
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let rows: Vec<String> = sorted
        .iter()
        .map(|(path, sha, len)| format!("[{}, {}, {len}]", quoted(path), quoted(sha)))
        .collect();
    sha256_hex(format!("[{}]", rows.join(", ")).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZERO: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pw-capture-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        crate::plain(&d.canonicalize().unwrap())
    }

    fn one(root: &Path, dir: &str) -> BTreeMap<String, Placed> {
        BTreeMap::from([(
            "a".to_owned(),
            Placed {
                source: root.to_path_buf(),
                dir: dir.to_owned(),
            },
        )])
    }

    fn files(paths: &[&str]) -> BTreeMap<String, Vec<String>> {
        BTreeMap::from([(
            "a".to_owned(),
            paths.iter().map(|p| (*p).to_owned()).collect(),
        )])
    }

    #[test]
    fn the_digest_matches_modfolios_pinned_vectors() {
        assert_eq!(
            snapshot_json_v1(&[]),
            "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945"
        );
        assert_eq!(
            snapshot_json_v1(&[("document.json", ZERO, 0)]),
            "4062c81cc788f024696009fb5b77b4a51067c686ebfecc2a0582b089c88d492c"
        );
    }

    #[test]
    fn a_file_is_copied_exactly_with_the_hash_of_its_bytes() {
        let d = dir("exact");
        let src = d.join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        // Bytes a text conversion would change.
        std::fs::write(src.join("sub/f.bin"), b"a\r\nb\x00\xff").unwrap();
        let c = capture(&one(&src, "Top"), &files(&["sub/f.bin"]), &d.join("out")).unwrap();
        assert_eq!(c.files[0].at, "Top/sub/f.bin");
        assert_eq!(c.files[0].byte_length, 6);
        assert_eq!(c.files[0].sha256, sha256_hex(b"a\r\nb\x00\xff"));
        assert_eq!(
            std::fs::read(d.join("out/Top/sub/f.bin")).unwrap(),
            b"a\r\nb\x00\xff"
        );
    }

    #[test]
    fn a_file_that_cant_be_read_fails_the_capture_and_is_never_empty() {
        let d = dir("unreadable");
        let src = d.join("src");
        // A folder where a file is listed reads as an error on every platform.
        std::fs::create_dir_all(src.join("f.txt")).unwrap();
        let e = capture(&one(&src, "Top"), &files(&["f.txt"]), &d.join("out")).unwrap_err();
        assert!(e.contains("a:f.txt"), "{e}");
        assert!(!d.join("out/Top/f.txt").exists());
    }

    #[test]
    fn an_unchanged_file_is_not_rewritten() {
        let d = dir("reuse");
        let src = d.join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("same.txt"), "same").unwrap();
        std::fs::write(src.join("edit.txt"), "one").unwrap();
        let places = one(&src, "Top");
        let list = files(&["edit.txt", "same.txt"]);
        capture(&places, &list, &d.join("out")).unwrap();
        // Set back in time, so a rewrite can't be missed however coarse the clock is.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let held = d.join("out/Top/same.txt");
        std::fs::File::options()
            .write(true)
            .open(&held)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let before = std::fs::metadata(&held).unwrap().modified().unwrap();
        std::fs::write(src.join("edit.txt"), "two").unwrap();
        capture(&places, &list, &d.join("out")).unwrap();
        assert_eq!(
            std::fs::metadata(&held).unwrap().modified().unwrap(),
            before
        );
        assert_eq!(
            std::fs::read_to_string(d.join("out/Top/edit.txt")).unwrap(),
            "two"
        );
    }

    #[test]
    fn a_path_leaving_its_root_is_refused() {
        let d = dir("escape");
        for path in ["../x", ".git/config"] {
            assert!(capture(&one(&d, "Top"), &files(&[path]), &d.join("out")).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stays_a_link_and_one_leaving_its_root_is_a_limit() {
        let d = dir("links");
        let src = d.join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("real.txt"), "x").unwrap();
        std::fs::write(d.join("outside.txt"), "y").unwrap();
        std::os::unix::fs::symlink("real.txt", src.join("in.txt")).unwrap();
        std::os::unix::fs::symlink("../outside.txt", src.join("out.txt")).unwrap();
        std::os::unix::fs::symlink("nothing", src.join("gone.txt")).unwrap();
        let c = capture(
            &one(&src, "Top"),
            &files(&["in.txt", "out.txt", "gone.txt"]),
            &d.join("out"),
        )
        .unwrap();
        assert_eq!(c.files.len(), 1);
        assert!(std::fs::symlink_metadata(d.join("out/Top/in.txt"))
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(c.limits.len(), 2);
    }

    #[test]
    fn the_layout_keeps_sibling_folders_from_the_definition() {
        let d = dir("layout");
        for r in ["Top/alpha", "Top/nested/beta"] {
            std::fs::create_dir_all(d.join(r)).unwrap();
        }
        std::fs::write(
            d.join("Top/patchwork.workspace.json"),
            r#"{ "workspaceVersion": 1, "name": "W", "groups": [{ "name": "G", "roots": [
                { "id": "a", "path": "alpha", "role": "primary" },
                { "id": "b", "path": "nested/beta", "role": "primary" }
            ] }] }"#,
        )
        .unwrap();
        let ws = Workspace::load(&d.join("Top/patchwork.workspace.json")).unwrap();
        let l = layout(&ws).unwrap();
        assert_eq!(l["a"].dir, "alpha");
        assert_eq!(l["b"].dir, "nested/beta");
    }
}

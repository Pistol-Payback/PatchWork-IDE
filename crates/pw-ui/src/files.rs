//! Concepts panel: the ACF files under every Work Space root (Nif Kit Work Spaces: many folders
//! from anywhere on disk, worked on as one), one click from the render window. The full file
//! tree is [`crate::explorer`]. Discovery is bounded; filtering happens here, not in JS.

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::{cmd, esc};

pub const MAX_FILES: usize = 5000;
pub const MAX_DEPTH: usize = 12;
const SKIP: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    ".lake",
    ".patchwork",
    "dist",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub root: PathBuf,
    /// Path relative to its root, `/`-separated.
    pub rel: String,
    pub abs: PathBuf,
}

/// Every `.acf` under `roots`, sorted by root then path. Returns `(files, truncated)`.
/// `hidden`: absolute paths not to list (Work Space excludes, e.g. `references/`, and the edits ACF).
pub fn discover(roots: &[PathBuf], hidden: &[PathBuf]) -> (Vec<FileEntry>, bool) {
    let mut out = Vec::new();
    let mut truncated = false;
    for root in roots {
        let mut stack = vec![(root.clone(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            entries.sort();
            for p in entries {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                if p.is_dir() {
                    if depth < MAX_DEPTH && !SKIP.contains(&name) && !hidden.contains(&p) {
                        stack.push((p, depth + 1));
                    }
                } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("acf"))
                    && !hidden.contains(&p)
                {
                    if out.len() >= MAX_FILES {
                        truncated = true;
                        break;
                    }
                    out.push(FileEntry {
                        root: root.clone(),
                        rel: rel(root, &p),
                        abs: p,
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| (&a.root, &a.rel).cmp(&(&b.root, &b.rel)));
    (out, truncated)
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Case-insensitive match of every whitespace-separated term against the relative path.
pub fn matches(f: &FileEntry, query: &str) -> bool {
    let hay = f.rel.to_lowercase();
    query
        .split_whitespace()
        .all(|t| hay.contains(&t.to_lowercase()))
}

pub fn render(files: &[FileEntry], truncated: bool, query: &str, open: Option<&Path>) -> String {
    let shown: Vec<&FileEntry> = files.iter().filter(|f| matches(f, query)).collect();
    if files.is_empty() {
        return format!(
            r#"<div class="import-zone"><div class="import-icon">{}</div><div class="import-title">No ACF files</div><div class="import-text">Add a folder containing <code>.acf</code> files to this Work Space.</div></div>"#,
            crate::icons::icon(crate::icons::Icon::Folder, 32)
        );
    }
    let mut html = String::from(r#"<div class="file-list">"#);
    for f in &shown {
        let active = if open == Some(f.abs.as_path()) {
            " active"
        } else {
            ""
        };
        let (dir, name) = match f.rel.rsplit_once('/') {
            Some((d, n)) => (d, n),
            None => ("", f.rel.as_str()),
        };
        html.push_str(&format!(
            r#"<div class="file-row{active}" title="{}" {} {}><span class="file-name">{}</span><span class="file-dir">{}</span></div>"#,
            esc(&f.abs.to_string_lossy()),
            cmd("open_path", json!({ "path": f.abs })),
            crate::file_menu(&f.abs),
            esc(name),
            esc(dir)
        ));
    }
    if shown.is_empty() {
        html.push_str(r#"<div class="panel-empty">No file matches the search.</div>"#);
    }
    html.push_str("</div>");
    let more = if truncated {
        format!(" (first {MAX_FILES})")
    } else {
        String::new()
    };
    html.push_str(&format!(
        r#"<div class="panel-footer">{} of {} files{more}</div>"#,
        shown.len(),
        files.len()
    ));
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_acf_files_and_filters_by_terms() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (files, _) = discover(&[root], &[]);
        let rels: Vec<_> = files.iter().map(|f| f.rel.as_str()).collect();
        assert!(rels.contains(&"examples/aws-shop.acf"));
        assert!(!rels.iter().any(|r| r.contains("target/")));
        let html = render(&files, false, "AWS shop", None);
        assert!(html.contains("aws-shop.acf") && !html.contains("patchwork.acf"));
    }
}

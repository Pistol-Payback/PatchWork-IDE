//! Explorer: the whole Work Space as a file tree, like any IDE (VS Code's Explorer, Nif Kit's
//! file browser). Folders expand lazily; every listing and walk is bounded. ACF files are marked
//! and open in the render window; other files open in code tabs once those exist.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::json;

use crate::{cmd, esc};

pub const MAX_ROWS: usize = 5000;
pub const MAX_DIR_ENTRIES: usize = 2000;
pub const MAX_DEPTH: usize = 32;
pub const MAX_HITS: usize = 500;
const MAX_VISITED: usize = 100_000;
/// Never listed (VS Code's default `files.exclude`).
const HIDDEN: &[&str] = &[".git"];
/// Listed, but not descended into by search (build output and dependency caches).
const SEARCH_SKIP: &[&str] = &["target", "node_modules", ".lake", "dist", ".patchwork"];

pub fn is_acf(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("acf"))
}

fn name(p: &Path) -> String {
    p.file_name().map_or_else(
        || p.to_string_lossy().into_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// A folder's children, folders first then case-insensitive by name. `(entries, truncated)`.
pub fn entries(dir: &Path) -> (Vec<(PathBuf, bool)>, bool) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (vec![], false);
    };
    let mut out: Vec<(PathBuf, bool)> = rd
        .flatten()
        .filter(|e| !HIDDEN.contains(&e.file_name().to_string_lossy().as_ref()))
        .map(|e| {
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            (e.path(), is_dir)
        })
        .collect();
    out.sort_by_key(|(p, d)| (!*d, name(p).to_lowercase()));
    let truncated = out.len() > MAX_DIR_ENTRIES;
    out.truncate(MAX_DIR_ENTRIES);
    (out, truncated)
}

fn row(
    path: &Path,
    is_dir: bool,
    depth: usize,
    expanded: bool,
    active: bool,
    label: &str,
) -> String {
    let acf = !is_dir && is_acf(path);
    let class = format!(
        "ex-row{}{}{}",
        if is_dir { " dir" } else { "" },
        if acf { " acf" } else { "" },
        if active { " active" } else { "" }
    );
    let (lead, action) = if is_dir {
        (
            if expanded { "▾" } else { "▸" },
            cmd("toggle_dir", json!({ "path": path })),
        )
    } else {
        ("", cmd("open_path", json!({ "path": path })))
    };
    let badge = if acf {
        r#"<span class="ex-badge">ACF</span>"#
    } else {
        ""
    };
    format!(
        r#"<div class="{class}" style="--depth:{depth}" title="{}" {action}><span class="ex-toggle">{lead}</span><span class="ex-name">{}</span>{badge}</div>"#,
        esc(&path.to_string_lossy()),
        esc(label)
    )
}

/// The tree under every root. Roots and folders in `expanded` show their children.
pub fn render(roots: &[PathBuf], expanded: &HashSet<PathBuf>, active: Option<&Path>) -> String {
    let mut html = String::from(r#"<div class="explorer">"#);
    let mut rows = 0usize;
    let mut truncated = false;
    fn walk(
        dir: &Path,
        depth: usize,
        expanded: &HashSet<PathBuf>,
        active: Option<&Path>,
        html: &mut String,
        rows: &mut usize,
        truncated: &mut bool,
    ) {
        let (kids, cut) = entries(dir);
        *truncated |= cut;
        for (p, is_dir) in kids {
            if *rows >= MAX_ROWS {
                *truncated = true;
                return;
            }
            let open = is_dir && expanded.contains(&p) && depth < MAX_DEPTH;
            html.push_str(&row(
                &p,
                is_dir,
                depth,
                open,
                active == Some(p.as_path()),
                &name(&p),
            ));
            *rows += 1;
            if open {
                walk(&p, depth + 1, expanded, active, html, rows, truncated);
            }
        }
    }
    for root in roots {
        let open = expanded.contains(root);
        html.push_str(
            &row(root, true, 0, open, false, &name(root)).replace("ex-row dir", "ex-row dir root"),
        );
        rows += 1;
        if open {
            walk(
                root,
                1,
                expanded,
                active,
                &mut html,
                &mut rows,
                &mut truncated,
            );
        }
    }
    html.push_str("</div>");
    if truncated {
        html.push_str(&format!(
            r#"<div class="panel-footer">Some folders show only their first {MAX_DIR_ENTRIES} entries (or the view stops at {MAX_ROWS} rows).</div>"#
        ));
    }
    html
}

/// Files and folders whose path (relative to its root) contains every term, case-insensitive.
/// Bounded: stops after [`MAX_HITS`] hits or a fixed number of visited entries.
pub fn search(roots: &[PathBuf], query: &str) -> (Vec<(PathBuf, String)>, bool) {
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut hits = Vec::new();
    let mut visited = 0usize;
    for root in roots {
        let mut stack = vec![(root.clone(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            let (kids, _) = entries(&dir);
            for (p, is_dir) in kids.into_iter().rev() {
                visited += 1;
                if visited > MAX_VISITED || hits.len() >= MAX_HITS {
                    return (hits, true);
                }
                let rel = p
                    .strip_prefix(root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .replace('\\', "/");
                let hay = rel.to_lowercase();
                if !terms.is_empty() && terms.iter().all(|t| hay.contains(t)) {
                    hits.push((p.clone(), rel));
                }
                if is_dir && depth < MAX_DEPTH && !SEARCH_SKIP.contains(&name(&p).as_str()) {
                    stack.push((p, depth + 1));
                }
            }
        }
    }
    hits.sort_by(|a, b| a.1.cmp(&b.1));
    (hits, false)
}

pub fn render_search(hits: &[(PathBuf, String)], truncated: bool, active: Option<&Path>) -> String {
    if hits.is_empty() {
        return r#"<div class="panel-empty">No file or folder matches the search.</div>"#.into();
    }
    let mut html = String::from(r#"<div class="explorer">"#);
    for (p, rel) in hits {
        let is_dir = p.is_dir();
        html.push_str(&row(p, is_dir, 0, false, active == Some(p.as_path()), rel));
    }
    html.push_str("</div>");
    let more = if truncated {
        format!(" (stopped at {MAX_HITS})")
    } else {
        String::new()
    };
    html.push_str(&format!(r#"<div class="panel-footer">{} matches{more} · build output folders are not searched</div>"#, hits.len()));
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap()
    }

    #[test]
    fn lists_the_whole_repo_folders_first_and_hides_git() {
        let r = root();
        let (kids, _) = entries(&r);
        let names: Vec<_> = kids.iter().map(|(p, _)| name(p)).collect();
        assert!(names.contains(&"Cargo.toml".to_owned()) && names.contains(&"crates".to_owned()));
        assert!(!names.contains(&".git".to_owned()));
        let first_file = kids.iter().position(|(_, d)| !d).unwrap();
        assert!(
            kids[..first_file].iter().all(|(_, d)| *d),
            "folders come first"
        );
    }

    #[test]
    fn expanding_shows_children_and_marks_acf_files() {
        let r = root();
        let mut open = HashSet::from([r.clone()]);
        let collapsed = render(std::slice::from_ref(&r), &open, None);
        assert!(collapsed.contains("README.md") && !collapsed.contains("patchwork.acf"));
        open.insert(r.join("architecture"));
        let html = render(
            std::slice::from_ref(&r),
            &open,
            Some(&r.join("architecture/patchwork.acf")),
        );
        assert!(html.contains("patchwork.acf") && html.contains("ex-badge"));
        assert!(html.contains("ex-row acf active"));
    }

    #[test]
    fn search_finds_any_file_but_skips_build_output() {
        let r = root();
        let (hits, _) = search(std::slice::from_ref(&r), "session.rs");
        assert!(
            hits.iter()
                .any(|(_, rel)| rel == "apps/desktop/src/session.rs"),
            "{hits:?}"
        );
        assert!(!hits.iter().any(|(_, rel)| rel.starts_with("target/")));
        assert!(search(std::slice::from_ref(&r), "").0.is_empty());
    }
}

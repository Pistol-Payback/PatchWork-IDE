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
/// Never listed (VS Code's default `files.exclude`).
const HIDDEN: &[&str] = &[".git"];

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
        r#"<div class="{class}" style="--depth:{depth}" title="{}" {action}{menu}><span class="ex-toggle">{lead}</span><span class="ex-name">{}</span>{badge}</div>"#,
        esc(&path.to_string_lossy()),
        esc(label),
        // Right-click a file: the views that can open it (Open with).
        menu = if is_dir {
            String::new()
        } else {
            format!(
                r#" data-menu="{}""#,
                esc(&json!({ "file": path }).to_string())
            )
        }
    )
}

/// A Work Space root as the Explorer shows it (ADR 0007).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplorerRoot {
    pub path: PathBuf,
    pub label: String,
    /// The Work Space group it is listed under.
    pub group: String,
    /// Read-only reference material (marked `REF`).
    pub reference: bool,
    pub description: String,
    /// Root-relative paths hidden in this root (e.g. `references`, mounted as their own roots).
    pub exclude: Vec<String>,
}

impl ExplorerRoot {
    fn hides(&self, p: &Path) -> bool {
        let Ok(rel) = p.strip_prefix(&self.path) else {
            return false;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        self.exclude
            .iter()
            .any(|e| rel == *e || rel.starts_with(&format!("{e}/")))
    }
}

/// A Work Space group: one top-level dropdown, with any name (ADR 0007).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplorerGroup {
    pub name: String,
    pub description: String,
}

/// The key a group's open state has in `expanded`.
pub fn group_key(name: &str) -> PathBuf {
    PathBuf::from(format!("<group:{name}>"))
}

/// One dropdown per group, in Work Space order, with the number of roots it holds. A group of
/// one root lists that root's contents directly (no second row naming it); a group of several
/// lists its roots. Roots and folders in `expanded` show their children; excluded paths are
/// hidden.
pub fn render(
    groups: &[ExplorerGroup],
    roots: &[ExplorerRoot],
    expanded: &HashSet<PathBuf>,
    active: Option<&Path>,
) -> String {
    let mut html = String::from(r#"<div class="explorer">"#);
    let mut rows = 0usize;
    let mut truncated = false;
    #[allow(clippy::too_many_arguments)]
    fn walk(
        root: &ExplorerRoot,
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
            if root.hides(&p) {
                continue;
            }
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
                walk(root, &p, depth + 1, expanded, active, html, rows, truncated);
            }
        }
    }
    let root_row = |r: &ExplorerRoot, depth: usize, open: bool| {
        let mut h = row(&r.path, true, depth, open, false, &r.label);
        h = h.replacen(
            "ex-row dir",
            if r.reference {
                "ex-row dir root reference"
            } else {
                "ex-row dir root"
            },
            1,
        );
        if r.reference {
            h = h.replacen(
                "</div>",
                r#"<span class="ex-ro" title="Read-only reference">REF</span></div>"#,
                1,
            );
        }
        if !r.description.is_empty() {
            h = h.replacen(
                &format!(r#"title="{}""#, esc(&r.path.to_string_lossy())),
                &format!(
                    r#"title="{}&#10;{}""#,
                    esc(&r.path.to_string_lossy()),
                    esc(&r.description)
                ),
                1,
            );
        }
        h
    };
    let draw = |r: &ExplorerRoot,
                depth: usize,
                html: &mut String,
                rows: &mut usize,
                truncated: &mut bool| {
        let open = expanded.contains(&r.path);
        html.push_str(&root_row(r, depth, open));
        *rows += 1;
        if open {
            walk(
                r,
                &r.path,
                depth + 1,
                expanded,
                active,
                html,
                rows,
                truncated,
            );
        }
    };
    for g in groups {
        let members: Vec<&ExplorerRoot> = roots.iter().filter(|r| r.group == g.name).collect();
        if members.is_empty() {
            continue;
        }
        let key = group_key(&g.name);
        let open = expanded.contains(&key);
        let reference = members.iter().all(|r| r.reference);
        let title = match (members.as_slice(), g.description.is_empty()) {
            ([one], true) => one.path.to_string_lossy().into_owned(),
            (_, true) => g.name.clone(),
            (_, false) => g.description.clone(),
        };
        html.push_str(&format!(
            r#"<div class="ex-row dir root group{}" style="--depth:0" title="{}" {}><span class="ex-toggle">{}</span><span class="ex-name">{}</span>{}</div>"#,
            if reference { " reference" } else { "" },
            esc(&title),
            cmd("toggle_dir", json!({ "path": key })),
            if open { "▾" } else { "▸" },
            esc(&g.name),
            if members.len() > 1 {
                format!(r#"<span class="ex-count">{}</span>"#, members.len())
            } else {
                String::new()
            }
        ));
        rows += 1;
        if !open {
            continue;
        }
        match members.as_slice() {
            [one] => walk(
                one,
                &one.path,
                1,
                expanded,
                active,
                &mut html,
                &mut rows,
                &mut truncated,
            ),
            many => {
                for r in many {
                    draw(r, 1, &mut html, &mut rows, &mut truncated);
                }
            }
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
    html.push_str(&format!(r#"<div class="panel-footer">{} matches{more} across the Work Space · build output is not searched</div>"#, hits.len()));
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

    fn groups() -> Vec<ExplorerGroup> {
        ["Patchwork", "Reading"]
            .map(|n| ExplorerGroup {
                name: n.into(),
                description: String::new(),
            })
            .into()
    }

    fn roots() -> Vec<ExplorerRoot> {
        let r = root();
        vec![
            ExplorerRoot {
                path: r.clone(),
                label: "PatchWork".into(),
                group: "Patchwork".into(),
                reference: false,
                description: String::new(),
                exclude: vec!["references".into()],
            },
            ExplorerRoot {
                path: r.join("docs"),
                label: "docs-as-reference".into(),
                group: "Reading".into(),
                reference: true,
                description: "test".into(),
                exclude: vec![],
            },
        ]
    }

    #[test]
    fn groups_take_any_name_and_a_single_root_lists_its_contents_directly() {
        let r = root();
        let mut open = HashSet::from([group_key("Patchwork")]);
        let collapsed = render(&groups(), &roots(), &open, None);
        assert!(
            collapsed.contains(r#"ex-name">Patchwork<"#)
                && collapsed.contains(r#"ex-name">Reading<"#)
        );
        assert!(
            !collapsed.contains(r#"ex-name">PatchWork<"#),
            "a one-root group does not name its root again"
        );
        assert!(collapsed.contains("README.md") && !collapsed.contains("patchwork.acf"));
        assert!(
            !collapsed.contains(r#"ex-name">references<"#),
            "excluded folder hidden"
        );
        assert!(
            !collapsed.contains("docs-as-reference") && !collapsed.contains(r#"ex-name">guide"#),
            "a closed group shows nothing"
        );
        open.insert(r.join("architecture"));
        let html = render(
            &groups(),
            &roots(),
            &open,
            Some(&r.join("architecture/workspace.acf")),
        );
        assert!(html.contains("workspace.acf") && html.contains("ex-badge"));
        assert!(html.contains("ex-row acf active"));
        open.insert(group_key("Reading"));
        let html = render(&groups(), &roots(), &open, None);
        assert!(
            html.contains("ex-row dir root group reference"),
            "a group of read-only roots is marked"
        );
        assert!(html.contains(">README.md<") || html.contains("README.md"));
    }
}

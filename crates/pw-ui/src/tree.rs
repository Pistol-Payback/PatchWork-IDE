//! Concept Tree: Nif Kit's grouped Block Tree over an ACF.
//!
//! Rules (Nif Kit `groupedTree.ts`, `docs/contracts/block-graph.md`): one row per *occurrence*
//! (edge path + link label + slot), so a block reachable twice shows twice and each row expands
//! independently; forward links build the tree; cycle detection checks the ancestor path only;
//! depth ≤ [`MAX_DEPTH`], rows ≤ [`MAX_ROWS`], with truncation reported.

use std::collections::{HashMap, HashSet, VecDeque};

use pw_core::acf::{Block, ConceptFile};
use pw_core::registry::{Registry, Role};
use serde_json::json;

use crate::{cmd, esc, label};

pub const MAX_DEPTH: usize = 64;
pub const MAX_ROWS: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    /// Occurrence key: unique per path, stable across rebuilds.
    pub key: String,
    pub depth: usize,
    pub block: String,
    /// Link label this occurrence was reached through (`None` for roots).
    pub via: Option<String>,
    pub has_children: bool,
    pub expanded: bool,
    /// The block already appears on this row's ancestor path; it is not expanded again.
    pub cycle: bool,
}

/// Forward-link children in declaration order: `(label, slot, target id)`.
fn children<'a>(b: &'a Block, reg: &'a Registry) -> Vec<(&'a str, usize, &'a str)> {
    let mut out = Vec::new();
    for l in reg
        .links(&b.ty)
        .into_iter()
        .filter(|l| l.role == Role::Forward)
    {
        if let Some(targets) = b.links.get(&l.label) {
            for (slot, t) in targets.iter().enumerate() {
                out.push((l.label.as_str(), slot, t.as_str()));
            }
        }
    }
    out
}

/// The ACF's `roots`, or every block nothing links to forwards.
pub fn roots(acf: &ConceptFile, reg: &Registry) -> Vec<String> {
    if !acf.roots.is_empty() {
        return acf.roots.clone();
    }
    let mut targeted = HashSet::new();
    for b in &acf.blocks {
        for (_, _, t) in children(b, reg) {
            targeted.insert(t);
        }
    }
    acf.blocks
        .iter()
        .filter(|b| !targeted.contains(b.id.as_str()))
        .map(|b| b.id.clone())
        .collect()
}

fn child_key(parent: &str, label: &str, slot: usize, target: &str) -> String {
    format!("{parent}/{label}#{slot}>{target}")
}

/// Visible rows given the expanded occurrence keys. Returns `(rows, truncated)`.
pub fn rows(acf: &ConceptFile, reg: &Registry, expanded: &HashSet<String>) -> (Vec<TreeRow>, bool) {
    let by_id: HashMap<&str, &Block> = acf.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let mut out = Vec::new();
    let mut truncated = false;
    struct Pending {
        key: String,
        depth: usize,
        id: String,
        via: Option<String>,
        /// Ancestor block ids, for cycle detection on this path only.
        path: Vec<String>,
    }
    let mut stack: Vec<Pending> = roots(acf, reg)
        .into_iter()
        .rev()
        .map(|r| Pending {
            key: r.clone(),
            depth: 0,
            id: r,
            via: None,
            path: vec![],
        })
        .collect();
    while let Some(Pending {
        key,
        depth,
        id,
        via,
        path,
    }) = stack.pop()
    {
        if out.len() >= MAX_ROWS {
            truncated = true;
            break;
        }
        let Some(b) = by_id.get(id.as_str()) else {
            continue;
        };
        let kids = children(b, reg);
        let cycle = path.contains(&id);
        let is_open = expanded.contains(&key) && !cycle && depth + 1 < MAX_DEPTH;
        if expanded.contains(&key) && depth + 1 >= MAX_DEPTH {
            truncated = true;
        }
        out.push(TreeRow {
            key: key.clone(),
            depth,
            block: id.clone(),
            via,
            has_children: !kids.is_empty() && !cycle,
            expanded: is_open,
            cycle,
        });
        if is_open {
            let mut next = path.clone();
            next.push(id.clone());
            for (l, slot, t) in kids.into_iter().rev() {
                stack.push(Pending {
                    key: child_key(&key, l, slot, t),
                    depth: depth + 1,
                    id: t.to_owned(),
                    via: Some(l.to_owned()),
                    path: next.clone(),
                });
            }
        }
    }
    (out, truncated)
}

/// Occurrence keys to expand so `target`'s first occurrence (breadth-first from the roots) is
/// visible. Empty when it is a root or unreachable.
pub fn reveal(acf: &ConceptFile, reg: &Registry, target: &str) -> Vec<String> {
    let by_id: HashMap<&str, &Block> = acf.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let mut queue: VecDeque<(String, String, Vec<String>)> = roots(acf, reg)
        .into_iter()
        .map(|r| (r.clone(), r, vec![]))
        .collect();
    let mut seen = HashSet::new();
    while let Some((key, id, opened)) = queue.pop_front() {
        if id == target {
            return opened;
        }
        if !seen.insert(id.clone()) || opened.len() >= MAX_DEPTH {
            continue;
        }
        let Some(b) = by_id.get(id.as_str()) else {
            continue;
        };
        for (l, slot, t) in children(b, reg) {
            let mut next = opened.clone();
            next.push(key.clone());
            queue.push_back((child_key(&key, l, slot, t), t.to_owned(), next));
        }
    }
    vec![]
}

pub fn render(
    acf: &ConceptFile,
    rows: &[TreeRow],
    truncated: bool,
    selected: Option<&str>,
) -> String {
    if acf.blocks.is_empty() {
        return r#"<div class="panel-empty">This ACF has no blocks.</div>"#.into();
    }
    let by_id: HashMap<&str, &Block> = acf.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let mut html = String::from(r#"<div class="tree" role="tree">"#);
    for r in rows {
        let Some(b) = by_id.get(r.block.as_str()) else {
            continue;
        };
        let sel = if selected == Some(r.block.as_str()) {
            " selected"
        } else {
            ""
        };
        let toggle = if r.has_children {
            format!(
                r#"<button class="tree-toggle" {} aria-label="{}">{}</button>"#,
                cmd("toggle_row", json!({ "key": r.key })),
                if r.expanded { "Collapse" } else { "Expand" },
                if r.expanded { "▾" } else { "▸" }
            )
        } else {
            r#"<span class="tree-toggle-space"></span>"#.into()
        };
        let via = r
            .via
            .as_deref()
            .map(|v| format!("via {v}"))
            .unwrap_or_default();
        let cycle = if r.cycle {
            r#"<span class="tree-cycle" title="Already on this path">↻</span>"#
        } else {
            ""
        };
        html.push_str(&format!(
            r#"<div class="tree-row{sel}" role="treeitem" style="--depth:{}" title="{}" {}>{toggle}<span class="tree-id">{}</span><span class="tree-type">{}</span><span class="tree-name">{}</span>{cycle}</div>"#,
            r.depth,
            esc(&via),
            cmd("select_block", json!({ "id": b.id })),
            esc(&b.id),
            esc(&b.ty),
            esc(label(b)),
        ));
    }
    if truncated {
        html.push_str(&format!(
            r#"<div class="panel-notice">Tree truncated at {MAX_ROWS} rows / depth {MAX_DEPTH}.</div>"#
        ));
    }
    html.push_str("</div>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (ConceptFile, Registry) {
        let reg = Registry::with_core();
        let acf: ConceptFile = serde_json::from_value(json!({
            "schemaVersion": 1,
            "blocks": [
                { "id": "a", "type": "core.abstract", "links": { "children": ["b", "c"] } },
                { "id": "b", "type": "core.abstract", "links": { "children": ["d"] } },
                { "id": "c", "type": "core.abstract" },
                { "id": "d", "type": "core.abstract", "name": "<D>", "links": { "references": ["a"] } }
            ]
        }))
        .unwrap();
        (acf, reg)
    }

    #[test]
    fn collapsed_tree_shows_roots_only() {
        let (acf, reg) = fixture();
        let (r, t) = rows(&acf, &reg, &HashSet::new());
        assert!(!t);
        assert_eq!(
            r.iter().map(|x| x.block.as_str()).collect::<Vec<_>>(),
            ["a"]
        );
        assert!(r[0].has_children && !r[0].expanded);
    }

    #[test]
    fn reveal_expands_the_path_and_back_links_do_not_build_the_tree() {
        let (acf, reg) = fixture();
        let open: HashSet<String> = reveal(&acf, &reg, "d").into_iter().collect();
        let (r, _) = rows(&acf, &reg, &open);
        let ids: Vec<_> = r.iter().map(|x| (x.block.as_str(), x.depth)).collect();
        assert_eq!(ids, [("a", 0), ("b", 1), ("d", 2), ("c", 1)]);
        assert_eq!(r[2].via.as_deref(), Some("children"));
    }

    #[test]
    fn rendered_rows_escape_names_and_mark_selection() {
        let (acf, reg) = fixture();
        let open: HashSet<String> = reveal(&acf, &reg, "d").into_iter().collect();
        let (r, t) = rows(&acf, &reg, &open);
        let html = render(&acf, &r, t, Some("d"));
        assert!(html.contains("&lt;D&gt;"));
        assert!(html.contains(r#"class="tree-row selected""#));
        assert_eq!(html.matches("tree-row").count(), 4);
    }
}

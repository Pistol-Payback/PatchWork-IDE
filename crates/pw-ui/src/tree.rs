//! Concept Tree: Nif Kit's grouped Block Tree over an ACF.
//!
//! Rules (Nif Kit `groupedTree.ts`, `docs/contracts/block-graph.md`): one row per *occurrence*
//! (edge path + link label + slot), so a block reachable twice shows twice and each row expands
//! independently; forward links build the tree; cycle detection checks the ancestor path only;
//! depth ≤ [`MAX_DEPTH`], rows ≤ [`MAX_ROWS`], with truncation reported. In **Simple** mode,
//! blocks whose type is `concealInSimple` (Nif Kit `concealSupporting`) get no row: their
//! forward-link children stand in their place.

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

/// The children a row of `b` (occurrence `key`) shows: its forward-link children, except that
/// in Simple mode a concealed child is replaced by its own shown children (bounded by depth and
/// by the ancestor `path`). `(occurrence key, label, target)`.
fn shown_children(
    by_id: &HashMap<&str, &Block>,
    reg: &Registry,
    b: &Block,
    key: &str,
    simple: bool,
    path: &[String],
) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for (l, slot, t) in children(b, reg) {
        let k = child_key(key, l, slot, t);
        match by_id.get(t) {
            Some(c)
                if simple
                    && reg.conceals_in_simple(&c.ty)
                    && !path.iter().any(|p| p == t)
                    && path.len() < MAX_DEPTH =>
            {
                let mut deeper = path.to_vec();
                deeper.push(t.to_owned());
                out.extend(shown_children(by_id, reg, c, &k, simple, &deeper));
            }
            _ => out.push((k, l.to_owned(), t.to_owned())),
        }
    }
    out
}

/// Visible rows given the expanded occurrence keys; `simple` conceals `concealInSimple` types.
/// Returns `(rows, truncated)`.
pub fn rows(
    acf: &ConceptFile,
    reg: &Registry,
    expanded: &HashSet<String>,
    simple: bool,
) -> (Vec<TreeRow>, bool) {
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
        let kids = shown_children(&by_id, reg, b, &key, simple, &path);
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
            for (k, l, t) in kids.into_iter().rev() {
                stack.push(Pending {
                    key: k,
                    depth: depth + 1,
                    id: t,
                    via: Some(l),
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

/// Short type label: the type's title in Simple mode, the qualified id in Full mode.
fn type_label<'a>(reg: &'a Registry, ty: &'a str, full: bool) -> &'a str {
    if full {
        return ty;
    }
    reg.get(ty).map_or(ty, |t| t.decl.title.as_str())
}

/// The search box and Simple/Full toggle above the tree (Nif Kit tree header).
pub fn header(query: &str, full: bool) -> String {
    let mode = |label: &str, on: bool| {
        format!(
            r#"<button class="seg{}" {}>{label}</button>"#,
            if on == full { " active" } else { "" },
            cmd("tree_mode", json!({ "full": on }))
        )
    };
    format!(
        r#"<input class="search" placeholder="Search id, type or name" value="{}" data-input-cmd="tree_search"><div class="segmented">{}{}</div>"#,
        esc(query),
        mode("Simple", false),
        mode("Full", true)
    )
}

fn row_html(
    reg: &Registry,
    b: &Block,
    depth: usize,
    selected: bool,
    full: bool,
    toggle: &str,
    via: &str,
) -> String {
    let id = if full {
        format!(r#"<span class="tree-id">{}</span>"#, esc(&b.id))
    } else {
        String::new()
    };
    let dot = if selected {
        r#"<span class="tree-dot">●</span>"#
    } else {
        ""
    };
    format!(
        r#"<div class="tree-row{}" role="treeitem" style="--depth:{depth}" data-id="{}" title="{} · {}{}" {}>{toggle}{id}<span class="tree-type">{}</span><span class="tree-name">{}</span>{dot}</div>"#,
        if selected { " selected" } else { "" },
        esc(&b.id),
        esc(&b.id),
        esc(&b.ty),
        esc(via),
        cmd("select_block", json!({ "id": b.id })),
        esc(type_label(reg, &b.ty, full)),
        esc(label(b)),
    )
}

/// The tree under a file header row (`patchwork.acf · 34 blocks`).
pub fn render(
    acf: &ConceptFile,
    reg: &Registry,
    title: &str,
    rows: &[TreeRow],
    truncated: bool,
    selected: Option<&str>,
    full: bool,
) -> String {
    let by_id: HashMap<&str, &Block> = acf.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let mut html = format!(
        r#"<div class="tree" role="tree"><div class="tree-file"><span class="tree-file-name">{}</span><span class="tree-file-count">{} blocks</span></div>"#,
        esc(title),
        acf.blocks.len()
    );
    for r in rows {
        let Some(b) = by_id.get(r.block.as_str()) else {
            continue;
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
        let mut via = r
            .via
            .as_deref()
            .map(|v| format!(" · via {v}"))
            .unwrap_or_default();
        if r.cycle {
            via.push_str(" · already on this path");
        }
        html.push_str(&row_html(
            reg,
            b,
            r.depth + 1,
            selected == Some(r.block.as_str()),
            full,
            &toggle,
            &via,
        ));
    }
    if truncated {
        html.push_str(&format!(r#"<div class="panel-notice">Tree truncated at {MAX_ROWS} rows / depth {MAX_DEPTH}.</div>"#));
    }
    html.push_str("</div>");
    html
}

/// Nif Kit UniQuery-style search: `type:`, `name:`, `id:` terms (same key ORed, different keys
/// ANDed) plus free text matched against id, name and type. Case-insensitive.
pub fn search<'a>(acf: &'a ConceptFile, reg: &Registry, query: &str) -> Vec<&'a Block> {
    let mut keyed: Vec<(&str, Vec<String>)> = Vec::new();
    let mut free = Vec::new();
    for term in query.split_whitespace() {
        match term.split_once(':') {
            Some((k @ ("type" | "name" | "id"), v)) if !v.is_empty() => {
                let v = v.to_lowercase();
                match keyed.iter_mut().find(|(key, _)| *key == k) {
                    Some((_, vs)) => vs.push(v),
                    None => keyed.push((k, vec![v])),
                }
            }
            _ => free.push(term.to_lowercase()),
        }
    }
    acf.blocks
        .iter()
        .filter(|b| {
            let title = reg
                .get(&b.ty)
                .map_or("", |t| t.decl.title.as_str())
                .to_lowercase();
            let (id, ty, name) = (
                b.id.to_lowercase(),
                b.ty.to_lowercase(),
                label(b).to_lowercase(),
            );
            let keyed_ok = keyed.iter().all(|(k, vs)| {
                vs.iter().any(|v| match *k {
                    "type" => ty.contains(v) || title.contains(v),
                    "name" => name.contains(v),
                    _ => id.contains(v),
                })
            });
            let free_ok = free
                .iter()
                .all(|t| id.contains(t) || name.contains(t) || ty.contains(t) || title.contains(t));
            keyed_ok && free_ok
        })
        .take(MAX_ROWS)
        .collect()
}

pub fn render_results(
    reg: &Registry,
    hits: &[&Block],
    selected: Option<&str>,
    full: bool,
) -> String {
    if hits.is_empty() {
        return r#"<div class="panel-empty">No block matches the search.</div>"#.into();
    }
    let mut html = format!(
        r#"<div class="tree" role="tree"><div class="tree-file"><span class="tree-file-name">Search results</span><span class="tree-file-count">{} blocks</span></div>"#,
        hits.len()
    );
    for b in hits {
        html.push_str(&row_html(
            reg,
            b,
            1,
            selected == Some(b.id.as_str()),
            full,
            r#"<span class="tree-toggle-space"></span>"#,
            "",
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
        let (r, t) = rows(&acf, &reg, &HashSet::new(), false);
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
        let (r, _) = rows(&acf, &reg, &open, false);
        let ids: Vec<_> = r.iter().map(|x| (x.block.as_str(), x.depth)).collect();
        assert_eq!(ids, [("a", 0), ("b", 1), ("d", 2), ("c", 1)]);
        assert_eq!(r[2].via.as_deref(), Some("children"));
    }

    #[test]
    fn simple_mode_conceals_supporting_types_and_shows_their_children_in_place() {
        let pack: pw_core::registry::BlockPack = serde_json::from_value(json!({
            "namespace": "t",
            "types": [{ "id": "link", "title": "Link", "concealInSimple": true }]
        }))
        .unwrap();
        let (reg, diags) = Registry::build([("p".to_owned(), pack)]);
        assert!(diags.is_empty(), "{diags:?}");
        assert!(reg.conceals_in_simple("t.link"));
        // a → s (concealed) → e, and a block in two parents shows under both.
        let acf: ConceptFile = serde_json::from_value(json!({
            "schemaVersion": 1,
            "roots": ["a", "b"],
            "blocks": [
                { "id": "a", "type": "core.abstract", "links": { "children": ["s", "c"] } },
                { "id": "b", "type": "core.abstract", "links": { "children": ["s"] } },
                { "id": "s", "type": "t.link", "links": { "children": ["e"] } },
                { "id": "c", "type": "core.abstract" },
                { "id": "e", "type": "core.abstract" }
            ]
        }))
        .unwrap();
        let open: HashSet<String> = [
            "a".to_owned(),
            "b".to_owned(),
            "a/children#0>s".to_owned(),
            "b/children#0>s".to_owned(),
        ]
        .into();
        let ids = |simple: bool| -> Vec<(String, usize)> {
            rows(&acf, &reg, &open, simple)
                .0
                .into_iter()
                .map(|r| (r.block, r.depth))
                .collect()
        };
        let own = |v: &[(&str, usize)]| -> Vec<(String, usize)> {
            v.iter().map(|(s, d)| ((*s).to_owned(), *d)).collect()
        };
        assert_eq!(
            ids(false),
            own(&[
                ("a", 0),
                ("s", 1),
                ("e", 2),
                ("c", 1),
                ("b", 0),
                ("s", 1),
                ("e", 2)
            ])
        );
        assert_eq!(
            ids(true),
            own(&[("a", 0), ("e", 1), ("c", 1), ("b", 0), ("e", 1)])
        );
    }

    #[test]
    fn rendered_rows_escape_names_and_mark_selection() {
        let (acf, reg) = fixture();
        let open: HashSet<String> = reveal(&acf, &reg, "d").into_iter().collect();
        let (r, t) = rows(&acf, &reg, &open, false);
        let html = render(&acf, &reg, "x.acf", &r, t, Some("d"), false);
        assert!(html.contains("&lt;D&gt;"));
        assert!(html.contains(r#"class="tree-row selected""#));
        assert_eq!(html.matches("tree-row").count(), 4);
        assert!(html.contains("4 blocks") && html.contains("Abstract block"));
        assert!(!html.contains("tree-id"), "Simple mode hides ids");
        assert!(render(&acf, &reg, "x.acf", &r, t, None, true).contains("tree-id"));
    }

    #[test]
    fn search_uses_uniquery_terms() {
        let (acf, reg) = fixture();
        let ids = |q: &str| {
            search(&acf, &reg, q)
                .iter()
                .map(|b| b.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("<d>"), ["d"]);
        assert_eq!(ids("id:a id:c"), ["a", "c"]);
        assert_eq!(ids("type:abstract name:<D>"), ["d"]);
        assert!(ids("type:file").is_empty());
    }
}

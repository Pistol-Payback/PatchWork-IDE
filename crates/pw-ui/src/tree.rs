//! The tree surface of the right rail (Nif Kit's Block Tree look): the IDE's half of the panel
//! API (design `ide-canvas-and-acf-plugin.md` §3, phase C3). The active renderer fills it with
//! rows (`pw_render::panel::TreePanel`: occurrences with depth, label, kind, expandable); this
//! module only renders them, with the search box and the Simple / Full toggle. Building the rows
//! from a file is the renderer's (the Concept Tree is the `acf` plugin's).

use pw_render::panel::{TreePanel, TreeRow};
use serde_json::json;

use crate::{cmd, esc};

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

fn row_html(r: &TreeRow, selected: bool, full: bool, results: bool) -> String {
    let id = if full {
        format!(r#"<span class="tree-id">{}</span>"#, esc(&r.id))
    } else {
        String::new()
    };
    let dot = if selected {
        r#"<span class="tree-dot">●</span>"#
    } else {
        ""
    };
    let toggle = if r.expandable && !results {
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
    let kind = if full { &r.kind_id } else { &r.kind };
    format!(
        r#"<div class="tree-row{}" role="treeitem" style="--depth:{}" data-id="{}" title="{} · {}{}" {}>{toggle}{id}<span class="tree-type">{}</span><span class="tree-name">{}</span>{dot}</div>"#,
        if selected { " selected" } else { "" },
        r.depth + 1,
        esc(&r.id),
        esc(&r.id),
        esc(&r.kind_id),
        esc(&via),
        cmd("select_block", json!({ "id": r.id })),
        esc(kind),
        esc(&r.label),
    )
}

/// A tree panel under its heading (`patchwork.acf · 34 blocks`), or search results.
pub fn render(p: &TreePanel, selected: Option<&str>, full: bool) -> String {
    if p.results && p.rows.is_empty() {
        return r#"<div class="panel-empty">No block matches the search.</div>"#.into();
    }
    let mut html = format!(
        r#"<div class="tree" role="tree"><div class="tree-file"><span class="tree-file-name">{}</span><span class="tree-file-count">{} blocks</span></div>"#,
        esc(&p.title),
        p.count
    );
    for r in &p.rows {
        html.push_str(&row_html(
            r,
            selected == Some(r.id.as_str()),
            full,
            p.results,
        ));
    }
    if p.truncated {
        html.push_str(&format!(
            r#"<div class="panel-notice">Tree truncated at {} rows.</div>"#,
            pw_render::panel::MAX_ROWS
        ));
    }
    html.push_str("</div>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, depth: usize, label: &str) -> TreeRow {
        TreeRow {
            key: id.into(),
            depth,
            id: id.into(),
            label: label.into(),
            kind: "Abstract block".into(),
            kind_id: "core.abstract".into(),
            via: None,
            expandable: depth == 0,
            expanded: depth == 0,
            cycle: false,
        }
    }

    #[test]
    fn rendered_rows_escape_names_and_mark_selection() {
        let p = TreePanel {
            title: "x.acf".into(),
            count: 4,
            rows: vec![row("a", 0, "a"), row("d", 1, "<D>")],
            truncated: false,
            results: false,
        };
        let html = render(&p, Some("d"), false);
        assert!(html.contains("&lt;D&gt;"));
        assert!(html.contains(r#"class="tree-row selected""#));
        assert_eq!(html.matches("tree-row").count(), 2);
        assert!(html.contains("4 blocks") && html.contains("Abstract block"));
        assert!(html.contains("toggle_row"));
        assert!(!html.contains("tree-id"), "Simple mode hides ids");
        assert!(render(&p, None, true).contains("tree-id"));
        let empty = TreePanel {
            results: true,
            rows: vec![],
            ..p
        };
        assert!(render(&empty, None, false).contains("No block matches"));
    }
}

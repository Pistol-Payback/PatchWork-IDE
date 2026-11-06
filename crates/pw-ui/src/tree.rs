//! The tree surface of the right rail (Nif Kit's Block Tree look): the IDE's half of the panel
//! API (design `ide-canvas-and-acf-plugin.md` §3, phase C3). The active renderer fills it with
//! rows (`pw_render::panel::TreePanel`: occurrences with depth, label, kind, expandable); this
//! module only renders them, with the search box and the Simple / Full toggle. Building the rows
//! from a file is the renderer's (the Concept Tree is the `acf` plugin's).

use pw_render::panel::{TreePanel, TreeRow};
use serde_json::json;

use crate::{chips, cmd, count_pill, esc};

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
    r: &TreeRow,
    selected: bool,
    full: bool,
    results: bool,
    active: Option<&str>,
) -> String {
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
    let glance = if r.hint.is_empty() {
        String::new()
    } else {
        format!("\n{}", r.hint)
    };
    let extras = format!(
        r#"<span class="tree-chips">{}</span>{}"#,
        chips(&r.chips, active),
        count_pill(r.count, &r.count_hint)
    );
    format!(
        r#"<div class="tree-row{}" role="treeitem" style="--depth:{}" data-id="{}" title="{} · {}{}{}" {}>{toggle}{id}<span class="tree-type">{}</span><span class="tree-name">{}</span>{extras}{dot}</div>"#,
        if selected { " selected" } else { "" },
        r.depth + 1,
        esc(&r.id),
        esc(&r.id),
        esc(&r.kind_id),
        esc(&via),
        esc(&glance),
        crate::block_link(&r.id),
        esc(kind),
        esc(&r.label),
    )
}

/// A tree panel under its heading (`patchwork.acf · 34 blocks`) and its legend, or search
/// results. `active`: the label it's filtered by.
pub fn render(p: &TreePanel, selected: Option<&str>, full: bool, active: Option<&str>) -> String {
    let legend = if p.legend.is_empty() {
        String::new()
    } else {
        format!(
            r#"<div class="tree-legend">{}</div>"#,
            chips(&p.legend, active)
        )
    };
    if p.results && p.rows.is_empty() {
        return format!(r#"{legend}<div class="panel-empty">No block matches the search.</div>"#);
    }
    let mut html = format!(
        r#"<div class="tree" role="tree"><div class="tree-file"><span class="tree-file-name">{}</span><span class="tree-file-count">{} blocks</span></div>{legend}"#,
        esc(&p.title),
        p.count
    );
    for r in &p.rows {
        html.push_str(&row_html(
            r,
            selected == Some(r.id.as_str()),
            full,
            p.results,
            active,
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
            chips: vec![],
            count: 0,
            count_hint: String::new(),
            hint: String::new(),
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
            legend: vec![],
        };
        let html = render(&p, Some("d"), false, None);
        assert!(html.contains("&lt;D&gt;"));
        assert!(html.contains(r#"class="tree-row selected""#));
        assert_eq!(html.matches("tree-row").count(), 2);
        assert!(
            html.contains(&crate::block_menu("d")),
            "a row has its block's menu"
        );
        assert!(html.contains("4 blocks") && html.contains("Abstract block"));
        assert!(html.contains("toggle_row"));
        assert!(!html.contains("tree-id"), "Simple mode hides ids");
        assert!(render(&p, None, true, None).contains("tree-id"));
        let empty = TreePanel {
            results: true,
            rows: vec![],
            ..p
        };
        assert!(render(&empty, None, false, None).contains("No block matches"));
    }

    #[test]
    fn rows_show_their_tags_and_count_and_a_legend_filters() {
        use pw_render::panel::{Chip, ChipStyle};
        let tag = Chip {
            text: "partial".into(),
            color: Some("#336699".into()),
            filter: Some("tag.partial".into()),
            ..Chip::default()
        };
        let role = Chip {
            text: "later".into(),
            style: ChipStyle::Role,
            color: Some("url(x);".into()),
            ..Chip::default()
        };
        let mut r = row("a", 0, "A");
        r.chips = vec![tag.clone(), role];
        r.count = 3;
        r.count_hint = "3 open here".into();
        r.hint = "What it is".into();
        let p = TreePanel {
            title: "x.acf".into(),
            count: 1,
            rows: vec![r],
            truncated: false,
            results: false,
            legend: vec![Chip {
                count: Some(8),
                ..tag
            }],
        };
        let html = render(&p, None, false, Some("tag.partial"));
        assert!(html.contains("tree-legend"));
        assert!(html.contains(r#"style="--chip:#336699""#));
        assert!(html.contains(r#"class="chip role" title="""#), "{html}");
        assert!(!html.contains("url(x)"), "only a colour reaches the style");
        assert!(html.contains(r#"<span class="count-pill" title="3 open here">3</span>"#));
        assert!(html.contains("chip label active"));
        assert!(html.contains("tag_filter"));
        assert!(html.contains("What it is"), "the glance is the tooltip");
    }
}

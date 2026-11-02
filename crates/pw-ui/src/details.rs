//! Block Details: Nif Kit's shared inspector (`packages/ui/src/blockDetails.ts`,
//! `detailsLinks.ts`). Sections with counts, one link per row, `None` for an empty slot.
//!
//! The IDE's half of the panel API (design `ide-canvas-and-acf-plugin.md` §3, phase C3): the
//! active renderer fills the block's own sections (`pw_render::panel::DetailsPanel`: identity,
//! fields, slots, link groups — the `acf` plugin's content); this module renders them and the
//! tabs the IDE adds itself:
//!
//! - **Details** — identity, the host's actions for it (e.g. blocking a Stitch), its fields and
//!   its single-target slots.
//! - **Connections** — the renderer's link groups, both ways.
//! - **Calls**, **Changes**, **Errors** — only when the host has them for this block.
//! - **Scripts**.

use std::collections::BTreeMap;

use pw_render::panel::{DetailsPanel, Entry, GroupRow, LinkGroup};
use serde_json::{json, Value};

use crate::{cmd, esc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    Connections,
    #[default]
    Details,
    /// Live activity: recent code changes attributed to this block (live-activity design).
    Changes,
    /// Run findings and statistics (ADR 0008).
    Errors,
    /// A Stitch's calls in code, both directions between its two Systems (View Definition).
    Calls,
    Scripts,
}

impl Tab {
    pub fn parse(s: &str) -> Option<Tab> {
        match s {
            "connections" => Some(Tab::Connections),
            "details" => Some(Tab::Details),
            "changes" => Some(Tab::Changes),
            "errors" => Some(Tab::Errors),
            "calls" => Some(Tab::Calls),
            "scripts" => Some(Tab::Scripts),
            _ => None,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Tab::Connections => "connections",
            Tab::Details => "details",
            Tab::Changes => "changes",
            Tab::Errors => "errors",
            Tab::Calls => "calls",
            Tab::Scripts => "scripts",
        }
    }
}

/// What the host adds to a block's inspector. Tabs whose content is `None` are not shown.
#[derive(Debug, Clone, Copy, Default)]
pub struct Extras<'a> {
    /// Actions on this block (HTML sections), at the top of Details.
    pub actions: &'a str,
    /// A Stitch's calls in code.
    pub calls: Option<&'a str>,
    /// `(count, html)` of recent changes attributed to the block.
    pub changes: Option<(usize, &'a str)>,
    /// `(count, html)` of run findings.
    pub errors: Option<(usize, &'a str)>,
    /// Open groups and filters in Connections.
    pub links: LinkState<'a>,
}

/// One link value: `Name · Type`, the same identity every Connections row shows; the name
/// selects the block.
fn link_value(e: &Entry) -> String {
    if e.missing {
        return format!(
            r#"<span class="link missing">{} <span class="link-type">· missing</span></span>"#,
            esc(&e.id)
        );
    }
    format!(
        r#"<button class="link" title="{}" {}><span class="link-name">{}</span><span class="link-type">· {}</span></button>"#,
        esc(&e.id),
        cmd("select_block", json!({ "id": e.id })),
        esc(&e.label),
        esc(&e.kind)
    )
}

/// Lucide `chevron-down`, rotated when collapsed (Nif Kit's inline disclosure).
const CHEVRON: &str = r#"<svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="m6 9 6 6 6-6"/></svg>"#;

const NONE: &str = r#"<span class="none">None</span>"#;

fn row(key: &str, hint: &str, value: &str) -> String {
    format!(
        r#"<div class="kv-row"><div class="kv-k" title="{}">{}</div><div class="kv-v">{value}</div></div>"#,
        esc(hint),
        esc(key)
    )
}

fn section(title: &str, count: Option<usize>, body: &str) -> String {
    let n = count
        .filter(|n| *n > 0)
        .map(|n| format!(r#"<span class="sec-n">{n}</span>"#))
        .unwrap_or_default();
    format!(
        r#"<div class="sec"><div class="sec-h">{}{n}</div>{body}</div>"#,
        esc(title)
    )
}

fn field_value(v: &Value) -> String {
    match v {
        Value::String(s) => esc(s),
        Value::Array(a) if a.iter().all(Value::is_string) => a
            .iter()
            .filter_map(Value::as_str)
            .map(|s| format!(r#"<div class="mono">{}</div>"#, esc(s)))
            .collect(),
        other => format!(r#"<span class="mono">{}</span>"#, esc(&other.to_string())),
    }
}

/// The inspector for the renderer's sections `d` (`None`: nothing selected, or the renderer has
/// no details for it).
pub fn render(d: Option<&DetailsPanel>, tab: Tab, x: &Extras) -> String {
    let Some(d) = d else {
        return r#"<div class="panel-empty">Select a block to inspect its details.</div>"#.into();
    };
    let tab = match tab {
        Tab::Calls if x.calls.is_none() => Tab::Details,
        Tab::Changes if x.changes.is_none() => Tab::Details,
        Tab::Errors if x.errors.is_none() => Tab::Details,
        t => t,
    };
    let counted = |title: &str, n: usize| {
        if n == 0 {
            title.to_owned()
        } else {
            format!("{title} · {n}")
        }
    };
    let mut tabs = vec![];
    if x.calls.is_some() {
        tabs.push((Tab::Calls, "Calls".to_owned()));
    }
    tabs.extend([
        (Tab::Details, "Details".to_owned()),
        (Tab::Connections, "Connections".to_owned()),
    ]);
    if let Some((n, _)) = x.changes {
        tabs.push((Tab::Changes, counted("Changes", n)));
    }
    if let Some((n, _)) = x.errors {
        tabs.push((Tab::Errors, counted("Errors", n)));
    }
    tabs.push((Tab::Scripts, "Scripts".to_owned()));
    let tabs: String = tabs
        .iter()
        .map(|(t, title)| {
            format!(
                r#"<button class="details-tab{}" {}>{}</button>"#,
                if *t == tab { " active" } else { "" },
                cmd("details_tab", json!({ "tab": t.id() })),
                esc(title)
            )
        })
        .collect();
    let body = match tab {
        Tab::Details => details_tab(d, x.actions),
        Tab::Connections => connections_tab(d, &x.links),
        Tab::Calls => x.calls.unwrap_or_default().to_owned(),
        Tab::Changes => x.changes.map(|(_, h)| h.to_owned()).unwrap_or_default(),
        Tab::Errors => x.errors.map(|(_, h)| h.to_owned()).unwrap_or_default(),
        Tab::Scripts => r#"<div class="panel-notice">PatchScript actions scoped to this block type appear here once <code>pw-script</code> lands.</div>"#.into(),
    };
    // The tab row is the panel's header (Nif Kit): no title bar above it.
    format!(
        r#"<div class="details" title="{}"><div class="details-tabs">{tabs}</div><div class="details-body">{body}</div></div>"#,
        esc(&format!("{} · {} · {}", d.label, d.kind_id, d.id)),
    )
}

/// The block itself: identity, actions, fields and set single-target slots.
fn details_tab(d: &DetailsPanel, actions: &str) -> String {
    let mut html = section(
        "Identity",
        None,
        &[
            row("Name", "Display name", &esc(&d.label)),
            row("Type", &d.kind_id, &esc(&d.kind)),
            row(
                "ID",
                "Stable id in the ACF",
                &format!(r#"<span class="mono">{}</span>"#, esc(&d.id)),
            ),
        ]
        .concat(),
    );
    html.push_str(actions);
    let rows: String = d
        .fields
        .iter()
        .map(|f| {
            row(
                &f.name,
                &f.hint,
                &f.value
                    .as_ref()
                    .map_or_else(|| NONE.to_owned(), field_value),
            )
        })
        .collect();
    if !rows.is_empty() {
        html.push_str(&section("Fields", Some(d.field_count), &rows));
    }
    let rows: String = d
        .slots
        .iter()
        .map(|s| row(&s.name, &s.hint, &link_value(&s.target)))
        .collect();
    if !rows.is_empty() {
        html.push_str(&section("Slots", None, &rows));
    }
    html
}

/// Open / closed link groups and inline rows, and per-group filters, kept by the host (Nif Kit
/// keeps them per inspector). Keys are group keys and inline row keys.
#[derive(Debug, Clone, Copy, Default)]
pub struct LinkState<'a> {
    /// Keys whose open state the user flipped from its default.
    pub toggled: Option<&'a std::collections::HashSet<String>>,
    /// Filter text per group key (UniQuery terms, as in the tree search): shown in the filter
    /// box; the renderer applies it.
    pub filters: Option<&'a BTreeMap<String, String>>,
    /// What an open inline row shows, by its view key, when the host has something better than
    /// the target's values (a Stitch: its functions with View Definition).
    pub bodies: Option<&'a BTreeMap<String, String>>,
    /// Hover actions on an inline row, by view key (e.g. block this Stitch).
    pub actions: Option<&'a BTreeMap<String, String>>,
    /// An inline row's title, by view key, when the host can say more than its name (a
    /// Stitch's direction: `CLI → Isolation`).
    pub titles: Option<&'a BTreeMap<String, String>>,
    /// How a block is drawn as a row in any list, by id, when the host has a richer form than
    /// `name · type` (an Endpoint: its function declaration linking to its definition).
    pub rows: Option<&'a BTreeMap<String, String>>,
}

impl LinkState<'_> {
    fn open(&self, key: &str, default: bool) -> bool {
        default != self.toggled.is_some_and(|t| t.contains(key))
    }

    fn filter(&self, key: &str) -> &str {
        self.filters
            .and_then(|f| f.get(key))
            .map_or("", String::as_str)
    }
}

/// A DOM id for a group body, so a filter can patch just its rows.
pub fn group_dom_id(key: &str) -> String {
    let safe: String = key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("lg-{safe}")
}

/// One row: the linked entry with its far ends, and how it links here (`tag`).
fn link_row(r: &GroupRow) -> String {
    let ends: String = r
        .entry
        .ends
        .iter()
        .map(|(l, n)| format!(r#"<span class="end">{} <b>{}</b></span>"#, esc(l), esc(n)))
        .collect();
    format!(
        r#"<div class="rel-row"><div class="rel-main">{}{}</div><div class="rel-ends">{ends}</div></div>"#,
        link_value(&r.entry),
        r.tag
            .as_deref()
            .map(|t| format!(r#"<span class="rel-tag">{}</span>"#, esc(t)))
            .unwrap_or_default()
    )
}

/// An inline row (Nif Kit's Extra Data entry): a disclosure, the linked entry, and when open its
/// id and values — or the host's body for it (a Stitch's functions).
fn inline_row(r: &GroupRow, group: &str, links: &LinkState) -> String {
    let e = &r.entry;
    let view = r.view.as_str();
    let key = format!("{group}#{}", e.id);
    let open = links.open(&key, false);
    let identity = if e.missing {
        format!(r#"<span class="inline-name missing">{}</span>"#, esc(&e.id))
    } else {
        format!(
            r#"<button class="inline-name" title="{}" {}>{}</button><span class="inline-type"> · {}</span>"#,
            esc(&e.id),
            cmd("select_block", json!({ "id": e.id })),
            esc(links
                .titles
                .and_then(|t| t.get(view))
                .map_or(e.label.as_str(), String::as_str)),
            esc(&e.kind)
        )
    };
    let head = format!(
        r#"<div class="inline-head" role="button" aria-expanded="{open}" {}><span class="inline-chevron">{}</span><span class="inline-identity">{identity}</span><span class="inline-actions">{}</span></div>"#,
        cmd("details_toggle", json!({ "key": key })),
        CHEVRON,
        links
            .actions
            .and_then(|a| a.get(view))
            .map_or("", String::as_str)
    );
    let body = if open && !e.missing {
        let values: String = e
            .values
            .iter()
            .map(|(k, v)| {
                format!(
                    r#"<div class="inline-value">{} = {}</div>"#,
                    esc(k),
                    field_value(v)
                )
            })
            .collect();
        let content = match links.bodies.and_then(|b| b.get(view)) {
            Some(html) => html.clone(),
            None => format!(
                r#"<div class="inline-id"><span>ID</span><input class="inline-id-input" value="{}" readonly></div>{}"#,
                esc(&e.id),
                if values.is_empty() {
                    String::new()
                } else {
                    format!(
                        r#"<div class="inline-values"><span>Value</span><div>{values}</div></div>"#
                    )
                }
            ),
        };
        format!(r#"<div class="inline-body">{content}</div>"#)
    } else {
        String::new()
    };
    format!(
        r#"<div class="inline-entry{}">{head}{body}</div>"#,
        if open { " open" } else { "" }
    )
}

/// A group's rows (already filtered by the renderer).
fn group_rows(g: &LinkGroup, links: &LinkState) -> String {
    if g.total == 0 {
        return format!(r#"<div class="rel-row">{NONE}</div>"#);
    }
    if g.rows.is_empty() {
        return r#"<div class="rel-row"><span class="none">No matching links.</span></div>"#.into();
    }
    g.rows
        .iter()
        .map(|r| {
            if g.inline {
                inline_row(r, &g.key, links)
            } else {
                match links.rows.and_then(|x| x.get(r.entry.id.as_str())) {
                    Some(html) => html.clone(),
                    None => link_row(r),
                }
            }
        })
        .collect()
}

/// A collapsible link group (Nif Kit `nk-links__group`): disclosure, title, count and a filter.
fn group_html(g: &LinkGroup, links: &LinkState) -> String {
    let open = links.open(&g.key, g.open);
    let filter = if g.total > 1 {
        format!(
            r#"<input class="lg-filter" type="search" placeholder="Search" aria-label="Filter {}" value="{}" data-input-cmd="details_filter" data-args="{}">"#,
            esc(&g.title),
            esc(links.filter(&g.key)),
            esc(&json!({ "key": g.key }).to_string())
        )
    } else {
        String::new()
    };
    let body = if open {
        format!(
            r#"<div class="lg-body" id="{}">{}</div>"#,
            group_dom_id(&g.key),
            group_rows(g, links)
        )
    } else {
        String::new()
    };
    format!(
        r#"<div class="lg{}"><div class="lg-head"><button class="lg-toggle" {} aria-expanded="{open}"><span class="lg-twisty">{}</span><span class="lg-title">{}</span><span class="lg-count">{}</span></button>{filter}</div>{body}</div>"#,
        if open { " open" } else { "" },
        cmd("details_toggle", json!({ "key": g.key })),
        if open { "▾" } else { "▸" },
        esc(&g.title),
        g.total
    )
}

/// The renderer's link groups as collapsible groups (Nif Kit's Connections).
fn connections_tab(d: &DetailsPanel, links: &LinkState) -> String {
    if d.groups.iter().all(|g| g.total == 0) {
        return r#"<div class="panel-empty">This block has no links, and none point at it.</div>"#
            .into();
    }
    d.groups
        .iter()
        .filter(|g| g.total > 0)
        .map(|g| group_html(g, links))
        .collect()
}

/// The rows of group `key`, for patching after a filter change (`(dom id, html)`).
pub fn group_body(d: &DetailsPanel, links: &LinkState, key: &str) -> Option<(String, String)> {
    d.groups
        .iter()
        .find(|g| g.key == key)
        .map(|g| (group_dom_id(key), group_rows(g, links)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pw_render::panel::{Field, Slot};

    fn entry(id: &str, label: &str, kind: &str) -> Entry {
        Entry {
            id: id.into(),
            label: label.into(),
            kind: kind.into(),
            missing: false,
            ends: vec![],
            values: vec![("Summary".into(), json!("calls"))],
        }
    }

    fn panel() -> DetailsPanel {
        let r = |id: &str, label: &str, tag: Option<&str>| GroupRow {
            entry: entry(id, label, "Stitch"),
            tag: tag.map(str::to_owned),
            view: id.into(),
        };
        DetailsPanel {
            id: "x".into(),
            label: "<X>".into(),
            kind: "System".into(),
            kind_id: "a.sys".into(),
            fields: vec![
                Field {
                    name: "Path".into(),
                    hint: String::new(),
                    value: Some(json!("src/main.rs")),
                },
                Field {
                    name: "Kind".into(),
                    hint: String::new(),
                    value: None,
                },
            ],
            field_count: 1,
            slots: vec![Slot {
                name: "Owner".into(),
                hint: String::new(),
                target: entry("o", "Owner sys", "System"),
            }],
            groups: vec![
                LinkGroup {
                    key: "out:stitches".into(),
                    title: "Stitches".into(),
                    open: true,
                    inline: true,
                    total: 2,
                    rows: vec![r("s1", "X ↔ Y", None), r("s2", "X ↔ Z", None)],
                },
                LinkGroup {
                    key: "in".into(),
                    title: "Referenced By".into(),
                    open: true,
                    inline: false,
                    total: 1,
                    rows: vec![r("w", "W", Some("Referenced by"))],
                },
            ],
        }
    }

    #[test]
    fn details_show_identity_actions_fields_and_slots() {
        let p = panel();
        let x = Extras {
            actions: r#"<div class="sec">ACTION</div>"#,
            ..Extras::default()
        };
        let html = render(Some(&p), Tab::Details, &x);
        assert!(html.contains("src/main.rs") && html.contains("&lt;X&gt;"));
        assert!(html.contains(">ID<") && html.contains("ACTION"));
        assert!(
            html.contains(r#"<span class="none">None</span>"#),
            "unset shows None"
        );
        assert!(html.contains("Owner sys") && !html.contains("X ↔ Y"));
        assert!(render(None, Tab::Details, &x).contains("Select a block"));
    }

    #[test]
    fn inline_rows_expand_in_place_and_groups_close_and_patch() {
        let p = panel();
        let html = render(Some(&p), Tab::Connections, &Extras::default());
        assert!(html.contains(">Stitches<") && html.contains("inline-head"));
        assert!(!html.contains("inline-body"));
        assert!(html.contains(r#"<span class="rel-tag">Referenced by</span>"#));
        let open: std::collections::HashSet<String> = ["out:stitches#s1".to_owned()].into();
        let x = Extras {
            links: LinkState {
                toggled: Some(&open),
                ..LinkState::default()
            },
            ..Extras::default()
        };
        let html = render(Some(&p), Tab::Connections, &x);
        assert!(html.contains("inline-body") && html.contains("Summary = calls"));
        let bodies: BTreeMap<String, String> = [("s1".to_owned(), "FUNCTIONS".to_owned())].into();
        let links = LinkState {
            toggled: Some(&open),
            bodies: Some(&bodies),
            ..LinkState::default()
        };
        let html = render(
            Some(&p),
            Tab::Connections,
            &Extras {
                links,
                ..Extras::default()
            },
        );
        assert!(html.contains("FUNCTIONS") && !html.contains("Summary = calls"));
        // Closing a group hides its rows; its count stays.
        let closed: std::collections::HashSet<String> = ["in".to_owned()].into();
        let html = render(
            Some(&p),
            Tab::Connections,
            &Extras {
                links: LinkState {
                    toggled: Some(&closed),
                    ..LinkState::default()
                },
                ..Extras::default()
            },
        );
        assert!(html.contains(">Referenced By<") && !html.contains(">W<"));
        let (dom, rows) = group_body(&p, &LinkState::default(), "out:stitches").unwrap();
        assert_eq!(dom, group_dom_id("out:stitches"));
        assert!(rows.contains("X ↔ Z"));
    }

    #[test]
    fn host_tabs_appear_only_with_content() {
        let p = panel();
        let none = render(Some(&p), Tab::Changes, &Extras::default());
        assert!(!none.contains(">Changes") && none.contains(r#"details-tab active" data-cmd="details_tab" data-args="{&quot;tab&quot;:&quot;details&quot;}"#));
        let x = Extras {
            changes: Some((2, "CHANGED")),
            ..Extras::default()
        };
        let html = render(Some(&p), Tab::Changes, &x);
        assert!(html.contains(">Changes · 2<") && html.contains("CHANGED"));
    }
}

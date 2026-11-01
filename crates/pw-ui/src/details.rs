//! Block Details: Nif Kit's shared inspector (`packages/ui/src/blockDetails.ts`,
//! `detailsLinks.ts`). Sections with counts, one link per row, `None` for an empty slot.
//!
//! - **Details** — the block itself: identity, the host's actions for it (e.g. blocking a
//!   Stitch), its fields and its single-target slots (e.g. a Stitch's owner and caller).
//! - **Connections** — every link, both ways: outgoing multi-target links one section per
//!   link, then the blocks linking here one section per link. The render profile's `related`
//!   / `relatedIncoming` links come first.
//! - **Calls**, **Changes**, **Errors** — only when the host has them for this block.
//! - **Scripts**.

use std::collections::BTreeMap;

use pw_core::acf::{Block, ConceptFile};
use pw_core::registry::{Cardinality, LinkDecl, Registry};
use pw_render::scene::Related;
use serde_json::{json, Value};

use crate::{cmd, esc, label};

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
    /// The render profile's related links: listed first in Connections.
    pub related: Option<&'a Related>,
    /// Actions on this block (HTML sections), at the top of Details.
    pub actions: &'a str,
    /// A Stitch's calls in code.
    pub calls: Option<&'a str>,
    /// `(count, html)` of recent changes attributed to the block.
    pub changes: Option<(usize, &'a str)>,
    /// `(count, html)` of run findings.
    pub errors: Option<(usize, &'a str)>,
}

/// `ownedStitches` → `Owned stitches`.
pub fn humanize(label: &str) -> String {
    let mut s = String::new();
    for (i, c) in label.chars().enumerate() {
        if i == 0 {
            s.extend(c.to_uppercase());
        } else if c.is_uppercase() {
            s.push(' ');
            s.extend(c.to_lowercase());
        } else {
            s.push(c);
        }
    }
    s
}

fn type_title<'a>(reg: &'a Registry, ty: &'a str) -> &'a str {
    reg.get(ty).map_or(ty, |t| t.decl.title.as_str())
}

fn find<'a>(acf: &'a ConceptFile, id: &str) -> Option<&'a Block> {
    acf.blocks.iter().find(|b| b.id == id)
}

/// One link value: icon, name, type title (Nif Kit `#7 BSShaderPPLightingProperty` row).
fn link_value(acf: &ConceptFile, reg: &Registry, id: &str) -> String {
    match find(acf, id) {
        Some(b) => format!(
            r#"<button class="link" title="{}" {}><span class="link-ic">{}</span><span class="link-name">{}</span><span class="link-type">{}</span></button>"#,
            esc(&b.id),
            cmd("select_block", json!({ "id": b.id })),
            crate::icons::icon(crate::icons::Icon::Link, 14),
            esc(label(b)),
            esc(type_title(reg, &b.ty))
        ),
        None => format!(
            r#"<span class="link missing"><span class="link-ic">{}</span>{} <span class="link-type">missing</span></span>"#,
            crate::icons::icon(crate::icons::Icon::Link, 14),
            esc(id)
        ),
    }
}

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

pub fn render(
    acf: &ConceptFile,
    reg: &Registry,
    selected: Option<&str>,
    tab: Tab,
    x: &Extras,
) -> String {
    let Some(b) = selected.and_then(|id| find(acf, id)) else {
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
        Tab::Details => details_tab(acf, reg, b, x.actions),
        Tab::Connections => connections_tab(acf, reg, b, x.related),
        Tab::Calls => x.calls.unwrap_or_default().to_owned(),
        Tab::Changes => x.changes.map(|(_, h)| h.to_owned()).unwrap_or_default(),
        Tab::Errors => x.errors.map(|(_, h)| h.to_owned()).unwrap_or_default(),
        Tab::Scripts => r#"<div class="panel-notice">PatchScript actions scoped to this block type appear here once <code>pw-script</code> lands.</div>"#.into(),
    };
    // The tab row is the panel's header (Nif Kit): no title bar above it.
    format!(
        r#"<div class="details" title="{}"><div class="details-tabs">{tabs}</div><div class="details-body">{body}</div></div>"#,
        esc(&format!("{} · {} · {}", label(b), b.ty, b.id)),
    )
}

/// Whether `l` is declared by a built-in `core.*` ancestor of `ty` (children / references on
/// every block): left out while empty, as noise.
fn from_core(reg: &Registry, ty: &str, l: &LinkDecl) -> bool {
    reg.ancestry(ty)
        .iter()
        .filter(|t| t.starts_with("core."))
        .any(|t| {
            reg.get(t)
                .is_some_and(|rt| rt.decl.links.iter().any(|d| d.label == l.label))
        })
}

/// The block itself: identity, actions, fields and single-target slots.
fn details_tab(acf: &ConceptFile, reg: &Registry, b: &Block, actions: &str) -> String {
    let mut html = section(
        "Identity",
        None,
        &[
            row("Name", "Display name", &esc(label(b))),
            row("Type", &b.ty, &esc(type_title(reg, &b.ty))),
            row(
                "ID",
                "Stable id in the ACF",
                &format!(r#"<span class="mono">{}</span>"#, esc(&b.id)),
            ),
        ]
        .concat(),
    );
    html.push_str(actions);
    let declared = reg.fields(&b.ty);
    let mut rows = String::new();
    for f in &declared {
        let v = b
            .fields
            .get(&f.name)
            .map_or_else(|| NONE.to_owned(), field_value);
        rows.push_str(&row(&humanize(&f.name), &f.description, &v));
    }
    for (k, v) in b
        .fields
        .iter()
        .filter(|(k, _)| !declared.iter().any(|f| &f.name == *k))
    {
        rows.push_str(&row(
            &humanize(k),
            "Not declared by the type (open fields)",
            &field_value(v),
        ));
    }
    if !rows.is_empty() {
        html.push_str(&section("Fields", Some(b.fields.len()), &rows));
    }
    // Single slots (Nif Kit's fixed slots): links holding one block, e.g. a Stitch's ends.
    let rows: String = reg
        .links(&b.ty)
        .into_iter()
        .filter(|l| l.cardinality == Cardinality::One)
        .map(|l| {
            let v = b
                .links
                .get(&l.label)
                .and_then(|t| t.first())
                .map_or_else(|| NONE.to_owned(), |t| link_value(acf, reg, t));
            row(
                &humanize(&l.label),
                &format!("{} · {:?} · {:?}", l.kind, l.role, l.delete),
                &v,
            )
        })
        .collect();
    if !rows.is_empty() {
        html.push_str(&section("Slots", None, &rows));
    }
    html
}

/// The far ends of a linked block, e.g. a Stitch's `owner` and `caller` other than `here`.
fn ends(acf: &ConceptFile, reg: &Registry, b: &Block, here: &str) -> String {
    reg.links(&b.ty)
        .into_iter()
        .filter(|l| l.cardinality == Cardinality::One)
        .filter_map(|l| {
            let t = b.links.get(&l.label)?.first()?;
            (t != here).then(|| {
                let name = find(acf, t).map_or(t.as_str(), label);
                format!(
                    r#"<span class="end">{} <b>{}</b></span>"#,
                    esc(&l.label),
                    esc(name)
                )
            })
        })
        .collect()
}

/// One row per linked block, with its other ends (a Stitch's caller and owner).
fn link_rows(acf: &ConceptFile, reg: &Registry, ids: &[String], here: &str) -> String {
    if ids.is_empty() {
        return format!(r#"<div class="rel-row">{NONE}</div>"#);
    }
    ids.iter()
        .map(|id| {
            let ends = find(acf, id)
                .map(|o| ends(acf, reg, o, here))
                .unwrap_or_default();
            format!(
                r#"<div class="rel-row">{}<div class="rel-ends">{ends}</div></div>"#,
                link_value(acf, reg, id)
            )
        })
        .collect()
}

/// Every link, both ways: outgoing multi-target links, then the blocks linking here, each one
/// section per link label, the profile's related links first.
fn connections_tab(
    acf: &ConceptFile,
    reg: &Registry,
    b: &Block,
    related: Option<&Related>,
) -> String {
    let first = |label: &str, list: Option<Vec<&str>>| {
        list.and_then(|l| l.iter().position(|x| *x == label))
            .unwrap_or(usize::MAX)
    };
    let mut html = String::new();
    // Outgoing.
    let mut out: Vec<&LinkDecl> = reg
        .links(&b.ty)
        .into_iter()
        .filter(|l| l.cardinality != Cardinality::One)
        .filter(|l| {
            b.links.get(&l.label).is_some_and(|t| !t.is_empty()) || !from_core(reg, &b.ty, l)
        })
        .collect();
    out.sort_by_key(|l| {
        first(
            &l.label,
            related.map(|r| r.outgoing.iter().map(|(l, _)| l.as_str()).collect()),
        )
    });
    for l in out {
        let ids = b.links.get(&l.label).cloned().unwrap_or_default();
        html.push_str(&section(
            &humanize(&l.label),
            Some(ids.len()),
            &link_rows(acf, reg, &ids, &b.id),
        ));
    }
    // Incoming, bounded by the file.
    let mut incoming: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for o in &acf.blocks {
        for (l, targets) in &o.links {
            if targets.contains(&b.id) {
                incoming.entry(l).or_default().push(o.id.clone());
            }
        }
    }
    let mut incoming: Vec<(&str, Vec<String>)> = incoming.into_iter().collect();
    incoming.sort_by_key(|(l, _)| {
        first(
            l,
            related.map(|r| r.incoming.iter().map(|(l, _)| l.as_str()).collect()),
        )
    });
    for (l, from) in incoming {
        html.push_str(&section(
            &format!("{} of", humanize(l)),
            Some(from.len()),
            &link_rows(acf, reg, &from, &b.id),
        ));
    }
    if html.is_empty() {
        html.push_str(
            r#"<div class="panel-empty">This block has no links, and none point at it.</div>"#,
        );
    }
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
                { "id": "f", "type": "core.file", "name": "main.rs", "fields": { "path": "src/main.rs" } },
                { "id": "w", "type": "core.abstract", "links": { "references": ["f"] } }
            ]
        }))
        .unwrap();
        (acf, reg)
    }

    #[test]
    fn details_show_the_block_its_actions_and_fields_but_no_link_lists() {
        let (acf, reg) = fixture();
        let x = Extras {
            actions: r#"<div class="sec">ACTION</div>"#,
            ..Extras::default()
        };
        let html = render(&acf, &reg, Some("f"), Tab::Details, &x);
        assert!(html.contains("src/main.rs") && html.contains("main.rs"));
        assert!(html.contains(">ID<") && html.contains("ACTION"));
        assert!(
            html.contains(r#"<span class="none">None</span>"#),
            "unset declared field shows None"
        );
        let w = render(&acf, &reg, Some("w"), Tab::Details, &Extras::default());
        assert!(
            !w.contains("References") && !w.contains("link-name"),
            "multi-target links live in Connections"
        );
    }

    #[test]
    fn connections_list_links_both_ways() {
        let (acf, reg) = fixture();
        let w = render(&acf, &reg, Some("w"), Tab::Connections, &Extras::default());
        assert!(w.contains(">References<") && w.contains("main.rs"));
        assert!(
            !w.contains(">Children<"),
            "empty inherited core links are hidden"
        );
        let f = render(&acf, &reg, Some("f"), Tab::Connections, &Extras::default());
        assert!(f.contains(">References of<"), "{f}");
        assert!(
            render(&acf, &reg, None, Tab::Details, &Extras::default()).contains("Select a block")
        );
    }

    #[test]
    fn host_tabs_appear_only_with_content() {
        let (acf, reg) = fixture();
        let none = render(&acf, &reg, Some("f"), Tab::Changes, &Extras::default());
        assert!(!none.contains(">Changes") && none.contains(r#"details-tab active" data-cmd="details_tab" data-args="{&quot;tab&quot;:&quot;details&quot;}"#));
        let x = Extras {
            changes: Some((2, "CHANGED")),
            ..Extras::default()
        };
        let html = render(&acf, &reg, Some("f"), Tab::Changes, &x);
        assert!(html.contains(">Changes · 2<") && html.contains("CHANGED"));
    }
}

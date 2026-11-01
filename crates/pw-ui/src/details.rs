//! Block Details: Nif Kit's shared inspector. Sections with counts, one link per row, `None`
//! for an empty slot; tabs `Connections`, `Details`, the render profile's related tab (e.g.
//! `Stitches`) and `Scripts`.

use std::collections::BTreeMap;

use pw_core::acf::{Block, ConceptFile};
use pw_core::registry::{LinkDecl, Registry};
use pw_render::scene::Related;
use serde_json::{json, Value};

use crate::{cmd, esc, label};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    Connections,
    #[default]
    Details,
    Related,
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
            "related" => Some(Tab::Related),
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
            Tab::Related => "related",
            Tab::Errors => "errors",
            Tab::Calls => "calls",
            Tab::Scripts => "scripts",
        }
    }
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

/// Section title for a link kind.
fn kind_title(kind: &str) -> String {
    match kind {
        "child" => "Children".into(),
        "reference" => "References".into(),
        "stitch" => "Stitches".into(),
        "call" => "Calls".into(),
        "endpoint" => "Endpoints".into(),
        other => humanize(other),
    }
}

pub fn render(
    acf: &ConceptFile,
    reg: &Registry,
    selected: Option<&str>,
    tab: Tab,
    related: Option<&Related>,
    errors: Option<&(usize, String)>,
    calls: Option<&str>,
) -> String {
    let Some(b) = selected.and_then(|id| find(acf, id)) else {
        return r#"<div class="panel-empty">Select a block to inspect its details.</div>"#.into();
    };
    let tab = if (tab == Tab::Related && related.is_none())
        || (tab == Tab::Errors && errors.is_none())
        || (tab == Tab::Calls && calls.is_none())
    {
        Tab::Details
    } else {
        tab
    };
    let mut tabs = vec![];
    if calls.is_some() {
        tabs.push((Tab::Calls, "Calls".to_owned()));
    }
    tabs.extend([
        (Tab::Connections, "Connections".to_owned()),
        (Tab::Details, "Details".to_owned()),
    ]);
    if let Some(r) = related {
        tabs.push((Tab::Related, r.title.clone()));
    }
    if let Some((n, _)) = errors {
        tabs.push((
            Tab::Errors,
            if *n == 0 {
                "Errors".to_owned()
            } else {
                format!("Errors · {n}")
            },
        ));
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
        Tab::Details => details_tab(acf, reg, b),
        Tab::Calls => calls.unwrap_or_default().to_owned(),
        Tab::Related => related_tab(acf, reg, b, related.expect("checked above")),
        Tab::Connections => connections_tab(acf, reg, b),
        Tab::Errors => errors.map(|(_, body)| body.clone()).unwrap_or_default(),
        Tab::Scripts => r#"<div class="panel-notice">PatchScript actions scoped to this block type appear here once <code>pw-script</code> lands.</div>"#.into(),
    };
    // The tab row is the panel's header (Nif Kit): no title bar above it.
    format!(
        r#"<div class="details" title="{}"><div class="details-tabs">{tabs}</div><div class="details-body">{body}</div></div>"#,
        esc(&format!("{} · {} · {}", label(b), b.ty, b.id)),
    )
}

fn details_tab(acf: &ConceptFile, reg: &Registry, b: &Block) -> String {
    let mut html = String::new();
    // Fields.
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
        let set = b.fields.len();
        html.push_str(&section("Fields", Some(set), &rows));
    }
    // Links grouped by kind, in declaration order. Empty links inherited from the built-in
    // `core.*` types (children/references on every block) are omitted as noise.
    let mut groups: Vec<(String, Vec<&LinkDecl>)> = Vec::new();
    for l in reg.links(&b.ty) {
        let set = b.links.get(&l.label).is_some_and(|t| !t.is_empty());
        let from_core = reg
            .ancestry(&b.ty)
            .iter()
            .filter(|t| t.starts_with("core."))
            .any(|t| {
                reg.get(t)
                    .is_some_and(|rt| rt.decl.links.iter().any(|d| d.label == l.label))
            });
        if !set && from_core {
            continue;
        }
        let title = kind_title(&l.kind);
        match groups.iter_mut().find(|(t, _)| *t == title) {
            Some((_, ls)) => ls.push(l),
            None => groups.push((title, vec![l])),
        }
    }
    for (title, links) in groups {
        let mut rows = String::new();
        let mut count = 0;
        for l in links {
            let targets = b.links.get(&l.label).map(Vec::as_slice).unwrap_or(&[]);
            count += targets.len();
            let v = if targets.is_empty() {
                NONE.to_owned()
            } else {
                targets.iter().map(|t| link_value(acf, reg, t)).collect()
            };
            rows.push_str(&row(
                &humanize(&l.label),
                &format!("{} · {:?} · {:?}", l.kind, l.role, l.delete),
                &v,
            ));
        }
        html.push_str(&section(&title, Some(count), &rows));
    }
    if html.is_empty() {
        html.push_str(r#"<div class="panel-empty">This block has no fields or links.</div>"#);
    }
    html
}

/// The far ends of a related block, e.g. a Stitch's `owner` and `caller` other than `here`.
fn ends(acf: &ConceptFile, reg: &Registry, b: &Block, here: &str) -> String {
    reg.links(&b.ty)
        .into_iter()
        .filter(|l| l.cardinality == pw_core::registry::Cardinality::One)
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

fn related_tab(acf: &ConceptFile, reg: &Registry, b: &Block, r: &Related) -> String {
    let mut html = String::new();
    let groups = r.outgoing.iter().map(|(l, ids)| (humanize(l), ids)).chain(
        r.incoming
            .iter()
            .map(|(l, ids)| (format!("As {}", l.to_lowercase()), ids)),
    );
    for (title, ids) in groups {
        let rows: String = if ids.is_empty() {
            format!(r#"<div class="rel-row">{NONE}</div>"#)
        } else {
            ids.iter()
                .map(|id| {
                    let ends = find(acf, id)
                        .map(|o| ends(acf, reg, o, &b.id))
                        .unwrap_or_default();
                    format!(
                        r#"<div class="rel-row">{}<div class="rel-ends">{ends}</div></div>"#,
                        link_value(acf, reg, id)
                    )
                })
                .collect()
        };
        html.push_str(&section(&title, Some(ids.len()), &rows));
    }
    html
}

fn connections_tab(acf: &ConceptFile, reg: &Registry, b: &Block) -> String {
    let mut incoming: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for o in &acf.blocks {
        for (l, targets) in &o.links {
            if targets.contains(&b.id) {
                incoming.entry(l).or_default().push(&o.id);
            }
        }
    }
    if incoming.is_empty() {
        return r#"<div class="panel-empty">No block links to this one.</div>"#.into();
    }
    let total = incoming.values().map(Vec::len).sum();
    let rows: String = incoming
        .iter()
        .map(|(l, from)| {
            row(
                &humanize(l),
                "Blocks linking here through this link",
                &from
                    .iter()
                    .map(|id| link_value(acf, reg, id))
                    .collect::<String>(),
            )
        })
        .collect();
    section("Linked from", Some(total), &rows)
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
    fn details_show_fields_and_hide_empty_core_links() {
        let (acf, reg) = fixture();
        let html = render(&acf, &reg, Some("f"), Tab::Details, None, None, None);
        assert!(html.contains("src/main.rs") && html.contains("main.rs"));
        assert!(
            html.contains(r#"<span class="none">None</span>"#),
            "unset declared field shows None"
        );
        assert!(
            !html.contains(">Children<"),
            "empty inherited core links are hidden"
        );
        let w = render(&acf, &reg, Some("w"), Tab::Details, None, None, None);
        assert!(w.contains("References") && w.contains("link-name"));
    }

    #[test]
    fn related_tab_appears_only_with_related_blocks() {
        let (acf, reg) = fixture();
        let r = Related {
            title: "Stitches".into(),
            outgoing: vec![],
            incoming: vec![("references".into(), vec!["w".into()])],
        };
        let html = render(&acf, &reg, Some("f"), Tab::Related, Some(&r), None, None);
        assert!(html.contains(">Stitches<") && html.contains("As references"));
        let fallback = render(&acf, &reg, Some("f"), Tab::Related, None, None, None);
        assert!(!fallback.contains(">Stitches<") && fallback.contains("details-tab active"));
        let conn = render(&acf, &reg, Some("f"), Tab::Connections, None, None, None);
        assert!(conn.contains("Linked from"));
        assert!(render(&acf, &reg, None, Tab::Details, None, None, None).contains("Select a block"));
    }
}

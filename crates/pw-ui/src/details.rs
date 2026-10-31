//! Block Details: Nif Kit's shared inspector with its `block`, `scripts` and `connections` tabs.

use std::collections::BTreeMap;

use pw_core::acf::{Block, ConceptFile};
use pw_core::registry::Registry;
use serde_json::{json, Value};

use crate::{cmd, esc, label};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Block,
    Scripts,
    Connections,
}

impl Tab {
    pub fn parse(s: &str) -> Option<Tab> {
        match s {
            "block" => Some(Tab::Block),
            "scripts" => Some(Tab::Scripts),
            "connections" => Some(Tab::Connections),
            _ => None,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Tab::Block => "block",
            Tab::Scripts => "scripts",
            Tab::Connections => "connections",
        }
    }
}

fn chip(acf: &ConceptFile, id: &str) -> String {
    match acf.blocks.iter().find(|b| b.id == id) {
        Some(b) => format!(
            r#"<button class="chip" title="{} · {}" {}>{}</button>"#,
            esc(&b.id),
            esc(&b.ty),
            cmd("select_block", json!({ "id": b.id })),
            esc(label(b))
        ),
        None => format!(
            r#"<span class="chip missing" title="Missing block">{}</span>"#,
            esc(id)
        ),
    }
}

fn value(v: &Value) -> String {
    match v {
        Value::String(s) => esc(s),
        Value::Array(a) if a.iter().all(Value::is_string) => a
            .iter()
            .filter_map(Value::as_str)
            .map(|s| format!(r#"<span class="value-item">{}</span>"#, esc(s)))
            .collect(),
        other => format!("<code>{}</code>", esc(&other.to_string())),
    }
}

pub fn render(acf: &ConceptFile, reg: &Registry, selected: Option<&str>, tab: Tab) -> String {
    let Some(b) = selected.and_then(|id| acf.blocks.iter().find(|b| b.id == id)) else {
        return r#"<div class="panel-empty">Select a block to inspect its details.</div>"#.into();
    };
    let tabs: String = [Tab::Block, Tab::Scripts, Tab::Connections]
        .iter()
        .map(|t| {
            format!(
                r#"<button class="details-tab{}" {}>{}</button>"#,
                if *t == tab { " active" } else { "" },
                cmd("details_tab", json!({ "tab": t.id() })),
                t.id()
            )
        })
        .collect();
    let title = reg
        .get(&b.ty)
        .map_or(b.ty.as_str(), |t| t.decl.title.as_str());
    let body = match tab {
        Tab::Block => block_tab(acf, reg, b),
        Tab::Scripts => r#"<div class="panel-notice">PatchScript actions scoped to this block type appear here once <code>pw-script</code> lands.</div>"#.into(),
        Tab::Connections => connections_tab(acf, b),
    };
    format!(
        r#"<div class="details"><div class="details-head"><div class="details-name">{}</div><div class="details-meta">{} · <code>{}</code> · <code>{}</code></div></div><div class="details-tabs">{tabs}</div><div class="details-body">{body}</div></div>"#,
        esc(label(b)),
        esc(title),
        esc(&b.ty),
        esc(&b.id)
    )
}

fn block_tab(acf: &ConceptFile, reg: &Registry, b: &Block) -> String {
    let mut html = String::from(r#"<table class="kv">"#);
    let declared = reg.fields(&b.ty);
    for f in &declared {
        let v = b
            .fields
            .get(&f.name)
            .map_or_else(|| r#"<span class="dim">—</span>"#.to_owned(), value);
        html.push_str(&format!(
            r#"<tr><th title="{}">{}</th><td>{v}</td></tr>"#,
            esc(&f.description),
            esc(&f.name)
        ));
    }
    for (k, v) in b
        .fields
        .iter()
        .filter(|(k, _)| !declared.iter().any(|f| &f.name == *k))
    {
        html.push_str(&format!(
            r#"<tr><th>{} <span class="dim">(open)</span></th><td>{}</td></tr>"#,
            esc(k),
            value(v)
        ));
    }
    html.push_str("</table>");
    let links = reg.links(&b.ty);
    if !links.is_empty() {
        html.push_str(r#"<div class="section-title">Links</div><table class="kv">"#);
        for l in links {
            let targets = b.links.get(&l.label).map(Vec::as_slice).unwrap_or(&[]);
            let cell = if targets.is_empty() {
                r#"<span class="dim">—</span>"#.to_owned()
            } else {
                targets.iter().map(|t| chip(acf, t)).collect()
            };
            html.push_str(&format!(
                r#"<tr><th title="{} · {:?} · {:?}">{}</th><td>{cell}</td></tr>"#,
                esc(&l.kind),
                l.role,
                l.delete,
                esc(&l.label)
            ));
        }
        html.push_str("</table>");
    }
    html
}

fn connections_tab(acf: &ConceptFile, b: &Block) -> String {
    let mut incoming: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for o in &acf.blocks {
        for (label, targets) in &o.links {
            if targets.contains(&b.id) {
                incoming.entry(label).or_default().push(&o.id);
            }
        }
    }
    if incoming.is_empty() {
        return r#"<div class="panel-empty">No block links to this one.</div>"#.into();
    }
    let mut html = String::from(r#"<table class="kv">"#);
    for (label, from) in incoming {
        let chips: String = from.iter().map(|id| chip(acf, id)).collect();
        html.push_str(&format!(
            r#"<tr><th>{} ←</th><td>{chips}</td></tr>"#,
            esc(label)
        ));
    }
    html.push_str("</table>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_show_fields_links_and_incoming() {
        let reg = Registry::with_core();
        let acf: ConceptFile = serde_json::from_value(json!({
            "schemaVersion": 1,
            "blocks": [
                { "id": "f", "type": "core.file", "name": "main.rs", "fields": { "path": "src/main.rs" } },
                { "id": "w", "type": "core.abstract", "links": { "references": ["f"] } }
            ]
        }))
        .unwrap();
        let block = render(&acf, &reg, Some("f"), Tab::Block);
        assert!(block.contains("src/main.rs") && block.contains("main.rs"));
        let conn = render(&acf, &reg, Some("f"), Tab::Connections);
        assert!(conn.contains("references ←"));
        assert!(render(&acf, &reg, None, Tab::Block).contains("Select a block"));
    }
}

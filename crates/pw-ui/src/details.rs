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
use pw_plugins::render::Related;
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
    /// Open groups and filters in Connections.
    pub links: LinkState<'a>,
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

/// One link value: `Name · Type` (Nif Kit's `#7 BSShaderPPLightingProperty` row), the same
/// identity every Connections row shows; the name selects the block.
fn link_value(acf: &ConceptFile, reg: &Registry, id: &str) -> String {
    match find(acf, id) {
        Some(b) => format!(
            r#"<button class="link" title="{}" {}><span class="link-name">{}</span><span class="link-type">· {}</span></button>"#,
            esc(&b.id),
            cmd("select_block", json!({ "id": b.id })),
            esc(label(b)),
            esc(type_title(reg, &b.ty))
        ),
        None => format!(
            r#"<span class="link missing">{} <span class="link-type">· missing</span></span>"#,
            esc(id)
        ),
    }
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
        Tab::Connections => connections_tab(acf, reg, b, x.related, &x.links),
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
    // Single slots (Nif Kit's fixed slots): links holding one block. Unset ones are left out,
    // like empty Connections groups.
    let rows: String = reg
        .links(&b.ty)
        .into_iter()
        .filter(|l| l.cardinality == Cardinality::One)
        .filter_map(|l| {
            let t = b.links.get(&l.label).and_then(|t| t.first())?;
            let v = link_value(acf, reg, t);
            Some(row(
                &humanize(&l.label),
                &format!("{} · {:?} · {:?}", l.kind, l.role, l.delete),
                &v,
            ))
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

/// Open / closed link groups and inline rows, and per-group filters, kept by the host (Nif Kit
/// keeps them per inspector). Keys are [`Group::key`]s and inline row keys.
#[derive(Debug, Clone, Copy, Default)]
pub struct LinkState<'a> {
    /// Keys whose open state the user flipped from its default.
    pub toggled: Option<&'a std::collections::HashSet<String>>,
    /// Filter text per group key (UniQuery terms, as in the Concept Tree search).
    pub filters: Option<&'a BTreeMap<String, String>>,
    /// What an open inline row shows, by target id, when the host has something better than
    /// the target's values (a Stitch: its functions with View Definition).
    pub bodies: Option<&'a BTreeMap<String, String>>,
    /// Hover actions on an inline row, by target id (e.g. block this Stitch).
    pub actions: Option<&'a BTreeMap<String, String>>,
    /// An inline row's title, by target id, when the host can say more than its name (a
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

/// One link group in Connections (Nif Kit `LinkGroup`): an outgoing link, or the blocks
/// linking here through one link.
struct Group {
    key: String,
    title: String,
    ids: Vec<String>,
    /// The link shows its targets inline, expandable in place (`inline`, Nif Kit Extra Data).
    inline: bool,
    /// Open unless the user closed it.
    open: bool,
    /// Per row, how it links here (`Parent`, `In groups`): the Referenced By group's tags.
    tags: Vec<String>,
    /// Per row, the key the host's views (bodies, titles, actions) are stored under: a
    /// crossing's direction (`<stitch>@<calling System>`) in Calling / Callers, else the id.
    views: Vec<String>,
}

/// The link groups of `b`: outgoing multi-target links (the profile's related links first),
/// then one **Referenced By** group (Nif Kit) of the blocks linking here, each tagged with the
/// link's name from this side. `prefix` namespaces nested groups.
fn groups(
    acf: &ConceptFile,
    reg: &Registry,
    b: &Block,
    related: Option<&Related>,
    prefix: &str,
) -> Vec<Group> {
    let first = |label: &str, list: Option<Vec<&str>>| {
        list.and_then(|l| l.iter().position(|x| *x == label))
            .unwrap_or(usize::MAX)
    };
    let mut out_links: Vec<&LinkDecl> = reg
        .links(&b.ty)
        .into_iter()
        .filter(|l| l.cardinality != Cardinality::One)
        .filter(|l| {
            b.links.get(&l.label).is_some_and(|t| !t.is_empty()) || !from_core(reg, &b.ty, l)
        })
        .collect();
    let rel_out = || related.map(|r| r.outgoing.iter().map(|(l, _)| l.as_str()).collect());
    out_links.sort_by_key(|l| first(&l.label, rel_out()));
    let dirs = pw_isolate::crossings(acf, reg);
    let mut gs: Vec<Group> = Vec::new();
    for l in out_links {
        let ids = b.links.get(&l.label).cloned().unwrap_or_default();
        // The profile's related groups (and inline ones) start open; a type the profile says
        // nothing about (a Stitch, an Endpoint) opens them all — it has only a few.
        let open = prefix.is_empty()
            && (related.is_none() || l.inline || first(&l.label, rel_out()) != usize::MAX);
        let crossing = ids
            .iter()
            .any(|t| find(acf, t).is_some_and(|x| reg.crossing(&x.ty).is_some()));
        if l.inline && crossing {
            // A link to crossings (a System's Stitches) splits by direction: the ones this
            // block calls through, and the ones others call it through. A two-way crossing is
            // in both; one with no direction yet is under Calling.
            let mut calling = (vec![], vec![]);
            let mut callers = (vec![], vec![]);
            for t in &ids {
                let out = dirs.iter().find(|(s, _, c, _)| s == t && c == &b.id);
                let inc = dirs.iter().find(|(s, p, _, _)| s == t && p == &b.id);
                if let Some((s, _, c, _)) = out {
                    calling.0.push(t.clone());
                    calling.1.push(pw_isolate::direction_key(s, c));
                }
                if let Some((s, _, c, _)) = inc {
                    callers.0.push(t.clone());
                    callers.1.push(pw_isolate::direction_key(s, c));
                }
                if out.is_none() && inc.is_none() {
                    calling.0.push(t.clone());
                    calling.1.push(t.clone());
                }
            }
            for (part, title, (ids, views)) in [
                ("calling", "Calling", calling),
                ("callers", "Callers", callers),
            ] {
                gs.push(Group {
                    key: format!("{prefix}out:{}:{part}", l.label),
                    title: title.to_owned(),
                    ids,
                    inline: prefix.is_empty(),
                    open,
                    tags: vec![],
                    views,
                });
            }
            continue;
        }
        gs.push(Group {
            key: format!("{prefix}out:{}", l.label),
            title: humanize(&l.label),
            views: ids.clone(),
            ids,
            inline: l.inline && prefix.is_empty(),
            open,
            tags: vec![],
        });
    }
    // Incoming (Nif Kit's single Referenced By list): every block linking here, tagged with the
    // link's name from this side (`incoming` in the block pack: `Parent`, `In groups`), the
    // profile's related links first. A block an outgoing group already lists (a Stitch's
    // Systems, which also list it) says nothing new and is left out.
    let listed: std::collections::HashSet<&String> = gs.iter().flat_map(|g| &g.ids).collect();
    let rel_in = || related.map(|r| r.incoming.iter().map(|(l, _)| l.as_str()).collect());
    let mut refs: Vec<(usize, String, String)> = Vec::new();
    for o in &acf.blocks {
        for (l, targets) in &o.links {
            if targets.contains(&b.id) && !listed.contains(&o.id) {
                let tag = reg
                    .link(&o.ty, l)
                    .and_then(|d| d.incoming.clone())
                    .unwrap_or_else(|| humanize(l));
                if !refs.iter().any(|(_, id, t)| id == &o.id && t == &tag) {
                    refs.push((first(l, rel_in()), o.id.clone(), tag));
                }
            }
        }
    }
    refs.sort_by_key(|(rank, _, _)| *rank);
    if !refs.is_empty() {
        gs.push(Group {
            key: format!("{prefix}in"),
            title: "Referenced By".to_owned(),
            open: prefix.is_empty()
                && (related.is_none() || refs.iter().any(|(rank, _, _)| *rank != usize::MAX)),
            ids: refs.iter().map(|(_, id, _)| id.clone()).collect(),
            views: refs.iter().map(|(_, id, _)| id.clone()).collect(),
            inline: false,
            tags: refs.into_iter().map(|(_, _, t)| t).collect(),
        });
    }
    gs
}

/// A DOM id for a group body, so a filter can patch just its rows.
pub fn group_dom_id(key: &str) -> String {
    let safe: String = key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("lg-{safe}")
}

/// One row: the linked block with its far ends (a Stitch's two Systems), and how it links
/// here when it is a Referenced By row (`tag`).
fn link_row(acf: &ConceptFile, reg: &Registry, id: &str, here: &str, tag: Option<&str>) -> String {
    let ends = find(acf, id)
        .map(|o| ends(acf, reg, o, here))
        .unwrap_or_default();
    format!(
        r#"<div class="rel-row"><div class="rel-main">{}{}</div><div class="rel-ends">{ends}</div></div>"#,
        link_value(acf, reg, id),
        tag.map(|t| format!(r#"<span class="rel-tag">{}</span>"#, esc(t)))
            .unwrap_or_default()
    )
}

/// An inline row (Nif Kit's Extra Data entry): a disclosure, the linked block, and when open its
/// id and what matters about it — the host's body for it (a Stitch's functions), else its
/// values.
fn inline_row(
    acf: &ConceptFile,
    reg: &Registry,
    id: &str,
    view: &str,
    group: &str,
    links: &LinkState,
) -> String {
    let key = format!("{group}#{id}");
    let open = links.open(&key, false);
    // Nif Kit's Extra Data header: the whole row toggles; a chevron, then the identity
    // `Title · Type` (the title selects the block), hover actions on the right. The host's
    // title, body and actions are looked up by the row's `view` (its direction).
    let identity = match find(acf, id) {
        Some(o) => format!(
            r#"<button class="inline-name" title="{}" {}>{}</button><span class="inline-type"> · {}</span>"#,
            esc(&o.id),
            cmd("select_block", json!({ "id": o.id })),
            esc(links
                .titles
                .and_then(|t| t.get(view))
                .map_or(label(o), String::as_str)),
            esc(type_title(reg, &o.ty))
        ),
        None => format!(r#"<span class="inline-name missing">{}</span>"#, esc(id)),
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
    let body = match find(acf, id).filter(|_| open) {
        Some(o) => {
            let values: String = o
                .fields
                .iter()
                .map(|(k, v)| {
                    format!(
                        r#"<div class="inline-value">{} = {}</div>"#,
                        esc(&humanize(k)),
                        field_value(v)
                    )
                })
                .collect();
            // The host's body (a Stitch's functions) is all that matters; otherwise the
            // block's ID and values, as Nif Kit shows Extra Data.
            let content = match links.bodies.and_then(|b| b.get(view)) {
                Some(html) => html.clone(),
                None => format!(
                    r#"<div class="inline-id"><span>ID</span><input class="inline-id-input" value="{}" readonly></div>{}"#,
                    esc(&o.id),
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
        }
        None => String::new(),
    };
    format!(
        r#"<div class="inline-entry{}">{head}{body}</div>"#,
        if open { " open" } else { "" }
    )
}

/// A group's rows under its filter.
fn group_rows(
    acf: &ConceptFile,
    reg: &Registry,
    here: &str,
    g: &Group,
    links: &LinkState,
) -> String {
    let query = links.filter(&g.key);
    let shown: Vec<(usize, &String)> = if query.trim().is_empty() {
        g.ids.iter().enumerate().collect()
    } else {
        let hits: std::collections::HashSet<&str> = crate::tree::search(acf, reg, query)
            .into_iter()
            .map(|b| b.id.as_str())
            .collect();
        g.ids
            .iter()
            .enumerate()
            .filter(|(_, i)| hits.contains(i.as_str()))
            .collect()
    };
    if g.ids.is_empty() {
        return format!(r#"<div class="rel-row">{NONE}</div>"#);
    }
    if shown.is_empty() {
        return r#"<div class="rel-row"><span class="none">No matching links.</span></div>"#.into();
    }
    shown
        .into_iter()
        .map(|(n, id)| {
            if g.inline {
                let view = g.views.get(n).map_or(id.as_str(), String::as_str);
                inline_row(acf, reg, id, view, &g.key, links)
            } else {
                match links.rows.and_then(|r| r.get(id.as_str())) {
                    Some(row) => row.clone(),
                    None => link_row(acf, reg, id, here, g.tags.get(n).map(String::as_str)),
                }
            }
        })
        .collect()
}

/// A collapsible link group (Nif Kit `nk-links__group`): disclosure, title, count and a filter.
fn group_html(
    acf: &ConceptFile,
    reg: &Registry,
    here: &str,
    g: &Group,
    links: &LinkState,
) -> String {
    let open = links.open(&g.key, g.open);
    let filter = if g.ids.len() > 1 {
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
            group_rows(acf, reg, here, g, links)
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
        g.ids.len()
    )
}

/// Every link, both ways, as collapsible groups (Nif Kit's Connections): outgoing links, then
/// the blocks linking here; the profile's related links first and open; links a plugin marks
/// `inline` (e.g. a System's Stitches) expand in place.
fn connections_tab(
    acf: &ConceptFile,
    reg: &Registry,
    b: &Block,
    related: Option<&Related>,
    links: &LinkState,
) -> String {
    let gs = groups(acf, reg, b, related, "");
    if gs.iter().all(|g| g.ids.is_empty()) {
        return r#"<div class="panel-empty">This block has no links, and none point at it.</div>"#
            .into();
    }
    // Empty groups are left out: nothing to open.
    gs.iter()
        .filter(|g| !g.ids.is_empty())
        .map(|g| group_html(acf, reg, &b.id, g, links))
        .collect()
}

/// The rows of group `key` of `selected`'s Connections, for patching after a filter change
/// (`(dom id, html)`).
pub fn group_body(
    acf: &ConceptFile,
    reg: &Registry,
    selected: &str,
    related: Option<&Related>,
    links: &LinkState,
    key: &str,
) -> Option<(String, String)> {
    let b = find(acf, selected)?;
    groups(acf, reg, b, related, "")
        .iter()
        .find(|g| g.key == key)
        .map(|g| (group_dom_id(key), group_rows(acf, reg, &b.id, g, links)))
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
    fn inline_links_expand_in_place_and_groups_filter() {
        let pack: pw_core::registry::BlockPack = serde_json::from_value(json!({
            "namespace": "a",
            "types": [
                { "id": "sys", "title": "System", "links": [
                    { "label": "stitches", "kind": "stitch", "targets": ["a.st"], "role": "forward", "delete": "back", "inline": true } ] },
                { "id": "st", "title": "Stitch", "fields": [{ "name": "summary", "type": "string" }], "links": [
                    { "label": "systems", "kind": "side", "targets": ["a.sys"], "role": "back", "delete": "back" } ] }
            ]
        }))
        .unwrap();
        let (reg, diags) = Registry::build([("p".to_owned(), pack)]);
        assert!(diags.is_empty(), "{diags:?}");
        let acf: ConceptFile = serde_json::from_value(json!({ "schemaVersion": 1, "blocks": [
            { "id": "x", "type": "a.sys", "links": { "stitches": ["s1", "s2"] } },
            { "id": "y", "type": "a.sys", "links": { "stitches": ["s1"] } },
            { "id": "s1", "type": "a.st", "name": "X ↔ Y", "fields": { "summary": "calls" }, "links": { "systems": ["x", "y"] } },
            { "id": "s2", "type": "a.st", "name": "X ↔ Z", "links": { "systems": ["x"] } }
        ] }))
        .unwrap();
        // An inline group is open; its rows expand in place.
        let html = render(&acf, &reg, Some("x"), Tab::Connections, &Extras::default());
        assert!(
            html.contains(">Stitches<")
                && html.contains("X ↔ Y")
                && html.contains("inline-head")
                && html.contains("inline-chevron")
        );
        assert!(!html.contains("inline-body"));
        let open: std::collections::HashSet<String> = ["out:stitches#s1".to_owned()].into();
        let filters: BTreeMap<String, String> =
            [("out:stitches".to_owned(), "name:z".to_owned())].into();
        let links = LinkState {
            toggled: Some(&open),
            ..LinkState::default()
        };
        let x = Extras {
            links,
            ..Extras::default()
        };
        let html = render(&acf, &reg, Some("x"), Tab::Connections, &x);
        assert!(html.contains("inline-body") && html.contains(r#"value="s1""#));
        assert!(
            html.contains("Summary = calls"),
            "values, without nested Connections"
        );
        assert!(!html.contains(">Systems<"));
        // The host's body replaces the values (a Stitch: its functions).
        let bodies: BTreeMap<String, String> = [("s1".to_owned(), "FUNCTIONS".to_owned())].into();
        let x = Extras {
            links: LinkState {
                toggled: Some(&open),
                bodies: Some(&bodies),
                ..LinkState::default()
            },
            ..Extras::default()
        };
        let html = render(&acf, &reg, Some("x"), Tab::Connections, &x);
        assert!(html.contains("FUNCTIONS") && !html.contains("Summary = calls"));
        // A filter narrows one group; its rows can be patched alone.
        let links = LinkState {
            toggled: Some(&open),
            filters: Some(&filters),
            ..LinkState::default()
        };
        let (dom, rows) = group_body(&acf, &reg, "x", None, &links, "out:stitches").unwrap();
        assert_eq!(dom, group_dom_id("out:stitches"));
        assert!(rows.contains("X ↔ Z") && !rows.contains("X ↔ Y"));
    }

    #[test]
    fn connections_list_links_both_ways() {
        let (acf, reg) = fixture();
        // A type the render profile says nothing about opens its groups; closing one hides
        // its rows (the count stays).
        let w = render(&acf, &reg, Some("w"), Tab::Connections, &Extras::default());
        assert!(w.contains(">References<") && w.contains("main.rs"));
        assert!(
            w.contains(r#"<span class="link-type">· File</span>"#),
            "Name · Type"
        );
        let open: std::collections::HashSet<String> = ["out:references".to_owned()].into();
        let x = Extras {
            links: LinkState {
                toggled: Some(&open),
                ..LinkState::default()
            },
            ..Extras::default()
        };
        let w = render(&acf, &reg, Some("w"), Tab::Connections, &x);
        assert!(
            w.contains(">References<") && !w.contains("main.rs"),
            "closed"
        );
        assert!(
            !w.contains(">Children<"),
            "empty inherited core links are hidden"
        );
        let f = render(&acf, &reg, Some("f"), Tab::Connections, &Extras::default());
        // One Referenced By list (Nif Kit), each row tagged with the link's name from this side.
        assert!(
            f.contains(">Referenced By<")
                && f.contains(r#"<span class="rel-tag">Referenced by</span>"#),
            "{f}"
        );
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

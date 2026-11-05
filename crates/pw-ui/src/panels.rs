//! Smaller panes: left-rail tools (block types, render profiles), Plugins tab, the render
//! window's Information bar and the status bar.

use pw_core::acf::ConceptFile;
use pw_plugins::render::Admission;
use pw_plugins::Loaded;
use pw_render::canvas::ViewInfo;
use serde_json::json;

use crate::{cmd, esc, label};

/// Left rail → Block types: every registered type with its ancestry.
pub fn block_types(loaded: &Loaded) -> String {
    let mut html = String::from(r#"<div class="list">"#);
    for t in loaded.registry.types() {
        let parent = loaded
            .registry
            .ancestry(&t.id)
            .get(1)
            .copied()
            .unwrap_or("—");
        html.push_str(&format!(
            r#"<div class="list-row" title="{}"><span class="list-main">{}</span><span class="list-sub">{} · extends {}</span></div>"#,
            esc(&t.decl.description),
            esc(&t.id),
            esc(&t.plugin),
            esc(parent)
        ));
    }
    html.push_str("</div>");
    html
}

/// Left rail → Render profiles: admission for the open ACF; clicking one switches to it.
pub fn render_profiles(admissions: &[Admission], active: Option<&str>) -> String {
    if admissions.is_empty() {
        return r#"<div class="panel-empty">Open an ACF to see which render profiles admit it.</div>"#.into();
    }
    let mut html = String::from(r#"<div class="list">"#);
    for a in admissions {
        let on = if active == Some(a.profile.as_str()) {
            " active"
        } else {
            ""
        };
        let attrs = if a.admits == "full" {
            cmd("set_profile", json!({ "id": a.profile }))
        } else {
            String::new()
        };
        html.push_str(&format!(
            r#"<div class="list-row{on}{}" {attrs}><span class="list-main">{}</span><span class="list-sub">{} · {}{}</span></div>"#,
            if a.admits == "full" { "" } else { " disabled" },
            esc(&a.profile),
            esc(&a.plugin),
            a.admits,
            a.reason.as_deref().map(|r| format!(" · {}", esc(r))).unwrap_or_default()
        ));
    }
    html.push_str("</div>");
    html
}

/// Plugins tab: each plugin with its block types, render profiles and diagnostics.
pub fn plugins(loaded: &Loaded) -> String {
    let mut html = String::from(r#"<div class="plugins">"#);
    for p in &loaded.plugins {
        let types: Vec<_> = loaded
            .registry
            .types()
            .filter(|t| t.plugin == p.manifest.id)
            .map(|t| esc(&t.id))
            .collect();
        let profiles: Vec<_> = loaded
            .profiles
            .iter()
            .filter(|r| r.plugin == p.manifest.id)
            .map(|r| esc(&r.id))
            .collect();
        html.push_str(&format!(
            r#"<div class="plugin-card"><div class="plugin-title">{} <span class="dim">{} · v{}</span></div><div class="plugin-desc">{}</div><div class="plugin-meta"><b>Block types</b> {}</div><div class="plugin-meta"><b>Render profiles</b> {}</div></div>"#,
            esc(&p.manifest.title),
            esc(&p.manifest.id),
            esc(&p.manifest.version),
            esc(&p.manifest.description),
            if types.is_empty() { "—".into() } else { types.join(", ") },
            if profiles.is_empty() { "—".into() } else { profiles.join(", ") },
        ));
    }
    for d in &loaded.diagnostics {
        html.push_str(&format!(
            r#"<div class="diag"><code>{}</code> {} — {}</div>"#,
            esc(d.rule),
            esc(&d.subject),
            esc(&d.message)
        ));
    }
    html.push_str("</div>");
    html
}

/// Render window → Information bar: breadcrumb (clickable), counts, the profile and selection.
/// `view`: what the active renderer says it shows.
pub fn info(
    acf: Option<&ConceptFile>,
    reg: &pw_core::registry::Registry,
    view: Option<&ViewInfo>,
    profile: &str,
    selected: Option<&str>,
) -> String {
    let (Some(acf), Some(scene)) = (acf, view) else {
        return "Open an ACF from the explorer to render it. · Click to select, double-click to enter, Backspace to go up, wheel to zoom, drag to pan.".into();
    };
    let name = |id: &str| {
        let said = scene.labels.iter().find(|(i, _)| i == id);
        said.map(|(_, l)| l.as_str())
            .or_else(|| acf.blocks.iter().find(|b| b.id == id).map(label))
            .unwrap_or(id)
            .to_owned()
    };
    let mut crumbs = vec![format!(
        r#"<button class="crumb" {}>Top</button>"#,
        cmd("set_focus", json!({ "id": null }))
    )];
    for id in &scene.breadcrumb {
        crumbs.push(format!(
            r#"<button class="crumb" {}>{}</button>"#,
            cmd("set_focus", json!({ "id": id })),
            esc(&name(id))
        ));
    }
    let sel = selected
        .and_then(|id| acf.blocks.iter().find(|b| b.id == id))
        .map(|b| {
            format!(
                " · selected <b>{}</b> <span class=\"dim\">{}</span>",
                esc(label(b)),
                esc(reg.label(b))
            )
        })
        .unwrap_or_default();
    format!(
        r#"<span class="crumbs">{}</span> · {} nodes · {} edges · <span class="dim">{}</span>{sel}"#,
        crumbs.join(r#"<span class="crumb-sep">›</span>"#),
        scene.nodes.len(),
        scene.links.len(),
        esc(profile)
    )
}

/// The Ready button (ADR 0023 decision 9): what's waiting to be sent, else where the last request
/// stands.
pub fn ready_trigger(pending: usize, state: Option<&str>) -> String {
    let count = |n: usize| format!(r#"<span class="nt-count">{n}</span>"#);
    match (pending, state) {
        (0, Some("sent")) => "Sent".to_owned(),
        (0, Some("taken")) => "Taken".to_owned(),
        (0, Some("answered")) => "Answered".to_owned(),
        (0, _) => "Ready".to_owned(),
        (n, _) => format!("Ready {}", count(n)),
    }
}

/// A line on what Ready would send and who has the last request.
pub fn ready_status(pending: usize, state: Option<(&str, Option<&str>)>) -> String {
    let waiting = match pending {
        0 => "Nothing new to send: a note still reaches the AI.".to_owned(),
        1 => "1 pending proposal to send.".to_owned(),
        n => format!("{n} pending proposals to send."),
    };
    let last = match state {
        Some(("sent", _)) => " Your last request is waiting for a session.".to_owned(),
        Some(("taken", who)) => {
            format!(
                " {} has your last request.",
                esc(who.unwrap_or("A session"))
            )
        }
        Some(("answered", _)) => " Your last request is answered, in its proposals.".to_owned(),
        _ => String::new(),
    };
    waiting + &last
}

/// The note and Send: rendered apart from the trigger, so a poll never clears what's being typed.
pub fn ready_form() -> String {
    format!(
        r#"<textarea class="input ready-note" rows="3" maxlength="4096" placeholder="What you'd like done (optional)" aria-label="Note for the AI" data-input-cmd="ready_note" data-args="{{}}"></textarea><button class="ready-send" {}>Send to the AI</button>"#,
        cmd("ready_send", json!({}))
    )
}

pub fn status(path: Option<&std::path::Path>, problems: usize) -> String {
    let doc = path.map_or_else(|| "No active ACF".to_owned(), |p| esc(&p.to_string_lossy()));
    let warn = if problems > 0 {
        format!(r#" · <span class="warn">{problems} problems</span>"#)
    } else {
        String::new()
    };
    format!("{doc}{warn}")
}

/// Rows a Warnings group lists; the rest are counted (Nif Kit `MAX_GROUP_ITEMS`).
pub const WARNINGS_PER_GROUP: usize = 100;

/// One source of warnings in the Warnings dropdown (Nif Kit `notifications.ts`): its current
/// diagnostics, published as a whole and dismissed as a whole.
pub struct WarningGroup<'a> {
    /// Dismiss key (`dismiss_warnings { group }`).
    pub key: &'a str,
    /// Heading, e.g. `Active ACF · patchwork.acf`.
    pub label: String,
    pub items: &'a [pw_core::registry::Diagnostic],
}

/// A one-off error the status line reported, kept until dismissed: text and `when` (e.g.
/// `2 min ago`).
pub struct Report<'a> {
    pub text: &'a str,
    pub when: String,
}

/// The Warnings dropdown (Nif Kit's): a `Warnings` header with Dismiss all, one section per
/// source with its own Dismiss, each item a card with its severity; a diagnostic's subject
/// selects that block. Recent errors come last.
pub fn warnings(groups: &[WarningGroup], reports: &[Report]) -> String {
    let dismiss = |key: &str, what: &str| {
        format!(
            r#"<button class="nt-dismiss" aria-label="Dismiss {}" {}>Dismiss</button>"#,
            esc(what),
            cmd("dismiss_warnings", json!({ "group": key }))
        )
    };
    let mut sections = String::new();
    for g in groups.iter().filter(|g| !g.items.is_empty()) {
        let items: String = g
            .items
            .iter()
            .take(WARNINGS_PER_GROUP)
            .map(|d| {
                // Native code waiting for the user: Allow / Deny right here (ADR 0017).
                if d.rule == "plugin.native-unconfirmed" {
                    let button = |label: &str, allow: bool| {
                        format!(
                            r#"<button class="nt-dismiss" {}>{label}</button>"#,
                            cmd("admit_plugin", json!({ "plugin": d.subject, "allow": allow }))
                        )
                    };
                    return format!(
                        r#"<li class="nt-item" data-sev="warning"><span class="nt-sev">Native</span><span class="nt-text"><b>{}</b>: {}<span class="nt-meta">{}</span><span class="nt-actions">{}{}</span></span></li>"#,
                        esc(&d.subject),
                        esc(&d.message),
                        esc(d.rule),
                        button("Allow", true),
                        button("Deny", false)
                    );
                }
                format!(
                    r#"<li class="nt-item nt-link" data-sev="warning" title="Select {}" {}><span class="nt-sev">Warning</span><span class="nt-text"><b>{}</b>: {}<span class="nt-meta">{}</span></span></li>"#,
                    esc(&d.subject),
                    cmd("select_block", json!({ "id": d.subject })),
                    esc(&d.subject),
                    esc(&d.message),
                    esc(d.rule)
                )
            })
            .collect();
        let rest = g.items.len().saturating_sub(WARNINGS_PER_GROUP);
        let more = if rest > 0 {
            format!(r#"<li class="nt-more">{rest} more not listed.</li>"#)
        } else {
            String::new()
        };
        sections.push_str(&format!(
            r#"<section class="nt-group"><header class="nt-group-head"><h3>{}</h3>{}</header><ul>{items}{more}</ul></section>"#,
            esc(&g.label),
            dismiss(g.key, &format!("{} warnings", g.label))
        ));
    }
    if !reports.is_empty() {
        let items: String = reports
            .iter()
            .map(|r| {
                format!(
                    r#"<li class="nt-item" data-sev="error"><span class="nt-sev">Error</span><span class="nt-text">{} <span class="nt-when">{}</span></span></li>"#,
                    esc(r.text),
                    esc(&r.when)
                )
            })
            .collect();
        sections.push_str(&format!(
            r#"<section class="nt-group"><header class="nt-group-head"><h3>Recent errors</h3>{}</header><ul>{items}</ul></section>"#,
            dismiss("@reports", "recent errors")
        ));
    }
    let all = if sections.is_empty() {
        String::new()
    } else {
        dismiss("@all", "all warnings").replace(">Dismiss<", ">Dismiss all<")
    };
    let body = if sections.is_empty() {
        r#"<p class="nt-empty">No warnings.</p>"#.to_owned()
    } else {
        sections
    };
    format!(
        r#"<header class="nt-head"><h2>Warnings</h2>{all}</header><div class="nt-body">{body}</div>"#
    )
}

/// The Warnings trigger's content: the warning icon and a count pill, red when any error,
/// yellow when only warnings, dim when none.
pub fn warnings_trigger(warnings: usize, errors: usize) -> String {
    let total = warnings + errors;
    let sev = if errors > 0 {
        "error"
    } else if total > 0 {
        "warning"
    } else {
        "none"
    };
    let count = match total {
        0 => String::new(),
        n if n > 99 => r#"<span class="nt-count">99+</span>"#.to_owned(),
        n => format!(r#"<span class="nt-count">{n}</span>"#),
    };
    format!(
        r#"<span class="nt-trigger-body" data-sev="{sev}">{}{count}</span>"#,
        crate::icons::icon(crate::icons::Icon::Warning, 16)
    )
}

/// The text viewer's right rail (ADR 0017: the view owns the slot): the file's facts — where
/// it lives in the Work Space, the System whose code it is, its size — and the views
/// registered for its type, the active one marked; another opens the file in that view.
pub fn file_rail(f: &pw_render::FileFacts) -> String {
    let row = |k: &str, v: String| {
        format!(
            r#"<div class="kv-row"><span class="kv-k">{}</span><span class="kv-v">{v}</span></div>"#,
            esc(k)
        )
    };
    let mut rows = String::new();
    rows.push_str(&row(
        "Path",
        format!(
            "<code>{}</code>",
            esc(f.rel.as_deref().unwrap_or(&f.path.to_string_lossy()))
        ),
    ));
    if let (Some(g), Some(r)) = (&f.group, &f.root) {
        let ro = if f.read_only { " · read-only" } else { "" };
        rows.push_str(&row("Work Space", format!("{} · {}{ro}", esc(g), esc(r))));
    }
    rows.push_str(&row(
        "Code of",
        match &f.owner {
            Some((id, name)) => format!(
                r#"<button class="link" {}><span class="link-name">{}</span><span class="link-type"> · System</span></button>"#,
                cmd("select_block", json!({ "id": id })),
                esc(name)
            ),
            None => r#"<span class="dim">No System owns it</span>"#.to_owned(),
        },
    ));
    let size = match f.lines {
        Some(n) => format!("{n} lines · {} bytes", f.bytes),
        None => format!("{} bytes", f.bytes),
    };
    rows.push_str(&row("Size", size));
    let views: String = f
        .views
        .iter()
        .map(|(id, label)| {
            if *id == f.active_view {
                format!(
                    r#"<span class="view-chip active" title="{}">{}</span>"#,
                    esc(id),
                    esc(label)
                )
            } else {
                format!(
                    r#"<button class="view-chip" title="Open in {} ({})" {}>{}</button>"#,
                    esc(label),
                    esc(id),
                    cmd("open_with", json!({ "path": f.path, "view": id })),
                    esc(label)
                )
            }
        })
        .collect();
    format!(
        r#"<div class="details"><div class="sec"><div class="sec-h">File</div>{rows}</div><div class="sec"><div class="sec-h">Views</div><div class="view-chips">{views}</div></div></div>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ready_button_says_whats_waiting_then_where_the_request_stands() {
        assert_eq!(ready_trigger(0, None), "Ready");
        assert!(
            ready_trigger(3, Some("taken")).contains(">3<"),
            "new edits come first"
        );
        assert_eq!(ready_trigger(0, Some("sent")), "Sent");
        assert_eq!(ready_trigger(0, Some("taken")), "Taken");
        assert_eq!(ready_trigger(0, Some("answered")), "Answered");
        assert!(ready_status(1, None).starts_with("1 pending proposal "));
        assert!(ready_status(0, Some(("taken", Some("claude")))).contains("claude has"));
        assert!(ready_form().contains("ready_send"));
    }
    use pw_core::registry::Diagnostic;

    fn d(subject: &str) -> Diagnostic {
        Diagnostic {
            rule: "block.link-declared",
            subject: subject.into(),
            message: "declares no link `owner`".into(),
        }
    }

    #[test]
    fn warnings_group_by_source_with_dismiss_and_a_bounded_list() {
        let many: Vec<Diagnostic> = (0..WARNINGS_PER_GROUP + 3)
            .map(|i| d(&format!("b{i}")))
            .collect();
        let html = warnings(
            &[WarningGroup {
                key: "acf",
                label: "Active ACF · x.acf".into(),
                items: &many,
            }],
            &[Report {
                text: "run failed",
                when: "just now".into(),
            }],
        );
        assert!(html.contains("<h2>Warnings</h2>") && html.contains(">Dismiss all<"));
        assert!(
            html.contains("<h3>Active ACF · x.acf</h3>") && html.contains("<h3>Recent errors</h3>")
        );
        assert_eq!(
            html.matches(r#"data-sev="warning""#).count(),
            WARNINGS_PER_GROUP
        );
        assert!(html.contains("3 more not listed."));
        assert!(html.contains("<b>b0</b>: declares no link `owner`"));
        assert!(
            warnings(&[], &[]).contains("No warnings.")
                && !warnings(&[], &[]).contains("Dismiss all")
        );
        assert!(warnings_trigger(2, 0).contains(r#"data-sev="warning""#));
        assert!(
            warnings_trigger(2, 1).contains(r#"data-sev="error""#)
                && warnings_trigger(2, 1).contains(">3<")
        );
        assert!(
            warnings_trigger(0, 0).contains(r#"data-sev="none""#)
                && !warnings_trigger(0, 0).contains("nt-count")
        );
    }
}

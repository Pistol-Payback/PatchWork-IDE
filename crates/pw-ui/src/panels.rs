//! Smaller panes: left-rail tools (block types, render profiles), Plugins tab, the render
//! window's Information bar and the status bar.

use pw_core::acf::ConceptFile;
use pw_plugins::render::Admission;
use pw_plugins::Loaded;
use pw_render::scene::Scene;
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

/// Render window → Information bar: breadcrumb (clickable), counts and selection.
pub fn info(acf: Option<&ConceptFile>, scene: Option<&Scene>, selected: Option<&str>) -> String {
    let (Some(acf), Some(scene)) = (acf, scene) else {
        return "Open an ACF from the explorer to render it. · Click to select, double-click to enter, Backspace to go up, wheel to zoom, drag to pan.".into();
    };
    let name = |id: &str| {
        acf.blocks
            .iter()
            .find(|b| b.id == id)
            .map_or(id, label)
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
                esc(&b.ty)
            )
        })
        .unwrap_or_default();
    format!(
        r#"<span class="crumbs">{}</span> · {} nodes · {} edges · <span class="dim">{}</span>{sel}"#,
        crumbs.join(r#"<span class="crumb-sep">›</span>"#),
        scene.nodes.len(),
        scene.edges.len(),
        esc(&scene.profile)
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

/// Validation problems for the open ACF (shown in the Warnings dropdown).
pub fn problems(diags: &[pw_core::registry::Diagnostic]) -> String {
    if diags.is_empty() {
        return r#"<div class="panel-empty">No problems.</div>"#.into();
    }
    diags
        .iter()
        .map(|d| {
            format!(
                r#"<div class="diag" {}><code>{}</code> {} — {}</div>"#,
                cmd("select_block", json!({ "id": d.subject })),
                esc(d.rule),
                esc(&d.subject),
                esc(&d.message)
            )
        })
        .collect()
}

//! Isolation panel (left rail, ADR 0005 V1): the island planned from the current selection and
//! its boundary — inbound crossings (entry points), outbound (dependencies), internal.
//! Policies, sessions and runs arrive in V2/V3; this panel is their precursor.

use pw_core::acf::ConceptFile;
use pw_isolate::code::IslandCode;
use pw_isolate::{Crossing, IslandPlan, Mode, Plan};
use serde_json::json;

use crate::{cmd, esc, label};

fn name<'a>(acf: &'a ConceptFile, id: &'a str) -> &'a str {
    acf.blocks.iter().find(|b| b.id == id).map_or(id, label)
}

fn mode_toggle(mode: Mode) -> String {
    let seg = |m: Mode, text: &str, id: &str| {
        format!(
            r#"<button class="seg{}" {}>{text}</button>"#,
            if m == mode { " active" } else { "" },
            cmd("iso_mode", json!({ "mode": id }))
        )
    };
    format!(
        r#"<div class="iso-mode"><span class="dim">Islands</span><div class="segmented">{}{}</div></div>"#,
        seg(Mode::Together, "Together", "together"),
        seg(Mode::Separately, "Separately", "separately")
    )
}

fn crossing_rows(acf: &ConceptFile, cs: &[Crossing], arrow: &str) -> String {
    if cs.is_empty() {
        return r#"<div class="rel-row"><span class="none">None</span></div>"#.into();
    }
    cs.iter()
        .map(|c| {
            format!(
                r#"<div class="rel-row"><button class="link" {}><span class="link-ic">{arrow}</span><span class="link-name">{}</span></button><div class="rel-ends"><span class="end">{} → <b>{}</b></span></div></div>"#,
                cmd("select_block", json!({ "id": c.block })),
                esc(name(acf, &c.block)),
                esc(name(acf, &c.consumer)),
                esc(name(acf, &c.provider)),
            )
        })
        .collect()
}

fn section(title: &str, class: &str, n: usize, body: &str) -> String {
    format!(
        r#"<div class="sec {class}"><div class="sec-h">{}<span class="sec-n">{n}</span></div>{body}</div>"#,
        esc(title)
    )
}

/// The island in code: files and crates, plus undeclared crossings (coupling the boundary
/// cannot cut) and members with no code, both shown as unknowns.
fn code_section(acf: &ConceptFile, c: &IslandCode) -> String {
    let mut body = format!(
        r#"<div class="rel-row"><span class="end">{} file{}{} · syntax tier</span></div>"#,
        c.files,
        if c.files == 1 { "" } else { "s" },
        if c.crates.is_empty() {
            String::new()
        } else {
            format!(" · {}", esc(&c.crates.join(", ")))
        }
    );
    for u in &c.undeclared {
        body.push_str(&format!(
            r#"<div class="rel-row iso-unknown"><span class="link-ic">⚠</span><span class="end">Undeclared: <code>{}</code> → <code>{}</code> ({} → <b>{}</b>), no Stitch</span></div>"#,
            esc(&u.from_crate),
            esc(&u.to_crate),
            esc(name(acf, &u.consumer)),
            esc(name(acf, &u.provider)),
        ));
    }
    // External crossings, grouped by consumer and external System: a boundary an isolated
    // run cannot cut unless the dependency is stubbed.
    let mut groups: std::collections::BTreeMap<(&str, Option<&str>), Vec<&str>> =
        std::collections::BTreeMap::new();
    for e in &c.externals {
        let packages = groups
            .entry((e.consumer.as_str(), e.mapped_by.as_deref()))
            .or_default();
        let p = e.package.as_str();
        if !packages.contains(&p) {
            packages.push(p);
        }
    }
    for ((consumer, external), packages) in &groups {
        let target = match external {
            Some(x) => format!("<b>{}</b>", esc(name(acf, x))),
            None => r#"<b class="iso-warn">unmapped</b>"#.to_owned(),
        };
        body.push_str(&format!(
            r#"<div class="rel-row{}"><span class="link-ic">⇤</span><span class="end">External: {} → {target} · <code>{}</code> · manifest</span></div>"#,
            if external.is_none() { " iso-unknown" } else { "" },
            esc(name(acf, consumer)),
            esc(&packages.join(", ")),
        ));
    }
    if !c.unmapped.is_empty() {
        let names: Vec<String> = c.unmapped.iter().map(|id| esc(name(acf, id))).collect();
        body.push_str(&format!(
            r#"<div class="rel-row"><span class="none">No code mapped: {}</span></div>"#,
            names.join(", ")
        ));
    }
    section(
        "Code · undeclared crossings",
        "iso-code",
        c.undeclared.len(),
        &body,
    )
}

fn island(acf: &ConceptFile, i: &IslandPlan, code: Option<&IslandCode>) -> String {
    let roots: Vec<String> = i.roots.iter().map(|r| esc(name(acf, r))).collect();
    format!(
        r#"<div class="iso-island"><div class="iso-title">{}</div><div class="iso-meta">{} blocks · {} external crossings</div>{}{}{}{}</div>"#,
        roots.join(" + "),
        i.members.len(),
        i.external,
        code.map(|c| code_section(acf, c)).unwrap_or_default(),
        section(
            "Inbound · entry points",
            "iso-in",
            i.inbound.len(),
            &crossing_rows(acf, &i.inbound, "⇥")
        ),
        section(
            "Outbound · dependencies",
            "iso-out",
            i.outbound.len(),
            &crossing_rows(acf, &i.outbound, "⇤")
        ),
        section(
            "Internal",
            "",
            i.internal.len(),
            &crossing_rows(acf, &i.internal, "⇄")
        ),
    )
}

/// `code`: per island of `plan`, what it stands for in code (empty when the ACF maps no code).
pub fn render(
    acf: Option<&ConceptFile>,
    plan: Option<&Plan>,
    mode: Mode,
    code: &[IslandCode],
) -> String {
    let mut html = mode_toggle(mode);
    let (Some(acf), Some(plan)) = (acf, plan.filter(|p| !p.islands.is_empty())) else {
        html.push_str(r#"<div class="panel-notice">Select a System to plan an island; Ctrl-click to add more. Entry points (inbound) and dependencies (outbound) of the selection appear here and in the graph.</div>"#);
        return html;
    };
    for (n, i) in plan.islands.iter().enumerate() {
        html.push_str(&island(acf, i, code.get(n)));
    }
    if !plan.ignored.is_empty() {
        let names: Vec<String> = plan.ignored.iter().map(|id| esc(name(acf, id))).collect();
        html.push_str(&format!(
            r#"<div class="panel-footer">Not island roots (no crossing ends here): {}</div>"#,
            names.join(", ")
        ));
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use pw_isolate::Side;

    #[test]
    fn renders_boundary_sections_and_empty_state() {
        let acf: ConceptFile = serde_json::from_value(json!({
            "schemaVersion": 1,
            "blocks": [
                { "id": "a", "type": "core.abstract", "name": "A" },
                { "id": "b", "type": "core.abstract", "name": "B" },
                { "id": "s", "type": "core.abstract", "name": "Stitch_S" }
            ]
        }))
        .unwrap();
        assert!(render(Some(&acf), None, Mode::Together, &[]).contains("Select a System"));
        let c = Crossing {
            block: "s".into(),
            provider: "a".into(),
            consumer: "b".into(),
            side: Side::Inbound,
        };
        let plan = Plan {
            mode: Mode::Together,
            selection: vec!["a".into()],
            ignored: vec![],
            islands: vec![IslandPlan {
                roots: vec!["a".into()],
                members: vec!["a".into()],
                inbound: vec![c],
                outbound: vec![],
                internal: vec![],
                external: 0,
            }],
        };
        let html = render(Some(&acf), Some(&plan), Mode::Together, &[]);
        assert!(html.contains("Inbound · entry points") && html.contains("Stitch_S"));
        assert!(
            !html.contains("Code · "),
            "no code section without a mapping"
        );
        let code = IslandCode {
            files: 3,
            crates: vec!["pw-a".into()],
            undeclared: vec![pw_isolate::code::CodeCrossing {
                consumer: "a".into(),
                provider: "b".into(),
                from_crate: "pw-a".into(),
                to_crate: "pw-b".into(),
                declared_by: vec![],
            }],
            unmapped: vec![],
            externals: vec![pw_isolate::code::ExternalCrossing {
                consumer: "a".into(),
                from_crate: "pw-a".into(),
                package: "cargo:serde".into(),
                tier: "manifest",
                mapped_by: Some("b".into()),
            }],
        };
        let html = render(Some(&acf), Some(&plan), Mode::Together, &[code]);
        assert!(
            html.contains("3 files · pw-a · syntax tier")
                && html.contains("Undeclared: <code>pw-a</code>")
        );
        assert!(html.contains("External: A → <b>B</b> · <code>cargo:serde</code>"));
        assert!(html.contains("B → <b>A</b>"), "consumer → provider");
        assert!(html.contains(r#"seg active" data-cmd="iso_mode""#));
    }
}

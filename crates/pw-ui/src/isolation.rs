//! Isolation panel (left rail, ADR 0005 V1): the island planned from the current selection and
//! its boundary — inbound crossings (entry points), outbound (dependencies), internal.
//! Policies, sessions and runs arrive in V2/V3; this panel is their precursor.

use pw_core::acf::ConceptFile;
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

fn island(acf: &ConceptFile, i: &IslandPlan) -> String {
    let roots: Vec<String> = i.roots.iter().map(|r| esc(name(acf, r))).collect();
    format!(
        r#"<div class="iso-island"><div class="iso-title">{}</div><div class="iso-meta">{} blocks · {} external crossings</div>{}{}{}</div>"#,
        roots.join(" + "),
        i.members.len(),
        i.external,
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

pub fn render(acf: Option<&ConceptFile>, plan: Option<&Plan>, mode: Mode) -> String {
    let mut html = mode_toggle(mode);
    let (Some(acf), Some(plan)) = (acf, plan.filter(|p| !p.islands.is_empty())) else {
        html.push_str(r#"<div class="panel-notice">Select a System to plan an island; Ctrl-click to add more. Entry points (inbound) and dependencies (outbound) of the selection appear here and in the graph.</div>"#);
        return html;
    };
    for i in &plan.islands {
        html.push_str(&island(acf, i));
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
        assert!(render(Some(&acf), None, Mode::Together).contains("Select a System"));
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
        let html = render(Some(&acf), Some(&plan), Mode::Together);
        assert!(html.contains("Inbound · entry points") && html.contains("Stitch_S"));
        assert!(html.contains("B → <b>A</b>"), "consumer → provider");
        assert!(html.contains(r#"seg active" data-cmd="iso_mode""#));
    }
}

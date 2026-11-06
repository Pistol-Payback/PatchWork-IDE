//! Isolation panel (left rail, ADR 0005 V1): the island planned from the current selection and
//! its boundary — inbound crossings (entry points), outbound (dependencies), internal.
//! Sessions (ADR 0010): the ACF's sessions, a policy (pass / stub / block / fault) on each
//! boundary Stitch, and saving and running the selection as a session.

use std::collections::BTreeMap;

use pw_core::document::PwDocument;
use pw_core::registry::Registry;
use pw_isolate::code::IslandCode;
use pw_isolate::session::{Session, POLICIES};
use pw_isolate::{Crossing, IslandPlan, Mode, Plan};
use serde_json::json;

use crate::icons::{icon, Icon};
use crate::{cmd, esc, label};

fn name<'a>(acf: &'a PwDocument, id: &'a str) -> &'a str {
    acf.blocks().find(|b| b.id == id).map_or(id, label)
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

/// Sessions in the panel: those in the ACF, the loaded one and the policies drafted for its
/// boundary Stitches (saved with the session).
pub struct SessionPanel<'a> {
    pub sessions: &'a [Session],
    pub active: Option<&'a str>,
    pub policies: &'a BTreeMap<String, String>,
    pub running: bool,
}

fn sessions_section(acf: &PwDocument, s: &SessionPanel) -> String {
    let mut body: String = s
        .sessions
        .iter()
        .map(|x| {
            let systems: Vec<String> = x.selects.iter().map(|id| esc(name(acf, id))).collect();
            format!(
                r#"<div class="rel-row{}"><button class="link" {}><span class="link-ic">{}</span><span class="link-name">{}</span></button><div class="rel-ends"><span class="end">{} · {} polic{} · {}</span></div></div>"#,
                if s.active == Some(&x.id) { " iso-active" } else { "" },
                cmd("load_session", json!({ "id": x.id })),
                icon(Icon::Play, 14),
                esc(&x.name),
                systems.join(" + "),
                x.policies.len(),
                if x.policies.len() == 1 { "y" } else { "ies" },
                esc(&x.suites.join(", ")),
            )
        })
        .collect();
    if body.is_empty() {
        body = r#"<div class="rel-row"><span class="none">None yet: select Systems, set policies, then Save session.</span></div>"#.into();
    }
    section("Sessions", "iso-sessions", s.sessions.len(), &body)
}

fn policy_control(stitch: &str, current: &str) -> String {
    let segs: String = POLICIES
        .iter()
        .map(|p| {
            format!(
                r#"<button class="seg{}" title="{p}" {}>{p}</button>"#,
                if *p == current { " active" } else { "" },
                cmd("iso_policy", json!({ "stitch": stitch, "policy": p }))
            )
        })
        .collect();
    format!(r#"<div class="segmented iso-policy">{segs}</div>"#)
}

fn crossing_rows(
    acf: &PwDocument,
    reg: &Registry,
    cs: &[Crossing],
    policies: Option<&BTreeMap<String, String>>,
) -> String {
    if cs.is_empty() {
        return r#"<div class="rel-row"><span class="none">None</span></div>"#.into();
    }
    cs.iter()
        .map(|c| {
            format!(
                // One direction of a Stitch, named the way it runs (`CLI → Workspace Store`);
                // the name selects the Stitch.
                r#"<div class="rel-row iso-row"><button class="link" title="{}" {}><span class="link-name">{} → {}</span></button>{}</div>"#,
                esc(name(acf, &c.block)),
                cmd("select_block", json!({ "id": c.block })),
                esc(name(acf, &c.consumer)),
                esc(name(acf, &c.provider)),
                match policies {
                    // External packages are never substituted (E1): no policy to choose.
                    Some(_) if pw_isolate::code::is_external_system(acf, reg, &c.provider) =>
                        r#"<span class="end iso-real">External: stays real</span>"#.to_owned(),
                    // The policy is on this direction of the Stitch (ADR 0013).
                    Some(p) => policy_control(
                        &c.key(),
                        p.get(&c.key()).map_or("pass", String::as_str)
                    ),
                    None => String::new(),
                },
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
/// cannot cut), references the pack could not resolve, and members with no code, all shown as
/// unknowns.
fn code_section(acf: &PwDocument, c: &IslandCode) -> String {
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
            r#"<div class="rel-row iso-unknown"><span class="link-ic">{}</span><span class="end">Undeclared: <code>{}</code> → <code>{}</code> ({} → <b>{}</b>), no Stitch</span></div>"#,
            icon(Icon::Warning, 14),
            esc(&u.from_crate),
            esc(&u.to_crate),
            esc(name(acf, &u.consumer)),
            esc(name(acf, &u.provider)),
        ));
    }
    for u in &c.unresolved {
        let at = u
            .system
            .as_deref()
            .map(|s| esc(name(acf, s)))
            .unwrap_or_else(|| "no System".to_owned());
        let kinds: Vec<String> = u.kinds.iter().map(|(k, n)| format!("{n} {k}")).collect();
        body.push_str(&format!(
            r#"<div class="rel-row iso-unknown"><span class="link-ic">{}</span><span class="end">Unresolved in <b>{at}</b>: {} reference{} ({}); destination unknown</span></div>"#,
            icon(Icon::Warning, 14),
            u.count,
            if u.count == 1 { "" } else { "s" },
            esc(&kinds.join(", ")),
        ));
    }
    let why = |c: &pw_isolate::code::CallCrossing| {
        if !c.declared_by.is_empty() {
            format!("not an Endpoint of {}", esc(&c.declared_by.join(", ")))
        } else if c.near.is_empty() {
            "no Stitch".to_owned()
        } else {
            let near: Vec<String> = c
                .near
                .iter()
                .map(|(s, why)| format!("{} ({why})", esc(s)))
                .collect();
            format!(
                "no Stitch at this level or direction; nearby: {}",
                near.join(", ")
            )
        }
    };
    for (list, label) in [
        (&c.undeclared_outbound, "Undeclared outbound"),
        (&c.outside_callers, "Outside caller"),
    ] {
        for x in list {
            body.push_str(&format!(
                r#"<div class="rel-row iso-unknown"><span class="link-ic">{}</span><span class="end">{label} {}: <code>{}</code> → <code>{}</code> ({} → <b>{}</b>), {}</span></div>"#,
                icon(Icon::Warning, 14),
                esc(&x.kind),
                esc(&x.from),
                esc(&x.to),
                esc(name(acf, &x.consumer)),
                esc(name(acf, &x.provider)),
                why(x),
            ));
        }
    }
    for x in &c.dangling {
        body.push_str(&format!(
            r#"<div class="rel-row iso-unknown"><span class="link-ic">{}</span><span class="end">{}: <code>{}</code> → <code>{}</code> ({})</span></div>"#,
            icon(Icon::Warning, 14),
            if x.status == "broken" { "Broken reference" } else { "Dangling (unknown)" },
            esc(&x.caller),
            esc(&x.target),
            esc(&x.reason),
        ));
    }
    for u in &c.unattributed {
        body.push_str(&format!(
            r#"<div class="rel-row iso-unknown"><span class="end">{} reference{} into files no System owns</span></div>"#,
            u.count,
            if u.count == 1 { "" } else { "s" },
        ));
    }
    for l in &c.pack_limits {
        let scope = match &l.scope {
            pw_isolate::code::LimitScope::Inventory => " (whole inventory)",
            _ => "",
        };
        body.push_str(&format!(
            r#"<div class="rel-row iso-unknown"><span class="end">Pack {}{scope}: {}</span></div>"#,
            if l.problem { "problem" } else { "limit" },
            esc(&l.text)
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
            r#"<div class="rel-row{}"><span class="end">External: {} → {target} · <code>{}</code> · manifest</span></div>"#,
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

fn island(
    acf: &PwDocument,
    reg: &Registry,
    i: &IslandPlan,
    code: Option<&IslandCode>,
    policies: &BTreeMap<String, String>,
) -> String {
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
            &crossing_rows(acf, reg, &i.inbound, Some(policies))
        ),
        section(
            "Outbound · dependencies",
            "iso-out",
            i.outbound.len(),
            &crossing_rows(acf, reg, &i.outbound, Some(policies))
        ),
        section(
            "Internal",
            "",
            i.internal.len(),
            &crossing_rows(acf, reg, &i.internal, None)
        ),
    )
}

fn session_actions(s: &SessionPanel) -> String {
    let (label, detach) = match s.active {
        Some(id) => (
            format!("Session <code>{}</code>", esc(id)),
            format!(
                r#"<button class="btn" {}>Detach</button>"#,
                cmd("load_session", json!({ "id": null }))
            ),
        ),
        None => ("New session from this selection".to_owned(), String::new()),
    };
    format!(
        r#"<div class="iso-actions"><span class="dim">{label}</span><div class="iso-buttons">{detach}<button class="btn" {}>Save session</button><button class="btn primary run-btn"{} {}>{}</button></div></div>"#,
        cmd("save_session", json!({})),
        if s.running { " disabled" } else { "" },
        cmd("run_session", json!({})),
        if s.running {
            "Running…"
        } else {
            "Run session"
        },
    )
}

/// `code`: per island of `plan`, what it stands for in code (empty when the ACF maps no code).
pub fn render(
    acf: Option<&PwDocument>,
    reg: &Registry,
    plan: Option<&Plan>,
    mode: Mode,
    code: &[IslandCode],
    sessions: &SessionPanel,
) -> String {
    let mut html = mode_toggle(mode);
    if let Some(acf) = acf {
        html.push_str(&sessions_section(acf, sessions));
    }
    let (Some(acf), Some(plan)) = (acf, plan.filter(|p| !p.islands.is_empty())) else {
        html.push_str(r#"<div class="panel-notice">Select a System to plan an island; Ctrl-click to add more. Entry points (inbound) and dependencies (outbound) of the selection appear here and in the graph.</div>"#);
        return html;
    };
    for (n, i) in plan.islands.iter().enumerate() {
        html.push_str(&island(acf, reg, i, code.get(n), sessions.policies));
    }
    html.push_str(&session_actions(sessions));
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

    fn none() -> SessionPanel<'static> {
        static EMPTY: BTreeMap<String, String> = BTreeMap::new();
        SessionPanel {
            sessions: &[],
            active: None,
            policies: &EMPTY,
            running: false,
        }
    }

    #[test]
    fn renders_boundary_sections_and_empty_state() {
        let acf: pw_core::acf::ConceptFile = serde_json::from_value(json!({
            "schemaVersion": 1,
            "blocks": [
                { "id": "a", "type": "core.abstract", "name": "A" },
                { "id": "b", "type": "core.abstract", "name": "B" },
                { "id": "s", "type": "core.abstract", "name": "Stitch_S" }
            ]
        }))
        .unwrap();
        assert!(render(
            Some(&acf.document(&pw_core::registry::Registry::empty()).unwrap()),
            &Registry::with_core(),
            None,
            Mode::Together,
            &[],
            &none()
        )
        .contains("Select a System"));
        let c = Crossing {
            block: "s".into(),
            provider: "a".into(),
            consumer: "b".into(),
            via: vec![],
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
        let html = render(
            Some(&acf.document(&pw_core::registry::Registry::empty()).unwrap()),
            &Registry::with_core(),
            Some(&plan),
            Mode::Together,
            &[],
            &none(),
        );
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
            unresolved: vec![pw_isolate::code::Unresolved {
                system: Some("a".into()),
                count: 2,
                kinds: [("method".to_owned(), 2)].into(),
                sites: vec![],
            }],
            outside_callers: vec![],
            undeclared_outbound: vec![pw_isolate::code::CallCrossing {
                from: "a::run".into(),
                to: "b::secret".into(),
                consumer: "a".into(),
                provider: "b".into(),
                file: "a.rs".into(),
                line: 1,
                kind: "call".into(),
                kinds: vec!["call".into()],
                target_kind: "fn".into(),
                target_callable: true,
                near: vec![],
                declared_by: vec!["s".into()],
                endpoint: None,
                stitch: None,
            }],
            dangling: vec![pw_isolate::code::Dangling {
                system: Some("a".into()),
                caller: "a::run".into(),
                target: "b::gone".into(),
                target_system: Some("b".into()),
                file: "a.rs".into(),
                line: 2,
                kind: "call".into(),
                status: "broken".into(),
                reason: "no such item".into(),
            }],
            unattributed: vec![],
            pack_limits: vec![pw_isolate::code::PackLimit {
                scope: pw_isolate::code::LimitScope::File("a.rs".into()),
                problem: false,
                text: "a.rs: syntax errors; items around them may be missing".into(),
            }],
            externals: vec![pw_isolate::code::ExternalCrossing {
                consumer: "a".into(),
                from_crate: "pw-a".into(),
                package: "cargo:serde".into(),
                tier: "manifest",
                mapped_by: Some("b".into()),
                declared_by: vec![],
            }],
        };
        let html = render(
            Some(&acf.document(&pw_core::registry::Registry::empty()).unwrap()),
            &Registry::with_core(),
            Some(&plan),
            Mode::Together,
            &[code],
            &none(),
        );
        assert!(
            html.contains("3 files · pw-a · syntax tier")
                && html.contains("Undeclared: <code>pw-a</code>")
        );
        assert!(html.contains("External: A → <b>B</b> · <code>cargo:serde</code>"));
        assert!(
            html.contains("Unresolved in <b>A</b>: 2 references (2 method); destination unknown"),
            "unresolved references are the island's unknowns"
        );
        assert!(html.contains(
            "Undeclared outbound call: <code>a::run</code> → <code>b::secret</code> (A → <b>B</b>), not an Endpoint of s"
        ));
        assert!(html.contains("Pack limit: a.rs: syntax errors"));
        assert!(html.contains(
            "Broken reference: <code>a::run</code> → <code>b::gone</code> (no such item)"
        ));
        assert!(html.contains(">B → A<"), "consumer → provider");
        assert!(html.contains(r#"seg active" data-cmd="iso_mode""#));
        // Each boundary row carries its policy; the default is pass.
        assert!(html.contains(r#"seg active" title="pass" data-cmd="iso_policy""#));
        let policies: BTreeMap<String, String> = [("s@b".to_owned(), "stub".to_owned())].into();
        let session = Session {
            id: "session.a".into(),
            name: "A alone".into(),
            mode: Mode::Together,
            suites: vec!["tests".into()],
            selects: vec!["a".into()],
            policies: vec![],
        };
        let panel = SessionPanel {
            sessions: std::slice::from_ref(&session),
            active: Some("session.a"),
            policies: &policies,
            running: true,
        };
        let html = render(
            Some(&acf.document(&pw_core::registry::Registry::empty()).unwrap()),
            &Registry::with_core(),
            Some(&plan),
            Mode::Together,
            &[],
            &panel,
        );
        assert!(html.contains(r#"seg active" title="stub""#));
        assert!(html.contains("iso-active") && html.contains("A alone"));
        assert!(html.contains("Session <code>session.a</code>") && html.contains("Running…"));
    }
}

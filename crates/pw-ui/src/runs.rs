//! Runs (ADR 0008): the left-rail panel that starts a run and lists its findings, and the
//! Block Details **Errors** tab of a System: its subtree's findings (suite, severity, location,
//! Stitch) and statistics.

use std::collections::BTreeSet;
use std::path::Path;

use pw_core::document::PwDocument;
use pw_run::{Finding, Run, Severity, Suite};
use serde_json::json;

use crate::{cmd, esc, label};

fn name<'a>(acf: &'a PwDocument, id: &'a str) -> &'a str {
    acf.blocks().find(|b| b.id == id).map_or(id, label)
}

fn sev(s: Severity) -> (String, &'static str) {
    use crate::icons::{icon, Icon};
    match s {
        Severity::Error => (icon(Icon::Error, 14), "sev-error"),
        Severity::Warning => (icon(Icon::Warning, 14), "sev-warning"),
        Severity::Info => (icon(Icon::Info, 14), "sev-info"),
    }
}

/// What the panel needs besides the last run.
pub struct PanelState<'a> {
    pub suites: &'a [Suite],
    pub running: bool,
    pub log: &'a [String],
    /// Systems the next run covers (empty = every System with code).
    pub scope: &'a [String],
    pub repeat: usize,
    pub fuzz_seconds: f64,
    pub zap_minutes: u32,
}

fn finding_row(acf: &PwDocument, f: &Finding, root: &Path, show_system: bool) -> String {
    let (icon, class) = sev(f.severity);
    let mut meta = vec![format!(
        r#"<span class="suite-badge">{}</span>"#,
        f.suite.name()
    )];
    if show_system {
        meta.push(format!(
            r#"<button class="link inline" {}>{}</button>"#,
            cmd("select_block", json!({ "id": f.system })),
            esc(name(acf, &f.system))
        ));
    }
    if let Some(s) = &f.stitch {
        meta.push(format!(
            r#"<button class="link inline" title="{}" {}>{}</button>"#,
            esc(s),
            cmd("select_block", json!({ "id": s })),
            esc(name(acf, s))
        ));
    }
    if let Some(file) = &f.file {
        let at = match f.line {
            Some(l) => format!("{file}:{l}"),
            None => file.clone(),
        };
        meta.push(crate::code_nav::location(root, file, f.line, &at));
    }
    format!(
        r#"<div class="finding {class}"><div class="finding-head"><span class="sev">{icon}</span><span class="finding-title">{}</span></div><div class="finding-meta">{}</div>{}</div>"#,
        esc(&f.title),
        meta.join(r#"<span class="dot">·</span>"#),
        if f.detail.is_empty() {
            String::new()
        } else {
            format!(
                r#"<details class="finding-detail"><summary>Details</summary><pre>{}</pre></details>"#,
                esc(&f.detail)
            )
        }
    )
}

fn suite_toggles(state: &PanelState) -> String {
    Suite::ALL
        .iter()
        .map(|s| {
            let on = state.suites.contains(s);
            let (title, hint) = match s {
                Suite::Tests => (
                    "Tests",
                    format!(
                        "Each System's crate tests × {} (pass rate, flaky tests)",
                        state.repeat
                    ),
                ),
                Suite::Fuzz => (
                    "Fuzz",
                    format!("Structured fuzz targets, {:.0} s each", state.fuzz_seconds),
                ),
                Suite::Zap => (
                    "ZAP",
                    format!(
                        "ZAP scan of `patchwork serve`, active scan ≤ {} min",
                        state.zap_minutes
                    ),
                ),
                Suite::Faults => (
                    "Faults",
                    "Error / panic / stall injected at serve's Stitches".to_owned(),
                ),
                Suite::Proofs => (
                    "Proofs",
                    "Lean proofs named by contracts on the selected Systems and Stitches"
                        .to_owned(),
                ),
            };
            format!(
                r#"<button class="seg{}" title="{}" {}>{title}</button>"#,
                if on { " active" } else { "" },
                esc(&hint),
                cmd("run_toggle_suite", json!({ "suite": s.name() }))
            )
        })
        .collect()
}

/// The Runs panel: suites, scope, the Run button, live progress, and the last run's findings.
pub fn panel(
    acf: Option<&PwDocument>,
    run: Option<&Run>,
    state: &PanelState,
    root: &Path,
) -> String {
    let scope = match (acf, state.scope.is_empty()) {
        (_, true) => "every System with code".to_owned(),
        (Some(a), false) => state
            .scope
            .iter()
            .map(|s| esc(name(a, s)))
            .collect::<Vec<_>>()
            .join(", "),
        (None, false) => state
            .scope
            .iter()
            .map(|s| esc(s))
            .collect::<Vec<_>>()
            .join(", "),
    };
    let mut html = format!(
        r#"<div class="run-controls"><div class="segmented run-suites">{}</div><div class="run-scope"><span class="dim">Scope</span> {scope}</div><button class="btn primary run-btn"{} {}>{}</button></div>"#,
        suite_toggles(state),
        if state.running || state.suites.is_empty() {
            " disabled"
        } else {
            ""
        },
        cmd("start_run", json!({})),
        if state.running {
            format!("{}Running…", crate::activity_wheel(false))
        } else {
            "Run".to_owned()
        },
    );
    if state.running || !state.log.is_empty() {
        let lines: Vec<String> = state
            .log
            .iter()
            .rev()
            .take(10)
            .rev()
            .map(|l| esc(l))
            .collect();
        html.push_str(&format!(
            r#"<div class="run-log{}">{}</div>"#,
            if state.running { " live" } else { "" },
            lines.join("<br>")
        ));
    }
    let (Some(run), Some(acf)) = (run, acf) else {
        html.push_str(r#"<div class="panel-notice">No runs yet. Pick suites and press Run: findings land on the Systems they belong to, highlighted in the render window, with details in each System's Errors tab.</div>"#);
        return html;
    };
    let suites: String = run
        .suites
        .iter()
        .map(|s| {
            format!(
                r#"<div class="rel-row"><span class="suite-badge">{}</span> {} <span class="dim">{:.0} s</span>{}</div>"#,
                s.suite.name(),
                esc(&s.status),
                s.seconds,
                if s.note.is_empty() { String::new() } else { format!(r#"<div class="dim small">{}</div>"#, esc(&s.note)) }
            )
        })
        .collect();
    let count = |s: Severity| run.findings.iter().filter(|f| f.severity == s).count();
    html.push_str(&format!(
        r#"<div class="run-summary"><div class="iso-title">Run {}</div><div class="iso-meta" title="{}">{} errors · {} warnings · {} info · {:.0} s · roll-up: {}</div>{suites}</div>"#,
        esc(&run.id),
        esc(&format!("Revision {}
Snapshot {}
{}", run.revision, run.snapshot, run.toolchain.join("
"))),
        count(Severity::Error),
        count(Severity::Warning),
        count(Severity::Info),
        run.seconds,
        esc(&run.rollup_engine),
    ));
    html.push_str(&session_evidence(acf, run));
    let mut findings: Vec<&Finding> = run.findings.iter().collect();
    findings.sort_by(|a, b| b.severity.cmp(&a.severity).then(a.system.cmp(&b.system)));
    if findings.is_empty() {
        html.push_str(r#"<div class="panel-empty">No findings.</div>"#);
    }
    for f in findings {
        html.push_str(&finding_row(acf, f, root, true));
    }
    html
}

/// A session run's islands (each crate's isolated build, the policy on each boundary Stitch)
/// and the Lean proofs its contracts name (ADR 0010).
fn session_evidence(acf: &PwDocument, run: &Run) -> String {
    let Some(id) = &run.session else {
        return String::new();
    };
    let mut body = String::new();
    for i in &run.islands {
        let roots: Vec<String> = i.roots.iter().map(|r| esc(name(acf, r))).collect();
        body.push_str(&format!(
            r#"<div class="rel-row"><b>{}</b></div>"#,
            roots.join(" + ")
        ));
        for c in &i.crates {
            body.push_str(&format!(
                r#"<div class="rel-row"><span class="suite-badge">{}</span> <code>{}</code> {}{}</div>"#,
                esc(&c.tier),
                esc(&c.package),
                if c.built {
                    format!(
                        "{} passed · {} failed ({} at a stub) · {} blocked",
                        c.passed, c.failed - c.set_aside, c.stub_failures, c.blocked
                    )
                } else {
                    "not built".to_owned()
                },
                if c.note.is_empty() {
                    String::new()
                } else {
                    format!(r#"<div class="dim small">{}</div>"#, esc(&c.note))
                }
            ));
        }
        for (key, policy, tier) in i.boundary.iter().filter(|b| b.1 != "pass") {
            // A direction key, `<stitch>@<calling System>`: the Stitch and who calls.
            let (stitch, from) = key.split_once('@').unwrap_or((key, ""));
            let from = from.split('#').next().unwrap_or(from);
            body.push_str(&format!(
                r#"<div class="rel-row"><span class="end">{} · <b>{}</b> · {}</span></div>"#,
                esc(&if from.is_empty() {
                    name(acf, stitch).to_owned()
                } else {
                    format!("{} (from {})", name(acf, stitch), name(acf, from))
                }),
                esc(policy),
                esc(tier)
            ));
        }
    }
    for p in &run.proofs {
        body.push_str(&format!(
            r#"<div class="rel-row"><span class="suite-badge">proof</span> <code>{}</code> {} <span class="dim">{}</span></div>"#,
            esc(&p.theorem),
            esc(&p.status),
            esc(&p.contract)
        ));
    }
    format!(
        r#"<div class="run-summary"><div class="iso-title">Session {}</div>{body}</div>"#,
        esc(id)
    )
}

/// The notice over stale evidence: these Systems' code changed after the run
/// (`evidence.stale-visible`). Empty when nothing is stale.
pub fn stale_notice(acf: &PwDocument, stale: &[String]) -> String {
    if stale.is_empty() {
        return String::new();
    }
    let names: Vec<String> = stale.iter().map(|s| esc(name(acf, s))).collect();
    format!(
        r#"<div class="run-stale">Stale: code in {} changed after this run. Its results describe the code as it was; run again to refresh them.</div>"#,
        names.join(", ")
    )
}

/// The Errors tab for block `id` and the blocks it contains (`ids`): `None` when the last run
/// The Errors tab's first section: problems of the open ACF in this Work Space for the
/// selected block and what it contains — data it names that is not here (code, a type, a link
/// target, a function) and rules it breaks. Each row names its block (which selects it), the
/// message and the rule.
pub fn workspace_problems(acf: &PwDocument, problems: &[&pw_core::registry::Diagnostic]) -> String {
    let rows: String = problems
        .iter()
        .take(200)
        .map(|p| {
            let name = acf
                .blocks()
                .find(|b| b.id == p.subject)
                .map_or(p.subject.as_str(), label);
            format!(
                r#"<div class="finding sev-warning"><div class="finding-head"><button class="link" {}><span class="link-name">{}</span></button></div><div class="finding-detail">{}</div><div class="finding-meta"><code>{}</code></div></div>"#,
                cmd("select_block", json!({ "id": p.subject })),
                esc(name),
                esc(&p.message),
                esc(p.rule)
            )
        })
        .collect();
    let more = problems.len().saturating_sub(200);
    let more = if more > 0 {
        format!(r#"<div class="panel-footer">{more} more not listed.</div>"#)
    } else {
        String::new()
    };
    format!(
        r#"<div class="sec"><div class="sec-h">In this Work Space · {}</div>{rows}{more}</div>"#,
        problems.len()
    )
}

/// has no evidence there. Returns (problem count, body).
pub fn errors_tab(
    acf: &PwDocument,
    run: &Run,
    id: &str,
    ids: &BTreeSet<String>,
    root: &Path,
) -> Option<(usize, String)> {
    let rollup = run.rollup_of(id);
    let mut findings: Vec<&Finding> = run.findings_under(ids).collect();
    let stitch_findings: Vec<&Finding> = run
        .findings
        .iter()
        .filter(|f| f.stitch.as_deref() == Some(id))
        .collect();
    findings.extend(stitch_findings.iter().filter(|f| !ids.contains(&f.system)));
    if rollup.is_none_or(|r| r.evidence == 0) && findings.is_empty() {
        return None;
    }
    findings.sort_by(|a, b| b.severity.cmp(&a.severity).then(a.system.cmp(&b.system)));
    let problems = findings
        .iter()
        .filter(|f| f.severity != Severity::Info)
        .count();
    let mut html = String::new();
    if let Some(r) = rollup {
        let mut facts = Vec::new();
        if r.runs > 0 {
            facts.push(format!(
                "tests: {} of {} runs passed",
                r.passed_runs, r.runs
            ));
        }
        if r.crashes > 0 {
            facts.push(format!(
                "fuzz: {} crash{}",
                r.crashes,
                if r.crashes == 1 { "" } else { "es" }
            ));
        }
        if r.alerts > 0 {
            facts.push(format!(
                "ZAP: {} alert{}",
                r.alerts,
                if r.alerts == 1 { "" } else { "s" }
            ));
        }
        if r.fault_failures > 0 {
            facts.push(format!(
                "faults: {} scenario{} failed",
                r.fault_failures,
                if r.fault_failures == 1 { "" } else { "s" }
            ));
        }
        html.push_str(&format!(
            r#"<div class="run-status st-{}"><b>{}</b> <span class="dim">· run {} · {}</span></div>"#,
            r.status(),
            match r.status() {
                "error" => format!("{} error{}", r.errors, if r.errors == 1 { "" } else { "s" }),
                "warning" => format!("{} warning{}", r.warnings, if r.warnings == 1 { "" } else { "s" }),
                "ok" => "No problems found".to_owned(),
                _ => "No evidence".to_owned(),
            },
            esc(&run.id),
            esc(&facts.join(" · ")),
        ));
    }
    if let Some(s) = run.stats.iter().find(|s| s.system == id) {
        let mut rows = String::new();
        if let Some(t) = &s.tests {
            rows.push_str(&format!(
                r#"<div class="rel-row">Tests: {} tests · pass rate {:.0}% (95% CI {:.0}–{:.0}%) over {} runs · {:.1} ± {:.1} s{}</div>"#,
                t.tests,
                t.pass_rate * 100.0,
                t.pass_rate_low * 100.0,
                t.pass_rate_high * 100.0,
                t.runs,
                t.mean_seconds,
                t.sd_seconds,
                if t.flaky > 0 { format!(" · {} flaky", t.flaky) } else { String::new() }
            ));
        }
        if let Some(f) = &s.fuzz {
            rows.push_str(&format!(
                r#"<div class="rel-row">Fuzzing: {} target{} · {} executions in {:.0} s · {} crash{} · {} hang{}</div>"#,
                f.targets,
                if f.targets == 1 { "" } else { "s" },
                f.execs,
                f.seconds,
                f.crashes,
                if f.crashes == 1 { "" } else { "es" },
                f.hangs,
                if f.hangs == 1 { "" } else { "s" },
            ));
        }
        if let Some(z) = &s.zap {
            rows.push_str(&format!(
                r#"<div class="rel-row">ZAP: {} high · {} medium · {} low · {} informational</div>"#,
                z.high, z.medium, z.low, z.info
            ));
        }
        if let Some(f) = &s.faults {
            rows.push_str(&format!(
                r#"<div class="rel-row">Fault injection: survived {} of {} scenarios</div>"#,
                f.survived, f.scenarios
            ));
        }
        if !rows.is_empty() {
            html.push_str(&format!(r#"<div class="sec"><div class="sec-h">Statistics<span class="sec-n">this System</span></div>{rows}</div>"#));
        }
    }
    let root_label = if findings.is_empty() {
        "Findings".to_owned()
    } else {
        format!("Findings<span class=\"sec-n\">{}</span>", findings.len())
    };
    html.push_str(&format!(
        r#"<div class="sec"><div class="sec-h">{root_label}</div></div>"#
    ));
    if findings.is_empty() {
        html.push_str(r#"<div class="panel-empty">No findings.</div>"#);
    }
    for f in findings {
        html.push_str(&finding_row(acf, f, root, f.system != id));
    }
    Some((problems, html))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pw_run::stats::Rollup;

    fn run() -> Run {
        Run {
            id: "20261031-120000".into(),
            revision: "abc".into(),
            snapshot: "s".into(),
            toolchain: vec![],
            acf: "a.acf".into(),
            systems: vec!["p".into(), "c".into()],
            suites: vec![],
            findings: vec![Finding {
                suite: Suite::Fuzz,
                system: "c".into(),
                stitch: Some("s".into()),
                severity: Severity::Error,
                title: "Hang in fuzz target `x`".into(),
                detail: "input <b>".into(),
                file: Some("src/lib.rs".into()),
                line: Some(7),
            }],
            stats: vec![],
            rollup: vec![
                Rollup {
                    system: "p".into(),
                    errors: 1,
                    warnings: 0,
                    infos: 0,
                    runs: 0,
                    passed_runs: 0,
                    crashes: 1,
                    alerts: 0,
                    fault_failures: 0,
                    evidence: 1,
                },
                Rollup {
                    system: "c".into(),
                    errors: 1,
                    warnings: 0,
                    infos: 0,
                    runs: 0,
                    passed_runs: 0,
                    crashes: 1,
                    alerts: 0,
                    fault_failures: 0,
                    evidence: 1,
                },
            ],
            rollup_engine: "bend".into(),
            session: None,
            islands: vec![],
            proofs: vec![],
            digests: Default::default(),
            seconds: 1.0,
        }
    }

    fn acf() -> pw_core::acf::ConceptFile {
        serde_json::from_value(json!({ "schemaVersion": 1, "blocks": [
            { "id": "p", "type": "core.abstract", "name": "Parent" },
            { "id": "c", "type": "core.abstract", "name": "Child" },
            { "id": "s", "type": "core.abstract", "name": "Stitch_S" } ] }))
        .unwrap()
    }

    #[test]
    fn errors_tab_lists_subtree_findings_with_location_and_stitch() {
        let (r, a) = (run(), acf());
        let ids: BTreeSet<String> = ["p".into(), "c".into()].into();
        let (n, html) = errors_tab(
            &a.document(&pw_core::registry::Registry::empty()).unwrap(),
            &r,
            "p",
            &ids,
            Path::new("/w"),
        )
        .unwrap();
        assert_eq!(n, 1);
        assert!(html.contains("1 error") && html.contains("Hang in fuzz target"));
        assert!(
            html.contains("src/lib.rs:7") && html.contains("Stitch_S") && html.contains(">Child<")
        );
        assert!(html.contains("input &lt;b&gt;"), "details are escaped");
        // A System with no evidence has no Errors tab.
        let none: BTreeSet<String> = ["s".into()].into();
        assert!(errors_tab(
            &a.document(&pw_core::registry::Registry::empty()).unwrap(),
            &r,
            "zzz",
            &none,
            Path::new("/w")
        )
        .is_none());
        // A Stitch shows the findings attributed to it.
        assert!(errors_tab(
            &a.document(&pw_core::registry::Registry::empty()).unwrap(),
            &r,
            "s",
            &none,
            Path::new("/w")
        )
        .is_some());
    }

    #[test]
    fn panel_shows_controls_progress_and_findings() {
        let (r, a) = (run(), acf());
        let state = PanelState {
            suites: &[Suite::Fuzz],
            running: true,
            log: &["fuzz: x".into()],
            scope: &[],
            repeat: 5,
            fuzz_seconds: 10.0,
            zap_minutes: 3,
        };
        let html = panel(
            Some(&a.document(&pw_core::registry::Registry::empty()).unwrap()),
            Some(&r),
            &state,
            Path::new("/w"),
        );
        assert!(
            html.contains("Running…") && html.contains("disabled") && html.contains("run-log live")
        );
        assert!(html.contains("every System with code") && html.contains("1 errors"));
        assert!(!html.contains("Session "));
        // A session run adds its islands and proofs.
        let mut s = run();
        s.session = Some("session.p".into());
        s.islands = vec![pw_run::session::IslandEvidence {
            roots: vec!["p".into()],
            boundary: vec![("c".into(), "stub".into(), "E1".into())],
            crates: vec![pw_run::session::CrateEvidence {
                system: "p".into(),
                package: "pw-p".into(),
                tier: "E1".into(),
                built: true,
                passed: 3,
                failed: 1,
                stub_failures: 1,
                set_aside: 0,
                stub_hits: vec!["c".into()],
                blocked: 0,
                note: String::new(),
            }],
            unresolved: vec![],
            undeclared_outbound: vec![],
            outside_callers: vec![],
            pack_limits: vec![],
            dangling: vec![],
            unattributed: vec![],
        }];
        s.proofs = vec![pw_run::proofs::ProofResult {
            contract: "contract.p".into(),
            reference: "proofs/P/M.lean#t".into(),
            module: "P.M".into(),
            theorem: "t".into(),
            status: "passing".into(),
            systems: vec!["p".into()],
        }];
        let html = panel(
            Some(&a.document(&pw_core::registry::Registry::empty()).unwrap()),
            Some(&s),
            &state,
            Path::new("/w"),
        );
        assert!(
            html.contains("Session session.p")
                && html.contains("<code>pw-p</code> 3 passed · 1 failed (1 at a stub)")
        );
        assert!(html.contains("<b>stub</b> · E1") && html.contains("<code>t</code> passing"));
        let html = panel(
            None,
            None,
            &PanelState {
                running: false,
                log: &[],
                ..state
            },
            Path::new("/w"),
        );
        assert!(html.contains("No runs yet") && html.contains(r#"seg active""#));
    }
}

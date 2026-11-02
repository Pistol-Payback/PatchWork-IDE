//! Session runs (ADR 0010): a session's islands, each suite run inside the island's boundary.
//!
//! - **tests** — every crate owned inside an island is built in an E1 projection: Stitches to
//!   Systems outside the island go through facades under the session's policies (`fault` acts
//!   as `pass` at E1 and is noted), Stitches to Systems inside stay real.
//! - **faults** — only the Stitches whose policy is `fault`, with the session's fault spec,
//!   where a fault point exists.
//! - **fuzz**, **zap** — the island's targets and server, as in plain runs.
//! - **proofs** — the Lean proofs named by contracts on the island's Systems and Stitches.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use pw_isolate::session::Session;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::stats::Raw;
use crate::{island, Context, Finding, Options, Outcome, Progress, Severity, Suite};

/// What one crate's isolated build achieved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CrateEvidence {
    pub system: String,
    pub package: String,
    /// `E1` when built against facades; `E0` when it could not be isolated (the note says why).
    pub tier: String,
    pub built: bool,
    pub passed: u32,
    pub failed: u32,
    pub stub_failures: u32,
    pub stub_hits: Vec<String>,
    /// Tests set aside because they reached a blocked Stitch.
    #[serde(default)]
    pub set_aside: u32,
    pub blocked: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// One island of a session run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct IslandEvidence {
    pub roots: Vec<String>,
    /// Boundary Stitches and the policy applied: (stitch, policy, enforced tier).
    pub boundary: Vec<(String, String, String)>,
    pub crates: Vec<CrateEvidence>,
    /// References inside the island the pack could not resolve (unknowns of the island: their
    /// destination may lie outside it), as `session plan` reports them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unresolved: Vec<pw_isolate::code::Unresolved>,
    /// References from the island out to items no declared Stitch's Endpoint names (from the
    /// plan; the crates' results above say what the isolated build actually did).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub undeclared_outbound: Vec<pw_isolate::code::CallCrossing>,
    /// References from outside into the island's items that no Endpoint names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside_callers: Vec<pw_isolate::code::CallCrossing>,
    /// The language pack's limits touching the island's files or crates.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pack_limits: Vec<pw_isolate::code::PackLimit>,
    /// References from the island into Work Space crates that name no item (broken or unknown).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dangling: Vec<pw_isolate::code::Dangling>,
    /// References from the island whose target lies in a file no System owns.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unattributed: Vec<pw_isolate::code::Unresolved>,
}

/// The blocks an island stands for: its members and every Stitch crossing its boundary or
/// inside it (what contracts may constrain).
pub fn island_blocks(i: &pw_isolate::IslandPlan) -> BTreeSet<String> {
    let mut b: BTreeSet<String> = i.members.iter().cloned().collect();
    b.extend(
        i.inbound
            .iter()
            .chain(&i.outbound)
            .chain(&i.internal)
            .map(|c| c.block.clone()),
    );
    b
}

/// The tests suite on a session's islands.
pub fn tests(
    opts: &Options,
    ctx: &Context,
    files: &[String],
    session: &Session,
    raw: &mut Raw,
    islands_out: &mut Vec<IslandEvidence>,
    progress: Progress,
) -> Result<Outcome, String> {
    let plan = session.plan(&ctx.acf, &ctx.registry);
    let mut findings = Vec::new();
    let policies: BTreeMap<String, String> = session
        .policies
        .iter()
        .map(|p| {
            (
                p.key(),
                if p.policy == "fault" {
                    "pass".to_owned()
                } else {
                    p.policy.clone()
                },
            )
        })
        .collect();
    for isl in &plan.islands {
        let inside: BTreeSet<String> = isl
            .members
            .iter()
            .filter(|m| ctx.membership.mappable.contains(*m))
            .cloned()
            .collect();
        let boundary = isl
            .inbound
            .iter()
            .chain(&isl.outbound)
            .map(|c| {
                let p = session.policy_of(&c.key()).to_owned();
                let external = ctx.membership.external_systems.contains(&c.provider);
                let tier = match (p.as_str(), isl.outbound.iter().any(|o| o.key() == c.key())) {
                    ("pass", _) => "—",
                    ("fault", _) => "E2 where a fault point exists",
                    (_, true) if external => {
                        "E0 (external: packages outside the Work Space are not substituted)"
                    }
                    (_, true) => "E1",
                    (_, false) => "E0 (inbound: callers are outside the island)",
                };
                (c.key(), p, tier.to_owned())
            })
            .collect();
        let mut crates = Vec::new();
        for c in ctx
            .membership
            .crates
            .iter()
            .filter(|c| inside.contains(&c.owner))
        {
            let t = Instant::now();
            progress(&format!("tests: {} in isolation (E1)", c.name));
            let ev = match island::run(opts, ctx, files, &c.owner, &policies, "pass", &inside) {
                Ok(r) => {
                    findings.extend(island::findings(&r));
                    let stitch_of = |hit: &str| {
                        pw_isolate::session::parse_key(hit).map(|(s, _, _)| s.to_owned())
                    };
                    for hit in &r.stub_hits {
                        findings.push(Finding {
                            suite: Suite::Tests,
                            system: r.system.clone(),
                            stitch: stitch_of(hit),
                            severity: Severity::Info,
                            title: format!("Stub reached: {hit}"),
                            detail: "A test reached this Stitch's stub, so the substitution was live; the test's failure at the stub is expected under the `stub` policy.".into(),
                            file: None,
                            line: None,
                        });
                    }
                    for hit in &r.blocked_hits {
                        findings.push(Finding {
                            suite: Suite::Tests,
                            system: r.system.clone(),
                            stitch: stitch_of(hit),
                            severity: Severity::Info,
                            title: format!("Blocked Stitch reached: {hit}"),
                            detail: "A test reached this blocked Stitch's stand-in; under `block` the real code is not compiled into the island, so the test is set aside, not failed.".into(),
                            file: None,
                            line: None,
                        });
                    }
                    let expected = r.stub_failures + r.blocked_failures;
                    if r.failed > expected {
                        findings.push(Finding {
                            suite: Suite::Tests,
                            system: r.system.clone(),
                            stitch: None,
                            severity: Severity::Error,
                            title: format!("{} test(s) fail in isolation", r.failed - expected),
                            detail: format!("`{}` built against facades (E1) of the crates its outbound Stitches reach. Failures not at a stub:\n{}", r.package, r.command.join(" ")),
                            file: None,
                            line: None,
                        });
                    }
                    let t_raw = raw.tests.entry(r.system.clone()).or_default();
                    t_raw.runs += 1;
                    t_raw.tests = t_raw.tests.max(r.passed + r.failed);
                    if r.built && r.failed == expected {
                        t_raw.passed_runs += 1;
                    }
                    t_raw.seconds.push(t.elapsed().as_secs_f64());
                    CrateEvidence {
                        system: r.system.clone(),
                        package: r.package.clone(),
                        tier: "E1".into(),
                        built: r.built,
                        passed: r.passed,
                        failed: r.failed,
                        stub_failures: r.stub_failures,
                        set_aside: r.blocked_failures,
                        stub_hits: r.stub_hits.clone(),
                        blocked: r.blocked.len() as u32,
                        note: r.unsupported.join("; "),
                    }
                }
                Err(e) => CrateEvidence {
                    system: c.owner.clone(),
                    package: c.name.clone(),
                    tier: "E0".into(),
                    built: false,
                    passed: 0,
                    failed: 0,
                    stub_failures: 0,
                    set_aside: 0,
                    stub_hits: vec![],
                    blocked: 0,
                    note: e,
                },
            };
            crates.push(ev);
        }
        let code = pw_isolate::code::island_code(&ctx.membership, &isl.members);
        islands_out.push(IslandEvidence {
            roots: isl.roots.clone(),
            boundary,
            crates,
            unresolved: code.unresolved,
            undeclared_outbound: code.undeclared_outbound,
            outside_callers: code.outside_callers,
            pack_limits: code.pack_limits,
            dangling: code.dangling,
            unattributed: code.unattributed,
        });
    }
    if islands_out.iter().all(|i| i.crates.is_empty()) {
        return Ok(Outcome::Skipped(
            "no crate is owned inside the session's islands".into(),
        ));
    }
    Ok(Outcome::Ran(findings))
}

/// The session's `fault` policies as fault rules (policy key → `error@0.5`, …): a key without
/// an Endpoint applies to every fault point in that direction.
pub fn fault_rules(session: &Session) -> BTreeMap<String, String> {
    session
        .policies
        .iter()
        .filter(|p| p.policy == "fault")
        .map(|p| (p.key(), p.fault.clone().unwrap_or_else(|| "error".into())))
        .collect()
}

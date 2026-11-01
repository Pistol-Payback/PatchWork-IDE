//! Statistics: per-System evidence (test pass rates with 95 % Wilson intervals, run-time
//! spread, flaky and failing tests, fuzz executions and crashes, ZAP alerts by risk, fault
//! scenarios survived) and the roll-up of each System's subtree. The roll-up is computed by a
//! Bend kernel generated from the System tree (`analysis/bend/rollup.bend` is its template) and
//! checked against a Rust mirror; the run records which engine's numbers it kept.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Context, Finding, Severity};

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TestRaw {
    pub runs: u32,
    pub passed_runs: u32,
    pub tests: u32,
    pub failing: u32,
    pub flaky: u32,
    pub seconds: Vec<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FuzzRaw {
    pub targets: u32,
    pub execs: u64,
    pub seconds: f64,
    pub crashes: u32,
    pub hangs: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ZapRaw {
    pub high: u32,
    pub medium: u32,
    pub low: u32,
    pub info: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProofRaw {
    pub checked: u32,
    pub passed: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FaultRaw {
    pub scenarios: u32,
    pub survived: u32,
}

/// What the suites measured, per System, before statistics.
#[derive(Debug, Default)]
pub struct Raw {
    pub tests: BTreeMap<String, TestRaw>,
    pub build_failed: BTreeSet<String>,
    pub fuzz: BTreeMap<String, FuzzRaw>,
    pub zap: BTreeMap<String, ZapRaw>,
    pub faults: BTreeMap<String, FaultRaw>,
    pub proofs: BTreeMap<String, ProofRaw>,
}

/// 95 % Wilson score interval for `k` successes in `n` trials.
pub fn wilson(k: u32, n: u32) -> (f64, f64) {
    if n == 0 {
        return (0.0, 1.0);
    }
    let (k, n, z) = (f64::from(k), f64::from(n), 1.959_964);
    let p = k / n;
    let denom = 1.0 + z * z / n;
    let centre = p + z * z / (2.0 * n);
    let spread = z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt();
    (
        ((centre - spread) / denom).max(0.0),
        ((centre + spread) / denom).min(1.0),
    )
}

pub fn mean_sd(xs: &[f64]) -> (f64, f64) {
    if xs.is_empty() {
        return (0.0, 0.0);
    }
    let n = xs.len() as f64;
    let mean = xs.iter().sum::<f64>() / n;
    let var = if xs.len() > 1 {
        xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0)
    } else {
        0.0
    };
    (mean, var.sqrt())
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TestStats {
    pub runs: u32,
    pub passed_runs: u32,
    pub tests: u32,
    pub failing: u32,
    pub flaky: u32,
    /// Share of runs in which every test passed, with its 95 % Wilson interval.
    pub pass_rate: f64,
    pub pass_rate_low: f64,
    pub pass_rate_high: f64,
    pub mean_seconds: f64,
    pub sd_seconds: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub error: u32,
    pub warning: u32,
    pub info: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SystemStats {
    pub system: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<TestStats>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuzz: Option<FuzzRaw>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zap: Option<ZapRaw>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faults: Option<FaultRaw>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proofs: Option<ProofRaw>,
    pub findings: Counts,
}

pub fn per_system(ctx: &Context, raw: &Raw, findings: &[Finding]) -> Vec<SystemStats> {
    let mut out = Vec::new();
    for sys in ctx.membership.mappable.iter() {
        let mut counts = Counts::default();
        for f in findings.iter().filter(|f| &f.system == sys) {
            match f.severity {
                Severity::Error => counts.error += 1,
                Severity::Warning => counts.warning += 1,
                Severity::Info => counts.info += 1,
            }
        }
        let tests = raw.tests.get(sys).map(|t| {
            let (low, high) = wilson(t.passed_runs, t.runs);
            let (mean, sd) = mean_sd(&t.seconds);
            TestStats {
                runs: t.runs,
                passed_runs: t.passed_runs,
                tests: t.tests,
                failing: t.failing,
                flaky: t.flaky,
                pass_rate: if t.runs == 0 {
                    0.0
                } else {
                    f64::from(t.passed_runs) / f64::from(t.runs)
                },
                pass_rate_low: low,
                pass_rate_high: high,
                mean_seconds: mean,
                sd_seconds: sd,
            }
        });
        let s = SystemStats {
            system: sys.clone(),
            tests,
            fuzz: raw.fuzz.get(sys).cloned(),
            zap: raw.zap.get(sys).cloned(),
            faults: raw.faults.get(sys).cloned(),
            proofs: raw.proofs.get(sys).cloned(),
            findings: counts,
        };
        if s.tests.is_some()
            || s.fuzz.is_some()
            || s.zap.is_some()
            || s.faults.is_some()
            || s.proofs.is_some()
            || s.findings.error + s.findings.warning + s.findings.info > 0
        {
            out.push(s);
        }
    }
    out
}

/// A System's subtree totals: what the graph shows for it at any level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Rollup {
    pub system: String,
    pub errors: u32,
    pub warnings: u32,
    pub infos: u32,
    pub runs: u32,
    pub passed_runs: u32,
    /// Fuzz crashes and hangs.
    pub crashes: u32,
    /// ZAP alerts (high, medium and low).
    pub alerts: u32,
    /// Fault scenarios not survived.
    pub fault_failures: u32,
    /// Pieces of evidence: test runs, fuzz targets, ZAP alerts, fault scenarios.
    pub evidence: u32,
}

impl Rollup {
    /// `error`, `warning`, `ok` (evidence and no problems) or `none` (no evidence).
    pub fn status(&self) -> &'static str {
        if self.errors > 0 {
            "error"
        } else if self.warnings > 0 {
            "warning"
        } else if self.evidence > 0 {
            "ok"
        } else {
            "none"
        }
    }
}

const FIELDS: usize = 9;

fn own(s: Option<&SystemStats>) -> [u32; FIELDS] {
    let Some(s) = s else { return [0; FIELDS] };
    let t = s.tests.as_ref();
    let fz = s.fuzz.as_ref();
    let z = s.zap.as_ref();
    let f = s.faults.as_ref();
    [
        s.findings.error,
        s.findings.warning,
        s.findings.info,
        t.map_or(0, |t| t.runs),
        t.map_or(0, |t| t.passed_runs),
        fz.map_or(0, |f| f.crashes + f.hangs),
        z.map_or(0, |z| z.high + z.medium + z.low),
        f.map_or(0, |f| f.scenarios - f.survived),
        t.map_or(0, |t| t.runs)
            + fz.map_or(0, |f| f.targets)
            + z.map_or(0, |z| z.high + z.medium + z.low + z.info)
            + f.map_or(0, |f| f.scenarios)
            + s.proofs.as_ref().map_or(0, |p| p.checked),
    ]
}

fn to_rollup(system: &str, v: [u32; FIELDS]) -> Rollup {
    Rollup {
        system: system.to_owned(),
        errors: v[0],
        warnings: v[1],
        infos: v[2],
        runs: v[3],
        passed_runs: v[4],
        crashes: v[5],
        alerts: v[6],
        fault_failures: v[7],
        evidence: v[8],
    }
}

/// The Rust mirror: subtree sums, bounded by the number of Systems (the tree is acyclic by
/// `block.tree-acyclic`; the bound keeps a malformed ACF from looping).
pub fn rollup_rust(ctx: &Context, stats: &[SystemStats]) -> Vec<Rollup> {
    let by: BTreeMap<&str, &SystemStats> = stats.iter().map(|s| (s.system.as_str(), s)).collect();
    fn sum(
        id: &str,
        ctx: &Context,
        by: &BTreeMap<&str, &SystemStats>,
        depth: usize,
        out: &mut Vec<Rollup>,
    ) -> [u32; FIELDS] {
        let mut v = own(by.get(id).copied());
        if depth <= ctx.membership.mappable.len() {
            for c in ctx.children.get(id).into_iter().flatten() {
                let cv = sum(c, ctx, by, depth + 1, out);
                for i in 0..FIELDS {
                    v[i] += cv[i];
                }
            }
        }
        out.push(to_rollup(id, v));
        v
    }
    let mut out = Vec::new();
    for r in &ctx.roots {
        sum(r, ctx, &by, 0, &mut out);
    }
    out.sort_by(|a, b| a.system.cmp(&b.system));
    out.dedup_by(|a, b| a.system == b.system);
    out
}

/// Totals of blocks that own no code but contain Systems through forward links — groups
/// (ADR 0011). A group sums the own counters of the **distinct** Systems it contains, so a
/// System reached through two paths counts once. Computed in Rust only: the Bend kernel folds
/// the ownership tree, where every System has one parent.
pub fn group_rollups(
    acf: &pw_core::acf::ConceptFile,
    reg: &pw_core::registry::Registry,
    stats: &[SystemStats],
) -> Vec<Rollup> {
    let by: BTreeMap<&str, &SystemStats> = stats.iter().map(|s| (s.system.as_str(), s)).collect();
    let systems: BTreeSet<&str> = acf
        .blocks
        .iter()
        .filter(|b| reg.is_crossing_side(&b.ty))
        .map(|b| b.id.as_str())
        .collect();
    let mut out = Vec::new();
    for b in acf
        .blocks
        .iter()
        .filter(|b| !systems.contains(b.id.as_str()))
    {
        let inside: Vec<String> = pw_isolate::island(acf, reg, &[b.id.as_str()])
            .into_iter()
            .filter(|x| systems.contains(x.as_str()))
            .collect();
        if inside.is_empty() || !pw_isolate::is_group(acf, reg, &b.id) {
            continue;
        }
        let mut v = [0; FIELDS];
        for s in &inside {
            let o = own(by.get(s.as_str()).copied());
            for i in 0..FIELDS {
                v[i] += o[i];
            }
        }
        out.push(to_rollup(&b.id, v));
    }
    out
}

const KERNEL: &str = include_str!("../../../analysis/bend/rollup.bend");

/// The Bend program for this System tree: the kernel plus a `main` holding the tree as a
/// first-child / next-sibling structure of own counters.
pub fn bend_program(ctx: &Context, stats: &[SystemStats]) -> (String, Vec<String>) {
    let by: BTreeMap<&str, &SystemStats> = stats.iter().map(|s| (s.system.as_str(), s)).collect();
    let mut ids = Vec::new();
    fn node(
        ids_here: &[String],
        ctx: &Context,
        by: &BTreeMap<&str, &SystemStats>,
        ids: &mut Vec<String>,
        depth: usize,
    ) -> String {
        let Some((first, rest)) = ids_here.split_first() else {
            return "Sys/Nil".into();
        };
        let idx = ids.len();
        ids.push(first.clone());
        let kids = if depth <= ctx.membership.mappable.len() {
            ctx.children.get(first).cloned().unwrap_or_default()
        } else {
            vec![]
        };
        let v = own(by.get(first.as_str()).copied());
        let child = node(&kids, ctx, by, ids, depth + 1);
        let next = node(rest, ctx, by, ids, depth);
        format!(
            "Sys/Node {{ idx: {idx}, e: {}, w: {}, i: {}, r: {}, p: {}, c: {}, a: {}, f: {}, v: {}, child: {child}, next: {next} }}",
            v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7], v[8]
        )
    }
    let tree = node(&ctx.roots, ctx, &by, &mut ids, 0);
    let kernel = KERNEL.split("\ndef main").next().unwrap_or(KERNEL);
    (
        format!(
            "{kernel}\ndef main():\n  tree = {tree}\n  (t, rows) = roll(tree)\n  return rows\n"
        ),
        ids,
    )
}

/// Parse `Result: [n, n, …]` rows of (idx + counters).
pub fn parse_bend(output: &str, ids: &[String]) -> Result<Vec<Rollup>, String> {
    let line = output
        .lines()
        .find_map(|l| l.trim().strip_prefix("Result:"))
        .ok_or("no `Result:` line")?;
    let nums: Vec<u32> = line
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().map_err(|_| format!("bad number `{s}`")))
        .collect::<Result<_, _>>()?;
    if !nums.len().is_multiple_of(FIELDS + 1) {
        return Err(format!(
            "{} numbers is not a whole number of rows",
            nums.len()
        ));
    }
    let mut out: Vec<Rollup> = nums
        .chunks(FIELDS + 1)
        .map(|row| {
            let id = ids.get(row[0] as usize).ok_or("row index out of range")?;
            let mut v = [0; FIELDS];
            v.copy_from_slice(&row[1..]);
            Ok(to_rollup(id, v))
        })
        .collect::<Result<_, &str>>()?;
    out.sort_by(|a, b| a.system.cmp(&b.system));
    out.dedup_by(|a, b| a.system == b.system);
    Ok(out)
}

/// Roll up with Bend, checked by the Rust mirror. Returns the roll-up and the engine kept.
pub fn rollup(ctx: &Context, stats: &[SystemStats], dir: &Path) -> (Vec<Rollup>, String) {
    let rust = rollup_rust(ctx, stats);
    let (program, ids) = bend_program(ctx, stats);
    let path = dir.join("rollup.bend");
    if let Err(e) = std::fs::write(&path, &program) {
        return (rust, format!("rust (bend not run: {e})"));
    }
    let out = Command::new("bend").arg("run-rs").arg(&path).output();
    match out {
        Err(e) => (rust, format!("rust (bend unavailable: {e})")),
        Ok(o) => match parse_bend(&String::from_utf8_lossy(&o.stdout), &ids) {
            Ok(b) if b == rust => (b, "bend (checked by the Rust mirror)".into()),
            Ok(_) => (
                rust,
                "rust (bend disagreed with the Rust mirror; kept Rust)".into(),
            ),
            Err(e) => (rust, format!("rust (bend output unreadable: {e})")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PatchWork's fixture plugins (`tests/fixtures/plugins`): test data, never the default plugins.
    fn fixture_plugins() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins")
    }

    #[test]
    fn wilson_intervals_behave_at_the_edges() {
        let (l, h) = wilson(5, 5);
        assert!(l > 0.5 && l < 0.6 && (h - 1.0).abs() < 1e-9, "{l} {h}");
        let (l, h) = wilson(0, 5);
        assert!(l.abs() < 1e-9 && h > 0.4 && h < 0.5);
        assert_eq!(wilson(0, 0), (0.0, 1.0));
        let (m, s) = mean_sd(&[1.0, 2.0, 3.0]);
        assert!((m - 2.0).abs() < 1e-9 && (s - 1.0).abs() < 1e-9);
    }

    #[test]
    fn bend_rows_parse_into_rollups() {
        let ids = vec!["a".to_owned(), "b".to_owned()];
        let r = parse_bend(
            "Result: [0, 1, 0, 0, 5, 5, 0, 0, 0, 5, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0]",
            &ids,
        )
        .unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].system.as_str(), r[0].errors, r[0].runs), ("a", 1, 5));
        assert_eq!(r[0].status(), "error");
        assert_eq!(r[1].status(), "warning");
        assert!(parse_bend("nothing", &ids).is_err());
    }

    #[test]
    fn a_group_counts_each_system_it_contains_once() {
        let reg = pw_plugins::load(&[fixture_plugins()]).registry;
        // B is in both groups, and the outer group includes the inner one as well as B.
        let acf: pw_core::acf::ConceptFile = serde_json::from_value(serde_json::json!({ "schemaVersion": 1, "roots": ["sys.top", "grp.outer"], "blocks": [
            { "id": "sys.top", "type": "fx.system", "links": { "subsystems": ["sys.a", "sys.b", "grp.inner"] } },
            { "id": "grp.inner", "type": "fx.group", "links": { "includes": ["sys.a", "sys.b"] } },
            { "id": "grp.outer", "type": "fx.group", "links": { "includes": ["grp.inner", "sys.b"] } },
            { "id": "sys.a", "type": "fx.system" },
            { "id": "sys.b", "type": "fx.system" }
        ] })).unwrap();
        let errors = |system: &str, error: u32| SystemStats {
            system: system.into(),
            tests: None,
            fuzz: None,
            zap: None,
            faults: None,
            proofs: None,
            findings: Counts {
                error,
                warning: 0,
                info: 0,
            },
        };
        let g = group_rollups(&acf, &reg, &[errors("sys.a", 1), errors("sys.b", 2)]);
        let of = |id: &str| g.iter().find(|r| r.system == id).map(|r| r.errors);
        assert_eq!(of("grp.inner"), Some(3));
        assert_eq!(of("grp.outer"), Some(3), "B reached twice counts once");
        assert_eq!(
            of("sys.top"),
            None,
            "Systems roll up through the ownership tree"
        );
    }
}

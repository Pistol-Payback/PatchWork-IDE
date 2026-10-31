//! Proofs suite (ADR 0010): the Lean theorems named by the contracts that constrain an island's
//! Systems and Stitches. Each `proof` verification's `ref` (`proofs/<Lib>/<Mod>.lean#Name`) names
//! a module and a theorem; the module is built with `lake` in the proofs project. A failed build
//! or a missing theorem is an error on the constrained Systems; `sorry` makes a proof
//! incomplete (a warning); `planned` proofs are reported as planned, never as passing.
//! A proof is about its Lean model; the contract says what that model stands for.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::stats::Raw;
use crate::{Context, Finding, Options, Outcome, Progress, Severity, Suite};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProofResult {
    pub contract: String,
    /// `proofs/PatchWorkProofs/Isolation.lean#island_mono_sel`.
    pub reference: String,
    pub module: String,
    pub theorem: String,
    /// `passing`, `failing`, `incomplete` (uses `sorry`), `missing` (no such theorem) or
    /// `planned`.
    pub status: String,
    /// Constrained blocks inside the island.
    pub systems: Vec<String>,
}

#[derive(Deserialize)]
struct Contract {
    id: String,
    #[serde(default)]
    constrains: Vec<String>,
    #[serde(default)]
    verification: Vec<Verification>,
}

#[derive(Deserialize)]
struct Verification {
    kind: String,
    #[serde(rename = "ref")]
    reference: String,
    #[serde(default)]
    status: String,
}

/// `proofs/PatchWorkProofs/Isolation.lean#a.b` → (`proofs`, `PatchWorkProofs.Isolation`, file, `b`).
fn parse_ref(r: &str) -> Option<(String, String, String, String)> {
    let (file, name) = r.split_once('#')?;
    let file = file.trim();
    let rel = file.strip_suffix(".lean")?;
    let (project, module) = rel.split_once('/')?;
    Some((
        project.to_owned(),
        module.replace('/', "."),
        file.to_owned(),
        name.rsplit('.').next().unwrap_or(name).trim().to_owned(),
    ))
}

/// Contracts constraining `blocks` (Systems and Stitches of the island), with their proofs.
pub fn targets(contracts_dir: &Path, blocks: &BTreeSet<String>) -> Vec<ProofResult> {
    let mut out = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(contracts_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    files.sort();
    for f in files
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
    {
        let Ok(c) = std::fs::read_to_string(f)
            .map_err(|_| ())
            .and_then(|t| serde_json::from_str::<Contract>(&t).map_err(|_| ()))
        else {
            continue;
        };
        let systems: Vec<String> = c
            .constrains
            .iter()
            .filter(|b| blocks.contains(*b))
            .cloned()
            .collect();
        if systems.is_empty() {
            continue;
        }
        for v in c.verification.iter().filter(|v| v.kind == "proof") {
            let Some((_, module, _, theorem)) = parse_ref(&v.reference) else {
                continue;
            };
            out.push(ProofResult {
                contract: c.id.clone(),
                reference: v.reference.clone(),
                module,
                theorem,
                status: if v.status == "planned" {
                    "planned".into()
                } else {
                    String::new()
                },
                systems: systems.clone(),
            });
        }
    }
    out
}

/// `lake` on `PATH`, else in elan's default location (`~/.elan/bin`), which GUI apps and some
/// shells do not have on `PATH`.
pub fn lake() -> std::path::PathBuf {
    let name = if cfg!(windows) { "lake.exe" } else { "lake" };
    let on_path = std::env::var_os("PATH")
        .map(|p| {
            std::env::split_paths(&p)
                .map(|d| d.join(name))
                .any(|f| f.is_file())
        })
        .unwrap_or(false);
    if on_path {
        return name.into();
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    match home.map(|h| std::path::Path::new(&h).join(".elan/bin").join(name)) {
        Some(p) if p.is_file() => p,
        _ => name.into(),
    }
}

/// Build each module once and grade every proof.
pub fn run(
    opts: &Options,
    ctx: &Context,
    blocks: &BTreeSet<String>,
    raw: &mut Raw,
    results: &mut Vec<ProofResult>,
    progress: Progress,
) -> Result<Outcome, String> {
    let contracts_dir = opts
        .acf_path
        .parent()
        .unwrap_or(Path::new("."))
        .join("contracts");
    let mut proofs = targets(&contracts_dir, blocks);
    if proofs.is_empty() {
        return Ok(Outcome::Skipped(
            "no contract on this island names a Lean proof".into(),
        ));
    }
    let mut built: BTreeMap<String, (bool, String)> = BTreeMap::new();
    let mut findings = Vec::new();
    for p in proofs.iter_mut().filter(|p| p.status.is_empty()) {
        let Some((project, module, file, theorem)) = parse_ref(&p.reference) else {
            continue;
        };
        let project_dir = opts.root.join(&project);
        if !built.contains_key(&module) {
            progress(&format!("proofs: lake build {module}"));
            let o = Command::new(lake())
                .args(["build", &module])
                .current_dir(&project_dir)
                .output()
                .map_err(|e| format!("lake (Lean) is not available: {e}"))?;
            let log = format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            built.insert(module.clone(), (o.status.success(), log));
        }
        let (ok, log) = &built[&module];
        let text = std::fs::read_to_string(opts.root.join(&file)).unwrap_or_default();
        let declared = ["theorem", "lemma", "def", "instance"].iter().any(|k| {
            text.contains(&format!("{k} {theorem}")) || text.contains(&format!("{k} {theorem} "))
        });
        p.status = if !ok {
            "failing".into()
        } else if !declared {
            "missing".into()
        } else if log.contains("declaration uses 'sorry'") && log.contains(&theorem) {
            "incomplete".into()
        } else {
            "passing".into()
        };
        let _ = ctx;
        for s in &p.systems {
            let r = raw.proofs.entry(s.clone()).or_default();
            r.checked += 1;
            if p.status == "passing" {
                r.passed += 1;
            }
        }
        let (severity, title) = match p.status.as_str() {
            "failing" => (
                Severity::Error,
                format!("Proof does not build: {} ({})", p.theorem, p.contract),
            ),
            "missing" => (
                Severity::Error,
                format!(
                    "Proof not found: `{}` in {} ({})",
                    p.theorem, p.module, p.contract
                ),
            ),
            "incomplete" => (
                Severity::Warning,
                format!("Proof uses `sorry`: {} ({})", p.theorem, p.contract),
            ),
            _ => continue,
        };
        let detail = log
            .lines()
            .filter(|l| l.contains("error") || l.contains("sorry"))
            .take(12)
            .collect::<Vec<_>>()
            .join("\n");
        for s in &p.systems {
            findings.push(Finding {
                suite: Suite::Proofs,
                system: s.clone(),
                stitch: None,
                severity,
                title: title.clone(),
                detail: format!("{}\n{detail}", p.reference),
                file: Some(file.clone()),
                line: None,
            });
        }
    }
    results.extend(proofs);
    Ok(Outcome::Ran(findings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_name_a_module_and_a_theorem() {
        assert_eq!(
            parse_ref("proofs/PatchWorkProofs/SystemGraph.lean#SystemGraph.check_iff"),
            Some((
                "proofs".into(),
                "PatchWorkProofs.SystemGraph".into(),
                "proofs/PatchWorkProofs/SystemGraph.lean".into(),
                "check_iff".into()
            ))
        );
        assert_eq!(parse_ref("crates/x.rs#t"), None);
    }

    #[test]
    fn the_isolation_islands_contracts_name_its_proofs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let blocks: BTreeSet<String> = ["sys.isolate".to_owned()].into();
        let t = targets(&root.join("architecture/contracts"), &blocks);
        let theorems: Vec<&str> = t.iter().map(|p| p.theorem.as_str()).collect();
        assert!(theorems.contains(&"island_mono_sel"), "{theorems:?}");
        assert!(t.iter().all(|p| p.module == "PatchWorkProofs.Isolation"));
    }
}

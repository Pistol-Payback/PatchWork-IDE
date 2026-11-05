//! Impact engine (Phase 3, `sys.impact`; `docs/contracts/evidence.md`, schema
//! `schemas/impact-report.schema.json`): what a change could affect.
//!
//! **Potential reach** walks the language pack's resolved references *backwards* from the
//! target's items — their callers, their callers' callers — bounded by depth and size. Items
//! roll up to the Systems that own them; every step from one System's code into another's names
//! the Stitch it crosses. Contracts on what is reached give proof obligations; the crates
//! reached give the tests to run. **Unknowns are never omitted** (`impact.unknowns-surfaced`):
//! calls the syntax tier cannot resolve (method calls, trait dispatch, macro output), source
//! files in other languages, and the absence of observed (runtime) reach are listed every time
//! they apply. Frequency never stands in for criticality: `observed` stays empty until coverage
//! runs are ingested.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use pw_core::acf::ConceptFile;
use pw_index::{class, Facts};
use pw_isolate::code::Membership;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub mod select;

/// Default bounds of a walk (hard rule 6: every walk is bounded and says when it was cut).
pub const MAX_DEPTH: u32 = 8;
pub const MAX_ITEMS: usize = 5000;

/// A block the change could reach: an item (qualified path), a Stitch or a System.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Reached {
    pub block: String,
    /// The System that owns it (for a Stitch: its caller, where the effect arrives).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// Call steps from the target (1 = a direct caller).
    pub distance: u32,
    /// The path from the target: items and the Stitches crossed.
    pub via: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub criticality: Option<String>,
}

/// Something the analysis could not resolve (schema `unknowns`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Unknown {
    /// `dynamicDispatch`, `reflection`, `unindexedLanguage`, `unobservedPath`,
    /// `externalService` or `staleEvidence`.
    pub kind: String,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// An impact report (`schemas/impact-report.schema.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub target: String,
    /// The workspace store revision (0: the working tree as it is; no store revisions yet).
    pub revision: u64,
    pub analysis: String,
    pub potential: Vec<Reached>,
    /// Runtime reach per named workload: empty until coverage runs are ingested.
    pub observed: Vec<serde_json::Value>,
    pub contracts: Vec<String>,
    pub proof_obligations: Vec<String>,
    pub recommended_tests: Vec<String>,
    pub unknowns: Vec<Unknown>,
    pub truncated: bool,
}

/// What an impact analysis reads.
pub struct Input<'a> {
    pub acf: &'a ConceptFile,
    pub membership: &'a Membership,
    pub facts: &'a Facts,
    /// `architecture/contracts` (contracts constraining what is reached), when there is one.
    pub contracts_dir: Option<&'a Path>,
}

/// Items a qualified path names (re-exports followed); a type, trait or module brings the
/// items inside it (its methods change with it).
pub fn items_for_symbol(facts: &Facts, symbol: &str) -> Vec<String> {
    let Some(e) = facts.entity(symbol) else {
        return vec![];
    };
    let mut out = vec![e.path.clone()];
    if e.is(class::CONTAINER) || e.is(class::MODULE) {
        let prefix = format!("{}::", e.path);
        out.extend(
            facts
                .entities
                .iter()
                .filter(|x| x.path.starts_with(&prefix) && !x.is(class::IMPL) && !x.is(class::PART))
                .map(|x| x.path.clone()),
        );
    }
    out.sort();
    out.dedup();
    out
}

/// The innermost item spanning `line` of `file` (functions and methods before containers).
pub fn item_at(facts: &Facts, file: &str, line: u32) -> Option<String> {
    facts
        .entities
        .iter()
        .filter(|e| e.file == file && !e.is(class::IMPL) && !e.is(class::PART))
        .filter(|e| e.span.start_line <= line && line <= e.span.end_line)
        .min_by_key(|e| e.span.end_line - e.span.start_line)
        .map(|e| e.path.clone())
}

/// Items spanning any of the changed lines: `(file, [(first, last)])`.
pub fn items_for_lines(facts: &Facts, changes: &[(String, Vec<(u32, u32)>)]) -> Vec<String> {
    let mut out = BTreeSet::new();
    for (file, ranges) in changes {
        for &(a, b) in ranges {
            for line in a..=b.max(a) {
                if let Some(i) = item_at(facts, file, line) {
                    out.insert(i);
                }
            }
        }
    }
    out.into_iter().collect()
}

/// Changed line ranges per file from `git diff -U0` output (new-side lines; a pure deletion
/// counts as the line where it happened).
pub fn parse_diff(text: &str) -> Vec<(String, Vec<(u32, u32)>)> {
    let mut out: Vec<(String, Vec<(u32, u32)>)> = Vec::new();
    for line in text.lines() {
        if let Some(path) = line.strip_prefix("+++ ") {
            let path = path.strip_prefix("b/").unwrap_or(path);
            if path != "/dev/null" {
                out.push((path.trim().to_owned(), vec![]));
            }
        } else if let Some(rest) = line.strip_prefix("@@ ") {
            // @@ -a,b +c,d @@
            let Some(new) = rest.split_whitespace().find(|p| p.starts_with('+')) else {
                continue;
            };
            let new = &new[1..];
            let (start, count) = match new.split_once(',') {
                Some((s, c)) => (s.parse::<u32>().unwrap_or(0), c.parse::<u32>().unwrap_or(1)),
                None => (new.parse::<u32>().unwrap_or(0), 1),
            };
            if let Some((_, ranges)) = out.last_mut() {
                let end = start + count.max(1) - 1;
                ranges.push((start.max(1), end.max(1)));
            }
        }
    }
    out.retain(|(_, r)| !r.is_empty());
    out
}

/// Callers of each item (by the item they name, re-exports followed): `(caller, kind)`.
fn callers_index(facts: &Facts) -> BTreeMap<String, Vec<String>> {
    let mut idx: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in facts.references.iter().filter(|r| r.kind != "use") {
        let (Some(from), Some(to)) = (&r.from, &r.resolved) else {
            continue;
        };
        let to = facts
            .entity(to)
            .map_or_else(|| to.clone(), |e| e.path.clone());
        let list = idx.entry(to).or_default();
        if !list.contains(from) {
            list.push(from.clone());
        }
    }
    idx
}

/// The Stitch a step from caller item `a` to callee item `b` crosses: the one referencing the
/// Endpoint whose symbol is exactly `b` (ADR 0013). A crossing through any other item is still
/// reached, but names no Stitch (the boundary allows it; no Endpoint is it).
fn stitch_between(m: &Membership, a: &str, b: &str) -> Option<String> {
    m.calls
        .iter()
        .find(|c| c.from == a && c.to == b)?
        .stitch
        .clone()
}

/// Potential reach of `start` items: every item that calls into them, transitively.
/// Returns (item, distance, via) and whether a bound cut the walk.
pub fn reach(
    input: &Input,
    start: &[String],
    max_depth: u32,
    max_items: usize,
) -> (Vec<(String, u32, Vec<String>)>, bool) {
    walk(
        input,
        &callers_index(input.facts),
        start,
        max_depth,
        max_items,
    )
}

/// [`reach`] over a callers index already built, so many walks build it once.
fn walk(
    input: &Input,
    callers: &BTreeMap<String, Vec<String>>,
    start: &[String],
    max_depth: u32,
    max_items: usize,
) -> (Vec<(String, u32, Vec<String>)>, bool) {
    let m = input.membership;
    let mut seen: BTreeSet<String> = start.iter().cloned().collect();
    let mut queue: VecDeque<(String, u32, Vec<String>)> = start
        .iter()
        .map(|s| (s.clone(), 0, vec![s.clone()]))
        .collect();
    let mut out = Vec::new();
    let mut truncated = false;
    while let Some((item, d, via)) = queue.pop_front() {
        if d >= max_depth {
            if callers.get(&item).is_some_and(|c| !c.is_empty()) {
                truncated = true;
            }
            continue;
        }
        for caller in callers.get(&item).into_iter().flatten() {
            if !seen.insert(caller.clone()) {
                continue;
            }
            if out.len() >= max_items {
                truncated = true;
                break;
            }
            let mut path = via.clone();
            let (oa, ob) = (m.entity_owner.get(caller), m.entity_owner.get(&item));
            if oa.is_some() && oa != ob {
                if let Some(s) = stitch_between(m, caller, &item) {
                    path.push(s);
                }
            }
            path.push(caller.clone());
            out.push((caller.clone(), d + 1, path.clone()));
            queue.push_back((caller.clone(), d + 1, path));
        }
    }
    (out, truncated)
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
}

fn contracts(dir: &Path) -> Vec<Contract> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|f| serde_json::from_str(&std::fs::read_to_string(f).ok()?).ok())
        .collect()
}

/// The impact report for `start` items (`target`: what the report is about, as given).
pub fn report(
    input: &Input,
    target: &str,
    start: &[String],
    max_depth: u32,
    max_items: usize,
) -> Report {
    let m = input.membership;
    let (items, truncated) = reach(input, start, max_depth, max_items);
    let mut potential: Vec<Reached> = Vec::new();
    let mut systems: BTreeMap<String, (u32, Vec<String>)> = BTreeMap::new();
    let mut stitches: BTreeMap<String, (u32, Vec<String>, Option<String>)> = BTreeMap::new();
    let blocks: BTreeSet<&str> = input.acf.blocks.iter().map(|b| b.id.as_str()).collect();
    for (item, d, via) in &items {
        let owner = m.entity_owner.get(item).cloned();
        potential.push(Reached {
            block: item.clone(),
            system: owner.clone(),
            distance: *d,
            via: via.clone(),
            criticality: None,
        });
        if let Some(o) = &owner {
            systems.entry(o.clone()).or_insert((*d, via.clone()));
        }
        for s in via.iter().filter(|v| blocks.contains(v.as_str())) {
            stitches
                .entry(s.clone())
                .or_insert((*d, via.clone(), owner.clone()));
        }
    }
    for (s, (d, via, caller)) in &stitches {
        potential.push(Reached {
            block: s.clone(),
            system: caller.clone(),
            distance: *d,
            via: via.clone(),
            criticality: None,
        });
    }
    for (s, (d, via)) in &systems {
        potential.push(Reached {
            block: s.clone(),
            system: Some(s.clone()),
            distance: *d,
            via: via.clone(),
            criticality: None,
        });
    }

    // Everything the change touches: the target's own Systems and everything reached.
    let mut touched: BTreeSet<String> = systems.keys().cloned().collect();
    touched.extend(start.iter().filter_map(|s| m.entity_owner.get(s).cloned()));
    touched.extend(stitches.keys().cloned());
    let (mut contract_ids, mut proofs) = (Vec::new(), Vec::new());
    if let Some(dir) = input.contracts_dir {
        for c in contracts(dir) {
            if c.constrains.iter().any(|b| touched.contains(b)) {
                proofs.extend(
                    c.verification
                        .iter()
                        .filter(|v| v.kind == "proof")
                        .map(|v| v.reference.clone()),
                );
                contract_ids.push(c.id);
            }
        }
    }
    let mut tests: Vec<String> = m
        .crates
        .iter()
        .filter(|c| touched.contains(&c.owner))
        .map(|c| format!("cargo test -p {}", c.name))
        .collect();
    tests.sort();
    tests.dedup();

    // Unknowns: never omitted when they apply.
    let mut unknowns = Vec::new();
    let methods: Vec<&str> = start
        .iter()
        .chain(items.iter().map(|(i, _, _)| i))
        .filter_map(|p| input.facts.entities.iter().find(|e| &e.path == p))
        .filter(|e| e.is(class::METHOD) || e.is(class::INTERFACE))
        .map(|e| e.path.as_str())
        .collect();
    if !methods.is_empty() {
        unknowns.push(Unknown {
            kind: "dynamicDispatch".into(),
            detail: format!(
                "callers through method calls or trait dispatch are not resolved at the syntax tier; reach through {} method(s)/trait(s) may be larger",
                methods.len()
            ),
            at: methods.first().map(|s| (*s).to_owned()),
        });
    }
    unknowns.push(Unknown {
        kind: "dynamicDispatch".into(),
        detail: "items generated by macros, and calls in macro output, are not modelled".into(),
        at: None,
    });
    let other: Vec<&str> = m
        .files
        .iter()
        .filter(|(o, _)| touched.contains(*o))
        .flat_map(|(_, fs)| fs.iter())
        .filter(|f| !f.ends_with(".rs"))
        .map(String::as_str)
        .collect();
    if !other.is_empty() {
        unknowns.push(Unknown {
            kind: "unindexedLanguage".into(),
            detail: format!(
                "{} source file(s) in other languages in the touched Systems are not analysed (e.g. {})",
                other.len(),
                other[0]
            ),
            at: Some(other[0].to_owned()),
        });
    }
    unknowns.push(Unknown {
        kind: "unobservedPath".into(),
        detail:
            "no runtime evidence: observed reach needs coverage runs, which are not ingested yet"
                .into(),
        at: None,
    });
    if truncated {
        unknowns.push(Unknown {
            kind: "unobservedPath".into(),
            detail: format!("the walk was cut at depth {max_depth} or {max_items} items"),
            at: None,
        });
    }
    Report {
        target: target.to_owned(),
        revision: 0,
        analysis: "syntax".into(),
        potential,
        observed: vec![],
        contracts: contract_ids,
        proof_obligations: proofs,
        recommended_tests: tests,
        unknowns,
        truncated,
    }
}

/// Systems (and the Stitches crossed) a set of changed items could affect, for the desktop's
/// blast radius: Systems reached by callers, other than the changed items' own, each with its
/// call distance (the nearest; a Stitch has the distance of the caller it reaches).
pub fn blast_radius(
    input: &Input,
    changed: &[String],
) -> (BTreeMap<String, u32>, BTreeMap<String, u32>) {
    let m = input.membership;
    let own: BTreeSet<&String> = changed
        .iter()
        .filter_map(|c| m.entity_owner.get(c))
        .collect();
    let (items, _) = reach(input, changed, 4, 2000);
    let blocks: BTreeSet<&str> = input.acf.blocks.iter().map(|b| b.id.as_str()).collect();
    let mut systems: BTreeMap<String, u32> = BTreeMap::new();
    let mut stitches: BTreeMap<String, u32> = BTreeMap::new();
    let nearer = |map: &mut BTreeMap<String, u32>, k: &str, d: u32| {
        let e = map.entry(k.to_owned()).or_insert(d);
        *e = (*e).min(d);
    };
    for (item, d, via) in &items {
        if let Some(o) = m.entity_owner.get(item) {
            if !own.contains(o) {
                nearer(&mut systems, o, *d);
            }
        }
        // A Stitch on the path is crossed at the step just before the item after it.
        let mut step = 0;
        for v in via {
            if blocks.contains(v.as_str()) {
                nearer(&mut stitches, v, step + 1);
            } else {
                step += u32::from(v != &via[0]);
            }
        }
    }
    (systems, stitches)
}

#[cfg(test)]
mod tests;

//! PatchWork block engine.
//!
//! - [`registry`]: block types are data, declared by plugins in block packs; the core only
//!   ships the abstract base types (`core-blocks.json`).
//! - [`acf`]: ACF files — any concept mapped into a block tree — validated
//!   against a registry.
//! - [`SystemGraph`] (this file): the architecture plugin's System/Stitch checker. Mirrors
//!   `proofs/PatchWorkProofs/SystemGraph.lean`; anything that mutates a [`SystemGraph`] must
//!   keep [`SystemGraph::check`] empty.

use std::collections::HashSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub mod acf;
pub mod registry;

/// Version of the architecture document format (`schemas/architecture.schema.json`).
pub const ARCHITECTURE_SCHEMA_VERSION: u32 = 1;

/// A System: an abstract block with a declared boundary (crate, service, module, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct System {
    /// Stable id, unique within the document, e.g. `sys.workspace`.
    pub id: String,
    pub name: String,
    /// Free-form kind: `crate`, `service`, `module`, `package`, `abstract`, ...
    pub kind: String,
    /// Containing System; `None` for roots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    /// Path globs whose code belongs to this System.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}

/// A Stitch: a function/API call across a System boundary.
/// Owned (defined/exported) by `owner`, invoked by `caller`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Stitch {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub caller: String,
    /// Symbol in the owner that implements the Stitch, e.g. `pw_store::write_file`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// Ids of architecture contracts that constrain this Stitch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contracts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SystemGraph {
    pub schema_version: u32,
    pub systems: Vec<System>,
    #[serde(default)]
    pub stitches: Vec<Stitch>,
}

/// A violated invariant. `rule` names the contract clause in `docs/contracts/systems-and-stitches.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Violation {
    pub rule: &'static str,
    pub subject: String,
    pub message: String,
}

impl SystemGraph {
    pub fn system(&self, id: &str) -> Option<&System> {
        self.systems.iter().find(|s| s.id == id)
    }

    /// Lean `SystemGraph.check` plus the structural rules the Lean model takes as given
    /// (unique ids, parents exist, containment is acyclic, Stitches cross a boundary).
    pub fn check(&self) -> Vec<Violation> {
        let mut out = Vec::new();
        if self.schema_version != ARCHITECTURE_SCHEMA_VERSION {
            out.push(violation(
                "acf.schema-version",
                "document",
                &format!(
                    "schemaVersion {} is not {ARCHITECTURE_SCHEMA_VERSION}",
                    self.schema_version
                ),
            ));
        }
        let mut seen = HashSet::new();
        for s in &self.systems {
            if !seen.insert(s.id.as_str()) {
                out.push(violation("system.unique-id", &s.id, "duplicate System id"));
            }
        }
        for s in &self.systems {
            let Some(p) = &s.parent else { continue };
            if self.system(p).is_none() {
                out.push(violation(
                    "system.parent-exists",
                    &s.id,
                    &format!("parent `{p}` is not declared"),
                ));
            } else if self.containment_cycle(&s.id) {
                out.push(violation(
                    "system.acyclic",
                    &s.id,
                    "System is its own ancestor",
                ));
            }
        }
        let mut stitch_ids = HashSet::new();
        for st in &self.stitches {
            if !stitch_ids.insert(st.id.as_str()) {
                out.push(violation("stitch.unique-id", &st.id, "duplicate Stitch id"));
            }
            for (end, id) in [("owner", &st.owner), ("caller", &st.caller)] {
                if self.system(id).is_none() {
                    out.push(violation(
                        "stitch.endpoints-exist",
                        &st.id,
                        &format!("{end} `{id}` is not declared"),
                    ));
                }
            }
            if st.owner == st.caller {
                out.push(violation(
                    "stitch.crosses-boundary",
                    &st.id,
                    "owner and caller are the same System",
                ));
            }
        }
        out
    }

    /// Lean `SystemGraph.stitched`: removing such a System would orphan a Stitch.
    pub fn stitched(&self, id: &str) -> bool {
        self.stitches
            .iter()
            .any(|s| s.owner == id || s.caller == id)
    }

    fn containment_cycle(&self, start: &str) -> bool {
        let mut cur = self.system(start).and_then(|s| s.parent.as_deref());
        for _ in 0..=self.systems.len() {
            match cur {
                None => return false,
                Some(p) if p == start => return true,
                Some(p) => cur = self.system(p).and_then(|s| s.parent.as_deref()),
            }
        }
        true
    }
}

fn violation(rule: &'static str, subject: &str, message: &str) -> Violation {
    Violation {
        rule,
        subject: subject.to_owned(),
        message: message.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sys(id: &str, parent: Option<&str>) -> System {
        System {
            id: id.into(),
            name: id.into(),
            kind: "abstract".into(),
            parent: parent.map(Into::into),
            summary: String::new(),
            paths: vec![],
        }
    }

    fn stitch(id: &str, owner: &str, caller: &str) -> Stitch {
        Stitch {
            id: id.into(),
            name: id.into(),
            owner: owner.into(),
            caller: caller.into(),
            symbol: None,
            contracts: vec![],
        }
    }

    fn graph(systems: Vec<System>, stitches: Vec<Stitch>) -> SystemGraph {
        SystemGraph {
            schema_version: ARCHITECTURE_SCHEMA_VERSION,
            systems,
            stitches,
        }
    }

    #[test]
    fn well_formed_graph_has_no_violations() {
        let g = graph(
            vec![sys("a", None), sys("b", None)],
            vec![stitch("s", "a", "b")],
        );
        assert!(g.check().is_empty());
        assert!(g.stitched("a"));
    }

    #[test]
    fn dangling_endpoint_is_reported() {
        let g = graph(vec![sys("a", None)], vec![stitch("s", "a", "b")]);
        assert_eq!(g.check()[0].rule, "stitch.endpoints-exist");
    }

    #[test]
    fn containment_cycle_is_reported() {
        let g = graph(vec![sys("a", Some("b")), sys("b", Some("a"))], vec![]);
        let v = g.check();
        assert_eq!(v.len(), 2);
        assert!(v.iter().all(|x| x.rule == "system.acyclic"));
    }

    #[test]
    fn self_stitch_is_reported() {
        let g = graph(vec![sys("a", None)], vec![stitch("s", "a", "a")]);
        assert_eq!(g.check()[0].rule, "stitch.crosses-boundary");
    }
}

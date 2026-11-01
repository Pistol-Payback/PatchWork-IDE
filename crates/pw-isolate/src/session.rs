//! Sessions (ADR 0005 V2, ADR 0010): a selection of Systems, an isolation mode, the policy on
//! each boundary Stitch and the suites to run, stored as ACF blocks of the default
//! `patchwork-testing` plugin (`testing.session` owning `testing.stitch-policy` blocks).
//!
//! Reading is by shape — a session is a block with a `selects` link, a policy a block with a
//! `policy` field and a `stitch` link — so a plugin may extend these types. Creating blocks uses
//! the default plugin's type ids, after checking the registry knows them.

use std::collections::BTreeMap;

use pw_core::acf::{Block, ConceptFile};
use pw_core::registry::Registry;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{json, Value};

use crate::{plan, Mode, Plan};

/// The default plugin's types (`plugins/patchwork-testing`).
pub const SESSION_TYPE: &str = "testing.session";
pub const POLICY_TYPE: &str = "testing.stitch-policy";
pub const POLICIES: [&str; 4] = ["pass", "stub", "block", "fault"];
pub const SUITES: [&str; 5] = ["tests", "fuzz", "faults", "proofs", "zap"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Policy {
    /// The policy block's id.
    pub block: String,
    pub stitch: String,
    /// `pass`, `stub`, `block` or `fault`.
    pub policy: String,
    /// For `fault`: `error`, `panic` or `delay:<ms>`, optionally `@<rate>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fault: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub name: String,
    pub mode: Mode,
    pub suites: Vec<String>,
    pub selects: Vec<String>,
    pub policies: Vec<Policy>,
}

impl Session {
    /// The policy on `stitch` (`pass` when none is set).
    pub fn policy_of(&self, stitch: &str) -> &str {
        self.policies
            .iter()
            .find(|p| p.stitch == stitch)
            .map_or("pass", |p| p.policy.as_str())
    }

    pub fn plan(&self, acf: &ConceptFile, reg: &Registry) -> Plan {
        plan(acf, reg, &self.selects, self.mode)
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// Every session in the ACF.
pub fn sessions(acf: &ConceptFile) -> Vec<Session> {
    let by_id: BTreeMap<&str, &Block> = acf.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    acf.blocks
        .iter()
        .filter(|b| b.links.contains_key("selects"))
        .map(|b| {
            let policies = b
                .links
                .get("policies")
                .into_iter()
                .flatten()
                .filter_map(|id| by_id.get(id.as_str()))
                .filter_map(|p| {
                    Some(Policy {
                        block: p.id.clone(),
                        stitch: p.links.get("stitch")?.first()?.clone(),
                        policy: p.fields.get("policy")?.as_str()?.to_owned(),
                        fault: p
                            .fields
                            .get("fault")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    })
                })
                .collect();
            Session {
                id: b.id.clone(),
                name: b.name.clone().unwrap_or_else(|| b.id.clone()),
                mode: b
                    .fields
                    .get("mode")
                    .and_then(Value::as_str)
                    .and_then(Mode::parse)
                    .unwrap_or_default(),
                suites: strings(b.fields.get("suites")),
                selects: b.links.get("selects").cloned().unwrap_or_default(),
                policies,
            }
        })
        .collect()
}

pub fn session(acf: &ConceptFile, id: &str) -> Option<Session> {
    sessions(acf).into_iter().find(|s| s.id == id)
}

fn require_types(reg: &Registry) -> Result<(), String> {
    for t in [SESSION_TYPE, POLICY_TYPE] {
        if reg.get(t).is_none() {
            return Err(format!(
                "block type `{t}` is not registered (load the patchwork-testing plugin)"
            ));
        }
    }
    Ok(())
}

/// The block of a new session (or the replacement of an existing one, keeping its policies).
pub fn session_block(
    acf: &ConceptFile,
    reg: &Registry,
    id: &str,
    name: Option<&str>,
    selects: &[String],
    mode: Mode,
    suites: &[String],
) -> Result<Block, String> {
    require_types(reg)?;
    for s in selects {
        if !acf.blocks.iter().any(|b| &b.id == s) {
            return Err(format!("no block `{s}`"));
        }
        if !crate::can_root(acf, reg, s) {
            return Err(format!(
                "`{s}` is not a System or a group of Systems (not the end of any Stitch type)"
            ));
        }
    }
    if let Some(bad) = suites.iter().find(|s| !SUITES.contains(&s.as_str())) {
        return Err(format!("unknown suite `{bad}` ({})", SUITES.join(", ")));
    }
    if acf
        .blocks
        .iter()
        .any(|b| b.id == id && b.ty != SESSION_TYPE)
    {
        return Err(format!(
            "`{id}` already names a block that is not a session"
        ));
    }
    let policies = session(acf, id)
        .map(|s| s.policies.into_iter().map(|p| p.block).collect::<Vec<_>>())
        .unwrap_or_default();
    let mut links = json!({ "selects": selects });
    if !policies.is_empty() {
        links["policies"] = json!(policies);
    }
    serde_json::from_value(json!({
        "id": id,
        "type": SESSION_TYPE,
        "name": name.unwrap_or(id),
        "fields": { "mode": match mode { Mode::Together => "together", Mode::Separately => "separately" }, "suites": suites },
        "links": links,
    }))
    .map_err(|e| e.to_string())
}

/// Why a Stitch to an External System takes no policy but `pass`.
pub const EXTERNAL_STAYS_REAL: &str = "`{stitch}` calls an External System: external packages stay real in isolated builds (E1), so it can only pass";

/// Whether `stitch` is a Stitch whose provider is an External System
/// ([`crate::code::is_external_system`]): isolated builds keep it real whatever its policy, so
/// only `pass` may be set on it.
pub fn external_stitch(acf: &ConceptFile, reg: &Registry, stitch: &str) -> bool {
    acf.blocks.iter().any(|b| {
        b.id == stitch
            && reg.endpoints(&b.ty).is_some_and(|(p, _)| {
                b.links
                    .get(&p.label)
                    .and_then(|t| t.first())
                    .is_some_and(|o| crate::code::is_external_system(acf, o))
            })
    })
}

/// The blocks that set `stitch`'s policy in `session`: the policy block and the session with it
/// linked. `pass` keeps an explicit block (a recorded decision), like any other policy.
pub fn policy_blocks(
    acf: &ConceptFile,
    reg: &Registry,
    session_id: &str,
    stitch: &str,
    policy: &str,
    fault: Option<&str>,
) -> Result<Vec<Block>, String> {
    require_types(reg)?;
    if !POLICIES.contains(&policy) {
        return Err(format!(
            "unknown policy `{policy}` ({})",
            POLICIES.join(", ")
        ));
    }
    let s = acf
        .blocks
        .iter()
        .find(|b| b.id == session_id && b.links.contains_key("selects"))
        .ok_or_else(|| format!("no session `{session_id}`"))?;
    let st = acf
        .blocks
        .iter()
        .find(|b| b.id == stitch)
        .ok_or_else(|| format!("no block `{stitch}`"))?;
    if reg.endpoints(&st.ty).is_none() {
        return Err(format!("`{stitch}` is not a Stitch"));
    }
    if policy != "pass" && external_stitch(acf, reg, stitch) {
        return Err(EXTERNAL_STAYS_REAL.replace("{stitch}", stitch));
    }
    let id = format!("{session_id}.policy.{stitch}");
    let mut fields = json!({ "policy": policy });
    if let Some(f) = fault.filter(|_| policy == "fault") {
        fields["fault"] = json!(f);
    }
    let block: Block = serde_json::from_value(json!({
        "id": id,
        "type": POLICY_TYPE,
        "fields": fields,
        "links": { "stitch": [stitch] },
    }))
    .map_err(|e| e.to_string())?;
    let mut session = s.clone();
    let list = session.links.entry("policies".into()).or_default();
    if !list.contains(&id) {
        list.push(id);
    }
    Ok(vec![session, block])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (ConceptFile, Registry) {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let reg = pw_plugins::load(&[root.join("plugins")]).registry;
        let text = std::fs::read_to_string(root.join("architecture/patchwork.acf")).unwrap();
        (serde_json::from_str(&text).unwrap(), reg)
    }

    #[test]
    fn sessions_round_trip_through_acf_edits_and_validate() {
        let (acf, reg) = fixture();
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../architecture/patchwork.acf"),
        )
        .unwrap();
        let s = session_block(
            &acf,
            &reg,
            "session.store",
            Some("Store alone"),
            &["sys.workspace".into()],
            Mode::Together,
            &["tests".into(), "proofs".into()],
        )
        .unwrap();
        let text = pw_core::edit::upsert(&text, &[s], &["session.store".into()]).unwrap();
        let acf: ConceptFile = serde_json::from_str(&text).unwrap();
        let blocks = policy_blocks(
            &acf,
            &reg,
            "session.store",
            "stitch.workspace.search.cli",
            "stub",
            None,
        )
        .unwrap();
        let text = pw_core::edit::upsert(&text, &blocks, &[]).unwrap();
        let acf: ConceptFile = serde_json::from_str(&text).unwrap();
        assert!(acf.validate(&reg).is_empty(), "{:#?}", acf.validate(&reg));
        let s = session(&acf, "session.store").unwrap();
        assert_eq!(
            (s.name.as_str(), s.mode, s.suites.len()),
            ("Store alone", Mode::Together, 2)
        );
        assert_eq!(s.policy_of("stitch.workspace.search.cli"), "stub");
        assert_eq!(s.policy_of("stitch.workspace.load.cli"), "pass");
        // A Stitch to an External System stays real: only `pass` may be set on it.
        let ext = acf
            .blocks
            .iter()
            .find(|b| external_stitch(&acf, &reg, &b.id))
            .expect("an External Stitch")
            .id
            .clone();
        assert!(!external_stitch(&acf, &reg, "stitch.workspace.search.cli"));
        let err = policy_blocks(&acf, &reg, "session.store", &ext, "block", None).unwrap_err();
        assert!(err.contains("stay real"), "{err}");
        assert!(policy_blocks(&acf, &reg, "session.store", &ext, "pass", None).is_ok());
        // Re-saving the session keeps its policies.
        let again = session_block(
            &acf,
            &reg,
            "session.store",
            None,
            &["sys.workspace".into()],
            Mode::Separately,
            &["tests".into()],
        )
        .unwrap();
        assert_eq!(
            again.links["policies"],
            ["session.store.policy.stitch.workspace.search.cli"]
        );
        assert!(s.plan(&acf, &reg).islands[0]
            .inbound
            .iter()
            .any(|c| c.block == "stitch.workspace.search.cli"));
    }

    #[test]
    fn bad_input_is_refused() {
        let (acf, reg) = fixture();
        assert!(session_block(
            &acf,
            &reg,
            "s",
            None,
            &["stitch.isolate.plan.ui".into()],
            Mode::Together,
            &[]
        )
        .unwrap_err()
        .contains("not a System"));
        assert!(session_block(
            &acf,
            &reg,
            "s",
            None,
            &["sys.core".into()],
            Mode::Together,
            &["nope".into()]
        )
        .unwrap_err()
        .contains("unknown suite"));
        assert!(session_block(
            &acf,
            &reg,
            "sys.core",
            None,
            &["sys.core".into()],
            Mode::Together,
            &[]
        )
        .unwrap_err()
        .contains("not a session"));
        assert!(policy_blocks(
            &acf,
            &reg,
            "missing",
            "stitch.isolate.plan.ui",
            "stub",
            None
        )
        .unwrap_err()
        .contains("no session"));
    }
}

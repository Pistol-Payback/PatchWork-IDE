//! Sessions (ADR 0005 V2, ADR 0010): a selection of Systems, an isolation mode, the policy on
//! each boundary Stitch and the suites to run, stored as ACF blocks of the default
//! built-in `testing` pack (`testing.session` owning `testing.stitch-policy` blocks).
//!
//! Reading is by shape — a session is a block with a `selects` link, a policy a block with a
//! `policy` field and a `stitch` link — so a plugin may extend these types. Creating blocks uses
//! the default plugin's type ids, after checking the registry knows them.

use std::collections::BTreeMap;

use pw_core::acf::Block;
use pw_core::document::PwDocument;
use pw_core::registry::Registry;
use pw_core::view::BlockRef;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::json;

use crate::{plan, Mode, Plan};

/// The built-in pack's types (`pw_plugins::BUILT_IN_PACKS`).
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
    /// The calling System: the policy applies to this direction of the Stitch (ADR 0013).
    pub from: String,
    /// One Endpoint the policy overrides the direction's policy for, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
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

impl Policy {
    /// The key it is stored under: [`crate::direction_key`] or, with an Endpoint,
    /// [`crate::item_key`].
    pub fn key(&self) -> String {
        match &self.endpoint {
            Some(e) => crate::item_key(&self.stitch, &self.from, e),
            None => crate::direction_key(&self.stitch, &self.from),
        }
    }
}

/// The policy for Endpoint `item` of the direction `stitch` ← `from`, from `policies` keyed by
/// [`Policy::key`]: the Endpoint's own, else the direction's, else `default`.
pub fn resolve<'a>(
    policies: &'a BTreeMap<String, String>,
    stitch: &str,
    from: &str,
    item: &str,
    default: &'a str,
) -> &'a str {
    policies
        .get(&crate::item_key(stitch, from, item))
        .or_else(|| policies.get(&crate::direction_key(stitch, from)))
        .map_or(default, String::as_str)
}

/// `(stitch, from, endpoint)` of a policy key.
pub fn parse_key(key: &str) -> Option<(&str, &str, Option<&str>)> {
    let (stitch, rest) = key.split_once('@')?;
    match rest.split_once('#') {
        Some((from, e)) => Some((stitch, from, Some(e))),
        None => Some((stitch, rest, None)),
    }
}

impl Session {
    /// The policy stored under `key` ([`Policy::key`]; `pass` when none is set).
    pub fn policy_of(&self, key: &str) -> &str {
        self.policies
            .iter()
            .find(|p| p.key() == key)
            .map_or("pass", |p| p.policy.as_str())
    }

    /// Every policy by key.
    pub fn policy_map(&self) -> BTreeMap<String, String> {
        self.policies
            .iter()
            .map(|p| (p.key(), p.policy.clone()))
            .collect()
    }

    pub fn plan(&self, acf: &PwDocument, reg: &Registry) -> Plan {
        plan(acf, reg, &self.selects, self.mode)
    }
}

fn strings(v: Option<pw_core::view::ValueRef<'_>>) -> Vec<String> {
    v.and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .map(str::to_owned)
        .collect()
}

/// Every session in the ACF.
pub fn sessions(acf: &PwDocument) -> Vec<Session> {
    let by_id: BTreeMap<&str, BlockRef<'_>> = acf.blocks().map(|b| (b.id, b)).collect();
    acf.blocks()
        .filter(|b| b.links.contains_key("selects"))
        .map(|b| {
            let policies = b
                .links
                .get("policies")
                .into_iter()
                .flatten()
                .filter_map(|id| by_id.get(id))
                .filter_map(|p| {
                    Some(Policy {
                        block: p.id.to_owned(),
                        stitch: p.links.get("stitch")?.first()?.to_owned(),
                        from: p.links.get("from")?.first()?.to_owned(),
                        endpoint: p
                            .links
                            .get("endpoint")
                            .and_then(|e| e.first())
                            .map(str::to_owned),
                        policy: p.fields.get("policy")?.as_str()?.to_owned(),
                        fault: p
                            .fields
                            .get("fault")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned),
                    })
                })
                .collect();
            Session {
                id: b.id.to_owned(),
                name: b.name.unwrap_or(b.id).to_owned(),
                mode: b
                    .fields
                    .get("mode")
                    .and_then(|v| v.as_str())
                    .and_then(Mode::parse)
                    .unwrap_or_default(),
                suites: strings(b.fields.get("suites")),
                selects: b
                    .links
                    .get("selects")
                    .map(|t| t.to_vec())
                    .unwrap_or_default(),
                policies,
            }
        })
        .collect()
}

pub fn session(acf: &PwDocument, id: &str) -> Option<Session> {
    sessions(acf).into_iter().find(|s| s.id == id)
}

fn require_types(reg: &Registry) -> Result<(), String> {
    for t in [SESSION_TYPE, POLICY_TYPE] {
        if reg.get(t).is_none() {
            return Err(format!("block type `{t}` is not registered"));
        }
    }
    Ok(())
}

/// The block of a new session (or the replacement of an existing one, keeping its policies).
pub fn session_block(
    acf: &PwDocument,
    reg: &Registry,
    id: &str,
    name: Option<&str>,
    selects: &[String],
    mode: Mode,
    suites: &[String],
) -> Result<Block, String> {
    require_types(reg)?;
    for s in selects {
        if !acf.blocks().any(|b| b.id == s) {
            return Err(format!("no block `{s}`"));
        }
        if !crate::can_root(acf, reg, s) {
            return Err(format!(
                "`{s}` is not a System or a group of Systems (not a side of any Stitch type)"
            ));
        }
    }
    if let Some(bad) = suites.iter().find(|s| !SUITES.contains(&s.as_str())) {
        return Err(format!("unknown suite `{bad}` ({})", SUITES.join(", ")));
    }
    if acf.blocks().any(|b| b.id == id && b.ty != SESSION_TYPE) {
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

/// Why a direction into an External System takes no policy but `pass`.
pub const EXTERNAL_STAYS_REAL: &str = "`{key}` calls an External System: external packages stay real in isolated builds (E1), so it can only pass";

/// The System called in the direction `stitch` ← `from`: the Stitch's other side.
pub fn called(acf: &PwDocument, reg: &Registry, stitch: &str, from: &str) -> Option<String> {
    let b = acf.blocks().find(|b| b.id == stitch)?;
    let sides = crate::sides(reg, b)?;
    let i = sides.iter().position(|s| s == from)?;
    Some(sides[1 - i].clone())
}

/// Whether the direction (or Endpoint) under policy key `key` calls an External System
/// ([`crate::code::is_external_system`]): isolated builds keep it real whatever its policy, so
/// only `pass` may be set on it.
pub fn external_direction(acf: &PwDocument, reg: &Registry, key: &str) -> bool {
    parse_key(key)
        .and_then(|(stitch, from, _)| called(acf, reg, stitch, from))
        .is_some_and(|to| crate::code::is_external_system(acf, reg, &to))
}

/// The blocks that set the policy under `key` ([`Policy::key`]: a Stitch direction, or one
/// Endpoint in it) in `session`: the policy block and the session with it linked. `pass` keeps
/// an explicit block (a recorded decision), like any other policy.
pub fn policy_blocks(
    acf: &PwDocument,
    reg: &Registry,
    session_id: &str,
    key: &str,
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
        .blocks()
        .find(|b| b.id == session_id && b.links.contains_key("selects"))
        .ok_or_else(|| format!("no session `{session_id}`"))?;
    let (stitch, from, endpoint) = parse_key(key).ok_or_else(|| {
        format!("`{key}` is not a policy key (`<stitch>@<calling System>[#<endpoint>]`)")
    })?;
    let st = acf
        .blocks()
        .find(|b| b.id == stitch)
        .ok_or_else(|| format!("no block `{stitch}`"))?;
    if reg.crossing(st.ty).is_none() {
        return Err(format!("`{stitch}` is not a Stitch"));
    }
    let to = called(acf, reg, stitch, from)
        .ok_or_else(|| format!("`{from}` is not one of `{stitch}`'s two Systems"))?;
    if let Some(e) = endpoint {
        let dirs = crate::crossings(acf, reg);
        if !dirs.iter().any(|(b, p, c, via)| {
            b == stitch && p == &to && c == from && via.iter().any(|v| v == e)
        }) {
            return Err(format!(
                "`{e}` is not an Endpoint of `{to}` that `{stitch}` references"
            ));
        }
    }
    if policy != "pass" && external_direction(acf, reg, key) {
        return Err(EXTERNAL_STAYS_REAL.replace("{key}", key));
    }
    let id = format!(
        "{session_id}.policy.{}",
        key.replace('@', ".from.").replace('#', ".")
    );
    let mut fields = json!({ "policy": policy });
    if let Some(f) = fault.filter(|_| policy == "fault") {
        fields["fault"] = json!(f);
    }
    let mut links = json!({ "stitch": [stitch], "from": [from] });
    if let Some(e) = endpoint {
        links["endpoint"] = json!([e]);
    }
    let block: Block = serde_json::from_value(json!({
        "id": id,
        "type": POLICY_TYPE,
        "fields": fields,
        "links": links,
    }))
    .map_err(|e| e.to_string())?;
    let mut session = s.to_block();
    let list = session.links.entry("policies".into()).or_default();
    if !list.contains(&id) {
        list.push(id);
    }
    Ok(vec![session, block])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (pw_core::document::Document, Registry) {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let reg = pw_plugins::load(&pw_store::workspace::plugin_dirs_near(&root)).registry;
        let bytes =
            std::fs::read(pw_store::workspace::Workspace::discover(&root).acf.unwrap()).unwrap();
        (pw_core::encoding::read_document(&bytes, &reg).unwrap(), reg)
    }

    #[test]
    fn sessions_round_trip_through_acf_edits_and_validate() {
        let (_, reg) = fixture();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let path = root
            .ancestors()
            .map(|a| a.join("architecture/workspace.acf"));
        let bytes = std::fs::read(path.into_iter().find(|p| p.is_file()).unwrap()).unwrap();
        let mut acf = pw_core::encoding::read_acf(&bytes).unwrap();
        let s = session_block(
            &acf.document(&reg).unwrap(),
            &reg,
            "session.store",
            Some("Store alone"),
            &["sys.workspace".into()],
            Mode::Together,
            &["tests".into(), "proofs".into()],
        )
        .unwrap();
        acf.blocks.push(s);
        acf.roots.push("session.store".into());
        // Stub one Endpoint of the CLI's calls into the Workspace Store.
        let search = crate::item_key("stitch.cli.workspace", "sys.cli", "ep.workspace.search");
        let blocks = policy_blocks(
            &acf.document(&reg).unwrap(),
            &reg,
            "session.store",
            &search,
            "stub",
            None,
        )
        .unwrap();
        for b in blocks {
            match acf.blocks.iter_mut().find(|x| x.id == b.id) {
                Some(x) => *x = b,
                None => acf.blocks.push(b),
            }
        }
        assert!(acf.validate(&reg).is_empty(), "{:#?}", acf.validate(&reg));
        let s = session(&acf.document(&reg).unwrap(), "session.store").unwrap();
        assert_eq!(
            (s.name.as_str(), s.mode, s.suites.len()),
            ("Store alone", Mode::Together, 2)
        );
        assert_eq!(s.policy_of(&search), "stub");
        let map = s.policy_map();
        assert_eq!(
            resolve(
                &map,
                "stitch.cli.workspace",
                "sys.cli",
                "ep.workspace.search",
                "pass"
            ),
            "stub"
        );
        assert_eq!(
            resolve(
                &map,
                "stitch.cli.workspace",
                "sys.cli",
                "ep.workspace.discover",
                "pass"
            ),
            "pass",
            "the override is one Endpoint's; the direction keeps its own"
        );
        // A direction is named by its calling side, which must be one of the two Systems.
        assert!(policy_blocks(
            &acf.document(&reg).unwrap(),
            &reg,
            "session.store",
            "stitch.cli.workspace@sys.core",
            "block",
            None
        )
        .unwrap_err()
        .contains("not one of"));
        // A direction into an External System stays real: only `pass` may be set on it.
        let ext = crate::direction_key("stitch.external.workspace", "sys.workspace");
        assert!(external_direction(&acf.document(&reg).unwrap(), &reg, &ext));
        assert!(!external_direction(
            &acf.document(&reg).unwrap(),
            &reg,
            &search
        ));
        let err = policy_blocks(
            &acf.document(&reg).unwrap(),
            &reg,
            "session.store",
            &ext,
            "block",
            None,
        )
        .unwrap_err();
        assert!(err.contains("stay real"), "{err}");
        assert!(policy_blocks(
            &acf.document(&reg).unwrap(),
            &reg,
            "session.store",
            &ext,
            "pass",
            None
        )
        .is_ok());
        // Re-saving the session keeps its policies.
        let again = session_block(
            &acf.document(&reg).unwrap(),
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
            ["session.store.policy.stitch.cli.workspace.from.sys.cli.ep.workspace.search"]
        );
        assert!(s.plan(&acf.document(&reg).unwrap(), &reg).islands[0]
            .inbound
            .iter()
            .any(|c| c.block == "stitch.cli.workspace" && c.consumer == "sys.cli"));
    }

    #[test]
    fn bad_input_is_refused() {
        let (acf, reg) = fixture();
        assert!(session_block(
            &acf,
            &reg,
            "s",
            None,
            &["stitch.isolate.ui".into()],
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

//! Permanent type and member numbers, and the allocation ledger (ADR 0019).
//!
//! Every type, field and link in a block type pack carries a permanent `number`. A binary ACF names a
//! block's type as `(plugin index << 32) | type number`, and a member by its number, so a number
//! must keep its meaning for as long as any file may use it. The **ledger** is the pack's
//! published record of every number it ever allocated: a published number keeps its meaning
//! (same local id or member name, same kind), a retired number is never reused, and moving a
//! declaration within the pack changes nothing. Contract: `docs/contracts/block-model.md`
//! ("Permanent numbers").

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::registry::{diag, BlockPack, BlockTypeDecl, Diagnostic};

pub const LEDGER_VERSION: u32 = 1;

/// A pack's published allocations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Ledger {
    pub ledger_version: u32,
    pub namespace: String,
    /// Types in use, by number.
    #[serde(default)]
    pub types: Vec<LedgerType>,
    /// Types removed from the pack; their numbers are never reused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retired_types: Vec<LedgerRetiredType>,
    /// Templates in use, by number (their own number space, ADR 0024).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub templates: Vec<LedgerRetiredType>,
    /// Templates removed from the pack; their numbers are never reused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retired_templates: Vec<LedgerRetiredType>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LedgerType {
    pub number: u32,
    /// Local id (`system` for `architecture.system`).
    pub id: String,
    /// The members this type declares (inherited ones belong to their declaring type).
    #[serde(default)]
    pub members: Vec<LedgerMember>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retired_members: Vec<LedgerMember>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LedgerRetiredType {
    pub number: u32,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LedgerMember {
    pub number: u32,
    pub name: String,
    pub kind: MemberKind,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum MemberKind {
    Field,
    Link,
}

/// The members a type declares, by number: `(name, kind)`.
fn members(t: &BlockTypeDecl) -> Vec<(Option<u32>, &str, MemberKind)> {
    t.fields
        .iter()
        .map(|f| (f.number, f.name.as_str(), MemberKind::Field))
        .chain(
            t.links
                .iter()
                .map(|l| (l.number, l.label.as_str(), MemberKind::Link)),
        )
        .collect()
}

/// `pack.numbers-assigned`, `type.number-unique`, `type.member-number-unique`: every type and
/// every member it declares has a number (≥ 1), unique among the pack's types and among the
/// type's own members.
pub fn check_numbers(plugin: &str, pack: &BlockPack) -> Vec<Diagnostic> {
    let mut d = Vec::new();
    let mut types: BTreeMap<u32, &str> = BTreeMap::new();
    for t in &pack.types {
        let qualified = format!("{}.{}", pack.namespace, t.id);
        match t.number {
            None | Some(0) => d.push(diag(
                "pack.numbers-assigned",
                &qualified,
                format!("type `{qualified}` (plugin `{plugin}`) has no permanent `number`"),
            )),
            Some(n) => {
                if let Some(other) = types.insert(n, &t.id) {
                    d.push(diag(
                        "type.number-unique",
                        &qualified,
                        format!("number {n} is also `{}.{other}`'s", pack.namespace),
                    ));
                }
            }
        }
        let mut seen: BTreeMap<u32, &str> = BTreeMap::new();
        for (number, name, _) in members(t) {
            match number {
                None | Some(0) => d.push(diag(
                    "pack.numbers-assigned",
                    &qualified,
                    format!("member `{name}` of `{qualified}` has no permanent `number`"),
                )),
                Some(n) => {
                    if let Some(other) = seen.insert(n, name) {
                        d.push(diag(
                            "type.member-number-unique",
                            &qualified,
                            format!(
                                "members `{other}` and `{name}` of `{qualified}` share number {n}"
                            ),
                        ));
                    }
                }
            }
        }
    }
    let mut templates: BTreeMap<u32, &str> = BTreeMap::new();
    for t in &pack.templates {
        let qualified = format!("{}.{}", pack.namespace, t.id);
        match t.number {
            None | Some(0) => d.push(diag(
                "pack.numbers-assigned",
                &qualified,
                format!("template `{qualified}` (plugin `{plugin}`) has no permanent `number`"),
            )),
            Some(n) => {
                if let Some(other) = templates.insert(n, &t.id) {
                    d.push(diag(
                        "template.number-unique",
                        &qualified,
                        format!("number {n} is also `{}.{other}`'s", pack.namespace),
                    ));
                }
            }
        }
    }
    d
}

/// `ledger.*`: the pack keeps every published number's meaning and reuses no retired number.
/// Numbers the ledger does not know yet are new allocations ([`unpublished`]), not violations.
pub fn check(pack: &BlockPack, ledger: &Ledger) -> Vec<Diagnostic> {
    let mut d = Vec::new();
    let ns = &pack.namespace;
    if ledger.ledger_version != LEDGER_VERSION {
        d.push(diag(
            "ledger.version",
            ns,
            format!(
                "ledgerVersion {} is not {LEDGER_VERSION}",
                ledger.ledger_version
            ),
        ));
        return d;
    }
    if &ledger.namespace != ns {
        d.push(diag(
            "ledger.namespace",
            ns,
            format!("the ledger is for namespace `{}`", ledger.namespace),
        ));
        return d;
    }
    let by_number: BTreeMap<u32, &BlockTypeDecl> = pack
        .types
        .iter()
        .filter_map(|t| Some((t.number?, t)))
        .collect();
    for lt in &ledger.types {
        let Some(t) = by_number.get(&lt.number) else {
            d.push(diag(
                "ledger.type-kept",
                format!("{ns}.{}", lt.id),
                format!(
                    "published type number {} (`{ns}.{}`) is gone from the pack; retire it with `patchwork plugins ledger --publish`",
                    lt.number, lt.id
                ),
            ));
            continue;
        };
        if t.id != lt.id {
            d.push(diag(
                "ledger.type-kept",
                format!("{ns}.{}", t.id),
                format!(
                    "type number {} was published as `{ns}.{}`; a number keeps its type (rename the title, or retire the number and allocate a new one)",
                    lt.number, lt.id
                ),
            ));
            continue;
        }
        let now: BTreeMap<u32, (&str, MemberKind)> = members(t)
            .into_iter()
            .filter_map(|(n, name, kind)| Some((n?, (name, kind))))
            .collect();
        for m in &lt.members {
            match now.get(&m.number) {
                Some((name, kind)) if *name == m.name && *kind == m.kind => {}
                Some((name, _)) => d.push(diag(
                    "ledger.member-kept",
                    format!("{ns}.{}", t.id),
                    format!(
                        "member number {} of `{ns}.{}` was published as `{}`, now `{name}`",
                        m.number, t.id, m.name
                    ),
                )),
                None => d.push(diag(
                    "ledger.member-kept",
                    format!("{ns}.{}", t.id),
                    format!(
                        "published member `{}` (number {}) of `{ns}.{}` is gone; retire it with `patchwork plugins ledger --publish`",
                        m.name, m.number, t.id
                    ),
                )),
            }
        }
        for m in &lt.retired_members {
            if let Some((name, _)) = now.get(&m.number) {
                d.push(diag(
                    "ledger.number-not-reused",
                    format!("{ns}.{}", t.id),
                    format!(
                        "member number {} of `{ns}.{}` was retired (`{}`) and is reused by `{name}`",
                        m.number, t.id, m.name
                    ),
                ));
            }
        }
    }
    for r in &ledger.retired_types {
        if let Some(t) = by_number.get(&r.number) {
            d.push(diag(
                "ledger.number-not-reused",
                format!("{ns}.{}", t.id),
                format!(
                    "type number {} was retired (`{ns}.{}`) and is reused by `{ns}.{}`",
                    r.number, r.id, t.id
                ),
            ));
        }
    }
    let templates: BTreeMap<u32, &str> = pack
        .templates
        .iter()
        .filter_map(|t| Some((t.number?, t.id.as_str())))
        .collect();
    for lt in &ledger.templates {
        match templates.get(&lt.number) {
            Some(id) if *id == lt.id => {}
            Some(id) => d.push(diag(
                "ledger.template-kept",
                format!("{ns}.{id}"),
                format!(
                    "template number {} was published as `{ns}.{}`; a number keeps its template",
                    lt.number, lt.id
                ),
            )),
            None => d.push(diag(
                "ledger.template-kept",
                format!("{ns}.{}", lt.id),
                format!(
                    "published template number {} (`{ns}.{}`) is gone from the pack; retire it with `patchwork plugins ledger --publish`",
                    lt.number, lt.id
                ),
            )),
        }
    }
    for r in &ledger.retired_templates {
        if let Some(id) = templates.get(&r.number) {
            d.push(diag(
                "ledger.number-not-reused",
                format!("{ns}.{id}"),
                format!(
                    "template number {} was retired (`{ns}.{}`) and is reused by `{ns}.{id}`",
                    r.number, r.id
                ),
            ));
        }
    }
    d
}

/// What the pack allocates that the ledger has not published yet: `type` or `type.member`.
pub fn unpublished(pack: &BlockPack, ledger: Option<&Ledger>) -> Vec<String> {
    let published: BTreeMap<u32, BTreeSet<u32>> = ledger
        .map(|l| {
            l.types
                .iter()
                .map(|t| (t.number, t.members.iter().map(|m| m.number).collect()))
                .collect()
        })
        .unwrap_or_default();
    let mut out = Vec::new();
    for t in &pack.types {
        let Some(n) = t.number else { continue };
        match published.get(&n) {
            None => out.push(format!("{}.{}", pack.namespace, t.id)),
            Some(ms) => out.extend(
                members(t)
                    .into_iter()
                    .filter(|(m, _, _)| m.is_some_and(|m| !ms.contains(&m)))
                    .map(|(_, name, _)| format!("{}.{}.{name}", pack.namespace, t.id)),
            ),
        }
    }
    let templates: BTreeSet<u32> = ledger
        .map(|l| l.templates.iter().map(|t| t.number).collect())
        .unwrap_or_default();
    out.extend(
        pack.templates
            .iter()
            .filter(|t| t.number.is_some_and(|n| !templates.contains(&n)))
            .map(|t| format!("{}.{}", pack.namespace, t.id)),
    );
    out
}

/// Publish the pack's allocations: the previous ledger with new numbers added and numbers the
/// pack no longer uses retired. Refused while the pack breaks a numbering rule or reuses a
/// number with another meaning (only a missing declaration is retired; a changed one is not).
pub fn publish(
    plugin: &str,
    pack: &BlockPack,
    previous: Option<&Ledger>,
) -> Result<Ledger, Vec<Diagnostic>> {
    let mut problems = check_numbers(plugin, pack);
    if let Some(prev) = previous {
        problems.extend(check(pack, prev).into_iter().filter(|d| {
            // Gone declarations are what publishing retires; everything else must be fixed.
            !(matches!(
                d.rule,
                "ledger.type-kept" | "ledger.member-kept" | "ledger.template-kept"
            ) && d.message.contains("is gone"))
        }));
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    let mut ledger = previous.cloned().unwrap_or(Ledger {
        ledger_version: LEDGER_VERSION,
        namespace: pack.namespace.clone(),
        types: vec![],
        retired_types: vec![],
        templates: vec![],
        retired_templates: vec![],
    });
    let declared: BTreeMap<u32, &BlockTypeDecl> = pack
        .types
        .iter()
        .filter_map(|t| Some((t.number?, t)))
        .collect();
    // Retire types and members the pack no longer declares.
    let mut kept = Vec::new();
    for mut lt in std::mem::take(&mut ledger.types) {
        match declared.get(&lt.number) {
            None => ledger.retired_types.push(LedgerRetiredType {
                number: lt.number,
                id: lt.id,
            }),
            Some(t) => {
                let now: BTreeSet<u32> = members(t).into_iter().filter_map(|(n, _, _)| n).collect();
                let (stay, gone): (Vec<_>, Vec<_>) = lt
                    .members
                    .into_iter()
                    .partition(|m| now.contains(&m.number));
                lt.members = stay;
                lt.retired_members.extend(gone);
                kept.push(lt);
            }
        }
    }
    ledger.types = kept;
    let declared_templates: BTreeMap<u32, &str> = pack
        .templates
        .iter()
        .filter_map(|t| Some((t.number?, t.id.as_str())))
        .collect();
    let gone = std::mem::take(&mut ledger.templates)
        .into_iter()
        .filter(|t| !declared_templates.contains_key(&t.number));
    ledger.retired_templates.extend(gone);
    ledger.templates = declared_templates
        .into_iter()
        .map(|(number, id)| LedgerRetiredType {
            number,
            id: id.to_owned(),
        })
        .collect();
    // Add new types and members.
    for (n, t) in &declared {
        let entry = match ledger.types.iter_mut().position(|lt| lt.number == *n) {
            Some(i) => &mut ledger.types[i],
            None => {
                ledger.types.push(LedgerType {
                    number: *n,
                    id: t.id.clone(),
                    members: vec![],
                    retired_members: vec![],
                });
                ledger.types.last_mut().unwrap()
            }
        };
        for (m, name, kind) in members(t) {
            let Some(m) = m else { continue };
            if !entry.members.iter().any(|x| x.number == m) {
                entry.members.push(LedgerMember {
                    number: m,
                    name: name.to_owned(),
                    kind,
                });
            }
        }
        entry.members.sort();
    }
    ledger.types.sort_by_key(|t| t.number);
    ledger.retired_types.sort_by_key(|t| t.number);
    Ok(ledger)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(json: &str) -> BlockPack {
        serde_json::from_str(json).unwrap()
    }

    const V1: &str = r#"{"namespace":"a","types":[
        {"id":"sys","number":1,"title":"S","fields":[{"name":"kind","number":1,"type":"string"}],
         "links":[{"label":"subs","number":2,"kind":"child","targets":["a.sys"],"role":"forward","delete":"back"}]},
        {"id":"ep","number":2,"title":"E"}]}"#;

    #[test]
    fn the_built_in_pack_is_numbered_and_matches_its_published_ledger() {
        let core: BlockPack = serde_json::from_str(include_str!("core-blocks.json")).unwrap();
        let ledger: Ledger = serde_json::from_str(include_str!("core-blocks.ledger.json")).unwrap();
        assert!(check_numbers("core", &core).is_empty());
        assert!(
            check(&core, &ledger).is_empty(),
            "{:?}",
            check(&core, &ledger)
        );
        // Publishing again changes nothing: every allocation is recorded.
        assert!(unpublished(&core, Some(&ledger)).is_empty());
        assert_eq!(publish("core", &core, Some(&ledger)).unwrap(), ledger);
    }

    #[test]
    fn every_type_and_member_needs_a_unique_number() {
        assert!(check_numbers("p", &pack(V1)).is_empty());
        let bad = pack(
            r#"{"namespace":"a","types":[
            {"id":"x","title":"X","fields":[{"name":"f","number":1,"type":"string"},{"name":"g","number":1,"type":"int"}]},
            {"id":"y","number":3,"title":"Y"},{"id":"z","number":3,"title":"Z"}]}"#,
        );
        let rules: Vec<_> = check_numbers("p", &bad).iter().map(|d| d.rule).collect();
        assert_eq!(
            rules,
            [
                "pack.numbers-assigned",
                "type.member-number-unique",
                "type.number-unique"
            ]
        );
    }

    #[test]
    fn a_published_number_keeps_its_meaning_and_a_retired_one_is_never_reused() {
        let v1 = pack(V1);
        let ledger = publish("p", &v1, None).unwrap();
        assert!(check(&v1, &ledger).is_empty());
        assert!(unpublished(&v1, Some(&ledger)).is_empty());

        // Moving declarations and adding a member changes nothing published.
        let v2 = pack(
            r#"{"namespace":"a","types":[
            {"id":"ep","number":2,"title":"Endpoint"},
            {"id":"sys","number":1,"title":"System","fields":[{"name":"kind","number":1,"type":"string"},{"name":"summary","number":3,"type":"string"}],
             "links":[{"label":"subs","number":2,"kind":"child","targets":["a.sys"],"role":"forward","delete":"back"}]}]}"#,
        );
        assert!(check(&v2, &ledger).is_empty());
        assert_eq!(unpublished(&v2, Some(&ledger)), ["a.sys.summary"]);

        // Removing `ep` and `kind` is refused until published, which retires them.
        let v3 = pack(
            r#"{"namespace":"a","types":[
            {"id":"sys","number":1,"title":"S","links":[{"label":"subs","number":2,"kind":"child","targets":["a.sys"],"role":"forward","delete":"back"}]}]}"#,
        );
        let rules: Vec<_> = check(&v3, &ledger).iter().map(|d| d.rule).collect();
        assert_eq!(rules, ["ledger.member-kept", "ledger.type-kept"]);
        let ledger3 = publish("p", &v3, Some(&ledger)).unwrap();
        assert_eq!(ledger3.retired_types[0].id, "ep");
        assert_eq!(ledger3.types[0].retired_members[0].name, "kind");
        assert!(check(&v3, &ledger3).is_empty());

        // Reusing a retired number, or giving a published one another meaning, is refused.
        let reuse = pack(
            r#"{"namespace":"a","types":[
            {"id":"sys","number":1,"title":"S","fields":[{"name":"colour","number":1,"type":"string"}],
             "links":[{"label":"subs","number":2,"kind":"child","targets":["a.sys"],"role":"forward","delete":"back"}]},
            {"id":"op","number":2,"title":"O"}]}"#,
        );
        let rules: Vec<_> = check(&reuse, &ledger3).iter().map(|d| d.rule).collect();
        assert_eq!(
            rules,
            ["ledger.number-not-reused", "ledger.number-not-reused"]
        );
        assert!(publish("p", &reuse, Some(&ledger3)).is_err());
        let renamed = pack(
            V1.replace(r#"{"name":"kind""#, r#"{"name":"sort""#)
                .as_str(),
        );
        let rules: Vec<_> = check(&renamed, &ledger).iter().map(|d| d.rule).collect();
        assert_eq!(rules, ["ledger.member-kept"]);
        assert!(publish("p", &renamed, Some(&ledger)).is_err());
    }
}

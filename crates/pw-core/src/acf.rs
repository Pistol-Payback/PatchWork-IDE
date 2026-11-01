//! ACF (Abstract Concept File, `.acf`): any concept mapped into a block tree, validated
//! against a [`Registry`]. The render window draws an ACF the way Nif Kit's draws a NIF.
//!
//! Format: `schemas/acf.schema.json`. Contract: `docs/contracts/block-model.md`.
//! Links are values (`{ label: [blockId, ...] }`); incoming edges are always derived.

use std::collections::{BTreeMap, HashMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::registry::{diag, Cardinality, DeletePolicy, Diagnostic, FieldType, Registry, Role};

pub const ACF_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConceptFile {
    pub schema_version: u32,
    /// Blocks shown at the top of the tree.
    #[serde(default)]
    pub roots: Vec<String>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Block {
    pub id: String,
    /// Qualified type id, e.g. `architecture.system`.
    #[serde(rename = "type")]
    pub ty: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub fields: serde_json::Map<String, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<String, Vec<String>>,
}

impl ConceptFile {
    /// Every rule in `block-model.md` "Document rules". An empty result means valid.
    pub fn validate(&self, reg: &Registry) -> Vec<Diagnostic> {
        let mut d = Vec::new();
        if self.schema_version != ACF_SCHEMA_VERSION {
            d.push(diag(
                "acf.schema-version",
                "acf",
                format!(
                    "schemaVersion {} is not {ACF_SCHEMA_VERSION}",
                    self.schema_version
                ),
            ));
        }
        let mut by_id: HashMap<&str, &Block> = HashMap::new();
        for b in &self.blocks {
            if by_id.insert(&b.id, b).is_some() {
                d.push(diag("block.unique-id", &b.id, "duplicate block id"));
            }
        }
        for r in &self.roots {
            if !by_id.contains_key(r.as_str()) {
                d.push(diag(
                    "acf.roots-exist",
                    r,
                    "root is not a block in this ACF",
                ));
            }
        }
        for b in &self.blocks {
            if reg.get(&b.ty).is_none() {
                d.push(diag(
                    "block.type-registered",
                    &b.id,
                    format!("type `{}` is not registered", b.ty),
                ));
                continue;
            }
            check_fields(reg, b, &mut d);
            check_links(reg, b, &by_id, &mut d);
            check_link_constraints(reg, b, &mut d);
        }
        check_ownership(reg, self, &mut d);
        check_crossings(reg, self, &mut d);
        d
    }
}

/// Crossings (ADR 0013): `block.crossing-two-sides` (a crossing joins exactly two different
/// blocks), `block.crossing-via-owned` (each item it goes through is owned, through a forward
/// link, by one of its two sides) and `block.crossing-unique` (one crossing of a type per pair).
fn check_crossings(reg: &Registry, doc: &ConceptFile, d: &mut Vec<Diagnostic>) {
    let by_id: HashMap<&str, &Block> = doc.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let owns = |side: &str, item: &str| {
        by_id.get(side).is_some_and(|s| {
            s.links.iter().any(|(label, ts)| {
                reg.link(&s.ty, label)
                    .is_some_and(|l| l.role == Role::Forward)
                    && ts.iter().any(|t| t == item)
            })
        })
    };
    let mut pairs: HashMap<(&str, [&str; 2]), &str> = HashMap::new();
    for b in &doc.blocks {
        let Some((sides, via)) = reg.crossing(&b.ty) else {
            continue;
        };
        let mut ends: Vec<&str> = b
            .links
            .get(&sides.label)
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        ends.sort_unstable();
        ends.dedup();
        let [x, y] = ends[..] else {
            d.push(diag(
                "block.crossing-two-sides",
                &b.id,
                format!("`{}` must name exactly two different blocks", sides.label),
            ));
            continue;
        };
        if let Some(prev) = pairs.insert((b.ty.as_str(), [x, y]), &b.id) {
            d.push(diag(
                "block.crossing-unique",
                &b.id,
                format!("`{prev}` already joins `{x}` and `{y}`"),
            ));
        }
        for item in b.links.get(&via.label).into_iter().flatten() {
            if !owns(x, item) && !owns(y, item) {
                d.push(diag(
                    "block.crossing-via-owned",
                    &b.id,
                    format!("`{item}` is owned by neither `{x}` nor `{y}`"),
                ));
            }
        }
    }
}

fn check_fields(reg: &Registry, b: &Block, d: &mut Vec<Diagnostic>) {
    let decls = reg.fields(&b.ty);
    let open = reg.get(&b.ty).is_some_and(|t| t.decl.open_fields);
    for f in &decls {
        match b.fields.get(&f.name) {
            None if f.required => d.push(diag(
                "block.required-field",
                &b.id,
                format!("missing field `{}`", f.name),
            )),
            Some(v) if !matches_type(v, f.ty) => d.push(diag(
                "block.field-type",
                &b.id,
                format!("field `{}` is not a {:?}", f.name, f.ty),
            )),
            _ => {}
        }
    }
    if !open {
        for name in b
            .fields
            .keys()
            .filter(|n| !decls.iter().any(|f| &f.name == *n))
        {
            d.push(diag(
                "block.field-declared",
                &b.id,
                format!("`{}` declares no field `{name}`", b.ty),
            ));
        }
    }
}

fn matches_type(v: &Value, ty: FieldType) -> bool {
    match ty {
        FieldType::String => v.is_string(),
        FieldType::Int => v.is_i64() || v.is_u64(),
        FieldType::Float => v.is_number(),
        FieldType::Bool => v.is_boolean(),
        FieldType::StringList => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
        FieldType::Json => true,
    }
}

fn check_links(reg: &Registry, b: &Block, by_id: &HashMap<&str, &Block>, d: &mut Vec<Diagnostic>) {
    for (label, targets) in &b.links {
        let Some(decl) = reg.link(&b.ty, label) else {
            d.push(diag(
                "block.link-declared",
                &b.id,
                format!("`{}` declares no link `{label}`", b.ty),
            ));
            continue;
        };
        if decl.cardinality == Cardinality::One && targets.len() > 1 {
            d.push(diag(
                "block.link-cardinality",
                &b.id,
                format!("link `{label}` takes one target"),
            ));
        }
        for t in targets {
            match by_id.get(t.as_str()) {
                None => d.push(diag(
                    "block.link-target-exists",
                    &b.id,
                    format!("`{label}` → `{t}` does not exist"),
                )),
                // An unregistered target type is already reported as `block.type-registered`.
                Some(tb)
                    if reg.get(&tb.ty).is_some()
                        && !decl.targets.iter().any(|allowed| reg.is_a(&tb.ty, allowed)) =>
                {
                    d.push(diag(
                        "block.link-target-type",
                        &b.id,
                        format!(
                            "`{label}` → `{t}` is a `{}`, expected one of {:?}",
                            tb.ty, decl.targets
                        ),
                    ))
                }
                _ => {}
            }
        }
    }
}

/// `block.required-link` and `block.links-distinct`.
fn check_link_constraints(reg: &Registry, b: &Block, d: &mut Vec<Diagnostic>) {
    let set = |label: &str| b.links.get(label).filter(|ts| !ts.is_empty());
    for l in reg.links(&b.ty).into_iter().filter(|l| l.required) {
        if set(&l.label).is_none() {
            d.push(diag(
                "block.required-link",
                &b.id,
                format!("`{}` requires link `{}`", b.ty, l.label),
            ));
        }
    }
    for group in reg.distinct_links(&b.ty) {
        let targets: Vec<&String> = group.iter().filter_map(|l| set(l)?.first()).collect();
        let unique: HashSet<&&String> = targets.iter().collect();
        if unique.len() < targets.len() {
            d.push(diag(
                "block.links-distinct",
                &b.id,
                format!("links {group:?} must point at different blocks"),
            ));
        }
    }
}

/// `block.single-owner` and `block.tree-acyclic`: owned forward links form a forest.
fn check_ownership(reg: &Registry, doc: &ConceptFile, d: &mut Vec<Diagnostic>) {
    let mut owner: HashMap<&str, &str> = HashMap::new();
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    for b in &doc.blocks {
        for (label, targets) in &b.links {
            let Some(decl) = reg.link(&b.ty, label) else {
                continue;
            };
            if decl.role != Role::Forward {
                continue;
            }
            for t in targets {
                children.entry(&b.id).or_default().push(t);
                if decl.delete == DeletePolicy::Owned {
                    if let Some(prev) = owner.insert(t, &b.id) {
                        if prev != b.id {
                            d.push(diag(
                                "block.single-owner",
                                t,
                                format!("owned by both `{prev}` and `{}`", b.id),
                            ));
                        }
                    }
                }
            }
        }
    }
    // Forward links may share targets (multiple occurrences) but must not form a cycle.
    let mut done = HashSet::new();
    for b in &doc.blocks {
        let mut path = Vec::new();
        if let Some(at) = find_cycle(&b.id, &children, &mut path, &mut done) {
            d.push(diag("block.tree-acyclic", at, "forward links form a cycle"));
            return;
        }
    }
}

fn find_cycle<'a>(
    node: &'a str,
    children: &HashMap<&'a str, Vec<&'a str>>,
    path: &mut Vec<&'a str>,
    done: &mut HashSet<&'a str>,
) -> Option<&'a str> {
    if path.contains(&node) {
        return Some(node);
    }
    if done.contains(node) {
        return None;
    }
    path.push(node);
    for c in children.get(node).into_iter().flatten() {
        if let Some(at) = find_cycle(c, children, path, done) {
            return Some(at);
        }
    }
    path.pop();
    done.insert(node);
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(json: &str) -> ConceptFile {
        serde_json::from_str(json).unwrap()
    }

    fn rules(json: &str) -> Vec<&'static str> {
        doc(json)
            .validate(&Registry::with_core())
            .into_iter()
            .map(|d| d.rule)
            .collect()
    }

    #[test]
    fn abstract_blocks_map_free_form_concepts() {
        let r = rules(
            r#"{"schemaVersion":1,"roots":["a"],"blocks":[
                {"id":"a","type":"core.abstract","name":"Billing","fields":{"anything":[1,2]},"links":{"children":["b"]}},
                {"id":"b","type":"core.abstract","name":"Invoices"}]}"#,
        );
        assert!(r.is_empty(), "{r:?}");
    }

    #[test]
    fn closed_types_reject_undeclared_fields_and_missing_required() {
        let r = rules(
            r#"{"schemaVersion":1,"blocks":[{"id":"f","type":"core.file","fields":{"size":3}}]}"#,
        );
        assert!(r.contains(&"block.required-field"));
        assert!(r.contains(&"block.field-declared"));
    }

    #[test]
    fn link_target_types_are_enforced() {
        let r = rules(
            r#"{"schemaVersion":1,"blocks":[
                {"id":"w","type":"core.workspace","links":{"roots":["f"]}},
                {"id":"f","type":"core.file","fields":{"path":"x"}}]}"#,
        );
        assert_eq!(r, vec!["block.link-target-type"]);
    }

    fn stitch_registry() -> Registry {
        let pack: crate::registry::BlockPack = serde_json::from_str(
            r#"{"namespace":"a","types":[
                {"id":"sys","title":"S"},
                {"id":"st","title":"T","distinctLinks":[["owner","caller"]],"links":[
                  {"label":"owner","kind":"stitch","targets":["a.sys"],"role":"back","delete":"back","cardinality":"one","required":true},
                  {"label":"caller","kind":"stitch","targets":["a.sys"],"role":"back","delete":"back","cardinality":"one","required":true}]}]}"#,
        )
        .unwrap();
        let (reg, diags) = Registry::build([("p".to_owned(), pack)]);
        assert!(diags.is_empty(), "{diags:?}");
        reg
    }

    #[test]
    fn required_and_distinct_links_are_enforced() {
        let reg = stitch_registry();
        let rules = |json: &str| -> Vec<&'static str> {
            doc(json)
                .validate(&reg)
                .into_iter()
                .map(|d| d.rule)
                .collect()
        };
        let ok = rules(
            r#"{"schemaVersion":1,"blocks":[{"id":"x","type":"a.sys"},{"id":"y","type":"a.sys"},
                {"id":"s","type":"a.st","links":{"owner":["x"],"caller":["y"]}}]}"#,
        );
        assert!(ok.is_empty(), "{ok:?}");
        let missing = rules(
            r#"{"schemaVersion":1,"blocks":[{"id":"x","type":"a.sys"},
                {"id":"s","type":"a.st","links":{"owner":["x"]}}]}"#,
        );
        assert_eq!(missing, ["block.required-link"]);
        let same = rules(
            r#"{"schemaVersion":1,"blocks":[{"id":"x","type":"a.sys"},
                {"id":"s","type":"a.st","links":{"owner":["x"],"caller":["x"]}}]}"#,
        );
        assert_eq!(same, ["block.links-distinct"]);
    }

    #[test]
    fn crossings_join_two_sides_through_items_they_own_once_per_pair() {
        let pack: crate::registry::BlockPack = serde_json::from_str(
            r#"{"namespace":"a","types":[
                {"id":"ep","title":"E"},
                {"id":"sys","title":"S","links":[
                  {"label":"endpoints","kind":"child","targets":["a.ep"],"role":"forward","delete":"owned"}]},
                {"id":"st","title":"T","links":[
                  {"label":"systems","kind":"side","targets":["a.sys"],"role":"back","delete":"back","required":true,"crossing":"sides"},
                  {"label":"endpoints","kind":"reference","targets":["a.ep"],"role":"back","delete":"back","crossing":"via"}]}]}"#,
        )
        .unwrap();
        let (reg, diags) = Registry::build([("p".to_owned(), pack)]);
        assert!(diags.is_empty(), "{diags:?}");
        let rules = |blocks: &str| -> Vec<&'static str> {
            doc(&format!(
                r#"{{"schemaVersion":1,"blocks":[
                {{"id":"x","type":"a.sys","links":{{"endpoints":["ex"]}}}},{{"id":"ex","type":"a.ep"}},
                {{"id":"y","type":"a.sys","links":{{"endpoints":["ey"]}}}},{{"id":"ey","type":"a.ep"}},
                {{"id":"z","type":"a.sys","links":{{"endpoints":["ez"]}}}},{{"id":"ez","type":"a.ep"}},{blocks}]}}"#
            ))
            .validate(&reg)
            .into_iter()
            .map(|d| d.rule)
            .collect()
        };
        let ok = rules(
            r#"{"id":"s","type":"a.st","links":{"systems":["x","y"],"endpoints":["ex","ey"]}}"#,
        );
        assert!(ok.is_empty(), "{ok:?}");
        assert_eq!(
            rules(r#"{"id":"s","type":"a.st","links":{"systems":["x","x"]}}"#),
            ["block.crossing-two-sides"]
        );
        assert_eq!(
            rules(r#"{"id":"s","type":"a.st","links":{"systems":["x","y"],"endpoints":["ez"]}}"#),
            ["block.crossing-via-owned"]
        );
        assert_eq!(
            rules(
                r#"{"id":"s","type":"a.st","links":{"systems":["x","y"]}},
                   {"id":"t","type":"a.st","links":{"systems":["y","x"]}}"#
            ),
            ["block.crossing-unique"]
        );
    }

    #[test]
    fn ownership_must_be_a_forest() {
        let r = rules(
            r#"{"schemaVersion":1,"blocks":[
                {"id":"a","type":"core.abstract","links":{"children":["b"]}},
                {"id":"b","type":"core.abstract","links":{"children":["a"]}}]}"#,
        );
        assert!(r.contains(&"block.tree-acyclic"));

        let r = rules(
            r#"{"schemaVersion":1,"blocks":[
                {"id":"a","type":"core.abstract","links":{"children":["c"]}},
                {"id":"b","type":"core.abstract","links":{"children":["c"]}},
                {"id":"c","type":"core.abstract"}]}"#,
        );
        assert_eq!(r, vec!["block.single-owner"]);
    }
}

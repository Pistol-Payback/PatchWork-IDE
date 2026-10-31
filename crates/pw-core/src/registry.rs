//! Block type registry — the data-driven successor of Nif Kit's static
//! `registry::KINDS`. Types come from block packs (`schemas/block-pack.schema.json`)
//! shipped by plugins; the registry is still the single authority for walking links.
//!
//! Contract: `docs/contracts/block-model.md`. Diagnostic `rule` ids below are quoted there.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Namespace reserved for the built-in base types.
pub const CORE_NAMESPACE: &str = "core";
/// Every type without an explicit `extends` extends this.
pub const ABSTRACT: &str = "core.abstract";

const CORE_PACK: &str = include_str!("core-blocks.json");

/// A set of block types declared by one plugin component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlockPack {
    /// Prefix of every type id in the pack: `<namespace>.<type id>`.
    pub namespace: String,
    #[serde(default)]
    pub types: Vec<BlockTypeDecl>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlockTypeDecl {
    /// Local id; the registered id is `<namespace>.<id>`.
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Qualified id of the parent type. Defaults to `core.abstract`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    /// Accept fields that are not declared (not inherited by subtypes).
    #[serde(default, skip_serializing_if = "is_false")]
    pub open_fields: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldDecl>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkDecl>,
    /// Groups of `one`-cardinality links whose targets must all differ on a block (e.g. a
    /// Stitch's `owner` and `caller`). Inherited by subtypes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub distinct_links: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FieldDecl {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: FieldType,
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum FieldType {
    String,
    Int,
    Float,
    Bool,
    StringList,
    Json,
}

/// A link field (Nif Kit `LinkField`). Links are values on the source block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkDecl {
    pub label: String,
    /// Edge class for UI and walks: `child`, `stitch`, `call`, `reference`, `controlFlow`, `dataFlow`, ...
    pub kind: String,
    /// Allowed target types (qualified); a target may be any subtype of one of them.
    pub targets: Vec<String>,
    pub role: Role,
    pub delete: DeletePolicy,
    #[serde(default)]
    pub cardinality: Cardinality,
    /// Every block of the type must set this link to at least one target.
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
    /// Marks a crossing: the block connects a `provider` (what it is defined by) and a
    /// `consumer` (what uses it), e.g. a Stitch's owner and caller. Isolation classifies such
    /// blocks against an island (ADR 0005). Requires cardinality `one`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<EndpointRole>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum EndpointRole {
    Provider,
    Consumer,
}

/// Forward links build the tree; back links are navigational only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Forward,
    Back,
}

/// `owned`: target is deleted with the source. `back`: only the link is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum DeletePolicy {
    Owned,
    Back,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Cardinality {
    One,
    #[default]
    Many,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// A problem with one pack (`subject` = plugin id) or one document block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub rule: &'static str,
    pub subject: String,
    pub message: String,
}

pub(crate) fn diag(
    rule: &'static str,
    subject: impl Into<String>,
    message: impl Into<String>,
) -> Diagnostic {
    Diagnostic {
        rule,
        subject: subject.into(),
        message: message.into(),
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredType {
    /// Qualified id.
    pub id: String,
    /// Plugin that declared it (`core` for built-ins).
    pub plugin: String,
    pub decl: BlockTypeDecl,
}

#[derive(Debug, Clone)]
pub struct Registry {
    types: BTreeMap<String, RegisteredType>,
    namespaces: BTreeMap<String, String>,
}

impl Registry {
    /// A registry holding only the built-in `core.*` types.
    pub fn with_core() -> Self {
        let pack: BlockPack = serde_json::from_str(CORE_PACK).expect("core-blocks.json is valid");
        let mut reg = Registry {
            types: BTreeMap::new(),
            namespaces: BTreeMap::new(),
        };
        let diags = reg.try_add(CORE_NAMESPACE, &pack, true);
        assert!(diags.is_empty(), "core-blocks.json is invalid: {diags:?}");
        reg
    }

    /// Core types plus every pack that validates. Packs may reference each other's types in
    /// any order; a pack whose references never resolve, or that is invalid, is rejected as a
    /// whole and reported, and the other packs still load (Nif Kit per-plugin diagnostics).
    pub fn build(packs: impl IntoIterator<Item = (String, BlockPack)>) -> (Self, Vec<Diagnostic>) {
        let mut reg = Self::with_core();
        let mut pending: Vec<(String, BlockPack)> = packs.into_iter().collect();
        let mut diags = Vec::new();
        loop {
            let before = pending.len();
            let mut still = Vec::new();
            for (plugin, pack) in pending {
                if reg.unresolved_refs(&pack).is_empty() {
                    diags.extend(reg.try_add(&plugin, &pack, false));
                } else {
                    still.push((plugin, pack));
                }
            }
            pending = still;
            if pending.is_empty() || pending.len() == before {
                break;
            }
        }
        for (plugin, pack) in pending {
            let missing: Vec<_> = reg.unresolved_refs(&pack).into_iter().collect();
            diags.push(diag(
                "pack.references-resolve",
                plugin,
                format!(
                    "pack `{}` references unknown types: {}",
                    pack.namespace,
                    missing.join(", ")
                ),
            ));
        }
        (reg, diags)
    }

    pub fn get(&self, id: &str) -> Option<&RegisteredType> {
        self.types.get(id)
    }

    pub fn types(&self) -> impl Iterator<Item = &RegisteredType> {
        self.types.values()
    }

    /// Parent chain from `id` (inclusive) up to `core.abstract`.
    pub fn ancestry<'a>(&'a self, id: &'a str) -> Vec<&'a str> {
        let mut out = Vec::new();
        let mut cur = Some(id);
        while let Some(t) = cur {
            if out.contains(&t) || !self.types.contains_key(t) {
                break;
            }
            out.push(t);
            cur = self.parent_of(t);
        }
        out
    }

    pub fn is_a(&self, id: &str, ancestor: &str) -> bool {
        self.ancestry(id).contains(&ancestor)
    }

    /// Links declared on `id` and its ancestors, nearest-ancestor-last.
    pub fn links(&self, id: &str) -> Vec<&LinkDecl> {
        let mut chain = self.ancestry(id);
        chain.reverse();
        chain
            .iter()
            .flat_map(|t| self.types[*t].decl.links.iter())
            .collect()
    }

    pub fn link(&self, id: &str, label: &str) -> Option<&LinkDecl> {
        self.links(id).into_iter().find(|l| l.label == label)
    }

    /// The `(provider, consumer)` endpoint links of `id`, if its type is a crossing.
    pub fn endpoints(&self, id: &str) -> Option<(&LinkDecl, &LinkDecl)> {
        let links = self.links(id);
        let role = |r: EndpointRole| links.iter().copied().find(|l| l.endpoint == Some(r));
        Some((role(EndpointRole::Provider)?, role(EndpointRole::Consumer)?))
    }

    /// Whether blocks of type `id` can be the end of some crossing type (a System can; a file
    /// usually cannot). Isolation only roots islands at such blocks.
    pub fn is_endpoint_target(&self, id: &str) -> bool {
        self.types().any(|t| {
            self.links(&t.id).iter().any(|l| {
                l.endpoint.is_some() && l.targets.iter().any(|target| self.is_a(id, target))
            })
        })
    }

    /// `distinctLinks` groups declared on `id` and its ancestors.
    pub fn distinct_links(&self, id: &str) -> Vec<&Vec<String>> {
        self.ancestry(id)
            .iter()
            .flat_map(|t| self.types[*t].decl.distinct_links.iter())
            .collect()
    }

    /// Fields declared on `id` and its ancestors.
    pub fn fields(&self, id: &str) -> Vec<&FieldDecl> {
        let mut chain = self.ancestry(id);
        chain.reverse();
        chain
            .iter()
            .flat_map(|t| self.types[*t].decl.fields.iter())
            .collect()
    }

    fn parent_of(&self, id: &str) -> Option<&str> {
        if id == ABSTRACT {
            return None;
        }
        Some(
            self.types
                .get(id)?
                .decl
                .extends
                .as_deref()
                .unwrap_or(ABSTRACT),
        )
    }

    /// Type ids a pack refers to that are neither registered nor declared in the pack itself.
    fn unresolved_refs(&self, pack: &BlockPack) -> BTreeSet<String> {
        let own: HashSet<String> = pack
            .types
            .iter()
            .map(|t| format!("{}.{}", pack.namespace, t.id))
            .collect();
        pack.types
            .iter()
            .flat_map(|t| {
                t.extends
                    .iter()
                    .chain(t.links.iter().flat_map(|l| l.targets.iter()))
            })
            .filter(|r| !own.contains(*r) && !self.types.contains_key(*r))
            .cloned()
            .collect()
    }

    /// Validate a pack whose references resolve, and register it if it is valid.
    fn try_add(&mut self, plugin: &str, pack: &BlockPack, core: bool) -> Vec<Diagnostic> {
        let mut d = Vec::new();
        let ns = pack.namespace.as_str();
        if !valid_ident(ns) {
            d.push(diag(
                "pack.namespace-valid",
                plugin,
                format!("namespace `{ns}` must match [a-z][a-z0-9-]*"),
            ));
        }
        if (ns == CORE_NAMESPACE) != core {
            d.push(diag(
                "pack.namespace-reserved",
                plugin,
                "namespace `core` is reserved for built-in types",
            ));
        }
        if let Some(owner) = self.namespaces.get(ns) {
            d.push(diag(
                "pack.namespace-unique",
                plugin,
                format!("namespace `{ns}` is already declared by `{owner}`"),
            ));
        }
        let mut local = HashSet::new();
        for t in &pack.types {
            if !valid_ident(&t.id) {
                d.push(diag(
                    "type.id-valid",
                    plugin,
                    format!("type id `{}` must match [a-z][a-z0-9-]*", t.id),
                ));
            }
            if !local.insert(t.id.as_str()) {
                d.push(diag(
                    "type.unique-id",
                    plugin,
                    format!("type `{ns}.{}` is declared twice", t.id),
                ));
            }
        }
        if !d.is_empty() {
            return d;
        }

        // Register tentatively so inheritance inside the pack resolves, then roll back on error.
        let ids: Vec<String> = pack
            .types
            .iter()
            .map(|t| format!("{ns}.{}", t.id))
            .collect();
        for (t, id) in pack.types.iter().zip(&ids) {
            self.types.insert(
                id.clone(),
                RegisteredType {
                    id: id.clone(),
                    plugin: plugin.to_owned(),
                    decl: t.clone(),
                },
            );
        }
        for id in &ids {
            d.extend(self.check_type(plugin, id));
        }
        if d.is_empty() {
            self.namespaces.insert(ns.to_owned(), plugin.to_owned());
        } else {
            for id in &ids {
                self.types.remove(id);
            }
        }
        d
    }

    fn check_type(&self, plugin: &str, id: &str) -> Vec<Diagnostic> {
        let mut d = Vec::new();
        let chain = self.ancestry(id);
        if chain.last() != Some(&ABSTRACT) {
            d.push(diag(
                "type.extends-acyclic",
                plugin,
                format!("`{id}` does not inherit from {ABSTRACT} (cycle)"),
            ));
            return d;
        }
        let mut labels = HashSet::new();
        for l in self.links(id) {
            if !labels.insert(l.label.as_str()) {
                d.push(diag(
                    "type.link-label-unique",
                    plugin,
                    format!("`{id}` declares link `{}` twice (incl. inherited)", l.label),
                ));
            }
            if l.delete == DeletePolicy::Owned && l.role != Role::Forward {
                d.push(diag(
                    "link.owned-is-forward",
                    plugin,
                    format!("`{id}.{}` owns targets but is a back link", l.label),
                ));
            }
            if l.targets.is_empty() {
                d.push(diag(
                    "link.has-targets",
                    plugin,
                    format!("`{id}.{}` declares no target types", l.label),
                ));
            }
        }
        let endpoint_links: Vec<&LinkDecl> = self
            .links(id)
            .into_iter()
            .filter(|l| l.endpoint.is_some())
            .collect();
        for l in &endpoint_links {
            if l.cardinality != Cardinality::One {
                d.push(diag(
                    "link.endpoint-single",
                    plugin,
                    format!(
                        "`{id}.{}` is an endpoint and must have cardinality `one`",
                        l.label
                    ),
                ));
            }
        }
        if !endpoint_links.is_empty() {
            let count = |r| {
                endpoint_links
                    .iter()
                    .filter(|l| l.endpoint == Some(r))
                    .count()
            };
            if count(EndpointRole::Provider) != 1 || count(EndpointRole::Consumer) != 1 {
                d.push(diag(
                    "type.endpoints-paired",
                    plugin,
                    format!("`{id}` must declare exactly one provider and one consumer endpoint"),
                ));
            }
        }
        for group in self.distinct_links(id) {
            for label in group {
                match self.link(id, label) {
                    Some(l) if l.cardinality == Cardinality::One => {}
                    Some(_) => d.push(diag(
                        "type.distinct-links-single",
                        plugin,
                        format!("`{id}.{label}` in distinctLinks must have cardinality `one`"),
                    )),
                    None => d.push(diag(
                        "type.distinct-links-declared",
                        plugin,
                        format!("`{id}` lists unknown link `{label}` in distinctLinks"),
                    )),
                }
            }
        }
        let mut names = HashSet::new();
        for f in self.fields(id) {
            if !names.insert(f.name.as_str()) {
                d.push(diag(
                    "type.field-name-unique",
                    plugin,
                    format!("`{id}` declares field `{}` twice (incl. inherited)", f.name),
                ));
            }
        }
        d
    }
}

fn valid_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(json: &str) -> BlockPack {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn core_types_load() {
        let reg = Registry::with_core();
        assert!(reg.is_a("core.file", ABSTRACT));
        assert!(reg.link("core.workspace", "roots").is_some());
        // Inherited from core.abstract.
        assert!(reg.link("core.file", "children").is_some());
    }

    #[test]
    fn packs_resolve_in_any_order() {
        let a = pack(r#"{"namespace":"a","types":[{"id":"x","title":"X","extends":"b.y"}]}"#);
        let b = pack(r#"{"namespace":"b","types":[{"id":"y","title":"Y"}]}"#);
        let (reg, diags) = Registry::build([("pa".into(), a), ("pb".into(), b)]);
        assert!(diags.is_empty(), "{diags:?}");
        assert!(reg.is_a("a.x", "b.y"));
    }

    #[test]
    fn invalid_pack_is_rejected_alone() {
        let bad = pack(
            r#"{"namespace":"bad","types":[{"id":"x","title":"X","links":[
                {"label":"l","kind":"child","targets":["core.abstract"],"role":"back","delete":"owned"}]}]}"#,
        );
        let good = pack(r#"{"namespace":"good","types":[{"id":"y","title":"Y"}]}"#);
        let (reg, diags) = Registry::build([("pbad".into(), bad), ("pgood".into(), good)]);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].rule, "link.owned-is-forward");
        assert!(reg.get("bad.x").is_none());
        assert!(reg.get("good.y").is_some());
    }

    #[test]
    fn endpoints_must_be_single_and_paired() {
        let p = pack(
            r#"{"namespace":"e","types":[
                {"id":"s","title":"S"},
                {"id":"x","title":"X","links":[
                  {"label":"p","kind":"endpoint","targets":["e.s"],"role":"back","delete":"back","endpoint":"provider"}]},
                {"id":"y","title":"Y","links":[
                  {"label":"p","kind":"endpoint","targets":["e.s"],"role":"back","delete":"back","cardinality":"one","endpoint":"provider"},
                  {"label":"c","kind":"endpoint","targets":["e.s"],"role":"back","delete":"back","cardinality":"one","endpoint":"consumer"}]}]}"#,
        );
        let (_, diags) = Registry::build([("p".into(), p)]);
        let rules: Vec<_> = diags.iter().map(|d| d.rule).collect();
        assert_eq!(rules, ["link.endpoint-single", "type.endpoints-paired"]);

        let ok = pack(
            r#"{"namespace":"e","types":[
                {"id":"s","title":"S"},
                {"id":"y","title":"Y","links":[
                  {"label":"p","kind":"endpoint","targets":["e.s"],"role":"back","delete":"back","cardinality":"one","endpoint":"provider"},
                  {"label":"c","kind":"endpoint","targets":["e.s"],"role":"back","delete":"back","cardinality":"one","endpoint":"consumer"}]}]}"#,
        );
        let (reg, diags) = Registry::build([("p".into(), ok)]);
        assert!(diags.is_empty(), "{diags:?}");
        let (p, c) = reg.endpoints("e.y").unwrap();
        assert_eq!((p.label.as_str(), c.label.as_str()), ("p", "c"));
        assert!(reg.is_endpoint_target("e.s") && !reg.is_endpoint_target("e.y"));
    }

    #[test]
    fn distinct_links_must_name_single_links() {
        let p = pack(
            r#"{"namespace":"d","types":[{"id":"x","title":"X","distinctLinks":[["children","nope"]]}]}"#,
        );
        let (_, diags) = Registry::build([("p".into(), p)]);
        let rules: Vec<_> = diags.iter().map(|d| d.rule).collect();
        assert_eq!(
            rules,
            ["type.distinct-links-single", "type.distinct-links-declared"]
        );
    }

    #[test]
    fn unresolved_reference_is_reported() {
        let p = pack(r#"{"namespace":"a","types":[{"id":"x","title":"X","extends":"nope.y"}]}"#);
        let (_, diags) = Registry::build([("pa".into(), p)]);
        assert_eq!(diags[0].rule, "pack.references-resolve");
    }

    #[test]
    fn core_namespace_is_reserved_and_shadowing_inherited_links_fails() {
        let p = pack(r#"{"namespace":"core","types":[]}"#);
        let (_, diags) = Registry::build([("p".into(), p)]);
        assert!(diags.iter().any(|d| d.rule == "pack.namespace-reserved"));

        let shadow = pack(
            r#"{"namespace":"s","types":[{"id":"x","title":"X","links":[
                {"label":"children","kind":"child","targets":["core.abstract"],"role":"forward","delete":"owned"}]}]}"#,
        );
        let (_, diags) = Registry::build([("p".into(), shadow)]);
        assert_eq!(diags[0].rule, "type.link-label-unique");
    }
}

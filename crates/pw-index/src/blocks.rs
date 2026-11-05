//! Facts as blocks (ADR 0021 decision 2): a segment's facts are blocks of **predicate** types,
//! encoded in the ACF binary encoding, so facts and claims share one descriptor model, one codec
//! and one fuzz target, kept apart by file.
//!
//! Which types hold which facts is the pack's declaration (`initialize`'s `predicates`), never
//! named here (hard rule 2). Each fact's block key is its **logical key**: a digest of its
//! root and tier, its type and the values of the type's declared key fields, so it is the
//! same in every generation and survives compaction. Two contributions of one logical fact are
//! one block with `supports` counting them.

use std::collections::{BTreeMap, HashMap};

use pw_core::acf::{Block, ConceptFile, ACF_SCHEMA_VERSION};
use pw_core::encoding::PackIdentity;
use pw_core::registry::{Classification, Registry};
use serde_json::{Map, Value};

use crate::{Entity, FactLimit, Facts, Reference, Unit};

/// The predicate types a pack's facts are written as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Predicates {
    pub entity: String,
    pub reference: String,
    pub unit: String,
    pub limit: String,
    pub segment: String,
}

impl Predicates {
    /// From a pack's `initialize` answer (`predicates`).
    pub fn from_capabilities(caps: &Value) -> Result<Predicates, String> {
        let p = &caps["predicates"];
        let get = |k: &str| {
            p[k].as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("the pack declares no `{k}` predicate type"))
        };
        Ok(Predicates {
            entity: get("entity")?,
            reference: get("reference")?,
            unit: get("unit")?,
            limit: get("limit")?,
            segment: get("segment")?,
        })
    }

    fn all(&self) -> [&str; 5] {
        [
            &self.entity,
            &self.reference,
            &self.unit,
            &self.limit,
            &self.segment,
        ]
    }
}

/// What writing and reading fact segments needs: the registry holding the predicate types,
/// which types they are, and the packs' identities recorded in each segment.
#[derive(Debug, Clone)]
pub struct Codec {
    pub registry: Registry,
    pub predicates: Predicates,
    pub packs: BTreeMap<String, PackIdentity>,
}

impl Codec {
    /// Refused unless every predicate type is installed and is a predicate.
    pub fn new(
        registry: Registry,
        predicates: Predicates,
        packs: BTreeMap<String, PackIdentity>,
    ) -> Result<Codec, String> {
        for t in predicates.all() {
            if registry.get(t).is_none() {
                return Err(format!(
                    "fact type `{t}` is not installed (its plugin is missing): facts cannot be written"
                ));
            }
            if !registry.is_predicate(t) {
                return Err(format!("`{t}` is not a predicate type"));
            }
        }
        Ok(Codec {
            registry,
            predicates,
            packs,
        })
    }

    /// The active pack's predicates over `registry`.
    pub fn for_active_pack(
        registry: &Registry,
        packs: BTreeMap<String, PackIdentity>,
    ) -> Result<Codec, String> {
        let caps = crate::pack_capabilities()?;
        Codec::new(
            registry.clone(),
            Predicates::from_capabilities(&caps)?,
            packs,
        )
    }
}

/// Where a segment's facts are about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub prefix: String,
    pub tier: String,
    pub unit: Option<String>,
}

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// An entity's fields, its span flattened (`startLine`, …). What it is lives on the block, as
/// its type and template, and its tags live in the registry: neither is a field.
fn entity_fields(e: &Entity) -> Map<String, Value> {
    let mut m = obj(serde_json::to_value(e).unwrap_or(Value::Null));
    for k in ["template", "base", "tags", "unresolved"] {
        m.remove(k);
    }
    if let Some(Value::Object(span)) = m.remove("span") {
        m.extend(span);
    }
    m
}

fn entity_of(mut m: Map<String, Value>) -> Result<Entity, String> {
    let mut span = Map::new();
    for k in ["startLine", "endLine", "startByte", "endByte"] {
        if let Some(v) = m.remove(k) {
            span.insert(k.to_owned(), v);
        }
    }
    m.insert("span".into(), Value::Object(span));
    m.insert("template".into(), Value::from(""));
    m.insert("base".into(), Value::from(""));
    serde_json::from_value(Value::Object(m)).map_err(|e| format!("entity: {e}"))
}

fn key_text(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

impl Codec {
    /// A fact's logical key: its root, tier, type and key fields' values. The unit a layer
    /// covers is not part of it, so merging a tier's layers keeps every key.
    fn key(
        &self,
        scope: &Scope,
        ty: &str,
        template: Option<&str>,
        fields: &Map<String, Value>,
    ) -> String {
        let template = template.unwrap_or_default();
        let mut t = format!("{}\0{}\0{ty}\0{template}", scope.prefix, scope.tier);
        for k in self.registry.predicate_key(ty) {
            t.push('\0');
            t.push_str(&key_text(fields.get(k)));
        }
        format!("f{}", &crate::generations::digest(t.as_bytes())[..20])
    }

    /// `facts` as an ACF of fact blocks, in a deterministic order.
    /// Refused when two facts share a logical key but differ in another field: one block
    /// would silently drop the other's data.
    pub fn to_blocks(&self, facts: &Facts, scope: &Scope) -> Result<ConceptFile, String> {
        let p = &self.predicates;
        let mut blocks: Vec<Block> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut conflicts: Vec<String> = Vec::new();
        let mut add = |ty: &str, template: Option<&str>, fields: Map<String, Value>| {
            let id = self.key(scope, ty, template, &fields);
            match at.get(&id) {
                Some(&i) => {
                    let mut was = blocks[i].fields.clone();
                    was.remove("supports");
                    if was != fields {
                        conflicts.push(format!(
                            "`{ty}` {id}: {} and {} share a key",
                            serde_json::Value::Object(was),
                            serde_json::Value::Object(fields)
                        ));
                        return;
                    }
                    let n = blocks[i]
                        .fields
                        .get("supports")
                        .and_then(Value::as_u64)
                        .unwrap_or(1);
                    blocks[i]
                        .fields
                        .insert("supports".into(), Value::from(n + 1));
                }
                None => {
                    at.insert(id.clone(), blocks.len());
                    blocks.push(Block {
                        id,
                        ty: ty.to_owned(),
                        template: template.map(str::to_owned),
                        name: None,
                        fields,
                        links: BTreeMap::new(),
                    });
                }
            }
        };
        let mut seg = Map::new();
        seg.insert("scope".into(), Value::from(scope.prefix.clone()));
        seg.insert("tier".into(), Value::from(scope.tier.clone()));
        if let Some(u) = &scope.unit {
            seg.insert("unit".into(), Value::from(u.clone()));
        }
        seg.insert("pack".into(), Value::from(facts.pack.clone()));
        seg.insert("files".into(), Value::from(facts.files.clone()));
        seg.insert("unsupported".into(), Value::from(facts.unsupported.clone()));
        seg.insert("problems".into(), Value::from(facts.problems.clone()));
        add(&p.segment, None, seg);
        for u in &facts.units {
            add(
                &p.unit,
                None,
                obj(serde_json::to_value(u).unwrap_or(Value::Null)),
            );
        }
        for e in &facts.entities {
            // Stored as its base, naming its template: a block whose template goes missing
            // still says what it is.
            add(&e.base, Some(e.template.as_str()), entity_fields(e));
        }
        for r in &facts.references {
            add(
                &p.reference,
                None,
                obj(serde_json::to_value(r).unwrap_or(Value::Null)),
            );
        }
        for l in &facts.limits {
            add(
                &p.limit,
                None,
                obj(serde_json::to_value(l).unwrap_or(Value::Null)),
            );
        }
        if let Some(c) = conflicts.first() {
            return Err(format!(
                "{} fact(s) share a logical key with another of different content (the pack's key fields do not identify them), first {c}",
                conflicts.len()
            ));
        }
        Ok(ConceptFile {
            schema_version: ACF_SCHEMA_VERSION,
            roots: Vec::new(),
            blocks,
        })
    }

    /// The facts an ACF of fact blocks holds, and the scope its segment block names.
    pub fn from_blocks(&self, acf: &ConceptFile) -> Result<(Facts, Scope), String> {
        let p = &self.predicates;
        let mut f = Facts::default();
        let mut scope = None;
        for b in &acf.blocks {
            let mut m = b.fields.clone();
            let n = m
                .remove("supports")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .clamp(1, 1 << 20) as usize;
            if b.ty == p.segment {
                let s = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
                let list = |k: &str| -> Vec<String> {
                    m.get(k)
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                scope = Some(Scope {
                    prefix: s("scope"),
                    tier: s("tier"),
                    unit: m.get("unit").and_then(Value::as_str).map(str::to_owned),
                });
                f.pack = s("pack");
                f.files = list("files");
                f.unsupported = list("unsupported");
                f.problems = list("problems");
            } else if b.ty == p.unit {
                let u: Unit = serde_json::from_value(Value::Object(m))
                    .map_err(|e| format!("unit {}: {e}", b.id))?;
                f.units.extend(std::iter::repeat_n(u, n));
            } else if self.registry.matches(&b.ty, &p.entity) {
                let mut e = entity_of(m)?;
                e.base = b.ty.clone();
                e.template = b.template.clone().unwrap_or_default();
                // Read from the registry, never stored; a missing template is unresolved, and
                // its empty tags mean nothing.
                match self.registry.classification(b.template.as_deref()) {
                    Classification::Resolved(tags) => e.tags = tags.to_vec(),
                    Classification::Untemplated => {}
                    Classification::Unresolved => e.unresolved = true,
                }
                f.entities.extend(std::iter::repeat_n(e, n));
            } else if b.ty == p.reference {
                let r: Reference = serde_json::from_value(Value::Object(m))
                    .map_err(|e| format!("reference {}: {e}", b.id))?;
                f.references.extend(std::iter::repeat_n(r, n));
            } else if b.ty == p.limit {
                let l: FactLimit = serde_json::from_value(Value::Object(m))
                    .map_err(|e| format!("limit {}: {e}", b.id))?;
                f.limits.extend(std::iter::repeat_n(l, n));
            } else {
                return Err(format!("`{}` is not one of the pack's fact types", b.ty));
            }
        }
        let scope = scope.ok_or("the segment has no segment block")?;
        Ok((f, scope))
    }

    /// `facts` encoded as one fact segment (the ACF binary encoding), validated first: the
    /// schema and link rules run on facts as on claims.
    pub fn encode(&self, facts: &Facts, scope: &Scope) -> Result<Vec<u8>, String> {
        let acf = self.to_blocks(facts, scope)?;
        let d = acf.validate_facts(&self.registry);
        if !d.is_empty() {
            return Err(format!(
                "the facts do not fit their predicate types: {}",
                d.iter()
                    .take(5)
                    .map(|x| format!("{} {}: {}", x.rule, x.subject, x.message))
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        }
        pw_core::encoding::encode(&acf, &self.registry, &self.packs, None).map_err(|d| {
            d.iter()
                .map(|x| format!("{} {}: {}", x.rule, x.subject, x.message))
                .collect::<Vec<_>>()
                .join("; ")
        })
    }

    /// One fact segment's facts and scope. Decoded from its embedded descriptors, then checked:
    /// a block whose installed type differs is frozen, and a segment with frozen blocks is an
    /// error (its facts would be read by another schema), never partly read.
    pub fn decode(&self, bytes: &[u8]) -> Result<(Facts, Scope), String> {
        let d = pw_core::encoding::decode(bytes, Some(&self.registry)).map_err(|d| {
            d.iter()
                .map(|x| format!("{} {}: {}", x.rule, x.subject, x.message))
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        if !d.frozen.is_empty() {
            return Err(format!(
                "{} fact block(s) were written by another version of their types: re-cut",
                d.frozen.len()
            ));
        }
        self.from_blocks(&d.acf)
    }
}

/// A codec over a test pack declaring the five predicate types (`test.*`).
#[cfg(test)]
pub(crate) fn test_codec() -> Codec {
    let pack: pw_core::registry::BlockPack = serde_json::from_str(TEST_PACK).unwrap();
    let stub = serde_json::from_str(include_str!(
        "../../../tests/fixtures/pack-stub/blocks.json"
    ))
    .unwrap();
    let (reg, d) = Registry::build([("code".to_owned(), pack), ("stub".to_owned(), stub)]);
    assert!(d.is_empty(), "{d:?}");
    let p = |t: &str| format!("code.{t}");
    Codec::new(
        reg,
        Predicates {
            entity: p("entity"),
            reference: p("reference"),
            unit: p("unit"),
            limit: p("limit"),
            segment: p("segment"),
        },
        BTreeMap::new(),
    )
    .unwrap()
}

/// The code plugin's fact types, as a test pack (the plugin repository's own pack is checked
/// against the same shapes by its gate).
#[cfg(test)]
pub(crate) const TEST_PACK: &str = r#"{
  "namespace": "code",
  "types": [
    { "id": "segment", "number": 1, "title": "Segment", "predicate": true, "fields": [
      { "name": "scope", "number": 1, "type": "string", "required": true },
      { "name": "tier", "number": 2, "type": "string", "required": true },
      { "name": "unit", "number": 3, "type": "string" },
      { "name": "pack", "number": 4, "type": "string" },
      { "name": "files", "number": 5, "type": "stringList" },
      { "name": "unsupported", "number": 6, "type": "stringList" },
      { "name": "problems", "number": 7, "type": "stringList" },
      { "name": "supports", "number": 8, "type": "int" } ] },
    { "id": "unit", "number": 2, "title": "Unit", "predicate": true, "key": ["manifest"], "fields": [
      { "name": "package", "number": 1, "type": "string", "required": true },
      { "name": "version", "number": 2, "type": "string" },
      { "name": "manifest", "number": 3, "type": "string", "required": true },
      { "name": "dir", "number": 4, "type": "string" },
      { "name": "workspace", "number": 5, "type": "string" },
      { "name": "targets", "number": 6, "type": "json" },
      { "name": "deps", "number": 7, "type": "json" },
      { "name": "supports", "number": 8, "type": "int" } ] },
    { "id": "entity", "number": 3, "title": "Entity", "predicate": true, "key": ["file", "startByte", "path"], "fields": [
      { "name": "file", "number": 1, "type": "string", "required": true },
      { "name": "krate", "number": 2, "type": "string" },
      { "name": "path", "number": 3, "type": "string", "required": true },
      { "name": "name", "number": 4, "type": "string" },
      { "name": "startLine", "number": 6, "type": "int" },
      { "name": "endLine", "number": 7, "type": "int" },
      { "name": "startByte", "number": 8, "type": "int" },
      { "name": "endByte", "number": 9, "type": "int" },
      { "name": "fingerprint", "number": 10, "type": "string" },
      { "name": "signature", "number": 11, "type": "string" },
      { "name": "public", "number": 12, "type": "bool" },
      { "name": "supports", "number": 14, "type": "int" },
      { "name": "parent", "number": 15, "type": "string" },
      { "name": "visibility", "number": 16, "type": "string" },
      { "name": "attrs", "number": 17, "type": "stringList" } ] },
    { "id": "callable", "number": 6, "title": "Callable", "tags": ["code.entity"], "predicate": true, "key": ["file", "startByte", "path"], "fields": [
      { "name": "file", "number": 100, "type": "string", "required": true },
      { "name": "krate", "number": 101, "type": "string" },
      { "name": "path", "number": 102, "type": "string", "required": true },
      { "name": "name", "number": 103, "type": "string" },
      { "name": "startLine", "number": 104, "type": "int" },
      { "name": "endLine", "number": 105, "type": "int" },
      { "name": "startByte", "number": 106, "type": "int" },
      { "name": "endByte", "number": 107, "type": "int" },
      { "name": "fingerprint", "number": 108, "type": "string" },
      { "name": "signature", "number": 109, "type": "string" },
      { "name": "public", "number": 110, "type": "bool" },
      { "name": "supports", "number": 111, "type": "int" },
      { "name": "parent", "number": 112, "type": "string" },
      { "name": "visibility", "number": 113, "type": "string" },
      { "name": "attrs", "number": 114, "type": "stringList" },
      { "name": "receiver", "number": 1, "type": "string" },
      { "name": "qualifiers", "number": 2, "type": "stringList" } ] },
    { "id": "reexport", "number": 7, "title": "Re-export", "tags": ["code.entity"], "predicate": true, "key": ["file", "startByte", "path"], "fields": [
      { "name": "file", "number": 100, "type": "string", "required": true },
      { "name": "krate", "number": 101, "type": "string" },
      { "name": "path", "number": 102, "type": "string", "required": true },
      { "name": "name", "number": 103, "type": "string" },
      { "name": "startLine", "number": 104, "type": "int" },
      { "name": "endLine", "number": 105, "type": "int" },
      { "name": "startByte", "number": 106, "type": "int" },
      { "name": "endByte", "number": 107, "type": "int" },
      { "name": "fingerprint", "number": 108, "type": "string" },
      { "name": "signature", "number": 109, "type": "string" },
      { "name": "public", "number": 110, "type": "bool" },
      { "name": "supports", "number": 111, "type": "int" },
      { "name": "parent", "number": 112, "type": "string" },
      { "name": "visibility", "number": 113, "type": "string" },
      { "name": "attrs", "number": 114, "type": "stringList" },
      { "name": "target", "number": 1, "type": "string" } ] },
    { "id": "impl", "number": 8, "title": "Implementation", "tags": ["code.entity"], "predicate": true, "key": ["file", "startByte", "path"], "fields": [
      { "name": "file", "number": 100, "type": "string", "required": true },
      { "name": "krate", "number": 101, "type": "string" },
      { "name": "path", "number": 102, "type": "string", "required": true },
      { "name": "name", "number": 103, "type": "string" },
      { "name": "startLine", "number": 104, "type": "int" },
      { "name": "endLine", "number": 105, "type": "int" },
      { "name": "startByte", "number": 106, "type": "int" },
      { "name": "endByte", "number": 107, "type": "int" },
      { "name": "fingerprint", "number": 108, "type": "string" },
      { "name": "signature", "number": 109, "type": "string" },
      { "name": "public", "number": 110, "type": "bool" },
      { "name": "supports", "number": 111, "type": "int" },
      { "name": "parent", "number": 112, "type": "string" },
      { "name": "visibility", "number": 113, "type": "string" },
      { "name": "attrs", "number": 114, "type": "stringList" },
      { "name": "forType", "number": 1, "type": "string" },
      { "name": "implements", "number": 2, "type": "string" } ] },
    { "id": "reference", "number": 4, "title": "Reference", "predicate": true, "key": ["file", "line", "kind", "text", "from", "resolved"], "fields": [
      { "name": "file", "number": 1, "type": "string", "required": true },
      { "name": "line", "number": 2, "type": "int", "required": true },
      { "name": "from", "number": 3, "type": "string" },
      { "name": "kind", "number": 4, "type": "string", "required": true },
      { "name": "text", "number": 5, "type": "string" },
      { "name": "resolved", "number": 6, "type": "string" },
      { "name": "supports", "number": 7, "type": "int" } ] },
    { "id": "limit", "number": 5, "title": "Limit", "predicate": true, "key": ["file", "krate", "text"], "fields": [
      { "name": "problem", "number": 1, "type": "bool" },
      { "name": "file", "number": 2, "type": "string" },
      { "name": "krate", "number": 3, "type": "string" },
      { "name": "text", "number": 4, "type": "string", "required": true },
      { "name": "supports", "number": 5, "type": "int" } ] }
  ]
}"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> Scope {
        Scope {
            prefix: "plugins:".into(),
            tier: "syntax".into(),
            unit: None,
        }
    }

    /// A language plugin's templates gone: the facts still read, as their base shapes, and nothing
    /// claims to know what they are (ADR 0024).
    #[test]
    fn a_segment_read_without_its_templates_is_unresolved_and_keeps_them() {
        let (dir, parts) = crate::tests::two_roots("templates");
        let facts = crate::pack_facts(&parts[1].root, &parts[1].files).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let c = test_codec();
        let bytes = c.encode(&facts, &scope()).unwrap();
        let (with, _) = c.decode(&bytes).unwrap();
        assert_eq!(
            with.entities, facts.entities,
            "tags come back from the registry"
        );

        let pack: pw_core::registry::BlockPack = serde_json::from_str(TEST_PACK).unwrap();
        let (reg, d) = Registry::build([("code".to_owned(), pack)]);
        assert!(d.is_empty(), "{d:?}");
        let bare = Codec::new(reg, c.predicates.clone(), BTreeMap::new()).unwrap();
        let (without, _) = bare.decode(&bytes).unwrap();
        assert_eq!(without.entities.len(), facts.entities.len());
        assert!(without
            .entities
            .iter()
            .all(|e| e.unresolved && e.tags.is_empty()));
        assert!(without
            .entity("a::run")
            .is_none_or(|e| !e.is(crate::class::CALLABLE)));
        let unresolved = without.unresolved_templates();
        assert_eq!(unresolved.values().sum::<usize>(), facts.entities.len());
        assert!(unresolved.contains_key("stub.fn"), "{unresolved:?}");
        // A save keeps them: the identity is in the block, whoever reads it.
        let again = bare.encode(&without, &scope()).unwrap();
        let (back, _) = c.decode(&again).unwrap();
        assert_eq!(back.entities, facts.entities);
    }

    #[test]
    fn facts_round_trip_through_fact_blocks_in_the_binary_encoding() {
        let (dir, parts) = crate::tests::two_roots("blocks");
        let facts = crate::pack_facts(&parts[1].root, &parts[1].files).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let c = test_codec();
        let bytes = c.encode(&facts, &scope()).unwrap();
        assert!(pw_core::encoding::is_binary(&bytes));
        let (back, s) = c.decode(&bytes).unwrap();
        assert_eq!(s, scope());
        assert_eq!(back.entities, facts.entities);
        assert_eq!(back.units, facts.units);
        assert_eq!(back.files, facts.files);
        let mut a = back.references.clone();
        let mut b = facts.references.clone();
        let k = |r: &Reference| (r.file.clone(), r.line, r.kind.clone(), r.text.clone());
        a.sort_by_key(k);
        b.sort_by_key(k);
        assert_eq!(a, b);
        // Deterministic: the same facts, the same bytes.
        assert_eq!(c.encode(&facts, &scope()).unwrap(), bytes);
    }

    #[test]
    fn a_logical_fact_is_one_block_with_its_supports_and_keeps_its_key() {
        let c = test_codec();
        let r = Reference {
            file: "lib.rs".into(),
            line: 3,
            from: Some("k::f".into()),
            kind: "call".into(),
            text: "g".into(),
            resolved: None,
        };
        let facts = Facts {
            references: vec![r.clone(), r.clone()],
            ..Facts::default()
        };
        let acf = c.to_blocks(&facts, &scope()).unwrap();
        let refs: Vec<&Block> = acf
            .blocks
            .iter()
            .filter(|b| b.ty == "code.reference")
            .collect();
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].fields["supports"], 2);
        // The same reference resolved otherwise (one file compiled into two crates) is another
        // fact: both are kept.
        let both = Facts {
            references: vec![
                r.clone(),
                Reference {
                    resolved: Some("k::g".into()),
                    ..r.clone()
                },
            ],
            ..Facts::default()
        };
        let (back, _) = c
            .from_blocks(&c.to_blocks(&both, &scope()).unwrap())
            .unwrap();
        assert_eq!(back.references.len(), 2);
        let (back, _) = c.from_blocks(&acf).unwrap();
        assert_eq!(back.references.len(), 2);
        // The same key with other content is refused, never one of them dropped.
        let e = Entity {
            file: "lib.rs".into(),
            krate: "k".into(),
            path: "k::f".into(),
            name: "f".into(),
            template: "stub.fn".into(),
            base: "code.callable".into(),
            span: crate::Span {
                start_line: 1,
                end_line: 1,
                start_byte: 0,
                end_byte: 1,
            },
            fingerprint: "a".into(),
            public: true,
            ..Entity::default()
        };
        let two = Facts {
            entities: vec![
                e.clone(),
                Entity {
                    fingerprint: "b".into(),
                    ..e
                },
            ],
            ..Facts::default()
        };
        assert!(c
            .to_blocks(&two, &scope())
            .unwrap_err()
            .contains("share a logical key"));
    }

    #[test]
    fn a_grouped_reexport_is_one_fact_per_name() {
        // One declaration naming two items: one place, told apart by their paths.
        let e = |name: &str| Entity {
            file: "lib.stub".into(),
            krate: "b".into(),
            path: format!("b::{name}"),
            name: name.into(),
            template: "stub.reexport".into(),
            base: "code.reexport".into(),
            tags: vec![crate::class::REEXPORT.into()],
            target: Some(format!("b::http::{name}")),
            public: true,
            ..Entity::default()
        };
        let facts = Facts {
            entities: vec![e("A"), e("B")],
            ..Facts::default()
        };
        let c = test_codec();
        let (back, _) = c.decode(&c.encode(&facts, &scope()).unwrap()).unwrap();
        assert_eq!(back.entities, facts.entities);
        assert!(
            back.entities
                .iter()
                .filter(|e| e.is(crate::class::REEXPORT))
                .count()
                >= 2
        );
    }

    #[test]
    fn claims_files_refuse_fact_blocks_and_segments_admit_them() {
        let c = test_codec();
        let acf = c.to_blocks(&Facts::default(), &scope()).unwrap();
        let d = acf.validate(&c.registry);
        assert!(
            d.iter().any(|x| x.rule == pw_core::acf::PREDICATE_AUTHORED),
            "{d:?}"
        );
        assert!(acf.validate_facts(&c.registry).is_empty());
        // A codec over a type that is not a predicate is refused.
        let mut p = c.predicates.clone();
        p.entity = "core.group".into();
        assert!(Codec::new(c.registry.clone(), p, BTreeMap::new())
            .unwrap_err()
            .contains("not a predicate"));
    }
}

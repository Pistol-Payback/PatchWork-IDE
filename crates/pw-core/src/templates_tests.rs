//! Templates (ADR 0024) across the registry, the ledger, ACF validation and the binary encoding.

use std::collections::BTreeMap;

use crate::acf::{Block, ConceptFile, ACF_SCHEMA_VERSION};
use crate::encoding::{decode, encode};
use crate::ledger::{check, check_numbers, publish, unpublished};
use crate::registry::{BlockPack, Classification, Registry};

const BASE: &str = r#"{"namespace":"code","types":[
    {"id":"symbol","number":1,"title":"Symbol","fields":[{"name":"path","number":1,"type":"string"}]},
    {"id":"impl","number":2,"title":"Implementation","tags": ["code.symbol"]}]}"#;
const LANG: &str = r#"{"namespace":"lang","templates":[
    {"id":"struct","number":1,"base":"code.symbol","label":"Struct","tags":["lang.value"],
     "labels":{"path":"Name"}},
    {"id":"fn","number":2,"base":"code.symbol","label":"Function"}]}"#;

fn pack(json: &str) -> BlockPack {
    serde_json::from_str(json).unwrap()
}

fn registry(lang: bool) -> Registry {
    let mut packs = vec![("code".to_owned(), pack(BASE))];
    if lang {
        packs.push(("lang".to_owned(), pack(LANG)));
    }
    let (reg, d) = Registry::build(packs);
    assert!(d.is_empty(), "{d:?}");
    reg
}

fn block(id: &str, ty: &str, template: Option<&str>) -> Block {
    Block {
        id: id.into(),
        ty: ty.into(),
        template: template.map(str::to_owned),
        name: None,
        fields: Default::default(),
        links: Default::default(),
    }
}

fn acf(blocks: Vec<Block>) -> ConceptFile {
    ConceptFile {
        schema_version: ACF_SCHEMA_VERSION,
        roots: vec![],
        blocks,
    }
}

fn rejected(json: &str) -> Vec<&'static str> {
    let (_, d) = Registry::build([
        ("code".to_owned(), pack(BASE)),
        ("lang".to_owned(), pack(json)),
    ]);
    d.iter().map(|x| x.rule).collect()
}

#[test]
fn a_template_labels_and_classifies_from_the_registry() {
    let reg = registry(true);
    let b = block("s", "code.symbol", Some("lang.struct"));
    assert_eq!(
        reg.label(
            acf(vec![b.clone()])
                .document(&reg)
                .unwrap()
                .get("s")
                .unwrap()
        ),
        "Struct"
    );
    assert_eq!(
        reg.classification(b.template.as_deref()),
        Classification::Resolved(&["lang.value".to_owned()])
    );
    // Nothing of it is copied: the block serializes as its base and the template's id.
    let v = serde_json::to_value(&b).unwrap();
    assert_eq!(v["type"], "code.symbol");
    assert_eq!(v["template"], "lang.struct");
    assert!(v.get("label").is_none() && v.get("tags").is_none());
}

#[test]
fn a_missing_template_falls_back_in_presentation_and_stays_unresolved() {
    let reg = registry(false);
    let b = block("s", "code.symbol", Some("lang.struct"));
    assert_eq!(
        reg.label(
            acf(vec![b.clone()])
                .document(&reg)
                .unwrap()
                .get("s")
                .unwrap()
        ),
        "Symbol",
        "the base type's title"
    );
    assert_eq!(
        reg.classification(b.template.as_deref()),
        Classification::Unresolved,
        "never read as the base type"
    );
    assert_eq!(
        reg.classification(None),
        Classification::Untemplated,
        "no template is another answer"
    );
    let file = acf(vec![
        b.clone(),
        block("t", "code.symbol", Some("lang.struct")),
        block("u", "code.symbol", None),
    ]);
    assert!(file.validate(&reg).is_empty(), "reported, not a violation");
    assert_eq!(
        file.document(&reg).unwrap().unresolved_templates(&reg),
        BTreeMap::from([("lang.struct".to_owned(), 2)])
    );
}

#[test]
fn a_template_adds_no_members_and_its_base_must_exist() {
    let unknown_member = r#"{"namespace":"lang","templates":[
        {"id":"x","number":1,"base":"code.symbol","label":"X","labels":{"nope":"N"}}]}"#;
    assert_eq!(rejected(unknown_member), ["template.label-member"]);
    let unknown_base = r#"{"namespace":"lang","templates":[
        {"id":"x","number":1,"base":"code.gone","label":"X"}]}"#;
    assert_eq!(rejected(unknown_base), ["pack.references-resolve"]);
    let twice = r#"{"namespace":"lang","types":[{"id":"x","number":1,"title":"X"}],"templates":[
        {"id":"x","number":1,"base":"code.symbol","label":"X"}]}"#;
    assert_eq!(rejected(twice), ["template.unique-id"]);
}

#[test]
fn a_block_of_another_type_cannot_take_the_template() {
    let reg = registry(true);
    let d = acf(vec![block("a", "core.abstract", Some("lang.struct"))]).validate(&reg);
    assert!(d.iter().any(|x| x.rule == "block.template-base"), "{d:?}");
    // A tag isn't the base: only the base has its layout.
    let d = acf(vec![block("a", "code.impl", Some("lang.struct"))]).validate(&reg);
    assert!(d.iter().any(|x| x.rule == "block.template-base"), "{d:?}");
}

#[test]
fn template_numbers_are_assigned_kept_and_never_reused() {
    let p = pack(LANG);
    assert!(check_numbers("lang", &p).is_empty());
    let unnumbered =
        pack(r#"{"namespace":"lang","templates":[{"id":"x","base":"code.symbol","label":"X"}]}"#);
    assert_eq!(
        check_numbers("lang", &unnumbered)[0].rule,
        "pack.numbers-assigned"
    );
    let same = pack(
        r#"{"namespace":"lang","templates":[
        {"id":"a","number":1,"base":"code.symbol","label":"A"},
        {"id":"b","number":1,"base":"code.symbol","label":"B"}]}"#,
    );
    assert_eq!(
        check_numbers("lang", &same)[0].rule,
        "template.number-unique"
    );

    let ledger = publish("lang", &p, None).unwrap();
    assert!(check(&p, &ledger).is_empty());
    assert!(unpublished(&p, Some(&ledger)).is_empty());
    assert_eq!(unpublished(&p, None).len(), 2);

    // Renumbered: a published number keeps its template.
    let renamed = pack(
        r#"{"namespace":"lang","templates":[
        {"id":"other","number":1,"base":"code.symbol","label":"S"},
        {"id":"fn","number":2,"base":"code.symbol","label":"F"}]}"#,
    );
    assert_eq!(check(&renamed, &ledger)[0].rule, "ledger.template-kept");

    // Dropped: retired by publishing, and its number is gone for good.
    let without = pack(
        r#"{"namespace":"lang","templates":[
        {"id":"fn","number":2,"base":"code.symbol","label":"F"}]}"#,
    );
    let next = publish("lang", &without, Some(&ledger)).unwrap();
    assert_eq!(next.retired_templates[0].id, "struct");
    let reused = pack(
        r#"{"namespace":"lang","templates":[
        {"id":"new","number":1,"base":"code.symbol","label":"N"},
        {"id":"fn","number":2,"base":"code.symbol","label":"F"}]}"#,
    );
    assert_eq!(check(&reused, &next)[0].rule, "ledger.number-not-reused");
}

#[test]
fn the_binary_encoding_keeps_a_template_as_a_number_and_a_save_keeps_a_missing_one() {
    let (with, without) = (registry(true), registry(false));
    let file = acf(vec![
        block("a", "code.symbol", Some("lang.struct")),
        block("b", "code.symbol", Some("lang.struct")),
        block("c", "code.symbol", None),
    ]);
    let bytes = encode(&file, &with, &BTreeMap::new(), None).unwrap();
    let d = decode(&bytes, Some(&with)).unwrap();
    assert_eq!(d.acf.blocks, file.blocks);
    assert_eq!(d.templates.len(), 1, "one table entry, however many blocks");
    assert_eq!(d.templates[0].local_template & 0xFFFF_FFFF, 1);

    // Read without its plugin, saved, and read with it again: nothing is lost.
    let d = decode(&bytes, Some(&without)).unwrap();
    assert!(d.frozen.is_empty(), "the base type still reads the block");
    assert_eq!(d.acf.blocks[0].template.as_deref(), Some("lang.struct"));
    let saved = encode(&d.acf, &without, &BTreeMap::new(), Some(&d)).unwrap();
    let back = decode(&saved, Some(&with)).unwrap();
    assert_eq!(back.acf.blocks, file.blocks);
    assert_eq!(back.templates[0].local_template & 0xFFFF_FFFF, 1);
    // Even with no history a name survives, with no number.
    let fresh = encode(&d.acf, &without, &BTreeMap::new(), None).unwrap();
    let back = decode(&fresh, Some(&with)).unwrap();
    assert_eq!(back.acf.blocks, file.blocks);
    assert_eq!(back.templates[0].local_template, 0);
}

#[test]
fn a_template_costs_a_block_one_small_number() {
    let reg = registry(true);
    let many = |template: Option<&str>| {
        let blocks = (0..1000)
            .map(|i| block(&format!("b{i}"), "code.symbol", template))
            .collect();
        encode(&acf(blocks), &reg, &BTreeMap::new(), None)
            .unwrap()
            .len()
    };
    let (with, without) = (many(Some("lang.struct")), many(None));
    // The one table entry and name, and no more per block than a tag link would cost alone.
    assert!(with - without < 200, "{with} vs {without}");
}

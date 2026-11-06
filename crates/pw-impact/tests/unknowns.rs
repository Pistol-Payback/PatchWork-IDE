//! Contract `impact.unknowns-surfaced`: an impact report lists every edge class or region it
//! could not resolve — never an empty `unknowns` when unresolved dynamic calls exist.

use std::collections::BTreeMap;

use pw_core::acf::ConceptFile;
use pw_impact::{items_for_symbol, report, Input, MAX_DEPTH, MAX_ITEMS};
use pw_isolate::code::{membership, SourceFile};

#[test]
fn a_report_on_a_method_lists_dynamic_dispatch_other_languages_and_no_runtime_evidence() {
    let dir = std::env::temp_dir().join(format!("pw-impact-unknowns-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let w = |rel: &str, body: &str| {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    };
    w("stub.unit", "package s\n");
    w(
        "src/lib.stub",
        "struct Store\nmethod Store::save\nfn go ?method:s.save\n",
    );
    w("web/app.js", "export {};\n");
    let rels: Vec<String> = ["stub.unit", "src/lib.stub", "web/app.js"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let files: Vec<SourceFile> = rels
        .iter()
        .map(|r| SourceFile {
            rel: r.clone(),
            abs: dir.join(r),
        })
        .collect();
    let acf: ConceptFile = serde_json::from_value(serde_json::json!({ "schemaVersion": 1, "roots": ["sys.s"], "blocks": [
        { "id": "sys.s", "type": "fx.system", "name": "S", "fields": { "kind": "crate", "paths": ["**"] } }
    ] }))
    .unwrap();
    let root = dir.canonicalize().unwrap();
    pw_index::pack::in_process(pw_pack_stub::handle);
    let facts = pw_index::pack_facts(&root, &rels).unwrap();
    // PatchWork's fixture plugins: test data, never the default plugins.
    let reg = pw_plugins::load(&[
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins")
    ])
    .registry;
    let m = membership(
        &acf.document(&reg).unwrap(),
        &reg,
        &files,
        false,
        Some(&facts),
        &BTreeMap::new(),
    );
    let input = Input {
        acf: &acf.document(&reg).unwrap(),
        membership: &m,
        facts: &facts,
        contracts_dir: None,
    };
    let start = items_for_symbol(&facts, "s::Store::save");
    let r = report(&input, "s::Store::save", &start, MAX_DEPTH, MAX_ITEMS);
    // `go` calls `save` through a method call the pack left unresolved: not in reach...
    assert!(r.potential.iter().all(|p| p.block != "s::go"));
    // ...and therefore surfaced as an unknown, with the other unknowns that apply.
    let kinds: Vec<&str> = r.unknowns.iter().map(|u| u.kind.as_str()).collect();
    assert!(
        r.unknowns
            .iter()
            .any(|u| u.kind == "dynamicDispatch" && u.at.as_deref() == Some("s::Store::save")),
        "{kinds:?}"
    );
    assert!(kinds.contains(&"unindexedLanguage"), "{kinds:?}");
    assert!(kinds.contains(&"unobservedPath"), "{kinds:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

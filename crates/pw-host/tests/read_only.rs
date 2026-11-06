//! A file with a locked type through the registered functions (ADR 0034): it reads, a proposal on
//! it is refused with the cause, and it exports to JSON and imports again. One test in this binary,
//! so its preferences folder and caller are its own.

use pw_core::acf::ConceptFile;
use pw_core::encoding::{encode, import_json};
use pw_core::registry::Registry;
use pw_host::{Context, Host};
use serde_json::json;

fn pack(ty: &str) -> Registry {
    let text = format!(
        r#"{{"namespace":"p","types":[{{"id":"t","number":1,"title":"T","fields":[
            {{"name":"a","number":1,"type":"{ty}"}}]}}]}}"#
    );
    let (reg, d) = Registry::build([("p".to_owned(), serde_json::from_str(&text).unwrap())]);
    assert!(d.is_empty(), "{d:?}");
    reg
}

#[test]
fn a_read_only_file_reads_refuses_proposals_and_exports_for_import() {
    let dir = std::env::temp_dir().join(format!("pw-read-only-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("PW_DATA_DIR", dir.join("data"));
    let ws_dir = dir.join("shop");
    let created = pw_store::workspace::create(&ws_dir, Some("Shop")).unwrap();
    let ws = &created.workspace;

    let cf: ConceptFile = serde_json::from_value(json!({ "schemaVersion": 1, "blocks": [
        { "id": "x", "type": "p.t", "fields": { "a": 1 } },
        { "id": "y", "type": "core.abstract", "name": "Y" } ] }))
    .unwrap();
    let acf = "architecture/workspace.acf";
    let path = ws_dir.join(acf);
    let bytes = encode(&cf, &pack("int"), &Default::default(), None).unwrap();
    std::fs::write(&path, &bytes).unwrap();

    let host = Host::with_plugins(&[]);
    let loaded = host.load_plugins(&[]);
    let ctx = Context {
        workspace: ws,
        plugins: &loaded,
        plugin_dirs: &[],
        cwd: &ws_dir,
        invocation: pw_host::Invocation::top(),
    };
    let call =
        |name: &str, args: serde_json::Value| host.call(name, args.as_object().unwrap(), &ctx);

    // It reads, with its true type.
    let x = call("acf:get", json!({ "file": acf, "key": "x" })).unwrap();
    assert_eq!(x["block"]["type"], "p.t");
    assert_eq!(x["block"]["fields"]["a"], 1);

    // A person's edit is held as a proposal, which can't be checked or applied.
    pw_host::influence::set_caller("user:pat");
    let y = json!({ "id": "y", "type": "core.abstract", "name": "Z" });
    let held = call("acf:set", json!({ "file": acf, "blocks": y.to_string() })).unwrap();
    let id = held["proposal"]["id"].as_str().unwrap().to_owned();
    let refused = call("influence:check", json!({ "id": id })).unwrap_err();
    assert!(refused.contains("session.read-only"), "{refused}");
    assert!(refused.contains("p.t"), "{refused}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "nothing was written");

    // Exported, it keeps the true type name and its value.
    let (to, text) = pw_host::acf::encode_as(&ctx, &path, Some("json")).unwrap();
    assert_eq!(to, "json");
    // Under its own plugin it comes back whole.
    let own = import_json(&text, &pack("int"), &Default::default()).unwrap();
    let back = pw_core::encoding::read_acf(&own).unwrap();
    assert_eq!(back.blocks, cf.blocks);
    // Under the changed plugin it imports too, and validation names the value to fix.
    let changed = pack("string");
    let imported = import_json(&text, &changed, &Default::default()).unwrap();
    let doc = pw_core::encoding::read_document(&imported, &changed).unwrap();
    assert!(!doc.read_only());
    let rules: Vec<_> = doc.validate(&changed).into_iter().map(|d| d.rule).collect();
    assert_eq!(rules, ["block.field-type"]);
    let _ = std::fs::remove_dir_all(&dir);
}

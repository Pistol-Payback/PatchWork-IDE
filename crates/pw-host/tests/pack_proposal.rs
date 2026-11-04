//! A block type pack proposal (ADR 0022): Apply checks the pack as it would be against the loaded
//! plugin it replaces, and a proposal that depends on it waits. One test in this binary, so its
//! preferences folder and caller are its own.

use pw_host::{Context, Host};
use serde_json::{json, Value};

fn call(host: &Host, ctx: &Context, name: &str, args: Value) -> Result<Value, String> {
    host.call(name, args.as_object().unwrap(), ctx)
}

#[test]
fn a_pack_proposal_is_checked_against_its_plugin() {
    let dir = std::env::temp_dir().join(format!("pw-pack-proposal-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("PW_DATA_DIR", dir.join("data"));
    let ws_dir = dir.join("shop");
    let created = pw_store::workspace::create(&ws_dir, Some("Shop")).unwrap();
    let plugins = ws_dir.join("plugins");
    let plugin = plugins.join("fixture-testing");
    let fixtures =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins");
    // The testing fixture's types link to the graph fixture's.
    for name in ["fixture-testing", "fixture-graph"] {
        std::fs::create_dir_all(plugins.join(name)).unwrap();
        for f in std::fs::read_dir(fixtures.join(name)).unwrap().flatten() {
            std::fs::copy(f.path(), plugins.join(name).join(f.file_name())).unwrap();
        }
    }
    let host = Host::with_plugins(&[]);
    let loaded = host.load_plugins(std::slice::from_ref(&plugins));
    assert!(
        loaded.plugins.iter().any(|p| !p.packs.is_empty()),
        "{:?}",
        loaded.diagnostics
    );
    let ctx = Context {
        workspace: &created.workspace,
        plugins: &loaded,
        plugin_dirs: std::slice::from_ref(&plugins),
        cwd: &ws_dir,
        invocation: pw_host::Invocation::top(),
    };
    pw_host::influence::set_caller("user:pat");
    let file = "plugins/fixture-testing/blocks.json";
    let text = std::fs::read_to_string(plugin.join("blocks.json")).unwrap();
    let end = text.len();
    let propose = |t: &str| {
        let r = call(
            &host,
            &ctx,
            "influence:propose",
            json!({ "file": file, "kind": "pack", "start": 0, "end": end, "text": t }),
        )
        .unwrap();
        (
            r["id"].as_str().unwrap().to_owned(),
            r["revision"].as_str().unwrap().to_owned(),
        )
    };
    // Not a pack: refused, nothing written.
    let (id, rev) = propose("not json");
    let e = call(
        &host,
        &ctx,
        "influence:apply",
        json!({ "id": id, "revision": rev }),
    )
    .unwrap_err();
    assert!(e.contains("the pack"), "{e}");
    assert_eq!(
        std::fs::read_to_string(plugin.join("blocks.json")).unwrap(),
        text
    );
    call(&host, &ctx, "influence:reject", json!({ "id": id })).unwrap();

    // A new type with a number of its own applies.
    let mut pack: Value = serde_json::from_str(&text).unwrap();
    let n = pack["types"].as_array().unwrap().len() + 100;
    pack["types"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": "added", "number": n, "title": "Added" }));
    let (id, rev) = propose(&pack.to_string());
    let done = call(
        &host,
        &ctx,
        "influence:apply",
        json!({ "id": id, "revision": rev }),
    )
    .unwrap();
    assert!(done["event"].is_string(), "{done}");
    assert!(std::fs::read_to_string(plugin.join("blocks.json"))
        .unwrap()
        .contains("added"));
    let _ = std::fs::remove_dir_all(&dir);
}

//! Notes and tags through the registered functions (N1, T1, ADR 0022 D12): with influence editing
//! on, a person's note and tag land at once with their stamps, while structure is still held as
//! a proposal. One test in this binary, so its preferences folder and caller are its own.

use pw_host::{Context, Host};
use serde_json::{json, Value};

fn call(host: &Host, ctx: &Context, name: &str, args: Value) -> Result<Value, String> {
    host.call(name, args.as_object().unwrap(), ctx)
}

#[test]
fn notes_and_tags_land_at_once_and_structure_is_held() {
    let dir = std::env::temp_dir().join(format!("pw-notes-host-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("PW_DATA_DIR", dir.join("data"));
    let ws_dir = dir.join("shop");
    let created = pw_store::workspace::create(&ws_dir, Some("Shop")).unwrap();
    let host = Host::with_plugins(&[]);
    let loaded = host.load_plugins(&[]);
    let ctx = Context {
        workspace: &created.workspace,
        plugins: &loaded,
        plugin_dirs: &[],
        cwd: &ws_dir,
        invocation: pw_host::Invocation::top(),
    };
    let acf = "architecture/workspace.acf";
    let read = |key: &str| {
        pw_store::mount::View::open(&ws_dir.join(acf), &ctx.plugins.registry)
            .unwrap()
            .get(key)
            .map(|b| b.to_block())
    };

    // An agent lays out a group and a tag (structure lands directly for it).
    pw_host::influence::set_caller("claude-opus-5-5");
    let blocks = json!([
        { "id": "grp.pay", "type": "core.group", "name": "Payments" },
        { "id": "tag.legacy", "type": "core.tag", "name": "legacy" }
    ]);
    call(
        &host,
        &ctx,
        "acf:set",
        json!({ "file": acf, "blocks": blocks.to_string(), "roots": ["grp.pay", "tag.legacy"] }),
    )
    .unwrap();

    // A person's note lands at once, with its owning link, stamped by the host.
    pw_host::influence::set_caller("user:pat");
    let r = call(
        &host,
        &ctx,
        "acf:note",
        json!({ "file": acf, "block": "grp.pay", "kind": "intent", "text": "Keep this small." }),
    )
    .unwrap();
    assert_eq!(r["direct"].as_array().map(Vec::len), Some(2), "{r}");
    assert!(r.get("proposal").is_none(), "{r}");
    let n = read("grp.pay.intent").expect("written");
    assert_eq!(n.fields["author"], "user:pat");
    assert_eq!(n.fields["status"], "current");
    let created_at = n.fields["created"].as_str().unwrap().to_owned();
    assert!(created_at.ends_with('Z'), "{created_at}");
    assert_eq!(read("grp.pay").unwrap().links["notes"], ["grp.pay.intent"]);
    // A client-supplied time is never taken, and an update keeps `created`.
    pw_host::influence::set_caller("claude-opus-5-5");
    let forged = json!({ "id": "grp.pay.intent", "type": "core.note", "template": "core.intent", "fields": {
        "text": "Keep this very small.", "created": "1999-01-01T00:00:00.000Z" } });
    call(
        &host,
        &ctx,
        "acf:set",
        json!({ "file": acf, "blocks": forged.to_string() }),
    )
    .unwrap();
    let n = read("grp.pay.intent").unwrap();
    assert_eq!(n.fields["created"], created_at.as_str());
    assert_eq!(n.fields["author"], "claude-opus-5-5");
    // The bound.
    let long = "x".repeat(4097);
    assert!(call(
        &host,
        &ctx,
        "acf:note",
        json!({ "file": acf, "block": "grp.pay", "kind": "summary", "text": long }),
    )
    .is_err());
    assert!(call(
        &host,
        &ctx,
        "acf:note",
        json!({ "file": acf, "block": "grp.pay", "kind": "group", "text": "x" }),
    )
    .is_err());

    // A person's tag lands at once, and queries find it.
    pw_host::influence::set_caller("user:pat");
    let r = call(
        &host,
        &ctx,
        "acf:tag",
        json!({ "file": acf, "block": "grp.pay", "tag": "tag.legacy" }),
    )
    .unwrap();
    assert!(r.get("proposal").is_none(), "{r}");
    let hits = call(
        &host,
        &ctx,
        "acf:find",
        json!({ "file": acf, "tag": "legacy" }),
    )
    .unwrap();
    assert_eq!(hits["hits"].as_array().unwrap().len(), 1, "{hits}");
    assert_eq!(hits["hits"][0]["key"], "grp.pay");
    call(
        &host,
        &ctx,
        "acf:tag",
        json!({ "file": acf, "block": "grp.pay", "tag": "tag.legacy", "remove": true }),
    )
    .unwrap();
    let hits = call(
        &host,
        &ctx,
        "acf:find",
        json!({ "file": acf, "tag": "tag.legacy" }),
    )
    .unwrap();
    assert!(hits["hits"].as_array().unwrap().is_empty());
    assert!(
        call(
            &host,
            &ctx,
            "acf:tag",
            json!({ "file": acf, "block": "grp.pay", "tag": "grp.pay" }),
        )
        .is_err(),
        "only a tag block is a tag"
    );

    // Renaming the group is structure: held, with the note and tag above untouched by it.
    let renamed = json!({ "id": "grp.pay", "type": "core.group", "name": "Billing",
        "links": { "notes": ["grp.pay.intent"] } });
    let r = call(
        &host,
        &ctx,
        "acf:set",
        json!({ "file": acf, "blocks": renamed.to_string() }),
    )
    .unwrap();
    assert!(r["proposal"]["id"].is_string(), "{r}");
    assert_eq!(read("grp.pay").unwrap().name.as_deref(), Some("Payments"));
    // A tag with a role isn't context: it changes checks, so a person's use of it is held, and
    // only the agent's own write lands.
    pw_host::influence::set_caller("claude-opus-5-5");
    let role = json!({ "id": "tag.wip", "type": "core.tag", "name": "someday",
        "fields": { "lifecycle": "planned" } });
    call(
        &host,
        &ctx,
        "acf:set",
        json!({ "file": acf, "blocks": role.to_string(), "roots": ["tag.wip"] }),
    )
    .unwrap();
    pw_host::influence::set_caller("user:pat");
    let r = call(
        &host,
        &ctx,
        "acf:tag",
        json!({ "file": acf, "block": "grp.pay", "tag": "tag.wip" }),
    )
    .unwrap();
    assert!(r["proposal"]["id"].is_string(), "held: {r}");
    assert!(!read("grp.pay").unwrap().links.contains_key("tags"));
    let tags = call(&host, &ctx, "acf:tags", json!({ "file": acf })).unwrap();
    let wip = tags["tags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["key"] == "tag.wip")
        .unwrap();
    assert_eq!(wip["lifecycle"], "planned");
    assert_eq!(wip["blocks"], 0);

    // Several notes of a kind, by slug; an update of any field lands, and closing leaves a
    // receipt that says why.
    pw_host::influence::set_caller("claude-opus-5-5");
    for slug in ["one", "two"] {
        call(
            &host,
            &ctx,
            "acf:note",
            json!({ "file": acf, "block": "tag.legacy", "kind": "reason", "slug": slug, "text": "t" }),
        )
        .unwrap();
    }
    assert!(read("tag.legacy.reason.one").is_some() && read("tag.legacy.reason.two").is_some());
    call(
        &host,
        &ctx,
        "acf:note",
        json!({ "file": acf, "block": "tag.legacy", "kind": "reason", "slug": "one", "fields": "{\"basis\":\"b1\"}" }),
    )
    .unwrap();
    assert_eq!(read("tag.legacy.reason.one").unwrap().fields["basis"], "b1");
    let e = call(
        &host,
        &ctx,
        "acf:note",
        json!({ "file": acf, "block": "tag.legacy", "kind": "reason", "slug": "one", "remove": true }),
    )
    .unwrap_err();
    assert!(e.contains("resolution"), "{e}");
    call(
        &host,
        &ctx,
        "acf:note",
        json!({ "file": acf, "block": "tag.legacy", "kind": "reason", "slug": "one", "remove": true,
                "resolution": "fixed", "evidence": ["commit abc"] }),
    )
    .unwrap();
    assert!(read("tag.legacy.reason.one").is_none());
    assert_eq!(
        read("tag.legacy").unwrap().links["notes"].len(),
        1,
        "its owning link went too"
    );
    let receipts =
        std::fs::read_to_string(ws_dir.join("architecture/workspace.receipts.jsonl")).unwrap();
    let last: Value = serde_json::from_str(receipts.lines().last().unwrap()).unwrap();
    assert_eq!(last["resolution"], "fixed");
    assert_eq!(last["evidence"][0], "commit abc");
    assert_eq!(last["actor"]["name"], "claude-opus-5-5");
    let _ = std::fs::remove_dir_all(&dir);
}

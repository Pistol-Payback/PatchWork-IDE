//! Influence edits end to end through the registered functions (ADR 0022): a person's ACF edit
//! held as a proposal, the AI's comment, a refused agent Apply, the person's Apply, and code
//! admission. One test in this binary, so its preferences folder and caller are its own.

use pw_host::{Context, Host};
use serde_json::{json, Value};

fn call(host: &Host, ctx: &Context, name: &str, args: Value) -> Result<Value, String> {
    host.call(name, args.as_object().unwrap(), ctx)
}

#[test]
fn a_persons_edit_is_held_decided_on_and_applied() {
    let dir = std::env::temp_dir().join(format!("pw-influence-host-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // This test's own preferences (influence editing on by default), never the user's.
    std::env::set_var("PW_DATA_DIR", dir.join("data"));
    let ws_dir = dir.join("shop");
    let created = pw_store::workspace::create(&ws_dir, Some("Shop")).unwrap();
    std::fs::create_dir_all(ws_dir.join("src")).unwrap();
    std::fs::write(
        ws_dir.join("src/lib.rs"),
        "pub fn pay() {\n    charge();\n}\n",
    )
    .unwrap();
    let host = Host::with_plugins(&[]);
    let loaded = host.load_plugins(&[]);
    let ctx = Context {
        workspace: &created.workspace,
        plugins: &loaded,
        plugin_dirs: &[],
        cwd: &ws_dir,
    };
    let acf = "architecture/workspace.acf";
    let before = std::fs::read(ws_dir.join(acf)).unwrap();

    // A person's edit through acf:set is held: the file is untouched.
    pw_host::influence::set_caller("user:pat");
    let group = json!({ "id": "grp.pay", "type": "core.group", "name": "Payments" });
    let r = call(
        &host,
        &ctx,
        "acf:set",
        json!({ "file": acf, "blocks": group.to_string(), "roots": ["grp.pay"] }),
    )
    .unwrap();
    let id = r["proposal"]["id"].as_str().unwrap().to_owned();
    let revision = r["proposal"]["revision"].as_str().unwrap().to_owned();
    assert_eq!(
        std::fs::read(ws_dir.join(acf)).unwrap(),
        before,
        "a proposal never writes"
    );
    let list = call(&host, &ctx, "influence:list", json!({ "since": [] })).unwrap();
    assert_eq!(list["proposals"][0]["lifecycle"], "pending");
    assert_eq!(list["proposals"][0]["author"], "user:pat");

    // The AI answers it; it cannot apply it.
    pw_host::influence::set_caller("claude-opus-5-5");
    call(
        &host,
        &ctx,
        "influence:comment",
        json!({ "id": id, "text": "a Group for the payment Systems: fine" }),
    )
    .unwrap();
    let e = call(
        &host,
        &ctx,
        "influence:apply",
        json!({ "id": id, "revision": revision }),
    )
    .unwrap_err();
    assert!(e.contains("person's approval"), "{e}");
    // Its own direct write over the pending blocks is refused until it names the proposal.
    let e = call(
        &host,
        &ctx,
        "acf:set",
        json!({ "file": acf, "blocks": group.to_string() }),
    )
    .unwrap_err();
    assert!(e.contains("influence.unconsidered"), "{e}");

    // The person applies it: written, recorded.
    pw_host::influence::set_caller("user:pat");
    let check = call(&host, &ctx, "influence:check", json!({ "id": id })).unwrap();
    assert_eq!(check["valid"], true, "{check}");
    let applied = call(
        &host,
        &ctx,
        "influence:apply",
        json!({ "id": id, "revision": revision }),
    )
    .unwrap();
    assert!(applied["event"].is_string(), "{applied}");
    let now = std::fs::read_to_string(ws_dir.join(acf)).unwrap();
    assert!(now.contains("grp.pay"), "{now}");
    let got = call(&host, &ctx, "influence:get", json!({ "id": id })).unwrap();
    assert_eq!(got["state"]["lifecycle"], "applied");
    assert_eq!(got["state"]["discussion"], "answered");
    // The event cursor: nothing after the latest heads, and a gap for an unknown one.
    let heads = list["heads"].clone();
    let after = call(&host, &ctx, "influence:list", json!({ "since": heads })).unwrap();
    assert!(
        !after["events"].as_array().unwrap().is_empty(),
        "the comment and the apply came after"
    );
    let unknown = call(
        &host,
        &ctx,
        "influence:list",
        json!({ "since": ["inf.missing.e0"] }),
    )
    .unwrap();
    assert_eq!(unknown["gap"], true);

    // Code: a proposal on lines 2-2; a write over it needs a consideration.
    let p = call(
        &host,
        &ctx,
        "influence:propose",
        json!({ "file": "src/lib.rs", "lines": "2-2", "text": "    charge_twice();\n" }),
    )
    .unwrap();
    let (cid, crev) = (
        p["id"].as_str().unwrap().to_owned(),
        p["revision"].as_str().unwrap().to_owned(),
    );
    let file = ws_dir.join("src/lib.rs");
    let text = std::fs::read_to_string(&file).unwrap();
    let base = pw_store::files::fingerprint(text.as_bytes());
    let edited = text.replace("charge();", "refund();");
    let e = pw_store::files::write_file(&created.workspace, &file, &edited, base, &[]).unwrap_err();
    assert!(e.contains(&cid), "{e}");
    let c = pw_store::influence::Consideration {
        proposal: cid.clone(),
        revision: crev.clone(),
        decision: "declined".into(),
    };
    // Decided: the AI declines it with a reason, then writes with the consideration.
    pw_host::influence::set_caller("claude-opus-5-5");
    call(
        &host,
        &ctx,
        "influence:decide",
        json!({ "id": cid, "decision": "decline", "text": "charging twice is a bug" }),
    )
    .unwrap();
    pw_store::files::write_file(&created.workspace, &file, &edited, base, &[c]).unwrap();
    let got = call(&host, &ctx, "influence:get", json!({ "id": cid })).unwrap();
    assert_eq!(
        got["state"]["discussion"], "declined",
        "kept, never dropped"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

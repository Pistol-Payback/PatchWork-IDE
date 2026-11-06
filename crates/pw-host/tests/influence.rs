//! Influence edits end to end through the registered functions (ADR 0022): a person's ACF edit
//! held as a proposal (roots included), the AI's comment, a refused agent Apply, the person's
//! confirmed Apply in one transaction, the cursor, code admission, and recovery of an
//! interrupted ACF Apply. One test in this binary, so its preferences folder and caller are its
//! own.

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
    let ws = &created.workspace;
    std::fs::create_dir_all(ws_dir.join("src")).unwrap();
    std::fs::write(
        ws_dir.join("src/lib.rs"),
        "pub fn pay() {\n    charge();\n}\n",
    )
    .unwrap();
    let host = Host::with_plugins(&[]);
    let loaded = host.load_plugins(&[]);
    let ctx = Context {
        workspace: ws,
        plugins: &loaded,
        plugin_dirs: &[],
        cwd: &ws_dir,
        invocation: pw_host::Invocation::top(),
    };
    let acf = "architecture/workspace.acf";
    let before = std::fs::read(ws_dir.join(acf)).unwrap();

    // A person's edit through acf:set is held, its new root with it: the file is untouched.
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
    let got = call(&host, &ctx, "influence:get", json!({ "id": id })).unwrap();
    assert_eq!(
        got["proposal"]["revisions"][0]["change"]["roots"],
        json!(["grp.pay"]),
        "roots are part of the proposal"
    );
    let list = call(&host, &ctx, "influence:list", json!({ "since": [] })).unwrap();
    assert_eq!(list["proposals"][0]["lifecycle"], "pending");
    assert_eq!(list["proposals"][0]["author"], "user:pat");
    let cursor = list["changes"]["next"].clone();

    // A stale person edit is refused whole, before anything is split or held.
    let e = call(
        &host,
        &ctx,
        "acf:set",
        json!({ "file": acf, "base": "0000000000000000", "blocks": group.to_string() }),
    )
    .unwrap_err();
    assert!(e.contains("conflict"), "{e}");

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
    // Setting a token of its own changes nothing: only a grant a person issued counts.
    std::env::set_var("PW_DELEGATION_TOKEN", "made-up");
    let e = call(
        &host,
        &ctx,
        "influence:apply",
        json!({ "id": id, "revision": revision }),
    )
    .unwrap_err();
    assert!(e.contains("person's approval"), "{e}");
    std::env::remove_var("PW_DELEGATION_TOKEN");
    assert!(
        call(
            &host,
            &ctx,
            "influence:delegate",
            json!({ "agent": "claude-opus-5-5" })
        )
        .is_err(),
        "an agent can't grant itself"
    );
    // Its own direct write over the pending blocks is refused until it names the proposal.
    let e = call(
        &host,
        &ctx,
        "acf:set",
        json!({ "file": acf, "blocks": group.to_string() }),
    )
    .unwrap_err();
    assert!(e.contains("influence.unconsidered"), "{e}");

    // The person applies it, confirming the mapping report when it asks: written in one
    // transaction (block and root together), recorded once.
    pw_host::influence::set_caller("user:pat");
    let check = call(&host, &ctx, "influence:check", json!({ "id": id })).unwrap();
    assert_eq!(check["valid"], true, "{check}");
    let mut args = json!({ "id": id, "revision": revision });
    if check["mapping"]["needsConfirm"] == json!(true) {
        let e = call(&host, &ctx, "influence:apply", args.clone()).unwrap_err();
        assert!(e.contains("confirm"), "{e}");
        args["confirm"] = check["mapping"]["digest"].clone();
    }
    let applied = call(&host, &ctx, "influence:apply", args.clone()).unwrap();
    assert!(applied["event"].is_string(), "{applied}");
    let view = pw_store::mount::View::open(&ws_dir.join(acf), &ctx.plugins.registry).unwrap();
    assert!(view.get("grp.pay").is_some());
    assert!(
        view.acf.roots().contains(&"grp.pay"),
        "the root was applied"
    );
    let again = call(&host, &ctx, "influence:apply", args).unwrap();
    assert_eq!(
        again["already"], true,
        "a retry returns the recorded outcome"
    );
    let got = call(&host, &ctx, "influence:get", json!({ "id": id })).unwrap();
    assert_eq!(got["state"]["lifecycle"], "applied");
    assert_eq!(got["state"]["discussion"], "answered");
    // The cursor: the comment and the apply came after it; an unknown one is a gap.
    let after = call(&host, &ctx, "influence:list", json!({ "since": cursor })).unwrap();
    assert_eq!(
        after["changes"]["items"].as_array().unwrap().len(),
        2,
        "{after}"
    );
    let unknown = call(
        &host,
        &ctx,
        "influence:list",
        json!({ "since": ["inf.missing.e0"] }),
    )
    .unwrap();
    assert_eq!(unknown["changes"]["gap"], true);

    // Code: a proposal on lines 2-2; a write over it needs a recorded decision named.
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
    let e = pw_store::files::write_file(ws, &file, &edited, base, &[], "test").unwrap_err();
    assert!(e.contains(&cid), "{e}");
    let c = pw_store::influence::Consideration::parse(&format!("{cid}@{crev}:decline")).unwrap();
    // Named but not yet decided: still refused.
    assert!(pw_store::files::write_file(
        ws,
        &file,
        &edited,
        base,
        std::slice::from_ref(&c),
        "test"
    )
    .is_err());
    // Decided: the AI declines it with a reason on the revision it read, then writes.
    pw_host::influence::set_caller("claude-opus-5-5");
    let e = call(
        &host,
        &ctx,
        "influence:decide",
        json!({ "id": cid, "decision": "decline" }),
    )
    .unwrap_err();
    assert!(e.contains("revision"), "a decision names its revision: {e}");
    call(
        &host,
        &ctx,
        "influence:decide",
        json!({ "id": cid, "revision": crev, "decision": "decline", "text": "charging twice is a bug" }),
    )
    .unwrap();
    pw_store::files::write_file(ws, &file, &edited, base, &[c], "test").unwrap();
    let got = call(&host, &ctx, "influence:get", json!({ "id": cid })).unwrap();
    assert_eq!(
        got["state"]["discussion"], "declined",
        "kept, never dropped"
    );

    // A person's grant lets that agent, and only that agent, Apply; revoking ends it.
    pw_host::influence::set_caller("user:pat");
    let g = call(
        &host,
        &ctx,
        "influence:delegate",
        json!({ "agent": "claude-opus-5-5" }),
    )
    .unwrap();
    std::env::set_var("PW_DELEGATION_TOKEN", g["secret"].as_str().unwrap());
    pw_host::influence::set_caller("other-agent");
    assert_ne!(
        pw_host::influence::established(),
        "delegated",
        "another agent"
    );
    pw_host::influence::set_caller("claude-opus-5-5");
    assert_eq!(pw_host::influence::established(), "delegated");
    assert_eq!(
        pw_host::influence::author().granted_by.as_deref(),
        Some("user:pat")
    );
    std::env::remove_var("PW_DELEGATION_TOKEN");
    pw_host::influence::set_caller("user:pat");
    call(&host, &ctx, "influence:revoke", json!({ "id": g["id"] })).unwrap();
    std::env::set_var("PW_DELEGATION_TOKEN", g["secret"].as_str().unwrap());
    pw_host::influence::set_caller("claude-opus-5-5");
    assert_ne!(pw_host::influence::established(), "delegated", "revoked");
    std::env::remove_var("PW_DELEGATION_TOKEN");

    // An ACF Apply interrupted after its document was written is committed on recovery.
    pw_host::influence::set_caller("user:pat");
    let other = json!({ "id": "grp.ship", "type": "core.group", "name": "Shipping" });
    let r = call(
        &host,
        &ctx,
        "acf:set",
        json!({ "file": acf, "blocks": other.to_string() }),
    )
    .unwrap();
    let (aid, arev) = (
        r["proposal"]["id"].as_str().unwrap().to_owned(),
        r["proposal"]["revision"].as_str().unwrap().to_owned(),
    );
    use pw_store::influence as inf;
    let target = ws_dir.join(acf);
    let bytes = std::fs::read(&target).unwrap();
    let current = pw_core::encoding::read_acf(&bytes).unwrap();
    let all = inf::proposals(ws).unwrap();
    let change =
        inf::AcfChange::from_value(&all.iter().find(|p| p.id == aid).unwrap().current().change)
            .unwrap();
    let candidate = change.applied_to(&current);
    let inf::Reserved::Fresh(res) = inf::reserve(ws, &aid, &arev).unwrap() else {
        panic!("a fresh reservation")
    };
    inf::prepare(
        &res,
        &aid,
        &arev,
        &target,
        &inf::digest(&bytes),
        inf::Expected::Acf(inf::content_digest(&candidate).unwrap()),
        &inf::Author::new("user:pat", "desktop"),
    )
    .unwrap();
    // (The process dies here, after the document was written and before the event.)
    let written = pw_core::encoding::encode(
        &candidate,
        &loaded.registry,
        &loaded.pack_identities(),
        None,
    )
    .unwrap();
    std::fs::write(&target, written).unwrap();
    drop(res);
    let rec = call(&host, &ctx, "influence:recover", json!({})).unwrap();
    assert_eq!(rec["recovered"][0]["outcome"], "committed", "{rec}");
    let got = call(&host, &ctx, "influence:get", json!({ "id": aid })).unwrap();
    assert_eq!(got["state"]["lifecycle"], "applied");

    // A missing edits ACF: a person's edit is refused, never written directly.
    std::fs::remove_file(ws.edits.as_ref().unwrap()).unwrap();
    let e = call(
        &host,
        &ctx,
        "acf:set",
        json!({ "file": acf, "blocks": json!({ "id": "grp.x", "type": "core.group" }).to_string() }),
    )
    .unwrap_err();
    assert!(e.contains("influence.unavailable"), "{e}");
    call(&host, &ctx, "influence:init", json!({})).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

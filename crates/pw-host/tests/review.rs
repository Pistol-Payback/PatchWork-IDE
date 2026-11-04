//! A person's Ready click to an agent's answer, through the registered functions (ADR 0023
//! decision 9). One test in this binary, so its preferences folder and caller are its own.

use pw_host::{Context, Host};
use serde_json::{json, Value};

fn call(host: &Host, ctx: &Context, name: &str, args: Value) -> Result<Value, String> {
    host.call(name, args.as_object().unwrap(), ctx)
}

#[test]
fn a_request_reaches_a_waiting_agent_and_is_answered() {
    let dir = std::env::temp_dir().join(format!("pw-review-host-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("PW_DATA_DIR", dir.join("data"));
    let ws_dir = dir.join("shop");
    let created = pw_store::workspace::create(&ws_dir, Some("Shop")).unwrap();
    let ws = &created.workspace;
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

    // Nothing waiting: a bounded wait says so, with a cursor to go on from.
    let idle = call(&host, &ctx, "influence:wait", json!({ "seconds": 0 })).unwrap();
    assert_eq!(idle["timedOut"], json!(true));
    assert_eq!(idle["events"], json!([]));

    pw_host::influence::set_caller("user:pat");
    let group = json!({ "id": "grp.pay", "type": "core.group", "name": "Payments" });
    let held = call(
        &host,
        &ctx,
        "acf:set",
        json!({ "file": acf, "blocks": group.to_string() }),
    )
    .unwrap();
    let id = held["proposal"]["id"].as_str().unwrap().to_owned();
    let rev = held["proposal"]["revision"].as_str().unwrap().to_owned();
    let sent = call(
        &host,
        &ctx,
        "influence:request",
        json!({ "note": "check the group" }),
    )
    .unwrap();
    let request = sent["request"].as_str().unwrap().to_owned();
    assert_eq!(sent["covers"], json!([format!("{id}@{rev}")]));

    // A session that started later finds it, with no cursor.
    pw_host::influence::set_caller("claude");
    let got = call(&host, &ctx, "influence:wait", json!({ "seconds": 0 })).unwrap();
    assert_eq!(got["timedOut"], json!(false));
    assert_eq!(got["events"].as_array().unwrap().len(), 1, "{got}");
    let e = &got["events"][0];
    assert_eq!(e["kind"], json!("review.requested"));
    assert_eq!(e["review"]["id"], json!(request));
    assert_eq!(e["review"]["text"], json!("check the group"));
    assert_eq!(e["review"]["author"], json!("user:pat"));

    // Its cursor doesn't deliver it twice, and other kinds can be asked for.
    let next = got["next"].clone();
    let again = call(
        &host,
        &ctx,
        "influence:wait",
        json!({ "since": next, "seconds": 0 }),
    )
    .unwrap();
    assert_eq!(again["timedOut"], json!(true));
    let saved = call(
        &host,
        &ctx,
        "influence:wait",
        json!({ "kinds": ["proposal.saved"], "seconds": 0 }),
    )
    .unwrap();
    assert_eq!(saved["events"][0]["proposal"], json!(id));

    call(&host, &ctx, "influence:take", json!({ "request": request })).unwrap();
    let late = call(&host, &ctx, "influence:wait", json!({ "seconds": 0 })).unwrap();
    assert_eq!(
        late["events"],
        json!([]),
        "a taken request stays quiet for a late window"
    );
    let all = call(
        &host,
        &ctx,
        "influence:wait",
        json!({ "seconds": 0, "taken": true }),
    )
    .unwrap();
    assert_eq!(all["events"].as_array().unwrap().len(), 1);

    call(
        &host,
        &ctx,
        "influence:answer",
        json!({ "request": request, "text": "looks right" }),
    )
    .unwrap();
    let list = call(&host, &ctx, "influence:list", json!({})).unwrap();
    assert_eq!(list["reviews"][0]["state"], json!("answered"));
    assert_eq!(list["reviews"][0]["takenBy"], json!("claude"));

    // An agent can't send one, whatever it says it is.
    let err = call(&host, &ctx, "influence:request", json!({ "note": "me" })).unwrap_err();
    assert!(err.contains("influence.request-person"), "{err}");

    // A wait already blocked when the person clicks is woken by it, well before its bound.
    pw_host::influence::set_caller("user:pat");
    let started = std::time::Instant::now();
    let woken = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(300));
            pw_host::influence::request_review(ws, Some("one more"), None, &|_| true).unwrap();
        });
        call(&host, &ctx, "influence:wait", json!({ "seconds": 30 })).unwrap()
    });
    assert_eq!(woken["events"][0]["review"]["text"], json!("one more"));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "woken, not timed out"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

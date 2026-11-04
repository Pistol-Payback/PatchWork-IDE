//! `patchwork:show` through the registry, with a stand-in window answering its inbox. One test
//! in this binary, so its preferences folder is its own.

use pw_host::{Context, Host};
use pw_store::transfer;
use serde_json::{json, Value};

fn call(host: &Host, ctx: &Context, args: Value) -> Result<Value, String> {
    host.call("patchwork:show", args.as_object().unwrap(), ctx)
}

#[test]
fn it_reaches_a_live_window_and_says_when_there_is_none() {
    let dir = std::env::temp_dir().join(format!("pw-show-host-{}", std::process::id()));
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
    let root = ws.primary().next().unwrap().path.clone();
    let acf = "architecture/workspace.acf";
    let id = "grp.pay".to_owned();
    let group = json!({ "id": id, "type": "core.group", "name": "Payments" }).to_string();
    host.call(
        "acf:set",
        json!({ "file": acf, "blocks": group }).as_object().unwrap(),
        &ctx,
    )
    .unwrap();

    // Nothing open: said plainly, and the marks still land on the file.
    let mark = json!([{ "id": id, "badge": "Review", "halo": true }]).to_string();
    let err = call(&host, &ctx, json!({ "file": acf, "marks": mark })).unwrap_err();
    assert!(err.contains("no PatchWork window"), "{err}");
    assert!(ws_dir
        .join("architecture/.patchwork/overlays/agent.json")
        .exists());

    // A block the file doesn't have is refused before anything happens.
    let err = call(&host, &ctx, json!({ "file": acf, "select": ["nope"] })).unwrap_err();
    assert!(err.contains("no block") && err.contains("nope"), "{err}");

    // A window on its heartbeat takes it: focus, selection and the note reach it.
    transfer::publish(
        &root,
        &transfer::WindowRecord {
            pid: 4242,
            hwnd: 1,
            rail: [0, 0, 1, 1],
        },
    )
    .unwrap();
    let window = root.clone();
    let got = std::thread::spawn(move || loop {
        if let Some(p) = transfer::inbox(&window, 4242).into_iter().next() {
            let t = transfer::read(&p).unwrap();
            transfer::acknowledge(&p).unwrap();
            return t;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    });
    let r = call(
        &host,
        &ctx,
        json!({ "file": acf, "select": [id], "focus": id, "note": "look here" }),
    )
    .unwrap();
    assert_eq!(r["window"], json!(4242));
    let t = got.join().unwrap();
    assert_eq!(t.selection, std::slice::from_ref(&id));
    assert_eq!(t.focus.as_deref(), Some(id.as_str()));
    assert!(t.note.as_deref().unwrap().ends_with(": look here"), "{t:?}");
    assert!(
        transfer::inbox(&root, 4242).is_empty(),
        "settled tickets don't pile up"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

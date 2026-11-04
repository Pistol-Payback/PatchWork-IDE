//! A degraded Work Space says what it lacks, and a root can be put back for a run (`PW_ROOTS`).
//! One test in this binary, so its environment is its own.

use pw_store::workspace::Workspace;

#[test]
fn health_names_what_is_missing_and_a_root_override_repairs_it() {
    let dir = std::env::temp_dir().join(format!("pw-health-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("PW_DATA_DIR", dir.join("data"));
    let ws_dir = dir.join("shop");
    pw_store::workspace::create(&ws_dir, Some("Shop")).unwrap();
    // A second primary root beside the repository, as a plugin's repository is: a worktree lacks it.
    let def = ws_dir.join("patchwork.workspace.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&def).unwrap()).unwrap();
    v["groups"][0]["roots"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "extra", "path": "../extra", "role": "primary"
        }));
    std::fs::write(&def, v.to_string()).unwrap();
    let host = pw_host::Host::with_plugins(&[]);
    let loaded = host.load_plugins(&[]);

    let ws = Workspace::discover(&ws_dir);
    let h = pw_host::health(&ws, &loaded);
    assert_eq!(h["degraded"], true, "{h}");
    assert!(h["limits"][0].as_str().unwrap().contains("extra"), "{h}");
    assert!(
        h["limits"][0].as_str().unwrap().contains("--root-path"),
        "{h}"
    );

    let elsewhere = dir.join("over-here");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::env::set_var("PW_ROOTS", format!("extra={}", elsewhere.display()));
    let ws = Workspace::discover(&ws_dir);
    let h = pw_host::health(&ws, &loaded);
    assert_eq!(h["degraded"], false, "{h}");
    std::env::remove_var("PW_ROOTS");

    // Orient is cached by what it describes, and a change is seen.
    let ctx = pw_host::Context {
        workspace: &ws,
        plugins: &loaded,
        plugin_dirs: &[],
        cwd: &ws_dir,
        invocation: pw_host::Invocation::top(),
    };
    let args = serde_json::Map::new();
    let first = host.call("patchwork:context", &args, &ctx).unwrap();
    assert_eq!(first["workspace"], "Shop");
    assert_eq!(first["changed"], false);
    assert_eq!(first["cached"], false);
    assert!(first["roots"].as_array().unwrap().len() >= 2, "{first}");
    let again = host.call("patchwork:context", &args, &ctx).unwrap();
    assert_eq!(again["cached"], true);
    let acf = ws_dir.join("architecture/workspace.acf");
    let bytes = std::fs::read(&acf).unwrap();
    std::fs::write(
        &acf,
        [
            bytes.as_slice(),
            b"
",
        ]
        .concat(),
    )
    .unwrap();
    let after = host.call("patchwork:context", &args, &ctx).unwrap();
    assert_eq!(after["cached"], false, "the ACF moved");
    assert_ne!(after["inputs"]["acf"], first["inputs"]["acf"]);

    // A missing edits ACF is named, not hidden.
    std::fs::remove_file(ws_dir.join("architecture/workspace.edits.acf")).unwrap();
    let ws = Workspace::discover(&ws_dir);
    let h = pw_host::health(&ws, &loaded);
    assert!(h["limits"].to_string().contains("edits ACF"), "{h}");
    let _ = std::fs::remove_dir_all(&dir);
}

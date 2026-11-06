//! `impact:tests` end to end: a Work Space of two repositories, where the plugin calls the app
//! across a Stitch, and a change in the plugin is tested with the app stubbed.

mod common;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A JSON projection as the binary ACF the fixture holds.
fn write_acf(path: &Path, text: &str) {
    let reg = pw_plugins::load(&[]).registry;
    let bytes = pw_core::encoding::import_json(text.as_bytes(), &reg, &Default::default()).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn git(dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

const PLUGIN: &str = "pub fn save() -> u32 {
    app_core::write()
}

#[cfg(test)]
mod tests {
    #[test]
    fn saving_writes() {
        assert_eq!(super::save(), 1);
    }
}
";

/// `app` (home, `app_core::write` an Endpoint, `app_core::hidden` not) and `plug`, whose `save`
/// calls it, with the plugin's repository committed.
fn fixture(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pw-impact-tests-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    write(
        &dir.join("patchwork.workspace.json"),
        &json!({ "workspaceVersion": 1, "name": "T", "acf": "architecture/w.acf", "roots": [
            { "id": "app", "place": "app", "role": "primary", "exclude": ["target"] },
            { "id": "plug", "place": "plug", "role": "primary", "exclude": ["target"] },
        ] })
        .to_string(),
    );
    let system = |id: &str, paths: &str, endpoints: Value| {
        json!({ "id": id, "type": "architecture.system", "name": id,
                "fields": { "kind": "crate", "paths": [paths] },
                "links": { "owner": ["sys.root"], "endpoints": endpoints, "stitches": ["stitch.plug.app"] } })
    };
    write_acf(
        &dir.join("architecture/w.acf"),
        &json!({ "schemaVersion": 1, "roots": ["sys.root"], "blocks": [
            { "id": "sys.root", "type": "architecture.system", "name": "Root",
              "fields": { "kind": "abstract", "paths": ["Cargo.toml"] },
              "links": { "subsystems": ["sys.app", "sys.plug"] } },
            system("sys.app", "core/**", json!(["ep.app.write"])),
            system("sys.plug", "plug:native/**", json!([])),
            { "id": "ep.app.write", "type": "architecture.endpoint", "name": "write",
              "fields": { "symbol": "app_core::write" } },
            { "id": "stitch.plug.app", "type": "architecture.stitch", "name": "Plugin ↔ App",
              "links": { "systems": ["sys.plug", "sys.app"], "endpoints": ["ep.app.write"] } },
        ] })
        .to_string(),
    );
    write(
        &dir.join("app/Cargo.toml"),
        "[workspace]\nmembers = [\"core\"]\nresolver = \"2\"\n",
    );
    write(
        &dir.join("app/core/Cargo.toml"),
        "[package]\nname = \"app-core\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\nname = \"app_core\"\n",
    );
    write(
        &dir.join("app/core/src/lib.rs"),
        "pub fn write() -> u32 {\n    1\n}\n\npub fn hidden() -> u32 {\n    2\n}\n",
    );
    write(&dir.join("plug/.gitignore"), "target\n.patchwork\n");
    write(
        &dir.join("plug/Cargo.toml"),
        "[workspace]\nmembers = [\"native\"]\nresolver = \"2\"\n",
    );
    write(
        &dir.join("plug/native/Cargo.toml"),
        "[package]\nname = \"plug-native\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\napp-core = { path = \"../../app/core\" }\n",
    );
    write(&dir.join("plug/native/src/lib.rs"), PLUGIN);
    git(&dir.join("plug"), &["init", "-q"]);
    git(&dir.join("plug"), &["add", "."]);
    git(&dir.join("plug"), &["commit", "-q", "-m", "first"]);
    dir
}

fn tests_in(dir: &Path) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_patchwork"))
        .arg("--plugins")
        .arg(common::rust_plugin())
        .args(["call", "impact:tests"])
        .env("PW_LANGUAGE_PACK", common::pack_program())
        .env_remove("PW_WORKSPACE")
        .current_dir(dir)
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn a_change_in_a_plugin_is_tested_with_the_app_stubbed() {
    let dir = fixture("stubbed");
    let plug = dir.join("plug");
    write(
        &plug.join("native/src/lib.rs"),
        &PLUGIN.replace("app_core::write()", "app_core::write() + 0"),
    );

    let v = tests_in(&plug);
    let r = &v["data"]["result"];
    assert_eq!(r["repository"], "plug", "{v}");
    assert_eq!(r["changed"], json!(["plug_native::save"]), "{v}");
    let reached = &r["reached"][0];
    assert_eq!(reached["stitch"], "stitch.plug.app", "{v}");
    assert_eq!(reached["endpoint"], "ep.app.write");
    assert_eq!(reached["direction"], "outbound");
    let test = &reached["tests"][0];
    assert_eq!(test["test"], "plug_native::tests::saving_writes");
    assert_eq!(
        test["status"], "stub",
        "reaching the Endpoint stopped it: {v}"
    );
    assert_eq!(test["isolation"], "stubbed");
    assert!(
        test["stoppedAt"]
            .as_str()
            .unwrap()
            .contains("stitch.plug.app"),
        "{v}"
    );
    assert_eq!(r["ran"][0]["isolated"], 1);
    assert_eq!(r["verdict"], "passed", "{v}");
    assert_eq!(v["status"], "ok");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_call_no_endpoint_names_fails_as_an_error_in_the_acf() {
    let dir = fixture("missing");
    let plug = dir.join("plug");
    write(
        &plug.join("native/src/lib.rs"),
        &PLUGIN.replace("app_core::write()", "app_core::hidden()"),
    );

    let v = tests_in(&plug);
    assert_ne!(v["status"], "ok", "it fails the call: {v}");
    assert_eq!(v["data"]["code"], "impact.tests", "{v}");
    let r = &v["data"]["result"];
    assert_eq!(r["verdict"], "failed", "{v}");
    let missing = &r["missing"][0];
    assert_eq!(missing["crossing"]["to"], "app_core::hidden", "{v}");
    assert_eq!(missing["crossing"]["needs"], "endpoint");
    assert_eq!(missing["baselined"], false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nothing_changed_reaches_nothing_and_says_so() {
    let dir = fixture("clean");
    let plug = dir.join("plug");
    let v = tests_in(&plug);
    assert_eq!(v["status"], "ok", "{v}");
    let r = &v["data"]["result"];
    assert_eq!(r["verdict"], "passed");
    assert_eq!(r["changed"], json!([]));
    assert!(r["summary"].as_str().unwrap().contains("0 item(s)"), "{v}");
    let _ = std::fs::remove_dir_all(&dir);
}

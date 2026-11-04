//! `island:plan` and `patchwork:script_preview` on PatchWork's own architecture, through the CLI.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn call(args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_patchwork"))
        .arg("call")
        .args(args)
        .current_dir(repo())
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn a_plan_says_what_is_supported_and_what_stays_real() {
    let many = call(&["island:plan", "--arg", "system=sys.plugins"]);
    let r = &many["data"]["result"];
    assert_eq!(r["supported"], false, "{many}");
    assert!(r["reason"].as_str().unwrap().contains("exactly one"), "{r}");
    let names: Vec<&str> = r["supportedSystems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .collect();
    assert!(names.contains(&"sys.workspace"), "{names:?}");
    let one = call(&["island:plan", "--arg", "system=sys.workspace"]);
    let r = &one["data"]["result"];
    assert_eq!(r["supported"], true, "{one}");
    assert!(
        r["enforcement"].as_str().unwrap().starts_with("advisory"),
        "{r}"
    );
    assert!(
        r["staysReal"].to_string().contains("linked"),
        "the false green stays out: {r}"
    );
}

#[test]
fn a_preview_writes_nothing_and_names_what_it_read() {
    let acf = repo().join("architecture/workspace.acf");
    let before = std::fs::read(&acf).unwrap();
    let v = call(&[
        "patchwork:script_preview",
        "--arg",
        "script=patchwork-default-scripts:systems-without-stitches",
        "--arg",
        "files=architecture/workspace.acf",
    ]);
    let p = &v["data"]["result"]["preview"];
    assert_eq!(p["script"].as_str().map(str::len), Some(64), "{v}");
    assert_eq!(p["documents"][0]["file"], "architecture/workspace.acf");
    assert_eq!(std::fs::read(&acf).unwrap(), before);
}

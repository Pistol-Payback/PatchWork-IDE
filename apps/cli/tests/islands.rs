//! `island:plan` and `patchwork:script_preview` on PatchWork's own architecture, through the CLI.

mod common;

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
        .env("PW_LANGUAGE_PACK", common::pack_program())
        .current_dir(repo())
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn a_branch_plan_is_the_closure_placed_on_systems() {
    let v = call(&["island:branch_plan", "--arg", "systems=sys.core"]);
    assert_eq!(v["status"], "ok", "{v}");
    let d = &v["data"]["result"];
    let packages: Vec<&str> = d["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["package"].as_str().unwrap())
        .collect();
    assert!(packages.contains(&"pw-core"), "{packages:?}");
    assert!(!packages.contains(&"patchwork-desktop"), "{packages:?}");
    assert!(!packages.contains(&"pw-ui"), "{packages:?}");
    let core = d["reach"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["system"] == "sys.core")
        .unwrap();
    assert_eq!(core["selected"], true);
    assert_eq!(d["truncated"]["unknowns"], false);

    let far = call(&["island:branch_plan", "--arg", "systems=sys.nope"]);
    assert_ne!(far["status"], "ok", "{far}");
}

/// A plan reads what a capture takes: a root's `exclude` hides a folder from search, and a package
/// there is still a dependency.
#[test]
fn a_branch_plan_sees_a_dependency_a_root_excludes_from_search() {
    let v = call(&["island:branch_plan", "--arg", "systems=sys.index"]);
    let d = &v["data"]["result"];
    let units = d["units"].to_string();
    assert!(units.contains("pw-pack-stub"), "{units}");
    assert!(
        !d["unknowns"].to_string().contains("unresolved-path"),
        "{v}"
    );
}

#[test]
fn every_way_of_listing_functions_shows_the_island_ones() {
    let out = Command::new(env!("CARGO_BIN_EXE_patchwork"))
        .arg("functions")
        .current_dir(repo())
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let list = v["data"]["functions"].to_string();
    assert!(
        list.contains("island:run") && list.contains("policies"),
        "{list}"
    );
}

#[test]
fn a_search_reads_the_primary_roots_unless_asked_and_tags_need_no_file() {
    let v = call(&[
        "patchwork:search",
        "--arg",
        "query=fingerprint",
        "--arg",
        "max=3",
    ]);
    let r = &v["data"]["result"];
    assert!(r["scope"].as_str().unwrap().starts_with("primary"), "{v}");
    let roots = r["roots_searched"].to_string() + &r["rootsSearched"].to_string();
    assert!(
        roots.contains("patchwork") && !roots.contains("rust-analyzer"),
        "{roots}"
    );

    let v = call(&["acf:tags"]);
    assert!(v["data"]["result"]["tags"].is_array(), "{v}");
    let v = call(&["patchwork:references", "--arg", "path=crates/pw-isolate"]);
    assert_eq!(v["data"]["code"], "argument.invalid", "{v}");
    assert!(v.to_string().contains("ending in `/`"), "{v}");
}

/// A read, followed through its cursors: a cold open can spend the first page's budget.
fn read(args: &[&str]) -> Value {
    let mut v = call(args);
    for _ in 0..8 {
        let Some(next) = v["data"]["result"]["next"].as_str().map(str::to_owned) else {
            break;
        };
        let cursor = format!("cursor={next}");
        let mut more = args.to_vec();
        more.extend(["--arg", &cursor]);
        v = call(&more);
    }
    v
}

#[test]
fn a_symbol_is_found_by_name_and_followed_to_what_refers_to_it() {
    let v = read(&["patchwork:entities", "--arg", "name=planned"]);
    let r = &v["data"]["result"];
    let row = r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["path"] == "pw_core::registry::Registry::planned")
        .unwrap_or_else(|| panic!("{v}"));
    assert_eq!(row["owner"], "sys.core", "{row}");
    assert_eq!(row["root"], "patchwork", "{row}");
    assert!(r["hints"].to_string().contains("`to`"), "{r}");
    assert_eq!(r["ask"][0]["function"], "patchwork:references", "{r}");
    assert_eq!(r["ask"][0]["args"]["reach"], "sys.core", "{r}");

    // The question it offered, asked as given: name matches inside what can reach the owner.
    let v = read(&[
        "patchwork:references",
        "--arg",
        "name=planned",
        "--arg",
        "reach=sys.core",
    ]);
    let r = &v["data"]["result"];
    assert!(r["possibleTotal"].as_u64().unwrap() >= 7, "{r}");
    let v = read(&[
        "patchwork:references",
        "--arg",
        "name=planned",
        "--arg",
        "system=sys.script",
    ]);
    assert!(v["data"]["result"]["possible"].is_null(), "{v}");

    let path = format!("to={}", row["path"].as_str().unwrap());
    let v = read(&["patchwork:references", "--arg", &path]);
    let r = &v["data"]["result"];
    assert_eq!(r["answer"], "incomplete", "{r}");
    assert!(r["possibleTotal"].as_u64().unwrap() >= 9, "{r}");
    assert_eq!(r["possible"][0]["root"], "patchwork", "{r}");
    assert_eq!(r["resolution"]["method"]["resolved"], 0, "{r}");
    assert!(r["unknowns"].to_string().contains("kind method"), "{r}");
}

#[test]
fn a_search_can_stay_inside_a_system() {
    let v = call(&[
        "patchwork:search",
        "--arg",
        "query=fn planned",
        "--arg",
        "system=sys.core",
    ]);
    let r = &v["data"]["result"];
    assert_eq!(r["scope"], "system=sys.core", "{r}");
    let hits = r["hits"].as_array().unwrap();
    assert!(!hits.is_empty(), "{r}");
    assert!(hits.iter().all(|h| h["owner"] == "sys.core"), "{r}");

    let v = call(&[
        "patchwork:search",
        "--arg",
        "query=x",
        "--arg",
        "system=sys.ghost",
    ]);
    assert_eq!(v["data"]["code"], "system.unknown", "{v}");
}

#[test]
fn a_text_hit_walks_up_to_the_root() {
    let v = call(&[
        "patchwork:grep",
        "--arg",
        "pattern=pub fn planned(",
        "--arg",
        "path=crates/pw-core",
    ]);
    let r = &v["data"]["result"];
    assert_eq!(r["answer"], "found", "{r}");
    let at = r["hits"][0]["at"].as_str().unwrap();
    assert!(at.starts_with("crates/pw-core/src/registry.rs:"), "{r}");
    assert_eq!(r["ask"][0]["function"], "patchwork:trail", "{r}");

    let arg = format!("at={at}");
    let v = read(&["patchwork:trail", "--arg", &arg]);
    let r = &v["data"]["result"];
    assert_eq!(
        r["item"]["path"], "pw_core::registry::Registry::planned",
        "{r}"
    );
    let trail = r["trail"].as_array().unwrap();
    assert_eq!(trail[0]["key"], "sys.core", "{r}");
    assert!(trail.len() > 1, "up to the root: {r}");
    assert!(
        trail[0]["notes"].as_array().is_some_and(|n| !n.is_empty()),
        "{r}"
    );

    let v = call(&[
        "patchwork:grep",
        "--arg",
        "pattern=pub fn pl(",
        "--arg",
        "regex=true",
    ]);
    assert_eq!(v["data"]["code"], "argument.invalid", "{v}");
}

#[test]
fn orientation_stays_short_and_names_the_commit() {
    let v = call(&["patchwork:context"]);
    let r = &v["data"]["result"];
    assert!(r["binary"]["commit"].is_string(), "{r}");
    assert!(
        r["roots"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["role"] == "primary"),
        "{r}"
    );
    assert!(r["referenceRoots"]["total"].as_u64().is_some(), "{r}");
    let v = call(&["patchwork:context", "--arg", "detail=true"]);
    assert!(v["data"]["result"]["referenceRoots"].is_null(), "{v}");
}

#[test]
fn a_failure_says_what_to_do_next() {
    let v = call(&["patchwork:entities", "--arg", "nam=planned"]);
    assert_eq!(v["status"], "error");
    assert_eq!(v["data"]["code"], "argument.unknown", "{v}");
    assert!(v["data"]["allowed"].to_string().contains("name"), "{v}");

    let v = call(&["patchwork:reference"]);
    assert_eq!(v["data"]["code"], "function.unknown", "{v}");
    assert!(
        v["data"]["allowed"]
            .to_string()
            .contains("patchwork:references"),
        "{v}"
    );

    let v = call(&["patchwork:search"]);
    assert_eq!(v["data"]["code"], "argument.missing", "{v}");

    let v = call(&["patchwork:search", "--arg", "query=x", "--arg", "role=nope"]);
    assert_eq!(v["data"]["code"], "argument.invalid", "{v}");
    assert!(
        v["data"]["allowed"].to_string().contains("reference"),
        "{v}"
    );

    let v = read(&["patchwork:entities", "--arg", "path=planned"]);
    assert!(
        v["data"]["result"]["hints"]
            .to_string()
            .contains("name=planned"),
        "{v}"
    );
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
    let acf = pw_store::workspace::Workspace::discover(&repo())
        .acf
        .unwrap();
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

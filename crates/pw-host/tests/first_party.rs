//! The first-party plugins (`core`: block-graph; `patchwork-architecture`: knowledge-graph and
//! its functions), linked from their source in the plugins repository and registered through
//! the master registry exactly as their libraries are.

use std::path::{Path, PathBuf};

use pw_host::{Context, Host};
use pw_store::workspace::Workspace;
use serde_json::json;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn host() -> Host {
    let mut host = Host::builtin();
    host.load(&core_native::CorePlugin);
    host.load(&patchwork_architecture_native::ArchitecturePlugin);
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    host
}

#[test]
fn first_party_plugins_register_render_plugins_by_file_type() {
    let host = host();
    let ids: Vec<_> = host.plugins().iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["patchwork", "core", "patchwork-architecture"]);
    let views: Vec<String> = host
        .views_for(Path::new("architecture/patchwork.acf"))
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(views, ["knowledge-graph@1", "block-graph@1", "text@1"]);
    assert_eq!(
        host.render_plugin("knowledge-graph@1").map(|p| p.id()),
        Some("knowledge-graph@1")
    );
}

#[test]
fn functions_answer_on_patchworks_own_architecture() {
    let host = host();
    let root = repo();
    let ws = Workspace::discover(&root);
    let dirs = ws.plugin_dirs();
    let loaded = host.load_plugins(&dirs);
    let ctx = Context {
        workspace: &ws,
        plugins: &loaded,
        plugin_dirs: &dirs,
        cwd: &root,
    };
    let call = |name: &str, extra: serde_json::Value| {
        let mut a = json!({ "file": "architecture/patchwork.acf" })
            .as_object()
            .unwrap()
            .clone();
        a.extend(extra.as_object().unwrap().clone());
        host.call(name, &a, &ctx).unwrap()
    };
    assert_eq!(call("patchwork:validate", json!({}))["valid"], json!(true));
    let cli = call("patchwork:block", json!({ "id": "sys.cli" }));
    assert_eq!(cli["owner"], json!("sys.patchwork"));
    assert_eq!(
        call("patchwork:render_profiles", json!({}))["default"],
        json!("patchwork-architecture:knowledge-graph")
    );
    let systems = call("patchwork-architecture:systems", json!({}));
    let cli = systems
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "sys.cli")
        .unwrap();
    assert_eq!(cli["groups"], json!(["grp.surfaces"]));
    let island = call(
        "patchwork-architecture:island",
        json!({ "systems": "sys.workspace" }),
    );
    assert!(!island["islands"][0]["inbound"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(!call("patchwork-architecture:crossings", json!({}))
        .as_array()
        .unwrap()
        .is_empty());
}

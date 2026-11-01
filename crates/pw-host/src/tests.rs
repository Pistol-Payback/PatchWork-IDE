use std::path::Path;

use serde_json::json;

use super::*;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

struct Toy {
    api: u32,
}

impl Plugin for Toy {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            id: "toy".into(),
            version: "1".into(),
            api: self.api,
        }
    }

    fn load(&self, r: &mut Registrar) -> Result<(), String> {
        let echo = |v: u32| FunctionDecl {
            name: "toy:echo".into(),
            version: v,
            description: "Echo",
            params: vec![
                Param::required("word", ParamType::Text, "A word."),
                Param::optional("times", ParamType::Int, "How many."),
                Param::optional("loud", ParamType::Bool, "Shout."),
            ],
            returns: "Text",
            effects: Effects::Read,
        };
        r.function(
            echo(1),
            Box::new(|_, a| Ok(json!(format!("v1 {}", text(a, "word").unwrap())))),
        )?;
        r.function(
            echo(2),
            Box::new(|_, a| {
                let n = a.get("times").and_then(Value::as_i64).unwrap_or(1);
                let loud = a.get("loud").and_then(Value::as_bool).unwrap_or(false);
                let w = text(a, "word").unwrap();
                let w = if loud { w.to_uppercase() } else { w.to_owned() };
                Ok(json!(vec![w; n as usize].join(" ")))
            }),
        )?;
        // Outside its namespace and a repeated version are refused.
        assert!(r
            .function(echo(2), Box::new(|_, _| Ok(Value::Null)))
            .is_err());
        let mut stray = echo(3);
        stray.name = "core:echo".into();
        assert!(r.function(stray, Box::new(|_, _| Ok(Value::Null))).is_err());
        Ok(())
    }
}

fn with_ctx<T>(f: impl FnOnce(&Context) -> T) -> T {
    let root = repo();
    let ws = Workspace::discover(&root);
    let host = Host::builtin();
    let loaded = host.load_plugins(&ws.plugin_dirs());
    f(&Context {
        workspace: &ws,
        plugins: &loaded,
        cwd: &root,
    })
}

#[test]
fn plugins_register_namespaced_versioned_functions_and_calls_are_checked() {
    let mut host = Host::default();
    host.load(&Toy { api: HOST_API });
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    with_ctx(|ctx| {
        let args = |v: serde_json::Value| v.as_object().unwrap().clone();
        // Newest by default; text from the CLI is converted to the declared types.
        let out = host
            .call(
                "toy:echo",
                &args(json!({ "word": "hi", "times": "2", "loud": "true" })),
                ctx,
            )
            .unwrap();
        assert_eq!(out, json!("HI HI"));
        assert_eq!(
            host.call("toy:echo@1", &args(json!({ "word": "hi" })), ctx)
                .unwrap(),
            json!("v1 hi")
        );
        let err = |name: &str, v| host.call(name, &args(v), ctx).unwrap_err();
        assert!(err("toy:echo", json!({})).contains("needs `word`"));
        assert!(err("toy:echo", json!({ "word": "a", "nope": 1 })).contains("no argument `nope`"));
        assert!(err("toy:echo", json!({ "word": "a", "times": "x" })).contains("not a Int"));
        assert!(err("toy:echo@9", json!({ "word": "a" })).contains("no version 9"));
        assert!(err("toy:nothing", json!({})).contains("no function"));
    });
    let listed: Vec<_> = host
        .functions()
        .into_iter()
        .map(|f| (f.decl.name, f.decl.version))
        .collect();
    assert_eq!(
        listed,
        [("toy:echo".to_owned(), 2), ("toy:echo".to_owned(), 1)]
    );
}

#[test]
fn a_plugin_for_another_host_api_is_refused_at_query() {
    let mut host = Host::default();
    host.load(&Toy { api: HOST_API + 1 });
    assert_eq!(host.diagnostics[0].rule, "host.api-version");
    assert!(host.functions().is_empty() && host.plugins().is_empty());
}

#[test]
fn built_in_plugins_register_render_plugins_by_file_type_and_profiles_need_one() {
    let host = Host::builtin();
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    let ids: Vec<_> = host.plugins().iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["core", "patchwork-architecture"]);
    let renderers: Vec<_> = host
        .render_plugins()
        .into_iter()
        .map(|r| (r.id, r.plugin, r.files))
        .collect();
    assert_eq!(
        renderers,
        [
            ("text@1", "core".to_owned(), vec!["*"]),
            ("block-graph@1", "core".to_owned(), vec!["*.acf"]),
            (
                "knowledge-graph@1",
                "patchwork-architecture".to_owned(),
                vec!["*.acf"]
            )
        ]
    );
    assert_eq!(
        host.render_plugin("knowledge-graph@1").map(|p| p.id()),
        Some("knowledge-graph@1")
    );
    // Views by file type, best first; text for every file, last.
    let views = |p: &str| -> Vec<&str> {
        host.views_for(Path::new(p))
            .into_iter()
            .map(|r| r.id)
            .collect()
    };
    assert_eq!(
        views("architecture/patchwork.acf"),
        ["knowledge-graph@1", "block-graph@1", "text@1"]
    );
    assert_eq!(views("x/README.md"), ["text@1"]);
    assert_eq!(
        views("X.ACF")[0],
        "knowledge-graph@1",
        "file types ignore case"
    );
    // A host without the architecture plugin leaves its profile out.
    let mut bare = Host::default();
    bare.load(&builtin::Core);
    let loaded = bare.load_plugins(&Workspace::discover(&repo()).plugin_dirs());
    assert!(!loaded
        .profiles
        .iter()
        .any(|p| p.id == "patchwork-architecture:knowledge-graph"));
    assert!(loaded
        .diagnostics
        .iter()
        .any(|d| d.rule == "renderer.plugin-known"));
}

#[test]
fn built_in_functions_answer_on_patchworks_own_architecture() {
    let host = Host::builtin();
    with_ctx(|ctx| {
        let file = json!({ "file": "architecture/patchwork.acf" });
        let call = |name: &str, extra: serde_json::Value| {
            let mut a = file.as_object().unwrap().clone();
            a.extend(extra.as_object().unwrap().clone());
            host.call(name, &a, ctx).unwrap()
        };
        assert_eq!(call("core:validate", json!({}))["valid"], json!(true));
        let cli = call("core:block", json!({ "id": "sys.cli" }));
        assert_eq!(cli["owner"], json!("sys.patchwork"));
        assert!(cli["incoming"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["label"] == "includes"));
        let profiles = call("core:render_profiles", json!({}));
        assert_eq!(
            profiles["default"],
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
        assert!(island["islands"][0]["inbound"].as_array().unwrap().len() >= 8);
        assert!(!call("patchwork-architecture:crossings", json!({}))
            .as_array()
            .unwrap()
            .is_empty());
    });
}

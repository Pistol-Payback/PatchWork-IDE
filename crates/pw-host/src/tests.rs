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
            description: "Echo".into(),
            params: vec![
                Param::required("word", ParamType::Text, "A word."),
                Param::optional("times", ParamType::Int, "How many."),
                Param::optional("loud", ParamType::Bool, "Shout."),
            ],
            returns: "Text".into(),
            effects: Effects::Read,
            actions: vec![],
            highlights: vec![],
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
    let dirs = ws.plugin_dirs();
    f(&Context {
        workspace: &ws,
        plugins: &loaded,
        plugin_dirs: &dirs,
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
fn the_built_in_plugins_are_patchwork_with_the_text_viewer_and_the_console() {
    let host = Host::builtin();
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    let ids: Vec<_> = host.plugins().iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["patchwork", "console"]);
    let consoles: Vec<String> = host
        .functions()
        .into_iter()
        .map(|f| f.decl.name)
        .filter(|n| n.starts_with("console:"))
        .collect();
    assert_eq!(consoles, ["console:follow", "console:list", "console:read"]);
    let views = |p: &str| -> Vec<String> {
        host.views_for(Path::new(p))
            .into_iter()
            .map(|r| r.id)
            .collect()
    };
    assert_eq!(views("x/README.md"), ["text@1"]);
    assert_eq!(
        views("x/a.acf"),
        ["text@1"],
        "without plugins, an ACF is text"
    );
    // Each function is in its own plugin's namespace.
    assert!(host
        .functions()
        .iter()
        .all(|f| f.decl.name.starts_with(&format!("{}:", f.plugin))));
    // Without the plugin that registers knowledge-graph, its profile is left out.
    let loaded = host.load_plugins(&Workspace::discover(&repo()).plugin_dirs());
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
fn a_function_whose_plugin_code_is_not_loaded_says_why() {
    // A plugin whose native library is not built: its functions cannot exist, and a call says so.
    let dir = std::env::temp_dir().join(format!("pw-host-ghost-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("ghost")).unwrap();
    std::fs::write(
        dir.join("ghost/plugin.json"),
        r#"{ "manifestVersion": 1, "id": "ghost", "title": "Ghost", "version": "0.1.0",
             "components": [{ "kind": "native", "id": "native", "title": "Ghost code", "library": "bin/ghost" }] }"#,
    )
    .unwrap();
    let host = Host::with_plugins(std::slice::from_ref(&dir));
    let err = with_ctx(|ctx| host.call("ghost:haunt", &Args::new(), ctx)).unwrap_err();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        err.starts_with("no function `ghost:haunt`: `ghost`'s native library is not built"),
        "{err}"
    );
    // A function of no plugin with code keeps the plain message.
    let err = with_ctx(|ctx| host.call("nobody:here", &Args::new(), ctx)).unwrap_err();
    assert!(err.contains("see `patchwork functions`"), "{err}");
}

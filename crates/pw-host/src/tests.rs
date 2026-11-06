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
            version: pw_plugins::info::PluginVersion::new(1, 0, 0),
            links: Default::default(),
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
            shares: None,
            handle: None,
            highlights: vec![],
            output: None,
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
        invocation: crate::Invocation::top(),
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
    // Each function is in its own plugin's namespace, but for the IDE's own ACF functions
    // (`acf:*`, reserved, H1).
    assert!(host
        .functions()
        .iter()
        .all(|f| f.decl.name.starts_with(&format!("{}:", f.plugin))
            || (f.plugin == "patchwork" && crate::acf::RESERVED.contains(&f.decl.name.as_str()))));
    // Without the plugin that registers knowledge-graph, its profile is left out.
    let loaded = host.load_plugins(&Workspace::discover(&repo()).plugin_dirs());
    assert!(!loaded
        .profiles
        .iter()
        .any(|p| p.id == "acf-graph:knowledge-graph"));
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

/// S0: a function that says its answer was cut short.
struct Cut;

impl Plugin for Cut {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            id: "cut".into(),
            version: pw_plugins::info::PluginVersion::new(1, 0, 0),
            links: Default::default(),
            api: HOST_API,
        }
    }

    fn load(&self, r: &mut Registrar) -> Result<(), String> {
        r.function(
            FunctionDecl {
                name: "cut:list".into(),
                version: 1,
                description: "A truncated listing".into(),
                params: vec![],
                returns: "{ items, truncated }".into(),
                effects: Effects::Read,
                actions: vec![],
                shares: None,
                handle: None,
                highlights: vec![],
                output: None,
            },
            Box::new(|_, _| Ok(json!({ "items": [], "truncated": true }))),
        )
    }
}

const S0_DOC: &str = r#"{"schemaVersion": 1, "roots": ["a", "b"], "blocks": [
  {"id": "a", "type": "core.abstract", "name": "A", "links": {"children": ["c"]}},
  {"id": "b", "type": "core.abstract", "name": "B", "links": {"children": ["d"]}},
  {"id": "c", "type": "core.abstract", "name": "C"},
  {"id": "d", "type": "core.abstract", "name": "D"}]}
"#;

/// Run `body` (in `Scope File`) on a fresh copy of `doc` with `select` as the write authority
/// (`None`: every block), then try to apply it. Returns the run, Apply's answer and the file
/// as it is afterwards.
fn s0_on(
    name: &str,
    doc: &str,
    body: &str,
    select: Option<&[&str]>,
    structural: bool,
) -> (
    scripts::DocumentRun,
    Result<scripts::CommitReceipt, String>,
    pw_core::acf::ConceptFile,
) {
    s0_between(name, doc, body, select, structural, &|_, _| {})
}

/// [`s0_on`], with `between` called after the run and before its Apply.
fn s0_between(
    name: &str,
    doc: &str,
    body: &str,
    select: Option<&[&str]>,
    structural: bool,
    between: &dyn Fn(&Host, &Context),
) -> (
    scripts::DocumentRun,
    Result<scripts::CommitReceipt, String>,
    pw_core::acf::ConceptFile,
) {
    let dir = std::env::temp_dir().join(format!("pw-host-s0-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("doc.acf");
    std::fs::write(
        &file,
        pw_core::encoding::import_core(doc.as_bytes()).unwrap(),
    )
    .unwrap();
    let ws = Workspace::implicit(&dir);
    let mut host = Host::builtin();
    host.load(&Cut);
    let loaded = host.load_plugins(&[]);
    let dirs: Vec<PathBuf> = vec![];
    let ctx = Context {
        workspace: &ws,
        plugins: &loaded,
        plugin_dirs: &dirs,
        cwd: &dir,
        invocation: crate::Invocation::top(),
    };
    let s = scripts::load(&loaded, &host, None);
    let functions = scripts::HostFunctions {
        host: &host,
        ctx: Some(&ctx),
    };
    let env = pw_script::Env {
        execute: false,
        registry: &loaded.registry,
        functions: &functions,
        namespace: &s.namespace,
    };
    let source = format!("Scope File\n{body}\nend");
    let v = pw_script::validate(&source, &env);
    assert!(v.valid, "{body}: {:?}", v.diagnostics);
    let args = pw_script::bind_arguments(&source, "{}", &env).unwrap();
    let selected: Vec<String> = select
        .unwrap_or_default()
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let on = match select {
        Some(_) => scripts::RunOn::File {
            path: &file,
            selected: &selected,
        },
        None => scripts::RunOn::AllBlocks { path: &file },
    };
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut run = scripts::run_document(
        &source,
        &args,
        on,
        &env,
        &loaded,
        &ws,
        &pw_script::Limits::default(),
        &cancel,
        structural,
    )
    .unwrap();
    between(&host, &ctx);
    run.label = format!("test:{name}");
    let applied = scripts::apply(&mut run, &ws, &loaded);
    // An applied run is logged as the script's change (L1).
    if applied.is_ok() {
        let (log, _, _) = pw_store::changes::read(&file, 100);
        assert_eq!(
            log.last().map(|e| &e.actor),
            Some(&pw_store::changes::Actor::Script(format!("test:{name}")))
        );
    }
    let after: pw_core::acf::ConceptFile =
        pw_core::encoding::read_acf(&std::fs::read(&file).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (run, applied, after)
}

fn s0(
    name: &str,
    body: &str,
    select: Option<&[&str]>,
    structural: bool,
) -> (
    scripts::DocumentRun,
    Result<scripts::CommitReceipt, String>,
    pw_core::acf::ConceptFile,
) {
    s0_on(name, S0_DOC, body, select, structural)
}

fn refused(run: &scripts::DocumentRun) -> Vec<(&'static str, String)> {
    run.refused
        .iter()
        .map(|d| (d.rule, d.subject.clone()))
        .collect()
}

fn name_of<'a>(acf: &'a pw_core::acf::ConceptFile, id: &str) -> Option<&'a str> {
    acf.blocks
        .iter()
        .find(|b| b.id == id)
        .and_then(|b| b.name.as_deref())
}

#[test]
fn a_run_edits_fields_and_names_of_its_selected_blocks_only() {
    let body = "this.Block(\"a\").Name = \"A2\"\nthis.Block(\"a\").SetField(\"note\", 1)";
    let (run, applied, after) = s0("scalar", body, Some(&["a"]), false);
    assert!(run.refused.is_empty(), "{:?}", run.refused);
    assert!(applied.is_ok(), "{applied:?}");
    assert_eq!(name_of(&after, "a"), Some("A2"));
    // Outside the selection: refused, and the file is untouched.
    let (run, applied, after) = s0(
        "outside",
        "this.Block(\"b\").Name = \"B2\"",
        Some(&["a"]),
        false,
    );
    assert_eq!(refused(&run), [("script.scope-violation", "b".to_owned())]);
    assert!(applied.unwrap_err().contains("outside the run's selection"));
    assert_eq!(name_of(&after, "b"), Some("B"));
}

#[test]
fn structural_edits_need_structural_true() {
    let add = "block n = this.NewBlock(\"core.abstract\", \"n\")\nthis.Block(\"a\").AddLink(\"children\", n)";
    let (run, applied, _) = s0("add-scalar", add, Some(&["a"]), false);
    let r = refused(&run);
    assert!(
        r.contains(&("script.scope-violation", "n".to_owned())),
        "{r:?}"
    );
    assert!(
        r.contains(&("script.scope-violation", "a".to_owned())),
        "{r:?}"
    );
    assert!(applied.is_err());
    // With `structural`, a block owned by a selected block may be added…
    let (run, applied, after) = s0("add", add, Some(&["a"]), true);
    assert!(run.refused.is_empty(), "{:?}", run.refused);
    assert!(applied.is_ok(), "{applied:?}");
    assert!(after.blocks.iter().any(|b| b.id == "n"));
    // …but not one owned by an unselected block.
    let under_b = "block n = this.NewBlock(\"core.abstract\", \"n\")\nthis.Block(\"b\").AddLink(\"children\", n)";
    let (run, _, _) = s0("add-b", under_b, Some(&["a"]), true);
    assert!(refused(&run).contains(&("script.scope-violation", "n".to_owned())));
    // Removing and creating again under the same key is a new block, not an edit.
    let recreate = "this.Remove(this.Block(\"c\"))\nblock n = this.NewBlock(\"core.abstract\", \"c\")\nthis.Block(\"a\").AddLink(\"children\", n)";
    let (run, applied, _) = s0("recreate", recreate, Some(&["a", "c"]), false);
    assert!(
        run.refused
            .iter()
            .any(|d| d.subject == "c" && d.message.contains("removes and creates again")),
        "{:?}",
        run.refused
    );
    assert!(applied.is_err());
    // Removing a selected root drops it from the roots as a consequence; removing an
    // unselected one is refused.
    let drop_b = "this.Remove(this.Block(\"d\"))\nthis.Remove(this.Block(\"b\"))";
    let (run, applied, after) = s0("roots", drop_b, Some(&["b", "d"]), true);
    assert!(run.refused.is_empty(), "{:?}", run.refused);
    assert!(applied.is_ok(), "{applied:?}");
    assert_eq!(after.roots, ["a"]);
    let (run, _, _) = s0("roots-other", drop_b, Some(&["d"]), true);
    assert!(refused(&run).contains(&("script.scope-violation", "b".to_owned())));
}

#[test]
fn registered_reads_see_the_runs_candidate() {
    let body = "this.Block(\"a\").Name = \"Seen\"\njson r = patchwork:block(this.Path, \"a\")\nreport(r.GetString(\"/block/name\"))";
    let (run, _, _) = s0("read", body, None, false);
    assert!(run.result.error.is_none(), "{:?}", run.result.error);
    assert_eq!(run.result.reports(), ["Seen"]);
    assert_eq!(run.result.reads.len(), 1);
    assert!(run.result.reads[0].generation > 0 && run.result.reads[0].complete);
}

#[test]
fn a_change_after_an_incomplete_read_is_refused() {
    let body = "json r = cut:list()\nthis.Block(\"a\").Name = \"A2\"";
    let (run, applied, after) = s0("cut", body, None, false);
    assert_eq!(
        refused(&run),
        [("script.incomplete-read", "cut:list".to_owned())]
    );
    assert!(applied.unwrap_err().contains("incompletely"));
    assert_eq!(name_of(&after, "a"), Some("A"));
}

#[test]
fn a_problem_traded_for_another_of_the_same_rule_is_new() {
    // `d` starts with two owners. Moving `b`'s child from `d` to `c` fixes that and gives `c`
    // two owners instead: one `block.single-owner` before and after, so a count passes it; by
    // identity the new one is caught.
    let doc = r#"{"schemaVersion": 1, "roots": ["a", "b"], "blocks": [
  {"id": "a", "type": "core.abstract", "name": "A", "links": {"children": ["c", "d"]}},
  {"id": "b", "type": "core.abstract", "name": "B", "links": {"children": ["d"]}},
  {"id": "c", "type": "core.abstract", "name": "C"},
  {"id": "d", "type": "core.abstract", "name": "D"}]}
"#;
    let body = "this.Block(\"b\").SetLinks(\"children\", [this.Block(\"c\")])";
    let (run, applied, _) = s0_on("trade", doc, body, None, true);
    let e = run
        .result
        .error
        .as_ref()
        .expect("the new problem is caught");
    assert_eq!(e.code, "script.invalid-candidate", "{e:?}");
    assert!(e.message.contains('c'), "{e:?}");
    assert!(applied.is_err());
    // A run that leaves the old problem alone and fixes nothing else is admitted.
    let (run, applied, _) = s0_on("keep", doc, "this.Block(\"c\").Name = \"C2\"", None, false);
    assert!(
        run.result.error.is_none() && run.refused.is_empty(),
        "{:?}",
        run.result.error
    );
    assert!(applied.is_ok(), "{applied:?}");
}

#[test]
fn a_candidate_view_lives_only_for_its_call() {
    let path = std::env::temp_dir().join("pw-host-s0-view.acf");
    let acf: pw_core::acf::ConceptFile = serde_json::from_str(S0_DOC).unwrap();
    let during = candidate::with(
        path.clone(),
        3,
        &acf,
        &pw_core::registry::Registry::with_core(),
        || candidate::of(&path).is_some(),
    );
    assert!(during);
    // After the call, and after the run clears it, an expired view is never reused.
    assert!(candidate::of(&path).is_none());
    candidate::clear();
    assert!(candidate::of(&path).is_none());
}

/// H1: a plugin that still registers the IDE's ACF functions (an older `acf` plugin binary).
struct OldAcf;

impl Plugin for OldAcf {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            id: "acf-graph".into(),
            version: pw_plugins::info::PluginVersion::new(1, 0, 0),
            links: Default::default(),
            api: HOST_API,
        }
    }

    fn load(&self, r: &mut Registrar) -> Result<(), String> {
        let d = |name: &str| FunctionDecl {
            name: name.into(),
            version: 1,
            description: "Old".into(),
            params: vec![],
            returns: "Text".into(),
            effects: Effects::Read,
            actions: vec![],
            shares: None,
            handle: None,
            highlights: vec![],
            output: None,
        };
        r.function(d("acf:get"), Box::new(|_, _| Ok(json!("old"))))?;
        r.function(d("acf-graph:highlight"), Box::new(|_, _| Ok(json!("mine"))))
    }
}

#[test]
fn the_acf_foundation_functions_are_the_ides_and_a_plugin_cannot_take_them() {
    let mut host = Host::builtin();
    host.load(&OldAcf);
    // The plugin's own function loads; its copy of `acf:get` is reported and ignored.
    assert!(host
        .diagnostics
        .iter()
        .any(|d| d.rule == "plugin.function-reserved" && d.message.contains("acf:get")));
    let owner = |name: &str| {
        host.functions()
            .into_iter()
            .find(|f| f.decl.name == name)
            .map(|f| f.plugin)
    };
    assert_eq!(owner("acf:get").as_deref(), Some("patchwork"));
    assert_eq!(owner("acf-graph:highlight").as_deref(), Some("acf-graph"));
    for name in crate::acf::RESERVED {
        assert_eq!(owner(name).as_deref(), Some("patchwork"), "{name}");
    }
}

#[test]
fn acf_set_with_no_plugins_edits_one_block_and_reads_back_through_the_session() {
    let dir = std::env::temp_dir().join(format!("pw-host-h1-set-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("doc.acf"),
        pw_core::encoding::import_core(S0_DOC.as_bytes()).unwrap(),
    )
    .unwrap();
    let ws = Workspace::implicit(&dir);
    let host = Host::builtin();
    let loaded = host.load_plugins(&[]);
    let dirs: Vec<PathBuf> = vec![];
    let ctx = Context {
        workspace: &ws,
        plugins: &loaded,
        plugin_dirs: &dirs,
        cwd: &dir,
        invocation: crate::Invocation::top(),
    };
    let args = |v: Value| v.as_object().unwrap().clone();
    let set = |name: &str| {
        host.call(
            "acf:set",
            &args(json!({ "file": "doc.acf", "blocks": format!(r#"{{"id":"a","type":"core.abstract","name":"{name}","links":{{"children":["c"]}}}}"#) })),
            &ctx,
        )
    };
    let first = set("A2").unwrap();
    let second = set("A3").unwrap();
    // One session for the file: the second edit is its next revision.
    assert_eq!(
        (first["revision"].as_u64(), second["revision"].as_u64()),
        (Some(1), Some(2))
    );
    let bytes = std::fs::read(dir.join("doc.acf")).unwrap();
    let saved = pw_core::encoding::read_acf(&bytes).unwrap();
    let named = |id: &str| {
        saved
            .blocks
            .iter()
            .find(|b| b.id == id)
            .unwrap()
            .name
            .clone()
    };
    assert_eq!(named("a").as_deref(), Some("A3"));
    // Only the edited block changed.
    assert_eq!(named("d").as_deref(), Some("D"));
    let got = host
        .call(
            "acf:get",
            &args(json!({ "file": "doc.acf", "key": "a" })),
            &ctx,
        )
        .unwrap();
    assert_eq!(got["block"]["name"], "A3");
    // An invalid edit is refused whole; the file and the session are unchanged.
    let bad = host.call(
        "acf:set",
        &args(json!({ "file": "doc.acf", "blocks": r#"{"id":"a","type":"core.abstract","links":{"children":["nope"]}}"# })),
        &ctx,
    );
    assert!(bad.unwrap_err().contains("would make the ACF invalid"));
    assert_eq!(std::fs::read(dir.join("doc.acf")).unwrap(), bytes);
    // A stale base is a conflict.
    let stale = host.call(
        "acf:remove",
        &args(json!({ "file": "doc.acf", "keys": "d", "base": "0000000000000000" })),
        &ctx,
    );
    assert!(stale.unwrap_err().starts_with("conflict"));
    // Each saved edit is logged beside the file (L1): the two sets, not the refused ones.
    let note = host.call(
        "acf:set",
        &args(json!({ "file": "doc.acf", "note": "D is the store", "blocks": r#"{"id":"d","type":"core.abstract","name":"Store"}"# })),
        &ctx,
    );
    assert!(note.is_ok(), "{note:?}");
    let (log, _, _) = pw_store::changes::read(&dir.join("doc.acf"), 100);
    let actors: Vec<_> = log.iter().map(|e| (&e.actor, e.note.as_deref())).collect();
    let set = pw_store::changes::Actor::Call("acf:set".into());
    assert_eq!(
        actors,
        [(&set, None), (&set, None), (&set, Some("D is the store"))]
    );
    // P1: a push names the base it pulled, and that base is compared inside the session, after
    // the session followed a change made elsewhere: a stale push is a conflict, not applied over
    // the newer file.
    let pull = host
        .call(
            "acf:pull",
            &args(json!({ "file": "doc.acf", "key": "d" })),
            &ctx,
        )
        .unwrap();
    let base = pull["base"].as_str().unwrap().to_owned();
    let acf = pw_core::encoding::read_acf(&std::fs::read(dir.join("doc.acf")).unwrap()).unwrap();
    let elsewhere = pw_core::edit::canonical(&acf)
        .replace(r#""name": "Store""#, r#""name": "Changed elsewhere""#);
    let elsewhere = pw_core::encoding::import_core(elsewhere.as_bytes()).unwrap();
    std::fs::write(dir.join("doc.acf"), &elsewhere).unwrap();
    let stale = host.call(
        "acf:push",
        &args(json!({ "file": "doc.acf", "base": base, "blocks": r#"{"id":"d","type":"core.abstract","name":"Mine"}"# })),
        &ctx,
    );
    assert!(stale.unwrap_err().starts_with("conflict"));
    assert_eq!(std::fs::read(dir.join("doc.acf")).unwrap(), elsewhere);
    crate::acf::sessions().close(&dir.join("doc.acf"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_scripts_candidate_is_what_every_acf_read_returns() {
    // The decisive S0 test (Astra): edit a candidate, then read it through the IDE's `acf:*`
    // functions as well as `patchwork:block`; both see the candidate, not the saved file.
    let body = "this.Block(\"a\").Name = \"Seen\"\njson g = acf:get(this.Path, \"a\")\nreport(g.GetString(\"/block/name\"))\njson f = acf:find(this.Path, \"Seen\")\nreport(f.Count(\"/hits\"))";
    let (run, _, after) = s0("acf-read", body, None, false);
    assert!(run.result.error.is_none(), "{:?}", run.result.error);
    assert_eq!(run.result.reports(), ["Seen", "1"]);
    // (`s0` applies the run afterwards.)
    assert_eq!(name_of(&after, "a"), Some("Seen"));
}

#[test]
fn an_apply_after_another_edit_of_the_file_is_refused_as_stale() {
    // H1: the run and `acf:set` share the file's session, so an edit between the run and its
    // Apply makes the run stale instead of being overwritten.
    let edit = |host: &Host, ctx: &Context| {
        let file = ctx.cwd.join("doc.acf").to_string_lossy().into_owned();
        let args =
            json!({ "file": file, "blocks": r#"{"id":"d","type":"core.abstract","name":"D2"}"# });
        host.call("acf:set", args.as_object().unwrap(), ctx)
            .unwrap();
    };
    let (_, applied, after) = s0_between(
        "stale",
        S0_DOC,
        "this.Block(\"a\").Name = \"A2\"",
        None,
        false,
        &edit,
    );
    let e = applied.unwrap_err();
    assert!(e.contains("revision"), "{e}");
    assert_eq!(name_of(&after, "d"), Some("D2"), "the other edit is kept");
    assert_eq!(
        name_of(&after, "a"),
        Some("A"),
        "the stale run is not applied"
    );
}

/// M1: a scratch Work Space of one root holding `arch/doc.acf` with a change log (from one
/// edit), a baseline and a binding history.
fn m1_fixture(name: &str) -> (PathBuf, Workspace) {
    let dir = std::env::temp_dir().join(format!("pw-host-m1-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("arch")).unwrap();
    std::fs::write(
        dir.join("arch/doc.acf"),
        pw_core::encoding::import_core(S0_DOC.as_bytes()).unwrap(),
    )
    .unwrap();
    let dir = dir.canonicalize().unwrap();
    std::fs::write(
        pw_store::siblings::baseline(&dir.join("arch/doc.acf")),
        r#"{"findings":[]}"#,
    )
    .unwrap();
    let ws = Workspace::implicit(&dir);
    let id = ws.acf_identity(&dir.join("arch/doc.acf"));
    let history = pw_store::siblings::binding_history(&dir, &id);
    std::fs::create_dir_all(history.parent().unwrap()).unwrap();
    std::fs::write(
        &history,
        format!(r#"{{"acf":"{id}","pack":"p","claims":"c","generation":2,"bindings":{{}}}}"#),
    )
    .unwrap();
    (dir, ws)
}

fn m1_call(dir: &Path, ws: &Workspace, name: &str, args: Value) -> Result<Value, String> {
    let host = Host::builtin();
    let loaded = host.load_plugins(&[]);
    let dirs: Vec<PathBuf> = vec![];
    let ctx = Context {
        workspace: ws,
        plugins: &loaded,
        plugin_dirs: &dirs,
        cwd: dir,
        invocation: crate::Invocation::top(),
    };
    host.call(name, args.as_object().unwrap(), &ctx)
}

#[test]
fn a_moved_acf_takes_everything_kept_about_it() {
    let (dir, ws) = m1_fixture("move");
    let (from, to) = (dir.join("arch/doc.acf"), dir.join("maps/plugins.acf"));
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    // One edit, so the file has a change log.
    m1_call(&dir, &ws, "acf:set", json!({ "file": "arch/doc.acf", "blocks": r#"{"id":"d","type":"core.abstract","name":"D2"}"# }))
        .unwrap();
    // And a receipt, so the durable outcomes move with it too.
    pw_store::siblings::append_receipt(&from, &json!({ "kind": "closed" })).unwrap();
    let old_history = pw_store::siblings::binding_history(&dir, &ws.acf_identity(&from));
    let out = m1_call(
        &dir,
        &ws,
        "acf:move",
        json!({ "file": "arch/doc.acf", "to": "maps/plugins.acf", "note": "only the plugin system" }),
    )
    .unwrap();
    assert!(to.is_file() && !from.exists(), "{out}");
    for (a, b) in pw_store::siblings::beside(&from)
        .into_iter()
        .zip(pw_store::siblings::beside(&to))
    {
        assert!(!a.exists(), "{} left behind", a.display());
        if a.ends_with("doc.changes.old.jsonl") {
            continue;
        }
        assert!(b.exists(), "{} not carried", b.display());
    }
    // The history is rekeyed to the new identity; the old one is gone.
    let new_id = ws.acf_identity(&to);
    let history = pw_store::siblings::binding_history(&dir, &new_id);
    let h: Value = serde_json::from_str(&std::fs::read_to_string(&history).unwrap()).unwrap();
    assert_eq!(
        (h["acf"].as_str(), h["generation"].as_u64()),
        (Some(new_id.as_str()), Some(2))
    );
    assert!(!old_history.exists());
    // The log, now beside the new path, records the edit, the intent and the move.
    let (log, _, _) = pw_store::changes::read(&to, 100);
    let moves: Vec<bool> = log
        .iter()
        .flat_map(|e| &e.changes)
        .filter_map(|c| match c {
            pw_store::changes::Change::Moved { done, .. } => Some(*done),
            _ => None,
        })
        .collect();
    assert_eq!(moves, [false, true]);
    assert_eq!(
        log.last().unwrap().note.as_deref(),
        Some("only the plugin system")
    );
    assert!(!dir.join("arch/.doc.acf.patchwork-move").exists());
    // Nothing may be moved onto something that exists.
    std::fs::write(
        dir.join("arch/doc.acf"),
        pw_core::encoding::import_core(S0_DOC.as_bytes()).unwrap(),
    )
    .unwrap();
    let e = m1_call(
        &dir,
        &ws,
        "acf:move",
        json!({ "file": "arch/doc.acf", "to": "maps/plugins.acf" }),
    )
    .unwrap_err();
    assert!(e.contains("already exists"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_interrupted_move_is_finished_by_the_next_edit() {
    let (dir, ws) = m1_fixture("interrupted");
    let (from, to) = (dir.join("arch/doc.acf"), dir.join("arch/renamed.acf"));
    // As if a move stopped after its plans and the baseline: the ACF has not moved yet.
    let plan = json!({ "from": from, "to": to }).to_string();
    std::fs::write(dir.join("arch/.doc.acf.patchwork-move"), &plan).unwrap();
    std::fs::write(dir.join("arch/.renamed.acf.patchwork-move"), &plan).unwrap();
    std::fs::rename(
        pw_store::siblings::baseline(&from),
        pw_store::siblings::baseline(&to),
    )
    .unwrap();
    // A read says so instead of reading a half-moved file.
    let e = m1_call(
        &dir,
        &ws,
        "acf:get",
        json!({ "file": "arch/doc.acf", "key": "a" }),
    )
    .unwrap_err();
    assert!(e.contains("move of this file is unfinished"), "{e}");
    // An edit at the new path finishes the move first, then applies.
    m1_call(&dir, &ws, "acf:set", json!({ "file": "arch/renamed.acf", "blocks": r#"{"id":"d","type":"core.abstract","name":"After"}"# }))
        .unwrap();
    assert!(to.is_file() && !from.exists());
    assert!(!dir.join("arch/.doc.acf.patchwork-move").exists());
    assert!(!dir.join("arch/.renamed.acf.patchwork-move").exists());
    let history = pw_store::siblings::binding_history(&dir, &ws.acf_identity(&to));
    assert!(history.exists());
    let (log, _, _) = pw_store::changes::read(&to, 100);
    assert!(log
        .iter()
        .any(|e| e.note.as_deref() == Some("finished an interrupted move")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_copied_acf_starts_its_own_history_from_the_original() {
    let (dir, ws) = m1_fixture("copy");
    let (from, to) = (dir.join("arch/doc.acf"), dir.join("arch/doc-plugins.acf"));
    m1_call(&dir, &ws, "acf:set", json!({ "file": "arch/doc.acf", "blocks": r#"{"id":"d","type":"core.abstract","name":"D2"}"# }))
        .unwrap();
    m1_call(
        &dir,
        &ws,
        "acf:copy",
        json!({ "file": "arch/doc.acf", "to": "arch/doc-plugins.acf" }),
    )
    .unwrap();
    // The original keeps everything; the copy has its own of each.
    assert_eq!(std::fs::read(&from).unwrap(), std::fs::read(&to).unwrap());
    assert!(
        pw_store::siblings::baseline(&to).exists() && pw_store::siblings::baseline(&from).exists()
    );
    let (orig, _, _) = pw_store::changes::read(&from, 100);
    let (copy, _, _) = pw_store::changes::read(&to, 100);
    assert_eq!(orig.len(), 1);
    assert_eq!(
        copy.len(),
        1,
        "the copy's log starts with where it came from"
    );
    assert!(matches!(
        &copy[0].changes[..],
        [pw_store::changes::Change::Copied { from }] if from.ends_with("arch/doc.acf")
    ));
    let id = ws.acf_identity(&to);
    let h: Value = serde_json::from_str(
        &std::fs::read_to_string(pw_store::siblings::binding_history(&dir, &id)).unwrap(),
    )
    .unwrap();
    assert_eq!(h["acf"].as_str(), Some(id.as_str()));
    assert!(pw_store::siblings::binding_history(&dir, &ws.acf_identity(&from)).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A built-in function refused at registration takes every function after it with it, silently
/// (`influence:supersede` and `acf:tags` each did): the built-ins load clean, or the gate says so.
#[test]
fn the_builtin_plugins_register_every_function() {
    let host = Host::builtin();
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
}

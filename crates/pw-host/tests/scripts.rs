//! Scripts through the host: the registered functions a CLI, an agent and a gate call, on a real
//! Work Space with a plugin. Consent is in the data folder, so this binary has its own.
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::OnceLock;

use pw_host::scripts::{self, RunOn};
use pw_host::{Args, Context, Failure, Host};
use pw_store::workspace::Workspace;
use serde_json::{json, Value};

/// Tests that read or write the consent store take turns: it's one file for this binary.
fn consent() -> std::sync::MutexGuard<'static, ()> {
    static STORE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    STORE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tests that touch the outputs folder take turns.
static OUTPUTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

const ACF: &str = r#"{"schemaVersion":1,"roots":["a"],"blocks":[{"id":"a","type":"core.abstract","name":"A"},{"id":"b","type":"core.abstract","name":"B"}]}"#;

fn data() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("pw-host-scripts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        // Set once, before anything reads it; this binary's tests share one data folder.
        std::env::set_var("PW_DATA_DIR", &d);
        d
    })
}

/// A Work Space in its own folder, with a plugin whose actions are `(id, scope, execute, source)`
/// beside a function library.
struct Space {
    dir: PathBuf,
    plugins: Vec<PathBuf>,
    ws: Workspace,
}

impl Space {
    fn new(name: &str, actions: &[(&str, &str, bool, &str)], lib: &str) -> Space {
        let dir = data().join(name);
        let folder = dir.join("plugins/test-scripts");
        std::fs::create_dir_all(folder.join("scripts")).unwrap();
        std::fs::write(folder.join("scripts/lib.pws"), lib).unwrap();
        let declared: Vec<Value> = actions
            .iter()
            .map(|(id, scope, execute, source)| {
                let file = format!("scripts/{id}.pws");
                std::fs::write(folder.join(&file), source).unwrap();
                json!({ "id": id, "title": id, "source": file, "scope": scope,
                        "blockTypes": ["All"], "execute": execute })
            })
            .collect();
        let manifest = json!({
            "manifestVersion": 1, "id": "test-scripts", "title": "Test", "version": "0.1.0",
            "description": "Scripts for this test.",
            "components": [{ "kind": "scripts", "id": "core", "title": "Core",
                             "functions": ["scripts/lib.pws"], "actions": declared }]
        });
        std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
        let acf = pw_core::encoding::import_core(ACF.as_bytes()).unwrap();
        std::fs::write(dir.join("doc.acf"), &acf).unwrap();
        std::fs::write(dir.join("other.acf"), &acf).unwrap();
        Space {
            plugins: vec![dir.join("plugins")],
            ws: Workspace::implicit(&dir),
            dir,
        }
    }

    fn call(&self, function: &str, args: Value) -> Result<Value, Failure> {
        let host = Host::with_plugins(&self.plugins);
        let loaded = host.load_plugins(&self.plugins);
        assert!(
            loaded.diagnostics.is_empty() || !self.plugins.is_empty(),
            "{:?}",
            loaded.diagnostics
        );
        let ctx = Context {
            workspace: &self.ws,
            plugins: &loaded,
            plugin_dirs: &self.plugins,
            cwd: &self.dir,
            invocation: pw_host::Invocation::top(),
        };
        let args: Args = args.as_object().cloned().unwrap();
        host.attempt(function, &args, &ctx)
    }

    /// Gives the plugin's component these event handlers.
    fn listen(&self, handlers: Value) {
        let path = self.dir.join("plugins/test-scripts/plugin.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        manifest["components"][0]["handlers"] = handlers;
        std::fs::write(path, manifest.to_string()).unwrap();
    }

    /// Dispatches `core:script.finished`, as the desktop does.
    fn dispatch(&self, outcome: &str) -> pw_host::events::Dispatch {
        let host = Host::with_plugins(&self.plugins);
        let loaded = host.load_plugins(&self.plugins);
        let scripts = scripts::load(&loaded, &host, None);
        assert!(
            scripts.catalogue.problems.is_empty(),
            "{:?}",
            scripts.catalogue.problems
        );
        let ctx = Context {
            workspace: &self.ws,
            plugins: &loaded,
            plugin_dirs: &self.plugins,
            cwd: &self.dir,
            invocation: pw_host::Invocation::top(),
        };
        let args = json!({ "script": "x", "outcome": outcome });
        let args: Args = args.as_object().cloned().unwrap();
        pw_host::events::dispatch(&host, &scripts, "core:script.finished", &args, &ctx).unwrap()
    }

    /// Records the user's decision, as `patchwork scripts allow` does.
    fn allow(&self, action: &str) {
        let host = Host::with_plugins(&self.plugins);
        let loaded = host.load_plugins(&self.plugins);
        pw_host::scripts::decide(&loaded, &host, action, true, "user:test").unwrap();
    }
}

#[test]
fn only_a_declared_pass_exits_zero_and_the_run_stays_readable() {
    let s = Space::new(
        "outcome",
        &[
            (
                "good",
                "file",
                false,
                "Scope File\nreport(\"ok\")\npass()\nend",
            ),
            (
                "none",
                "file",
                false,
                "Scope File\nreport(\"all good\")\nend",
            ),
            (
                "bad",
                "file",
                false,
                "Scope File\nerror(\"broken\")\npass()\nend",
            ),
            ("stop", "file", false, "Scope File\nfail(\"stop\")\nend"),
        ],
        "Scope Function nothing\nend",
    );
    let run = |id: &str| {
        s.call(
            "patchwork:script_run",
            json!({ "script": format!("test-scripts:{id}"), "files": ["doc.acf"] }),
        )
    };
    let v = run("good").unwrap();
    assert_eq!(v["outcome"], "passed");
    assert_eq!(v["documents"][0]["reports"][0], "ok");
    for (id, word) in [
        ("none", "inconclusive"),
        ("bad", "failed"),
        ("stop", "failed"),
    ] {
        let f = run(id).unwrap_err();
        assert_eq!(f.code, "script.outcome");
        let result = f.result.expect("the run's result stays readable");
        assert_eq!(result["outcome"], word, "{id}");
    }
}

#[test]
fn a_runs_path_reaches_a_function_as_its_candidate() {
    let source = concat!(
        "Scope File\n",
        "block b = this.NewBlock(\"core.abstract\", \"added\")\n",
        "json info = acf:info(this.Path)\n",
        "report(info.GetInt(\"/blocks\"))\n",
        "pass()\n",
        "end"
    );
    let s = Space::new(
        "path",
        &[("info", "file", false, source)],
        "Scope Function n\nend",
    );
    // Adding a block needs `structural`, so the run fails after the read this test is about.
    let v = s
        .call(
            "patchwork:script_run",
            json!({ "script": "test-scripts:info", "files": ["doc.acf"] }),
        )
        .unwrap_err()
        .result
        .unwrap();
    assert_eq!(v["documents"][0]["reports"][0], "3", "{v}");
}

#[test]
fn execution_is_allowed_by_the_bytes_of_the_whole_source() {
    let _store = consent();
    let script = "Scope Run\nhelper()\npass()\nend";
    let s = Space::new(
        "consent",
        &[("gate", "run", true, script)],
        "Scope Function helper\nend",
    );
    let run = || {
        s.call(
            "patchwork:script_run",
            json!({ "script": "test-scripts:gate" }),
        )
    };
    assert_eq!(run().unwrap_err().code, "script.execute-undecided");
    // A preview runs nothing, so it needs nobody's consent.
    let preview = s.call(
        "patchwork:script_preview",
        json!({ "script": "test-scripts:gate" }),
    );
    assert_eq!(preview.unwrap()["outcome"], "passed");
    s.allow("test-scripts:gate");
    assert_eq!(run().unwrap()["outcome"], "passed");
    // Changing a helper is undecided again, though the script's own bytes didn't change.
    let lib = s.dir.join("plugins/test-scripts/scripts/lib.pws");
    std::fs::write(lib, "Scope Function helper\nint x = 1\nend").unwrap();
    assert_eq!(run().unwrap_err().code, "script.execute-undecided");
}

#[test]
fn a_form_fills_a_configure_scripts_inputs_so_a_headless_run_must() {
    let source = concat!(
        "Input string Label = \"\"\n",
        "Scope Configure\n",
        "set(Label, \"x\")\n",
        "end\n",
        "Scope File\n",
        "pass()\n",
        "end"
    );
    let s = Space::new(
        "form",
        &[("c", "file", false, source)],
        "Scope Function n\nend",
    );
    let f = s
        .call(
            "patchwork:script_run",
            json!({ "script": "test-scripts:c", "files": ["doc.acf"] }),
        )
        .unwrap_err();
    assert_eq!(f.code, "script.form-required", "{}", f.message);
    let given = s.call(
        "patchwork:script_run",
        json!({ "script": "test-scripts:c", "files": ["doc.acf"], "args": "{\"Label\":\"y\"}" }),
    );
    assert_eq!(given.unwrap()["outcome"], "passed");
}

#[test]
fn a_preview_says_what_would_change_and_writes_nothing() {
    let source = "Scope File\nthis.Block(\"a\").Name = \"renamed\"\npass()\nend";
    let s = Space::new(
        "preview",
        &[("r", "file", false, source)],
        "Scope Function n\nend",
    );
    let before = std::fs::read(s.dir.join("doc.acf")).unwrap();
    let v = s
        .call(
            "patchwork:script_preview",
            json!({ "script": "test-scripts:r", "files": ["doc.acf"] }),
        )
        .unwrap();
    let change = &v["documents"][0]["changes"]["blocks"][0];
    assert_eq!(change["key"], "a");
    assert_eq!(change["before"]["name"], "A");
    assert_eq!(change["after"]["name"], "renamed");
    assert_eq!(std::fs::read(s.dir.join("doc.acf")).unwrap(), before);
}

#[test]
fn a_run_is_a_console_session_an_agent_can_read() {
    let source = "Scope File\nwarn(\"careful\")\nerror(\"broken\")\nend";
    let s = Space::new(
        "console",
        &[("c", "file", false, source)],
        "Scope Function n\nend",
    );
    let _ = s.call(
        "patchwork:script_run",
        json!({ "script": "test-scripts:c", "files": ["doc.acf"] }),
    );
    let list = s.call("console:list", json!({})).unwrap();
    let id = list["sessions"][0]["id"].as_str().unwrap().to_owned();
    let read = s.call("console:read", json!({ "id": id })).unwrap();
    let text = read.to_string();
    assert!(
        text.contains("careful") && text.contains("broken"),
        "{text}"
    );
    assert!(text.contains("outcome: failed"), "{text}");
}

#[test]
fn file_jobs_run_on_the_real_host_in_captured_order_and_apply_stops_at_cancel() {
    let source = "Scope File\nthis.Block(\"b\").Name = \"edited\"\nreport(this.Path)\npass()\nend";
    let s = Space::new(
        "apply",
        &[("e", "file", false, source)],
        "Scope Function n\nend",
    );
    let host = Host::with_plugins(&s.plugins);
    let loaded = host.load_plugins(&s.plugins);
    let found = scripts::load(&loaded, &host, None);
    let ctx = Context {
        workspace: &s.ws,
        plugins: &loaded,
        plugin_dirs: &s.plugins,
        cwd: &s.dir,
        invocation: pw_host::Invocation::top(),
    };
    let functions = scripts::HostFunctions {
        host: &host,
        ctx: Some(&ctx),
    };
    let env = pw_script::Env {
        registry: &loaded.registry,
        functions: &functions,
        namespace: &found.namespace,
        execute: false,
    };
    let args = pw_script::bind_arguments(source, "{}", &env).unwrap();
    let limits = pw_script::Limits::default();
    let cancel = AtomicBool::new(false);
    let (doc, other) = (s.dir.join("doc.acf"), s.dir.join("other.acf"));
    let mut options = pw_script::Options::new(&limits, &cancel);
    options.jobs = 2;
    let batch = scripts::run_documents(
        source,
        &args,
        vec![
            RunOn::File {
                path: &doc,
                selected: &[],
            },
            RunOn::File {
                path: &other,
                selected: &[],
            },
        ],
        &env,
        &loaded,
        &s.ws,
        options,
        false,
    );
    assert_eq!(batch.outcome, pw_script::Outcome::Passed);
    let mut runs: Vec<_> = batch.documents.into_iter().map(Result::unwrap).collect();
    assert!(runs[0].result.reports()[0].ends_with("doc.acf"));
    assert!(runs[1].result.reports()[0].ends_with("other.acf"));
    // Cancelled once the first document committed: it stays, and the second isn't touched.
    let (first, rest) = runs.split_at_mut(1);
    assert!(scripts::apply_all(first, &s.ws, &loaded, &cancel)[0].is_ok());
    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let later = scripts::apply_all(rest, &s.ws, &loaded, &cancel);
    assert!(later[0].as_ref().unwrap_err().contains("cancelled"));
    let projected = |p: &std::path::Path| {
        pw_core::edit::canonical(&pw_core::encoding::read_acf(&std::fs::read(p).unwrap()).unwrap())
    };
    assert!(projected(&doc).contains("edited"));
    assert!(!projected(&other).contains("edited"));
}

#[test]
fn an_output_never_replaces_a_file() {
    let dir = data().join("kept");
    let doc = pw_script::EmittedDocument {
        name: "a.acf".into(),
        acf: pw_script::vm::scratch(),
    };
    let (first, _) = scripts::keep_outputs(std::slice::from_ref(&doc), &dir);
    let (second, _) = scripts::keep_outputs(std::slice::from_ref(&doc), &dir);
    assert_ne!(first, second);
    assert!(second[0].ends_with("a-1.acf"));
}

#[test]
fn a_saved_function_joins_the_namespace() {
    let s = Space::new(
        "saved",
        &[(
            "uses",
            "file",
            false,
            "Scope File\nsavedhelper()\npass()\nend",
        )],
        "Scope Function n\nend",
    );
    let saved = pw_store::prefs::data_dir().join("scripts");
    std::fs::create_dir_all(&saved).unwrap();
    let id = pw_script::catalogue::new_saved_id(&saved);
    let source = "Scope Function savedhelper\nend";
    pw_script::catalogue::save_copy(&saved, &id, "Helper", None, source, None, None).unwrap();
    let v = s.call(
        "patchwork:script_run",
        json!({ "script": "test-scripts:uses", "files": ["doc.acf"] }),
    );
    assert_eq!(v.unwrap()["outcome"], "passed");
}

#[test]
fn events_call_their_handlers_by_priority_filter_and_stop_when_asked() {
    let lib = concat!(
        "Input string outcome
",
        "Scope Function first returns string
",
        "return \"saw \" + outcome
",
        "end
"
    );
    let s = Space::new("events", &[], lib);
    let plugin = s.dir.join("plugins/test-scripts/scripts");
    std::fs::write(
        plugin.join("stop.pws"),
        "Scope Function stop returns bool
return true
end",
    )
    .unwrap();
    std::fs::write(
        plugin.join("boom.pws"),
        "Scope Function boom
fail(\"no\")
end",
    )
    .unwrap();
    std::fs::write(
        plugin.join("never.pws"),
        "Scope Function never
end",
    )
    .unwrap();
    let path = s.dir.join("plugins/test-scripts/plugin.json");
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["components"][0]["functions"] = json!([
        "scripts/lib.pws",
        "scripts/stop.pws",
        "scripts/boom.pws",
        "scripts/never.pws"
    ]);
    std::fs::write(&path, manifest.to_string()).unwrap();
    s.listen(json!([
        { "event": "core:script.finished", "function": "never", "priority": 1 },
        { "event": "core:script.finished", "function": "stop", "priority": 5 },
        { "event": "core:script.finished", "function": "first", "priority": 9,
          "filters": { "outcome": "failed" } },
        { "event": "core:script.finished", "function": "boom", "priority": 7 },
    ]));
    let d = s.dispatch("failed");
    let order: Vec<&str> = d.handlers.iter().map(|h| h.function.as_str()).collect();
    assert_eq!(order, ["first", "boom", "stop"]);
    assert_eq!(d.handlers[0].result, Some(json!("saw failed")));
    // A failing handler is reported, and the ones after it still run.
    assert!(d.handlers[1].error.is_some());
    assert!(d.stopped);
    // A filter that doesn't match leaves its handler out.
    let d = s.dispatch("passed");
    assert_eq!(d.handlers[0].function, "boom");
    let listed = s.call("patchwork:events", json!({})).unwrap();
    assert!(listed.to_string().contains("core:selection.changed"));
    assert_eq!(listed["handlers"].as_array().unwrap().len(), 4);
    // The core's events aren't anyone else's to raise.
    let raised = s.call(
        "patchwork:event_dispatch",
        json!({ "event": "core:script.finished" }),
    );
    assert!(raised.is_err());
}

#[test]
fn an_unattended_run_needs_a_committed_approval_and_nothing_else_grants_it() {
    let _store = consent();
    let script = "Scope Run\npass()\nend";
    let s = Space::new(
        "approval",
        &[("gate", "run", true, script)],
        "Scope Function n\nend",
    );
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&s.dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "start"]);
    let run = || {
        s.call(
            "patchwork:script_run",
            json!({ "script": "test-scripts:gate" }),
        )
    };
    let host = Host::with_plugins(&s.plugins);
    let loaded = host.load_plugins(&s.plugins);
    let id = "test-scripts:gate";
    let refused = scripts::record_approval(&loaded, &host, &s.ws, id, "claude-opus-5-5");
    assert!(refused.unwrap_err().contains("person"));
    let record = scripts::record_approval(&loaded, &host, &s.ws, id, "user:someone").unwrap();
    // In the working folder only, it grants nothing.
    assert_eq!(run().unwrap_err().code, "script.execute-undecided");
    git(&["add", record.to_str().unwrap()]);
    git(&["commit", "-q", "-m", "approve"]);
    assert_eq!(run().unwrap()["outcome"], "passed");
    // A changed script is undecided again, whatever the record says.
    let file = s.dir.join("plugins/test-scripts/scripts/gate.pws");
    std::fs::write(file, "Scope Run\nreport(\"x\")\npass()\nend").unwrap();
    assert_eq!(run().unwrap_err().code, "script.execute-undecided");
}

#[test]
fn an_execute_job_has_nothing_to_apply() {
    let _store = consent();
    let edit = "Scope File\nthis.Block(\"a\").Name = \"x\"\npass()\nend";
    let s = Space::new(
        "evidence",
        &[("e", "file", true, edit)],
        "Scope Function n\nend",
    );
    s.allow("test-scripts:e");
    let f = s
        .call(
            "patchwork:script_run",
            json!({ "script": "test-scripts:e", "files": ["doc.acf"], "apply": true }),
        )
        .unwrap_err();
    let result = f.result.unwrap();
    assert_eq!(
        result["documents"][0]["refused"][0]["rule"],
        "script.execute-edit"
    );
    assert_eq!(result["documents"][0]["applied"], false);
}

#[test]
fn a_preview_at_block_scope_lists_what_the_selection_reaches() {
    let source = "Scope Block\npass()\nend";
    let s = Space::new(
        "reach",
        &[("b", "block", false, source)],
        "Scope Function n\nend",
    );
    let v = s
        .call(
            "patchwork:script_preview",
            json!({ "script": "test-scripts:b", "files": ["doc.acf"], "select": ["b"] }),
        )
        .unwrap();
    assert_eq!(v["documents"][0]["reaches"], json!(["b"]));
}

#[test]
fn a_write_function_is_no_handler_and_a_handler_cant_write() {
    let s = Space::new("handler-write", &[], "Scope Function n\nend");
    s.listen(json!([
        { "event": "core:script.finished", "function": "patchwork:script_run" },
    ]));
    let host = Host::with_plugins(&s.plugins);
    let loaded = host.load_plugins(&s.plugins);
    let found = scripts::load(&loaded, &host, None);
    assert!(found.catalogue.handlers.is_empty());
    assert!(found.catalogue.problems[0]
        .message
        .contains("changes nothing"));
    // And the call itself is refused, whatever a load let through.
    let ctx = Context {
        workspace: &s.ws,
        plugins: &loaded,
        plugin_dirs: &s.plugins,
        cwd: &s.dir,
        invocation: pw_host::Invocation::top()
            .handlers(std::time::Duration::from_secs(1))
            .unwrap(),
    };
    let args: Args = json!({ "script": "x" }).as_object().cloned().unwrap();
    let f = host
        .attempt("patchwork:script_run", &args, &ctx)
        .unwrap_err();
    assert_eq!(f.code, "capability.missing");
}

#[test]
fn a_nested_dispatch_spends_its_callers_budget_and_stops() {
    let invocation = pw_host::Invocation::top();
    let time = std::time::Duration::from_secs(1);
    let mut level = invocation.handlers(time).unwrap();
    for _ in 1..pw_host::MAX_DISPATCH_DEPTH {
        level = level.handlers(time).unwrap();
    }
    assert!(level.handlers(time).is_err());
    level.spend_handler_steps(10);
    assert_eq!(invocation.handler_steps(), pw_host::MAX_HANDLER_STEPS - 10);
}

#[test]
fn a_handler_keeps_its_console_and_a_failed_one_cant_stop_a_dispatch() {
    let lib =
        "Scope Function loud returns bool\nwarn(\"careful\")\nerror(\"broken\")\nreturn true\nend";
    let s = Space::new("handler-console", &[], lib);
    let next = s.dir.join("plugins/test-scripts/scripts/next.pws");
    std::fs::write(next, "Scope Function next\nend").unwrap();
    let path = s.dir.join("plugins/test-scripts/plugin.json");
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["components"][0]["functions"] = json!(["scripts/lib.pws", "scripts/next.pws"]);
    std::fs::write(&path, manifest.to_string()).unwrap();
    s.listen(json!([
        { "event": "core:script.finished", "function": "loud", "priority": 5 },
        { "event": "core:script.finished", "function": "next", "priority": 1 },
    ]));
    let d = s.dispatch("failed");
    assert_eq!(d.handlers.len(), 2);
    assert!(!d.stopped);
    assert_eq!(d.handlers[0].messages.len(), 2);
    assert_eq!(d.handlers[0].counts.errors, 1);
    assert!(d.handlers[0].failed());
}

#[test]
fn undo_keeps_a_save_another_writer_made_after_the_commit() {
    let source = "Scope File\nthis.Block(\"b\").Name = \"edited\"\npass()\nend";
    let s = Space::new(
        "receipt",
        &[("e", "file", false, source)],
        "Scope Function n\nend",
    );
    let host = Host::with_plugins(&s.plugins);
    let loaded = host.load_plugins(&s.plugins);
    let found = scripts::load(&loaded, &host, None);
    let ctx = Context {
        workspace: &s.ws,
        plugins: &loaded,
        plugin_dirs: &s.plugins,
        cwd: &s.dir,
        invocation: pw_host::Invocation::top(),
    };
    let functions = scripts::HostFunctions {
        host: &host,
        ctx: Some(&ctx),
    };
    let env = pw_script::Env {
        registry: &loaded.registry,
        functions: &functions,
        namespace: &found.namespace,
        execute: false,
    };
    let args = pw_script::bind_arguments(source, "{}", &env).unwrap();
    let cancel = AtomicBool::new(false);
    let doc = s.dir.join("doc.acf");
    let before = std::fs::read(&doc).unwrap();
    let on = RunOn::File {
        path: &doc,
        selected: &[],
    };
    let limits = pw_script::Limits::default();
    let mut run = scripts::run_document(
        source, &args, on, &env, &loaded, &s.ws, &limits, &cancel, false,
    )
    .unwrap();
    let receipt = scripts::apply(&mut run, &s.ws, &loaded).unwrap();
    assert_eq!(receipt.prior, before);
    assert_eq!(receipt.written, std::fs::read(&doc).unwrap());
    // Someone else saves. The receipt still names what the run wrote, so Undo refuses.
    let theirs = ACF.replace("\"B\"", "\"theirs\"");
    std::fs::write(
        &doc,
        pw_core::encoding::import_core(theirs.as_bytes()).unwrap(),
    )
    .unwrap();
    let undone = scripts::undo(&s.ws, &doc, &receipt.prior, &receipt.written);
    assert!(undone.unwrap_err().contains("changed after the run"));
    let now = pw_core::encoding::read_acf(&std::fs::read(&doc).unwrap()).unwrap();
    assert!(pw_core::edit::canonical(&now).contains("theirs"));
}

#[test]
fn outputs_that_cant_be_kept_mean_the_run_didnt_pass_and_saved_ones_are_named() {
    let source = "Scope Run\nemit(this, \"out\")\npass()\nend";
    let s = Space::new(
        "outputs-fail",
        &[("o", "run", false, source)],
        "Scope Function n\nend",
    );
    // A file where the outputs folder belongs.
    let outputs = pw_store::prefs::data_dir().join("outputs");
    let _ = std::fs::remove_dir_all(&outputs);
    let held = OUTPUTS.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::write(&outputs, "not a folder").unwrap();
    let run = s.call(
        "patchwork:script_run",
        json!({ "script": "test-scripts:o" }),
    );
    std::fs::remove_file(&outputs).unwrap();
    drop(held);
    let f = run.unwrap_err();
    assert_eq!(f.code, "script.outcome");
    assert_eq!(f.result.unwrap()["outcome"], "crashed");
}

#[test]
fn too_many_files_are_refused_before_anything_runs() {
    let s = Space::new(
        "many-files",
        &[("f", "file", false, "Scope File\npass()\nend")],
        "Scope Function n\nend",
    );
    let files: Vec<String> = (0..10_001).map(|i| format!("{i}.acf")).collect();
    let f = s
        .call(
            "patchwork:script_run",
            json!({ "script": "test-scripts:f", "files": files }),
        )
        .unwrap_err();
    assert_eq!(f.code, "script.too-many-files");
}

#[test]
fn an_edit_applied_without_a_verdict_says_both() {
    let source = "Scope File\nthis.Block(\"b\").Name = \"edited\"\nend";
    let s = Space::new(
        "applied",
        &[("e", "file", false, source)],
        "Scope Function n\nend",
    );
    let f = s
        .call(
            "patchwork:script_run",
            json!({ "script": "test-scripts:e", "files": ["doc.acf"], "apply": true }),
        )
        .unwrap_err();
    assert!(f.message.contains("inconclusive") && f.message.contains("1 document"));
    let result = f.result.unwrap();
    assert_eq!(result["applied"], 1);
    assert_eq!(result["outcome"], "inconclusive");
}

#[test]
fn execute_needs_the_callers_capability_as_well_as_the_users_consent() {
    let _store = consent();
    let s = Space::new(
        "capability",
        &[("g", "run", true, "Scope Run\npass()\nend")],
        "Scope Function n\nend",
    );
    s.allow("test-scripts:g");
    let host = Host::with_plugins(&s.plugins);
    let loaded = host.load_plugins(&s.plugins);
    let edit = [pw_host::Capability::Navigation, pw_host::Capability::Edit];
    let ctx = Context {
        workspace: &s.ws,
        plugins: &loaded,
        plugin_dirs: &s.plugins,
        cwd: &s.dir,
        invocation: pw_host::Invocation::top().with_capabilities(&edit),
    };
    let args: Args = json!({ "script": "test-scripts:g" })
        .as_object()
        .cloned()
        .unwrap();
    let f = host
        .attempt("patchwork:script_run", &args, &ctx)
        .unwrap_err();
    assert_eq!(f.code, "capability.missing");
}

#[test]
fn only_a_person_can_allow_an_action_and_anyone_can_refuse_one() {
    let _store = consent();
    let s = Space::new(
        "policy",
        &[("denied", "run", true, "Scope Run\npass()\nend")],
        "Scope Function n\nend",
    );
    let host = Host::with_plugins(&s.plugins);
    let loaded = host.load_plugins(&s.plugins);
    let id = "test-scripts:denied";
    assert!(scripts::decide(&loaded, &host, id, true, "claude-opus-5-5").is_err());
    assert!(scripts::decide(&loaded, &host, id, false, "claude-opus-5-5").is_ok());
}

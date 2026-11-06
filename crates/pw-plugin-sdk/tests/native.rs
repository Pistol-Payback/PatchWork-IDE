//! Native plugins end to end (ADR 0017): the probe library (`pw-native-probe`) is built, placed
//! in a plugin folder, refused until the user allows its exact bytes, then loaded — its
//! function answering through the host and its render plugin talking to the core both ways.

use std::path::{Path, PathBuf};
use std::process::Command;

use pw_host::Host;
use pw_render::{FileFacts, Push, Rail, RenderCore};
use serde_json::json;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Build the probe library and return it.
fn build_probe() -> PathBuf {
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map(|t| if t.is_absolute() { t } else { repo().join(t) })
        .unwrap_or_else(|| repo().join("target"));
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let ok = Command::new(cargo)
        .current_dir(repo())
        .env("CARGO_TARGET_DIR", &target)
        .args(["build", "-q", "--locked", "-p", "pw-native-probe"])
        .status()
        .expect("cargo")
        .success();
    assert!(ok, "the probe library builds");
    target.join("debug").join(format!(
        "{}pw_native_probe{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ))
}

#[derive(Default)]
struct Core {
    selected: Vec<String>,
    status: Option<String>,
}

impl RenderCore for Core {
    fn toggle_select(&mut self, id: &str) {
        self.selected.push(format!("+{id}"));
    }
    fn select(&mut self, id: &str) {
        self.selected.push(id.to_owned());
    }
    fn open(&mut self, _: &Path) {}
    fn request_redraw(&mut self) {}
    fn set_status(&mut self, text: &str) {
        self.status = Some(text.to_owned());
    }
    fn report(&mut self, _: pw_render::Problem) {}
    fn call(&self, name: &str, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        match name {
            "echo" => Ok(args.clone()),
            _ => Err(format!("no `{name}`")),
        }
    }
    fn file_facts(&self, path: &Path) -> Option<FileFacts> {
        Some(FileFacts {
            path: path.to_path_buf(),
            group: None,
            root: None,
            rel: Some("a.probe".into()),
            read_only: false,
            owner: None,
            bytes: 3,
            lines: Some(1),
            views: vec![],
            active_view: "probe-graph@1".into(),
        })
    }
}

#[test]
fn a_native_plugin_loads_only_once_allowed_and_works_both_ways() {
    let lib = build_probe();
    let tmp = std::env::temp_dir().join(format!("pw-native-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let plugins = tmp.join("plugins");
    let probe = plugins.join("probe");
    std::fs::create_dir_all(probe.join("bin")).unwrap();
    std::fs::write(
        probe.join("plugin.json"),
        json!({ "manifestVersion": 1, "id": "probe", "title": "Probe", "version": "1.0.0",
                "components": [{ "kind": "native", "id": "code", "title": "Probe code",
                                 "library": "bin/pw_native_probe" }] })
        .to_string(),
    )
    .unwrap();
    let placed = probe.join("bin").join(lib.file_name().unwrap());
    std::fs::copy(&lib, &placed).unwrap();
    // The user's decisions and the library cache live here for this test.
    std::env::set_var("PW_DATA_DIR", tmp.join("user"));
    let dirs = vec![plugins.clone()];

    // Not decided: nothing loads; it waits for the user.
    let host = Host::with_plugins(&dirs);
    assert_eq!(host.natives()[0].state, "pending");
    assert!(host.render_plugin("probe-graph@1").is_none());
    assert!(host
        .diagnostics
        .iter()
        .any(|d| d.rule == "plugin.native-unconfirmed"));

    // Denied: refused.
    Host::decide("probe", false, &dirs).unwrap();
    assert_eq!(Host::with_plugins(&dirs).natives()[0].state, "denied");

    // Allowed: it loads and registers through the same calls as a built-in.
    Host::decide("probe", true, &dirs).unwrap();
    let host = Host::with_plugins(&dirs);
    assert_eq!(host.natives()[0].state, "loaded", "{:?}", host.natives());
    assert!(host.plugins().iter().any(|p| p.id == "probe"));
    let ws = pw_store::workspace::Workspace::implicit(&tmp);
    let loaded = host.load_plugins(&dirs);
    let out = host
        .call(
            "probe:echo",
            json!({ "word": "hi" }).as_object().unwrap(),
            &pw_host::Context {
                workspace: &ws,
                plugins: &loaded,
                plugin_dirs: &dirs,
                cwd: &tmp,
                invocation: pw_host::Invocation::top(),
            },
        )
        .unwrap();
    assert_eq!(out["word"], "hi");

    // Its render plugin: registered for `*.probe`, taking input, calling the core.
    assert_eq!(
        host.views_for(Path::new("x/a.probe"))
            .into_iter()
            .map(|v| v.id)
            .collect::<Vec<_>>(),
        ["probe-graph@1", "text@1"]
    );
    let mut view = host.render_plugin("probe-graph@1").unwrap();
    assert_eq!(view.id(), "probe-graph@1");
    let mut core = Core::default();
    let file = tmp.join("a.probe");
    assert!(!view.push(&Push::Open { path: &file }, &mut core));
    assert_eq!(core.selected, ["x"]);
    assert_eq!(core.status.as_deref(), Some("probe opened"));
    assert!(view.push(&Push::Input(pw_render::LaneInput::Leave), &mut core));

    // Its canvas crosses as one binary update the IDE retains: a list, then a delta for a
    // pointer on the picked id, then position frames while live.
    let mut canvas = pw_render::canvas::Canvas::default();
    let first = view
        .canvas(None)
        .unwrap()
        .expect("the list it built on open");
    canvas.apply(first).unwrap();
    assert!(canvas.live);
    let region = [0.0, 0.0, 200.0, 100.0];
    let picked = canvas.pick(region, [100.0, 50.0], 0.0).map(str::to_owned);
    assert_eq!(picked.as_deref(), Some("x"));
    let down = pw_render::LaneInput::Down {
        x: 0.0,
        y: 0.0,
        ctrl: true,
    };
    assert!(view.push(
        &Push::Pointer {
            input: down,
            picked: picked.as_deref()
        },
        &mut core
    ));
    assert_eq!(core.selected, ["x", "+x"]);
    // A renderer's call reaches the core and comes back, and so does a refusal.
    let ask = |function| Push::Command {
        name: "ask",
        id: Some(function),
    };
    assert!(view.push(&ask("echo"), &mut core));
    assert_eq!(core.status.as_deref(), Some("hi"));
    assert!(view.push(&ask("nothing"), &mut core));
    assert_eq!(core.status.as_deref(), Some("no `nothing`"));
    canvas.apply(view.canvas(None).unwrap().unwrap()).unwrap();
    assert!(canvas
        .realize(region, 0.0)
        .prims
        .iter()
        .any(|p| p.size == 9.0));
    assert!(view.canvas(None).unwrap().is_none(), "nothing pending");
    canvas
        .apply(view.canvas(Some(0.5)).unwrap().unwrap())
        .unwrap();
    assert_eq!(canvas.positions(), [[0.5, 0.0]]);
    match view.rail(&core) {
        Rail::File(f) => assert_eq!(f.rel.as_deref(), Some("a.probe")),
        other => panic!("{other:?}"),
    }

    // Changed bytes need deciding again.
    let mut bytes = std::fs::read(&placed).unwrap();
    bytes.extend_from_slice(b"changed");
    std::fs::write(&placed, bytes).unwrap();
    assert_eq!(Host::with_plugins(&dirs).natives()[0].state, "pending");
    drop(view);
}

/// A plugin reads a block of a type it knows by offset, through the C ABI, with no JSON and no
/// member name: the struct the host laid out.
#[test]
fn a_library_reads_a_blocks_struct_by_offset() {
    use pw_render::RowReader;
    let dir = std::env::temp_dir().join(format!("pw-sdk-rows-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rows.acf");
    let pack = r#"{ "namespace": "p", "types": [{ "id": "t", "number": 9, "title": "T", "fields": [
        { "name": "label", "number": 1, "type": "string" },
        { "name": "weight", "number": 2, "type": "int" },
        { "name": "ratio", "number": 3, "type": "float" } ] },
        { "id": "same", "number": 10, "title": "Same", "fields": [
        { "name": "label", "number": 1, "type": "string" },
        { "name": "weight", "number": 2, "type": "int" },
        { "name": "ratio", "number": 3, "type": "float" } ] }],
        "templates": [{ "id": "tag", "number": 1, "base": "p.t", "label": "Tag",
            "labels": { "weight": "Mass" } }] }"#;
    let (reg, problems) =
        pw_core::registry::Registry::build([("p".to_owned(), serde_json::from_str(pack).unwrap())]);
    assert!(problems.is_empty(), "{problems:?}");
    let text = r#"{ "schemaVersion": 1, "roots": ["a"], "blocks": [
        { "id": "a", "type": "p.t", "fields": { "label": "hello", "weight": 42 } },
        { "id": "big", "type": "p.t", "fields": { "weight": 18446744073709551615, "ratio": 2 } },
        { "id": "tagged", "type": "p.t", "template": "p.tag" },
        { "id": "twin", "type": "p.same", "fields": { "weight": 5, "ratio": 1 } }
        ] }"#;
    let bytes = pw_core::encoding::import_json(text.as_bytes(), &reg, &Default::default()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    pw_host::acf::documents().set_labels(&reg);
    pw_host::native::with_table(std::ptr::null_mut(), |core| {
        use pw_render::{Member, Spilled};
        let rows = pw_plugin_sdk::remote_rows(core, &path).unwrap();
        let (row, layout) = rows.row("a").unwrap();
        let weight = rows.slot(&layout, "p", 9, 2).unwrap();
        assert_eq!(weight.int(row), Member::Set(42));
        let label = rows.slot(&layout, "p", 9, 1).unwrap();
        assert_eq!(rows.text(label.handle(row).set().unwrap()), Some("hello"));
        // A clear present bit isn't absence while the block has a spill.
        let ratio = rows.slot(&layout, "p", 9, 3).unwrap();
        assert_eq!(ratio.float(row), Member::Absent);
        // Names only when something asks, in slot order, with a template's labels beside them.
        let names = rows.names(&layout).unwrap();
        let text: Vec<&str> = names.iter().map(|n| rows.text(*n).unwrap()).collect();
        assert_eq!(text[3..], ["tags", "label", "weight", "ratio"]);
        let labels = rows.labels(&layout, "p.tag").unwrap();
        assert_eq!(labels.len(), names.len());
        assert_eq!(rows.text(labels[5]), Some("Mass"));
        assert_eq!(labels[4], 0, "0 is the real name");
        assert!(rows.labels(&layout, "p.none").is_none());
        // A second type with the same members shares the hash, and answers for itself.
        let (twin, twin_layout) = rows.row("twin").unwrap();
        assert_eq!(twin_layout, layout);
        let same = rows.slot(&twin_layout, "p", 10, 2).unwrap();
        assert_eq!(same.int(twin), Member::Set(5));
        assert_eq!(rows.spilled("twin", "p", 10, 3), Some(Spilled::Int(1)));
        let (big, _) = rows.row("big").unwrap();
        assert_eq!(weight.int(big), Member::Spilled);
        let spilled = rows.spilled("big", "p", 9, 2);
        assert_eq!(spilled, Some(Spilled::UInt(u64::MAX)));
        assert_eq!(ratio.float(big), Member::Spilled);
        let spilled = rows.spilled("big", "p", 9, 3).unwrap();
        assert_eq!((spilled, spilled.float()), (Spilled::Int(2), Some(2.0)));
        // Only the spill can say a member is absent.
        assert_eq!(label.handle(big), Member::Spilled);
        assert_eq!(rows.spilled("big", "p", 9, 1), None);
        assert!(rows.row("nope").is_none() && rows.slot(&layout, "p", 9, 99).is_none());
    });
    let _ = std::fs::remove_dir_all(&dir);
}

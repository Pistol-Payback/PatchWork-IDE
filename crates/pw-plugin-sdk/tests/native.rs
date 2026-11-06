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

    // A full walk in the library reads what the host holds, from a function, a push and a panel:
    // types sharing a hash, spilled fields and links, an open field, an unresolved target, labels.
    let pack = r#"{ "namespace": "p", "types": [{ "id": "t", "number": 9, "title": "T", "fields": [
        { "name": "weight", "number": 1, "type": "int" } ] },
        { "id": "same", "number": 10, "title": "Same", "fields": [
        { "name": "weight", "number": 1, "type": "int" } ] }],
        "templates": [{ "id": "tag", "number": 1, "base": "p.t", "label": "Tag",
            "labels": { "weight": "Mass" } }] }"#;
    let (reg, problems) =
        pw_core::registry::Registry::build([("p".to_owned(), serde_json::from_str(pack).unwrap())]);
    assert!(problems.is_empty(), "{problems:?}");
    let text = r#"{ "schemaVersion": 1, "roots": ["a"], "blocks": [
        { "id": "a", "type": "p.t", "template": "p.tag", "fields": { "weight": 1, "open": [1, "x"] },
          "links": { "to": ["twin", "q/mounted"], "open": ["a"] } },
        { "id": "big", "type": "p.t", "fields": { "weight": 18446744073709551615 } },
        { "id": "twin", "type": "p.same", "fields": { "weight": 5 } } ] }"#;
    let walked = tmp.join("walk.acf");
    let bytes = pw_core::encoding::import_json(text.as_bytes(), &reg, &Default::default()).unwrap();
    std::fs::write(&walked, bytes).unwrap();
    let hosted = pw_host::acf::documents()
        .open(&walked, &loaded.registry, loaded.session_id())
        .unwrap();
    let expected = serde_json::to_string(&*hosted).unwrap();
    let walk = |ctx: &pw_host::Context| {
        host.call(
            "probe:walk",
            json!({ "file": walked }).as_object().unwrap(),
            ctx,
        )
    };
    let ctx = pw_host::Context {
        workspace: &ws,
        plugins: &loaded,
        plugin_dirs: &dirs,
        cwd: &tmp,
        invocation: pw_host::Invocation::top(),
    };
    let out = walk(&ctx).unwrap();
    assert_eq!(
        out["generation"], hosted.generation,
        "the same snapshot, not a copy"
    );
    // The library has the host's session, without reading plugin folders of its own.
    assert_eq!(out["session"], loaded.session_id());
    assert_eq!(out["plugins"], loaded.plugins.len());
    assert_eq!(out["acf"], serde_json::to_value(&*hosted).unwrap());
    let file = walked.to_string_lossy().into_owned();
    let command = Push::Command {
        name: "walk",
        id: Some(&file),
    };
    assert!(view.push(&command, &mut core));
    assert_eq!(core.status.as_deref(), Some(expected.as_str()));
    let req = pw_render::panel::PanelRequest::Details {
        id: file.clone(),
        filters: Default::default(),
    };
    match view.panel(&req, &core) {
        Some(pw_render::panel::Panel::Keys { keys }) => {
            assert_eq!(keys, std::slice::from_ref(&expected))
        }
        other => panic!("{other:?}"),
    }
    // A library's documents take their numbers from the host's counter.
    let number = || {
        let draft = pw_core::acf::ConceptFile {
            schema_version: 1,
            roots: vec![],
            blocks: vec![],
        };
        draft.document(&loaded.registry).unwrap().generation
    };
    let before = number();
    let made = host
        .call("probe:generation", &Default::default(), &ctx)
        .unwrap()["generation"]
        .as_u64()
        .unwrap();
    assert!(
        before < made && made < number(),
        "one counter for the process"
    );

    // A run's candidate stands in for the file, in the library too.
    let candidate = pw_core::acf::ConceptFile {
        schema_version: 1,
        roots: vec![],
        blocks: vec![],
    };
    let during =
        pw_host::candidate::with(walked.clone(), 1, &candidate, &ctx.plugins.registry, || {
            walk(&ctx).unwrap()
        });
    pw_host::candidate::clear();
    assert_eq!(during["acf"]["blocks"], json!([]));
    assert_eq!(walk(&ctx).unwrap()["generation"], hosted.generation);

    // Changed bytes need deciding again.
    let mut bytes = std::fs::read(&placed).unwrap();
    bytes.extend_from_slice(b"changed");
    std::fs::write(&placed, bytes).unwrap();
    assert_eq!(Host::with_plugins(&dirs).natives()[0].state, "pending");
    drop(view);
}

/// A plugin reads the host's own memory through one header, and sees what the host sees.
#[test]
fn a_library_reads_the_hosts_document_through_one_header() {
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
    let mut loaded = pw_plugins::load(&[]);
    loaded.registry = reg;
    let session = pw_host::native::publish(&loaded);
    pw_host::native::with_session(session, std::ptr::null_mut(), |core| {
        let doc = pw_host::native::open_document(core, &path).unwrap();
        let again = pw_host::native::open_document(core, &path).unwrap();
        assert_eq!(doc.generation, again.generation);
        let hosted = pw_host::acf::documents()
            .open(&path, &loaded.registry, session)
            .unwrap();
        let header: *const pw_core::document::PwDocument = &**hosted;
        assert!(std::ptr::eq(doc, header), "one copy of the data");
        let a = doc.get("a").unwrap();
        assert_eq!(a.fields.get("label").unwrap(), serde_json::json!("hello"));
        assert_eq!(a.fields.get("weight").unwrap().as_i64(), Some(42));
        // By permanent identity, in the slot, with the spill beside it.
        let slot = doc.slot_of(a.ix, "p", 9, 2).unwrap();
        assert_eq!(doc.slot_ref(a.ix, slot).unwrap().as_i64(), Some(42));
        let big = doc.find("big").unwrap();
        let slot = doc.slot_of(big, "p", 9, 2).unwrap();
        assert!(doc.slot_ref(big, slot).is_none());
        assert!(
            doc.spilled(big, slot).is_some(),
            "a clear bit isn't absence"
        );
        assert_eq!(
            doc.get("big")
                .unwrap()
                .fields
                .get("weight")
                .unwrap()
                .as_u64(),
            Some(u64::MAX)
        );
        // Two types with one hash answer for themselves.
        let twin = doc.find("twin").unwrap();
        assert_eq!(doc.layout(twin).hash, doc.layout(a.ix).hash);
        assert_eq!(doc.type_name(twin), "p.same");
        assert!(doc.slot_of(twin, "p", 9, 2).is_none());
        // A template names its members, and only its own.
        let tagged = doc.blocks().find(|b| b.template == Some("p.tag")).unwrap();
        assert_eq!(doc.member_label(tagged.ix, "weight"), Some("Mass"));
        assert_eq!(doc.member_label(tagged.ix, "nope"), None);
        assert_eq!(doc.member_label(a.ix, "weight"), None);
        assert!(doc.get("nope").is_none());
    });
    // A call can't open anything once it's over, or from another thread.
    pw_host::native::with_table(std::ptr::null_mut(), |core| {
        let scope = core.scope as usize;
        let open = core.doc_open;
        let path = path.to_string_lossy().into_owned();
        let refused = std::thread::spawn(move || {
            let (mut out, mut error) = (std::ptr::null(), pw_plugin_abi::PwBuf::EMPTY);
            let p = pw_plugin_abi::PwStr::from_bytes(path.as_bytes());
            let code = unsafe { open(scope as *mut _, p, &mut out, &mut error) };
            (code, unsafe { error.into_vec() })
        });
        let (code, why) = refused.join().unwrap();
        assert_eq!(code, pw_plugin_abi::ERR);
        assert!(String::from_utf8_lossy(&why).contains("during PatchWork's call"));
    });
    let err = pw_host::native::with_table(std::ptr::null_mut(), |core| {
        pw_host::native::open_document(core, &dir.join("gone.acf"))
            .map(|_| ())
            .unwrap_err()
    });
    assert!(err.contains("gone.acf"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

//! The IDE's ACF functions (`acf:*`, H1) through the master registry, as `patchwork call acf:…`
//! reaches them with no native plugin loaded: on temporary copies of PatchWork's own Work Space
//! ACF, with the Work Space's plugins for the block types. (Moved from the `acf` plugin's
//! repository when the functions became the IDE's.)

use std::path::{Path, PathBuf};

use pw_host::{Context, Host};
use pw_store::workspace::Workspace;
use serde_json::{json, Value};

/// Whether `text` is in a binary ACF's bytes: a saved file's string table holds what it uses.
fn holds(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|w| w == text.as_bytes())
}

fn patchwork() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

struct Fx {
    dir: PathBuf,
    host: Host,
    ws: Workspace,
    dirs: Vec<PathBuf>,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fx(name: &str) -> Fx {
    let dir = std::env::temp_dir().join(format!("pw-acf-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        pw_store::workspace::Workspace::discover(&patchwork())
            .acf
            .unwrap(),
        dir.join("arch.acf"),
    )
    .unwrap();
    let host = Host::builtin();
    assert!(host.diagnostics.is_empty(), "{:?}", host.diagnostics);
    // The block types come from PatchWork's Work Space; the files live in a scratch folder.
    let dirs = Workspace::discover(&patchwork()).plugin_dirs();
    Fx {
        ws: Workspace::implicit(&dir),
        dir,
        host,
        dirs,
    }
}

impl Fx {
    fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        let loaded = self.host.load_plugins(&self.dirs);
        let ctx = Context {
            workspace: &self.ws,
            plugins: &loaded,
            plugin_dirs: &self.dirs,
            cwd: &self.dir,
            invocation: pw_host::Invocation::top(),
        };
        self.host.call(name, args.as_object().unwrap(), &ctx)
    }
}

#[test]
fn reads_explore_an_acf_without_loading_it_whole_into_json() {
    let f = fx("read");
    let info = f.call("acf:info", json!({ "file": "arch.acf" })).unwrap();
    assert!(info["blocks"].as_u64().unwrap() > 150);
    assert!(info["types"]["architecture.system"].as_u64().unwrap() > 20);

    let get = f
        .call(
            "acf:get",
            json!({ "file": "arch.acf", "key": "sys.workspace" }),
        )
        .unwrap();
    assert_eq!(get["block"]["name"], "Workspace Store");
    assert!(get["incoming"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["from"] == "stitch.cli.workspace"));

    let find = f
        .call(
            "acf:find",
            json!({ "file": "arch.acf", "query": "workspace", "max": 3 }),
        )
        .unwrap();
    assert_eq!(find["hits"].as_array().unwrap().len(), 3);
    assert_eq!(find["truncated"], true);

    let walk = f
        .call(
            "acf:walk",
            json!({ "file": "arch.acf", "from": "sys.patchwork", "depth": 1 }),
        )
        .unwrap();
    let keys: Vec<&str> = walk["visits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys[0], "sys.patchwork");
    assert!(keys.contains(&"grp.model") && !keys.contains(&"sys.workspace"));
    assert_eq!(
        walk["truncated"], true,
        "depth 1 stops above the groups' Systems"
    );

    let pull = f
        .call(
            "acf:pull",
            json!({ "file": "arch.acf", "key": "grp.model", "subtree": true }),
        )
        .unwrap();
    let pulled: Vec<&str> = pull["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["id"].as_str().unwrap())
        .collect();
    assert!(pulled.contains(&"sys.workspace") && pulled.contains(&"ep.workspace.search"));
}

#[test]
fn writes_are_validated_saved_and_refused_on_conflict() {
    let f = fx("write");
    let path = f.dir.join("arch.acf");
    let added = json!({ "id": "sys.extra", "type": "architecture.system", "name": "Extra",
                        "fields": { "kind": "abstract" } });
    f.call(
        "acf:set",
        json!({ "file": "arch.acf", "blocks": added.to_string(), "roots": ["sys.extra"] }),
    )
    .unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert!(holds(&bytes, "sys.extra"));
    // An invalid edit is refused and leaves the file alone.
    let dangling = json!({ "id": "sys.bad", "type": "architecture.system",
                           "links": { "subsystems": ["sys.nowhere"] } });
    let err = f
        .call(
            "acf:set",
            json!({ "file": "arch.acf", "blocks": dangling.to_string() }),
        )
        .unwrap_err();
    assert!(err.contains("block.link-target-exists"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    // A push names the base it pulled; a stale base is a conflict.
    let pull = f
        .call(
            "acf:pull",
            json!({ "file": "arch.acf", "key": "sys.extra" }),
        )
        .unwrap();
    let base = pull["base"].as_str().unwrap().to_owned();
    let renamed = json!({ "id": "sys.extra", "type": "architecture.system", "name": "Renamed",
                          "fields": { "kind": "abstract" } });
    f.call(
        "acf:push",
        json!({ "file": "arch.acf", "blocks": renamed.to_string(), "base": base }),
    )
    .unwrap();
    let stale = f
        .call(
            "acf:push",
            json!({ "file": "arch.acf", "blocks": renamed.to_string(), "base": base }),
        )
        .unwrap_err();
    assert!(stale.starts_with("conflict:"), "{stale}");
    f.call(
        "acf:remove",
        json!({ "file": "arch.acf", "keys": ["sys.extra"] }),
    )
    .unwrap();
    assert!(!holds(&std::fs::read(&path).unwrap(), "sys.extra"));
}

#[test]
fn a_converted_binary_file_is_read_and_edited_and_stays_binary() {
    let f = fx("binary");
    let exported = f
        .call(
            "acf:convert",
            json!({ "file": "arch.acf", "out": "arch.json" }),
        )
        .unwrap();
    assert_eq!(exported["to"], "json");
    let conv = f
        .call(
            "acf:convert",
            json!({ "file": "arch.json", "out": "arch.bin.acf" }),
        )
        .unwrap();
    assert_eq!(conv["to"], "binary");
    let info = f
        .call("acf:info", json!({ "file": "arch.bin.acf" }))
        .unwrap();
    assert!(info["frozen"].as_array().unwrap().is_empty(), "{info}");
    let added = json!({ "id": "sys.extra", "type": "architecture.system", "name": "Extra",
                        "fields": { "kind": "abstract" } });
    f.call(
        "acf:set",
        json!({ "file": "arch.bin.acf", "blocks": added.to_string(), "roots": ["sys.extra"] }),
    )
    .unwrap();
    let get = f
        .call(
            "acf:get",
            json!({ "file": "arch.bin.acf", "key": "sys.extra" }),
        )
        .unwrap();
    assert_eq!(get["block"]["name"], "Extra");
    assert!(f
        .call(
            "acf:convert",
            json!({ "file": "arch.acf", "out": "arch.acf" })
        )
        .is_err());
}

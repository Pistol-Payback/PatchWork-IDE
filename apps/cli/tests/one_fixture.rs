//! One fixture through `check`, `session plan` and `session run` (C0): the same unknowns reach
//! all three. A two-crate workspace where `a` calls `b`'s Endpoint, names `b`'s type and calls a
//! method whose receiver the syntax tier cannot resolve; the fixture plugins (`fx` Systems and
//! the `testing` session types), never the default plugins.
mod common;

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pw-cli-one-fixture-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let w = |rel: &str, body: &str| {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    };
    w(
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\nresolver = \"2\"\n",
    );
    w("crates/a/Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nb = { path = \"../b\" }\n");
    w(
        "crates/a/src/lib.rs",
        "pub fn run() -> u8 { b::write(1) }\npub fn drive(s: b::S) { s.go(); }\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn runs() { assert_eq!(super::run(), 2); }\n}\n",
    );
    w(
        "crates/b/Cargo.toml",
        "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    w(
        "crates/b/src/lib.rs",
        "pub fn write(x: u8) -> u8 { x + 1 }\npub struct S;\nimpl S { pub fn go(&self) {} }\n",
    );
    let acf_at = |rel: &str, body: &str| {
        let reg = pw_plugins::load(&[
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins")
        ])
        .registry;
        let bytes =
            pw_core::encoding::import_json(body.as_bytes(), &reg, &Default::default()).unwrap();
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    };
    acf_at(
        "architecture.acf",
        &serde_json::json!({ "schemaVersion": 1, "roots": ["sys.root", "session.a"], "blocks": [
            { "id": "sys.root", "type": "fx.system", "name": "Root", "fields": { "kind": "abstract", "paths": ["Cargo.toml"] }, "links": { "subsystems": ["sys.a", "sys.b"], "stitches": ["stitch.a.b"] } },
            { "id": "sys.a", "type": "fx.system", "name": "A", "fields": { "kind": "crate", "paths": ["crates/a/**"] }, "links": { "owner": ["sys.root"] } },
            { "id": "sys.b", "type": "fx.system", "name": "B", "fields": { "kind": "crate", "paths": ["crates/b/**"] }, "links": { "owner": ["sys.root"], "endpoints": ["ep.b.write"] } },
            { "id": "ep.b.write", "type": "fx.endpoint", "name": "Write", "fields": { "symbol": "b::write" } },
            { "id": "stitch.a.b", "type": "fx.stitch", "name": "A ↔ B", "links": { "systems": ["sys.a", "sys.b"], "endpoints": ["ep.b.write"] } },
            { "id": "session.a", "type": "testing.session", "name": "A alone", "fields": { "mode": "together", "suites": ["tests"] }, "links": { "selects": ["sys.a"] } }
        ] })
        .to_string(),
    );
    dir.canonicalize().unwrap()
}

fn plugins() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/plugins")
        .canonicalize()
        .unwrap()
}

fn envelope(dir: &Path, args: &[&str]) -> Value {
    let mut all = vec!["--plugins", plugins().to_str().unwrap()]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    all.extend(args.iter().map(|a| (*a).to_owned()));
    let out = Command::new(env!("CARGO_BIN_EXE_patchwork"))
        .args(&all)
        .env("PW_LANGUAGE_PACK", common::pack_program())
        .current_dir(dir)
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{args:?}: {e}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

/// The Systems an array of `Unresolved` entries names.
fn systems(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| u["system"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn the_same_unknowns_reach_check_session_plan_and_session_run() {
    let dir = fixture();
    let acf = dir.join("architecture.acf");
    let acf = acf.to_str().unwrap();

    // `check`: the unresolved method call is an unknown of sys.a; the type reference is a
    // reference outside the Stitch's Endpoints (reported, not a violation).
    let check = envelope(&dir, &["check", acf, "--require-pack"]);
    assert_eq!(check["status"], "ok", "{:#}", check["data"]["violations"]);
    let code = &check["data"]["code"];
    assert!(
        systems(&code["unresolved"]["systems"]).contains(&"sys.a".to_owned()),
        "{code:#}"
    );
    let missing = code["endpointMissing"].to_string();
    assert!(missing.contains("b::S"), "{missing}");

    // `session plan`: the island of sys.a carries the same unknowns.
    let plan = envelope(
        &dir,
        &["session", "plan", "--select", "sys.a", "--file", acf],
    );
    assert_eq!(plan["status"], "ok", "{plan:#}");
    let island = &plan["data"]["code"][0];
    assert_eq!(systems(&island["unresolved"]), ["sys.a"], "{island:#}");
    let outbound = island["undeclaredOutbound"].to_string();
    assert!(outbound.contains("b::S"), "{outbound}");

    // `session run`: the run's island evidence carries them too.
    let run = envelope(&dir, &["session", "run", "session.a", "--file", acf]);
    assert_ne!(run["status"], "error", "{run:#}");
    let evidence = &run["data"]["islands"][0];
    assert_eq!(systems(&evidence["unresolved"]), ["sys.a"], "{evidence:#}");
    assert!(evidence["undeclaredOutbound"].to_string().contains("b::S"));
}

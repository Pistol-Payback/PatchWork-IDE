use super::*;
use pw_isolate::code::{membership, SourceFile};

/// Two crates: `b::write` (a Stitch to A) and `b::Store::save` (a method), called from A's
/// `run`, which `main` calls; plus a JS file A owns.
pub(crate) struct Fixture {
    pub dir: std::path::PathBuf,
    pub acf: ConceptFile,
    pub membership: Membership,
    pub facts: Facts,
}

impl Fixture {
    pub fn new(name: &str) -> Fixture {
        let dir = std::env::temp_dir().join(format!("pw-impact-{name}-{}", std::process::id()));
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
            "pub fn main() { run(); }\npub fn run() { b::write(1); }\npub fn idle() {}\n",
        );
        w("crates/a/web/app.js", "export const x = 1;\n");
        w(
            "crates/b/Cargo.toml",
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        );
        w(
            "crates/b/src/lib.rs",
            "pub fn write(x: u8) -> u8 { x }\npub struct Store;\nimpl Store { pub fn save(&self) {} }\n",
        );
        let acf: ConceptFile = serde_json::from_value(serde_json::json!({ "schemaVersion": 1, "roots": ["sys.root"], "blocks": [
            { "id": "sys.root", "type": "fx.system", "name": "Root", "fields": { "kind": "abstract", "paths": ["Cargo.toml"] }, "links": { "subsystems": ["sys.a", "sys.b"], "stitches": ["stitch.a.b"] } },
            { "id": "sys.a", "type": "fx.system", "name": "A", "fields": { "kind": "crate", "paths": ["crates/a/**"] } },
            { "id": "sys.b", "type": "fx.system", "name": "B", "fields": { "kind": "crate", "paths": ["crates/b/**"] }, "links": { "endpoints": ["ep.b.write"] } },
            { "id": "ep.b.write", "type": "fx.endpoint", "name": "Write", "fields": { "symbol": "b::write" } },
            { "id": "stitch.a.b", "type": "fx.stitch", "name": "A ↔ B", "links": { "systems": ["sys.a", "sys.b"], "endpoints": ["ep.b.write"] } }
        ] }))
        .unwrap();
        let rels = [
            "Cargo.toml",
            "crates/a/Cargo.toml",
            "crates/a/src/lib.rs",
            "crates/a/web/app.js",
            "crates/b/Cargo.toml",
            "crates/b/src/lib.rs",
        ];
        let files: Vec<SourceFile> = rels
            .iter()
            .map(|r| SourceFile {
                rel: (*r).into(),
                abs: dir.join(r),
            })
            .collect();
        let rels: Vec<String> = rels.iter().map(|r| (*r).to_owned()).collect();
        let dir = dir.canonicalize().unwrap();
        pw_index::pack::in_process(pw_pack_rust::rpc::handle);
        let facts = pw_index::pack_facts(&dir, &rels).unwrap();
        // PatchWork's fixture plugins: test data, never the default plugins.
        let reg = pw_plugins::load(&[
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins")
        ])
        .registry;
        let membership = membership(&acf, &reg, &files, false, Some(&facts), &BTreeMap::new());
        Fixture {
            dir,
            acf,
            membership,
            facts,
        }
    }

    pub fn input(&self) -> Input<'_> {
        Input {
            acf: &self.acf,
            membership: &self.membership,
            facts: &self.facts,
            contracts_dir: None,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn reach_walks_callers_across_the_stitch_into_other_systems() {
    let fx = Fixture::new("reach");
    let start = items_for_symbol(&fx.facts, "b::write");
    assert_eq!(start, ["b::write"]);
    let r = report(&fx.input(), "b::write", &start, MAX_DEPTH, MAX_ITEMS);
    let find = |b: &str| r.potential.iter().find(|p| p.block == b);
    let run = find("a::run").expect("a direct caller");
    assert_eq!(run.distance, 1);
    assert_eq!(run.via, ["b::write", "stitch.a.b", "a::run"]);
    assert_eq!(find("a::main").unwrap().distance, 2);
    assert!(find("a::idle").is_none(), "only callers are reached");
    let stitch = find("stitch.a.b").expect("the Stitch crossed");
    assert_eq!(stitch.system.as_deref(), Some("sys.a"));
    assert!(find("sys.a").is_some() && !r.truncated);
    assert_eq!(r.recommended_tests, ["cargo test -p a", "cargo test -p b"]);
    assert_eq!(r.analysis, "syntax");
}

#[test]
fn bounds_cut_the_walk_and_say_so() {
    let fx = Fixture::new("bounds");
    let r = report(&fx.input(), "b::write", &["b::write".into()], 1, MAX_ITEMS);
    assert!(r.truncated);
    assert!(r.potential.iter().all(|p| p.block != "a::main"));
    assert!(r
        .unknowns
        .iter()
        .any(|u| u.detail.contains("cut at depth 1")));
}

#[test]
fn locations_and_diffs_name_the_items_they_touch() {
    let fx = Fixture::new("lines");
    assert_eq!(
        item_at(&fx.facts, "crates/a/src/lib.rs", 2).as_deref(),
        Some("a::run")
    );
    let diff = "diff --git a/crates/a/src/lib.rs b/crates/a/src/lib.rs\n--- a/crates/a/src/lib.rs\n+++ b/crates/a/src/lib.rs\n@@ -2 +2,2 @@\n-x\n+y\n+z\n@@ -9,2 +10,0 @@\n";
    let lines = parse_diff(diff);
    assert_eq!(
        lines,
        [("crates/a/src/lib.rs".to_owned(), vec![(2, 3), (10, 10)])]
    );
    assert_eq!(items_for_lines(&fx.facts, &lines), ["a::idle", "a::run"]);
    // A type brings its methods.
    assert_eq!(
        items_for_symbol(&fx.facts, "b::Store"),
        ["b::Store", "b::Store::save"]
    );
}

#[test]
fn blast_radius_names_other_systems_and_the_stitches_crossed() {
    let fx = Fixture::new("blast");
    let (systems, stitches) = blast_radius(&fx.input(), &["b::write".into()]);
    // `a::run` calls `b::write` directly: one call step, through the Stitch.
    assert_eq!(systems.get("sys.a"), Some(&1));
    assert_eq!(stitches.get("stitch.a.b"), Some(&1));
    assert_eq!(systems.into_keys().collect::<Vec<_>>(), ["sys.a"]);
    assert_eq!(stitches.into_keys().collect::<Vec<_>>(), ["stitch.a.b"]);
}

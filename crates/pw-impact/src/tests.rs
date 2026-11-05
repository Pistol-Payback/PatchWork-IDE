use super::*;
use pw_isolate::code::{membership, SourceFile};

/// Two crates: `b::write` (a Stitch to A) and `b::Store::save` (a method), called from A's
/// `run`, which `main` calls; plus a JS file A owns.
pub(crate) struct Fixture {
    pub dir: std::path::PathBuf,
    pub acf: pw_core::document::Document,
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
        w("stub.unit", "");
        w("crates/a/stub.unit", "package a\ndep b\n");
        w(
            "crates/a/src/lib.stub",
            "fn main call:a::run\nfn run call:b::write\nfn idle call:b::hidden\nfn check_run call:a::run\n",
        );
        w("crates/a/web/app.js", "export const x = 1;\n");
        w("crates/b/stub.unit", "package b\n");
        w(
            "crates/b/src/lib.stub",
            "fn write body=x\nfn hidden\nstruct Store\nmethod Store::save\nfn names_write ?call:write\n",
        );
        let acf: pw_core::acf::ConceptFile = serde_json::from_value(serde_json::json!({ "schemaVersion": 1, "roots": ["sys.root"], "blocks": [
            { "id": "sys.root", "type": "fx.system", "name": "Root", "fields": { "kind": "abstract", "paths": ["stub.unit"] }, "links": { "subsystems": ["sys.a", "sys.b"], "stitches": ["stitch.a.b"] } },
            { "id": "sys.a", "type": "fx.system", "name": "A", "fields": { "kind": "crate", "paths": ["crates/a/**"] } },
            { "id": "sys.b", "type": "fx.system", "name": "B", "fields": { "kind": "crate", "paths": ["crates/b/**"] }, "links": { "endpoints": ["ep.b.write"] } },
            { "id": "ep.b.write", "type": "fx.endpoint", "name": "Write", "fields": { "symbol": "b::write" } },
            { "id": "stitch.a.b", "type": "fx.stitch", "name": "A ↔ B", "links": { "systems": ["sys.a", "sys.b"], "endpoints": ["ep.b.write"] } }
        ] }))
        .unwrap();
        let rels = [
            "stub.unit",
            "crates/a/stub.unit",
            "crates/a/src/lib.stub",
            "crates/a/web/app.js",
            "crates/b/stub.unit",
            "crates/b/src/lib.stub",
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
        pw_index::pack::in_process(pw_pack_stub::handle);
        let facts = pw_index::pack_facts(&dir, &rels).unwrap();
        // PatchWork's fixture plugins: test data, never the default plugins.
        let reg = pw_plugins::load(&[
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins")
        ])
        .registry;
        let acf = acf.document(&reg).unwrap();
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

/// The fixture with `check_run` and `names_write` marked as the tests they stand for.
fn with_tests(name: &str) -> Fixture {
    let mut fx = Fixture::new(name);
    for e in &mut fx.facts.entities {
        if e.name == "check_run" || e.name == "names_write" {
            e.tags.push(class::TEST.to_owned());
        }
    }
    fx
}

#[test]
fn a_reached_endpoint_names_its_tests_proved_and_by_name() {
    let fx = with_tests("select-inbound");
    let s = select::select(&fx.input(), &["b::write".to_owned()], MAX_DEPTH, MAX_ITEMS);
    let [e] = s.endpoints.as_slice() else {
        panic!("{s:?}");
    };
    assert_eq!(e.stitch, "stitch.a.b");
    assert_eq!(e.endpoint, "ep.b.write");
    assert_eq!(e.direction, select::Direction::Inbound);
    assert_eq!(
        (e.consumer.as_str(), e.provider.as_str()),
        ("sys.a", "sys.b")
    );
    let found: Vec<(&str, bool)> = e
        .tests
        .iter()
        .map(|t| (t.path.as_str(), t.by_name))
        .collect();
    assert_eq!(found, [("a::check_run", false), ("b::names_write", true)]);
    assert_eq!(e.tests[0].name, "check_run", "without its crate");
    assert!(s.missing.is_empty() && !s.truncated, "{s:?}");
}

#[test]
fn a_changed_caller_reaches_the_endpoint_it_calls() {
    let fx = with_tests("select-outbound");
    let s = select::select(&fx.input(), &["a::run".to_owned()], MAX_DEPTH, MAX_ITEMS);
    let [e] = s.endpoints.as_slice() else {
        panic!("{s:?}");
    };
    assert_eq!(e.direction, select::Direction::Outbound);
    assert_eq!(e.symbol, "b::write");
    assert_eq!(
        e.tests[0].path, "a::check_run",
        "the test of the changed caller"
    );
}

/// Stitches are the whole map of what crosses: this is an error, from either end of the call.
#[test]
fn a_call_no_endpoint_names_is_missing_not_uncovered() {
    let fx = with_tests("select-missing");
    for changed in ["b::hidden", "a::idle"] {
        let s = select::select(&fx.input(), &[changed.to_owned()], MAX_DEPTH, MAX_ITEMS);
        assert!(s.endpoints.is_empty(), "{s:?}");
        let [m] = s.missing.as_slice() else {
            panic!("{s:?}");
        };
        assert_eq!((m.from.as_str(), m.to.as_str()), ("a::idle", "b::hidden"));
        assert_eq!(m.needs, "endpoint", "a Stitch joins them");
    }
}

/// Only a call must go through an Endpoint, but every crossing needs a Stitch.
#[test]
fn a_type_no_stitch_declares_is_missing_too() {
    let mut fx = with_tests("select-type");
    let c = fx
        .membership
        .calls
        .iter_mut()
        .find(|c| c.to == "b::hidden")
        .unwrap();
    c.kind = "type".into();
    c.declared_by.clear();
    let s = select::select(&fx.input(), &["b::hidden".to_owned()], MAX_DEPTH, MAX_ITEMS);
    assert_eq!(s.missing[0].needs, "stitch", "{s:?}");

    // With a Stitch, a type needs no Endpoint: `check` reports it and doesn't hold it to one.
    let c = fx
        .membership
        .calls
        .iter_mut()
        .find(|c| c.to == "b::hidden")
        .unwrap();
    c.declared_by = vec!["stitch.a.b".into()];
    let s = select::select(&fx.input(), &["b::hidden".to_owned()], MAX_DEPTH, MAX_ITEMS);
    assert!(s.missing.is_empty(), "{s:?}");
}

#[test]
fn a_stitch_is_found_from_a_second_path_into_the_same_caller() {
    // `a::main` reaches `a::run` once, but the crossing is read from the calls, not from a path.
    let fx = with_tests("select-paths");
    let both = ["a::run".to_owned(), "b::write".to_owned()];
    let s = select::select(&fx.input(), &both, MAX_DEPTH, MAX_ITEMS);
    assert_eq!(s.endpoints.len(), 1, "{s:?}");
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
        item_at(&fx.facts, "crates/a/src/lib.stub", 2).as_deref(),
        Some("a::run")
    );
    let diff = "diff --git a/crates/a/src/lib.stub b/crates/a/src/lib.stub\n--- a/crates/a/src/lib.stub\n+++ b/crates/a/src/lib.stub\n@@ -2 +2,2 @@\n-x\n+y\n+z\n@@ -9,2 +10,0 @@\n";
    let lines = parse_diff(diff);
    assert_eq!(
        lines,
        [("crates/a/src/lib.stub".to_owned(), vec![(2, 3), (10, 10)])]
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

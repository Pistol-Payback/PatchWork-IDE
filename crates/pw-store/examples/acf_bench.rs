//! The ACF benchmark (S4a): times what the binary cutover is gated on, on deterministic
//! synthetic documents (`pw_core::synthetic`, built-in types only) of the budget fixtures' sizes:
//! A ≈ the architecture ACF (217 blocks), B = 5k, C = 200k. Run it in release:
//!
//! ```text
//! cargo run --release --locked -p pw-store --example acf_bench [-- --quick]
//! ```
//!
//! One JSON object per size on stdout (best of several runs, milliseconds; sizes in bytes).
//! `--quick` stops at B. Budgets are in docs/design/patchscript-acf-runtime.md §5.
use std::collections::BTreeMap;
use std::time::Instant;

use pw_core::acf::ConceptFile;
use pw_core::registry::Registry;
use pw_store::mount::{Edit, Mount, View};

fn best<T>(runs: usize, mut f: impl FnMut() -> T) -> (f64, T) {
    let mut out = None;
    let mut ms = f64::MAX;
    for _ in 0..runs {
        let t = Instant::now();
        let v = f();
        ms = ms.min(t.elapsed().as_secs_f64() * 1000.0);
        out = Some(v);
    }
    (ms, out.unwrap())
}

/// One real file (`PW_BENCH_ACF`): what its blocks cost as rows, and that rows lose nothing.
fn measure_file(path: &str) {
    let bytes = std::fs::read(path).unwrap();
    let decoded = pw_core::encoding::decode(&bytes, None).unwrap();
    let doc = pw_core::document::Document::of(&decoded).unwrap();
    println!(
        "{}",
        serde_json::json!({
            "file": path, "fileBytes": bytes.len(), "blocks": doc.len(),
            "strings": doc.strings.len(), "rowBytes": doc.row_bytes(),
            "slots16Bytes": doc.slot_count() * 16,
            "roundTrip": doc.to_concept_file() == decoded.acf,
        })
    );
}

fn main() {
    if let Ok(path) = std::env::var("PW_BENCH_ACF") {
        return measure_file(&path);
    }
    let quick = std::env::args().any(|a| a == "--quick");
    let reg = Registry::with_core();
    let packs = BTreeMap::new();
    let dir = std::env::temp_dir().join(format!("pw-acf-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sizes: &[(&str, usize)] = if quick {
        &[("A", 217), ("B", 5_000)]
    } else {
        &[("A", 217), ("B", 5_000), ("C", 200_000)]
    };
    for &(name, n) in sizes {
        let runs = if n > 50_000 { 3 } else { 7 };
        let doc = pw_core::synthetic::synthetic(n, 7);
        let (to_json, json) = best(runs, || serde_json::to_vec(&doc).unwrap());
        let (from_json, _) = best(runs, || {
            serde_json::from_slice::<ConceptFile>(&json).unwrap()
        });
        let (validate, problems) = best(runs, || doc.validate(&reg));
        assert!(problems.is_empty(), "{problems:#?}");
        let rows = doc.document(&reg).unwrap();
        let (ownerships, _) = best(runs, || pw_core::acf::ownerships(&reg, &rows).len());
        let (encode, bytes) = best(runs, || {
            pw_core::encoding::encode(&doc, &reg, &packs, None).unwrap()
        });
        let (decode, _) = best(runs, || {
            pw_core::encoding::decode(&bytes, Some(&reg)).unwrap()
        });
        let path = dir.join(format!("{name}.acf"));
        std::fs::write(&path, &bytes).unwrap();
        let (view_open, _) = best(runs, || View::open(&path, &reg).unwrap());
        let (mount_open, mut mount) = best(runs, || Mount::open(&path, &reg).unwrap());
        // One field of one block, admitted with a full validation, as an editor's edit is.
        let mut b = doc.blocks[n / 2].clone();
        b.fields.insert("weight".into(), serde_json::json!(1));
        let (edit, _) = best(1, || {
            mount
                .apply(
                    0,
                    Edit::Upsert {
                        blocks: vec![b.clone()],
                        roots: vec![],
                    },
                    &reg,
                    |acf: &pw_core::document::Document| acf.validate(&reg),
                )
                .unwrap()
        });
        let out = serde_json::json!({
            "fixture": name,
            "blocks": n,
            "bytes": { "json": json.len(), "binary": bytes.len() },
            "ms": {
                "jsonWrite": to_json, "jsonRead": from_json,
                "validate": validate, "ownerships": ownerships,
                "encode": encode, "decode": decode,
                "viewOpen": view_open, "mountOpen": mount_open,
                "oneFieldEdit": edit,
            },
        });
        println!("{out}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

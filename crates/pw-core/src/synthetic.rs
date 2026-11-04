//! Deterministic synthetic ACFs for tests and the ACF benchmark (S4a): a tree of
//! `core.abstract` blocks with cross references and a few open fields, built from a seed, so
//! sizes scale without any plugin. The same seed always gives the same document (and, encoded,
//! the same bytes: `tests/fixtures/acf/synthetic-300.acf` pins that).

use serde_json::json;

use crate::acf::{Block, ConceptFile, ACF_SCHEMA_VERSION};

/// Children per block of the synthetic tree.
pub const FAN_OUT: usize = 8;

/// A document of `n` blocks (`b0` the root): block `i` is a child of block `(i - 1) / FAN_OUT`,
/// every third block also references an earlier one, and each carries a name and a weight.
pub fn synthetic(n: usize, seed: u64) -> ConceptFile {
    let mut state = seed | 1;
    let mut next = || {
        // xorshift64: deterministic, no dependency.
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut blocks: Vec<Block> = (0..n)
        .map(|i| {
            let mut b = block(&format!("b{i}"));
            b.fields.insert("name".into(), json!(format!("Block {i}")));
            b.fields.insert("weight".into(), json!(next() % 1000));
            b
        })
        .collect();
    for i in 1..n {
        let parent = (i - 1) / FAN_OUT;
        let id = blocks[i].id.clone();
        blocks[parent]
            .links
            .entry("children".into())
            .or_default()
            .push(id);
        if i % 3 == 0 {
            let earlier = usize::try_from(next() % i as u64).unwrap_or(0);
            let target = blocks[earlier].id.clone();
            blocks[i]
                .links
                .entry("references".into())
                .or_default()
                .push(target);
        }
    }
    ConceptFile {
        schema_version: ACF_SCHEMA_VERSION,
        roots: if n > 0 { vec!["b0".into()] } else { vec![] },
        blocks,
    }
}

/// A chain of `n` blocks, each the only child of the one before: the deepest tree of its size.
pub fn chain(n: usize) -> ConceptFile {
    let mut blocks: Vec<Block> = (0..n).map(|i| block(&format!("c{i}"))).collect();
    for i in 1..n {
        let id = blocks[i].id.clone();
        blocks[i - 1].links.insert("children".into(), vec![id]);
    }
    ConceptFile {
        schema_version: ACF_SCHEMA_VERSION,
        roots: if n > 0 { vec!["c0".into()] } else { vec![] },
        blocks,
    }
}

fn block(id: &str) -> Block {
    Block {
        id: id.to_owned(),
        ty: "core.abstract".into(),
        template: None,
        name: None,
        fields: Default::default(),
        links: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Registry;
    use std::collections::BTreeMap;
    use std::time::{Duration, Instant};

    #[test]
    fn synthetic_documents_are_valid_and_deterministic() {
        let reg = Registry::with_core();
        let a = synthetic(2_000, 7);
        assert!(a.validate(&reg).is_empty(), "{:#?}", a.validate(&reg));
        assert_eq!(a, synthetic(2_000, 7));
        assert_ne!(a, synthetic(2_000, 8));
    }

    #[test]
    fn a_deep_tree_validates_without_recursion() {
        // The cycle check used to recurse once per level: a deep chain overflowed the stack.
        let reg = Registry::with_core();
        let deep = chain(60_000);
        assert!(deep.validate(&reg).is_empty());
        // A cycle at the bottom is still found.
        let mut cyc = chain(60_000);
        cyc.blocks[59_999]
            .links
            .insert("children".into(), vec!["c0".into()]);
        let rules: Vec<_> = cyc.validate(&reg).into_iter().map(|d| d.rule).collect();
        assert!(rules.contains(&"block.tree-acyclic"), "{rules:?}");
    }

    /// The best of a few timings, to keep the ratio steady on a busy machine.
    fn best(mut f: impl FnMut()) -> Duration {
        (0..3)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed()
            })
            .min()
            .unwrap()
    }

    #[test]
    fn validation_grows_linearly_with_the_document() {
        // Ten times the blocks must cost about ten times as much, not a hundred (the owner
        // placement check used to search once per owned block).
        let reg = Registry::with_core();
        let small = synthetic(4_000, 1);
        let large = synthetic(40_000, 1);
        let t_small = best(|| assert!(small.validate(&reg).is_empty()));
        let t_large = best(|| assert!(large.validate(&reg).is_empty()));
        let ratio = t_large.as_secs_f64() / t_small.as_secs_f64().max(1e-6);
        assert!(
            ratio < 35.0,
            "10x the blocks took {ratio:.1}x as long ({t_small:?} → {t_large:?})"
        );
    }

    #[test]
    fn the_encoder_writes_the_pinned_bytes() {
        // A byte-exact golden file per encoder revision (§10 question 7): the binary form of
        // `synthetic(300, 7)` under the built-in types. Regenerate with PW_UPDATE_FIXTURES=1.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/acf/synthetic-300.acf");
        let reg = Registry::with_core();
        let doc = synthetic(300, 7);
        let bytes = crate::encoding::encode(&doc, &reg, &BTreeMap::new(), None).unwrap();
        if std::env::var_os("PW_UPDATE_FIXTURES").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &bytes).unwrap();
        }
        let pinned = std::fs::read(&path).expect("the pinned fixture (PW_UPDATE_FIXTURES=1)");
        assert!(
            bytes == pinned,
            "the encoder's output changed: bump the encoder revision and regenerate the fixture"
        );
        let back = crate::encoding::decode(&pinned, Some(&reg)).unwrap();
        assert_eq!(
            back.acf, doc,
            "the pinned bytes decode to the same document"
        );
    }
}

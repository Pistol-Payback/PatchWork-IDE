//! One bounded walk over a block graph (design `patchscript-acf-runtime.md` §1, S2): breadth
//! first from its starts, each block once, its links in stored order. `walk` in PatchScript and
//! `acf:walk` differ only in what they follow, where they stop and what a bound means to them.
use std::collections::{HashSet, VecDeque};

use crate::acf::qualifier;
use crate::document::PwDocument;

/// How far a walk may go.
#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    /// Blocks in the result.
    pub visits: usize,
    /// Links followed.
    pub edges: usize,
    /// Levels below the starts.
    pub depth: usize,
}

/// One block reached, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visit {
    pub key: String,
    pub depth: usize,
    pub from: Option<String>,
    pub label: Option<String>,
}

/// The bound that stopped a walk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Visits,
    Edges,
    Depth,
}

/// What a walk found, and what stopped it before the end, if anything did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Walk {
    pub visits: Vec<Visit>,
    pub stopped: Option<Stop>,
}

/// A block's links in the form a walk reads them, from any store of blocks.
pub type Links<'a> = Vec<(&'a str, Vec<&'a str>)>;

/// A block's links in a document, for [`walk`].
pub fn links_in<'a>(doc: &'a PwDocument, key: &str) -> Option<Links<'a>> {
    let b = doc.get(key)?;
    Some(
        b.links
            .iter()
            .map(|(l, ts)| (l, ts.iter().collect()))
            .collect(),
    )
}

/// Walks from `starts`. `get` reads a block's links by key (a candidate, an overlay or a view);
/// `follow` says which of a block's links to take. A target `get` can't find still counts as visited when
/// `dangling` says so, as `acf:walk` reports it; a target in another ACF (qualified) is skipped
/// otherwise.
pub fn walk<'a>(
    starts: impl IntoIterator<Item = &'a str>,
    get: impl Fn(&str) -> Option<Links<'a>>,
    follow: impl Fn(&str, &str) -> bool,
    bounds: Bounds,
    dangling: bool,
) -> Walk {
    let mut seen: HashSet<&'a str> = HashSet::new();
    let mut queue: VecDeque<(&'a str, usize)> = VecDeque::new();
    let mut visits = Vec::new();
    let mut stopped = None;
    for start in starts {
        if seen.insert(start) {
            visits.push(Visit {
                key: start.to_owned(),
                depth: 0,
                from: None,
                label: None,
            });
            queue.push_back((start, 0));
        }
    }
    let mut edges = 0usize;
    'walk: while let Some((key, depth)) = queue.pop_front() {
        let Some(links) = get(key) else { continue };
        for (label, targets) in links {
            if !follow(key, label) {
                continue;
            }
            for target in targets {
                edges += 1;
                if edges > bounds.edges {
                    stopped = Some(Stop::Edges);
                    break 'walk;
                }
                let known = get(target).is_some();
                if !known && (qualifier(target).is_some() || !dangling) {
                    continue;
                }
                if seen.contains(target) {
                    continue;
                }
                if depth + 1 > bounds.depth {
                    stopped = Some(Stop::Depth);
                    continue;
                }
                if visits.len() >= bounds.visits {
                    stopped = Some(Stop::Visits);
                    break 'walk;
                }
                seen.insert(target);
                visits.push(Visit {
                    key: target.to_owned(),
                    depth: depth + 1,
                    from: Some(key.to_owned()),
                    label: Some(label.to_owned()),
                });
                queue.push_back((target, depth + 1));
            }
        }
    }
    Walk { visits, stopped }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acf::{Block, ConceptFile};
    use crate::document::Document;
    use crate::registry::Registry;

    fn doc(blocks: Vec<Block>) -> Document {
        let draft = ConceptFile {
            schema_version: 1,
            roots: vec![],
            blocks,
        };
        draft.document(&Registry::with_core()).unwrap()
    }

    fn block(id: &str, links: &[(&str, &[&str])]) -> Block {
        Block {
            id: id.into(),
            ty: "t".into(),
            template: None,
            name: None,
            fields: Default::default(),
            links: links
                .iter()
                .map(|(l, ts)| {
                    (
                        (*l).to_owned(),
                        ts.iter().map(|t| (*t).to_owned()).collect(),
                    )
                })
                .collect(),
        }
    }
    const WIDE: Bounds = Bounds {
        visits: 100,
        edges: 100,
        depth: 100,
    };

    #[test]
    fn each_block_once_breadth_first_through_a_cycle() {
        let a = block("a", &[("x", &["b", "c"])]);
        let b = block("b", &[("x", &["c", "a"])]);
        let c = block("c", &[("y", &["a"])]);
        let all = doc(vec![a, b, c]);
        let w = walk(["a"], |k| links_in(&all, k), |_, _| true, WIDE, false);
        let keys: Vec<&str> = w.visits.iter().map(|v| v.key.as_str()).collect();
        assert_eq!(keys, ["a", "b", "c"]);
        assert_eq!(w.stopped, None);
        assert_eq!(w.visits[2].depth, 1);
        let w = walk(["a"], |k| links_in(&all, k), |_, l| l == "y", WIDE, false);
        assert_eq!(w.visits.len(), 1);
    }

    #[test]
    fn bounds_stop_it_and_say_which() {
        let a = block("a", &[("x", &["b", "c", "d"])]);
        let b = block("b", &[("x", &["d"])]);
        let (c, d) = (block("c", &[]), block("d", &[]));
        let all = doc(vec![a, b, c, d]);
        let run = |bounds| walk(["a"], |k| links_in(&all, k), |_, _| true, bounds, false);
        assert_eq!(
            run(Bounds { visits: 2, ..WIDE }).stopped,
            Some(Stop::Visits)
        );
        assert_eq!(run(Bounds { edges: 2, ..WIDE }).stopped, Some(Stop::Edges));
        assert_eq!(run(Bounds { depth: 0, ..WIDE }).stopped, Some(Stop::Depth));
    }

    #[test]
    fn a_dangling_target_is_reported_only_when_asked() {
        let a = block("a", &[("x", &["gone", "other/b"])]);
        let all = doc(vec![a]);
        let keys = |dangling| -> Vec<String> {
            walk(["a"], |k| links_in(&all, k), |_, _| true, WIDE, dangling)
                .visits
                .into_iter()
                .map(|v| v.key)
                .collect()
        };
        assert_eq!(keys(false), ["a"]);
        assert_eq!(keys(true), ["a", "gone"]);
    }
}

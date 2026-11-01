//! `block-graph@1`: the layered layout every ACF can fall back on (profile `core:block-graph`).

use super::SPACING;
use crate::scene::{Point, Scene};
use crate::RenderPlugin;

/// Layered layout: nodes in rows by forward-link depth. The fallback for any ACF.
pub struct BlockGraph;

impl RenderPlugin for BlockGraph {
    fn id(&self) -> &'static str {
        "block-graph@1"
    }

    fn layout(&self, scene: &Scene) -> Vec<Point> {
        let n = scene.nodes.len();
        let index = |id: &str| scene.nodes.iter().position(|x| x.id == id);
        let mut depth = vec![0usize; n];
        // Longest-path depth, bounded by n passes (edges may contain cycles).
        for _ in 0..n {
            let mut changed = false;
            for e in &scene.edges {
                if let (Some(a), Some(b)) = (index(&e.from), index(&e.to)) {
                    if depth[b] < depth[a] + 1 && depth[a] + 1 < n {
                        depth[b] = depth[a] + 1;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let mut column = vec![0usize; n.max(1)];
        depth
            .iter()
            .map(|&d| {
                let c = column[d];
                column[d] += 1;
                Point {
                    x: c as f32 * SPACING,
                    y: d as f32 * SPACING,
                }
            })
            .collect()
    }
}

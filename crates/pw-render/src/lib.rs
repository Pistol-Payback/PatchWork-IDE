//! Render window core, native Rust (ADR 0004). Contract: `docs/contracts/renderer.md`.
//!
//! - [`scene`]: ACF + render profile + focus → the nodes, lifted edges and breadcrumb
//!   the window shows. Everything a TypeScript render plugin did in Nif Kit, minus drawing.
//! - [`RenderPlugin`]: the closed registry of built-in render plugins. Each lays out a
//!   scene; GPU drawing through wgpu is the next step and plugs in behind the same trait.

#[cfg(feature = "gpu")]
pub mod gpu;
pub mod scene;
pub mod sim;
pub mod view;

use scene::{Point, Scene};

/// A built-in render plugin (Nif Kit `RenderPlugin`, API [`pw_plugins::render::RENDER_PLUGIN_API`]).
pub trait RenderPlugin {
    /// `<name>@<version>`, as named by render profiles.
    fn id(&self) -> &'static str;
    /// Node positions in scene units, one per `scene.nodes` entry, deterministic for a scene.
    fn layout(&self, scene: &Scene) -> Vec<Point>;
    /// Parameters of a live force simulation the render window keeps running (nodes move,
    /// settle and follow drags), or `None` for a fixed layout whose nodes can only be dragged.
    fn live(&self) -> Option<sim::Params> {
        None
    }
}

/// Layered layout: nodes in rows by forward-link depth. The fallback for any ACF.
pub struct BlockGraph;

/// Force-directed layout: a d3-force simulation with Neo4j Browser's settings ([`sim`]), run
/// live in the render window. `iterations` caps the ticks of a static layout.
pub struct KnowledgeGraph {
    pub iterations: u32,
}

impl Default for KnowledgeGraph {
    fn default() -> Self {
        KnowledgeGraph { iterations: 400 }
    }
}

/// The closed registry. Must list exactly `pw_plugins::render::BUILTIN_RENDER_PLUGINS`.
pub fn builtin(id: &str) -> Option<Box<dyn RenderPlugin>> {
    match id {
        "block-graph@1" => Some(Box::new(BlockGraph)),
        "knowledge-graph@1" => Some(Box::new(KnowledgeGraph::default())),
        _ => None,
    }
}

/// Ideal distance between connected nodes (`k` in Fruchterman–Reingold).
const SPACING: f32 = 120.0;
/// Minimum distance between laid-out nodes, enforced by the overlap-removal pass.
const MIN_SEPARATION: f32 = SPACING * 0.5;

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

impl RenderPlugin for KnowledgeGraph {
    fn id(&self) -> &'static str {
        "knowledge-graph@1"
    }

    /// The live simulation run until it cools (d3-force with Neo4j's settings, see [`sim`]),
    /// then an overlap check: the layout the render window starts from and the CLI reports.
    fn layout(&self, scene: &Scene) -> Vec<Point> {
        let p = sim::Params::default();
        let mut s = sim::Simulation::new(scene, None, &[], p);
        s.precompute(p.alpha_min, self.iterations as usize);
        let mut pos = s.pos;
        separate(&mut pos, MIN_SEPARATION);
        pos
    }

    fn live(&self) -> Option<sim::Params> {
        Some(sim::Params::default())
    }
}

/// Overlap removal: push apart any pair closer than `min` until none is (bounded passes).
/// Deterministic: coincident nodes split along a direction derived from their indices.
fn separate(pos: &mut [Point], min: f32) {
    for _ in 0..100 {
        let mut moved = false;
        for i in 0..pos.len() {
            for j in (i + 1)..pos.len() {
                let (mut dx, mut dy) = (pos[j].x - pos[i].x, pos[j].y - pos[i].y);
                let mut d = (dx * dx + dy * dy).sqrt();
                if d >= min {
                    continue;
                }
                if d < 1e-3 {
                    let a = (i * 31 + j * 17) as f32;
                    (dx, dy, d) = (a.cos(), a.sin(), 1.0);
                }
                let push = (min - d) / 2.0 + 0.01;
                let (ux, uy) = (dx / d, dy / d);
                pos[i].x -= ux * push;
                pos[i].y -= uy * push;
                pos[j].x += ux * push;
                pos[j].y += uy * push;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_matches_profile_validation() {
        for id in pw_plugins::render::BUILTIN_RENDER_PLUGINS {
            assert_eq!(builtin(id).map(|p| p.id()), Some(*id));
        }
    }
}

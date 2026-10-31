//! Render window core, native Rust (ADR 0004). Contract: `docs/contracts/renderer.md`.
//!
//! - [`scene`]: ACF + render profile + focus → the nodes, lifted edges and selection card
//!   the window shows. Everything a TypeScript render plugin did in Nif Kit, minus drawing.
//! - [`RenderPlugin`]: the closed registry of built-in render plugins. Each lays out a
//!   scene; GPU drawing through wgpu is the next step and plugs in behind the same trait.

pub mod scene;

use scene::{Point, Scene};

/// A built-in render plugin (Nif Kit `RenderPlugin`, API [`pw_plugins::render::RENDER_PLUGIN_API`]).
pub trait RenderPlugin {
    /// `<name>@<version>`, as named by render profiles.
    fn id(&self) -> &'static str;
    /// Node positions in scene units, one per `scene.nodes` entry, deterministic for a scene.
    fn layout(&self, scene: &Scene) -> Vec<Point>;
}

/// Layered layout: nodes in rows by forward-link depth. The fallback for any ACF.
pub struct BlockGraph;

/// Force-directed layout (Fruchterman–Reingold, fixed iterations, deterministic start).
pub struct KnowledgeGraph {
    pub iterations: u32,
}

impl Default for KnowledgeGraph {
    fn default() -> Self {
        KnowledgeGraph { iterations: 200 }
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

const SPACING: f32 = 120.0;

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

    fn layout(&self, scene: &Scene) -> Vec<Point> {
        let n = scene.nodes.len();
        if n == 0 {
            return vec![];
        }
        let index = |id: &str| scene.nodes.iter().position(|x| x.id == id);
        let edges: Vec<(usize, usize)> = scene
            .edges
            .iter()
            .filter_map(|e| Some((index(&e.from)?, index(&e.to)?)))
            .collect();
        // Deterministic start on a circle.
        let radius = SPACING * (n as f32).sqrt();
        let mut pos: Vec<Point> = (0..n)
            .map(|i| {
                let a = std::f32::consts::TAU * i as f32 / n as f32;
                Point {
                    x: radius * a.cos(),
                    y: radius * a.sin(),
                }
            })
            .collect();
        let k = SPACING;
        let mut temperature = radius;
        for _ in 0..self.iterations {
            let mut disp = vec![Point { x: 0.0, y: 0.0 }; n];
            for i in 0..n {
                for j in (i + 1)..n {
                    let (dx, dy) = (pos[i].x - pos[j].x, pos[i].y - pos[j].y);
                    let d2 = (dx * dx + dy * dy).max(0.01);
                    let f = k * k / d2; // repulsion k²/d, applied along (dx, dy)/d
                    disp[i].x += dx * f;
                    disp[i].y += dy * f;
                    disp[j].x -= dx * f;
                    disp[j].y -= dy * f;
                }
            }
            for &(a, b) in &edges {
                let (dx, dy) = (pos[a].x - pos[b].x, pos[a].y - pos[b].y);
                let d = (dx * dx + dy * dy).sqrt().max(0.1);
                let f = d / k; // attraction d²/k, applied along (dx, dy)/d
                disp[a].x -= dx * f;
                disp[a].y -= dy * f;
                disp[b].x += dx * f;
                disp[b].y += dy * f;
            }
            for (p, d) in pos.iter_mut().zip(&disp) {
                let len = (d.x * d.x + d.y * d.y).sqrt().max(0.01);
                let step = len.min(temperature);
                p.x += d.x / len * step;
                p.y += d.y / len * step;
            }
            temperature *= 0.97;
        }
        pos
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

//! `knowledge-graph@1`: a live force-directed layout (profile
//! `patchwork-architecture:knowledge-graph`).

use super::SPACING;
use crate::scene::{Point, Scene};
use crate::{sim, RenderPlugin};

/// Minimum distance between laid-out nodes, enforced by the overlap-removal pass.
const MIN_SEPARATION: f32 = SPACING * 0.5;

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

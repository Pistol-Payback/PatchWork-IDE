//! Live force-directed simulation for the knowledge graph: a port of d3-force (ISC;
//! `references/d3-force/src/{simulation,manyBody,link,collide,x,y}.js`) with Neo4j Browser's
//! settings (`references/neo4j-browser/src/neo4j-arc/graph-visualization/constants.ts`), so the
//! render window feels like Neo4j: links act as springs, nodes repel and never overlap, an
//! `alpha` temperature cools the motion until it stops, and dragging a node pins it to the
//! pointer and reheats the graph so its neighbours flow around it.
//!
//! Differences from d3: the many-body force is exact (O(n²)) rather than Barnes–Hut, since one
//! graph level holds tens of nodes, not thousands; integration is in f32.

use crate::scene::{Point, Scene};

/// Neo4j Browser's constants (world units: node radius 28).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Params {
    /// Friction: velocities are multiplied by `1 - velocity_decay` each tick.
    pub velocity_decay: f32,
    /// Many-body strength (negative repels).
    pub charge: f32,
    /// Pull towards the origin, per axis.
    pub center: f32,
    pub node_radius: f32,
    /// Collision radius beyond the node radius.
    pub collide_margin: f32,
    /// Link rest length beyond the two radii.
    pub link_distance: f32,
    pub alpha_min: f32,
    pub alpha_decay: f32,
    /// Alpha when a drag starts, and the target it holds while dragging.
    pub drag_alpha: f32,
    pub drag_alpha_target: f32,
    /// Whether forces act at all (`false`: a fixed layout whose nodes can still be dragged).
    pub forces: bool,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            velocity_decay: 0.4,
            charge: -400.0,
            center: 0.03,
            node_radius: 28.0,
            collide_margin: 25.0,
            link_distance: 90.0,
            alpha_min: 0.05,
            // d3: 1 - 0.001^(1/300), about 300 ticks from 1 to 0.001.
            alpha_decay: 1.0 - 0.001f32.powf(1.0 / 300.0),
            drag_alpha: 0.8,
            drag_alpha_target: 0.09,
            forces: true,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Link {
    source: usize,
    target: usize,
    distance: f32,
    strength: f32,
    /// Share of the correction applied to the target (by degree, as d3).
    bias: f32,
}

#[derive(Debug, Clone)]
pub struct Simulation {
    pub params: Params,
    pub pos: Vec<Point>,
    vel: Vec<Point>,
    /// Pinned positions (`fx`, `fy` in d3): dragged nodes stay where they are dropped.
    pinned: Vec<Option<Point>>,
    links: Vec<Link>,
    pub alpha: f32,
    alpha_target: f32,
    /// d3's LCG, for the tiny jiggle that separates coincident nodes.
    seed: u32,
}

/// Neo4j's initial layout: a circle sized to the node count.
pub fn circle(n: usize, link_distance: f32) -> Vec<Point> {
    let radius = (n as f32 * link_distance / 2.0) / std::f32::consts::TAU;
    (0..n)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / n.max(1) as f32;
            Point {
                x: radius * a.cos(),
                y: radius * a.sin(),
            }
        })
        .collect()
}

impl Simulation {
    /// A simulation over the scene's nodes, starting from `start` (or Neo4j's circle), with one
    /// link per connected pair of nodes. `pins` fixes nodes at given positions.
    pub fn new(
        scene: &Scene,
        start: Option<Vec<Point>>,
        pins: &[(usize, Point)],
        params: Params,
    ) -> Simulation {
        let n = scene.nodes.len();
        let mut pos = start
            .filter(|s| s.len() == n)
            .unwrap_or_else(|| circle(n, params.link_distance));
        let mut pinned = vec![None; n];
        for &(i, p) in pins.iter().filter(|(i, _)| *i < n) {
            pinned[i] = Some(p);
            pos[i] = p;
        }
        let index = |id: &str| scene.nodes.iter().position(|x| x.id == id);
        let mut pairs: Vec<(usize, usize)> = scene
            .edges
            .iter()
            .filter_map(|e| Some((index(&e.from)?, index(&e.to)?)))
            .filter(|(a, b)| a != b)
            .map(|(a, b)| (a.min(b), a.max(b)))
            .collect();
        pairs.sort_unstable();
        pairs.dedup();
        let mut count = vec![0u32; n];
        for &(a, b) in &pairs {
            count[a] += 1;
            count[b] += 1;
        }
        let r = params.node_radius;
        let links = pairs
            .iter()
            .map(|&(a, b)| Link {
                source: a,
                target: b,
                distance: r + r + params.link_distance,
                strength: 1.0 / count[a].min(count[b]) as f32,
                bias: count[a] as f32 / (count[a] + count[b]) as f32,
            })
            .collect();
        Simulation {
            params,
            vel: vec![Point { x: 0.0, y: 0.0 }; n],
            pos,
            pinned,
            links,
            alpha: 1.0,
            alpha_target: 0.0,
            seed: 1,
        }
    }

    fn jiggle(&mut self) -> f32 {
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        (self.seed as f32 / 4_294_967_296.0 - 0.5) * 1e-6
    }

    /// Still moving: alpha has not cooled below `alpha_min`, or a drag holds it up.
    pub fn running(&self) -> bool {
        self.params.forces
            && (self.alpha >= self.params.alpha_min || self.alpha_target >= self.params.alpha_min)
    }

    /// One d3 tick: cool alpha, apply forces to velocities, integrate (pinned nodes stay put).
    pub fn tick(&mut self) {
        let n = self.pos.len();
        let p = self.params;
        self.alpha += (self.alpha_target - self.alpha) * p.alpha_decay;
        let alpha = self.alpha;
        if p.forces {
            // Links (springs), d3 forceLink with degree-based strength and bias.
            for li in 0..self.links.len() {
                let l = self.links[li];
                let (s, t) = (l.source, l.target);
                let mut x = self.pos[t].x + self.vel[t].x - self.pos[s].x - self.vel[s].x;
                let mut y = self.pos[t].y + self.vel[t].y - self.pos[s].y - self.vel[s].y;
                if x == 0.0 {
                    x = self.jiggle();
                }
                if y == 0.0 {
                    y = self.jiggle();
                }
                let d = (x * x + y * y).sqrt();
                let k = (d - l.distance) / d * alpha * l.strength;
                let (x, y) = (x * k, y * k);
                self.vel[t].x -= x * l.bias;
                self.vel[t].y -= y * l.bias;
                self.vel[s].x += x * (1.0 - l.bias);
                self.vel[s].y += y * (1.0 - l.bias);
            }
            // Many-body charge, exact (d3 forceManyBody with theta = 0, distanceMin 1).
            for i in 0..n {
                for j in 0..n {
                    if i == j {
                        continue;
                    }
                    let mut x = self.pos[j].x - self.pos[i].x;
                    let mut y = self.pos[j].y - self.pos[i].y;
                    let mut l2 = x * x + y * y;
                    if x == 0.0 {
                        x = self.jiggle();
                        l2 += x * x;
                    }
                    if y == 0.0 {
                        y = self.jiggle();
                        l2 += y * y;
                    }
                    if l2 < 1.0 {
                        l2 = l2.sqrt();
                    }
                    let w = p.charge * alpha / l2;
                    self.vel[i].x += x * w;
                    self.vel[i].y += y * w;
                }
            }
            // Gentle pull to the origin (d3 forceX / forceY).
            for i in 0..n {
                self.vel[i].x -= self.pos[i].x * p.center * alpha;
                self.vel[i].y -= self.pos[i].y * p.center * alpha;
            }
            // Collisions on predicted positions (d3 forceCollide, equal radii).
            let r = p.node_radius + p.collide_margin;
            for i in 0..n {
                for j in (i + 1)..n {
                    let mut x = self.pos[i].x + self.vel[i].x - self.pos[j].x - self.vel[j].x;
                    let mut y = self.pos[i].y + self.vel[i].y - self.pos[j].y - self.vel[j].y;
                    let mut l2 = x * x + y * y;
                    let rr = r + r;
                    if l2 < rr * rr {
                        if x == 0.0 {
                            x = self.jiggle();
                            l2 += x * x;
                        }
                        if y == 0.0 {
                            y = self.jiggle();
                            l2 += y * y;
                        }
                        let l = l2.sqrt();
                        let k = (rr - l) / l;
                        let (x, y) = (x * k * 0.5, y * k * 0.5);
                        self.vel[i].x += x;
                        self.vel[i].y += y;
                        self.vel[j].x -= x;
                        self.vel[j].y -= y;
                    }
                }
            }
        }
        let keep = 1.0 - p.velocity_decay;
        for i in 0..n {
            match self.pinned[i] {
                Some(f) => {
                    self.pos[i] = f;
                    self.vel[i] = Point { x: 0.0, y: 0.0 };
                }
                None => {
                    self.vel[i].x *= keep;
                    self.vel[i].y *= keep;
                    self.pos[i].x += self.vel[i].x;
                    self.pos[i].y += self.vel[i].y;
                }
            }
        }
    }

    /// Neo4j's precompute: tick without drawing until cool (or `max` ticks), so the first frame
    /// is already readable; the rest of the motion is animated.
    pub fn precompute(&mut self, until_alpha: f32, max: usize) {
        for _ in 0..max {
            if !self.params.forces || self.alpha < until_alpha {
                break;
            }
            self.tick();
        }
    }

    /// Start dragging node `i`: reheat so neighbours follow (Neo4j's drag alpha and target).
    pub fn drag_start(&mut self, i: usize) {
        if i < self.pos.len() {
            self.pinned[i] = Some(self.pos[i]);
            self.alpha = self.alpha.max(self.params.drag_alpha);
            self.alpha_target = self.params.drag_alpha_target;
        }
    }

    /// Move the dragged node to world point `p` (pinned there).
    pub fn drag_to(&mut self, i: usize, p: Point) {
        if i < self.pos.len() {
            self.pinned[i] = Some(p);
            self.pos[i] = p;
        }
    }

    /// End a drag: the graph cools down; the node stays pinned where it was dropped (Neo4j).
    pub fn drag_end(&mut self) {
        self.alpha_target = 0.0;
    }

    pub fn pinned(&self) -> impl Iterator<Item = (usize, Point)> + '_ {
        self.pinned
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.map(|p| (i, p)))
    }

    /// Release every pin and reheat: the graph lays itself out again.
    pub fn unpin_all(&mut self) {
        self.pinned.iter_mut().for_each(|p| *p = None);
        self.alpha = 1.0;
        self.alpha_target = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{SceneEdge, SceneNode};
    use pw_plugins::render::NodeShape;

    fn scene(n: usize, edges: &[(usize, usize)]) -> Scene {
        let node = |i: usize| SceneNode {
            id: format!("n{i}"),
            ty: "t".into(),
            label: format!("n{i}"),
            shape: NodeShape::Circle,
            icon: None,
            enterable: false,
            outside: false,
        };
        Scene {
            profile: "p".into(),
            plugin: "knowledge-graph@1".into(),
            focus: None,
            breadcrumb: vec![],
            outside_cut: 0,
            nodes: (0..n).map(node).collect(),
            edges: edges
                .iter()
                .map(|&(a, b)| SceneEdge {
                    from: format!("n{a}"),
                    to: format!("n{b}"),
                    blocks: vec![format!("e{a}{b}")],
                    keys: vec![],
                    link: None,
                })
                .collect(),
        }
    }

    fn dist(a: Point, b: Point) -> f32 {
        ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
    }

    #[test]
    fn settles_with_links_near_rest_length_and_no_overlaps() {
        let s = scene(6, &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 0)]);
        let mut sim = Simulation::new(&s, None, &[], Params::default());
        let mut ticks = 0;
        while sim.running() && ticks < 1000 {
            sim.tick();
            ticks += 1;
        }
        assert!(
            !sim.running() && ticks < 400,
            "cools and stops ({ticks} ticks)"
        );
        for i in 0..6 {
            for j in (i + 1)..6 {
                assert!(dist(sim.pos[i], sim.pos[j]) > 2.0 * 28.0, "no overlap");
            }
            let j = (i + 1) % 6;
            let d = dist(sim.pos[i], sim.pos[j]);
            assert!(d > 80.0 && d < 260.0, "linked nodes near rest length: {d}");
        }
    }

    #[test]
    fn dragging_pins_the_node_and_reheats_its_neighbours() {
        let s = scene(3, &[(0, 1), (1, 2)]);
        let mut sim = Simulation::new(&s, None, &[], Params::default());
        sim.precompute(0.0, 500);
        assert!(!sim.running());
        let before = sim.pos[1];
        sim.drag_start(0);
        assert!(sim.running(), "a drag reheats the graph");
        let target = Point {
            x: sim.pos[0].x + 400.0,
            y: sim.pos[0].y,
        };
        for _ in 0..60 {
            sim.drag_to(0, target);
            sim.tick();
        }
        assert_eq!(sim.pos[0], target, "the dragged node follows the pointer");
        assert!(dist(sim.pos[1], before) > 50.0, "its neighbour followed");
        sim.drag_end();
        for _ in 0..400 {
            sim.tick();
        }
        assert!(!sim.running(), "cools down after the drag");
        assert_eq!(sim.pos[0], target, "dropped nodes stay pinned");
        assert_eq!(sim.pinned().count(), 1);
        sim.unpin_all();
        assert!(sim.running() && sim.pinned().count() == 0);
    }

    #[test]
    fn deterministic_and_static_without_forces() {
        let s = scene(4, &[(0, 1)]);
        let run = || {
            let mut sim = Simulation::new(&s, None, &[], Params::default());
            sim.precompute(0.0, 300);
            sim.pos
        };
        assert_eq!(run(), run());
        let fixed = Params {
            forces: false,
            ..Params::default()
        };
        let start = vec![Point { x: 1.0, y: 2.0 }; 4];
        let mut sim = Simulation::new(&s, Some(start.clone()), &[], fixed);
        assert!(!sim.running());
        sim.tick();
        assert_eq!(sim.pos, start, "a fixed layout does not move by itself");
        sim.drag_start(2);
        sim.drag_to(2, Point { x: 9.0, y: 9.0 });
        sim.tick();
        assert_eq!(
            sim.pos[2],
            Point { x: 9.0, y: 9.0 },
            "but nodes can be dragged"
        );
    }
}

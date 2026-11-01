//! Layout quality: nodes must not pile up on each other.

use pw_plugins::render::NodeShape;
use pw_render::scene::{Scene, SceneEdge, SceneNode};
use pw_render::{KnowledgeGraph, RenderPlugin};

/// `n` nodes with `m` edges: a ring plus pseudo-random chords (connected).
fn graph(n: usize, m: usize) -> Scene {
    let nodes = (0..n)
        .map(|i| SceneNode {
            id: format!("s{i}"),
            ty: "t".into(),
            label: String::new(),
            shape: NodeShape::Circle,
            icon: None,
            enterable: false,
            outside: false,
        })
        .collect();
    let edges = (0..m)
        .map(|j| {
            let a = j % n;
            let b = (a + 1 + (j * j * 31 + j * 17) % (n - 1)) % n;
            SceneEdge {
                from: format!("s{b}"),
                to: format!("s{a}"),
                blocks: vec![],
                keys: vec![],
                link: None,
            }
        })
        .collect();
    Scene {
        profile: String::new(),
        plugin: String::new(),
        focus: None,
        breadcrumb: vec![],
        outside_cut: 0,
        nodes,
        edges,
    }
}

fn min_distance(scene: &Scene) -> f32 {
    let p = KnowledgeGraph::default().layout(scene);
    let mut best = f32::MAX;
    for i in 0..p.len() {
        for j in (i + 1)..p.len() {
            best = best.min(((p[i].x - p[j].x).powi(2) + (p[i].y - p[j].y).powi(2)).sqrt());
        }
    }
    best
}

#[test]
fn knowledge_graph_keeps_nodes_apart() {
    for (n, m) in [(10, 15), (40, 80), (120, 240)] {
        let d = min_distance(&graph(n, m));
        // Ideal spacing is 120 scene units; the overlap-removal pass guarantees half of it.
        assert!(
            d > 59.0,
            "{n} nodes / {m} edges: two nodes only {d:.1} apart"
        );
    }
}

#[test]
fn disconnected_nodes_stay_near_the_rest() {
    // 40 connected nodes plus one with no edges at all (like a System with no Stitches).
    let mut s = graph(40, 80);
    s.nodes.push(SceneNode {
        id: "lonely".into(),
        ty: "t".into(),
        label: String::new(),
        shape: NodeShape::Circle,
        icon: None,
        enterable: false,
        outside: false,
    });
    let p = KnowledgeGraph::default().layout(&s);
    let n = p.len() as f32;
    let (cx, cy) = p
        .iter()
        .fold((0.0, 0.0), |a, q| (a.0 + q.x / n, a.1 + q.y / n));
    let dist = |q: &pw_render::scene::Point| ((q.x - cx).powi(2) + (q.y - cy).powi(2)).sqrt();
    let spread = p[..40].iter().map(dist).fold(0.0f32, f32::max);
    let lonely = dist(&p[40]);
    assert!(
        lonely <= 1.6 * spread,
        "isolated node at {lonely:.0} vs cluster radius {spread:.0}"
    );
}

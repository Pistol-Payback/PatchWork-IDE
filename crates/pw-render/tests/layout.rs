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
            enterable: false,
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
                link: None,
            }
        })
        .collect();
    Scene {
        profile: String::new(),
        plugin: String::new(),
        focus: None,
        breadcrumb: vec![],
        nodes,
        edges,
        card: None,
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
        // Ideal spacing is 120 scene units. Plain Fruchterman–Reingold leaves some pairs at
        // ~0.45× that on denser graphs; an overlap-removal pass is on the roadmap. Never on top.
        assert!(
            d > 48.0,
            "{n} nodes / {m} edges: two nodes only {d:.1} apart"
        );
    }
}

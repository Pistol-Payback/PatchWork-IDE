//! View maths for the render window: camera, zoom/pan, hit-testing and the
//! per-frame draw list. Pure and deterministic; the GPU module only uploads what this builds.

use crate::scene::{Point, Scene};

/// Screen rectangle in surface pixels: `[x, y, w, h]`.
pub type Rect = [f32; 4];

/// World → surface pixels: `px = world * scale + offset`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub scale: f32,
    pub offset: [f32; 2],
}

impl Camera {
    /// Surface pixels → world.
    pub fn to_world(&self, px: [f32; 2]) -> Point {
        Point {
            x: (px[0] - self.offset[0]) / self.scale,
            y: (px[1] - self.offset[1]) / self.scale,
        }
    }

    pub fn to_screen(&self, p: Point) -> [f32; 2] {
        [
            p.x * self.scale + self.offset[0],
            p.y * self.scale + self.offset[1],
        ]
    }
}

/// User zoom and pan on top of the fitted camera.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewState {
    pub zoom: f32,
    pub pan: [f32; 2],
}

impl Default for ViewState {
    fn default() -> Self {
        ViewState {
            zoom: 1.0,
            pan: [0.0, 0.0],
        }
    }
}

impl ViewState {
    /// Zoom by `factor` keeping the world point under `anchor` (surface px) fixed.
    pub fn zoom_at(&mut self, region: Rect, positions: &[Point], anchor: [f32; 2], factor: f32) {
        let before = camera(region, positions, *self);
        let world = [
            (anchor[0] - before.offset[0]) / before.scale,
            (anchor[1] - before.offset[1]) / before.scale,
        ];
        self.zoom = (self.zoom * factor).clamp(0.05, 40.0);
        let after = camera(region, positions, *self);
        let moved = [
            world[0] * after.scale + after.offset[0],
            world[1] * after.scale + after.offset[1],
        ];
        self.pan[0] += anchor[0] - moved[0];
        self.pan[1] += anchor[1] - moved[1];
    }
}

const FIT_PADDING: f32 = 60.0;

/// Camera that fits every position into `region`.
pub fn fit(region: Rect, positions: &[Point]) -> Camera {
    let center = [region[0] + region[2] / 2.0, region[1] + region[3] / 2.0];
    if positions.is_empty() {
        return Camera {
            scale: 1.0,
            offset: center,
        };
    }
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in positions {
        lo = [lo[0].min(p.x), lo[1].min(p.y)];
        hi = [hi[0].max(p.x), hi[1].max(p.y)];
    }
    let span = [(hi[0] - lo[0]).max(1.0), (hi[1] - lo[1]).max(1.0)];
    let usable = [
        (region[2] - 2.0 * FIT_PADDING).max(1.0),
        (region[3] - 2.0 * FIT_PADDING).max(1.0),
    ];
    // A single node (or a tight cluster) is not blown up to fill the window.
    let scale = (usable[0] / span[0]).min(usable[1] / span[1]).min(1.5);
    let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    Camera {
        scale,
        offset: [center[0] - mid[0] * scale, center[1] - mid[1] * scale],
    }
}

/// The fitted camera with the user's zoom (about the region centre) and pan applied.
pub fn camera(region: Rect, positions: &[Point], view: ViewState) -> Camera {
    let f = fit(region, positions);
    let c = [region[0] + region[2] / 2.0, region[1] + region[3] / 2.0];
    Camera {
        scale: f.scale * view.zoom,
        offset: [
            c[0] + (f.offset[0] - c[0]) * view.zoom + view.pan[0],
            c[1] + (f.offset[1] - c[1]) * view.zoom + view.pan[1],
        ],
    }
}

/// Node radius in px: 28 world units, clamped so nodes stay clickable and never swamp the view.
pub fn node_radius(cam: Camera) -> f32 {
    (28.0 * cam.scale).clamp(6.0, 26.0)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    /// Index into `scene.nodes`.
    Node(usize),
    /// Index into `scene.edges`.
    Edge(usize),
}

fn segment_distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len2 = d[0] * d[0] + d[1] * d[1];
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let q = [a[0] + d[0] * t, a[1] + d[1] * t];
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt()
}

/// What is under surface pixel `px`: nodes (nearest), then edges (within 6 px).
pub fn hit_test(scene: &Scene, positions: &[Point], cam: Camera, px: [f32; 2]) -> Option<Hit> {
    let r = node_radius(cam) + 2.0;
    let node = positions
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let s = cam.to_screen(*p);
            (i, (s[0] - px[0]).powi(2) + (s[1] - px[1]).powi(2))
        })
        .filter(|&(_, d2)| d2 <= r * r)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((i, _)) = node {
        return Some(Hit::Node(i));
    }
    let index = |id: &str| scene.nodes.iter().position(|n| n.id == id);
    scene
        .edges
        .iter()
        .enumerate()
        .filter_map(|(k, e)| {
            let (a, b) = (index(&e.from)?, index(&e.to)?);
            Some((
                k,
                segment_distance(px, cam.to_screen(positions[a]), cam.to_screen(positions[b])),
            ))
        })
        .filter(|&(_, d)| d <= 6.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _)| Hit::Edge(k))
}

/// One instanced primitive. Circles and lines are in world units through the camera; rects
/// are screen-space (overlays).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "gpu", derive(bytemuck::Pod, bytemuck::Zeroable))]
pub struct Prim {
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub color: [f32; 4],
    /// Circle: radius px. Line: width px. Rect: unused.
    pub size: f32,
    /// 0 circle, 1 line, 2 screen rect (`a` = min corner px, `b` = max corner px).
    pub kind: u32,
    pub _pad: [u32; 2],
}

impl Prim {
    fn circle(p: Point, r: f32, color: [f32; 4]) -> Prim {
        Prim {
            a: [p.x, p.y],
            b: [p.x, p.y],
            color,
            size: r,
            kind: 0,
            _pad: [0; 2],
        }
    }
    fn line(p: Point, q: Point, w: f32, color: [f32; 4]) -> Prim {
        Prim {
            a: [p.x, p.y],
            b: [q.x, q.y],
            color,
            size: w,
            kind: 1,
            _pad: [0; 2],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub text: String,
    /// Surface px: top-left for `centered = false`, top-centre otherwise.
    pub pos: [f32; 2],
    pub size: f32,
    pub color: [f32; 4],
    pub centered: bool,
}

/// What the window highlights.
#[derive(Debug, Clone, Default)]
pub struct Highlight<'a> {
    /// The primary selection (last clicked).
    pub selected: Option<&'a str>,
    /// Every selected block (Nif Kit multi-selection), including the primary.
    pub multi: &'a [String],
    pub hovered: Option<&'a Hit>,
    /// The isolation island for the current selection (ADR 0005), if any.
    pub island: Option<&'a IslandView>,
    /// Run results per block (ADR 0008): halos on Systems with errors, warnings or evidence.
    pub status: Option<&'a StatusView>,
}

/// A block's run status as the window shows it (its subtree's roll-up).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Evidence and no problems.
    Ok,
    Warning(u32),
    Error(u32),
}

pub type StatusView = std::collections::HashMap<String, Status>;

/// What the render window needs from an isolation plan: who is inside, and which crossing
/// blocks are entry points (inbound) or dependencies (outbound).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IslandView {
    pub members: std::collections::HashSet<String>,
    pub inbound: std::collections::HashSet<String>,
    pub outbound: std::collections::HashSet<String>,
}

/// Nif Kit tokens (`tokens.css`) as linear-free sRGB floats.
pub mod palette {
    pub const CREAM: [f32; 4] = [0.910, 0.847, 0.765, 1.0];
    pub const BLUE: [f32; 4] = [0.482, 0.729, 0.941, 1.0];
    pub const YELLOW: [f32; 4] = [0.969, 0.816, 0.427, 1.0];
    pub const CHARCOAL: [f32; 4] = [0.161, 0.161, 0.180, 1.0];
    pub const EDGE: [f32; 4] = [1.0, 1.0, 1.0, 0.32];
    /// Inbound crossings (entry points): Nif Kit green.
    pub const GREEN: [f32; 4] = [0.482, 0.914, 0.671, 1.0];
    /// Outbound crossings (dependencies): Nif Kit red.
    pub const RED: [f32; 4] = [0.953, 0.455, 0.416, 1.0];
    pub const BACKGROUND: [f64; 3] = [0.0, 0.0, 0.0];
}

/// Build the frame: edges, direction markers, nodes, labels.
pub fn frame(
    scene: &Scene,
    positions: &[Point],
    cam: Camera,
    hl: &Highlight,
) -> (Vec<Prim>, Vec<Label>) {
    use palette::*;
    let mut prims = Vec::with_capacity(scene.edges.len() * 2 + scene.nodes.len() * 2 + 32);
    let mut labels = Vec::new();
    let r = node_radius(cam);
    let index = |id: &str| scene.nodes.iter().position(|n| n.id == id);
    for (k, e) in scene.edges.iter().enumerate() {
        let (Some(a), Some(b)) = (index(&e.from), index(&e.to)) else {
            continue;
        };
        let selected = hl.selected.is_some_and(|s| e.blocks.iter().any(|x| x == s));
        let hovered = hl.hovered == Some(&Hit::Edge(k));
        let crossing =
            |set: &std::collections::HashSet<String>| e.blocks.iter().any(|x| set.contains(x));
        let (outbound, inbound) = hl.island.map_or((false, false), |i| {
            (crossing(&i.outbound), crossing(&i.inbound))
        });
        let outside = hl
            .island
            .is_some_and(|i| !i.members.contains(&e.from) && !i.members.contains(&e.to));
        let color = if selected {
            YELLOW
        } else if hovered {
            CREAM
        } else if outbound {
            RED
        } else if inbound {
            GREEN
        } else if outside {
            [1.0, 1.0, 1.0, 0.1]
        } else {
            EDGE
        };
        let width = if selected || hovered {
            3.0
        } else if inbound || outbound {
            2.5
        } else {
            1.5
        };
        let (p, q) = (positions[a], positions[b]);
        prims.push(Prim::line(p, q, width, color));
        // Direction marker just outside the target node.
        let (sp, sq) = (cam.to_screen(p), cam.to_screen(q));
        let len = ((sq[0] - sp[0]).powi(2) + (sq[1] - sp[1]).powi(2))
            .sqrt()
            .max(1.0);
        let t = (1.0 - (r + 6.0) / len).clamp(0.0, 1.0);
        let m = Point {
            x: p.x + (q.x - p.x) * t,
            y: p.y + (q.y - p.y) * t,
        };
        prims.push(Prim::circle(m, 3.5, [color[0], color[1], color[2], 1.0]));
        if e.blocks.len() > 1 {
            let mid = cam.to_screen(Point {
                x: (p.x + q.x) / 2.0,
                y: (p.y + q.y) / 2.0,
            });
            labels.push(Label {
                text: format!("×{}", e.blocks.len()),
                pos: [mid[0], mid[1] - 16.0],
                size: 12.0,
                color: CREAM,
                centered: true,
            });
        }
    }
    for (i, n) in scene.nodes.iter().enumerate() {
        let p = positions[i];
        let selected = hl.selected == Some(n.id.as_str()) || hl.multi.contains(&n.id);
        let hovered = hl.hovered == Some(&Hit::Node(i));
        let dimmed = hl.island.is_some_and(|isl| !isl.members.contains(&n.id));
        let fade = |c: [f32; 4]| {
            if dimmed {
                [c[0], c[1], c[2], c[3] * 0.3]
            } else {
                c
            }
        };
        let status = hl.status.and_then(|s| s.get(&n.id)).copied();
        match status {
            Some(Status::Error(_)) | Some(Status::Warning(_)) => {
                let c = if matches!(status, Some(Status::Error(_))) {
                    RED
                } else {
                    YELLOW
                };
                prims.push(Prim::circle(p, r + 10.0, fade([c[0], c[1], c[2], 0.28])));
                prims.push(Prim::circle(p, r + 7.0, fade(c)));
                prims.push(Prim::circle(p, r + 5.0, [0.0, 0.0, 0.0, 1.0]));
            }
            Some(Status::Ok) => {
                prims.push(Prim::circle(p, r + 6.0, fade(GREEN)));
                prims.push(Prim::circle(p, r + 5.0, [0.0, 0.0, 0.0, 1.0]));
            }
            None => {}
        }
        if n.enterable {
            prims.push(Prim::circle(
                p,
                r + 3.0,
                fade(if selected { YELLOW } else { CREAM }),
            ));
            prims.push(Prim::circle(p, r + 1.5, [0.0, 0.0, 0.0, 1.0]));
        }
        let fill = if selected {
            YELLOW
        } else if hovered {
            [0.62, 0.81, 0.97, 1.0]
        } else {
            BLUE
        };
        prims.push(Prim::circle(p, r, fade(fill)));
        let s = cam.to_screen(p);
        labels.push(Label {
            text: n.label.clone(),
            pos: [s[0], s[1] + r + 6.0],
            size: 13.0,
            color: if dimmed {
                [CREAM[0], CREAM[1], CREAM[2], 0.4]
            } else {
                CREAM
            },
            centered: true,
        });
        let count = match status {
            Some(Status::Error(n)) => {
                Some((format!("{n} error{}", if n == 1 { "" } else { "s" }), RED))
            }
            Some(Status::Warning(n)) => Some((
                format!("{n} warning{}", if n == 1 { "" } else { "s" }),
                YELLOW,
            )),
            _ => None,
        };
        if let Some((text, color)) = count {
            labels.push(Label {
                text,
                pos: [s[0], s[1] + r + 22.0],
                size: 11.0,
                color: fade(color),
                centered: true,
            });
        }
    }
    (prims, labels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{SceneEdge, SceneNode};
    use pw_plugins::render::NodeShape;

    fn scene() -> (Scene, Vec<Point>) {
        let node = |id: &str| SceneNode {
            id: id.into(),
            ty: "t".into(),
            label: id.into(),
            shape: NodeShape::Circle,
            enterable: false,
        };
        let s = Scene {
            profile: "p".into(),
            plugin: "knowledge-graph@1".into(),
            focus: None,
            breadcrumb: vec![],
            nodes: vec![node("a"), node("b")],
            edges: vec![SceneEdge {
                from: "a".into(),
                to: "b".into(),
                blocks: vec!["s1".into(), "s2".into()],
                link: None,
            }],
        };
        (
            s,
            vec![Point { x: 0.0, y: 0.0 }, Point { x: 400.0, y: 0.0 }],
        )
    }

    const REGION: Rect = [0.0, 0.0, 800.0, 600.0];

    #[test]
    fn fit_centres_the_layout() {
        let (_, pos) = scene();
        let cam = fit(REGION, &pos);
        let mid = cam.to_screen(Point { x: 200.0, y: 0.0 });
        assert!((mid[0] - 400.0).abs() < 0.01 && (mid[1] - 300.0).abs() < 0.01);
    }

    #[test]
    fn zoom_keeps_the_anchor_fixed() {
        let (_, pos) = scene();
        let mut v = ViewState::default();
        let before = camera(REGION, &pos, v).to_screen(pos[1]);
        v.zoom_at(REGION, &pos, before, 2.5);
        let after = camera(REGION, &pos, v).to_screen(pos[1]);
        assert!((before[0] - after[0]).abs() < 0.01 && (before[1] - after[1]).abs() < 0.01);
    }

    #[test]
    fn hits_prefer_nodes_then_edges() {
        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        assert_eq!(
            hit_test(&s, &pos, cam, cam.to_screen(pos[0])),
            Some(Hit::Node(0))
        );
        let mid = cam.to_screen(Point { x: 200.0, y: 2.0 });
        assert_eq!(hit_test(&s, &pos, cam, mid), Some(Hit::Edge(0)));
        assert_eq!(hit_test(&s, &pos, cam, [5.0, 590.0]), None);
    }

    #[test]
    fn run_status_draws_halos_and_counts() {
        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        let mut status = StatusView::new();
        status.insert("a".into(), Status::Error(2));
        status.insert("b".into(), Status::Ok);
        let hl = Highlight {
            status: Some(&status),
            ..Highlight::default()
        };
        let (prims, labels) = frame(&s, &pos, cam, &hl);
        let plain = frame(&s, &pos, cam, &Highlight::default());
        assert!(prims.len() > plain.0.len(), "halos add rings");
        assert!(labels
            .iter()
            .any(|l| l.text == "2 errors" && l.color == palette::RED));
    }

    #[test]
    fn frame_highlights_selected_stitch_edge_and_counts_merged() {
        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        let (prims, labels) = frame(
            &s,
            &pos,
            cam,
            &Highlight {
                multi: &[],
                island: None,
                status: None,
                selected: Some("s2"),
                hovered: None,
            },
        );
        assert_eq!(prims[0].kind, 1);
        assert_eq!(prims[0].color, palette::YELLOW);
        assert!(labels.iter().any(|l| l.text == "×2"));
    }

    #[test]
    fn island_colours_crossings_and_dims_outsiders() {
        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        let island = IslandView {
            members: ["a".to_owned()].into(),
            inbound: Default::default(),
            outbound: ["s1".to_owned()].into(),
        };
        let multi = vec!["a".to_owned()];
        let hl = Highlight {
            selected: None,
            multi: &multi,
            hovered: None,
            island: Some(&island),
            status: None,
        };
        let (prims, _) = frame(&s, &pos, cam, &hl);
        assert_eq!(
            prims[0].color,
            palette::RED,
            "edge carrying an outbound crossing"
        );
        let nodes: Vec<_> = prims
            .iter()
            .filter(|p| p.kind == 0 && p.size > 5.0)
            .collect();
        assert_eq!(nodes[0].color, palette::YELLOW, "selected island root");
        assert!(nodes[1].color[3] < 0.5, "node outside the island is dimmed");
    }
}

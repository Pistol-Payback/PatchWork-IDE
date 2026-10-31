//! View maths for the render window: camera, zoom/pan, selection cards, hit-testing and the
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
pub struct CardRow {
    /// Clickable block, or `None` for a section heading.
    pub block: Option<String>,
    pub text: String,
    pub rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CardLayout {
    pub node: String,
    pub rect: Rect,
    pub rows: Vec<CardRow>,
}

const CARD_WIDTH: f32 = 240.0;
const ROW_HEIGHT: f32 = 20.0;
const CARD_PAD: f32 = 8.0;
const CARD_MAX_ROWS: usize = 16;

/// Lay out the selection card (scene `card`) beside its node, kept inside `region`.
/// `name` maps a block id to its display name; `heading` maps a link label to a heading.
pub fn card_layout(
    scene: &Scene,
    positions: &[Point],
    cam: Camera,
    region: Rect,
    name: impl Fn(&str) -> String,
    heading: impl Fn(&str, bool) -> String,
) -> Option<CardLayout> {
    let card = scene.card.as_ref()?;
    let i = scene.nodes.iter().position(|n| n.id == card.node)?;
    let mut entries: Vec<(Option<String>, String)> = Vec::new();
    let sections = card
        .outgoing
        .iter()
        .map(|s| (s, false))
        .chain(card.incoming.iter().map(|s| (s, true)));
    for ((label, ids), incoming) in sections {
        if ids.is_empty() {
            continue;
        }
        entries.push((None, heading(label, incoming)));
        for id in ids {
            entries.push((Some(id.clone()), name(id)));
        }
    }
    if entries.is_empty() {
        entries.push((None, "No Stitches".into()));
    }
    let extra = entries.len().saturating_sub(CARD_MAX_ROWS);
    entries.truncate(CARD_MAX_ROWS);
    if extra > 0 {
        entries.push((None, format!("+{extra} more (see Concept Tree)")));
    }
    let p = cam.to_screen(positions[i]);
    let r = node_radius(cam);
    let h = entries.len() as f32 * ROW_HEIGHT + 2.0 * CARD_PAD;
    let mut x = p[0] + r + 14.0;
    if x + CARD_WIDTH > region[0] + region[2] - 4.0 {
        x = p[0] - r - 14.0 - CARD_WIDTH;
    }
    let x = x.max(region[0] + 4.0);
    let y = (p[1] - h / 2.0).clamp(
        region[1] + 4.0,
        (region[1] + region[3] - h - 4.0).max(region[1] + 4.0),
    );
    let rows = entries
        .into_iter()
        .enumerate()
        .map(|(k, (block, text))| CardRow {
            block,
            text,
            rect: [
                x,
                y + CARD_PAD + k as f32 * ROW_HEIGHT,
                CARD_WIDTH,
                ROW_HEIGHT,
            ],
        })
        .collect();
    Some(CardLayout {
        node: card.node.clone(),
        rect: [x, y, CARD_WIDTH, h],
        rows,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    /// A clickable row on the selection card: the block it names.
    CardRow(String),
    /// Index into `scene.nodes`.
    Node(usize),
    /// Index into `scene.edges`.
    Edge(usize),
    /// Inside the card but not on a clickable row.
    Card,
}

fn inside(r: Rect, p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] <= r[0] + r[2] && p[1] >= r[1] && p[1] <= r[1] + r[3]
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

/// What is under surface pixel `px`: card, then nodes (nearest), then edges (within 6 px).
pub fn hit_test(
    scene: &Scene,
    positions: &[Point],
    cam: Camera,
    card: Option<&CardLayout>,
    px: [f32; 2],
) -> Option<Hit> {
    if let Some(c) = card {
        if inside(c.rect, px) {
            let row = c.rows.iter().find(|r| inside(r.rect, px));
            return Some(match row.and_then(|r| r.block.clone()) {
                Some(id) => Hit::CardRow(id),
                None => Hit::Card,
            });
        }
    }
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
/// are screen-space (card backgrounds).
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
    fn rect(r: Rect, color: [f32; 4]) -> Prim {
        Prim {
            a: [r[0], r[1]],
            b: [r[0] + r[2], r[1] + r[3]],
            color,
            size: 0.0,
            kind: 2,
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
    pub selected: Option<&'a str>,
    pub hovered: Option<&'a Hit>,
}

/// Nif Kit tokens (`tokens.css`) as linear-free sRGB floats.
pub mod palette {
    pub const CREAM: [f32; 4] = [0.910, 0.847, 0.765, 1.0];
    pub const BLUE: [f32; 4] = [0.482, 0.729, 0.941, 1.0];
    pub const YELLOW: [f32; 4] = [0.969, 0.816, 0.427, 1.0];
    pub const CHARCOAL: [f32; 4] = [0.161, 0.161, 0.180, 1.0];
    pub const EDGE: [f32; 4] = [1.0, 1.0, 1.0, 0.32];
    pub const BACKGROUND: [f64; 3] = [0.0, 0.0, 0.0];
}

/// Build the frame: edges, direction markers, nodes, labels, card.
pub fn frame(
    scene: &Scene,
    positions: &[Point],
    cam: Camera,
    card: Option<&CardLayout>,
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
        let color = if selected {
            YELLOW
        } else if hovered {
            CREAM
        } else {
            EDGE
        };
        let width = if selected || hovered { 3.0 } else { 1.5 };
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
        let selected = hl.selected == Some(n.id.as_str());
        let hovered = hl.hovered == Some(&Hit::Node(i));
        if n.enterable {
            prims.push(Prim::circle(
                p,
                r + 3.0,
                if selected { YELLOW } else { CREAM },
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
        prims.push(Prim::circle(p, r, fill));
        let s = cam.to_screen(p);
        labels.push(Label {
            text: n.label.clone(),
            pos: [s[0], s[1] + r + 6.0],
            size: 13.0,
            color: CREAM,
            centered: true,
        });
    }
    if let Some(c) = card {
        prims.push(Prim::rect(
            c.rect,
            [CHARCOAL[0], CHARCOAL[1], CHARCOAL[2], 0.97],
        ));
        prims.push(Prim::rect([c.rect[0], c.rect[1], 2.0, c.rect[3]], CREAM));
        for row in &c.rows {
            let hovered =
                matches!((hl.hovered, &row.block), (Some(Hit::CardRow(h)), Some(b)) if h == b);
            let selected = row.block.as_deref().is_some_and(|b| hl.selected == Some(b));
            if hovered || selected {
                prims.push(Prim::rect(
                    row.rect,
                    [1.0, 1.0, 1.0, if selected { 0.14 } else { 0.08 }],
                ));
            }
            let (color, size, indent) = match row.block {
                Some(_) => (if selected { YELLOW } else { CREAM }, 14.0, 18.0),
                None => ([CREAM[0], CREAM[1], CREAM[2], 0.6], 12.0, 10.0),
            };
            labels.push(Label {
                text: row.text.clone(),
                pos: [row.rect[0] + indent, row.rect[1] + 3.0],
                size,
                color,
                centered: false,
            });
        }
    }
    (prims, labels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Card, SceneEdge, SceneNode};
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
            card: Some(Card {
                node: "a".into(),
                outgoing: vec![("ownedStitches".into(), vec!["s1".into()])],
                incoming: vec![],
            }),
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
    fn hits_prefer_card_then_node_then_edge() {
        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        let card = card_layout(
            &s,
            &pos,
            cam,
            REGION,
            |id| id.to_uppercase(),
            |l, _| l.to_owned(),
        )
        .unwrap();
        assert_eq!(card.rows.len(), 2);
        let row = &card.rows[1];
        let in_row = [row.rect[0] + 5.0, row.rect[1] + 5.0];
        assert_eq!(
            hit_test(&s, &pos, cam, Some(&card), in_row),
            Some(Hit::CardRow("s1".into()))
        );
        assert_eq!(
            hit_test(&s, &pos, cam, None, cam.to_screen(pos[0])),
            Some(Hit::Node(0))
        );
        let mid = cam.to_screen(Point { x: 200.0, y: 2.0 });
        assert_eq!(hit_test(&s, &pos, cam, None, mid), Some(Hit::Edge(0)));
        assert_eq!(hit_test(&s, &pos, cam, None, [5.0, 590.0]), None);
    }

    #[test]
    fn frame_highlights_selected_stitch_edge_and_counts_merged() {
        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        let (prims, labels) = frame(
            &s,
            &pos,
            cam,
            None,
            &Highlight {
                selected: Some("s2"),
                hovered: None,
            },
        );
        assert_eq!(prims[0].kind, 1);
        assert_eq!(prims[0].color, palette::YELLOW);
        assert!(labels.iter().any(|l| l.text == "×2"));
    }
}

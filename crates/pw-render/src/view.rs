//! View maths for the render window: camera, zoom/pan, hit-testing and the
//! per-frame draw list. Pure and deterministic; the GPU module only uploads what this builds.

use crate::scene::{Point, Scene};
use pw_plugins::render::NodeIcon;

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

/// Node radius in px: 28 world units, clamped so nodes stay clickable and never swamp the view
/// (large enough at the top to hold their name, see [`inside_label`]).
pub fn node_radius(cam: Camera) -> f32 {
    (28.0 * cam.scale).clamp(6.0, 34.0)
}

/// Leaf nodes (nothing to enter) are drawn this much smaller than containers.
pub const LEAF_SCALE: f32 = 0.8;

/// The radius of node `n` at `cam`: containers full size, leaves smaller.
pub fn radius_of(n: &crate::scene::SceneNode, cam: Camera) -> f32 {
    let r = node_radius(cam);
    if n.enterable {
        r
    } else {
        r * LEAF_SCALE
    }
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
    let r = |i: usize| {
        scene
            .nodes
            .get(i)
            .map_or(node_radius(cam), |n| radius_of(n, cam))
            + 2.0
    };
    let node = positions
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let s = cam.to_screen(*p);
            (i, (s[0] - px[0]).powi(2) + (s[1] - px[1]).powi(2))
        })
        .filter(|&(i, d2)| d2 <= r(i) * r(i))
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
    /// 0 circle, 1 line, 2 screen rect (`a` = min corner px, `b` = max corner px), 3 arrowhead
    /// (`a` = base centre, `b` = tip, `size` = half-width px).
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
    /// A filled arrowhead from `base` (centre of its back) to `tip`, `half` px wide each side.
    fn arrow(base: Point, tip: Point, half: f32, color: [f32; 4]) -> Prim {
        Prim {
            a: [base.x, base.y],
            b: [tip.x, tip.y],
            color,
            size: half,
            kind: 3,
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
    /// Seconds since the window started: drives the direction flow on the hovered or selected
    /// edge.
    pub time: f32,
    /// Live activity: code changes on nodes and Stitch edges, by age.
    pub activity: Option<&'a ActivityView>,
    /// Nodes whose run evidence is stale (their code changed after the run): halos are greyed.
    pub stale: Option<&'a std::collections::HashSet<String>>,
    /// Stitches blocked for isolated testing: their edges are red.
    pub blocked: Option<&'a std::collections::HashSet<String>>,
    /// Nodes holding data the Work Space cannot place (code not there, a type no plugin
    /// defines, a missing target), with a short note ("code missing", "3 missing"): a dotted
    /// yellow ring and the note under the name.
    pub missing: Option<&'a std::collections::HashMap<String, String>>,
}

/// How long a change pulses, then how long its heat fades (seconds).
pub const PULSE_SECONDS: f32 = 1.5;
pub const HEAT_SECONDS: f32 = 120.0;

/// What kind of change lit a node or edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pulse {
    /// Code changed (an item, a call, a file).
    Change,
    /// A Stitch's own symbol changed shape, moved or went away.
    Boundary,
}

/// Live activity at the current level: per node id and per crossing block id (on the edges
/// that carry it), the age in seconds of its newest change.
#[derive(Debug, Clone, Default)]
pub struct ActivityView {
    pub nodes: std::collections::HashMap<String, (f32, Pulse)>,
    pub blocks: std::collections::HashMap<String, (f32, Pulse)>,
    /// Blast radius: nodes and Stitch blocks the change could affect (callers elsewhere), as
    /// (age, delay) seconds: the change ripples outward one call step per [`RIPPLE_STEP`].
    pub reach_nodes: std::collections::HashMap<String, (f32, f32)>,
    pub reach_blocks: std::collections::HashMap<String, (f32, f32)>,
}

/// Seconds a ripple takes to cross one call step (a Stitch) of the blast radius.
pub const RIPPLE_STEP: f32 = 0.6;
/// Seconds a node's burst takes: a core flash and sparks flying from the centre to the rim.
const BURST_SECONDS: f32 = 0.45;
/// Seconds the shock glow takes to spread out from the rim once the sparks hit it.
const SHOCK_SECONDS: f32 = 0.6;
/// Sparks in a node's burst, and particles in a Stitch's stream.
const SPARKS: usize = 14;
const PARTICLES: usize = 7;
/// Seconds between particles of a stream.
const PARTICLE_GAP: f32 = 0.06;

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

/// The app's tokens (`apps/desktop/dist/style.css`, from Nif Kit's `tokens.css`) as sRGB
/// floats. Nodes and plain edges are monochrome — charcoal and cream; colour is kept for what
/// needs it: the selected System's calls (received green, made orange, both ways cream),
/// blocked Stitches (red), live activity (violet, orange) and run status (red and yellow icons).
pub mod palette {
    pub const CREAM: [f32; 4] = [0.910, 0.847, 0.765, 1.0];
    pub const CHARCOAL: [f32; 4] = [0.161, 0.161, 0.180, 1.0];
    /// Node fill: `--surface-raised` (charcoal lifted 8% toward white).
    pub const NODE: [f32; 4] = [0.228, 0.228, 0.246, 1.0];
    /// Hovered node fill: charcoal lifted 16%.
    pub const NODE_HOVER: [f32; 4] = [0.295, 0.295, 0.311, 1.0];
    /// Dim text and outlines: cream at 70% (`--text-dim`).
    pub const DIM: [f32; 4] = [0.910, 0.847, 0.765, 0.7];
    pub const EDGE: [f32; 4] = [1.0, 1.0, 1.0, 0.32];
    /// Errors (`--color-red`): status icons, and Stitches blocked for isolated testing.
    pub const RED: [f32; 4] = [0.953, 0.455, 0.416, 1.0];
    /// Calls the selected System receives (`--color-green`).
    pub const GREEN: [f32; 4] = [0.482, 0.914, 0.671, 1.0];
    /// The selected node: the incoming green, a deeper shade.
    pub const SELECTED: [f32; 4] = [0.31, 0.6, 0.44, 1.0];
    /// Calls the selected System makes.
    pub const ORANGE: [f32; 4] = [1.0, 0.62, 0.28, 1.0];
    /// Calls both ways between the selected System and a neighbour: cream, a shade darker
    /// than a selected node, so the line still reads as a line.
    pub const TWO_WAY: [f32; 4] = [0.82, 0.762, 0.689, 1.0];
    /// Warnings (`--color-yellow`): status icons.
    pub const YELLOW: [f32; 4] = [0.969, 0.816, 0.427, 1.0];
    pub const BACKGROUND: [f64; 3] = [0.0, 0.0, 0.0];
    /// Live activity: code changed (violet) and a Stitch's own symbol changed shape (orange).
    pub const CHANGE: [f32; 4] = [0.78, 0.58, 1.0, 1.0];
    pub const BOUNDARY: [f32; 4] = [1.0, 0.62, 0.28, 1.0];
}

/// Direction flow: chevrons every `FLOW_GAP` px, moving at `FLOW_SPEED` px/s.
const FLOW_GAP: f32 = 34.0;
const FLOW_SPEED: f32 = 26.0;
/// Arrowhead length and half-width (px) of the flow, and its opacity: a hint of direction,
/// quieter than the edge itself.
const ARROW_LEN: f32 = 7.0;
const ARROW_HALF: f32 = 3.5;
const FLOW_ALPHA: f32 = 0.6;
const FLOW_MAX: usize = 256;

/// Chevrons sliding from screen point `from` to `to` between the two nodes' rims (`rim` px),
/// pointing the way the edge goes; `time` in seconds moves them along.
fn flow(
    from: [f32; 2],
    to: [f32; 2],
    rims: (f32, f32),
    time: f32,
    color: [f32; 4],
    cam: Camera,
) -> Vec<Prim> {
    let d = [to[0] - from[0], to[1] - from[1]];
    let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
    let (start, end) = (rims.0 + ARROW_LEN + 2.0, len - rims.1 - 4.0);
    if end - start < ARROW_LEN {
        return vec![];
    }
    let u = [d[0] / len, d[1] / len];
    let n = [-u[1], u[0]];
    let at = |s: f32, side: f32, back: f32| {
        cam.to_world([
            from[0] + u[0] * (s - back) + n[0] * side,
            from[1] + u[1] * (s - back) + n[1] * side,
        ])
    };
    let mut out = Vec::new();
    let mut s = start + (time * FLOW_SPEED).rem_euclid(FLOW_GAP);
    while s < end && out.len() < FLOW_MAX {
        out.push(Prim::arrow(
            at(s, 0.0, ARROW_LEN),
            at(s, 0.0, 0.0),
            ARROW_HALF,
            color,
        ));
        s += FLOW_GAP;
    }
    out
}

/// Lucide's `triangle-alert` outline on its 24-unit grid, its rounded corners traced through
/// short segments (path `m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0
/// 1.73-3`).
const TRIANGLE_ALERT: &[(f32, f32)] = &[
    (21.73, 18.0),
    (13.73, 4.0),
    (12.9, 3.15),
    (12.0, 2.9),
    (11.1, 3.15),
    (10.25, 4.0),
    (2.25, 18.0),
    (2.1, 19.2),
    (2.6, 20.3),
    (4.0, 21.0),
    (20.0, 21.0),
    (21.4, 20.3),
    (21.9, 19.2),
    (21.73, 18.0),
];

/// Stroke an icon drawn on Lucide's 24-unit grid, `size` px wide, centred on screen point
/// `centre`: `path` is a polyline, `dots` are round dots; the stroke is Lucide's 2 units with
/// round joins and caps, as the HTML icons draw it.
fn glyph(
    prims: &mut Vec<Prim>,
    centre: [f32; 2],
    size: f32,
    path: &[(f32, f32)],
    dots: &[(f32, f32)],
    color: [f32; 4],
    cam: Camera,
) {
    let k = size / 24.0;
    let w = (2.0 * k).max(1.25);
    // A soft drop shadow first (offset down-right, a little wider), then the icon over it.
    let shadow = [0.0, 0.0, 0.0, 0.6 * color[3]];
    for (dx, dy, extra, c) in [(1.0, 1.5, 1.0, shadow), (0.0, 0.0, 0.0, color)] {
        let at = |(x, y): (f32, f32)| {
            cam.to_world([
                centre[0] + (x - 12.0) * k + dx,
                centre[1] + (y - 12.0) * k + dy,
            ])
        };
        for pair in path.windows(2) {
            prims.push(Prim::line(at(pair[0]), at(pair[1]), w + extra, c));
        }
        for &pt in path.iter().chain(dots) {
            prims.push(Prim::circle(at(pt), (w + extra) * 0.5, c));
        }
    }
}

/// An arrowhead's colour: its line's, a shade lighter (mixed 40% toward white), so arrows read
/// apart from the line they sit on; `alpha` as given.
fn arrow_shade(c: [f32; 4], alpha: f32) -> [f32; 4] {
    let l = |x: f32| x + (1.0 - x) * 0.4;
    [l(c[0]), l(c[1]), l(c[2]), alpha]
}

/// Font size (px) of a node's name: fixed so it stays readable; it may run past the bubble.
const NAME_SIZE: f32 = 12.0;
/// Below this radius (px, zoomed far out) a name is drawn under its bubble instead.
const INSIDE_R_MIN: f32 = 14.0;
/// Advance of an average glyph of the UI font, as a fraction of its size.
const GLYPH_W: f32 = 0.56;
/// Line height as a fraction of the font size.
const LINE_H: f32 = 1.25;

/// Lay a node's name out inside its bubble of radius `r` at [`NAME_SIZE`]: on one line when it
/// fits the bubble's width, else broken at the space that makes the longest line shortest (it
/// may still run past the rim: readable beats contained). Returns the text (one line per
/// line) and its top relative to the centre — under the type icon when there is one, else
/// centred; `None` when the bubble is too small to hold a name.
fn inside_label(name: &str, r: f32, has_icon: bool) -> Option<(String, f32)> {
    if r < INSIDE_R_MIN {
        return None;
    }
    let width = |l: &str| l.chars().count() as f32 * GLYPH_W * NAME_SIZE;
    let mut lines = vec![name];
    if width(name) > r * 1.6 {
        let longest = |a: &str, b: &str| width(a).max(width(b));
        if let Some(i) = name
            .char_indices()
            .filter(|(_, c)| *c == ' ')
            .map(|(i, _)| i)
            .min_by(|&a, &b| {
                longest(&name[..a], &name[a + 1..]).total_cmp(&longest(&name[..b], &name[b + 1..]))
            })
        {
            lines = vec![&name[..i], &name[i + 1..]];
        }
    }
    let block = lines.len() as f32 * NAME_SIZE * LINE_H;
    let top = if has_icon { -r * 0.1 } else { -block / 2.0 };
    Some((lines.join("\n"), top))
}

/// Lucide `box` on its 24-unit grid, its rounded corners squared: the outline, the top edges
/// and the front edge.
const BOX: [&[(f32, f32)]; 3] = [
    &[
        (12.0, 2.0),
        (21.0, 7.0),
        (21.0, 17.0),
        (12.0, 22.0),
        (3.0, 17.0),
        (3.0, 7.0),
        (12.0, 2.0),
    ],
    &[(3.3, 7.0), (12.0, 12.0), (20.7, 7.0)],
    &[(12.0, 12.0), (12.0, 22.0)],
];

/// Lucide `layers` on its 24-unit grid: three stacked sheets.
const LAYERS: [&[(f32, f32)]; 3] = [
    &[
        (12.0, 2.0),
        (2.0, 7.0),
        (12.0, 12.0),
        (22.0, 7.0),
        (12.0, 2.0),
    ],
    &[(2.0, 12.0), (12.0, 17.0), (22.0, 12.0)],
    &[(2.0, 17.0), (12.0, 22.0), (22.0, 17.0)],
];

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
    let rim = |i: usize| radius_of(&scene.nodes[i], cam);
    let index = |id: &str| scene.nodes.iter().position(|n| n.id == id);
    // What an edge stands for in highlight sets: its Stitch directions (`<stitch>@<caller>`,
    // ADR 0013) when it draws crossings, else its blocks.
    let ids_of = |e: &crate::scene::SceneEdge| -> Vec<String> {
        if e.keys.is_empty() {
            e.blocks.clone()
        } else {
            e.keys.clone()
        }
    };
    // The same Stitches drawn both ways between two nodes (a two-way Stitch): one line, no
    // direction.
    let mirror = |e: &crate::scene::SceneEdge| {
        scene.edges.iter().position(|o| {
            o.from == e.to && o.to == e.from && o.link == e.link && o.blocks == e.blocks
        })
    };
    for (k, e) in scene.edges.iter().enumerate() {
        let (Some(a), Some(b)) = (index(&e.from), index(&e.to)) else {
            continue;
        };
        let mirrored = mirror(e);
        if mirrored.is_some_and(|m| m < k) {
            continue;
        }
        let mut ids = ids_of(e);
        if let Some(m) = mirrored {
            ids.extend(ids_of(&scene.edges[m]));
        }
        let selected = hl.selected.is_some_and(|s| e.blocks.iter().any(|x| x == s));
        let hovered = hl.hovered == Some(&Hit::Edge(k))
            || mirrored.is_some_and(|m| hl.hovered == Some(&Hit::Edge(m)));
        let crossing =
            |set: &std::collections::HashSet<String>| ids.iter().any(|x| set.contains(x));
        let (outbound, inbound) = hl.island.map_or((false, false), |i| {
            (crossing(&i.outbound), crossing(&i.inbound))
        });
        let outside = hl
            .island
            .is_some_and(|i| !i.members.contains(&e.from) && !i.members.contains(&e.to));
        // A blocked Stitch is red wherever it is drawn. Otherwise selection and hover are
        // cream, and for the selected System: calls it receives green, calls it makes orange,
        // calls both ways with a neighbour cream — arrowheads flowing the same way.
        // Red when every direction it draws is blocked; partly blocked (some direction, or one
        // Endpoint in one) keeps its colour and gets a red arrowhead.
        let (blocked, part_blocked) = hl.blocked.map_or((false, false), |set| {
            let hit =
                |k: &String| set.contains(k) || set.iter().any(|x| x.starts_with(&format!("{k}#")));
            let full = !ids.is_empty() && ids.iter().all(|k| set.contains(k));
            (full, !full && ids.iter().any(hit))
        });
        let reverse_crossing = mirrored.is_some_and(|_| inbound && outbound)
            || scene.edges.iter().any(|o| {
                o.from == e.to
                    && o.to == e.from
                    && hl.island.is_some_and(|i| {
                        ids_of(o)
                            .iter()
                            .any(|x| i.inbound.contains(x) || i.outbound.contains(x))
                    })
            });
        let color = if blocked {
            RED
        } else if selected {
            CREAM
        } else if hovered {
            DIM
        } else if (inbound || outbound) && reverse_crossing {
            TWO_WAY
        } else if outbound {
            ORANGE
        } else if inbound {
            GREEN
        } else if outside {
            [1.0, 1.0, 1.0, 0.1]
        } else {
            EDGE
        };
        let width = if selected || hovered {
            3.0
        } else if inbound || outbound || blocked {
            2.5
        } else {
            1.5
        };
        let (p, q) = (positions[a], positions[b]);
        prims.push(Prim::line(p, q, width, color));
        // Live activity on a Stitch this edge carries — touched by the change (delay 0) or in its
        // blast radius (delayed by call distance): a wave runs from the owner end to the caller
        // end, then the edge keeps a fading glow.
        let lit = hl.activity.and_then(|v| {
            let direct = e
                .blocks
                .iter()
                .filter_map(|x| v.blocks.get(x))
                .map(|&(age, kind)| (age, 0.0, kind, 1.0f32));
            let reach = e
                .blocks
                .iter()
                .filter_map(|x| v.reach_blocks.get(x))
                .map(|&(age, delay)| (age, delay, Pulse::Change, 0.6f32));
            direct
                .chain(reach)
                .min_by(|a, b| (a.0 - a.1).total_cmp(&(b.0 - b.1)))
        });
        if let Some((age, delay, kind, strength)) = lit.filter(|l| l.0 >= l.1) {
            let c = if kind == Pulse::Boundary {
                BOUNDARY
            } else {
                CHANGE
            };
            let heat = 0.28 * strength * (1.0 - age / HEAT_SECONDS).max(0.0);
            if heat > 0.0 {
                prims.push(Prim::line(p, q, width + 1.5, [c[0], c[1], c[2], heat]));
            }
            // A stream of particles leaves the owner's rim and runs to the caller's, each shrinking
            // and fading as it goes; they die on impact (where the caller's own burst begins).
            let (sp, sq) = (cam.to_screen(p), cam.to_screen(q));
            let (dx, dy) = (sp[0] - sq[0], sp[1] - sq[1]);
            let len = (dx * dx + dy * dy).sqrt().max(1.0);
            let (ux, uy) = (dx / len, dy / len);
            let (r0, r1) = (rim(b), rim(a));
            let span = (len - r0 - r1).max(0.0);
            for j in 0..PARTICLES {
                let k = (age - delay - j as f32 * PARTICLE_GAP) / RIPPLE_STEP;
                if !(0.0..=1.0).contains(&k) {
                    continue;
                }
                // Each particle wobbles a little off the line, differently per particle.
                let wob = ((j as f32 * 2.4 + k * 9.0).sin()) * 3.0 * (1.0 - k);
                let at = |f: f32| {
                    let d = r0 + span * f;
                    cam.to_world([sq[0] + ux * d - uy * wob, sq[1] + uy * d + ux * wob])
                };
                let decay = 1.0 - k;
                let a = strength * (0.35 + 0.65 * decay);
                prims.push(Prim::line(
                    at((k - 0.07).max(0.0)),
                    at(k),
                    (4.0 * decay).max(1.0),
                    [c[0], c[1], c[2], 0.45 * a],
                ));
                prims.push(Prim::circle(
                    at(k),
                    2.0 + 3.5 * decay,
                    [c[0], c[1], c[2], 0.95 * a],
                ));
            }
        }
        // Direction marker just outside the target node.
        let (sp, sq) = (cam.to_screen(p), cam.to_screen(q));
        // Direction flow, caller → owner: on the hovered or selected edge, and on the selected
        // System's island boundary (inbound green, outbound red) — unless Stitches run both
        // ways between the two nodes: then there is no one direction to show.
        let two_way = mirrored.is_some()
            || scene
                .edges
                .iter()
                .any(|o| o.from == e.to && o.to == e.from && o.link == e.link);
        if (selected || hovered || inbound || outbound) && !two_way {
            prims.extend(flow(
                sp,
                sq,
                (rim(a), rim(b)),
                hl.time,
                arrow_shade(color, FLOW_ALPHA),
                cam,
            ));
        }
        let len = ((sq[0] - sp[0]).powi(2) + (sq[1] - sp[1]).powi(2))
            .sqrt()
            .max(1.0);
        let along = |px: f32| {
            let t = (1.0 - px / len).clamp(0.0, 1.0);
            Point {
                x: p.x + (q.x - p.x) * t,
                y: p.y + (q.y - p.y) * t,
            }
        };
        // The end arrowhead is as strong as its edge (a faint edge gets a faint tip); red when
        // the edge is partly blocked. A two-way Stitch has no end to point at.
        if mirrored.is_none() || part_blocked {
            prims.push(Prim::arrow(
                along(rim(b) + 4.0 + 9.0),
                along(rim(b) + 4.0),
                4.5,
                if part_blocked {
                    RED
                } else {
                    arrow_shade(color, (color[3] * 1.6).min(1.0))
                },
            ));
        }
    }
    for (i, n) in scene.nodes.iter().enumerate() {
        let p = positions[i];
        let r = radius_of(n, cam);
        let selected = hl.selected == Some(n.id.as_str()) || hl.multi.contains(&n.id);
        let hovered = hl.hovered == Some(&Hit::Node(i));
        // Outside neighbours (context of an entered level) and blocks outside the island fade.
        let dimmed = n.outside || hl.island.is_some_and(|isl| !isl.members.contains(&n.id));
        let fade = |c: [f32; 4]| {
            if dimmed {
                [c[0], c[1], c[2], c[3] * 0.3]
            } else {
                c
            }
        };
        let status = hl.status.and_then(|s| s.get(&n.id)).copied();
        // Stale evidence keeps its colour's hint but greys most of it out.
        let stale = hl.stale.is_some_and(|s| s.contains(&n.id));
        let grey = |c: [f32; 4]| {
            if stale {
                let g = 0.55;
                [
                    g + (c[0] - g) * 0.25,
                    g + (c[1] - g) * 0.25,
                    g + (c[2] - g) * 0.25,
                    c[3] * 0.7,
                ]
            } else {
                c
            }
        };
        // Live activity: a changed node bursts (a core flash and sparks flying out to its rim),
        // the shock spreads out from the rim, and the node keeps a tint that fades. Nodes in the
        // blast radius burst the same way, fainter, when the particles reach them.
        let lit = hl.activity.and_then(|v| match v.nodes.get(&n.id) {
            Some(&(age, kind)) => Some((age, age, kind, 1.0f32)),
            None => v
                .reach_nodes
                .get(&n.id)
                .filter(|(age, delay)| age >= delay)
                .map(|&(age, delay)| (age, age - delay, Pulse::Change, 0.6f32)),
        });
        if let Some((_, since, kind, strength)) = lit {
            let c = if kind == Pulse::Boundary {
                BOUNDARY
            } else {
                CHANGE
            };
            let k = (since - BURST_SECONDS * 0.8) / SHOCK_SECONDS;
            if (0.0..1.0).contains(&k) {
                let a = 0.7 * strength * (1.0 - k) * (1.0 - k);
                prims.push(Prim::circle(
                    p,
                    r + 4.0 + 22.0 * k,
                    fade([c[0], c[1], c[2], a * 0.5]),
                ));
                prims.push(Prim::circle(
                    p,
                    r + 2.0 + 10.0 * k,
                    fade([c[0], c[1], c[2], a]),
                ));
            }
        }
        // Charcoal with a cream outline; containers get a second, fainter outline.
        if n.enterable {
            prims.push(Prim::circle(
                p,
                r + 4.0,
                fade([CREAM[0], CREAM[1], CREAM[2], 0.35]),
            ));
            prims.push(Prim::circle(p, r + 3.0, [0.0, 0.0, 0.0, 1.0]));
        }
        // The selected node takes the incoming colour, a deeper shade of it.
        let outline = if selected {
            GREEN
        } else if hovered {
            CREAM
        } else {
            DIM
        };
        prims.push(Prim::circle(p, r + 1.5, fade(outline)));
        let fill = if selected {
            SELECTED
        } else if hovered {
            NODE_HOVER
        } else {
            NODE
        };
        prims.push(Prim::circle(p, r, fade(fill)));
        if let Some((age, since, kind, strength)) = lit {
            let c = if kind == Pulse::Boundary {
                BOUNDARY
            } else {
                CHANGE
            };
            let tint = 0.55 * strength * (1.0 - age / HEAT_SECONDS).max(0.0);
            if tint > 0.0 {
                prims.push(Prim::circle(p, r, fade([c[0], c[1], c[2], tint])));
            }
            if since < BURST_SECONDS {
                // Core flash, swelling to fill the node.
                let k = since / BURST_SECONDS;
                let core = r * (0.3 + 0.7 * k);
                prims.push(Prim::circle(
                    p,
                    core,
                    fade([c[0], c[1], c[2], 0.95 * strength]),
                ));
                // Sparks flying from the centre to the rim, turning slightly as they go.
                let s = cam.to_screen(p);
                for j in 0..SPARKS {
                    let ang = j as f32 * std::f32::consts::TAU / SPARKS as f32 + k * 0.6;
                    let d = r * (0.2 + 0.85 * k);
                    let at = cam.to_world([s[0] + ang.cos() * d, s[1] + ang.sin() * d]);
                    let size = (2.8 * (1.0 - 0.5 * k)).max(1.0);
                    prims.push(Prim::circle(at, size, fade([c[0], c[1], c[2], strength])));
                }
            } else if since < PULSE_SECONDS {
                // Then the flash settles into the tint.
                let k = (since - BURST_SECONDS) / (PULSE_SECONDS - BURST_SECONDS);
                let a = 0.95 * strength * (1.0 - k);
                prims.push(Prim::circle(p, r, fade([c[0], c[1], c[2], a])));
            }
        }
        let s = cam.to_screen(p);
        // The type icon (plugin data: the profile's node rule) heads the bubble, the name sits
        // under it; a bubble too small for a name keeps the icon centred and the name below.
        let inside = inside_label(&n.label, r, n.icon.is_some());
        if let Some(ic) = n.icon {
            let paths: &[&[(f32, f32)]] = match ic {
                NodeIcon::Box => &BOX,
                NodeIcon::Layers => &LAYERS,
            };
            let (at, size) = if inside.is_some() {
                ([s[0], s[1] - r * 0.45], (r * 0.42).min(16.0))
            } else {
                (s, r)
            };
            for path in paths {
                glyph(&mut prims, at, size, path, &[], fade(DIM), cam);
            }
        }
        // Run status as a badge on the bubble's upper-right rim (a "moodle") — the same icons
        // as the rest of the app (`pw_ui::icons`): Lucide's `triangle-alert` in the red
        // (errors) or yellow (warnings) token, or its `check` (evidence, no problems); greyed
        // when stale.
        let badge_at = [s[0] + r * 0.72, s[1] - r * 0.72];
        let badge = (r * 0.6).clamp(10.0, 18.0);
        let icon =
            |path: &[(f32, f32)], dots: &[(f32, f32)], c: [f32; 4], prims: &mut Vec<Prim>| {
                glyph(prims, badge_at, badge, path, dots, fade(c), cam);
            };
        match status {
            Some(Status::Error(_)) | Some(Status::Warning(_)) => {
                let c = grey(if matches!(status, Some(Status::Error(_))) {
                    RED
                } else {
                    YELLOW
                });
                icon(TRIANGLE_ALERT, &[], c, &mut prims);
                icon(&[(12.0, 9.0), (12.0, 13.0)], &[(12.0, 17.0)], c, &mut prims);
            }
            Some(Status::Ok) => {
                let c = grey(DIM);
                icon(&[(20.0, 6.0), (9.0, 17.0), (4.0, 12.0)], &[], c, &mut prims);
            }
            None => {}
        }
        // Missing data: a dotted ring just outside the rim, in the warning token.
        let missing = hl.missing.and_then(|m| m.get(&n.id));
        if missing.is_some() {
            // Centres are world units, radii screen pixels: 6 px outside the outline.
            let ring = (r + 6.0) / cam.scale.max(1e-3);
            let dots = 24;
            for k in 0..dots {
                let a = k as f32 / dots as f32 * std::f32::consts::TAU;
                prims.push(Prim::circle(
                    Point {
                        x: p.x + ring * a.cos(),
                        y: p.y + ring * a.sin(),
                    },
                    1.6,
                    fade(YELLOW),
                ));
            }
        }
        let name_color = if dimmed {
            [CREAM[0], CREAM[1], CREAM[2], 0.4]
        } else {
            CREAM
        };
        let below = match inside {
            Some((text, top)) => {
                let lines = text.lines().count() as f32;
                labels.push(Label {
                    text,
                    pos: [s[0], s[1] + top],
                    size: NAME_SIZE,
                    color: name_color,
                    centered: true,
                });
                // A long name may run past the rim: counts go under whichever is lower.
                (s[1] + r + 5.0).max(s[1] + top + lines * NAME_SIZE * LINE_H + 3.0)
            }
            None => {
                labels.push(Label {
                    text: n.label.clone(),
                    pos: [s[0], s[1] + r + 6.0],
                    size: 13.0,
                    color: name_color,
                    centered: true,
                });
                s[1] + r + 22.0
            }
        };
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
        let mut below = below;
        if let Some((text, color)) = count {
            let (text, color) = if stale {
                (format!("{text} · stale"), grey(color))
            } else {
                (text, color)
            };
            labels.push(Label {
                text,
                pos: [s[0], below],
                size: 11.0,
                color: fade(color),
                centered: true,
            });
            below += 14.0;
        }
        if let Some(note) = missing {
            labels.push(Label {
                text: note.clone(),
                pos: [s[0], below],
                size: 11.0,
                color: fade(YELLOW),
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
            icon: Some(pw_plugins::render::NodeIcon::Box),
            enterable: false,
            outside: false,
        };
        let s = Scene {
            profile: "p".into(),
            plugin: "knowledge-graph@1".into(),
            focus: None,
            breadcrumb: vec![],
            outside_cut: 0,
            nodes: vec![node("a"), node("b")],
            edges: vec![SceneEdge {
                from: "a".into(),
                to: "b".into(),
                blocks: vec!["s1".into(), "s2".into()],
                keys: vec![],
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
    fn hovered_or_selected_edges_flow_from_caller_to_owner_unless_two_way() {
        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        // Flow arrowheads are the arrowheads of ARROW_HALF (the end marker is wider).
        let chevrons = |s: &Scene, hl: &Highlight| -> Vec<Prim> {
            frame(s, &pos, cam, hl)
                .0
                .into_iter()
                .filter(|p| p.kind == 3 && p.size == ARROW_HALF)
                .collect()
        };
        let hover = Hit::Edge(0);
        let at = |time: f32| Highlight {
            hovered: Some(&hover),
            time,
            ..Highlight::default()
        };
        let flowing = chevrons(&s, &at(0.0));
        assert!(flowing.len() >= 2, "arrowheads along the edge");
        // Each arrowhead points from a (left) towards b (right): its tip is right of its base.
        assert!(flowing.iter().all(|a| a.b[0] > a.a[0]), "{flowing:?}");
        let selected = Highlight {
            selected: Some("s2"),
            ..Highlight::default()
        };
        assert!(!chevrons(&s, &selected).is_empty(), "selection flows too");
        // They move with time, towards b.
        let later = chevrons(&s, &at(0.25));
        assert!(later[0].b[0] > flowing[0].b[0]);
        assert!(
            chevrons(&s, &Highlight::default()).is_empty(),
            "idle edges stay still"
        );
        assert!(
            flowing.iter().all(|l| l.color[3] < 1.0),
            "quieter than the edge"
        );
        // The selected System's island boundary flows too (here: an outbound crossing).
        let island = IslandView {
            members: ["a".to_owned()].into(),
            inbound: Default::default(),
            outbound: ["s1".to_owned()].into(),
        };
        let boundary = Highlight {
            island: Some(&island),
            ..Highlight::default()
        };
        let out = chevrons(&s, &boundary);
        assert!(
            !out.is_empty()
                && out
                    .iter()
                    .all(|l| l.color[..3] == arrow_shade(palette::ORANGE, 1.0)[..3]),
            "an outbound crossing flows in a lighter orange than its line"
        );

        // Stitches both ways between a and b: no single direction, no flow.
        let mut both = s.clone();
        both.edges.push(SceneEdge {
            from: "b".into(),
            to: "a".into(),
            blocks: vec!["s3".into()],
            keys: vec![],
            link: None,
        });
        assert!(chevrons(&both, &at(0.0)).is_empty());
    }

    #[test]
    fn status_shows_as_an_icon_in_the_bubble_and_leaves_are_smaller() {
        let (mut s, pos) = scene();
        s.nodes[0].enterable = true;
        let cam = camera(REGION, &pos, ViewState::default());
        let mut status = StatusView::new();
        status.insert("a".into(), Status::Error(1));
        status.insert("b".into(), Status::Warning(2));
        let hl = Highlight {
            status: Some(&status),
            ..Highlight::default()
        };
        let (prims, _) = frame(&s, &pos, cam, &hl);
        // The warning icon is Lucide's triangle-alert, stroked in the status colour: its
        // strokes' horizontal extent is centred on the node.
        let centre = |c: [f32; 4]| {
            let xs: Vec<f32> = prims
                .iter()
                .filter(|p| p.kind == 1 && p.color == c)
                .flat_map(|p| [p.a[0], p.b[0]])
                .collect();
            assert!(xs.len() >= 12, "an outlined triangle and its mark");
            let (lo, hi) = xs
                .iter()
                .fold((f32::MAX, f32::MIN), |(l, h), x| (l.min(*x), h.max(*x)));
            (lo + hi) / 2.0
        };
        // A badge on the upper-right rim of its node.
        let world = 1.0 / cam.scale;
        let rim = |i: usize| pos[i].x + radius_of(&s.nodes[i], cam) * 0.72 * world;
        assert!(
            (centre(palette::RED) - rim(0)).abs() < world,
            "red on a's rim"
        );
        assert!(
            (centre(palette::YELLOW) - rim(1)).abs() < world,
            "yellow on b's rim"
        );
        assert!(
            !prims
                .iter()
                .any(|p| p.kind == 3 && (p.color == palette::RED || p.color == palette::YELLOW)),
            "not a filled triangle"
        );
        // No status rings: nothing red is a circle larger than the node.
        let r = node_radius(cam);
        assert!(!prims
            .iter()
            .any(|p| p.kind == 0 && p.color == palette::RED && p.size > r));
        // a contains something (full size); b is a leaf (smaller).
        assert!((radius_of(&s.nodes[1], cam) - r * LEAF_SCALE).abs() < 0.01);
        assert_eq!(radius_of(&s.nodes[0], cam), r);
        let b = cam.to_screen(pos[1]);
        assert_eq!(
            hit_test(&s, &pos, cam, [b[0] + r * 0.9, b[1]]),
            None,
            "outside the leaf"
        );
        assert_eq!(
            hit_test(&s, &pos, cam, [b[0] + r * 0.5, b[1]]),
            Some(Hit::Node(1))
        );
    }

    #[test]
    fn names_sit_inside_their_bubble_under_the_icon() {
        // Long names break at the space that balances the lines, at the fixed readable size.
        let (text, top) = inside_label("Verification & Evidence", 27.0, true).unwrap();
        assert_eq!(text, "Verification\n& Evidence");
        // Under the type icon.
        assert!(top > -27.0 * 0.2 && top < 0.0);
        // A short name stays on one line; without an icon it is centred.
        let (text, top) = inside_label("CLI", 27.0, false).unwrap();
        assert_eq!(text, "CLI");
        assert!((top + NAME_SIZE * LINE_H / 2.0).abs() < 0.01);
        // Too small a bubble keeps the name underneath.
        assert_eq!(inside_label("Statistical control flow", 8.0, true), None);

        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        let (_, labels) = frame(&s, &pos, cam, &Highlight::default());
        let a = cam.to_screen(pos[0]);
        let r = radius_of(&s.nodes[0], cam);
        let l = labels.iter().find(|l| l.text == "a").unwrap();
        assert!((l.pos[1] - a[1]).abs() < r, "inside the bubble");
        // The node rule's type icon (a box) is stroked above the name.
        let (prims, _) = frame(&s, &pos, cam, &Highlight::default());
        let world = 1.0 / cam.scale;
        assert!(prims.iter().any(|p| p.kind == 1
            && p.color == palette::DIM
            && (p.a[0] - pos[0].x).abs() < r * world
            && p.a[1] < pos[0].y));
    }

    #[test]
    fn a_selected_node_keeps_its_status_icon_readable() {
        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        let mut status = StatusView::new();
        status.insert("a".into(), Status::Warning(1));
        let hl = Highlight {
            status: Some(&status),
            selected: Some("a"),
            ..Highlight::default()
        };
        let (prims, labels) = frame(&s, &pos, cam, &hl);
        let at_a = |p: &&Prim| p.kind == 0 && p.a == [pos[0].x, pos[0].y];
        // The selected node takes a deeper shade of the incoming green.
        let fill = prims
            .iter()
            .position(|p| at_a(&p) && p.color == palette::SELECTED)
            .expect("a green-shaded selected node");
        assert!(!prims
            .iter()
            .any(|p| at_a(&p) && p.color == palette::CHARCOAL));
        // The icon pops by a drop shadow drawn under it, not a disc.
        let shadow = prims
            .iter()
            .position(|p| p.kind == 1 && p.color[..3] == [0.0, 0.0, 0.0] && p.color[3] > 0.3)
            .expect("a drop shadow");
        let icon = prims
            .iter()
            .position(|p| p.kind == 1 && p.color == palette::YELLOW)
            .expect("the yellow warning icon");
        assert!(
            fill < shadow && shadow < icon,
            "fill, then shadow, then icon"
        );
        // The count is in the icon's colour.
        assert!(labels
            .iter()
            .any(|l| l.text == "1 warning" && l.color == palette::YELLOW));
    }

    #[test]
    fn stale_evidence_greys_halos_and_says_so() {
        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        let mut status = StatusView::new();
        status.insert("a".into(), Status::Error(2));
        let stale: std::collections::HashSet<String> = ["a".to_owned()].into();
        let fresh = Highlight {
            status: Some(&status),
            ..Highlight::default()
        };
        let old = Highlight {
            status: Some(&status),
            stale: Some(&stale),
            ..Highlight::default()
        };
        let red = |hl: &Highlight| {
            frame(&s, &pos, cam, hl)
                .0
                .iter()
                .any(|p| p.color == palette::RED)
        };
        assert!(red(&fresh) && !red(&old), "the red halo greys out");
        let (_, labels) = frame(&s, &pos, cam, &old);
        assert!(labels.iter().any(|l| l.text == "2 errors · stale"));
    }

    #[test]
    fn missing_data_rings_the_node_and_says_what() {
        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        let missing: std::collections::HashMap<String, String> =
            [("a".to_owned(), "code missing".to_owned())].into();
        let yellow = |hl: &Highlight| {
            frame(&s, &pos, cam, hl)
                .0
                .iter()
                .filter(|p| p.color == palette::YELLOW)
                .count()
        };
        let marked = Highlight {
            missing: Some(&missing),
            ..Highlight::default()
        };
        assert_eq!(yellow(&Highlight::default()), 0);
        assert_eq!(yellow(&marked), 24, "a dotted ring");
        let (_, labels) = frame(&s, &pos, cam, &marked);
        assert!(labels.iter().any(|l| l.text == "code missing"));
    }

    #[test]
    fn activity_pulses_nodes_and_stitch_edges_then_fades() {
        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        let at = |age: f32| {
            let mut v = ActivityView::default();
            v.nodes.insert("a".into(), (age, Pulse::Change));
            v.blocks.insert("s2".into(), (age, Pulse::Boundary));
            v
        };
        let lit = |v: &ActivityView, c: [f32; 4]| {
            let hl = Highlight {
                activity: Some(v),
                ..Highlight::default()
            };
            frame(&s, &pos, cam, &hl)
                .0
                .into_iter()
                .filter(|p| p.color[..3] == c[..3] && p.color[3] > 0.0)
                .count()
        };
        assert!(
            lit(&at(0.3), palette::CHANGE) >= 2,
            "a ring pulses and glows"
        );
        assert!(
            lit(&at(0.3), palette::BOUNDARY) >= 1,
            "the Stitch edge lights"
        );
        assert_eq!(
            lit(&at(HEAT_SECONDS + 1.0), palette::CHANGE),
            0,
            "faded out"
        );
        // The blast radius rings what the change could affect, more faintly.
        let mut v = ActivityView::default();
        v.reach_nodes.insert("b".into(), (0.5, 0.0));
        let hl = Highlight {
            activity: Some(&v),
            ..Highlight::default()
        };
        let ring = frame(&s, &pos, cam, &hl)
            .0
            .into_iter()
            .find(|p| p.color[..3] == palette::CHANGE[..3])
            .expect("a ring on b");
        assert!(ring.color[3] < 0.45 && ring.a == [pos[1].x, pos[1].y]);
    }

    #[test]
    fn the_blast_radius_ripples_from_the_owner_end_then_fills_the_caller() {
        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        // The edge runs a (caller) → b (owner); the change is in b, a is one step away.
        let at = |age: f32| {
            let mut v = ActivityView::default();
            v.nodes.insert("b".into(), (age, Pulse::Change));
            v.reach_blocks.insert("s1".into(), (age, 0.0));
            v.reach_nodes.insert("a".into(), (age, RIPPLE_STEP));
            v
        };
        let prims = |v: &ActivityView| -> Vec<Prim> {
            let hl = Highlight {
                activity: Some(v),
                ..Highlight::default()
            };
            frame(&s, &pos, cam, &hl).0
        };
        let lit = |p: &&Prim| p.kind == 0 && p.color[..3] == palette::CHANGE[..3];
        // Particles: change-coloured dots between the two rims.
        let (sa, sb) = (cam.to_screen(pos[0]), cam.to_screen(pos[1]));
        let (ra, rb) = (radius_of(&s.nodes[0], cam), radius_of(&s.nodes[1], cam));
        let particles = |v: &ActivityView| -> Vec<f32> {
            prims(v)
                .iter()
                .filter(lit)
                .map(|p| {
                    cam.to_screen(Point {
                        x: p.a[0],
                        y: p.a[1],
                    })[0]
                })
                .filter(|x| *x > sa[0] + ra + 0.5 && *x < sb[0] - rb - 0.5)
                .collect()
        };
        let lead = |xs: &[f32]| xs.iter().copied().fold(f32::MAX, f32::min);
        let early = particles(&at(0.05));
        let later = particles(&at(0.3));
        assert!(
            !early.is_empty() && later.len() > early.len(),
            "a stream of particles"
        );
        assert!(
            lead(&later) < lead(&early),
            "travelling from b (right) towards a (left)"
        );
        let gone = RIPPLE_STEP + PARTICLES as f32 * PARTICLE_GAP + 0.05;
        assert!(particles(&at(gone)).is_empty(), "they die on impact");
        // b bursts: sparks inside its rim, then a shock glow beyond it.
        let around_b = |v: &ActivityView| -> Vec<Prim> {
            prims(v)
                .iter()
                .filter(lit)
                .filter(|p| {
                    let q = cam.to_screen(Point {
                        x: p.a[0],
                        y: p.a[1],
                    });
                    ((q[0] - sb[0]).powi(2) + (q[1] - sb[1]).powi(2)).sqrt() > 1.0
                        && ((q[0] - sb[0]).powi(2) + (q[1] - sb[1]).powi(2)).sqrt() <= rb
                })
                .cloned()
                .collect()
        };
        assert!(around_b(&at(0.2)).len() >= SPARKS, "sparks fly to the rim");
        let shock = prims(&at(BURST_SECONDS * 0.8 + 0.1)).into_iter().any(|p| {
            p.kind == 0
                && p.a == [pos[1].x, pos[1].y]
                && p.size > rb + 2.0
                && p.color[..3] == palette::CHANGE[..3]
        });
        assert!(shock, "the shock spreads out from b's rim");
        // a fills only once the wave arrives.
        let a_lit = |v: &ActivityView| {
            let hl = Highlight {
                activity: Some(v),
                ..Highlight::default()
            };
            frame(&s, &pos, cam, &hl).0.into_iter().any(|p| {
                p.kind == 0 && p.a == [pos[0].x, pos[0].y] && p.color[..3] == palette::CHANGE[..3]
            })
        };
        assert!(!a_lit(&at(0.1)) && a_lit(&at(RIPPLE_STEP + 0.1)));
    }

    #[test]
    fn outside_neighbours_are_drawn_faded() {
        let (mut s, pos) = scene();
        s.nodes[1].outside = true;
        let cam = camera(REGION, &pos, ViewState::default());
        let (prims, labels) = frame(&s, &pos, cam, &Highlight::default());
        let fill = |i: usize| {
            prims
                .iter()
                .rev()
                .find(|p| p.kind == 0 && p.a == [pos[i].x, pos[i].y])
                .unwrap()
                .color
        };
        assert_eq!(fill(0), palette::NODE);
        assert!(fill(1)[3] < 0.5, "outside fill fades");
        assert!(labels.iter().any(|l| l.text == "b" && l.color[3] < 1.0));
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
                time: 0.0,
                activity: None,
                stale: None,
                missing: None,
                blocked: None,
            },
        );
        assert_eq!(prims[0].kind, 1);
        assert_eq!(
            prims[0].color,
            palette::CREAM,
            "the selected Stitch's edge is cream"
        );
        // Merged Stitches carry no ×count label (clutter).
        assert!(!labels.iter().any(|l| l.text.starts_with('×')));
    }

    #[test]
    fn inbound_crossings_take_the_selected_colour_and_faint_edges_get_faint_tips() {
        let (s, pos) = scene();
        let cam = camera(REGION, &pos, ViewState::default());
        // b owns the Stitch a calls: for an island of b, the edge is inbound.
        let island = IslandView {
            members: ["b".to_owned()].into(),
            inbound: ["s1".to_owned()].into(),
            outbound: Default::default(),
        };
        let hl = Highlight {
            island: Some(&island),
            ..Highlight::default()
        };
        let (prims, _) = frame(&s, &pos, cam, &hl);
        assert_eq!(prims[0].color, palette::GREEN, "calls received are green");
        let tip = prims
            .iter()
            .find(|p| p.kind == 3)
            .expect("its end arrowhead");
        assert!(
            tip.color[..3] != palette::GREEN[..3] && tip.color[0] > palette::GREEN[0],
            "arrowheads are a lighter shade than their line"
        );
        // Blocked Stitches are red, even on the selected System's boundary — when everything
        // the line carries is blocked; partly blocked keeps its colour with a red arrowhead.
        let blocked: std::collections::HashSet<String> = ["s1".to_owned(), "s2".to_owned()].into();
        let hl = Highlight {
            island: Some(&island),
            blocked: Some(&blocked),
            ..Highlight::default()
        };
        let (prims, _) = frame(&s, &pos, cam, &hl);
        assert_eq!(prims[0].color, palette::RED, "a blocked Stitch is red");
        let part: std::collections::HashSet<String> = ["s2".to_owned()].into();
        let hl = Highlight {
            island: Some(&island),
            blocked: Some(&part),
            ..Highlight::default()
        };
        let (prims, _) = frame(&s, &pos, cam, &hl);
        assert_eq!(
            prims[0].color,
            palette::GREEN,
            "partly blocked keeps its colour"
        );
        assert!(prims.iter().any(|p| p.kind == 3 && p.color == palette::RED));
        // Calls both ways with a neighbour: cream, not the selected node's own cream.
        let mut both = s.clone();
        both.edges.push(crate::scene::SceneEdge {
            from: "b".into(),
            to: "a".into(),
            blocks: vec!["s3".into()],
            keys: vec![],
            link: None,
        });
        let island2 = IslandView {
            members: ["b".to_owned()].into(),
            inbound: ["s1".to_owned()].into(),
            outbound: ["s3".to_owned()].into(),
        };
        let hl = Highlight {
            island: Some(&island2),
            ..Highlight::default()
        };
        let (prims, _) = frame(&both, &pos, cam, &hl);
        assert_eq!(prims[0].color, palette::TWO_WAY);
        assert_ne!(palette::TWO_WAY, palette::CREAM);
        // A plain (faint) edge's end arrowhead is faint too, not solid white.
        let (plain, _) = frame(&s, &pos, cam, &Highlight::default());
        let tip = plain
            .iter()
            .find(|p| p.kind == 3)
            .expect("an end arrowhead");
        assert!(tip.color[3] < 0.6, "{:?}", tip.color);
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
            time: 0.0,
            activity: None,
            stale: None,
            blocked: None,
            missing: None,
        };
        let (prims, _) = frame(&s, &pos, cam, &hl);
        assert_eq!(
            (prims[0].color, prims[0].size),
            (palette::ORANGE, 2.5),
            "an edge carrying an outbound crossing is orange"
        );
        let nodes: Vec<_> = prims
            .iter()
            .filter(|p| p.kind == 0 && p.size > 5.0)
            .collect();
        assert_eq!(
            nodes[0].color,
            palette::GREEN,
            "selected island root: green outline"
        );
        assert!(
            nodes
                .iter()
                .filter(|p| p.a == [pos[1].x, pos[1].y])
                .all(|p| p.color[3] < 0.5),
            "node outside the island is dimmed"
        );
    }
}

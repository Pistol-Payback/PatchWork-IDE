//! The canvas protocol (design `ide-canvas-and-acf-plugin.md` §2, phase C2): the IDE owns the
//! canvas slot — the camera, pan and zoom, picking and wgpu drawing — and a renderer plugin
//! **retains a display list** in it. The plugin sends a new list or a delta only when its content
//! changes, and compact position frames while something moves (a live simulation); the IDE draws
//! at frame rate from what it retains, without calling the plugin. Input reaches the plugin in
//! world coordinates with the id the IDE picked.
//!
//! - A list is **anchors** (points that move: their positions travel as `f32` pairs, binary),
//!   and **groups** (an id, a z-order and items). A delta replaces or removes groups by id.
//! - **Items** are world-anchored primitives whose sizes are surface pixels relative to their
//!   anchor's on-screen radius ([`Len`]), so zooming needs no new list: discs, lines,
//!   arrowheads, Lucide glyphs, dotted rings and text, plus animations the IDE runs on its own
//!   clock (direction flow, particle streams, bursts, fades).
//! - Each item may carry the id it stands for (`pick`) and a level of detail (`lod`: the anchor
//!   radius range it shows at).
//! - **Bounded** (AGENTS rule 6): an update past [`MAX_ANCHORS`], [`MAX_ITEMS`], [`MAX_GROUPS`]
//!   or [`MAX_TEXT_BYTES`] is refused whole and reported, never silently cut.
//!
//! Nothing here names a concept: the vocabulary is circles, lines and text. What a renderer
//! draws, and what its ids mean, is the plugin's.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

/// Most anchors a list may hold.
pub const MAX_ANCHORS: usize = 65_536;
/// Most items across a list's groups.
pub const MAX_ITEMS: usize = 262_144;
/// Most groups in a list.
pub const MAX_GROUPS: usize = 65_536;
/// Most bytes of text (labels, ids) a list may hold.
pub const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;
/// Most points in one glyph.
pub const MAX_GLYPH_POINTS: usize = 512;
/// Most primitives one frame realizes; the rest are dropped and counted ([`Realized::cut`]).
pub const MAX_PRIMS: usize = 1_000_000;
/// Largest encoded update either side accepts.
pub const MAX_UPDATE_BYTES: usize = 64 * 1024 * 1024;

/// A world point.
pub type Point2 = [f32; 2];
/// sRGB + alpha, 0..1.
pub type Rgba = [f32; 4];
/// Screen rectangle in surface pixels: `[x, y, w, h]`.
pub type Rect = [f32; 4];

/// World → surface pixels: `px = world * scale + offset`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub scale: f32,
    pub offset: [f32; 2],
}

impl Camera {
    pub fn to_world(&self, px: [f32; 2]) -> Point2 {
        [
            (px[0] - self.offset[0]) / self.scale,
            (px[1] - self.offset[1]) / self.scale,
        ]
    }

    pub fn to_screen(&self, p: Point2) -> [f32; 2] {
        [
            p[0] * self.scale + self.offset[0],
            p[1] * self.scale + self.offset[1],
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
    pub fn zoom_at(&mut self, region: Rect, frame: &[Point2], anchor: [f32; 2], factor: f32) {
        let before = camera(region, frame, *self);
        let world = before.to_world(anchor);
        self.zoom = (self.zoom * factor).clamp(0.05, 40.0);
        let moved = camera(region, frame, *self).to_screen(world);
        self.pan[0] += anchor[0] - moved[0];
        self.pan[1] += anchor[1] - moved[1];
    }
}

const FIT_PADDING: f32 = 60.0;

/// Camera that fits every point of `frame` into `region`.
pub fn fit(region: Rect, frame: &[Point2]) -> Camera {
    let center = [region[0] + region[2] / 2.0, region[1] + region[3] / 2.0];
    if frame.is_empty() {
        return Camera {
            scale: 1.0,
            offset: center,
        };
    }
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in frame {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }
    let span = [(hi[0] - lo[0]).max(1.0), (hi[1] - lo[1]).max(1.0)];
    let usable = [
        (region[2] - 2.0 * FIT_PADDING).max(1.0),
        (region[3] - 2.0 * FIT_PADDING).max(1.0),
    ];
    // A single point (or a tight cluster) is not blown up to fill the window.
    let scale = (usable[0] / span[0]).min(usable[1] / span[1]).min(1.5);
    let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    Camera {
        scale,
        offset: [center[0] - mid[0] * scale, center[1] - mid[1] * scale],
    }
}

/// The fitted camera with the user's zoom (about the region centre) and pan applied.
pub fn camera(region: Rect, frame: &[Point2], view: ViewState) -> Camera {
    let f = fit(region, frame);
    let c = [region[0] + region[2] / 2.0, region[1] + region[3] / 2.0];
    Camera {
        scale: f.scale * view.zoom,
        offset: [
            c[0] + (f.offset[0] - c[0]) * view.zoom + view.pan[0],
            c[1] + (f.offset[1] - c[1]) * view.zoom + view.pan[1],
        ],
    }
}

/// One instanced GPU primitive. Circles, lines and arrowheads are in world units through the
/// camera; rects are screen-space.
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
    /// (`a` = base centre, `b` = tip, `size` = half-width px), 4 screen pill (corners as a rect;
    /// `size`: outline width px, 0 filled), 5 a dashed pill outline (`size`: its width).
    pub kind: u32,
    pub _pad: [u32; 2],
}

impl Prim {
    pub fn circle(p: Point2, r: f32, color: Rgba) -> Prim {
        Prim {
            a: p,
            b: p,
            color,
            size: r,
            kind: 0,
            _pad: [0; 2],
        }
    }
    /// A filled arrowhead from `base` (centre of its back) to `tip`, `half` px wide each side.
    pub fn arrow(base: Point2, tip: Point2, half: f32, color: Rgba) -> Prim {
        Prim {
            a: base,
            b: tip,
            color,
            size: half,
            kind: 3,
            _pad: [0; 2],
        }
    }
    /// A pill between two screen corners: filled, or an outline `outline` px wide (dashed or not).
    pub fn pill(min: Point2, max: Point2, outline: f32, dashed: bool, color: Rgba) -> Prim {
        Prim {
            a: min,
            b: max,
            color,
            size: outline,
            kind: if dashed { 5 } else { 4 },
            _pad: [0; 2],
        }
    }
    pub fn line(p: Point2, q: Point2, w: f32, color: Rgba) -> Prim {
        Prim {
            a: p,
            b: q,
            color,
            size: w,
            kind: 1,
            _pad: [0; 2],
        }
    }
}

/// Text the GPU draws, in surface pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub text: String,
    /// Surface px: top-left for `centered = false`, top-centre otherwise.
    pub pos: [f32; 2],
    pub size: f32,
    pub color: [f32; 4],
    pub centered: bool,
}

// ---------------------------------------------------------------------------------------------
// The display list
// ---------------------------------------------------------------------------------------------

/// An anchor's on-screen radius `R` (px): `clamp(world × scale, min, max) × factor`. Item sizes
/// are relative to it, so a node keeps a readable size at every zoom without a new list.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Radius {
    pub world: f32,
    #[serde(default)]
    pub min: f32,
    #[serde(default = "big")]
    pub max: f32,
    #[serde(default = "one")]
    pub factor: f32,
    /// A box's half width and half height, in radii: an arrow stops at its edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extent: Option<[f32; 2]>,
}

fn big() -> f32 {
    1.0e6
}

fn one() -> f32 {
    1.0
}

impl Default for Radius {
    fn default() -> Self {
        Radius {
            world: 0.0,
            min: 0.0,
            max: big(),
            factor: 1.0,
            extent: None,
        }
    }
}

impl Radius {
    pub fn px(&self, scale: f32) -> f32 {
        (self.world * scale).clamp(self.min, self.max.max(self.min)) * self.factor
    }
}

/// A length in surface pixels relative to an anchor's radius `R`: `clamp(r × R + px, min, max)`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Len {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub r: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub px: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f32>,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

impl Len {
    /// A fixed number of pixels.
    pub const fn px(px: f32) -> Len {
        Len {
            r: 0.0,
            px,
            min: None,
            max: None,
        }
    }
    /// `r × R + px`.
    pub const fn of(r: f32, px: f32) -> Len {
        Len {
            r,
            px,
            min: None,
            max: None,
        }
    }
    pub const fn clamped(self, min: f32, max: f32) -> Len {
        Len {
            min: Some(min),
            max: Some(max),
            ..self
        }
    }
    pub fn eval(&self, radius: f32) -> f32 {
        let v = self.r * radius + self.px;
        let v = self.min.map_or(v, |m| v.max(m));
        self.max.map_or(v, |m| v.min(m))
    }
}

/// An item's alpha falls from 1 at `t0` to 0 at `t0 + dur` (canvas seconds); before `t0` it is
/// not drawn.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Fade {
    pub t0: f32,
    pub dur: f32,
}

/// What an item draws. Anchors are indices into the list's anchors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Shape {
    /// A filled circle of radius `r` (px).
    Disc { at: u32, r: Len, color: Rgba },
    /// A line between two anchors' centres, `width` px.
    Line {
        from: u32,
        to: u32,
        width: f32,
        color: Rgba,
    },
    /// A filled arrowhead on the line `from → to`, its tip `back` px before `to`'s centre
    /// (`R` is `to`'s), `len` px long and `half` px wide each side.
    Arrow {
        from: u32,
        to: u32,
        back: Len,
        len: f32,
        half: f32,
        color: Rgba,
    },
    /// A line between two boxes' sides, each at `dy` from its anchor, ending in an arrowhead:
    /// from one row of a table to a row of another. Each end takes the side facing the other.
    Link {
        from: u32,
        to: u32,
        from_half: Len,
        to_half: Len,
        from_dy: Len,
        to_dy: Len,
        width: f32,
        color: Rgba,
    },
    /// Direction flow: small arrowheads sliding from `from`'s rim to `to`'s on the IDE's clock.
    Flow { from: u32, to: u32, color: Rgba },
    /// A particle stream leaving `from`'s rim at `t0 + delay`, reaching `to`'s rim one `step`
    /// later, each particle shrinking and fading; `strength` scales its alpha.
    Stream {
        from: u32,
        to: u32,
        t0: f32,
        delay: f32,
        step: f32,
        color: Rgba,
        strength: f32,
    },
    /// A shock spreading out from the rim of `at` from `t0` (drawn under what sits on it).
    Shock {
        at: u32,
        t0: f32,
        color: Rgba,
        strength: f32,
    },
    /// A burst inside `at` from `t0`: a core flash swelling to the rim with sparks flying out,
    /// then settling.
    Burst {
        at: u32,
        t0: f32,
        color: Rgba,
        strength: f32,
    },
    /// An icon stroked on Lucide's 24-unit grid: `paths` are polylines, `dots` round dots;
    /// `size` px wide, centred `(dx, dy)` px from the anchor; `shadow` adds a soft drop shadow.
    Glyph {
        at: u32,
        #[serde(default)]
        dx: Len,
        #[serde(default)]
        dy: Len,
        size: Len,
        paths: Vec<Vec<[f32; 2]>>,
        #[serde(default)]
        dots: Vec<[f32; 2]>,
        color: Rgba,
        #[serde(default)]
        shadow: bool,
    },
    /// `count` dots of `dot` px on a circle of radius `r` (px) round the anchor.
    DotRing {
        at: u32,
        r: Len,
        count: u32,
        dot: f32,
        color: Rgba,
    },
    /// Text `(dx, dy)` px from the anchor: its top-left, or top-centre when `centered`.
    Text {
        at: u32,
        #[serde(default)]
        dx: Len,
        #[serde(default)]
        dy: Len,
        size: f32,
        color: Rgba,
        text: String,
        #[serde(default)]
        centered: bool,
    },
    /// A filled rectangle at `(dx, dy)` px from the anchor (its top-left), `w` by `h` px.
    Panel {
        at: u32,
        dx: Len,
        dy: Len,
        w: Len,
        h: Len,
        color: Rgba,
    },
    /// A chip: a pill at `(dx, dy)` px from the anchor (its top-left), [`chip_height`] tall and
    /// [`chip_width`] wide, with `text` in it (empty: a dot). `dashed` draws its outline dashed.
    Chip {
        at: u32,
        #[serde(default)]
        dx: Len,
        #[serde(default)]
        dy: Len,
        size: f32,
        text: String,
        color: Rgba,
        fill: Rgba,
        outline: Rgba,
        #[serde(default)]
        dashed: bool,
    },
}

/// Advance of an average glyph of the UI font, as a fraction of its size.
const GLYPH_W: f32 = 0.56;

/// How tall a chip of font `size` is.
pub fn chip_height(size: f32) -> f32 {
    (size * 1.45).round()
}

/// How wide a chip of `text` at font `size` is, by the average glyph: a renderer lays chips out
/// with it, and the canvas draws them to it. Empty text is a dot.
pub fn chip_width(text: &str, size: f32) -> f32 {
    let h = chip_height(size);
    if text.is_empty() {
        h
    } else {
        (text.chars().count() as f32 * GLYPH_W * size + h).round()
    }
}

impl Shape {
    /// The anchor whose radius sizes the item (and its level of detail).
    fn anchor(&self) -> u32 {
        match self {
            Shape::Disc { at, .. }
            | Shape::Shock { at, .. }
            | Shape::Burst { at, .. }
            | Shape::Glyph { at, .. }
            | Shape::DotRing { at, .. }
            | Shape::Text { at, .. }
            | Shape::Chip { at, .. }
            | Shape::Panel { at, .. } => *at,
            Shape::Line { to, .. }
            | Shape::Link { to, .. }
            | Shape::Arrow { to, .. }
            | Shape::Flow { to, .. }
            | Shape::Stream { to, .. } => *to,
        }
    }

    fn anchors(&self) -> [u32; 2] {
        match self {
            Shape::Line { from, to, .. }
            | Shape::Link { from, to, .. }
            | Shape::Arrow { from, to, .. }
            | Shape::Flow { from, to, .. }
            | Shape::Stream { from, to, .. } => [*from, *to],
            other => {
                let a = other.anchor();
                [a, a]
            }
        }
    }

    fn text_bytes(&self) -> usize {
        match self {
            Shape::Text { text, .. } | Shape::Chip { text, .. } => text.len(),
            _ => 0,
        }
    }

    fn points(&self) -> usize {
        match self {
            Shape::Glyph { paths, dots, .. } => {
                paths.iter().map(Vec::len).sum::<usize>() + dots.len()
            }
            _ => 0,
        }
    }
}

/// One item of a group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    #[serde(flatten)]
    pub shape: Shape,
    /// The id this item stands for: picking it reports this id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pick: Option<String>,
    /// Shown only while its anchor's radius (px) is in `[lo, hi)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lod: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade: Option<Fade>,
}

impl From<Shape> for Item {
    fn from(shape: Shape) -> Item {
        Item {
            shape,
            pick: None,
            lod: None,
            fade: None,
        }
    }
}

impl Item {
    pub fn pick(mut self, id: impl Into<String>) -> Item {
        self.pick = Some(id.into());
        self
    }
    pub fn lod(mut self, lo: f32, hi: f32) -> Item {
        self.lod = Some([lo, hi]);
        self
    }
    pub fn fade(mut self, t0: f32, dur: f32) -> Item {
        self.fade = Some(Fade { t0, dur });
        self
    }
}

/// Items drawn together, replaced together: an id, a z-order (lower first; equal z keeps list
/// order) and its items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    #[serde(default)]
    pub z: i32,
    pub items: Vec<Item>,
}

/// What a view shows, for the IDE's surfaces that are not yet the plugin's (the rail, context
/// menus, history): the place it is at and what it draws, by id. Bounded like the list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewInfo {
    /// The container the view is inside (`None`: the top level).
    pub focus: Option<String>,
    /// Containers expanded in place at this level.
    #[serde(default)]
    pub expanded: Vec<String>,
    /// The containers above the focus, outermost first.
    #[serde(default)]
    pub breadcrumb: Vec<String>,
    /// What to call the breadcrumb's containers the open file doesn't hold: `(id, label)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<(String, String)>,
    /// What is drawn, in draw order.
    #[serde(default)]
    pub nodes: Vec<ViewNode>,
    /// Connectors: the id picking one reports, and the ids it stands for.
    #[serde(default)]
    pub links: Vec<ViewLink>,
    /// Items left out by the view's own bound (shown as context, say).
    #[serde(default)]
    pub cut: usize,
    /// The view's own buttons in the render toolbar (ADR 0040).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ViewTool>,
    /// Ids starting with this offer Jump To, which goes to the level `jump:<id>` (ADR 0041).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jumps: Option<String>,
}

/// A button a render plugin adds to the render toolbar: a click sends
/// `Command { name: "tool", id }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewTool {
    pub id: String,
    pub label: String,
    /// Pressed in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub active: bool,
    /// The IDE toggles its drawer too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub drawer: bool,
    /// The IDE goes to this level too, or the top for an empty one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewNode {
    pub id: String,
    pub label: String,
    /// It can be entered or expanded.
    #[serde(default)]
    pub container: bool,
    /// Drawn as context from outside the focus.
    #[serde(default)]
    pub context: bool,
    /// What it folds back into (the node it was expanded from, or its owner).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewLink {
    pub pick: String,
    pub from: String,
    pub to: String,
    pub ids: Vec<String>,
    /// Finer ids it draws (directions of a crossing, say), when it has any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
}

/// What a renderer sends the IDE: any of a new list, a delta, a position frame, and its
/// liveness. JSON for the description, binary for the positions ([`Update::encode`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    /// Replace the whole list: its anchors' radii and its groups (positions below).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<List>,
    /// Groups added or replaced by id (after `list`, if both).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upsert: Vec<Group>,
    /// Groups removed by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<String>,
    /// Every anchor's position (binary on the wire; one per anchor).
    #[serde(skip)]
    pub positions: Option<Vec<Point2>>,
    /// `true`: the renderer animates positions and wants a tick every frame; `false`: it stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<bool>,
    /// Fit the camera to the positions.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fit: bool,
    /// What the view now shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<ViewInfo>,
    /// Open or close the IDE's drawer (ADR 0040).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawer: Option<bool>,
}

/// A whole list's description.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub anchors: Vec<Radius>,
    pub groups: Vec<Group>,
}

const MAGIC: &[u8; 4] = b"PWC1";
const NO_POSITIONS: u32 = u32::MAX;

impl Update {
    pub fn is_empty(&self) -> bool {
        self == &Update::default()
    }

    /// `PWC1`, the JSON length and the position count (`u32` LE, `u32::MAX` for none), the JSON,
    /// then the positions as `f32` LE pairs.
    pub fn encode(&self) -> Vec<u8> {
        let json = serde_json::to_vec(self).unwrap_or_default();
        let n = self.positions.as_ref().map_or(0, Vec::len);
        let mut out = Vec::with_capacity(12 + json.len() + n * 8);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        let count = self
            .positions
            .as_ref()
            .map_or(NO_POSITIONS, |p| p.len() as u32);
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&json);
        for p in self.positions.iter().flatten() {
            out.extend_from_slice(&p[0].to_le_bytes());
            out.extend_from_slice(&p[1].to_le_bytes());
        }
        out
    }

    /// Read [`Update::encode`]'s bytes, refusing anything malformed or past the bounds.
    pub fn decode(bytes: &[u8]) -> Result<Update, String> {
        if bytes.len() > MAX_UPDATE_BYTES {
            return Err(format!(
                "a canvas update of {} bytes is over the {MAX_UPDATE_BYTES}-byte bound",
                bytes.len()
            ));
        }
        if bytes.len() < 12 || &bytes[..4] != MAGIC {
            return Err("not a canvas update".into());
        }
        let word =
            |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        let json_len = word(4) as usize;
        let count = word(8);
        let json = bytes
            .get(12..12 + json_len)
            .ok_or("a canvas update shorter than its description")?;
        let mut u: Update = serde_json::from_slice(json).map_err(|e| format!("canvas: {e}"))?;
        if count != NO_POSITIONS {
            let count = count as usize;
            if count > MAX_ANCHORS {
                return Err(format!(
                    "{count} positions are over the {MAX_ANCHORS}-anchor bound"
                ));
            }
            let raw = bytes
                .get(12 + json_len..12 + json_len + count * 8)
                .ok_or("a canvas update shorter than its positions")?;
            let f = |c: &[u8]| f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
            u.positions = Some(
                raw.chunks_exact(8)
                    .map(|c| [f(&c[..4]), f(&c[4..])])
                    .collect(),
            );
        }
        Ok(u)
    }
}

// ---------------------------------------------------------------------------------------------
// Overlays: data the IDE has about ids (evidence, activity, isolation), drawn by the renderer
// ---------------------------------------------------------------------------------------------

/// A run status for an id (its subtree's roll-up).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "level", content = "count", rename_all = "camelCase")]
pub enum Status {
    /// Evidence and no problems.
    Ok,
    Warning(u32),
    Error(u32),
}

/// What kind of change lit an id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pulse {
    /// Code changed (an item, a call, a file).
    Change,
    /// A boundary's own symbol changed shape, moved or went away.
    Boundary,
}

/// An isolation island: who is inside, and which crossing ids enter it (inbound) or leave it
/// (outbound).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Island {
    pub members: Vec<String>,
    pub inbound: Vec<String>,
    pub outbound: Vec<String>,
}

/// Live activity, by id, in canvas seconds: when a change happened and how.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    /// Ids changed: what draws them, or contains them, lights.
    #[serde(default)]
    pub changed: BTreeMap<String, (f32, Pulse)>,
    /// Crossing ids changed: the connectors that carry them light.
    #[serde(default)]
    pub crossed: BTreeMap<String, (f32, Pulse)>,
    /// Ids a change could reach: when it happened and the delay (s) before it reaches them
    /// (call distance); what contains them lights then.
    #[serde(default)]
    pub reach: BTreeMap<String, (f32, f32)>,
    /// Crossing ids a change could reach, as `reach`: their connectors carry the wave.
    #[serde(default)]
    pub reach_crossed: BTreeMap<String, (f32, f32)>,
}

/// The IDE's data about ids, pushed to the active renderer whenever it changes (it decides how
/// to draw it). Bounded by what the IDE holds (the open file's blocks).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Overlays {
    /// The canvas clock when this was built (seconds).
    pub now: f32,
    #[serde(default)]
    pub status: BTreeMap<String, Status>,
    /// Ids whose evidence is stale (their code changed after the run).
    #[serde(default)]
    pub stale: Vec<String>,
    /// Crossing ids blocked for isolated testing (`<id>#<part>`: one part of it).
    #[serde(default)]
    pub blocked: Vec<String>,
    /// Ids holding data the Work Space cannot place, with a short note per problem.
    #[serde(default)]
    pub missing: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub island: Option<Island>,
    #[serde(default)]
    pub activity: Activity,
    /// Visual layers other plugins and agents put over the file (see [`Layer`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Layer>,
}

// ---------------------------------------------------------------------------------------------
// Overlay layers: marks other plugins (and agents) put over a file's view (phase C5)
// ---------------------------------------------------------------------------------------------

/// Where a file's overlay layers live: `<its folder>/.patchwork/overlays/<layer>.json`.
pub const LAYER_DIR: &str = ".patchwork/overlays";
/// Most layers read for one file, marks per layer, and bytes per layer file.
pub const MAX_LAYERS: usize = 64;
pub const MAX_MARKS: usize = 10_000;
pub const MAX_LAYER_BYTES: u64 = 2 * 1024 * 1024;

/// A mark's tone: the renderer maps it to its palette.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tone {
    #[default]
    Info,
    Good,
    Warn,
    Bad,
    Note,
}

/// One mark on an id: a halo, a short badge, a tone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(default)]
    pub tone: Tone,
    #[serde(default)]
    pub halo: bool,
}

/// A named layer of marks (a scan's alerts, a review's highlights). Layers are data: the renderer
/// merges them into what it draws; no plugin code runs in the canvas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer {
    pub name: String,
    pub marks: Vec<Mark>,
}

/// A layer file as written beside a file: the file (its name in that folder) it is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerFile {
    pub file: String,
    pub layer: String,
    pub marks: Vec<Mark>,
}

fn layer_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// Where layer `layer` of `file` is written.
pub fn layer_path(file: &std::path::Path, layer: &str) -> Result<std::path::PathBuf, String> {
    if !layer_name_ok(layer) {
        return Err(format!(
            "`{layer}`: a layer name is 1-64 letters, digits, `-`, `_` or `.`"
        ));
    }
    let dir = file.parent().unwrap_or(std::path::Path::new("."));
    Ok(dir.join(LAYER_DIR).join(format!("{layer}.json")))
}

/// Write (replace) layer `layer` of `file`; no marks removes it. Bounded.
pub fn write_layer(file: &std::path::Path, layer: &str, marks: Vec<Mark>) -> Result<(), String> {
    let path = layer_path(file, layer)?;
    if marks.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(format!("{}: {e}", path.display()))
            }
            _ => Ok(()),
        };
    }
    if marks.len() > MAX_MARKS {
        return Err(format!(
            "{} marks are over the {MAX_MARKS}-mark bound",
            marks.len()
        ));
    }
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or("no file name")?;
    let lf = LayerFile {
        file: name,
        layer: layer.to_owned(),
        marks,
    };
    let text = serde_json::to_string_pretty(&lf).map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX_LAYER_BYTES {
        return Err(format!("the layer is over {MAX_LAYER_BYTES} bytes"));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The layers written for `file`, by file name (bounded; what could not be read is reported).
pub fn read_layers(file: &std::path::Path) -> (Vec<Layer>, Vec<String>) {
    let (mut layers, mut problems) = (Vec::new(), Vec::new());
    let dir = file
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .join(LAYER_DIR);
    let Some(name) = file.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return (layers, problems);
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return (layers, problems);
    };
    let mut paths: Vec<std::path::PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    for p in paths {
        if layers.len() >= MAX_LAYERS {
            problems.push(format!(
                "{}: more than {MAX_LAYERS} layers; the rest are left out",
                dir.display()
            ));
            break;
        }
        let read = std::fs::metadata(&p)
            .map_err(|e| e.to_string())
            .and_then(|m| {
                if m.len() > MAX_LAYER_BYTES {
                    Err(format!("over {MAX_LAYER_BYTES} bytes"))
                } else {
                    std::fs::read(&p).map_err(|e| e.to_string())
                }
            })
            .and_then(|b| serde_json::from_slice::<LayerFile>(&b).map_err(|e| e.to_string()));
        match read {
            Ok(lf) if lf.file == name => {
                let mut marks = lf.marks;
                if marks.len() > MAX_MARKS {
                    problems.push(format!("{}: marks past {MAX_MARKS} left out", p.display()));
                    marks.truncate(MAX_MARKS);
                }
                layers.push(Layer {
                    name: lf.layer,
                    marks,
                });
            }
            Ok(_) => {}
            Err(e) => problems.push(format!("{}: {e}", p.display())),
        }
    }
    (layers, problems)
}

// ---------------------------------------------------------------------------------------------
// The retained canvas (IDE side)
// ---------------------------------------------------------------------------------------------

/// What one frame realized.
#[derive(Debug, Default)]
pub struct Realized {
    pub prims: Vec<Prim>,
    pub labels: Vec<Label>,
    /// Primitives dropped past [`MAX_PRIMS`].
    pub cut: usize,
}

/// The display list the IDE retains for the active renderer, with its camera.
#[derive(Debug, Default)]
pub struct Canvas {
    anchors: Vec<Radius>,
    positions: Vec<Point2>,
    groups: Vec<Group>,
    /// Group id → index in `groups`.
    index: HashMap<String, usize>,
    /// The positions the camera fits (the layout as it was fitted; moving nodes do not move the
    /// camera).
    frame: Vec<Point2>,
    pub view: ViewState,
    /// The renderer wants a tick every frame.
    pub live: bool,
    items: usize,
    text: usize,
    /// What the view shows, as the renderer last said.
    pub info: Option<ViewInfo>,
}

impl Canvas {
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub fn clear(&mut self) {
        *self = Canvas::default();
    }

    pub fn positions(&self) -> &[Point2] {
        &self.positions
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// Counts for status lines and reports: `(anchors, groups, items)`.
    pub fn counts(&self) -> (usize, usize, usize) {
        (self.anchors.len(), self.groups.len(), self.items)
    }

    /// Apply an update: whole, or not at all when it is malformed or past a bound (the error
    /// says which).
    pub fn apply(&mut self, u: Update) -> Result<(), String> {
        let (mut anchors, mut groups) = match &u.list {
            Some(l) => (l.anchors.clone(), l.groups.clone()),
            None => (self.anchors.clone(), Vec::new()),
        };
        if anchors.len() > MAX_ANCHORS {
            return Err(format!(
                "{} anchors are over the {MAX_ANCHORS}-anchor bound",
                anchors.len()
            ));
        }
        let positions = match &u.positions {
            Some(p) if p.len() != anchors.len() => {
                return Err(format!(
                    "{} positions for {} anchors",
                    p.len(),
                    anchors.len()
                ))
            }
            Some(p) => p.clone(),
            None if u.list.is_some() => {
                if !anchors.is_empty() && self.positions.len() != anchors.len() {
                    return Err("a new list's positions are missing".into());
                }
                self.positions.clone()
            }
            None => self.positions.clone(),
        };
        if u.list.is_none() {
            groups = self.groups.clone();
        }
        let mut index: HashMap<String, usize> = groups
            .iter()
            .enumerate()
            .map(|(i, g)| (g.id.clone(), i))
            .collect();
        for id in &u.remove {
            if let Some(i) = index.remove(id) {
                groups[i].items.clear();
                groups[i].id.clear();
            }
        }
        for g in u.upsert {
            match index.get(&g.id) {
                Some(&i) => groups[i] = g,
                None => {
                    index.insert(g.id.clone(), groups.len());
                    groups.push(g);
                }
            }
        }
        groups.retain(|g| !g.id.is_empty() || !g.items.is_empty());
        if groups.len() > MAX_GROUPS {
            return Err(format!(
                "{} groups are over the {MAX_GROUPS}-group bound",
                groups.len()
            ));
        }
        let mut items = 0usize;
        let mut text = 0usize;
        for g in &groups {
            items += g.items.len();
            text += g.id.len();
            for it in &g.items {
                text += it.shape.text_bytes() + it.pick.as_ref().map_or(0, String::len);
                if it.shape.points() > MAX_GLYPH_POINTS {
                    return Err(format!(
                        "a glyph in `{}` has {} points, over the {MAX_GLYPH_POINTS}-point bound",
                        g.id,
                        it.shape.points()
                    ));
                }
                if it
                    .shape
                    .anchors()
                    .iter()
                    .any(|&a| a as usize >= anchors.len())
                {
                    return Err(format!("an item in `{}` names a missing anchor", g.id));
                }
            }
        }
        if items > MAX_ITEMS {
            return Err(format!("{items} items are over the {MAX_ITEMS}-item bound"));
        }
        if text > MAX_TEXT_BYTES {
            return Err(format!(
                "{text} bytes of text are over the {MAX_TEXT_BYTES}-byte bound"
            ));
        }
        // Stable by z: equal z keeps list order.
        groups.sort_by_key(|g| g.z);
        let index = groups
            .iter()
            .enumerate()
            .map(|(i, g)| (g.id.clone(), i))
            .collect();
        let fit = u.fit || (u.list.is_some() && self.frame.is_empty());
        std::mem::swap(&mut self.anchors, &mut anchors);
        self.positions = positions;
        self.groups = groups;
        self.index = index;
        self.items = items;
        self.text = text;
        if let Some(l) = u.live {
            self.live = l;
        }
        if let Some(v) = u.view {
            self.info = Some(v);
        }
        if fit {
            self.fit();
        }
        Ok(())
    }

    /// Fit the camera to the positions as they are now.
    pub fn fit(&mut self) {
        self.frame.clone_from(&self.positions);
        // A box reaches past its centre, and all of it should show.
        for (p, a) in self.positions.iter().zip(&self.anchors) {
            if let Some([w, h]) = a.extent {
                let (w, h) = (w * a.world, h * a.world);
                self.frame.push([p[0] - w, p[1] - h]);
                self.frame.push([p[0] + w, p[1] + h]);
            }
        }
        self.view = ViewState::default();
    }

    pub fn camera(&self, region: Rect) -> Camera {
        camera(region, &self.frame, self.view)
    }

    pub fn pan(&mut self, d: [f32; 2]) {
        self.view.pan[0] += d[0];
        self.view.pan[1] += d[1];
    }

    pub fn zoom_at(&mut self, region: Rect, anchor: [f32; 2], factor: f32) {
        let frame = std::mem::take(&mut self.frame);
        self.view.zoom_at(region, &frame, anchor, factor);
        self.frame = frame;
    }

    fn radius(&self, a: u32, scale: f32) -> f32 {
        self.anchors.get(a as usize).map_or(0.0, |r| r.px(scale))
    }

    fn at(&self, a: u32) -> Point2 {
        self.positions
            .get(a as usize)
            .copied()
            .unwrap_or([0.0, 0.0])
    }

    fn shown(&self, it: &Item, scale: f32, time: f32) -> Option<f32> {
        if let Some([lo, hi]) = it.lod {
            let r = self.radius(it.shape.anchor(), scale);
            if r < lo || r >= hi {
                return None;
            }
        }
        match it.fade {
            Some(f) if time < f.t0 => None,
            Some(f) => {
                let m = 1.0 - (time - f.t0) / f.dur.max(1e-3);
                (m > 0.0).then_some(m.min(1.0))
            }
            None => Some(1.0),
        }
    }

    /// The id under surface pixel `px`: panels (the last drawn), then discs (nearest, within
    /// their radius + 2 px), then lines (within 6 px).
    pub fn pick(&self, region: Rect, px: [f32; 2], time: f32) -> Option<&str> {
        let cam = self.camera(region);
        let mut disc: Option<(f32, &str)> = None;
        let mut line: Option<(f32, &str)> = None;
        let mut panel: Option<&str> = None;
        for g in &self.groups {
            for it in &g.items {
                let Some(id) = it.pick.as_deref() else {
                    continue;
                };
                if self.shown(it, cam.scale, time).is_none() {
                    continue;
                }
                match &it.shape {
                    Shape::Panel {
                        at, dx, dy, w, h, ..
                    } => {
                        let s = cam.to_screen(self.at(*at));
                        let r = self.radius(*at, cam.scale);
                        let (x, y) = (s[0] + dx.eval(r), s[1] + dy.eval(r));
                        if (x..=x + w.eval(r)).contains(&px[0])
                            && (y..=y + h.eval(r)).contains(&px[1])
                        {
                            panel = Some(id);
                        }
                    }
                    Shape::Disc { at, r, .. } => {
                        let s = cam.to_screen(self.at(*at));
                        let rr = r.eval(self.radius(*at, cam.scale)) + 2.0;
                        let d2 = (s[0] - px[0]).powi(2) + (s[1] - px[1]).powi(2);
                        if d2 <= rr * rr && disc.is_none_or(|(b, _)| d2 < b) {
                            disc = Some((d2, id));
                        }
                    }
                    Shape::Line { from, to, .. } => {
                        let d = segment_distance(
                            px,
                            cam.to_screen(self.at(*from)),
                            cam.to_screen(self.at(*to)),
                        );
                        if d <= 6.0 && line.is_none_or(|(b, _)| d < b) {
                            line = Some((d, id));
                        }
                    }
                    _ => {}
                }
            }
        }
        panel.or(disc.or(line).map(|(_, id)| id))
    }

    /// The frame: every shown item through the camera at `time` (canvas seconds).
    pub fn realize(&self, region: Rect, time: f32) -> Realized {
        let cam = self.camera(region);
        let mut out = Realized {
            prims: Vec::with_capacity(self.items + 64),
            labels: Vec::new(),
            cut: 0,
        };
        for g in &self.groups {
            for it in &g.items {
                let Some(m) = self.shown(it, cam.scale, time) else {
                    continue;
                };
                if out.prims.len() >= MAX_PRIMS {
                    out.cut += 1;
                    continue;
                }
                self.draw(&it.shape, m, cam, time, &mut out);
            }
        }
        if out.prims.len() > MAX_PRIMS {
            out.cut += out.prims.len() - MAX_PRIMS;
            out.prims.truncate(MAX_PRIMS);
        }
        out
    }

    fn draw(&self, shape: &Shape, m: f32, cam: Camera, time: f32, out: &mut Realized) {
        let alpha = |c: Rgba| [c[0], c[1], c[2], c[3] * m];
        let prims = &mut out.prims;
        match shape {
            Shape::Panel {
                at,
                dx,
                dy,
                w,
                h,
                color,
            } => {
                let r = self.radius(*at, cam.scale);
                let s = cam.to_screen(self.at(*at));
                let a = [s[0] + dx.eval(r), s[1] + dy.eval(r)];
                let b = [a[0] + w.eval(r), a[1] + h.eval(r)];
                prims.push(Prim {
                    a,
                    b,
                    color: alpha(*color),
                    size: 0.0,
                    kind: 2,
                    _pad: [0; 2],
                });
            }
            Shape::Disc { at, r, color } => {
                let rr = r.eval(self.radius(*at, cam.scale));
                prims.push(Prim::circle(self.at(*at), rr, alpha(*color)));
            }
            Shape::Line {
                from,
                to,
                width,
                color,
            } => prims.push(Prim::line(
                self.at(*from),
                self.at(*to),
                *width,
                alpha(*color),
            )),
            Shape::Arrow {
                from,
                to,
                back,
                len,
                half,
                color,
            } => {
                let (p, q) = (self.at(*from), self.at(*to));
                let (sp, sq) = (cam.to_screen(p), cam.to_screen(q));
                let l = ((sq[0] - sp[0]).powi(2) + (sq[1] - sp[1]).powi(2))
                    .sqrt()
                    .max(1.0);
                let along = |px: f32| {
                    let t = (1.0 - px / l).clamp(0.0, 1.0);
                    [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]
                };
                let r = self.radius(*to, cam.scale);
                let mut b = back.eval(r);
                // A box: from its centre to its edge along the line, beyond `back`'s rim.
                if let Some([w, h]) = self.anchors.get(*to as usize).and_then(|a| a.extent) {
                    let (dx, dy) = ((sq[0] - sp[0]).abs() / l, (sq[1] - sp[1]).abs() / l);
                    let edge = (w * r / dx.max(1e-3)).min(h * r / dy.max(1e-3));
                    b += edge - r;
                }
                prims.push(Prim::arrow(along(b + len), along(b), *half, alpha(*color)));
            }
            Shape::Link {
                from,
                to,
                from_half,
                to_half,
                from_dy,
                to_dy,
                width,
                color,
            } => {
                let (ra, rb) = (self.radius(*from, cam.scale), self.radius(*to, cam.scale));
                let (a, b) = (self.at(*from), self.at(*to));
                let side = if b[0] >= a[0] { 1.0 } else { -1.0 };
                let p = [
                    a[0] + side * from_half.eval(ra) / cam.scale,
                    a[1] + from_dy.eval(ra) / cam.scale,
                ];
                let q = [
                    b[0] - side * to_half.eval(rb) / cam.scale,
                    b[1] + to_dy.eval(rb) / cam.scale,
                ];
                prims.push(Prim::line(p, q, *width, alpha(*color)));
                let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
                let l = (dx * dx + dy * dy).sqrt().max(1e-3);
                let back = 9.0 / cam.scale / l;
                let base = [q[0] - dx * back, q[1] - dy * back];
                prims.push(Prim::arrow(base, q, 4.5, alpha(*color)));
                prims.extend(flow(
                    cam.to_screen(p),
                    cam.to_screen(q),
                    (0.0, 0.0),
                    time,
                    alpha(*color),
                    cam,
                ));
            }
            Shape::Flow { from, to, color } => {
                let rims = (self.radius(*from, cam.scale), self.radius(*to, cam.scale));
                prims.extend(flow(
                    cam.to_screen(self.at(*from)),
                    cam.to_screen(self.at(*to)),
                    rims,
                    time,
                    alpha(*color),
                    cam,
                ));
            }
            Shape::Stream {
                from,
                to,
                t0,
                delay,
                step,
                color: c,
                strength,
            } => {
                let age = time - t0;
                let (sq, sp) = (cam.to_screen(self.at(*from)), cam.to_screen(self.at(*to)));
                let (dx, dy) = (sp[0] - sq[0], sp[1] - sq[1]);
                let len = (dx * dx + dy * dy).sqrt().max(1.0);
                let (ux, uy) = (dx / len, dy / len);
                let (r0, r1) = (self.radius(*from, cam.scale), self.radius(*to, cam.scale));
                let span = (len - r0 - r1).max(0.0);
                for j in 0..PARTICLES {
                    let k = (age - delay - j as f32 * PARTICLE_GAP) / step.max(1e-3);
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
                    let a = strength * (0.35 + 0.65 * decay) * m;
                    prims.push(Prim::line(
                        at((k - 0.07).max(0.0)),
                        at(k),
                        (4.0 * decay).max(1.0),
                        [c[0], c[1], c[2], 0.45 * a * c[3]],
                    ));
                    prims.push(Prim::circle(
                        at(k),
                        2.0 + 3.5 * decay,
                        [c[0], c[1], c[2], 0.95 * a * c[3]],
                    ));
                }
            }
            Shape::Shock {
                at,
                t0,
                color: c,
                strength,
            } => {
                let r = self.radius(*at, cam.scale);
                let k = (time - t0 - BURST_SECONDS * 0.8) / SHOCK_SECONDS;
                if (0.0..1.0).contains(&k) {
                    let a = 0.7 * strength * (1.0 - k) * (1.0 - k) * m * c[3];
                    let p = self.at(*at);
                    prims.push(Prim::circle(
                        p,
                        r + 4.0 + 22.0 * k,
                        [c[0], c[1], c[2], a * 0.5],
                    ));
                    prims.push(Prim::circle(p, r + 2.0 + 10.0 * k, [c[0], c[1], c[2], a]));
                }
            }
            Shape::Burst {
                at,
                t0,
                color: c,
                strength,
            } => {
                let since = time - t0;
                let r = self.radius(*at, cam.scale);
                let p = self.at(*at);
                let s = strength * m * c[3];
                if (0.0..BURST_SECONDS).contains(&since) {
                    // Core flash, swelling to fill the node.
                    let k = since / BURST_SECONDS;
                    prims.push(Prim::circle(
                        p,
                        r * (0.3 + 0.7 * k),
                        [c[0], c[1], c[2], 0.95 * s],
                    ));
                    // Sparks flying from the centre to the rim, turning slightly as they go.
                    let sc = cam.to_screen(p);
                    for j in 0..SPARKS {
                        let ang = j as f32 * std::f32::consts::TAU / SPARKS as f32 + k * 0.6;
                        let d = r * (0.2 + 0.85 * k);
                        let at = cam.to_world([sc[0] + ang.cos() * d, sc[1] + ang.sin() * d]);
                        let size = (2.8 * (1.0 - 0.5 * k)).max(1.0);
                        prims.push(Prim::circle(at, size, [c[0], c[1], c[2], s]));
                    }
                } else if (BURST_SECONDS..PULSE_SECONDS).contains(&since) {
                    // Then the flash settles.
                    let k = (since - BURST_SECONDS) / (PULSE_SECONDS - BURST_SECONDS);
                    prims.push(Prim::circle(p, r, [c[0], c[1], c[2], 0.95 * s * (1.0 - k)]));
                }
            }
            Shape::Glyph {
                at,
                dx,
                dy,
                size,
                paths,
                dots,
                color,
                shadow,
            } => {
                let r = self.radius(*at, cam.scale);
                let s = cam.to_screen(self.at(*at));
                let centre = [s[0] + dx.eval(r), s[1] + dy.eval(r)];
                glyph(
                    prims,
                    centre,
                    size.eval(r),
                    paths,
                    dots,
                    alpha(*color),
                    *shadow,
                    cam,
                );
            }
            Shape::DotRing {
                at,
                r,
                count,
                dot,
                color,
            } => {
                let p = self.at(*at);
                // Centres are world units, radii screen pixels.
                let ring = r.eval(self.radius(*at, cam.scale)) / cam.scale.max(1e-3);
                let n = (*count).min(360);
                for k in 0..n {
                    let a = k as f32 / n as f32 * std::f32::consts::TAU;
                    prims.push(Prim::circle(
                        [p[0] + ring * a.cos(), p[1] + ring * a.sin()],
                        *dot,
                        alpha(*color),
                    ));
                }
            }
            Shape::Text {
                at,
                dx,
                dy,
                size,
                color,
                text,
                centered,
            } => {
                let r = self.radius(*at, cam.scale);
                let s = cam.to_screen(self.at(*at));
                out.labels.push(Label {
                    text: text.clone(),
                    pos: [s[0] + dx.eval(r), s[1] + dy.eval(r)],
                    size: *size,
                    color: alpha(*color),
                    centered: *centered,
                });
            }
            Shape::Chip {
                at,
                dx,
                dy,
                size,
                text,
                color,
                fill,
                outline,
                dashed,
            } => {
                let r = self.radius(*at, cam.scale);
                let s = cam.to_screen(self.at(*at));
                let (w, h) = (chip_width(text, *size), chip_height(*size));
                let min = [s[0] + dx.eval(r), s[1] + dy.eval(r)];
                let max = [min[0] + w, min[1] + h];
                prims.push(Prim::pill(min, max, 0.0, false, alpha(*fill)));
                prims.push(Prim::pill(min, max, 1.0, *dashed, alpha(*outline)));
                if !text.is_empty() {
                    out.labels.push(Label {
                        text: text.clone(),
                        pos: [min[0] + w / 2.0, min[1] + (h - *size * 1.25) / 2.0],
                        size: *size,
                        color: alpha(*color),
                        centered: true,
                    });
                }
            }
        }
    }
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

/// How long a burst pulses (seconds), its core flash, and its shock.
pub const PULSE_SECONDS: f32 = 1.5;
const BURST_SECONDS: f32 = 0.45;
const SHOCK_SECONDS: f32 = 0.6;
/// Sparks in a burst, particles in a stream and the seconds between them.
const SPARKS: usize = 14;
const PARTICLES: usize = 7;
const PARTICLE_GAP: f32 = 0.06;

/// Direction flow: arrowheads every `FLOW_GAP` px, moving at `FLOW_SPEED` px/s.
const FLOW_GAP: f32 = 34.0;
const FLOW_SPEED: f32 = 26.0;
/// Arrowhead length and half-width (px) of the flow.
const ARROW_LEN: f32 = 7.0;
pub const FLOW_HALF: f32 = 3.5;
const FLOW_MAX: usize = 256;

/// Arrowheads sliding from screen point `from` to `to` between the two rims (`rims` px),
/// pointing the way the line goes; `time` in seconds moves them along.
fn flow(
    from: [f32; 2],
    to: [f32; 2],
    rims: (f32, f32),
    time: f32,
    color: Rgba,
    cam: Camera,
) -> Vec<Prim> {
    let d = [to[0] - from[0], to[1] - from[1]];
    let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
    let (start, end) = (rims.0 + ARROW_LEN + 2.0, len - rims.1 - 4.0);
    if end - start < ARROW_LEN {
        return vec![];
    }
    let u = [d[0] / len, d[1] / len];
    let at = |s: f32, back: f32| {
        cam.to_world([from[0] + u[0] * (s - back), from[1] + u[1] * (s - back)])
    };
    let mut out = Vec::new();
    let mut s = start + (time * FLOW_SPEED).rem_euclid(FLOW_GAP);
    while s < end && out.len() < FLOW_MAX {
        out.push(Prim::arrow(at(s, ARROW_LEN), at(s, 0.0), FLOW_HALF, color));
        s += FLOW_GAP;
    }
    out
}

/// Stroke an icon drawn on Lucide's 24-unit grid, `size` px wide, centred on screen point
/// `centre`: `path`s are polylines, `dots` round dots; the stroke is Lucide's 2 units with round
/// joins and caps, as the HTML icons draw it.
#[allow(clippy::too_many_arguments)]
fn glyph(
    prims: &mut Vec<Prim>,
    centre: [f32; 2],
    size: f32,
    paths: &[Vec<[f32; 2]>],
    dots: &[[f32; 2]],
    color: Rgba,
    shadow: bool,
    cam: Camera,
) {
    let k = size / 24.0;
    let w = (2.0 * k).max(1.25);
    let shade = [0.0, 0.0, 0.0, 0.6 * color[3]];
    let passes: &[(f32, f32, f32, Rgba)] = if shadow {
        &[(1.0, 1.5, 1.0, shade), (0.0, 0.0, 0.0, color)]
    } else {
        &[(0.0, 0.0, 0.0, color)]
    };
    for &(dx, dy, extra, c) in passes {
        let at = |p: [f32; 2]| {
            cam.to_world([
                centre[0] + (p[0] - 12.0) * k + dx,
                centre[1] + (p[1] - 12.0) * k + dy,
            ])
        };
        for path in paths {
            for pair in path.windows(2) {
                prims.push(Prim::line(at(pair[0]), at(pair[1]), w + extra, c));
            }
        }
        for &pt in paths.iter().flatten().chain(dots) {
            prims.push(Prim::circle(at(pt), (w + extra) * 0.5, c));
        }
    }
}

#[cfg(test)]
mod chip_tests {
    use super::*;

    #[test]
    fn a_chip_is_a_filled_pill_an_outline_and_its_text_and_stays_a_fixed_size() {
        let mut c = Canvas::default();
        let chip = |text: &str, dashed: bool| {
            Item::from(Shape::Chip {
                at: 0,
                dx: Len::px(-10.0),
                dy: Len::of(1.0, 4.0),
                size: 10.0,
                text: text.into(),
                color: [1.0; 4],
                fill: [0.2, 0.2, 0.2, 1.0],
                outline: [0.9, 0.9, 0.9, 1.0],
                dashed,
            })
        };
        c.apply(Update {
            list: Some(List {
                anchors: vec![Radius {
                    world: 10.0,
                    min: 4.0,
                    max: 20.0,
                    factor: 1.0,
                    extent: None,
                }],
                groups: vec![Group {
                    id: "g".into(),
                    z: 0,
                    items: vec![chip("planned", true), chip("", false)],
                }],
            }),
            positions: Some(vec![[0.0, 0.0]]),
            ..Update::default()
        })
        .unwrap();
        let region = [0.0, 0.0, 400.0, 300.0];
        let f = c.realize(region, 0.0);
        let kinds: Vec<u32> = f.prims.iter().map(|p| p.kind).collect();
        assert_eq!(kinds, [4, 5, 4, 4], "a dashed outline, then a plain one");
        assert_eq!(f.labels.len(), 1, "a dot has no text");
        assert_eq!(f.labels[0].text, "planned");
        let w = f.prims[0].b[0] - f.prims[0].a[0];
        assert_eq!(w, chip_width("planned", 10.0));
        // Zoomed, it stays the same size: text is read at a fixed size.
        let centre = c.camera(region).to_screen([0.0, 0.0]);
        c.zoom_at(region, centre, 3.0);
        let z = c.realize(region, 0.0);
        assert_eq!(z.prims[0].b[0] - z.prims[0].a[0], w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGION: Rect = [0.0, 0.0, 800.0, 600.0];

    fn node() -> Radius {
        Radius {
            world: 28.0,
            min: 6.0,
            max: 34.0,
            factor: 1.0,
            extent: None,
        }
    }

    fn two() -> Update {
        let disc = |at: u32, id: &str| {
            Item::from(Shape::Disc {
                at,
                r: Len::of(1.0, 0.0),
                color: [1.0; 4],
            })
            .pick(id)
        };
        Update {
            list: Some(List {
                anchors: vec![node(), node()],
                groups: vec![
                    Group {
                        id: "e".into(),
                        z: 0,
                        items: vec![Item::from(Shape::Line {
                            from: 0,
                            to: 1,
                            width: 1.5,
                            color: [1.0; 4],
                        })
                        .pick("edge")],
                    },
                    Group {
                        id: "a".into(),
                        z: 1,
                        items: vec![disc(0, "a")],
                    },
                    Group {
                        id: "b".into(),
                        z: 1,
                        items: vec![disc(1, "b")],
                    },
                ],
            }),
            positions: Some(vec![[0.0, 0.0], [400.0, 0.0]]),
            ..Update::default()
        }
    }

    #[test]
    fn updates_round_trip_with_binary_positions() {
        let u = two();
        let bytes = u.encode();
        assert_eq!(&bytes[..4], b"PWC1");
        // The positions are the last 16 bytes, as f32 pairs.
        assert_eq!(
            &bytes[bytes.len() - 8..bytes.len() - 4],
            &400f32.to_le_bytes()
        );
        assert_eq!(Update::decode(&bytes).unwrap(), u);
        let frame = Update {
            positions: Some(vec![[1.0, 2.0]]),
            ..Update::default()
        };
        let bytes = frame.encode();
        // A position frame is a tiny header, `{}` and the floats.
        assert_eq!(bytes.len(), 12 + 2 + 8);
        assert_eq!(Update::decode(&bytes).unwrap(), frame);
        assert!(Update::decode(b"nope").is_err());
        assert!(Update::decode(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn the_canvas_picks_discs_first_then_lines_and_fits_new_lists() {
        let mut c = Canvas::default();
        c.apply(two()).unwrap();
        let cam = c.camera(REGION);
        // A new list is fitted: its middle is the region's.
        let mid = cam.to_screen([200.0, 0.0]);
        assert!((mid[0] - 400.0).abs() < 0.01 && (mid[1] - 300.0).abs() < 0.01);
        assert_eq!(c.pick(REGION, cam.to_screen([0.0, 0.0]), 0.0), Some("a"));
        assert_eq!(
            c.pick(REGION, cam.to_screen([200.0, 2.0]), 0.0),
            Some("edge")
        );
        assert_eq!(c.pick(REGION, [5.0, 590.0], 0.0), None);
    }

    #[test]
    fn deltas_replace_groups_by_id_and_frames_move_anchors_without_moving_the_camera() {
        let mut c = Canvas::default();
        c.apply(two()).unwrap();
        let cam = c.camera(REGION);
        c.apply(Update {
            upsert: vec![Group {
                id: "a".into(),
                z: 1,
                items: vec![Item::from(Shape::Disc {
                    at: 0,
                    r: Len::px(3.0),
                    color: [0.5; 4],
                })],
            }],
            remove: vec!["b".into()],
            ..Update::default()
        })
        .unwrap();
        assert_eq!(c.counts(), (2, 2, 2));
        let r = c.realize(REGION, 0.0);
        assert!(r.prims.iter().any(|p| p.kind == 0 && p.size == 3.0));
        c.apply(Update {
            positions: Some(vec![[50.0, 0.0], [400.0, 0.0]]),
            ..Update::default()
        })
        .unwrap();
        assert_eq!(c.positions()[0], [50.0, 0.0]);
        assert_eq!(c.camera(REGION), cam, "frames do not refit");
    }

    #[test]
    fn over_bound_or_malformed_updates_are_refused_whole() {
        let mut c = Canvas::default();
        c.apply(two()).unwrap();
        let before = c.counts();
        let bad = Update {
            upsert: vec![Group {
                id: "x".into(),
                z: 0,
                items: vec![Item::from(Shape::Disc {
                    at: 9,
                    r: Len::px(1.0),
                    color: [1.0; 4],
                })],
            }],
            ..Update::default()
        };
        assert!(c.apply(bad).unwrap_err().contains("missing anchor"));
        let wrong = Update {
            positions: Some(vec![[0.0, 0.0]]),
            ..Update::default()
        };
        assert!(c.apply(wrong).is_err());
        let many = Update {
            upsert: vec![Group {
                id: "big".into(),
                z: 0,
                items: vec![
                    Item::from(Shape::Disc {
                        at: 0,
                        r: Len::px(1.0),
                        color: [1.0; 4],
                    });
                    MAX_ITEMS + 1
                ],
            }],
            ..Update::default()
        };
        assert!(c.apply(many).unwrap_err().contains("item bound"));
        assert_eq!(c.counts(), before, "nothing of a refused update applies");
    }

    #[test]
    fn sizes_follow_the_anchor_radius_so_zoom_needs_no_new_list() {
        let mut c = Canvas::default();
        c.apply(two()).unwrap();
        let r0 = c
            .realize(REGION, 0.0)
            .prims
            .iter()
            .find(|p| p.kind == 0)
            .unwrap()
            .size;
        c.zoom_at(REGION, [400.0, 300.0], 0.1);
        let r1 = c
            .realize(REGION, 0.0)
            .prims
            .iter()
            .find(|p| p.kind == 0)
            .unwrap()
            .size;
        assert!(r1 < r0 && r1 >= 6.0, "{r0} → {r1}: clamped at the minimum");
    }

    #[test]
    fn levels_of_detail_and_fades_hide_items() {
        let text = |lo: f32, hi: f32| {
            Item::from(Shape::Text {
                at: 0,
                dx: Len::default(),
                dy: Len::of(1.0, 6.0),
                size: 12.0,
                color: [1.0; 4],
                text: format!("{lo}"),
                centered: true,
            })
            .lod(lo, hi)
        };
        let mut c = Canvas::default();
        let mut u = two();
        u.list.as_mut().unwrap().groups.push(Group {
            id: "t".into(),
            z: 2,
            items: vec![
                text(0.0, 14.0),
                text(14.0, 1e9),
                Item::from(Shape::Disc {
                    at: 1,
                    r: Len::px(9.0),
                    color: [1.0; 4],
                })
                .fade(1.0, 2.0),
            ],
        });
        c.apply(u).unwrap();
        let r = c.realize(REGION, 0.0);
        assert_eq!(r.labels.len(), 1);
        assert_eq!(r.labels[0].text, "14");
        assert!(!r.prims.iter().any(|p| p.size == 9.0), "not yet faded in");
        let half = c.realize(REGION, 2.0);
        let d = half.prims.iter().find(|p| p.size == 9.0).unwrap();
        assert!((d.color[3] - 0.5).abs() < 1e-3);
        assert!(!c.realize(REGION, 3.5).prims.iter().any(|p| p.size == 9.0));
        c.zoom_at(REGION, [400.0, 300.0], 0.05);
        assert_eq!(c.realize(REGION, 0.0).labels[0].text, "0");
    }

    #[test]
    fn layers_are_written_beside_their_file_read_back_and_bounded() {
        let dir = std::env::temp_dir().join(format!("pw-layers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.acf");
        let mark = |id: &str| Mark {
            id: id.into(),
            badge: Some("2 alerts".into()),
            tone: Tone::Bad,
            halo: true,
        };
        write_layer(&file, "zap", vec![mark("sys.a")]).unwrap();
        // Another file's layer in the same folder is not this file's.
        write_layer(&dir.join("b.acf"), "other", vec![mark("x")]).unwrap();
        let (layers, problems) = read_layers(&file);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].name, "zap");
        assert_eq!(layers[0].marks[0].tone, Tone::Bad);
        assert!(
            write_layer(&file, "../x", vec![mark("a")]).is_err(),
            "names are plain"
        );
        let many = vec![mark("a"); MAX_MARKS + 1];
        assert!(write_layer(&file, "big", many).is_err(), "bounded");
        write_layer(&file, "zap", vec![]).unwrap();
        assert!(
            read_layers(&file).0.is_empty(),
            "no marks removes the layer"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn flows_move_with_the_clock_from_rim_to_rim() {
        let mut c = Canvas::default();
        let mut u = two();
        u.list.as_mut().unwrap().groups[0].items.push(
            Shape::Flow {
                from: 0,
                to: 1,
                color: [1.0; 4],
            }
            .into(),
        );
        c.apply(u).unwrap();
        let heads = |t: f32| -> Vec<Prim> {
            c.realize(REGION, t)
                .prims
                .into_iter()
                .filter(|p| p.kind == 3)
                .collect()
        };
        let now = heads(0.0);
        assert!(now.len() >= 2);
        assert!(now.iter().all(|a| a.b[0] > a.a[0]), "pointing from → to");
        assert!(heads(0.25)[0].b[0] > now[0].b[0], "moving towards `to`");
    }
}

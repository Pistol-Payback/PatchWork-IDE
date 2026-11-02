//! Render window core, native Rust (ADR 0004). Contract: `docs/contracts/renderer.md`.
//!
//! - [`scene`]: ACF + render profile + focus → the nodes, lifted edges and breadcrumb
//!   the window shows. Everything a TypeScript render plugin did in Nif Kit, minus drawing.
//! - [`RenderPlugin`]: a render plugin lays out a scene and owns the right rail. Render plugins
//!   are plugins' own code (block-graph and knowledge-graph live in the PatchWork-Plugins
//!   repository, ADR 0017), registered with the file types they open in the master registry
//!   (`pw-host`); [`plugins`] holds the one built in, the text viewer.
//! - [`view`], [`sim`] and (feature `gpu`) [`gpu`]: drawing, the live simulation and wgpu.
//! - [`RenderCore`], [`Push`], [`Rail`]: the render plugin core's conversation with a render
//!   plugin (ADR 0017 §3): the core pushes to the plugin (its file, changes, input, selection,
//!   resize, overlays, place, commands), the plugin calls the core (select, open, redraw,
//!   status, problems, file facts), and the plugin says what the right rail shows.
//! - [`canvas`]: the canvas protocol (design `ide-canvas-and-acf-plugin.md` §2): the display
//!   list a renderer retains in the IDE, the IDE's camera, picking and per-frame realization.

pub mod canvas;
#[cfg(feature = "gpu")]
pub mod gpu;
pub mod plugins;
pub mod scene;
pub mod sim;
pub mod view;

use std::path::{Path, PathBuf};

use pw_core::registry::Diagnostic;
use scene::{Point, Scene};
use serde::{Deserialize, Serialize};

/// Input over the render lane, in lane pixels (physical), as the page forwards it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LaneInput {
    /// Primary button pressed; `ctrl`: Ctrl/Cmd held (additive selection).
    Down {
        x: f32,
        y: f32,
        ctrl: bool,
    },
    Up {
        x: f32,
        y: f32,
        ctrl: bool,
    },
    Move {
        x: f32,
        y: f32,
    },
    DoubleClick {
        x: f32,
        y: f32,
    },
    /// `notches`: positive = away from the user (zoom in).
    Wheel {
        x: f32,
        y: f32,
        notches: f32,
    },
    /// Right-click: the context menu.
    Context {
        x: f32,
        y: f32,
    },
    /// The pointer left the lane: nothing is hovered.
    Leave,
    /// The press ended without a release (the pointer was cancelled or lost its capture): any
    /// drag stops where it is, and nothing is clicked.
    Cancel,
    /// A key while the lane has focus, as a Windows virtual-key code.
    Key {
        code: u32,
    },
}

/// What the render plugin core pushes to the active render plugin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Push<'a> {
    /// Its file was opened in it.
    Open { path: &'a Path },
    /// Its file changed (on disk, or saved from an editor).
    Changed { path: &'a Path },
    /// The selection changed (the tree, Connections, Back, the graph).
    Selection { ids: &'a [String] },
    /// The render lane moved or resized: `[x, y, width, height]`, physical pixels.
    Resize { lane: [f32; 4] },
    /// Input over the render lane, in lane pixels (renderers without a canvas).
    Input(LaneInput),
    /// Input over the canvas: coordinates in **world** units, with the id the IDE picked there
    /// (the display list's `pick`). The IDE pans and zooms itself; a renderer that takes a
    /// `Down` keeps the pointer until `Up` or `Cancel` (the IDE does not pan meanwhile).
    Pointer {
        input: LaneInput,
        picked: Option<&'a str>,
    },
    /// The IDE's data about ids changed (evidence, activity, isolation): the renderer draws it.
    Overlays(&'a canvas::Overlays),
    /// Go to a place (Back, a saved session, a breadcrumb): the container to show and the
    /// containers expanded in place.
    Place {
        focus: Option<&'a str>,
        expanded: &'a [String],
    },
    /// A command on the view (`enter`, `up`, `expand`, `collapse`, `reveal`, `relayout`, …) and
    /// the id it applies to; a renderer ignores what it does not know.
    Command { name: &'a str, id: Option<&'a str> },
}

/// Facts about a file the core can give a render plugin (for its rail, say).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileFacts {
    pub path: PathBuf,
    /// The Work Space group and root that hold it, and its path in that root.
    pub group: Option<String>,
    pub root: Option<String>,
    pub rel: Option<String>,
    pub read_only: bool,
    /// The System whose code it is (`(id, name)`), from code membership.
    pub owner: Option<(String, String)>,
    pub bytes: u64,
    /// Lines, when the file is text and small enough to count (bounded).
    pub lines: Option<usize>,
    /// The views registered for its type, best first (`(id, label)`), and the active one.
    pub views: Vec<(String, String)>,
    pub active_view: String,
}

/// What the core does for a render plugin that calls it. Calls are applied after the plugin
/// returns, never re-entrantly.
pub trait RenderCore {
    /// Select a block of the open ACF.
    fn select(&mut self, id: &str);
    /// Add a block to the selection, or take it out (Ctrl+click).
    fn toggle_select(&mut self, id: &str) {
        self.select(id);
    }
    /// Open a file (through the views registered for its type).
    fn open(&mut self, path: &Path);
    /// Draw the lane again on the next frame.
    fn request_redraw(&mut self);
    /// Say something on the status line.
    fn set_status(&mut self, text: &str);
    /// Report a problem: it appears in the Warnings dropdown under the plugin.
    fn report(&mut self, problem: Diagnostic);
    /// Facts about a file in the Work Space.
    fn file_facts(&self, path: &Path) -> Option<FileFacts>;
}

/// What a render plugin puts in the right rail while its view is active (it owns the slot).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "file", rename_all = "camelCase")]
pub enum Rail {
    /// The ACF rail the core provides: Concept Tree over Block Details.
    Acf,
    /// A file's facts and the views that open it.
    File(Box<FileFacts>),
    /// Nothing.
    Empty,
}

/// A render plugin (Nif Kit `RenderPlugin`, API [`pw_plugins::render::RENDER_PLUGIN_API`]): it
/// owns the render lane and the right rail while its view is active (ADR 0017).
pub trait RenderPlugin: Send {
    /// `<name>@<version>`, as named by render profiles.
    fn id(&self) -> &'static str;
    /// Node positions in scene units, one per `scene.nodes` entry, deterministic for a scene.
    fn layout(&self, scene: &Scene) -> Vec<Point>;
    /// Parameters of a live force simulation the render window keeps running (nodes move,
    /// settle and follow drags), or `None` for a fixed layout whose nodes can only be dragged.
    fn live(&self) -> Option<sim::Params> {
        None
    }
    /// The core pushes something; return `true` if the plugin took it (the core then does not
    /// handle it itself — e.g. input it consumed).
    fn push(&mut self, _push: &Push, _core: &mut dyn RenderCore) -> bool {
        false
    }
    /// What the right rail shows (it may ask the core for facts).
    fn rail(&self, _core: &dyn RenderCore) -> Rail {
        Rail::Acf
    }
    /// The canvas: what changed in the display list it retains in the IDE since the last call
    /// (`None`: nothing). The IDE asks after each push, and every frame while the renderer is
    /// live, with `tick` = the seconds since the last frame (advance the animation first). An
    /// error (a library's malformed update, say) is reported in Warnings, never drawn.
    fn canvas(&mut self, _tick: Option<f32>) -> Result<Option<canvas::Update>, String> {
        Ok(None)
    }
}

pub use plugins::text::TextView;

/// A plain grid for `scene`: the core's last resort when a scene has no render plugin to lay it
/// out (positions stay readable; nothing is guessed about the concept).
pub fn grid_layout(scene: &Scene) -> Vec<Point> {
    let n = scene.nodes.len();
    let cols = (n as f32).sqrt().ceil().max(1.0) as usize;
    (0..n)
        .map(|i| Point {
            x: (i % cols) as f32 * 120.0,
            y: (i / cols) as f32 * 120.0,
        })
        .collect()
}

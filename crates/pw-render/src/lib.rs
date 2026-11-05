//! Render window core, native Rust (ADR 0004). Contract: `docs/contracts/renderer.md`.
//!
//! The IDE's half of rendering (design `ide-canvas-and-acf-plugin.md`, phase C2): the canvas a
//! renderer draws into and the conversation with it. What a view draws — scene projection,
//! layouts, simulation, the picture itself — is its renderer's own code (the graph engine is the
//! `acf` plugin's, in its own repository, ADR 0017).
//!
//! - [`canvas`]: the canvas protocol: the display list a renderer retains in the IDE (anchors,
//!   groups of world-anchored items, deltas, binary position frames), the IDE's camera, picking
//!   and per-frame realization into GPU primitives.
//! - [`RenderPlugin`]: a renderer. Renderers are plugins' own code, registered with the file
//!   types they open in the master registry (`pw-host`); [`plugins`] holds the one built in, the
//!   text viewer.
//! - [`RenderCore`], [`Push`], [`Rail`]: the render plugin core's conversation with a renderer
//!   (ADR 0017 §3): the core pushes to it (its file, changes, input, selection, resize, overlays,
//!   place, commands), it calls the core (select, open, redraw, status, problems, file facts,
//!   view context), and it says what the right rail shows.
//! - [`panel`]: the panel API: the rows and sections a renderer fills the IDE's tree and
//!   details surfaces with (phase C3).
//! - (feature `gpu`) [`gpu`]: wgpu drawing of realized primitives.

pub mod canvas;
#[cfg(feature = "gpu")]
pub mod gpu;
pub mod panel;
pub mod plugins;

use std::path::{Path, PathBuf};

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
    /// (the display list's `pick`). The IDE pans, zooms and fits itself, and tells clicks from
    /// drags: while a button is down, `Move` arrives only once the pointer has moved past its
    /// drag threshold. A renderer that takes a `Down` keeps the pointer (the IDE does not pan)
    /// until `Up` or `Cancel`; an `Up` it does not take after no drag is a click the IDE handles
    /// (select what was picked), as is a `DoubleClick` or `Context` it does not take.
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

/// What a profile-driven renderer needs to read its file the way the IDE does: the render
/// profile chosen for it (qualified id) and the plugin folders the registry is built from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewContext {
    pub profile: Option<String>,
    pub plugin_dirs: Vec<PathBuf>,
}

/// A problem a renderer reports: the core files it in Warnings under the renderer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub rule: String,
    pub subject: String,
    pub message: String,
}

/// What the core does for a render plugin that calls it. Calls are applied after the plugin
/// returns, never re-entrantly.
pub trait RenderCore {
    /// Select a block of the open ACF (`""`: clear the selection).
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
    fn report(&mut self, problem: Problem);
    /// Facts about a file in the Work Space.
    fn file_facts(&self, path: &Path) -> Option<FileFacts>;
    /// The profile and plugin folders for the open file.
    fn view_context(&self) -> ViewContext {
        ViewContext::default()
    }
    /// Call a registered function, as a read: a renderer holds the navigation capability and no
    /// other, so what writes is refused. It blocks the view, so ask for what the level needs.
    fn call(&self, name: &str, _args: &serde_json::Value) -> Result<serde_json::Value, String> {
        Err(format!("this core can't call `{name}`"))
    }
    /// An ACF's blocks, as structs read by offset (ADR 0030), for the rest of this call.
    fn rows(&self, _path: &Path) -> Option<Box<dyn RowReader + '_>> {
        None
    }
}

/// Where a member sits in a block's struct. Good for the layout it was resolved against: an
/// external keeps it with that layout's hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowSlot {
    pub offset: u32,
    pub present_offset: u32,
    pub present_bit: u32,
    pub spill_offset: u32,
}

/// A member as a block's struct has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Member<T> {
    /// The block doesn't set it.
    Absent,
    Set(T),
    /// Not in the struct, and the block has a spill: [`RowReader::spilled`] says whether it's
    /// there. Not absent until that says so.
    Spilled,
}

impl<T> Member<T> {
    /// The value, if the struct holds it.
    pub fn set(self) -> Option<T> {
        match self {
            Member::Set(v) => Some(v),
            _ => None,
        }
    }

    fn map<U>(self, f: impl FnOnce(T) -> U) -> Member<U> {
        match self {
            Member::Absent => Member::Absent,
            Member::Set(v) => Member::Set(f(v)),
            Member::Spilled => Member::Spilled,
        }
    }
}

/// A value out of a block's spill: one its member's slot couldn't hold.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Spilled {
    Null,
    Bool(bool),
    Int(i64),
    /// An `int` above `i64::MAX`: valid, and no `i64` holds it.
    UInt(u64),
    Float(f64),
    /// A string handle: [`RowReader::text`] reads it.
    Str(u32),
    /// An array or object.
    Other,
}

impl Spilled {
    /// As a `float` field reads it: an integer there is that float.
    pub fn float(self) -> Option<f64> {
        match self {
            Spilled::Int(x) => Some(x as f64),
            Spilled::UInt(x) => Some(x as f64),
            Spilled::Float(x) => Some(x),
            _ => None,
        }
    }
}

impl RowSlot {
    fn bytes<const N: usize>(&self, row: &[u8]) -> Member<[u8; N]> {
        let bit = self.present_offset as usize + (self.present_bit / 8) as usize;
        if row
            .get(bit)
            .is_some_and(|b| b & (1 << (self.present_bit % 8)) != 0)
        {
            let at = self.offset as usize;
            let bytes = row.get(at..at + N).and_then(|b| b.try_into().ok());
            return bytes.map_or(Member::Absent, Member::Set);
        }
        let at = self.spill_offset as usize;
        let spill = row.get(at..at + 4).and_then(|b| b.try_into().ok());
        match spill.map(u32::from_ne_bytes) {
            None | Some(0) => Member::Absent,
            Some(_) => Member::Spilled,
        }
    }

    /// A string member's handle: [`RowReader::text`] reads it.
    pub fn handle(&self, row: &[u8]) -> Member<u32> {
        self.bytes(row).map(u32::from_ne_bytes)
    }

    pub fn int(&self, row: &[u8]) -> Member<i64> {
        self.bytes(row).map(i64::from_ne_bytes)
    }

    pub fn float(&self, row: &[u8]) -> Member<f64> {
        self.bytes(row).map(f64::from_ne_bytes)
    }

    pub fn flag(&self, row: &[u8]) -> Member<bool> {
        self.bytes::<1>(row).map(|b| b[0] != 0)
    }
}

/// A document's blocks as an external reads them: no JSON, and no member names until it asks.
pub trait RowReader {
    /// The block's struct and its layout's hash.
    fn row(&self, key: &str) -> Option<(&[u8], [u8; 32])>;
    /// A member of that layout, by its permanent identity.
    fn slot(&self, layout: &[u8; 32], plugin: &str, ty: u32, number: u32) -> Option<RowSlot>;
    /// The text of a string handle.
    fn text(&self, handle: u32) -> Option<&str>;
    /// The name handles of a layout, in slot order, for what displays them: [`RowReader::text`]
    /// reads each. Reading a block never needs one.
    fn names(&self, layout: &[u8; 32]) -> Option<&[u32]>;
    /// A template's labels for a layout, lined up with its names, 0 meaning the real name.
    fn labels(&self, layout: &[u8; 32], template: &str) -> Option<&[u32]>;
    /// A member's value in the block's spill. `None`: it isn't there, so the member is absent.
    fn spilled(&self, key: &str, plugin: &str, ty: u32, number: u32) -> Option<Spilled>;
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
    /// The rail's panels (phase C3): the rows of the IDE's tree and the sections of its details
    /// surface for the open file (`None`: this renderer fills no panel of that kind).
    fn panel(&self, _req: &panel::PanelRequest) -> Option<panel::Panel> {
        None
    }
}

pub use plugins::text::TextView;

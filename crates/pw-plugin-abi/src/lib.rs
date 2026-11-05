//! The C ABI between PatchWork and a native plugin library (ADR 0017, design
//! `docs/design/master-registry.md` §6). Plain `#[repr(C)]` tables and byte strings; every
//! value crossing is JSON, so the two sides share no Rust layout and may be built apart. A
//! document's blocks are the exception (ADR 0030): a plugin reads their structs by offset, through
//! layouts the host computes, and still shares no Rust type.
//!
//! A plugin library exports (see [`symbols`]):
//!
//! | Symbol | Signature | Does |
//! |---|---|---|
//! | `pw_plugin_info` | `() -> PwStr` | its [`PluginInfo`] JSON (static) |
//! | `pw_plugin_load` | `(*const PwHost) -> i32` | registers its functions and render plugins |
//! | `pw_plugin_call` | `(fid, ctx: PwStr, args: PwStr, out: *mut PwBuf) -> i32` | runs a function |
//! | `pw_render_new` / `pw_render_drop` | `(rid) -> *mut c_void` / `(inst)` | a render plugin instance |
//! | `pw_render_push` | `(inst, push: PwStr, core: *const PwCore, out) -> i32` | a push; `out` is `true` if taken |
//! | `pw_render_rail` | `(inst, core: *const PwCore, out) -> i32` | its rail |
//! | `pw_render_panel` | `(inst, req: PwStr, out) -> i32` | a rail panel (`pw_render::panel`, JSON); `out` empty for none |
//! | `pw_render_canvas` | `(inst, tick: f32, out) -> i32` | its canvas update since the last call (`tick` ≥ 0: advance a live animation by that many seconds first); `out` empty for none |
//! | `pw_buf_free` | `(PwBuf)` | frees a buffer it returned |
//!
//! Values cross as JSON, except a canvas update (`pw_render::canvas::Update::encode`): a short
//! binary header, its JSON description, then its positions as `f32` pairs.
//!
//! Return codes: [`OK`], or [`ERR`] with the error text in `out`. Buffers are freed by the
//! side that allocated them: a plugin's by `pw_buf_free`, the host's by [`PwCore::free`].

use std::ffi::c_void;

use serde::{Deserialize, Serialize};

/// The ABI version (the host's `HOST_API`): a library built for another is refused.
/// 2: the canvas protocol (`pw_render_canvas`; pointer, overlay, place and command pushes;
/// the view context; the rail panels, `pw_render_panel`); layout and simulation are the
/// renderer's own (no `pw_render_layout`). 3: a document's blocks read by offset ([`PwCore`]'s
/// `doc_*`, ADR 0030).
pub const ABI_VERSION: u32 = 5;
pub const OK: i32 = 0;
pub const ERR: i32 = 1;
/// The largest message either side accepts.
pub const MAX_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

/// Exported symbol names.
pub mod symbols {
    pub const INFO: &[u8] = b"pw_plugin_info";
    pub const LOAD: &[u8] = b"pw_plugin_load";
    pub const CALL: &[u8] = b"pw_plugin_call";
    pub const RENDER_NEW: &[u8] = b"pw_render_new";
    pub const RENDER_DROP: &[u8] = b"pw_render_drop";
    pub const RENDER_PUSH: &[u8] = b"pw_render_push";
    pub const RENDER_RAIL: &[u8] = b"pw_render_rail";
    pub const RENDER_CANVAS: &[u8] = b"pw_render_canvas";
    pub const RENDER_PANEL: &[u8] = b"pw_render_panel";
    pub const BUF_FREE: &[u8] = b"pw_buf_free";
}

/// Borrowed bytes (UTF-8 JSON), valid for the call.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PwStr {
    pub ptr: *const u8,
    pub len: usize,
}

impl PwStr {
    pub fn from_bytes(b: &[u8]) -> PwStr {
        PwStr {
            ptr: b.as_ptr(),
            len: b.len(),
        }
    }
}

/// Owned bytes returned across the boundary; freed by the side that allocated them.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PwBuf {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
}

impl PwBuf {
    pub const EMPTY: PwBuf = PwBuf {
        ptr: std::ptr::null_mut(),
        len: 0,
        cap: 0,
    };

    /// Hand `v` across (its allocator must free it later with [`PwBuf::into_vec`]).
    pub fn from_vec(v: Vec<u8>) -> PwBuf {
        let mut v = std::mem::ManuallyDrop::new(v);
        PwBuf {
            ptr: v.as_mut_ptr(),
            len: v.len(),
            cap: v.capacity(),
        }
    }

    /// Take back a buffer this side allocated.
    ///
    /// # Safety
    /// `self` must come from [`PwBuf::from_vec`] on this side and not have been freed.
    pub unsafe fn into_vec(self) -> Vec<u8> {
        if self.ptr.is_null() {
            return Vec::new();
        }
        unsafe { Vec::from_raw_parts(self.ptr, self.len, self.cap) }
    }
}

/// What the host hands a plugin's `pw_plugin_load` (NVSE's `NVSEInterface`).
#[repr(C)]
pub struct PwHost {
    pub abi: u32,
    pub ctx: *mut c_void,
    /// Register a function: its [`FunctionDecl`] JSON and the plugin's id for it (`fid`).
    pub register_function: unsafe extern "C" fn(ctx: *mut c_void, decl: PwStr, fid: u64) -> i32,
    /// Register a render plugin: its [`RenderPluginDecl`] JSON and the plugin's id for it.
    pub register_render_plugin:
        unsafe extern "C" fn(ctx: *mut c_void, decl: PwStr, rid: u64) -> i32,
}

/// What the host hands a render plugin during `pw_render_push` / `pw_render_rail`: one
/// request entry point ([`CoreRequest`] JSON in, JSON out) and the free for its answers.
#[repr(C)]
pub struct PwCore {
    pub ctx: *mut c_void,
    pub request: unsafe extern "C" fn(ctx: *mut c_void, req: PwStr, out: *mut PwBuf) -> i32,
    pub free: unsafe extern "C" fn(buf: PwBuf),
    /// Open a document for this call: `out` is its handle. [`OK`], or [`ERR`] if it can't be read.
    pub doc_open: unsafe extern "C" fn(path: PwStr, out: *mut u32) -> i32,
    /// A block's struct, borrowed for this call.
    pub doc_row: unsafe extern "C" fn(doc: u32, key: PwStr, out: *mut PwRow) -> i32,
    /// Where a member sits in the layout `hash` (32 bytes) names, by permanent identity.
    pub doc_slot: unsafe extern "C" fn(
        doc: u32,
        hash: *const u8,
        plugin: PwStr,
        ty: u32,
        number: u32,
        out: *mut PwSlot,
    ) -> i32,
    /// The text of a string handle, borrowed for this call.
    pub doc_text: unsafe extern "C" fn(doc: u32, handle: u32, out: *mut PwStr) -> i32,
    /// A member's value in the block's spill, by its permanent identity. `ERR`: it isn't there,
    /// so the member is absent.
    pub doc_spill: unsafe extern "C" fn(
        doc: u32,
        key: PwStr,
        plugin: PwStr,
        ty: u32,
        number: u32,
        out: *mut PwValue,
    ) -> i32,
    /// The name handles of the layout `hash` (32 bytes) names, in slot order, borrowed for this
    /// call. `doc_text` reads each.
    pub doc_names: unsafe extern "C" fn(doc: u32, hash: *const u8, out: *mut PwU32s) -> i32,
    /// A template's labels for that layout, lined up with its names, 0 meaning the real name.
    /// `ERR`: it labels nothing there.
    pub doc_labels:
        unsafe extern "C" fn(doc: u32, hash: *const u8, template: PwStr, out: *mut PwU32s) -> i32,
}

/// A block's struct and its layout's 32-byte hash, borrowed for the call.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PwRow {
    pub ptr: *const u8,
    pub len: usize,
    pub layout: *const u8,
}

/// Where a member sits in a struct.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PwSlot {
    pub offset: u32,
    pub present_offset: u32,
    pub present_bit: u32,
    /// Where the struct holds its spill index: a clear present bit with a non-zero index means
    /// the value may be in the spill, not that it's absent.
    pub spill_offset: u32,
}

/// Borrowed `u32`s, valid for the call.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PwU32s {
    pub ptr: *const u32,
    pub len: usize,
}

/// [`PwValue`] tags.
pub const VALUE_NULL: u32 = 0;
pub const VALUE_BOOL: u32 = 1;
pub const VALUE_INT: u32 = 2;
pub const VALUE_UINT: u32 = 3;
pub const VALUE_FLOAT: u32 = 4;
/// `bits` is a string handle.
pub const VALUE_STR: u32 = 5;
/// An array or object.
pub const VALUE_OTHER: u32 = 6;

/// A value out of a block's spill.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PwValue {
    pub tag: u32,
    pub bits: u64,
}

/// A plugin about itself (NVSE `PluginInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub id: String,
    pub version: String,
    pub api: u32,
    #[serde(default)]
    pub masters: Vec<PluginMaster>,
    #[serde(default)]
    pub conflicts: Vec<String>,
    #[serde(default)]
    pub load_after: Vec<String>,
    #[serde(default)]
    pub load_before: Vec<String>,
}

/// A plugin another one requires, at this version or newer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginMaster {
    pub id: String,
    pub min_version: String,
}

/// A function declaration as it crosses (the host's `FunctionDecl`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionDecl {
    pub name: String,
    pub version: u32,
    pub description: String,
    pub params: Vec<Param>,
    pub returns: String,
    /// `read` or `write`.
    pub effects: String,
    /// File patterns whose text it highlights (the text viewer API).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub highlights: Vec<String>,
    /// What it returns, as a JSON Schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Param {
    pub name: String,
    /// `text`, `path`, `block`, `int`, `bool`, `list`.
    #[serde(rename = "type")]
    pub ty: String,
    pub required: bool,
    pub description: String,
}

/// A render plugin declaration as it crosses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderPluginDecl {
    pub id: String,
    pub label: String,
    pub files: Vec<String>,
    /// `profiles` or `any`.
    pub accepts: String,
    pub priority: i32,
}

/// What a function runs with, as it crosses: the plugin side rebuilds its Work Space and
/// plugin data from these.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallContext {
    pub cwd: String,
    /// The Work Space folder or definition file.
    pub workspace: String,
    pub plugin_dirs: Vec<String>,
}

/// A push as it crosses (the core's `Push`, owned).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PushMsg {
    Open {
        path: String,
    },
    Changed {
        path: String,
    },
    Selection {
        ids: Vec<String>,
    },
    Resize {
        lane: [f32; 4],
    },
    Input {
        input: serde_json::Value,
    },
    /// Canvas input: world coordinates and the picked id.
    Pointer {
        input: serde_json::Value,
        #[serde(default)]
        picked: Option<String>,
    },
    Overlays {
        overlays: serde_json::Value,
    },
    Place {
        #[serde(default)]
        focus: Option<String>,
        #[serde(default)]
        expanded: Vec<String>,
    },
    Command {
        name: String,
        #[serde(default)]
        id: Option<String>,
    },
}

/// A render plugin's call to the core, as it crosses (`RenderCore`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "camelCase")]
pub enum CoreRequest {
    Select {
        id: String,
        /// Ctrl+click: add to the selection or take out of it.
        #[serde(default)]
        additive: bool,
    },
    Open {
        path: String,
    },
    RequestRedraw,
    SetStatus {
        text: String,
    },
    Report {
        rule: String,
        subject: String,
        message: String,
    },
    FileFacts {
        path: String,
    },
    ViewContext,
    /// Call a registered function as a read (`RenderCore::call`): `args` is a JSON object.
    Call {
        function: String,
        args: serde_json::Value,
    },
}

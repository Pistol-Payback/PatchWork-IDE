//! The C ABI between PatchWork and a native plugin library (ADR 0017, design
//! `docs/design/master-registry.md` §6). Plain `#[repr(C)]` tables and byte strings; every
//! value crossing is JSON, so the two sides share no Rust layout and may be built apart. A
//! document is the exception: a plugin reads the host's own memory through the `repr(C)` header
//! `pw_core::shared` defines, so a library is built against the definitions it loads with
//! (design `shared-document-memory.md`).
//!
//! A plugin library exports (see [`symbols`]):
//!
//! | Symbol | Signature | Does |
//! |---|---|---|
//! | `pw_plugin_info` | `() -> PwStr` | its [`PluginInfo`] JSON (static) |
//! | `pw_plugin_load` | `(*const PwHost) -> i32` | registers its functions and render plugins |
//! | `pw_plugin_call` | `(fid, ctx: PwStr, args: PwStr, core: *const PwCore, out: *mut PwBuf) -> i32` | runs a function |
//! | `pw_render_new` / `pw_render_drop` | `(rid) -> *mut c_void` / `(inst)` | a render plugin instance |
//! | `pw_render_push` | `(inst, push: PwStr, core: *const PwCore, out) -> i32` | a push; `out` is `true` if taken |
//! | `pw_render_rail` | `(inst, core: *const PwCore, out) -> i32` | its rail |
//! | `pw_render_panel` | `(inst, req: PwStr, core: *const PwCore, out) -> i32` | a rail panel (`pw_render::panel`, JSON); `out` empty for none |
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
/// `doc_*`, ADR 0030). 6: one `doc_open` answering a shared header, a core for functions and
/// panels, and [`PwHost::layout`]. 7: the host's plugin session ([`PwCore::session`]). 8: a table
/// says when its type is locked (ADR 0034). 9: a table's `shown` name, a view context with no
/// plugin folders, and [`PwHost::next_generation`].
pub const ABI_VERSION: u32 = 10;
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
    /// The shared memory's fingerprint (`pw_core::shared::LAYOUT`): a library built on other
    /// definitions refuses to load, whatever `abi` says.
    pub layout: u64,
    /// The process's snapshot numbers, so a library's documents share one counter with the host's.
    pub next_generation: extern "C" fn() -> u64,
    pub ctx: *mut c_void,
    /// Register a function: its [`FunctionDecl`] JSON and the plugin's id for it (`fid`).
    pub register_function: unsafe extern "C" fn(ctx: *mut c_void, decl: PwStr, fid: u64) -> i32,
    /// Register a render plugin: its [`RenderPluginDecl`] JSON and the plugin's id for it.
    pub register_render_plugin:
        unsafe extern "C" fn(ctx: *mut c_void, decl: PwStr, rid: u64) -> i32,
}

/// What the host hands a plugin during a call: one request entry point ([`CoreRequest`] JSON in, JSON out) and the free for its answers.
#[repr(C)]
pub struct PwCore {
    pub ctx: *mut c_void,
    pub request: unsafe extern "C" fn(ctx: *mut c_void, req: PwStr, out: *mut PwBuf) -> i32,
    pub free: unsafe extern "C" fn(buf: PwBuf),
    /// This call's own: what `doc_open` is bound to.
    pub scope: *mut c_void,
    /// The document at `path` for the rest of this call: `out` is its `PwDocument` header
    /// (`pw_core::shared`), the snapshot a run's candidate, the open session or the file gives.
    /// Refused from another thread or after the call. [`ERR`] leaves the reason in `error`, for
    /// `free`.
    pub doc_open: unsafe extern "C" fn(
        scope: *mut c_void,
        path: PwStr,
        out: *mut *const c_void,
        error: *mut PwBuf,
    ) -> i32,
    /// Which plugin session this call runs in: what a library keeps its copy by.
    pub session_id: u64,
    /// That session as JSON (`pw_plugins::Session`), for a library that has no copy yet: `free`
    /// frees it. [`ERR`] leaves the reason in `out`.
    pub session: unsafe extern "C" fn(id: u64, out: *mut PwBuf) -> i32,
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

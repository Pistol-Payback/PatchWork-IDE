//! Write a native PatchWork plugin in safe Rust (ADR 0017). Implement [`pw_host::Plugin`] — the
//! same trait PatchWork's built-in plugins implement — then export it from a `cdylib`:
//!
//! ```ignore
//! pub struct MyPlugin;
//! impl pw_host::Plugin for MyPlugin { /* info, load: register functions and render plugins */ }
//! pw_plugin_sdk::export_plugin!(MyPlugin);
//! ```
//!
//! The library then speaks `pw-plugin-abi`: PatchWork loads it (once the user allowed its exact
//! bytes), the plugin registers into a host inside the library, and the SDK forwards each
//! registration across the C ABI and each call back. This module's export glue is, with
//! PatchWork's loader (`pw_host::native`), the only `unsafe` code (AGENTS.md rule 8); panics
//! never cross the boundary.

use std::ffi::c_void;
use std::path::{Path, PathBuf};

pub use pw_plugin_abi as abi;
use pw_plugin_abi::{PwBuf, PwCore, PwHost, PwStr};
use pw_render::{FileFacts, Push, Rail, RenderCore, RenderPlugin};
use serde_json::Value;

/// The plugin, loaded into a host inside the library, and the ids it registered under.
pub struct Local {
    host: pw_host::Host,
    /// `name@version` per function id.
    functions: Vec<String>,
    /// Render plugin id per render id.
    renders: Vec<String>,
    info: Vec<u8>,
}

/// Export `$plugin` (an expression building a `pw_host::Plugin`) as this library's plugin.
#[macro_export]
macro_rules! export_plugin {
    ($plugin:expr) => {
        fn __pw_local() -> &'static $crate::Local {
            static LOCAL: ::std::sync::OnceLock<$crate::Local> = ::std::sync::OnceLock::new();
            LOCAL.get_or_init(|| $crate::Local::new(&$plugin))
        }
        #[no_mangle]
        pub extern "C" fn pw_plugin_info() -> $crate::abi::PwStr {
            $crate::info(__pw_local())
        }
        /// # Safety
        /// Called by PatchWork's loader with a valid host table.
        #[no_mangle]
        pub unsafe extern "C" fn pw_plugin_load(host: *const $crate::abi::PwHost) -> i32 {
            unsafe { $crate::load(__pw_local(), host) }
        }
        /// # Safety
        /// Called by PatchWork's loader with buffers valid for the call.
        #[no_mangle]
        pub unsafe extern "C" fn pw_plugin_call(
            fid: u64,
            ctx: $crate::abi::PwStr,
            args: $crate::abi::PwStr,
            out: *mut $crate::abi::PwBuf,
        ) -> i32 {
            unsafe { $crate::call(__pw_local(), fid, ctx, args, out) }
        }
        #[no_mangle]
        pub extern "C" fn pw_render_new(rid: u64) -> *mut ::std::ffi::c_void {
            $crate::render_new(__pw_local(), rid)
        }
        /// # Safety
        /// `inst` comes from `pw_render_new`, dropped once.
        #[no_mangle]
        pub unsafe extern "C" fn pw_render_drop(inst: *mut ::std::ffi::c_void) {
            unsafe { $crate::render_drop(inst) }
        }
        /// # Safety
        /// `inst` from `pw_render_new`; buffers and `core` valid for the call.
        #[no_mangle]
        pub unsafe extern "C" fn pw_render_push(
            inst: *mut ::std::ffi::c_void,
            push: $crate::abi::PwStr,
            core: *const $crate::abi::PwCore,
            out: *mut $crate::abi::PwBuf,
        ) -> i32 {
            unsafe { $crate::render_push(inst, push, core, out) }
        }
        /// # Safety
        /// As `pw_render_push`.
        #[no_mangle]
        pub unsafe extern "C" fn pw_render_rail(
            inst: *mut ::std::ffi::c_void,
            core: *const $crate::abi::PwCore,
            out: *mut $crate::abi::PwBuf,
        ) -> i32 {
            unsafe { $crate::render_rail(inst, core, out) }
        }
        /// # Safety
        /// `inst` from `pw_render_new`; buffers valid for the call.
        #[no_mangle]
        pub unsafe extern "C" fn pw_render_canvas(
            inst: *mut ::std::ffi::c_void,
            tick: f32,
            out: *mut $crate::abi::PwBuf,
        ) -> i32 {
            unsafe { $crate::render_canvas(inst, tick, out) }
        }
        /// # Safety
        /// `inst` from `pw_render_new`; buffers valid for the call.
        #[no_mangle]
        pub unsafe extern "C" fn pw_render_panel(
            inst: *mut ::std::ffi::c_void,
            req: $crate::abi::PwStr,
            out: *mut $crate::abi::PwBuf,
        ) -> i32 {
            unsafe { $crate::render_panel(inst, req, out) }
        }
        /// # Safety
        /// `buf` was returned by this library, freed once.
        #[no_mangle]
        pub unsafe extern "C" fn pw_buf_free(buf: $crate::abi::PwBuf) {
            unsafe { $crate::buf_free(buf) }
        }
    };
}

impl Local {
    pub fn new(plugin: &dyn pw_host::Plugin) -> Local {
        let mut host = pw_host::Host::default();
        host.load(plugin);
        let i = plugin.info();
        let info = serde_json::to_vec(&abi::PluginInfo {
            id: i.id,
            version: i.version.to_string(),
            api: i.api,
            masters: (i.links.masters.iter())
                .map(|m| abi::PluginMaster {
                    id: m.id.clone(),
                    min_version: m.min_version.to_string(),
                })
                .collect(),
            conflicts: i.links.conflicts,
            load_after: i.links.load_after,
            load_before: i.links.load_before,
        })
        .unwrap_or_default();
        let functions = host
            .functions()
            .into_iter()
            .map(|f| format!("{}@{}", f.decl.name, f.decl.version))
            .collect();
        let renders = host.render_plugins().into_iter().map(|r| r.id).collect();
        Local {
            host,
            functions,
            renders,
            info,
        }
    }
}

fn param_type(t: pw_host::ParamType) -> &'static str {
    match t {
        pw_host::ParamType::Text => "text",
        pw_host::ParamType::Path => "path",
        pw_host::ParamType::Block => "block",
        pw_host::ParamType::Int => "int",
        pw_host::ParamType::Bool => "bool",
        pw_host::ParamType::List => "list",
    }
}

/// # Safety
/// `s` points to `len` readable bytes for the duration of the borrow.
unsafe fn bytes<'a>(s: PwStr) -> &'a [u8] {
    if s.ptr.is_null() || s.len > abi::MAX_MESSAGE_BYTES {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(s.ptr, s.len) }
    }
}

/// # Safety
/// `out` is a valid slot for the call.
unsafe fn answer(out: *mut PwBuf, r: Result<Vec<u8>, String>) -> i32 {
    let (code, body) = match r {
        Ok(b) => (abi::OK, b),
        Err(e) => (abi::ERR, e.into_bytes()),
    };
    unsafe { *out = PwBuf::from_vec(body) };
    code
}

/// Run `f` without letting a panic cross the boundary.
fn guard<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err("the plugin panicked".into()))
}

pub fn info(local: &Local) -> PwStr {
    PwStr::from_bytes(&local.info)
}

/// # Safety
/// `host` is a valid host table for the call.
pub unsafe fn load(local: &Local, host: *const PwHost) -> i32 {
    if host.is_null() {
        return abi::ERR;
    }
    let host = unsafe { &*host };
    if host.abi != abi::ABI_VERSION || !local.host.diagnostics.is_empty() {
        return abi::ERR;
    }
    for (fid, f) in local.host.functions().into_iter().enumerate() {
        let d = abi::FunctionDecl {
            name: f.decl.name,
            version: f.decl.version,
            description: f.decl.description,
            params: f
                .decl
                .params
                .into_iter()
                .map(|p| abi::Param {
                    name: p.name,
                    ty: param_type(p.ty).to_owned(),
                    required: p.required,
                    description: p.description,
                })
                .collect(),
            returns: f.decl.returns,
            effects: match f.decl.effects {
                pw_host::Effects::Read => "read".into(),
                pw_host::Effects::Derive => "derive".into(),
                pw_host::Effects::Intent => "intent".into(),
                pw_host::Effects::Execute => "execute".into(),
                pw_host::Effects::Write => "write".into(),
            },
            highlights: f.decl.highlights,
            output: f.decl.output,
        };
        let Ok(json) = serde_json::to_vec(&d) else {
            return abi::ERR;
        };
        let code =
            unsafe { (host.register_function)(host.ctx, PwStr::from_bytes(&json), fid as u64) };
        if code != abi::OK {
            return code;
        }
    }
    for (rid, r) in local.host.render_plugins().into_iter().enumerate() {
        let d = abi::RenderPluginDecl {
            id: r.id,
            label: r.label,
            files: r.files,
            accepts: match r.accepts {
                pw_host::Accepts::Profiles => "profiles".into(),
                pw_host::Accepts::Any => "any".into(),
            },
            priority: r.priority,
        };
        let Ok(json) = serde_json::to_vec(&d) else {
            return abi::ERR;
        };
        let code = unsafe {
            (host.register_render_plugin)(host.ctx, PwStr::from_bytes(&json), rid as u64)
        };
        if code != abi::OK {
            return code;
        }
    }
    abi::OK
}

/// # Safety
/// Buffers valid for the call.
pub unsafe fn call(local: &Local, fid: u64, ctx: PwStr, args: PwStr, out: *mut PwBuf) -> i32 {
    let (ctx, args) = unsafe { (bytes(ctx), bytes(args)) };
    let r = guard(|| {
        let name = local
            .functions
            .get(fid as usize)
            .ok_or_else(|| format!("no function {fid}"))?;
        let c: abi::CallContext = serde_json::from_slice(ctx).map_err(|e| e.to_string())?;
        let a: pw_host::Args = serde_json::from_slice(args).map_err(|e| e.to_string())?;
        let ws_path = PathBuf::from(&c.workspace);
        let ws = if ws_path.is_file() {
            pw_store::workspace::Workspace::load(&ws_path)?
        } else {
            pw_store::workspace::Workspace::discover(&ws_path)
        };
        let dirs: Vec<PathBuf> = c.plugin_dirs.iter().map(PathBuf::from).collect();
        let plugins = pw_plugins::load(&dirs);
        let cwd = PathBuf::from(&c.cwd);
        let result = local.host.call(
            name,
            &a,
            &pw_host::Context {
                workspace: &ws,
                plugins: &plugins,
                plugin_dirs: &dirs,
                cwd: &cwd,
                invocation: pw_host::Invocation::top(),
            },
        )?;
        serde_json::to_vec(&result).map_err(|e| e.to_string())
    });
    unsafe { answer(out, r) }
}

pub fn render_new(local: &Local, rid: u64) -> *mut c_void {
    let made = local
        .renders
        .get(rid as usize)
        .and_then(|id| local.host.render_plugin(id));
    match made {
        Some(p) => Box::into_raw(Box::new(p)) as *mut c_void,
        None => std::ptr::null_mut(),
    }
}

/// # Safety
/// `inst` comes from [`render_new`], dropped once.
pub unsafe fn render_drop(inst: *mut c_void) {
    if !inst.is_null() {
        drop(unsafe { Box::from_raw(inst as *mut Box<dyn RenderPlugin>) });
    }
}

/// # Safety
/// `inst` comes from [`render_new`] and is not used elsewhere during the call.
unsafe fn plugin<'a>(inst: *mut c_void) -> Result<&'a mut Box<dyn RenderPlugin>, String> {
    if inst.is_null() {
        return Err("no render plugin instance".into());
    }
    Ok(unsafe { &mut *(inst as *mut Box<dyn RenderPlugin>) })
}

/// The core as a library's render plugin reaches it: each call crosses back to PatchWork.
struct RemoteCore<'a> {
    core: &'a PwCore,
}

impl RemoteCore<'_> {
    fn request(&self, req: &abi::CoreRequest) -> Option<Value> {
        self.ask(req).ok()
    }

    /// A request, with the core's refusal when there is one.
    fn ask(&self, req: &abi::CoreRequest) -> Result<Value, String> {
        let json = serde_json::to_vec(req).map_err(|e| e.to_string())?;
        let mut out = PwBuf::EMPTY;
        // SAFETY: the host's core table, valid for the push or rail call this runs inside.
        let code =
            unsafe { (self.core.request)(self.core.ctx, PwStr::from_bytes(&json), &mut out) };
        let bytes = if out.ptr.is_null() || out.len > abi::MAX_MESSAGE_BYTES {
            Vec::new()
        } else {
            // SAFETY: the host returned `len` bytes at `ptr`.
            unsafe { std::slice::from_raw_parts(out.ptr, out.len) }.to_vec()
        };
        if !out.ptr.is_null() {
            // SAFETY: freed once, by the host that allocated it.
            unsafe { (self.core.free)(out) };
        }
        if code == abi::OK {
            serde_json::from_slice(&bytes).map_err(|e| e.to_string())
        } else {
            Err(String::from_utf8_lossy(&bytes).into_owned())
        }
    }
}

/// A document as a library reads it: structs by offset, across the C ABI (ADR 0030).
pub struct RemoteRows<'a> {
    core: &'a PwCore,
    doc: u32,
}

/// Open `path` for the rest of this call.
pub fn remote_rows<'a>(core: &'a PwCore, path: &Path) -> Option<RemoteRows<'a>> {
    let path = path.to_string_lossy();
    let mut doc = 0;
    // SAFETY: the host's core table, valid for the call this runs inside.
    let code = unsafe { (core.doc_open)(PwStr::from_bytes(path.as_bytes()), &mut doc) };
    (code == abi::OK).then_some(RemoteRows { core, doc })
}

impl pw_render::RowReader for RemoteRows<'_> {
    fn row(&self, key: &str) -> Option<(&[u8], [u8; 32])> {
        let mut out = abi::PwRow {
            ptr: std::ptr::null(),
            len: 0,
            layout: std::ptr::null(),
        };
        // SAFETY: the host's core table, valid for the call this runs inside.
        let code =
            unsafe { (self.core.doc_row)(self.doc, PwStr::from_bytes(key.as_bytes()), &mut out) };
        if code != abi::OK {
            return None;
        }
        // SAFETY: the host pins the document for the call: `len` bytes at `ptr`, 32 at `layout`.
        let (row, hash) = unsafe {
            (
                std::slice::from_raw_parts(out.ptr, out.len),
                std::slice::from_raw_parts(out.layout, 32),
            )
        };
        Some((row, hash.try_into().ok()?))
    }

    fn slot(
        &self,
        layout: &[u8; 32],
        plugin: &str,
        ty: u32,
        number: u32,
    ) -> Option<pw_render::RowSlot> {
        let mut out = abi::PwSlot::default();
        let name = PwStr::from_bytes(plugin.as_bytes());
        // SAFETY: the host's core table, valid for the call this runs inside.
        let code =
            unsafe { (self.core.doc_slot)(self.doc, layout.as_ptr(), name, ty, number, &mut out) };
        (code == abi::OK).then_some(pw_render::RowSlot {
            offset: out.offset,
            present_offset: out.present_offset,
            present_bit: out.present_bit,
            spill_offset: out.spill_offset,
        })
    }

    fn spilled(&self, key: &str, plugin: &str, ty: u32, number: u32) -> Option<pw_render::Spilled> {
        use pw_render::Spilled;
        let mut out = abi::PwValue::default();
        let (k, p) = (
            PwStr::from_bytes(key.as_bytes()),
            PwStr::from_bytes(plugin.as_bytes()),
        );
        // SAFETY: the host's core table, valid for the call this runs inside.
        let code = unsafe { (self.core.doc_spill)(self.doc, k, p, ty, number, &mut out) };
        (code == abi::OK).then_some(match out.tag {
            abi::VALUE_NULL => Spilled::Null,
            abi::VALUE_BOOL => Spilled::Bool(out.bits != 0),
            abi::VALUE_INT => Spilled::Int(out.bits as i64),
            abi::VALUE_UINT => Spilled::UInt(out.bits),
            abi::VALUE_FLOAT => Spilled::Float(f64::from_bits(out.bits)),
            abi::VALUE_STR => Spilled::Str(out.bits as u32),
            _ => Spilled::Other,
        })
    }

    fn names(&self, layout: &[u8; 32]) -> Option<&[u32]> {
        let mut out = abi::PwU32s {
            ptr: std::ptr::null(),
            len: 0,
        };
        // SAFETY: the host's core table, valid for the call this runs inside.
        let code = unsafe { (self.core.doc_names)(self.doc, layout.as_ptr(), &mut out) };
        // SAFETY: the host pins the document for the call: `len` handles at `ptr`.
        (code == abi::OK).then(|| unsafe { std::slice::from_raw_parts(out.ptr, out.len) })
    }

    fn labels(&self, layout: &[u8; 32], template: &str) -> Option<&[u32]> {
        let mut out = abi::PwU32s {
            ptr: std::ptr::null(),
            len: 0,
        };
        let name = PwStr::from_bytes(template.as_bytes());
        // SAFETY: the host's core table, valid for the call this runs inside.
        let code = unsafe { (self.core.doc_labels)(self.doc, layout.as_ptr(), name, &mut out) };
        // SAFETY: the host pins the document for the call: `len` handles at `ptr`.
        (code == abi::OK).then(|| unsafe { std::slice::from_raw_parts(out.ptr, out.len) })
    }

    fn text(&self, handle: u32) -> Option<&str> {
        let mut out = PwStr::from_bytes(&[]);
        // SAFETY: the host's core table, valid for the call this runs inside.
        let code = unsafe { (self.core.doc_text)(self.doc, handle, &mut out) };
        if code != abi::OK {
            return None;
        }
        // SAFETY: the host pins the document for the call: `len` bytes at `ptr`.
        std::str::from_utf8(unsafe { std::slice::from_raw_parts(out.ptr, out.len) }).ok()
    }
}

impl RenderCore for RemoteCore<'_> {
    fn rows(&self, path: &Path) -> Option<Box<dyn pw_render::RowReader + '_>> {
        remote_rows(self.core, path).map(|r| Box::new(r) as Box<dyn pw_render::RowReader + '_>)
    }

    fn select(&mut self, id: &str) {
        self.request(&abi::CoreRequest::Select {
            id: id.to_owned(),
            additive: false,
        });
    }
    fn toggle_select(&mut self, id: &str) {
        self.request(&abi::CoreRequest::Select {
            id: id.to_owned(),
            additive: true,
        });
    }
    fn open(&mut self, path: &Path) {
        self.request(&abi::CoreRequest::Open {
            path: path.to_string_lossy().into_owned(),
        });
    }
    fn request_redraw(&mut self) {
        self.request(&abi::CoreRequest::RequestRedraw);
    }
    fn set_status(&mut self, text: &str) {
        self.request(&abi::CoreRequest::SetStatus {
            text: text.to_owned(),
        });
    }
    fn report(&mut self, problem: pw_render::Problem) {
        self.request(&abi::CoreRequest::Report {
            rule: problem.rule,
            subject: problem.subject,
            message: problem.message,
        });
    }
    fn file_facts(&self, path: &Path) -> Option<FileFacts> {
        self.request(&abi::CoreRequest::FileFacts {
            path: path.to_string_lossy().into_owned(),
        })
        .and_then(|v| serde_json::from_value(v).ok())
    }
    fn view_context(&self) -> pw_render::ViewContext {
        self.request(&abi::CoreRequest::ViewContext)
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default()
    }
    fn call(&self, name: &str, args: &Value) -> Result<Value, String> {
        self.ask(&abi::CoreRequest::Call {
            function: name.to_owned(),
            args: args.clone(),
        })
    }
}

/// # Safety
/// As [`plugin`]; buffers and `core` valid for the call.
pub unsafe fn render_push(
    inst: *mut c_void,
    push: PwStr,
    core: *const PwCore,
    out: *mut PwBuf,
) -> i32 {
    let push = unsafe { bytes(push) };
    let r = unsafe { plugin(inst) }.and_then(|p| {
        if core.is_null() {
            return Err("no core".into());
        }
        let mut remote = RemoteCore {
            core: unsafe { &*core },
        };
        guard(|| {
            let msg: abi::PushMsg = serde_json::from_slice(push).map_err(|e| e.to_string())?;
            let (path, ids, input, overlays);
            let push = match &msg {
                abi::PushMsg::Open { path: p } => {
                    path = PathBuf::from(p);
                    Push::Open { path: &path }
                }
                abi::PushMsg::Changed { path: p } => {
                    path = PathBuf::from(p);
                    Push::Changed { path: &path }
                }
                abi::PushMsg::Selection { ids: i } => {
                    ids = i.clone();
                    Push::Selection { ids: &ids }
                }
                abi::PushMsg::Resize { lane } => Push::Resize { lane: *lane },
                abi::PushMsg::Input { input: i } => {
                    input = serde_json::from_value(i.clone()).map_err(|e| e.to_string())?;
                    Push::Input(input)
                }
                abi::PushMsg::Pointer { input: i, picked } => {
                    input = serde_json::from_value(i.clone()).map_err(|e| e.to_string())?;
                    Push::Pointer {
                        input,
                        picked: picked.as_deref(),
                    }
                }
                abi::PushMsg::Overlays { overlays: o } => {
                    overlays = serde_json::from_value::<pw_render::canvas::Overlays>(o.clone())
                        .map_err(|e| e.to_string())?;
                    Push::Overlays(&overlays)
                }
                abi::PushMsg::Place { focus, expanded } => Push::Place {
                    focus: focus.as_deref(),
                    expanded,
                },
                abi::PushMsg::Command { name, id } => Push::Command {
                    name,
                    id: id.as_deref(),
                },
            };
            let taken = p.push(&push, &mut remote);
            serde_json::to_vec(&taken).map_err(|e| e.to_string())
        })
    });
    unsafe { answer(out, r) }
}

/// # Safety
/// As [`render_push`].
pub unsafe fn render_rail(inst: *mut c_void, core: *const PwCore, out: *mut PwBuf) -> i32 {
    let r = unsafe { plugin(inst) }.and_then(|p| {
        if core.is_null() {
            return Err("no core".into());
        }
        let remote = RemoteCore {
            core: unsafe { &*core },
        };
        guard(|| {
            let rail: Rail = p.rail(&remote);
            serde_json::to_vec(&rail).map_err(|e| e.to_string())
        })
    });
    unsafe { answer(out, r) }
}

/// # Safety
/// As [`plugin`]; buffers valid for the call.
pub unsafe fn render_canvas(inst: *mut c_void, tick: f32, out: *mut PwBuf) -> i32 {
    let r = unsafe { plugin(inst) }.and_then(|p| {
        guard(|| {
            let tick = (tick >= 0.0).then_some(tick);
            Ok(p.canvas(tick)?.map(|u| u.encode()).unwrap_or_default())
        })
    });
    unsafe { answer(out, r) }
}

/// # Safety
/// As [`plugin`]; buffers valid for the call.
pub unsafe fn render_panel(inst: *mut c_void, req: PwStr, out: *mut PwBuf) -> i32 {
    let req = unsafe { bytes(req) };
    let r = unsafe { plugin(inst) }.and_then(|p| {
        guard(|| {
            let req: pw_render::panel::PanelRequest =
                serde_json::from_slice(req).map_err(|e| e.to_string())?;
            match p.panel(&req) {
                Some(panel) => serde_json::to_vec(&panel).map_err(|e| e.to_string()),
                None => Ok(Vec::new()),
            }
        })
    });
    unsafe { answer(out, r) }
}

/// # Safety
/// `buf` was returned by this library, freed once.
pub unsafe fn buf_free(buf: PwBuf) {
    drop(unsafe { buf.into_vec() });
}

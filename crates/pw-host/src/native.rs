//! The native plugin loader (ADR 0017) — with `pw-plugin-sdk`'s export glue, the only `unsafe`
//! code in PatchWork (AGENTS.md rule 8). A plugin's library loads only once the user allowed its
//! exact bytes ([`crate::admission`]); it is copied to the hash-named cache, loaded once per
//! process and never unloaded (its function pointers stay valid), and everything it registers
//! goes through the same [`Registrar`] calls as a built-in plugin. Values cross as JSON over the
//! C ABI of `pw-plugin-abi`; panics never cross it.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use libloading::Library;
use pw_plugin_abi as abi;
use pw_plugin_abi::{PwBuf, PwCore, PwHost, PwStr};
use pw_render::canvas::Update;
use pw_render::{Push, Rail, RenderCore, RenderPlugin};
use serde::Serialize;
use serde_json::Value;

use crate::admission::{self, Decision, Store};
use crate::{
    Accepts, Args, Context, Effects, FunctionDecl, Host, Param, ParamType, Plugin, PluginInfo,
    Registrar, RenderPluginDecl, HOST_API,
};

/// A native component's state, as `patchwork plugins` and the Warnings dropdown show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeStatus {
    pub plugin: String,
    pub component: String,
    pub library: PathBuf,
    /// `loaded`, `pending` (waiting for the user), `denied`, `missing` (not built), `failed`.
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// A loaded library's entry points. Leaked: libraries are never unloaded.
struct Lib {
    _lib: Library,
    info: unsafe extern "C" fn() -> PwStr,
    load: unsafe extern "C" fn(*const PwHost) -> i32,
    call: unsafe extern "C" fn(u64, PwStr, PwStr, *mut PwBuf) -> i32,
    render_new: unsafe extern "C" fn(u64) -> *mut c_void,
    render_drop: unsafe extern "C" fn(*mut c_void),
    push: unsafe extern "C" fn(*mut c_void, PwStr, *const PwCore, *mut PwBuf) -> i32,
    rail: unsafe extern "C" fn(*mut c_void, *const PwCore, *mut PwBuf) -> i32,
    canvas: unsafe extern "C" fn(*mut c_void, f32, *mut PwBuf) -> i32,
    panel: unsafe extern "C" fn(*mut c_void, PwStr, *mut PwBuf) -> i32,
    free: unsafe extern "C" fn(PwBuf),
}

/// Libraries loaded in this process, by the hash of their bytes.
fn loaded() -> &'static Mutex<HashMap<String, &'static Lib>> {
    static LIBS: OnceLock<Mutex<HashMap<String, &'static Lib>>> = OnceLock::new();
    LIBS.get_or_init(Default::default)
}

impl Lib {
    /// Open `path` and resolve every entry point.
    fn open(path: &Path) -> Result<&'static Lib, String> {
        // SAFETY: the user allowed these exact bytes; loading runs the library's initialisers.
        let lib = unsafe { Library::new(path) }.map_err(|e| format!("{}: {e}", path.display()))?;
        macro_rules! sym {
            ($name:expr) => {
                // SAFETY: the symbol has the signature the ABI (`pw-plugin-abi`) declares.
                *unsafe { lib.get($name) }.map_err(|e| {
                    format!(
                        "{}: no `{}` ({e})",
                        path.display(),
                        String::from_utf8_lossy($name)
                    )
                })?
            };
        }
        let l = Lib {
            info: sym!(abi::symbols::INFO),
            load: sym!(abi::symbols::LOAD),
            call: sym!(abi::symbols::CALL),
            render_new: sym!(abi::symbols::RENDER_NEW),
            render_drop: sym!(abi::symbols::RENDER_DROP),
            push: sym!(abi::symbols::RENDER_PUSH),
            rail: sym!(abi::symbols::RENDER_RAIL),
            canvas: sym!(abi::symbols::RENDER_CANVAS),
            panel: sym!(abi::symbols::RENDER_PANEL),
            free: sym!(abi::symbols::BUF_FREE),
            _lib: lib,
        };
        Ok(Box::leak(Box::new(l)))
    }

    /// Copy a buffer the library returned, then give it back to the library to free.
    fn take(&self, code: i32, out: PwBuf) -> Result<Vec<u8>, String> {
        let bytes = if out.ptr.is_null() || out.len > abi::MAX_MESSAGE_BYTES {
            Vec::new()
        } else {
            // SAFETY: the library returned `len` initialised bytes at `ptr`.
            unsafe { std::slice::from_raw_parts(out.ptr, out.len) }.to_vec()
        };
        if !out.ptr.is_null() {
            // SAFETY: freed once, by the side that allocated it.
            unsafe { (self.free)(out) };
        }
        if code == abi::OK {
            Ok(bytes)
        } else {
            Err(String::from_utf8_lossy(&bytes).into_owned())
        }
    }

    fn info(&self) -> Result<abi::PluginInfo, String> {
        // SAFETY: returns static bytes owned by the library.
        let s = unsafe { (self.info)() };
        if s.ptr.is_null() || s.len > abi::MAX_MESSAGE_BYTES {
            return Err("no plugin info".into());
        }
        // SAFETY: `len` bytes at `ptr`, static in the library.
        let bytes = unsafe { std::slice::from_raw_parts(s.ptr, s.len) };
        serde_json::from_slice(bytes).map_err(|e| format!("plugin info: {e}"))
    }
}

/// A native plugin as the host loads it: its query is the library's info; its load forwards the
/// library's registrations to the [`Registrar`].
struct NativePlugin {
    lib: &'static Lib,
    info: abi::PluginInfo,
}

struct LoadCtx<'r, 'h> {
    r: &'r mut Registrar<'h>,
    lib: &'static Lib,
    error: Option<String>,
}

fn param_type(t: &str) -> Option<ParamType> {
    Some(match t {
        "text" => ParamType::Text,
        "path" => ParamType::Path,
        "block" => ParamType::Block,
        "int" => ParamType::Int,
        "bool" => ParamType::Bool,
        "list" => ParamType::List,
        _ => return None,
    })
}

unsafe extern "C" fn register_function(ctx: *mut c_void, decl: PwStr, fid: u64) -> i32 {
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ctx` is the `LoadCtx` this load passed, alive for the call.
        let lc = unsafe { &mut *(ctx as *mut LoadCtx) };
        // SAFETY: the library passes `len` bytes at `ptr` for the call.
        let bytes = unsafe { str_bytes(decl) };
        let d: abi::FunctionDecl = match serde_json::from_slice(bytes) {
            Ok(d) => d,
            Err(e) => {
                lc.error = Some(format!("function declaration: {e}"));
                return abi::ERR;
            }
        };
        let mut params = Vec::new();
        for p in &d.params {
            let Some(ty) = param_type(&p.ty) else {
                lc.error = Some(format!("`{}`: unknown parameter type `{}`", d.name, p.ty));
                return abi::ERR;
            };
            params.push(Param {
                name: p.name.clone(),
                ty,
                required: p.required,
                description: p.description.clone(),
                values: vec![],
            });
        }
        let lib = lc.lib;
        let decl = FunctionDecl {
            name: d.name,
            version: d.version,
            description: d.description,
            params,
            returns: d.returns,
            output: d.output.clone(),
            effects: match d.effects.as_str() {
                "write" => Effects::Write,
                "derive" => Effects::Derive,
                "intent" => Effects::Intent,
                "read" => Effects::Read,
                // An effect this host doesn't know is treated as the strongest, never as a read.
                _ => Effects::Execute,
            },
            // Context-menu actions do not cross the plugin ABI yet.
            actions: vec![],
            shares: None,
            handle: None,
            highlights: d.highlights.clone(),
        };
        let handler = move |ctx: &Context, args: &Args| -> Result<Value, String> {
            let call_ctx = abi::CallContext {
                cwd: ctx.cwd.to_string_lossy().into_owned(),
                workspace: ctx
                    .workspace
                    .file
                    .clone()
                    .or_else(|| ctx.workspace.roots.first().map(|r| r.path.clone()))
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                plugin_dirs: ctx
                    .plugin_dirs
                    .iter()
                    .map(|d| d.to_string_lossy().into_owned())
                    .collect(),
            };
            let c = serde_json::to_vec(&call_ctx).map_err(|e| e.to_string())?;
            let a = serde_json::to_vec(args).map_err(|e| e.to_string())?;
            let mut out = PwBuf::EMPTY;
            // SAFETY: the entry point of a loaded library, with valid buffers for the call.
            let code =
                unsafe { (lib.call)(fid, PwStr::from_bytes(&c), PwStr::from_bytes(&a), &mut out) };
            let bytes = lib.take(code, out)?;
            serde_json::from_slice(&bytes).map_err(|e| format!("result: {e}"))
        };
        match lc.r.function(decl, Box::new(handler)) {
            Ok(()) => abi::OK,
            Err(e) => {
                lc.error = Some(e);
                abi::ERR
            }
        }
    }));
    run.unwrap_or(abi::ERR)
}

unsafe extern "C" fn register_render_plugin(ctx: *mut c_void, decl: PwStr, rid: u64) -> i32 {
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: as in `register_function`.
        let lc = unsafe { &mut *(ctx as *mut LoadCtx) };
        // SAFETY: as in `register_function`.
        let bytes = unsafe { str_bytes(decl) };
        let d: abi::RenderPluginDecl = match serde_json::from_slice(bytes) {
            Ok(d) => d,
            Err(e) => {
                lc.error = Some(format!("render plugin declaration: {e}"));
                return abi::ERR;
            }
        };
        let lib = lc.lib;
        // `RenderPlugin::id` is `'static`: one leaked id per registration (bounded by them).
        let id: &'static str = Box::leak(d.id.clone().into_boxed_str());
        let decl = RenderPluginDecl {
            id: d.id,
            label: d.label,
            files: d.files,
            accepts: if d.accepts == "profiles" {
                Accepts::Profiles
            } else {
                Accepts::Any
            },
            priority: d.priority,
            make: Arc::new(move || {
                // SAFETY: a loaded library's entry point; `rid` is one it registered.
                let inst = unsafe { (lib.render_new)(rid) };
                Box::new(NativeRender { lib, inst, id }) as Box<dyn RenderPlugin>
            }),
        };
        match lc.r.render_plugin(decl) {
            Ok(()) => abi::OK,
            Err(e) => {
                lc.error = Some(e);
                abi::ERR
            }
        }
    }));
    run.unwrap_or(abi::ERR)
}

/// # Safety
/// `s` points to `len` readable bytes for the duration of the borrow.
unsafe fn str_bytes<'a>(s: PwStr) -> &'a [u8] {
    if s.ptr.is_null() || s.len > abi::MAX_MESSAGE_BYTES {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(s.ptr, s.len) }
    }
}

impl Plugin for NativePlugin {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            id: self.info.id.clone(),
            version: pw_plugins::info::PluginVersion::parse(&self.info.version).unwrap_or_default(),
            api: self.info.api,
            links: links_of(&self.info),
        }
    }

    fn load(&self, r: &mut Registrar) -> Result<(), String> {
        let mut lc = LoadCtx {
            r,
            lib: self.lib,
            error: None,
        };
        let host = PwHost {
            abi: abi::ABI_VERSION,
            ctx: &mut lc as *mut LoadCtx as *mut c_void,
            register_function,
            register_render_plugin,
        };
        // SAFETY: the library's load entry point, given a host table valid for the call.
        let code = unsafe { (self.lib.load)(&host) };
        match (code, lc.error) {
            (abi::OK, None) => Ok(()),
            (_, Some(e)) => Err(e),
            (c, None) => Err(format!("load returned {c}")),
        }
    }
}

/// A render plugin living in a library: every call crosses as JSON.
struct NativeRender {
    lib: &'static Lib,
    inst: *mut c_void,
    id: &'static str,
}

// SAFETY: an instance is used by one thread at a time (the session lives behind a mutex);
// the library is never unloaded.
unsafe impl Send for NativeRender {}

/// The core as a native render plugin's calls reach it.
enum CoreRef<'a> {
    Mut(&'a mut dyn RenderCore),
    Read(&'a dyn RenderCore),
}

thread_local! {
    /// The documents this call opened: what its rows and strings borrow from.
    static PINNED: std::cell::RefCell<Vec<std::sync::Arc<pw_core::document::Document>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn pinned(doc: u32) -> Option<std::sync::Arc<pw_core::document::Document>> {
    PINNED.with(|p| p.borrow().get(doc as usize).cloned())
}

unsafe extern "C" fn doc_open(path: PwStr, out: *mut u32) -> i32 {
    // SAFETY: the library passes `len` bytes at `ptr` for the call.
    let bytes = unsafe { str_bytes(path) };
    let Ok(path) = std::str::from_utf8(bytes) else {
        return abi::ERR;
    };
    let Ok(doc) = crate::acf::documents().open(Path::new(path)) else {
        return abi::ERR;
    };
    PINNED.with(|p| {
        let mut p = p.borrow_mut();
        p.push(doc);
        // SAFETY: `out` points at the library's `u32`.
        unsafe { *out = p.len() as u32 - 1 };
    });
    abi::OK
}

unsafe extern "C" fn doc_row(doc: u32, key: PwStr, out: *mut abi::PwRow) -> i32 {
    // SAFETY: the library passes `len` bytes at `ptr` for the call.
    let key = std::str::from_utf8(unsafe { str_bytes(key) }).unwrap_or_default();
    let Some(d) = pinned(doc) else {
        return abi::ERR;
    };
    let Some(b) = d.find(key) else {
        return abi::ERR;
    };
    let row = d.row(b);
    // The pin keeps the document, and so these bytes, until the call ends.
    // SAFETY: `out` points at the library's `PwRow`.
    unsafe {
        *out = abi::PwRow {
            ptr: row.as_ptr(),
            len: row.len(),
            layout: d.layout(b).hash.as_ptr(),
        }
    };
    abi::OK
}

unsafe extern "C" fn doc_slot(
    doc: u32,
    hash: *const u8,
    plugin: PwStr,
    ty: u32,
    number: u32,
    out: *mut abi::PwSlot,
) -> i32 {
    // SAFETY: the library passes `len` bytes at `ptr` for the call.
    let plugin = std::str::from_utf8(unsafe { str_bytes(plugin) }).unwrap_or_default();
    // SAFETY: `hash` points at the 32 bytes of a `PwRow`'s layout.
    let hash: &[u8; 32] = unsafe { &*(hash as *const [u8; 32]) };
    let Some(d) = pinned(doc) else {
        return abi::ERR;
    };
    let Some(slot) = d.slot_by_ref(hash, plugin, ty, number) else {
        return abi::ERR;
    };
    let present_offset = d.present_offset(hash).unwrap_or(0);
    // SAFETY: `out` points at the library's `PwSlot`.
    unsafe {
        *out = abi::PwSlot {
            offset: slot.offset,
            present_offset,
            present_bit: slot.present,
            spill_offset: pw_core::document::SPILL_AT,
        }
    };
    abi::OK
}

unsafe extern "C" fn doc_spill(
    doc: u32,
    key: PwStr,
    plugin: PwStr,
    ty: u32,
    number: u32,
    out: *mut abi::PwValue,
) -> i32 {
    use pw_core::document::Tagged;
    // SAFETY: the library passes `len` bytes at `ptr` for the call.
    let (key, plugin) = unsafe { (str_bytes(key), str_bytes(plugin)) };
    let key = std::str::from_utf8(key).unwrap_or_default();
    let plugin = std::str::from_utf8(plugin).unwrap_or_default();
    let Some(d) = pinned(doc) else {
        return abi::ERR;
    };
    let Some(b) = d.find(key) else {
        return abi::ERR;
    };
    let hash = d.layout(b).hash;
    let value = d
        .slot_by_ref(&hash, plugin, ty, number)
        .and_then(|s| d.spilled(b, s));
    let Some(value) = value else {
        return abi::ERR;
    };
    let (tag, bits) = match value {
        Tagged::Null => (abi::VALUE_NULL, 0),
        Tagged::Bool(x) => (abi::VALUE_BOOL, x as u64),
        Tagged::Int(x) => (abi::VALUE_INT, x as u64),
        Tagged::UInt(x) => (abi::VALUE_UINT, x),
        Tagged::Float(x) => (abi::VALUE_FLOAT, x),
        Tagged::Str(x) => (abi::VALUE_STR, x.raw() as u64),
        Tagged::Array(_) | Tagged::Object(_) => (abi::VALUE_OTHER, 0),
    };
    // SAFETY: `out` points at the library's `PwValue`.
    unsafe { *out = abi::PwValue { tag, bits } };
    abi::OK
}

unsafe extern "C" fn doc_names(doc: u32, hash: *const u8, out: *mut abi::PwU32s) -> i32 {
    // SAFETY: `hash` points at the 32 bytes of a `PwRow`'s layout.
    let hash: &[u8; 32] = unsafe { &*(hash as *const [u8; 32]) };
    let Some(names) = pinned(doc).and_then(|d| {
        let n = d.names(hash)?;
        // The pin keeps the document, and so these handles, until the call ends.
        Some((n.as_ptr().cast::<u32>(), n.len()))
    }) else {
        return abi::ERR;
    };
    // SAFETY: `out` points at the library's `PwU32s`; a `FixedStringPtr` is a transparent `u32`.
    unsafe {
        *out = abi::PwU32s {
            ptr: names.0,
            len: names.1,
        }
    };
    abi::OK
}

unsafe extern "C" fn doc_labels(
    doc: u32,
    hash: *const u8,
    template: PwStr,
    out: *mut abi::PwU32s,
) -> i32 {
    // SAFETY: the library passes `len` bytes at `ptr` for the call.
    let template = std::str::from_utf8(unsafe { str_bytes(template) }).unwrap_or_default();
    // SAFETY: `hash` points at the 32 bytes of a `PwRow`'s layout.
    let hash: &[u8; 32] = unsafe { &*(hash as *const [u8; 32]) };
    let Some(list) = pinned(doc).and_then(|d| {
        let l = d.labels(hash, template)?;
        // The pin keeps the document, and so this list, until the call ends.
        Some((l.as_ptr(), l.len()))
    }) else {
        return abi::ERR;
    };
    // SAFETY: `out` points at the library's `PwU32s`.
    unsafe {
        *out = abi::PwU32s {
            ptr: list.0,
            len: list.1,
        }
    };
    abi::OK
}

unsafe extern "C" fn doc_text(doc: u32, handle: u32, out: *mut PwStr) -> i32 {
    let Some(d) = pinned(doc) else {
        return abi::ERR;
    };
    let Some(text) = pw_core::strings::FixedStringPtr::from_raw(handle)
        .filter(|_| handle as usize <= d.strings.len())
        .map(|p| d.strings.get(p))
    else {
        return abi::ERR;
    };
    // SAFETY: `out` points at the library's `PwStr`; the pin keeps the text until the call ends.
    unsafe { *out = PwStr::from_bytes(text.as_bytes()) };
    abi::OK
}

/// The core table with `ctx`, and the documents the call pinned released when it ends.
pub fn with_table<T>(ctx: *mut c_void, f: impl FnOnce(&PwCore) -> T) -> T {
    let table = PwCore {
        ctx,
        request: core_request,
        free: host_free,
        doc_open,
        doc_row,
        doc_slot,
        doc_text,
        doc_spill,
        doc_names,
        doc_labels,
    };
    let before = PINNED.with(|p| p.borrow().len());
    let out = f(&table);
    PINNED.with(|p| p.borrow_mut().truncate(before));
    out
}

unsafe extern "C" fn core_request(ctx: *mut c_void, req: PwStr, out: *mut PwBuf) -> i32 {
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ctx` is the `CoreRef` the push or rail call passed, alive for the call.
        let core = unsafe { &mut *(ctx as *mut CoreRef) };
        // SAFETY: the library passes `len` bytes at `ptr` for the call.
        let bytes = unsafe { str_bytes(req) };
        let answer: Value = match serde_json::from_slice::<abi::CoreRequest>(bytes) {
            Err(e) => return Err(format!("core request: {e}")),
            Ok(abi::CoreRequest::FileFacts { path }) => {
                let facts = match core {
                    CoreRef::Mut(c) => c.file_facts(Path::new(&path)),
                    CoreRef::Read(c) => c.file_facts(Path::new(&path)),
                };
                serde_json::to_value(facts).map_err(|e| e.to_string())?
            }
            Ok(abi::CoreRequest::ViewContext) => {
                let vc = match core {
                    CoreRef::Mut(c) => c.view_context(),
                    CoreRef::Read(c) => c.view_context(),
                };
                serde_json::to_value(vc).map_err(|e| e.to_string())?
            }
            Ok(abi::CoreRequest::Call { function, args }) => match core {
                CoreRef::Mut(c) => c.call(&function, &args)?,
                CoreRef::Read(c) => c.call(&function, &args)?,
            },
            Ok(r) => {
                let CoreRef::Mut(c) = core else {
                    return Err("only file facts may be asked while the rail is drawn".into());
                };
                match r {
                    abi::CoreRequest::Select {
                        id,
                        additive: false,
                    } => c.select(&id),
                    abi::CoreRequest::Select { id, additive: true } => c.toggle_select(&id),
                    abi::CoreRequest::Open { path } => c.open(Path::new(&path)),
                    abi::CoreRequest::RequestRedraw => c.request_redraw(),
                    abi::CoreRequest::SetStatus { text } => c.set_status(&text),
                    abi::CoreRequest::Report {
                        rule,
                        subject,
                        message,
                    } => c.report(pw_render::Problem {
                        rule,
                        subject,
                        message,
                    }),
                    abi::CoreRequest::FileFacts { .. }
                    | abi::CoreRequest::ViewContext
                    | abi::CoreRequest::Call { .. } => unreachable!(),
                }
                Value::Null
            }
        };
        Ok(answer)
    }));
    let (code, body) = match run {
        Ok(Ok(v)) => (abi::OK, serde_json::to_vec(&v).unwrap_or_default()),
        Ok(Err(e)) => (abi::ERR, e.into_bytes()),
        Err(_) => (abi::ERR, b"panic in the core".to_vec()),
    };
    // SAFETY: `out` is the library's slot for the answer, valid for the call.
    unsafe { *out = PwBuf::from_vec(body) };
    code
}

unsafe extern "C" fn host_free(buf: PwBuf) {
    // SAFETY: `buf` came from `PwBuf::from_vec` here, freed once.
    drop(unsafe { buf.into_vec() });
}

impl NativeRender {
    fn with_core<T>(&self, core: CoreRef, f: impl FnOnce(&PwCore) -> T) -> T {
        let mut core = core;
        with_table(&mut core as *mut CoreRef as *mut c_void, f)
    }
}

impl RenderPlugin for NativeRender {
    fn id(&self) -> &'static str {
        self.id
    }

    fn push(&mut self, push: &Push, core: &mut dyn RenderCore) -> bool {
        let msg = match push {
            Push::Open { path } => abi::PushMsg::Open {
                path: path.to_string_lossy().into_owned(),
            },
            Push::Changed { path } => abi::PushMsg::Changed {
                path: path.to_string_lossy().into_owned(),
            },
            Push::Selection { ids } => abi::PushMsg::Selection { ids: ids.to_vec() },
            Push::Resize { lane } => abi::PushMsg::Resize { lane: *lane },
            Push::Input(i) => abi::PushMsg::Input {
                input: serde_json::to_value(i).unwrap_or(Value::Null),
            },
            Push::Pointer { input, picked } => abi::PushMsg::Pointer {
                input: serde_json::to_value(input).unwrap_or(Value::Null),
                picked: picked.map(str::to_owned),
            },
            Push::Overlays(o) => abi::PushMsg::Overlays {
                overlays: serde_json::to_value(o).unwrap_or(Value::Null),
            },
            Push::Place { focus, expanded } => abi::PushMsg::Place {
                focus: focus.map(str::to_owned),
                expanded: expanded.to_vec(),
            },
            Push::Command { name, id } => abi::PushMsg::Command {
                name: (*name).to_owned(),
                id: id.map(str::to_owned),
            },
        };
        let Ok(m) = serde_json::to_vec(&msg) else {
            return false;
        };
        let (lib, inst) = (self.lib, self.inst);
        let code_out = self.with_core(CoreRef::Mut(core), |table| {
            let mut out = PwBuf::EMPTY;
            // SAFETY: a loaded library's entry point, with valid buffers; `table` is valid for the call.
            let code = unsafe { (lib.push)(inst, PwStr::from_bytes(&m), table, &mut out) };
            (code, out)
        });
        lib.take(code_out.0, code_out.1)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(false)
    }

    fn canvas(&mut self, tick: Option<f32>) -> Result<Option<Update>, String> {
        self.canvas_bytes(tick)
    }

    fn panel(&self, req: &pw_render::panel::PanelRequest) -> Option<pw_render::panel::Panel> {
        let r = serde_json::to_vec(req).ok()?;
        let mut out = PwBuf::EMPTY;
        // SAFETY: a loaded library's entry point, with valid buffers for the call.
        let code = unsafe { (self.lib.panel)(self.inst, PwStr::from_bytes(&r), &mut out) };
        let bytes = self.lib.take(code, out).ok()?;
        if bytes.is_empty() {
            return None;
        }
        serde_json::from_slice(&bytes).ok()
    }

    fn rail(&self, core: &dyn RenderCore) -> Rail {
        let (lib, inst) = (self.lib, self.inst);
        let (code, out) = self.with_core(CoreRef::Read(core), |table| {
            let mut out = PwBuf::EMPTY;
            // SAFETY: a loaded library's entry point, with valid buffers; `table` is valid for the call.
            let code = unsafe { (lib.rail)(inst, table, &mut out) };
            (code, out)
        });
        lib.take(code, out)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Rail::Empty)
    }
}

impl NativeRender {
    /// The library's canvas update, decoded (bounded by `Update::decode`); a malformed one is an
    /// error, reported rather than drawn.
    fn canvas_bytes(&mut self, tick: Option<f32>) -> Result<Option<Update>, String> {
        let mut out = PwBuf::EMPTY;
        // SAFETY: a loaded library's entry point, with valid buffers for the call.
        let code = unsafe { (self.lib.canvas)(self.inst, tick.unwrap_or(-1.0), &mut out) };
        let bytes = self.lib.take(code, out)?;
        if bytes.is_empty() {
            return Ok(None);
        }
        Update::decode(&bytes).map(Some)
    }
}

impl Drop for NativeRender {
    fn drop(&mut self) {
        // SAFETY: the instance this library made, dropped once.
        unsafe { (self.lib.render_drop)(self.inst) };
    }
}

/// A file's copy in the hash-named cache, created if need be, checked to still be the bytes the
/// user allowed. Nothing runs or loads from the built file, so it's never held open.
fn cached(built: &Path, sha: &str, suffix: &str) -> Result<PathBuf, String> {
    let cache = admission::cache_dir();
    let copy = cache.join(format!("{sha}{suffix}"));
    std::fs::create_dir_all(&cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    if !copy.is_file() {
        std::fs::copy(built, &copy).map_err(|e| format!("{}: {e}", copy.display()))?;
    }
    match admission::fingerprint(&copy)? {
        (s, _) if s == sha => Ok(copy),
        _ => Err("the cached copy differs from the allowed bytes".into()),
    }
}

/// Admit one language pack of `plugin`: an allowed program is installed as this process's pack
/// (`pw_index::pack`), from its cached copy. Consent is by exact bytes, as for a library.
pub(crate) fn admit_pack(
    plugin: &str,
    component: &pw_plugins::LanguagePackComponent,
    store: &Store,
) -> NativeStatus {
    let mut status = NativeStatus {
        plugin: plugin.to_owned(),
        component: component.id.clone(),
        library: component.program.clone(),
        state: "failed",
        sha256: None,
        message: None,
    };
    if !component.program.is_file() {
        status.state = "missing";
        status.message = Some("the program is not built".into());
        return status;
    }
    let sha = match admission::fingerprint(&component.program) {
        Ok((sha, _)) => sha,
        Err(e) => {
            status.message = Some(e);
            return status;
        }
    };
    status.sha256 = Some(sha.clone());
    match store.decision(plugin, &sha) {
        None => status.state = "pending",
        Some(Decision::Deny) => status.state = "denied",
        Some(Decision::Allow) => {
            match cached(&component.program, &sha, std::env::consts::EXE_SUFFIX) {
                Ok(copy) => {
                    pw_index::pack::install(pw_index::pack::Pack::process(copy));
                    status.state = "loaded";
                }
                Err(e) => status.message = Some(e),
            }
        }
    }
    status
}

/// A library's info as the pass reads it. A master whose version doesn't parse demands the newest,
/// so it can't pass by accident.
fn links_of(i: &abi::PluginInfo) -> pw_plugins::info::PluginLinks {
    use pw_plugins::info::{PluginLinks, PluginMaster, PluginVersion};
    PluginLinks {
        masters: (i.masters.iter())
            .map(|m| PluginMaster {
                id: m.id.clone(),
                min_version: PluginVersion::parse(&m.min_version).unwrap_or(PluginVersion::new(
                    u16::MAX,
                    u8::MAX,
                    u8::MAX,
                )),
            })
            .collect(),
        conflicts: i.conflicts.clone(),
        load_after: i.load_after.clone(),
        load_before: i.load_before.clone(),
    }
}

/// What a plugin's query says, before anything loads: only an allowed library can answer.
pub(crate) fn query(p: &pw_plugins::LoadedPlugin, store: &Store) -> pw_plugins::Query {
    use pw_plugins::Query;
    let Some(c) = p.natives.first() else {
        return Query::Manifest;
    };
    let Ok((sha, _)) = admission::fingerprint(&c.library) else {
        return Query::Manifest;
    };
    match store.decision(&p.manifest.id, &sha) {
        None => Query::Waiting,
        Some(Decision::Deny) => Query::Manifest,
        Some(Decision::Allow) => match open(c, &sha).and_then(|l| l.info()) {
            Ok(i) => Query::Queried {
                links: links_of(&i),
                id: i.id,
                version: i.version,
            },
            Err(_) => Query::Manifest,
        },
    }
}

/// An allowed library, opened once per process.
fn open(c: &pw_plugins::NativeComponent, sha: &str) -> Result<&'static Lib, String> {
    let mut libs = loaded().lock().unwrap();
    if let Some(l) = libs.get(sha) {
        return Ok(l);
    }
    let copy = cached(&c.library, sha, std::env::consts::DLL_SUFFIX)?;
    let l = Lib::open(&copy)?;
    libs.insert(sha.to_owned(), l);
    Ok(l)
}

/// Admit and load one native component of `plugin` into `host`.
pub(crate) fn admit_and_load(
    host: &mut Host,
    plugin: &str,
    component: &pw_plugins::NativeComponent,
    store: &Store,
) -> NativeStatus {
    let mut status = NativeStatus {
        plugin: plugin.to_owned(),
        component: component.id.clone(),
        library: component.library.clone(),
        state: "failed",
        sha256: None,
        message: None,
    };
    if !component.library.is_file() {
        status.state = "missing";
        status.message = Some("the library is not built".into());
        return status;
    }
    let sha = match admission::fingerprint(&component.library) {
        Ok((sha, _)) => sha,
        Err(e) => {
            status.message = Some(e);
            return status;
        }
    };
    status.sha256 = Some(sha.clone());
    match store.decision(plugin, &sha) {
        None => {
            status.state = "pending";
            return status;
        }
        Some(Decision::Deny) => {
            status.state = "denied";
            return status;
        }
        Some(Decision::Allow) => {}
    }
    let lib = match open(component, &sha) {
        Ok(l) => l,
        Err(e) => {
            status.message = Some(e);
            return status;
        }
    };
    let info = match lib.info() {
        Ok(i) => i,
        Err(e) => {
            status.message = Some(e);
            return status;
        }
    };
    if info.id != plugin {
        status.message = Some(format!(
            "the library says it is `{}`, but its plugin is `{plugin}`",
            info.id
        ));
        return status;
    }
    if info.api != HOST_API || abi::ABI_VERSION != HOST_API {
        status.message = Some(format!(
            "built for host API {}, this is {HOST_API}",
            info.api
        ));
        return status;
    }
    let before = host.diagnostics.len();
    host.load(&NativePlugin { lib, info });
    match host.diagnostics[before..].first() {
        Some(d) => status.message = Some(format!("{}: {}", d.rule, d.message)),
        None => status.state = "loaded",
    }
    status
}

#[cfg(test)]
mod pack_tests {
    use super::*;

    /// A pack program runs only once its exact bytes are allowed: never built, undecided and
    /// denied all leave nothing installed.
    #[test]
    fn a_language_pack_is_admitted_by_its_exact_bytes() {
        let dir = std::env::temp_dir().join(format!("pw-admit-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let component = pw_plugins::LanguagePackComponent {
            id: "pack".into(),
            title: "Pack".into(),
            program: dir.join("pack.exe"),
            languages: vec!["x".into()],
        };
        let mut store = Store::default();
        assert_eq!(admit_pack("p", &component, &store).state, "missing");
        std::fs::write(&component.program, b"a program").unwrap();
        assert_eq!(admit_pack("p", &component, &store).state, "pending");
        store
            .decide("p", &component.program, Decision::Deny)
            .unwrap();
        assert_eq!(admit_pack("p", &component, &store).state, "denied");
        // Other bytes are undecided again.
        std::fs::write(&component.program, b"another program").unwrap();
        assert_eq!(admit_pack("p", &component, &store).state, "pending");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

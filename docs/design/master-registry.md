# Design (accepted direction): the master registry

- **Status:** accepted direction ([ADR 0017](../decisions/0017-master-registry.md)); **phases 1
  and 2 built** (`crates/pw-host`, `patchwork functions` / `patchwork call`; views by file type,
  the render plugin core, the rail owned by the active view); later phases below.
- **Date:** 2026-11-01
- **Models:** NVSE (`J:\MSVC repos\NVSE`, `nvse/nvse/PluginAPI.h`: `NVSEPlugin_Query` /
  `NVSEPlugin_Load`, `NVSEInterface`, `RegisterTypedCommandVersion`, `QueryInterface`;
  `EventManager.h`), Plugins Plus (`J:\MSVC repos\VP-Private`, `registerScriptFunctions`;
  `EventHandlerInterface.hpp`, `EventHandlers.h`); Nif Kit plugin admission
  (`J:\NifKit\NifKit\docs\contracts\plugin-admission.md`).
- **Absorbs:** [render plugins for any file](render-plugins-for-files.md) (views by file type).

## 1. What registers

| Component | Kind | Owns | Comes from |
|---|---|---|---|
| **Block type pack** | data | types and links (`Registry`) | `blocks` component (today) |
| **Render profile** | data | which render plugin draws what, its rules (nodes, edges, icons) | `renderer` component (today) |
| **Script** | data | PatchScript actions and functions written in PatchScript | `scripts` component |
| **Render plugin** | code | the render window (centre lane) and the right rail while its view is active; registered for **file types** (§3) | native component |
| **Native function** | code | a function scripts and the CLI can call | native component |
| **Event** | declaration | a named, typed event others can listen to (§4b) | native component or the core |
| **Event handler** | code or script | a listener on an event, with a priority and filters (§4b) | native component or `scripts` |
| *later:* suite, language pack | code | | native / adapter |

A plugin folder may hold any mix (Nif Kit: "a plugin is not synonymous with a DLL"). A plugin
with only data and scripts runs no native code and needs no consent.

## 2. The host interface

The host hands each native plugin one interface table, as NVSE hands `NVSEInterface`:

```text
Host {
  api_version, patchwork_version,
  plugin_handle()                          -> PluginHandle   // identity, valid during load
  register_function(FunctionDecl, Handler) -> Result          // name, params, returns, version
  register_render_plugin(RenderPluginDecl, RenderPluginVTable) -> Result  // with its file types
  register_event(EventDecl)                -> Result          // name, typed params, flags
  set_event_handler(event, Handler, priority, filters) -> Result
  dispatch_event(event, args)              -> DispatchResult
  query(InterfaceId)                       -> Option<&Interface>  // registry (read), workspace
                                                                  // (bounded reads), log, render core
}
```

Lifecycle, as NVSE: **query** (the plugin states its identity, version and the `api_version` it
was built for; refused if incompatible) → **admission** (§5) → **load** (it registers
everything it brings). Registration happens only during load; afterwards the registry is
read-only until plugins are reloaded.

## 3. Render plugins: registered by file type, talking to the render plugin core

### Registration by file type

A render plugin registers for **file types**, not only ACFs:

```text
RenderPluginDecl { id: "knowledge-graph@1", label: "Knowledge graph",
                   files: ["*.acf"],               // globs / extensions it can open
                   accepts: Profiles,              // ACFs: only through a render profile that admits them
                   priority: 10 }
RenderPluginDecl { id: "json-tree@1", files: ["*.json"], accepts: Any, priority: 0 }
```

Opening a file asks the registry for the render plugins registered for its type, the winner
first: a plugin later in the **load order** before an earlier one, then by priority (for ACFs,
through the profiles that admit it). A **default view** set for the file's type wins over the
order. Right-click a file for **Open with** (every view that can open it) and **Always open
`*.ext` with** (the default); built, see [plugins](../contracts/plugins.md#load-order). **The text viewer is registered for every file at the lowest priority**, so a
file nothing else renders opens as text (ADR 0016's rule, for every file).

### The render plugin core

Render plugins never talk to the page, the window or each other directly. The host's **render
plugin core** sits between PatchWork and the active render plugin, and the conversation goes
both ways:

| Render plugin → core (calls) | Core → render plugin (pushes) |
|---|---|
| draw: primitives and labels for the lane (the core owns the GPU device, ADR 0015 overlay) | `open(file, data)`: its file and parsed data |
| rail: the right rail's fragments (tree, details, or its own) | `changed(data)`: the file changed on disk or in an editor (hot reload) |
| request a redraw / an animation frame | `input(event)`: pointer, wheel, keys over the lane (`render_input`) |
| select, open, reveal a block or file; set the status line | `resize(lane)`, `theme(tokens)` |
| read the registry and the Work Space (bounded) | `selection(ids)`: the selection changed elsewhere (tree, Connections, Back) |
| report diagnostics (they appear in Warnings and the Errors tab) | events it subscribed to (§4b): run finished, code changed, … |
| call registered functions; dispatch its own events | `close()` |

It owns its slot: while its view is active, what the lane and the rail show is what it says. It
is never scripted — scripts may call functions it registers, and listen to events it
dispatches, but cannot replace its drawing or rail.

## 4. Functions: registered once, exposed twice

```text
FunctionDecl { name: "patchwork-architecture:systems_of", version: 1,
               params: [{ name: "block", type: "BlockRef" }], returns: "List<BlockRef>",
               description: "…", effects: "read" | "write" }
```

- **Names** are `<plugin>:<function>` (NVSE's opcode base is the plugin's identity; here the
  plugin id is). Built-in functions use `core:`.
- **Versions**: several versions of one function may be registered; a script compiles against
  the version it names, the newest by default (NVSE `RegisterTypedCommandVersion`).
- **Exposure**: the script runtime resolves calls through the registry; the CLI exposes the
  same table — `patchwork functions` lists it with signatures, `patchwork call <name> --arg
  k=v …` runs one and prints the JSON envelope. Agents choose: write a script, or call the CLI.
- **Bounds and effects**: every function declares whether it writes; writes go through the
  workspace store's rules (`workspace.write-is-transactional`), and every call is bounded.

## 4b. Events (Plugins Plus and NVSE's event handlers)

PatchWork's UI and core are event sources; plugins and scripts listen, and plugins add events of
their own. The model is Plugins Plus's event handler and NVSE's `EventManagerInterface`:

- **Declared, typed events.** `register_event("core:selection.changed", params: [List<BlockRef>],
  flags)` — an event is registered before it is dispatched or listened to (NVSE `RegisterEvent`).
  Names are namespaced like functions; the core's own events use `core:`.
- **Handlers: native or script, with priority and filters.** A handler is a plugin's native
  function or a PatchScript function, set with a **priority** (higher runs first; NVSE's range
  −9999…9999, default 1) and optional **per-parameter filters** (Plugins Plus `Event { priority,
  script, filters }` matched by `CompareFilters`; NVSE's `1::filter` syntax): e.g. listen to
  `core:selection.changed` only for blocks of type `architecture.system`.
- **Dispatch.** `dispatch_event(name, args)` calls matching handlers in priority order. A
  handler may return a result; a dispatch may stop early when a handler asks it to (NVSE
  `DispatchEventAlt`, `kRetn_EarlyBreak`). Dispatch always runs on the UI thread: an event
  raised elsewhere (a run, the file watcher) is queued and delivered there, like NVSE's
  `DispatchEventThreadSafe`, with a post-dispatch callback.
- **Flags.** `allow_script_dispatch` (scripts may raise it), `flush_on_reload` (handlers are
  dropped when plugins reload), as NVSE's event flags.
- **Bounded and visible.** Each handler runs within a time budget; a failing handler is
  reported (Warnings, its plugin) and does not stop the others unless it asked to break. The
  CLI lists events and handlers (`patchwork events`), as NVSE can dump them.

First core events: `file.opened`, `file.changed`, `tab.activated`, `selection.changed`,
`level.changed`, `run.started`, `run.finished`, `code.changed` (live activity), `acf.reloaded`,
`plugins.reloaded`.

## 5. Admission: a whitelist, and the user's consent

- A native component is identified by plugin id, version and the **exact bytes** of its files
  (hash and length declared in `plugin.json`, verified at load).
- **Whitelisted** (identity and hash on PatchWork's whitelist — first-party plugins and those
  the user has confirmed) → it loads.
- **Not whitelisted** → it does not load until the user confirms (desktop: a dialog naming the
  plugin, its files and what it registers; CLI: refused with the exact command the user can run
  to confirm). The confirmation is stored by PatchWork in the user's data, never in the
  plugin folder; changed bytes need confirming again. An agent never confirms.
- Data and scripts-only plugins need no consent; they are validated as today.

## 6. The ABI (to settle before code)

Plugins are built separately from PatchWork, so the interface must not depend on Rust's
unstable layout:

| Option | For | Against |
|---|---|---|
| **C ABI table** (`extern "C"`, `#[repr(C)]`, as NVSE) | proven, any language can write a plugin | every type crossing it is hand-flattened; render plugins pass GPU work through it |
| **Stable-ABI layer** (`abi_stable` / `stabby`) | Rust types across the boundary, versioned | ties plugins to Rust and that crate |
| **WASM components** (`wasmtime`) | sandboxed, no `unsafe` | GPU drawing must go back through host calls; slower |

Recommendation (built, ABI 2 — the canvas protocol, design `ide-canvas-and-acf-plugin.md` §2):
a C-ABI host table for functions and registration, with render plugins drawing through a
host-provided draw interface — a display list of world-anchored primitives and labels they
retain in the host and update by delta and binary position frames — rather than owning raw wgpu
objects — so a render plugin owns *what* it draws and its
rail, while the host owns the device. `unsafe` lives only in the loader module (the single
exception to the safe-Rust rule).

## 7. Phases

1. ✅ **Registry in process.** The master registry (`pw_host::Host`, `Plugin`, `Registrar`,
   `HOST_API = 1`); the built-in `core` and `patchwork-architecture` plugins register
   block-graph, knowledge-graph and eight read-only functions through it; render profiles are
   checked against registered render plugins; `patchwork functions` and `patchwork call`.
2. ✅ **Render plugins by file type, with the render plugin core.** `Host::views_for(path)`
   returns the views registered for a file's type, best first; the text viewer (`text@1`, `*`,
   lowest priority) is a real render plugin. `pw_render::RenderPlugin` gained `push` (the core
   pushes `Open`, `Changed`, `Selection`, `Resize`, lane `Input`; a plugin may take a push) and
   `rail` (`Rail::Acf` — Concept Tree + Block Details — `Rail::File`, or `Empty`); it calls the
   core through `pw_render::RenderCore` (`select`, `open`, `request_redraw`, `set_status`,
   `report`, `file_facts`), whose calls the desktop buffers and applies after the plugin returns
   (no re-entry). The active view (the text viewer for a code tab, else the ACF's render plugin)
   owns the right rail; opening a file goes through its views; the rail's **Views** chips open
   it in another (`open_with`). Still in the core for now: drawing (the graph views' primitives
   come from `pw_render::view`) and the default lane input handling, which runs when a view does
   not take the input. (Phase C2 moved the drawing behind the canvas protocol: the graph views'
   primitives are the `acf` plugin's display list; the core keeps camera, picking, pan and zoom.)
3. **Native loading with admission.** ✅ **3a:** the C-ABI loader (`pw_host::native`,
   `pw-plugin-abi`: JSON over a C ABI), exact-byte admission in the user's data with Allow /
   Deny in the Warnings dropdown and `patchwork plugins allow|deny`, the hash-named library
   cache, `pw-plugin-sdk` (`export_plugin!` around a safe `pw_host::Plugin`), and the probe
   plugin proving it end to end. ✅ **3b:** block-graph moved into the plugins repository's
   `core` plugin and knowledge-graph with the architecture functions into
   `patchwork-architecture`, as crates (`cdylib` + `rlib`) built by its `build.ps1`; PatchWork's
   built-ins are the `patchwork` plugin (text viewer, `patchwork:*` functions); tests link the
   first-party crates from source; the gate builds and tests them and allows those builds in a
   gate-only store; code membership maps only the Work Space's own repository
   (`pw_store::search::code_files`; since W1b, the repository holding the ACF). ✅ **3c, real plugins:** the `core` plugin is now
   `block-graph` (no clash with the built-in `core.*` types); PatchWork no longer links or tests
   the plugin crates — the plugins repository has its own gate and its own host tests, its
   `export` feature is on only in its release builds; PatchWork's tests use fixture plugins or,
   for its own Work Space, the plugins' data with stand-in render plugins; PatchWork's gate needs
   only the plugins' data and runs no plugin code.
4. **Script runtime.** PatchScript (Nif Script port) resolves calls through the registry;
   plugins' scripts and native functions meet in one table.
5. **Events** (§4b): the event registry, the core's first events, native and script handlers
   with priorities and filters, `patchwork events`. (Render plugins get their subscribed events
   from phase 2 through the render plugin core.)

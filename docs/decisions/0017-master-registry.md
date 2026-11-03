# ADR 0017 — One master registry; plugins own their code; render plugins own their window slot

- **Status:** accepted (direction); built in phases — [design](../design/master-registry.md).
- **Date:** 2026-11-01
- **Amends:** ADR 0004 (render plugins were a closed, compiled-in registry), ADR 0016 (only
  plugin *data* moved to the plugins repository).
- **Model:** NVSE's plugin interface (`NVSEInterface`: `RegisterCommand`,
  `RegisterTypedCommandVersion`, `QueryInterface`; `EventManagerInterface`; Plugins Plus
  registering its functions and its event handlers at load), with Nif Kit's admission
  discipline (`plugin-admission.md`: exact-byte admission, host-owned enablement, the plugin
  folder is the boundary).

## Context

PatchWork's extension points grew one at a time: block type packs register types, render plugins are
a closed enum compiled into `pw-render`, CLI commands are a fixed `clap` list, and the
PatchScript runtime is not built yet. Moving the default plugins to their own repository moved
their data but not their code, because nothing let code come from a plugin. NVSE shows the
shape that scales: one host interface that every plugin registers what it brings into, and
script commands registered there exist for every script exactly like built-ins.

## Decisions

1. **One master registry.** PatchWork has a single registry, the host's, that every
   capability enters by registration: block types, render plugins (by file type), script
   functions, events and their handlers, and later suites. Nothing outside it describes how PatchWork is extended. Built-in
   capabilities register through the same calls as plugins.
2. **A plugin that is not scripts-only owns its code.** It ships its code in its plugin
   folder, next to its data. Scripts-only plugins are data (PatchScript and declarations) and
   need no admission beyond validation.
3. **Render plugins own their window slot and their code, and register for file types.** A
   render plugin is code, never a script: it owns the render window (the centre lane) **and**
   the right rail while its view is active, and decides what both show. It registers for the
   file types it opens — not only ACFs — and the text viewer is registered for every file as the
   last resort. Render *profiles* stay data that configure a render plugin.
4. **A render plugin core between PatchWork and render plugins, both ways.** Render plugins call
   the core (draw, fill the rail, select and open, read the registry and Work Space, report
   diagnostics, call functions); the core pushes to them (their file and its changes, input,
   resize, selection, and the events they listen to). They never reach the page, the window or
   each other directly.
5. **Events, as Plugins Plus and NVSE's event handlers.** Events are declared with typed
   parameters; the core and plugins dispatch them; native and script handlers listen with a
   priority and per-parameter filters; dispatch runs on the UI thread, in priority order, and
   may stop early.
6. **Script functions are registered once and exposed twice.** A function registered by a
   plugin (or built in) — namespaced name, typed parameters, return type, version — is callable
   from PatchScript and from the CLI (`patchwork call <plugin>:<function>`), so an agent can
   write a script or call the CLI. Versions work like NVSE's
   `RegisterTypedCommandVersion`: a script compiles against the version it asks for.
7. **Native code loads with consent.** Native plugins are libraries loaded into PatchWork, as
   NVSE loads DLLs — with a **whitelist**: a plugin whose identity and exact bytes are on the
   whitelist loads; anything else asks the user to confirm before it loads, and the answer is
   recorded by PatchWork (never in the plugin's folder, so copying a plugin cannot authorise
   it). Changed bytes need confirming again. Agents never confirm on the user's behalf.
8. **First-party plugins are plugins too.** `core` (block-graph) and `patchwork-architecture`
   (knowledge-graph) move their render code into their plugin folders and register through
   the same interface as any other plugin.

## Consequences

- The closed `RenderPluginId` enum, the fixed CLI command list and the compiled-in render
  plugins give way to registration.
- Loading native libraries needs `unsafe` at one boundary, which AGENTS.md's safe-Rust rule
  must name as its single exception; everything a plugin can reach goes through the host
  interface, versioned like NVSE's (`HOST_API` checked at query time).
- The plugin ABI has to be stable across separately built libraries (a C ABI host table, as
  NVSE's `NVSEInterface`, or a stable-ABI layer); the design settles it before code.
- Statistics, proofs and evidence rules are unchanged: a plugin's functions and views are
  bounded and report truncation like everything else.

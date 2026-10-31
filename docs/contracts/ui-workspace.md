# Contract: UI workspace

Normative for `sys.ui` (`apps/desktop`, `packages/ui`, planned). This is Nif Kit's Block Tree
workspace (`packages/ui/src/workspace.ts`; Nif Kit `docs/contracts/ui-workspace.md`,
`docs/specs/workspace-navigation-documents.md`) with an ACF where Nif Kit has a NIF. Editor
behaviour takes VS Code as the reference.

## Status

Implemented as an MVP in `apps/desktop` (state and fragments in Rust: `apps/desktop/src/session.rs`,
`crates/pw-ui`; render window: `crates/pw-render` `view` + `gpu`, child window in
`apps/desktop/src/win.rs`; DOM glue: `apps/desktop/dist/glue.js`). Built: header (Work Space,
tabs (Workspace, Scripts, Plugins, Settings), FPS, problems), tool rail (Explorer over the whole Work
Space with lazy folders and search, Concepts list of ACF files, block types, render profiles,
Isolation), Ctrl-click multi-selection with island boundary in the graph,
render window (knowledge graph / block graph, enter, breadcrumb, zoom, pan, fit, hover),
Concept Tree (occurrence rows, file row, Simple/Full, UniQuery search, reveal on select),
Block Details (Connections, Details, the profile's related tab such as Stitches, Scripts),
Plugins and Settings pages, status bar. Windows only. Not yet: editing, lane divider, custom window
chrome, code tabs (shared text editor), PatchScript, Linux/macOS surfaces. Self-test:
`PW_DESKTOP_SELFTEST=<dir>` (scripted walkthrough with screenshots).

## Framework

- Tauri 2 desktop shell; same UI mountable in a browser build later.
- **Native Rust first (ADR 0004).** Rust generates every HTML fragment (Concept Tree rows,
  Block Details, panes), computes filtering and layout, and draws the render window through
  wgpu. TypeScript is a thin shell: the Tauri bridge, swapping Rust-made fragments into the DOM
  with htmx 2 (no HTTP, `allowEval=false`), forwarding input events, and hosting DOM-only
  libraries. Nif Kit's TS fragment renderers are ported to Rust, not copied.
- Code tabs use Nif Kit's shared text editor (a DOM library, so it stays JavaScript) (`vendor/shared-text-editor`,
  `@mods-in-exile/text-editor`, CodeMirror 6) as a hash-checked vendor snapshot. Its
  documents read and write through the workspace store's Stitches, never the disk.
- Package direction: `apps/*` → `@patchwork/ui` → `@patchwork/render` → `@patchwork/host-contracts`.
  Only `apps/desktop` imports `@tauri-apps/*`.
- **Authority split:** Rust owns the ACF, selection, undo, view state that affects output
  (focus, filters, layout) and all computation. TS owns DOM nodes and nothing else.

## Layout (Workspace tab)

The **Workspace** tab is PatchWork's main IDE surface (Nif Kit's Block Tree tab). Same lanes and
placement as Nif Kit's Block Tree context:

```
┌ header: Work Space selector · document rail (open ACFs and code tabs) · activity · warnings ─┐
├──────┬──────────────────────────────────────────────────┬────────────────────────────────┤
│tools │  Render window                                    │  Concept Tree                  │
│side- │   the open ACF, drawn by its render profile       │   (Nif Kit Block Tree)         │
│bar   │   (knowledge graph, block graph, plugin views);   │                                │
│      │   code tabs share this lane                       ├────────────────────────────────┤
│      ├──────────────────────────────────────────────────┤  Block Details                 │
│      │  Information · Impact · Console                   │   block · scripts · connections│
└──────┴──────────────────────────────────────────────────┴────────────────────────────────┘
```

Two lanes with a draggable divider (Nif Kit `laneDivider.ts`); closed panel registry keyed by
`PanelKey` from `host-contracts`. Each context remembers its active lane.

## Explorer and Concepts (left rail)

- **Explorer** — the whole Work Space as a file tree, like any IDE: every root, folders first,
  lazily expanded, `.git` hidden, bounded listings. Search matches any file or folder path (build
  output folders are not searched). ACF files carry an `ACF` badge and open in the render window;
  other files are selected (code tabs on the shared text editor are not built yet).
- **Concepts** — just the Work Space's ACF files, filterable, one click from the render window.
- **Block types**, **Render profiles** — as before.
- **Isolation** (ADR 0005) — the island planned from the selection: a Together / Separately
  toggle, then per island its blocks and three sections — **Inbound · entry points**,
  **Outbound · dependencies**, **Internal** — one Stitch per row with `caller → owner`.

Filtering the Explorer by the selected concept is an open design:
[`docs/design/concept-file-linking.md`](../design/concept-file-linking.md).

## Render window

On desktop the render window is a **Rust-owned child window** with a wgpu surface over the
center lane (spike: `spikes/wgpu-tauri`); its input goes straight to Rust, and anything drawn
over the canvas (tooltips, context menus) is drawn by wgpu, since HTML cannot overlap it.
Lists about the selection live in Block Details, not over the graph. The WASM build instead draws a canvas under a transparent DOM.

The render window is handed an **ACF** the way Nif Kit's is handed a NIF, and draws it with a
render profile ([renderer](renderer.md)). The viewport-settings profile select lists the
profiles that admit the open ACF (shown only when two or more do); the default is the first
admitting profile, else the generic `core:block-graph`.

With the default `patchwork-architecture:knowledge-graph` profile:

```
       ( System B )
            │ Stitch                     arrow points caller → owner
            ▼
       ( System A )
```

- Systems (children of the *current* System) are circular nodes; Stitches are arrows from
  caller to owner. Stitches from deeper levels are lifted onto these edges
  ([systems-and-stitches](systems-and-stitches.md), "Visibility across levels").
- Click a System → it is selected; Block Details gains a **Stitches** tab listing the Stitches
  it owns and the ones it calls, each with its far end. Stitches are ordinary blocks: the tab
  comes from the render profile's `related` links, not from special UI.
- **Click a Stitch** (an edge, or a row in the Stitches tab) → the Stitch block is selected. The Concept
  Tree in the right rail reveals and highlights it, and **Block Details shows the Stitch block
  in the same place Nif Kit shows a selected NIF block** (fields, links, scripts, connections).
- Double-click a System → enter it; its sub-Systems become the nodes. Breadcrumb to go up.

**Selection (Nif Kit model).** Click selects one block; **Ctrl-click** adds or removes a block
(graph and Concept Tree). The multi-selection plans an isolation island (ADR 0005): nodes outside
it are dimmed, edges carrying **inbound** crossings (entry points) are green and **outbound**
(dependencies) red; the Information bar sums islands, inbound and outbound. Box selection in the
graph and Shift-range in the tree are not built yet.

Picking is done by the Rust render core on the laid-out scene and reported as block ids; Rust owns the selection, so the
render window, Concept Tree and Block Details always agree (Nif Kit selection rule).

## Concept Tree

Nif Kit grouped-tree rules: a file row (`patchwork.acf · 34 blocks`), then one row per
*occurrence* (edge path + field + slot), bounded depth (64) and rows (2000), ancestor-path cycle
detection. **Simple** rows show type title and name (`System Block Model`); **Full** adds the id
and qualified type. The selected row has a dot. Forward links build the tree; back links (owner,
caller, references) appear in Block Details. Search with UniQuery terms: `type:stitch name:write
cli` (same key ORed, different keys and free text ANDed) — results are a flat list.

## Block Details

Nif Kit's shared inspector. Its tab row is the panel's header (no title bar; the Concept Tree's
search row is likewise its header):

- **Connections** — derived incoming links ("Linked from"), grouped by link label.
- **Details** (default) — *Fields* (declared fields, `None` when unset, open fields after), then
  one section per link kind (*Children*, *Stitches*, *Endpoints*, *References*, …) with a count
  and one row per link: icon, target name, target type title. Empty links inherited from the
  built-in `core.*` types are hidden.
- **Related tab** (e.g. **Stitches**) — only when the render profile declares `related` links for
  the block's type; each related block with its far ends (`owner Workspace Store`).
- **Scripts** — PatchScript actions for the block's type (not yet).

## Bottom panes

**Information** (selection summary), **Impact** (`patchwork impact` for the selection;
unknowns always shown), **Console** (script output).

# Contract: UI workspace

Normative for `sys.ui` (`apps/desktop`, `packages/ui`, planned). This is Nif Kit's Block Tree
workspace (`packages/ui/src/workspace.ts`; Nif Kit `docs/contracts/ui-workspace.md`,
`docs/specs/workspace-navigation-documents.md`) with an ACF where Nif Kit has a NIF. Editor
behaviour takes VS Code as the reference.

## Status

Implemented as an MVP in `apps/desktop` (state and fragments in Rust: `apps/desktop/src/session.rs`,
`crates/pw-ui`; render window: `crates/pw-render` `view` + `gpu`, child window in
`apps/desktop/src/win.rs`; DOM glue: `apps/desktop/dist/glue.js`). Built: header (Work Space,
tabs, FPS, problems), tool rail (explorer, block types, render profiles), explorer with search,
render window (knowledge graph / block graph, enter, breadcrumb, cards, zoom, pan, fit, hover),
Concept Tree (occurrence rows, reveal on select), Block Details (block, scripts, connections),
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

## Layout (Concept Tree context)

Same lanes and placement as Nif Kit's Block Tree context:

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

## Render window

On desktop the render window is a **Rust-owned child window** with a wgpu surface over the
center lane (spike: `spikes/wgpu-tauri`); its input goes straight to Rust, and anything drawn
over the canvas (cards, tooltips, context menus) is drawn by wgpu, since HTML cannot overlap
it. The WASM build instead draws a canvas under a transparent DOM.

The render window is handed an **ACF** the way Nif Kit's is handed a NIF, and draws it with a
render profile ([renderer](renderer.md)). The viewport-settings profile select lists the
profiles that admit the open ACF (shown only when two or more do); the default is the first
admitting profile, else the generic `core:block-graph`.

With the default `patchwork-architecture:knowledge-graph` profile:

```
       ( System B )                 ( System B ) ┌──────────────────┐
            │ Stitch                     │       │ Stitch_Foo       │ ← card for the
            ▼                            ▼       │ Stitch_Bar       │   selected System
       ( System A )                 ( System A ) └──────────────────┘
        at rest                      System B selected
```

- Systems (children of the *current* System) are circular nodes; Stitches are arrows from
  caller to owner. Stitches from deeper levels are lifted onto these edges
  ([systems-and-stitches](systems-and-stitches.md), "Visibility across levels").
- Click a System → it is selected, and a card lists its owned and called Stitches.
- **Click a Stitch** (an edge, or a row in a card) → the Stitch block is selected. The Concept
  Tree in the right rail reveals and highlights it, and **Block Details shows the Stitch block
  in the same place Nif Kit shows a selected NIF block** (fields, links, scripts, connections).
- Double-click a System → enter it; its sub-Systems become the nodes. Breadcrumb to go up.

Picking is done by the Rust render core on the laid-out scene and reported as block ids; Rust owns the selection, so the
render window, Concept Tree and Block Details always agree (Nif Kit selection rule).

## Concept Tree

Nif Kit grouped-tree rules: one row per *occurrence* (edge path + field + slot), bounded depth
(64) and rows (2000), ancestor-path cycle detection, label "id · type · name", edge details in
tooltips. Forward links build the tree; back links (owner, caller, references) appear under
Block Details → connections. Filter with UniQuery: `type:architecture.stitch name:write`
(same key ORed, different keys and free text ANDed).

## Block Details

Nif Kit's shared inspector with its three tabs:

- **block** — the selected block's fields (from its type, inherited ones included) and its
  outgoing links, editable where the type allows.
- **scripts** — PatchScript actions whose scope admits the block's type.
- **connections** — derived incoming links (e.g. contracts that constrain this Stitch,
  observations of it, Stitches calling into a System).

## Bottom panes

**Information** (selection summary), **Impact** (`patchwork impact` for the selection;
unknowns always shown), **Console** (script output).

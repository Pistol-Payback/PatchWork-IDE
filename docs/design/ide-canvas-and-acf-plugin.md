# The IDE, its canvas, and the `acf-graph` plugin (design, owner direction 2026-11-02)

Status: accepted direction; phases C1–C6 built. **Amended 2026-11-02 (owner):** the ACF
functions (`acf:info/get/find/walk/links/pull/push/set/remove/convert`) are the IDE's, auto-registered
because it owns the script language and the ACF foundation; the `acf-graph` plugin keeps the graph
engine, profiles, panel content and its view functions
([patchscript-acf-runtime §1](patchscript-acf-runtime.md)). The §1 table's `acf:*` entry reads
accordingly. Refines [acf-binary-encoding §5](acf-binary-encoding.md)
(E2b) and [master-registry](master-registry.md) §3 (the render plugin core). ADR 0017 applies:
plugins own their code; types are plugin data.

## 1. Who owns what

**PatchWork is just the IDE.** It owns the window layout (lanes, tabs, the Explorer, the right
rail, the bottom panel and console), the master registry, the Work Space, builds and runs, the
code system (mapping, membership, crossings, islands, clone, impact: one engine exposed as
registered functions, see §6), and two viewers every file can fall back on:

| Owner | Owns | Others build on it through |
|---|---|---|
| **IDE** | Window layout; the **canvas slot** (the render lane: surface, frames, input, camera); the **text viewer** (`text@1`, a built-in renderer of the same shape as any other) | The canvas protocol (§2); the panel API (§3); the text viewer API (§4) |
| **`acf-graph` plugin** | The ACF system: the **graph engine** (scene building from an ACF and a render profile, layered and force-directed layout, the live simulation, drawing nodes, edges, labels, halos, focus and explode), the generic profiles (`block-graph`, `workspace`), the block tree's and Block Details' content, the view functions (`acf-graph:highlight`, `mark`, `unmark`, `layers`); *the foundation `acf:*` functions are the IDE's (status note)* | Its **graph API** (§5): profiles of other plugins name its render plugins; functions and overlays let other plugins add visuals |
| **Other plugins** (a language pack, a ZAP plugin, …) | Their block types, profiles and functions; optionally their own renderer in the canvas | The IDE's and `acf`'s APIs; the registry (functions call functions) |

The view a file opens in is chosen per file type (a default the user sets, else the load order,
later plugins winning: [plugins](../contracts/plugins.md#load-order)); right-click → Open with.

## 2. The canvas protocol (C2, built)

The canvas is a slot in the IDE's layout. While a file is open in a renderer, the renderer
**retains a display list** in the IDE: primitives in world coordinates, each carrying the id it
stands for. The IDE keeps the camera, pans and zooms, picks (hit-testing by id) and draws with
wgpu at frame rate without calling the plugin; the plugin sends a new list (or a delta) only when
its content changes, and position updates (a live simulation) as compact frames.

- **Primitives:** today's `pw_render::view::Prim` and `Label` (circles, rounded boxes, lines,
  arrows, text), plus groups with an id and a z-order. Binary over the ABI (positions as `f32`
  arrays), JSON only for the description of the list.
- **Input:** the IDE forwards input in world coordinates with the picked id (down, up, move,
  wheel, keys); the plugin answers with calls (select, open, status, request a new list).
- **Bounded:** at most N primitives and M bytes per list (reported, never silently cut); a
  plugin that exceeds the frame budget is reported in Warnings.
- The text viewer speaks the same protocol (it is a renderer like any other); what makes it the
  IDE's is only that it is built in and registered for every file at the lowest rank.

### As built (C2)

**The protocol** (`pw_render::canvas`, normative in [renderer](../contracts/renderer.md#the-canvas-pw_rendercanvas-phase-c2),
over the ABI in [plugins](../contracts/plugins.md), ABI 2):

| Direction | Message | Carries |
|---|---|---|
| plugin → IDE | `Update` from `RenderPlugin::canvas(tick)` / `pw_render_canvas` | a whole `List` (anchor radius rules + groups), `upsert` / `remove` groups by id, `positions` (binary `f32` pairs, one per anchor), `live`, `fit`, `view` (`ViewInfo`) |
| IDE → plugin | `Push::Pointer { input, picked }` | down / up / move / double-click / context / wheel / keys / leave / cancel in **world** coordinates, with the id the canvas picked |
| IDE → plugin | `Push::Overlays` | per-id run status, stale evidence, blocked crossings, missing-data notes, the island, activity (in canvas seconds) |
| IDE → plugin | `Push::Place { focus, expanded }`, `Push::Command { name, id }` | where to be (Back, sessions, breadcrumb, Enter, Explode); `reveal`, `collapse`, `relayout` |
| plugin → IDE | `RenderCore` calls (unchanged, plus) | `toggle_select`, `select("")` clears, `view_context` (the profile and plugin folders), `report(Problem)` |

Items are discs, lines, arrowheads, Lucide glyphs, dotted rings and text sized relative to their
anchor's on-screen radius (`Len`), with levels of detail and IDE-clock animations (flow, streams,
bursts, shocks, fades) so that neither zoom nor time needs the plugin. The IDE (desktop
`render.rs`) picks, tells clicks from drags, pans, zooms and fits; it forwards input and ticks
the renderer only while it is live. Everything is bounded and refused whole past a bound
(reported in Warnings); `pw-render` no longer depends on the block model at all.

**What moved into the `acf-graph` plugin** (`native/src/graph` in its repository):
`pw_render::scene` (projection, lifting, outside neighbours, explode, breadcrumb; its tests),
`pw_render::sim` (the d3-force port; its tests), the drawing half of `pw_render::view` (node and
edge styling, halos and badges, missing rings, activity bursts and streams, inside/under labels,
icons) rewritten to emit a retained display list (`graph::draw`), and from the desktop: layout
and simulation driving, node drag and pins, hover, hot-reload position keeping, and lifting the
overlays onto the level's nodes (`node_reach`, `missing_view`, `activity_view`, `stale_nodes`).
`GraphView` holds one open ACF; `block-graph@1` and `knowledge-graph@1` are thin wrappers over
it. `patchwork scene` opens the file headless over the protocol. The camera and `fit`,
`Prim` / `Label` and the GPU stay in `pw-render`; `related` (Block Details' profile-ordered
links) moved to `pw_plugins::render` until C3.

**Measured** (`acf/native/tests/frame_cost.rs`, release): a frame that is not live costs 2–4 µs
of realization at PatchWork's levels (7–13 nodes, 340–640 primitives) and ~20 µs for 202 nodes;
a live tick through the wire format 13–22 µs (450 µs at 202 nodes: the O(n²) force); a hover
delta 45–105 µs (0.6–0.75 ms at 202 nodes). Pan and zoom never reach the plugin.

**Gaps left by C2** (also in the [roadmap](../roadmap.md#known-gaps)):

- The desktop still holds the open ACF for the Concept Tree, Block Details, context menus,
  Back and sessions, and reads what the view shows from `ViewInfo` (its nodes' `container` /
  `context` / `parent`, its connectors' ids and directions): ACF-shaped data in a generic
  envelope until C3 moves the rail and C5 the menus' contributions.
- Overlays are per-id data, but the island and blocked keys come from `pw_isolate`, which reads
  `paths` and `symbol` by name (C6); `status`, `stale` and `missing` notes are computed by the
  IDE from runs and problems, then lifted by the plugin.
- A renderer that exceeds a frame budget is not reported yet; only refused updates are. Hover
  restyles rebuild every group and diff them (fine at hundreds of nodes, O(n) per hover).
- Context menus are still the IDE's: the picked id names the same block a panel row does, and
  `ViewInfo` adds only what the render window can do with it.
- The desktop tests drive the session through a minimal stand-in renderer; the graph's own
  behaviour (scenes, layout, drag and pins, reload, overlays lifting) is tested in the plugin.

## 3. The panel API (C3, built)

The right rail and its panels (a tree view, a details view) are IDE surfaces. The renderer active
in the canvas fills them: rows for a tree (id, label, depth, badges, expandable), sections of a
details view (fields, connections, actions), each with commands back to the plugin. Rust
generates every fragment (ADR 0004): the plugin returns rows and sections, the IDE renders them
with `pw-ui`. The Concept Tree and Block Details become the `acf-graph` plugin's content in these
surfaces; nothing in the IDE names an ACF concept.

As built: `pw_render::panel` (`PanelRequest`: `Tree`, `Reveal`, `Roots`, `Details`;
`Panel`: `Tree(TreePanel)`, `Keys`, `Details(DetailsPanel)`), `RenderPlugin::panel` and
`pw_render_panel` over the ABI ([renderer](../contracts/renderer.md#the-panel-api-pw_renderpanel-phase-c3)).
The Concept Tree's rows (occurrences, Simple concealment, search, reveal, roots) and Block
Details' own sections (identity, fields, slots, link groups with the profile's related links
first, the crossing split into Calling / Callers, Referenced By tags, filters) are built by the
`acf-graph` plugin (`acf/native/src/panel.rs`); `pw_ui::tree` and `pw_ui::details` only render the
models, plus the IDE's own tabs (Calls, Changes, Errors) and sections (actions, Testing,
context). Commands on rows stay the IDE's (`select_block`, `toggle_row`, `details_toggle`,
`details_filter`): they change state the IDE keeps and then ask for the panel again. Gap: the
desktop still reads the open ACF for its own sections (calls, runs, changes, menus) and Back.

Presentation (ADR 0024): what a row, a node or a page says about a block comes from
`pw_core::present`, the answer `acf:get` gives too; the `acf-graph` plugin decides only how it sits on a
row ([block model](../contracts/block-model.md#presentation)). A code view of derived entities is
built: facts aren't blocks and `parent` isn't a link, so a node rule says `code` and the view reads
what the System owns through the core ([the code levels](../contracts/renderer.md#the-code-levels)).

## 4. The text viewer API (C4, built: highlighters)

Plugins extend the IDE's text viewer: **syntax highlighting** per language (a highlighter
registered for file patterns returns spans with token kinds; the IDE maps kinds to the theme),
then decorations (gutter marks, inline hints from evidence), code actions and navigation. The
language packs (ADR 0009) are the first highlighters' natural home.

As built: a highlighter is a registered function whose declaration names the file patterns it
highlights (`FunctionDecl::highlights`, crossing the ABI), taking `text` and returning byte
spans `[from, to, kind]` (bounded, `truncated`); `Host::highlighter_for(path)` picks the
latest-loaded plugin's. The desktop calls it in process when a code tab opens and after each
save, converts the spans to UTF-16 offsets and sends them with the editor message; the editor
glue lays them over the shared editor's own highlighting as CodeMirror marks with its theme's
token classes (the vendored editor is unchanged). The `acf-graph` plugin registers `acf-graph:highlight`
for an ACF's text outline (tokens with ACF-aware kinds: `type`, `id`, `ref` for link targets). Not yet:
decorations, code actions, navigation, re-highlighting while typing (spans map through edits
until the next save).

## 5. The `acf-graph` API (C5, built: marks)

- **Profiles name `acf`'s render plugins.** The knowledge-graph profile
  names `knowledge-graph@1`, which the `acf-graph` plugin registers: the built-in `architecture` pack brings
  the types, and `acf-graph` brings the profile and draws them (built in C1).
- **Functions and overlays.** `acf` registers functions other plugins call (through the
  registry, so the CLI and agents can too) to add visuals to an open ACF view: highlight blocks,
  attach badges or halos, draw an overlay layer (e.g. a ZAP plugin marking Systems with alerts).
  Overlays are data the graph engine merges into its display list; they never run plugin code
  inside the canvas.
- As built: `acf-graph:mark` (a layer of marks: id, badge, tone, halo), `acf-graph:unmark`, `acf-graph:layers`.
  A function runs in its caller's process (the CLI, an agent, another plugin), so marks travel
  as bounded layer files beside the ACF (`.patchwork/overlays/<layer>.json`,
  [renderer](../contracts/renderer.md#overlay-layers-pw_rendercanvas-layers-phase-c5)); the IDE
  watches them and pushes them with the overlays; the graph engine lifts each mark onto the nodes
  holding its block (a toned halo, a badge) and the edges carrying it (a toned glow). ZAP, the
  model client, is not written yet.

## 6. The code system stays in the IDE (later stage)

Mapping ACF claims to real code, membership, crossings, islands, isolation builds, clone and
merge, and impact are one engine in the IDE, exposed as registered functions. It works on generic
claims and crossings: block type packs declare which fields claim code (`paths`) and name symbols
(`symbol`) and which links are crossings, by role, so the engine never reads a field by name
The `acf-graph` plugin draws what it returns; the built-in `architecture` pack supplies the vocabulary.

As built (C6): block type packs give fields a `role` (`code`, `symbol`, `packages`, `lifecycle`,
`contracts`; [block model](../contracts/block-model.md)); the registry answers by role
(`field_for`, `role_value`, `role_strings`, `planned`), and `pw_isolate`, `pw_run`, the CLI's
check and the desktop read claims, symbols, packages, the planned state and contracts through
it; crossings were already declared by role (`crossing: sides | via`). The architecture pack
declares its roles (`paths`, `symbol`, `packages`, `status`, `contracts`). Left: isolation
sessions (`pw_isolate::session`) still name the testing plugin's session and policy types and
their members; they need type roles of their own.

## 7. Phases

| Phase | Delivers |
|---|---|
| **C1 Renderers into `acf`** ✅ | `acf` registers `block-graph@1` (layered) and `knowledge-graph@1` (force-directed) and owns the `block-graph` and `workspace` profiles (`acf-graph:block-graph`, `acf-graph:workspace`); the `block-graph` plugin retires; `patchwork-architecture` keeps its types, functions and knowledge-graph profile and no longer registers a renderer |
| **C2 Canvas protocol** ✅ | retained display lists over the ABI (ABI 2), IDE camera, picking, pan and zoom; `pw_render`'s scene, view and simulation moved into `acf`'s graph engine behind it; overlays, place and commands as pushes; the text viewer on the same protocol |
| **C3 Panel API** ✅ | rail, tree and details surfaces filled by the active renderer; the Concept Tree and Block Details are `acf` content |
| **C4 Text viewer API** ✅ (highlighters) | highlighters from plugins (`acf-graph:highlight`); decorations, code actions and language-pack highlighters next |
| **C5 `acf` graph API** ✅ (marks) | `acf-graph:mark` / `unmark` / `layers` over overlay layers; ZAP as the model client next |
| **C6 Code system contract** ✅ | field roles for claims, symbols, packages, lifecycle and contracts; crossings by link role; `pw_isolate` reads no field by name (sessions next) |

C1 moved ownership of the renderers and profiles; C2 moved their machinery (§2, "As built").

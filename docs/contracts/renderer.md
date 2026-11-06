# Contract: Renderer (ACF render profiles)

Normative for `crates/pw-render` (the IDE's canvas and the renderer conversation),
`crates/pw-plugins/src/render.rs` (profiles) and, for the graph views' scenes, the `acf-graph` plugin's
graph engine (the `acf-graph` repository, `native/src/graph`, since phase C2 of
[ide-canvas-and-acf-plugin](../design/ide-canvas-and-acf-plugin.md)). Ported from
Nif Kit's renderer (`docs/contracts/renderer.md`, `docs/specs/renderer-plugins.md`,
`packages/render/src/core/pluginHost.ts` in Nif Kit). The one change: the render window's input
is an **ACF** (Abstract Concept File) instead of a NIF, and the render core and plugins are
**native Rust** drawing through wgpu instead of TypeScript/WebGL2 (ADR 0004).

## Model (unchanged from Nif Kit)

| Nif Kit | PatchWork |
|---|---|
| Render window is passed a NIF | Render window is passed an ACF |
| Render **plugin** (`flat@1`, `fnv@1`): TypeScript in a closed registry, `RENDER_PLUGIN_API = 1` (moving to the master registry, ADR 0017: plugin-owned code that owns the render window and right rail) | Render plugin (`block-graph@1`, `knowledge-graph@1`): Rust types implementing `pw_render::RenderPlugin` in their plugins' own crates (each in its own repository, ADR 0027), loaded as libraries with the user's consent and registered in the master registry (`pw-host`, ADR 0017) by the plugins that own them, with the file types they open; profiles find them there (`Host::render_plugin`). Each talks to the render plugin core: the core pushes (`Push`: open, changed, selection, resize, lane input — a plugin may take it), the plugin calls the core (`RenderCore`: select, open, redraw, status, report, file facts, `call`: a registered function, as a read, under the navigation capability alone) and says what the right rail shows (`Rail`). The text viewer `text@1` is registered for every file at the lowest priority. `RENDER_PLUGIN_API = 1` |
| WebGL2 in the webview | wgpu on a native surface; WebGPU/WebGL2 when built to WASM |
| Render **profile**: id, label, plugin, options | Render profile: id, label, plugin, data-only node/edge rules |
| Declarative `renderProfile` packages merged after the built-ins | `renderer` components in plugins merged after the built-in fallback's peers |
| `admits(header, coverage)` → `full` / `none` + reason | `admits` = the ACF contains a block matching a listed type or block type tag |
| Default: Work Space template profile, else NifSkope, else `flat` | Default: user preference if it admits, else first admitting profile (later plugins first), else `acf-graph:block-graph` |
| Plugin failure → revert, diagnostic, `flat` fallback | Same; the generic `acf-graph:block-graph` (the `acf-graph` plugin in its own repository) admits any ACF and sorts last. With no admitting profile loaded, the ACF opens as its **text outline** (ADR 0019) in a code tab, with a notice naming why (ADR 0016) |
| Core owns picking and selection; shading modules do not | The IDE's canvas owns the camera and picking (hit-test on the retained display list, by the id each item stands for) and the core owns selection; renderers own what is drawn |

## Render profiles

A plugin component `{ "kind": "renderer", "id": "...", "title": "...", "source": "profile.json" }`
(`schemas/render-profile.schema.json`):

```json
{
  "id": "knowledge-graph",
  "label": "Knowledge graph",
  "plugin": "knowledge-graph@1",
  "admits": ["architecture.system"],
  "nodes": [{ "type": "architecture.system", "shape": "circle", "enter": "subsystems",
              "related": ["stitches", "endpoints"], "relatedIncoming": ["systems"] }],
  "edges": [{ "type": "architecture.stitch" }]
}
```

- `nodes[]`: blocks matching `type` (a type or a block type tag) drawn as `circle | box | pill | hidden` (a `hidden`
  rule says why in `reason`: nothing vanishes unexplained); `enter`
  is the forward link whose targets become the nodes on double-click; `related` /
  `relatedIncoming` are the outgoing / incoming link labels Block Details' Connections lists
  first (e.g. a System's Endpoints and the Stitches that join it); there is no separate related
  tab. Nothing is drawn over the graph for them. `open` names a field holding a file path:
  entering the node opens that file instead, relative to the root the block belongs to (a
  `core.acf` reference opens the ACF it names; Back at its top level returns to the file that
  opened it).
  `icon` (`box | layers`, Lucide shapes the render plugins draw) marks the node's type inside
  it: the default architecture profile gives Systems `box` and groups `layers`. `code: true` says
  entering the node also draws the code it owns: the field with the `code` role says what it
  claims, and a block that claims anything can be entered ([the code levels](#the-code-levels)).
- `code`: how code items are drawn. `nodes[]` is `{ tag?, shape, icon? }`, where `shape` can also be `table`, the first rule whose
  `tag` the item's template carries (a rule with no `tag` takes the rest; none may be `hidden`,
  since a rule has nowhere to say why); `references[]` lists the reference kinds drawn as edges.
  It reads tags, never a language, so any language pack's code draws.
- `edges[]`: a **block edge** (`type`, `from`, `to`: one arrow per block of that type, between
  the targets of two single-target links), a **link edge** (`source`, `link`: one arrow per
  target of that link) or a **crossing edge** (`type` only, a crossing type or a block type
  tag crossing types carry; each block by its own type's
  `sides` and `via` — ADR 0013: one
  arrow per direction of each Stitch, from the System that calls to the System whose Endpoints
  it calls; rule `renderer.edge-crossing`). A crossing edge records its directions in `keys`
  (`<stitch>@<calling System>`, the isolation policy key). An end in a **mounted ACF**
  (`patchwork/sys.host`, ADR 0018) is drawn as the block its qualifier names (the repository),
  lifted on from there like any end.
- **Two-way Stitches** (directions both ways between the same two nodes, carrying the same
  Stitches) are one line without arrowheads or flow.
- **Blocked:** a line is red when every direction it carries is blocked; when only some are (or
  one Endpoint in one), it keeps its colour and its arrowhead is red.
- Qualified id `<plugin id>:<profile id>`.

Users get custom visuals for custom concepts by shipping a profile for their own block types
(e.g. an `aws` plugin drawing `distributed.zone` as nested regions with `publishes` edges), and,
later, new render plugins through native packages (Rust compiled to sandboxed WASM).

## The canvas (`pw_render::canvas`, phase C2)

The canvas is the IDE's slot for the render lane. A renderer **retains a display list** in it
and the IDE draws that list at frame rate through its camera, never calling the renderer to pan,
zoom or redraw. Rules:

- **List:** *anchors* (one radius rule each — on-screen radius `R = clamp(world × scale, min,
  max) × factor` — and a position) and *groups* (an id, a z-order, items). Items are
  world-anchored: `disc`, `line`, `arrow`, `glyph` (Lucide 24-unit polylines), `dotRing`, `text`,
  `chip` (a pill of fixed size with its text, filled and outlined, the outline dashed or not;
  `chip_width` is the width a renderer lays it out by), and animations the IDE runs on its own clock — `flow` (arrowheads sliding rim to rim),
  `stream` (particles), `shock` and `burst` (a node's activity), and a `fade` on any item. Item
  sizes are `Len = clamp(r × R + px, min, max)`, so a zoom needs no new list; an item's `lod`
  shows it only for an anchor radius range (a name inside the bubble or under it); `pick` is the
  id it stands for.
- **Updates:** a whole list, groups upserted or removed by id, a position frame (every anchor,
  binary), `live` (the renderer wants a tick each frame while positions animate), `fit`, and
  `view` (`ViewInfo`: what the view shows — focus, expanded, breadcrumb, nodes with `container`
  / `context` / `parent`, connectors with the ids and directions they stand for — for the IDE's
  surfaces that are not yet the renderer's). Encoding: `PWC1`, JSON length and position count
  (`u32` LE), the JSON description, the positions as `f32` LE pairs.
- **Bounded:** at most `MAX_ANCHORS` (65,536) anchors, `MAX_ITEMS` (262,144) items,
  `MAX_GROUPS` groups, `MAX_TEXT_BYTES` of text, `MAX_GLYPH_POINTS` per glyph and
  `MAX_UPDATE_BYTES` per update: an update past one is refused whole, nothing of it applies,
  and the refusal is reported in Warnings under the renderer (`canvas.bounded`,
  `canvas.update`). A frame realizes at most `MAX_PRIMS` primitives and counts the rest.
- **Input:** the IDE converts lane pixels to world coordinates and pushes `Pointer { input,
  picked }`. It tells clicks from drags itself (moves during a press arrive only past its
  4 px threshold), pans on a drag the renderer did not take, zooms on the wheel and fits on
  F / Home without a push; an `Up` after no drag, a `DoubleClick` or a `Context` the renderer
  does not take is the IDE's (select, enter or open, context menu by the picked id).
- **Overlays:** the IDE's data about ids — run status, stale evidence, blocked crossings,
  missing-data notes, the isolation island, live activity (changed, crossed, reached, in canvas
  seconds) — is pushed as `Overlays` when it changes; the renderer decides how it looks and lifts
  it onto what it draws.
- **Place and commands:** the IDE pushes `Place { focus, expanded }` (Back, a saved session, a
  breadcrumb, Enter, Explode) and `Command { name, id }` (`reveal`, `collapse`, `relayout`); the
  renderer answers with what it now shows.
- **Frame cost** (measured: `native/tests/frame_cost.rs` in `acf`, release,
  on PatchWork's `architecture/workspace.acf`): a frame that is not live calls no renderer and
  costs only the realization of the retained list — 3.9 µs at PatchWork's level (8 nodes, 37
  groups, 416 primitives), 5.7 µs inside Desktop & Agents (14 nodes, 742 primitives), 38–41 µs
  for the generic block graph of the whole file (371 nodes, ~1,760 primitives); picking
  0.3–8.7 µs. While live, a tick through the wire format (simulate, encode, decode, apply an
  `f32` position frame of 78–3,000 bytes) adds 17–28 µs at those levels and 1.2 ms at 371 nodes
  (the exact O(n²) many-body force). A hover delta (restyle, diff, one or two groups, 3–6 KB) is
  115–160 µs, 1.6 ms at 371 nodes; a new level's list (30–46 KB) about 0.4–0.9 ms. Pan and
  zoom never reach the renderer. The desktop's status bar shows the live realization cost
  (`CANVAS µs · prims`).
- The text viewer (`text@1`) is a renderer like any other on this protocol; the page draws text
  (DOM-only), so it retains no list.

## The panel API (`pw_render::panel`, phase C3)

The right rail's tree and details surfaces are the IDE's; the renderer active in the canvas
fills them (`RenderPlugin::panel`, `pw_render_panel`):

- `Tree { expanded, search, full }` → a `TreePanel`: occurrence rows (key, depth, id, label,
  kind, via, expandable, expanded, cycle) or flat search results; at most `MAX_ROWS` (2,000),
  `truncated` when cut.
- `Reveal { id }` / `Roots` → occurrence keys to expand (to show `id`; when a file opens).
- `Details { id, filters }` → a `DetailsPanel`: identity (with its `template`: id, label,
  whether it's unresolved, what it classifies the block as), `chips` (its labels), a `count` and
  what it counts, `context` (what's said about it: sections of rows, each with text, chips, what
  it opens, where to look, other lines and links; `glance` sections read first), fields
  (declared then open, `None` unset), set single-target slots, and link groups (key, title, open,
  inline, total, the rows under the group's filter with each row's entry, tag and view key).
- A **chip** is text, a style (`label`: something people gave it, in its colour; `role`: a label
  that changes what checks do; `class`: what the registry classifies it as; `state`; `warn`:
  something can't be resolved), a hint and, when clicking it filters, an id. Tree rows carry
  chips, a count and a hint (their tooltip); a `TreePanel` carries a `legend` of the file's labels
  with how many things carry each; Connections rows carry chips. Nothing here names a concept:
  the renderer decides what a chip is, from `pw_core::present`.
- `pw-ui` renders them; the IDE keeps the open/closed state, the filters and its own tabs and
  sections (calls, runs, changes, actions), which it keys by each row's view key. Nothing in
  the IDE builds rows from an ACF.

## Overlay layers (`pw_render::canvas` layers, phase C5)

Other plugins and agents mark a file's view without running code in the canvas: a **layer** is
a bounded file `.patchwork/overlays/<layer>.json` beside the file (`{ file, layer, marks }`;
each mark an id with an optional badge, a tone — info, good, warn, bad, note — and a halo;
at most `MAX_LAYERS` (64) layers and `MAX_MARKS` (10,000) marks, `MAX_LAYER_BYTES` each). The
IDE re-reads them when their folder changes and pushes them with the overlays; the renderer
draws them (the `acf-graph` graph engine: toned halos and badges, as chips clear of the halo, on the
nodes holding a marked block, a toned glow on the edges carrying one). The `acf-graph` plugin's `acf-graph:mark` / `acf-graph:unmark` /
`acf-graph:layers` write and read them, so the CLI, PatchScript and other plugins can.

## Scenes (the `acf-graph` plugin's graph engine, `patchwork scene`)

The graph engine (the `acf-graph` plugin's `graph` module, behind the canvas) turns *ACF + profile +
focus* into a scene, lays it out and draws it as a display list. Rules:

- **Nodes** are blocks matching a node rule (`hidden` excluded). Top level: matching blocks that
  no `enter` link points at. With a focus: the focus's `enter` targets. A block may have several
  parents (one through an owning link, others through non-owning ones such as a group's
  `includes`); a node drawn inside another node of the same level is hidden there, so a group
  stands in for what it includes (ADR 0011).
- **Lifting:** each edge end is replaced by its nearest visible ancestors through `enter` links —
  all of them, owning parents first. Ends that lift to the same node make an internal edge
  (hidden at this level, visible once you enter).
- Lifting is proved in `proofs/PatchWorkProofs/Lift.lean` for the owning tree:
  `liftStitch_hidden` (an edge whose ends lift to one node is internal to its island, so hiding
  it hides no crossing) and `liftStitch_drawn` (drawn edges join visible nodes); contract
  `render.lift-hides-internal`.
- **Outside neighbours:** on an entered level, an edge with one end inside and the other
  outside the focus keeps its arrow: the outside end is drawn as a faded node (`outside: true`)
  at its highest abstraction: the edge's own end (for a Stitch, its System) lifted through its
  owning parents while they hold nothing of the level (entering Plugins, a call from Runs shows
  as Verification), so the context reads at the level's altitude; the exact ends stay in the
  Stitch's Block Details. `SceneInput.exploded` lists nodes the user exploded one level down:
  an outside end does not lift into them, and a node of the level itself gives way to its
  `enter` targets, drawn at the level — so their sub-Systems are drawn instead
  (`owner_of` names what a sub-System collapses back into). At most `OUTSIDE_MAX` (48) per level; the rest are counted in `outsideCut` and their
  edges omitted. Edges with both ends outside the focus are omitted. The top level has no
  outside.
- **Containers:** a profile's node rule can name a bool field as `container`
  (`renderer.container-field`: the type must declare it). Entering a block with that field set
  draws its members and the links between them, and no outside neighbours: a container holds
  related things that may not interact, so its outside connections stay hidden until they're
  asked for. Selecting a member shows that member's outside neighbours by the rules above, and
  double-clicking enters it as usual.
- **Merging:** parallel edges between the same pair (and link) become one edge that keeps every
  contributing block id — every Stitch between two Systems is reachable from one arrow.
- **Colour:** nodes and plain edges are monochrome in the app's tokens — charcoal nodes with a
  cream outline (containers a second, fainter one), cream for hover and a selected edge. The
  selected node takes the incoming colour in a deeper shade (green outline, deeper green fill),
  so a line into it still reads as a line. Colour is
  kept where it carries meaning: the selected System's crossings (calls it receives green, calls
  it makes orange, calls both ways with a neighbour a cream a shade darker than a selected
  node), **blocked Stitches red** wherever they are drawn, live activity (violet; orange when a
  Stitch's own symbol changed shape) and run-status icons (the red and yellow tokens).
- **What a node reads as** comes from `pw_core::present`, and a scene carries it, so `patchwork
  scene` shows it: `kind` (`Registry::label`, never the base type when a template names one),
  `template`, `unresolved`, `classes`, `tags`, `open` (work on it and on what it holds) and
  `glance`. Notes and tags are rows on their block, never nodes.
- **Chips on a node:** under its name and any status, missing note and mark badges, in reading
  order: its template's label (or, with no type icon, its type's) quiet on the background;
  `unresolved` in the warning token when the template isn't registered; then up to two tags,
  tinted in their colour; a role-bearing tag hollow and dashed, with its role in the text; then
  `+n`. Open work is a count on the upper-left rim, opposite the run status. Chips stay at a fixed
  size, so below a radius of 20 px a node's tags become dots on its lower rim (a role hollow), and
  below 14 px the count becomes a dot. On a dimmed node chips keep 60% where the rest keeps 30%.
- **Hovering a node** says its glance under its chips: at most two lines, 96 characters.
- **Tag filter:** `Command { name: "tag-filter", id }` (`None` clears): a node carrying the tag
  gets a ring in its colour, a node holding something that carries it a fainter one, an edge
  carrying it keeps its strength, and everything else dims.
- **Node size:** nodes with something to enter are full size; leaves are drawn at
  `LEAF_SCALE` (0.8) — hit-testing and edge rims follow each node's radius.
- **Inside a node:** the node rule's type `icon` (stroked in the outline token) heads the
  bubble, and the name sits under it — or centred when the rule has no icon — at a fixed 12 px.
  A name wider than the bubble breaks at the space that balances its two lines, and may still
  run past the rim: readable beats contained. Below a 14 px radius (zoomed far out) the icon
  fills the bubble and the name goes underneath. The run status is a badge on the bubble's
  upper-right rim; run counts sit under the bubble (or under a name that overflows it).
- **No edge counts:** an edge that merges several Stitches carries no "×n" label; the merged
  Stitches are listed in Block Details.
- **Arrowheads:** every edge ends in a filled arrowhead at its `to` end (for Stitches, the
  owner), as strong as its edge and a shade lighter than it (40% toward white) — as are the
  flowing arrowheads — so arrows read apart from the line they sit on; the GPU draws them as a primitive of their own (kind 3, anti-aliased).
- **Direction flow** (a canvas `flow` item): small, half-transparent arrowheads slide from an edge's
  `from` end to its `to` end (for Stitches, caller → owner) between the two nodes' rims — on the
  hovered or selected edge, and on the selected System's island boundary (in the edge's colour),
  so a selected System shows what flows in and out. When edges run both ways between the same two nodes (and link) there is
  no single direction, so neither shows the flow; the static end marker stays.
- **Breadcrumb:** the focus's ancestors through `enter` links, each step the parent at whose
  level the block is drawn (owning parent first, unless a group there stands in for it).
- A profile with no node rules (the fallback) shows every block, forward links as edges.
- Layout is the plugin's (`block-graph@1`: layered by forward depth; `knowledge-graph@1`: the
  `acf-graph` plugin's `graph::sim` force simulation run until it cools), so the same input always
  draws the same picture, and agents can read it with `patchwork scene` (the file opened headless
  over the canvas protocol: what the view shows and its positions).
- **Live graph (knowledge graph):** the renderer keeps the simulation running (the IDE ticks
  it each frame only while it says it is live, and it answers with position frames), a port of
  d3-force with Neo4j Browser's settings (velocity decay 0.4, charge −400, centre 0.03, collide
  r+25, link r+r+90). Most of the cooling is precomputed so the first frame is readable; the
  rest animates and stops when cool. **Dragging a node** pins it to the pointer and reheats the
  graph so linked nodes follow; **dropped nodes stay pinned**, per graph level, also after
  leaving and re-entering it. **R** releases the pins at this level and lays it out again.
  Dragging empty space pans. The camera fits the settled layout and holds still while nodes
  move (**F** / Home refits). In fixed layouts (`block-graph@1`) nodes can be dragged and
  pinned but nothing moves by itself.

## The code levels

Code items are facts, not blocks (ADR 0024), so no `enter` link reaches them: the view reads them
through the core (`RenderCore::call`, `patchwork:entities` with `parts`, `patchwork:references`,
scoped by `system`) when the focus comes to rest in a System that claims code, keeps them while the
focus stays inside it and lets them go when it leaves, so a level is never older than the visit. One
System's code is held at a time, at most `MAX_ITEMS` (50,000) items.

- **A table** (`shape: "table"`, a code rule's only) is a box headed by the item, with the `code.part` items it holds
  as rows inside it, in source order: each shows its name and its signature, and a click selects it. The header
  selects the item. The rows are its parts' level, so nothing is left to enter unless it holds something else, and
  revealing a row goes to the level its table is drawn at. A table is sized by its rows, for layout, for what the
  camera fits and for where an arrow stops. A level with tables opens with them already apart, box by box.
  A foreign key's row is marked, and hovered it says where the key points. Zoomed far out the rows are bars, with no text.
- **A level of tables floats** (ADR 0039): tables alone, with nothing drawn between them. Selecting one opens it, adding the
  functions working on it without moving anything; what isn't connected fades, tables included; and its foreign keys run from
  row to row. `F` cycles the level through on selection, foreign keys and everything, said on the status line.
- **A function** (a code rule's `subroutine` tag, ADR 0038) reads as what it is: **API** when an Endpoint names it on a Stitch
  from outside its server, ringed and filled; **Domain** on a Stitch from a System of its server, ringed; **Subroutine**,
  plain; **Unknown** when nothing is seen calling it. One no Endpoint names folds into what calls it, shown at each caller's
  level, and its calls lift onto the entry point holding it. A table holds what its triggers run. What nothing here reaches
  sits under one Other functions node, which draws no edges. Selected, a function's calls and callers light in two colours and
  the rest quiets; Details says Calls, Called by and, for an entry point, Reached from. Hovered, it lists what's folded in it.
- **A System's level** is its sub-Systems, as ever, and beside them the code it owns itself: never a
  child's. A lone root (the crate of a one-crate System) gives way to what it holds, and is no
  breadcrumb step. Ownership is the item's, not its file's (ADR 0037), so sub-Systems
  sharing a file each draw their own items. An item tagged `code.module` holding nothing of this System's isn't drawn, and
  an item whose parent another System owns sits at this level.
- **An item's level** is what it holds. An item sits under the item its `parent` names, else the one
  its `forType` names (an implementation under its type), else the nearest item its path is written
  in, so a struct holds its fields, generics and implementations, an implementation its methods, a
  function its closures. An item in a cycle sits at the System's level, in sight.
- **Ids** are `code:<system>#<path>`, with `~<n>` on the later of the items sharing a path: a place
  names its System, so Back and a saved session read it again. The IDE takes such an id as it takes
  a block's: what the renderer has details for can be selected (`selectable`).
- **What a node reads as** is the registry's, at runtime: `kind` is its template's label, `classes`
  its tags, `glance` its signature. An unregistered template reads as `unresolved`, never as its
  base type. An implementation has only its type's name, so it reads as its signature.
- **Edges** are the profile's reference kinds that resolved to an item of this System, each end
  lifted to what holds it at this level as a Stitch's are, internal ones hidden. An edge doesn't
  say which kind it is. A reference out of the System isn't drawn yet.
- **Block Details:** what the base type declares and the item has, what it holds, what it refers to
  and what refers to it within the System, and its source as `root:file#line` (`open_ref`: a number
  is a line).
- **Nothing is empty in silence:** a read that fails, facts that hold nothing for the System and an
  incomplete read each say so on the status line. Whether a block owns anything isn't known until it
  is entered, since reading the facts for each node of a level would cost too much: a block claiming
  only what no pack reads (`proofs/**`) can be entered, and says so.

A read blocks the view, so entering a System costs about a catalogue open per read; a resident
process keeps decoded segments. Moving it off the view's thread is open.

## The drawer and toolbar tools

ADR 0040. The IDE gives render plugins a drawer: an overlay on the left panel, clear of the tab rail, with a title, a search box,
rows and an X. A plugin fills it from `PanelRequest::Drawer { search }`, answering `Panel::Drawer`. `ViewInfo.tools` adds buttons to
the render toolbar: a click sends `Command { name: "tool", id }`, and a tool with `drawer` toggles the drawer. A row sends
`Command { name: "drawer-row", id }`. `Update.drawer` opens or closes it, and closing sends `Command { name: "drawer-closed" }`.
Switching rail tabs closes it.

The ACF render plugin's **Tables** tool lists the tables its scope holds. Clicking one isolates it: that table alone at the centre,
with what acts on it to its left (functions, tables keyed into it, and outside Systems as one node each) and what it acts on to its
right (tables it keys into, functions its triggers run). **Show all** returns to the level.

A selected node's edges animate in the direction they run, as a Stitch's do, and so do a table's foreign keys and every edge of an
item shown alone.

**Jump To** (ADR 0041) works the same way on any node a view offers it on, by right click or by double-clicking inside a jump:
`ViewInfo.jumps` names the ids that offer it, and the IDE goes to the level `jump:<id>`, so Back retraces each jump. A jump shows
everything the node connects to, across the whole server and to outside Systems, whatever the level it came from showed.

## Rules (`patchwork plugins`, `patchwork render-profiles`)

| Rule | Statement |
|---|---|
| `renderer.valid-json` | The profile file parses against the schema. |
| `renderer.unique-id` | Qualified profile ids are unique. |
| `renderer.plugin-known` | `plugin` is a built-in render plugin of this API version. |
| `renderer.type-registered` | Every type in `admits`, `nodes`, `edges` is registered. |
| `renderer.link-declared` | `enter`, `related`, `from`, `to`, `link` name a link at least one matching type declares (`relatedIncoming`: some type has that link and it can target a matching type). A rule's `type` can be a tag over unrelated layouts, so these resolve per concrete type: a type without the link simply doesn't have that behaviour. |
| `renderer.enter-is-forward` | `enter` is a forward link, on every matching type that declares it. |
| `renderer.edge-ends-single` | Block-edge `from`/`to` links have cardinality `one`, on every matching type that declares them. |
| `renderer.edge-crossing` | A crossing edge's `type` matches at least one crossing type. |
| `renderer.open-field` | `open` names a field at least one matching type declares, resolved per concrete type like the links above. |
| `renderer.code-claim` | A node rule with `code` is on a type with a field of the `code` role, in a profile with `code` rules. |
| `renderer.hidden-reason` | A `hidden` node rule says why, in `reason`; a `code` rule can't hide. |

An invalid profile is dropped with diagnostics; its plugin's blocks still load.

## Built-in render plugins

| Plugin | Draws |
|---|---|
| `block-graph@1` | Any ACF: every block but context (notes, tags) a node with its name and what it's shown as, forward links as edges, layered layout. The fallback. |
| `knowledge-graph@1` | Profile-driven nodes and edges, entering, breadcrumbs, lifted and merged edges, force-directed layout. |

Both are the `acf-graph` plugin's (`native` in its repository; its knowledge-graph profile names `knowledge-graph@1`). A profile whose render plugin is not loaded is left out (`renderer.plugin-known`); with none left the ACF opens as its text outline. Done today: profile validation, admission, default choice and the canvas (camera, picking,
realization, wgpu drawing in `gpu`, the overlay-mode surface, ADR 0004/0015) in PatchWork; scene
projection, layouts, the simulation and drawing in the `acf-graph` plugin. Third-party render plugins arrive later as native packages, sandboxed (WASM components),
never as TypeScript.

## What a renderer reads

A push or a panel reads the file **with its unapplied edits**: the person's own pending `acf` proposals, in order, over a
finished run's candidate if one is waiting on Apply ([ADR 0035](../decisions/0035-unapplied-edits-are-what-is-shown.md)).
A function, even one a renderer calls, reads the real document, so an unapplied edit reaches nothing that writes. The
renderer is told through `Push::Changed` when the picture changes.

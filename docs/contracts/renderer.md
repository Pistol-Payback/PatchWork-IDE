# Contract: Renderer (ACF render profiles)

Normative for `crates/pw-render` and `crates/pw-plugins/src/render.rs`. Ported from
Nif Kit's renderer (`docs/contracts/renderer.md`, `docs/specs/renderer-plugins.md`,
`packages/render/src/core/pluginHost.ts` in Nif Kit). The one change: the render window's input
is an **ACF** (Abstract Concept File) instead of a NIF, and the render core and plugins are
**native Rust** drawing through wgpu instead of TypeScript/WebGL2 (ADR 0004).

## Model (unchanged from Nif Kit)

| Nif Kit | PatchWork |
|---|---|
| Render window is passed a NIF | Render window is passed an ACF |
| Render **plugin** (`flat@1`, `fnv@1`): TypeScript in a closed registry, `RENDER_PLUGIN_API = 1` (moving to the master registry, ADR 0017: plugin-owned code that owns the render window and right rail) | Render plugin (`block-graph@1`, `knowledge-graph@1`): Rust types implementing `pw_render::RenderPlugin` in their plugins' own crates (the PatchWork-Plugins repository, ADR 0017), loaded as libraries with the user's consent and registered in the master registry (`pw-host`, ADR 0017) by the plugins that own them, with the file types they open; profiles find them there (`Host::render_plugin`). Each talks to the render plugin core: the core pushes (`Push`: open, changed, selection, resize, lane input — a plugin may take it), the plugin calls the core (`RenderCore`: select, open, redraw, status, report, file facts) and says what the right rail shows (`Rail`). The text viewer `text@1` is registered for every file at the lowest priority. `RENDER_PLUGIN_API = 1` |
| WebGL2 in the webview | wgpu on a native surface; WebGPU/WebGL2 when built to WASM |
| Render **profile**: id, label, plugin, options | Render profile: id, label, plugin, data-only node/edge rules |
| Declarative `renderProfile` packages merged after the built-ins | `renderer` components in plugins merged after the built-in fallback's peers |
| `admits(header, coverage)` → `full` / `none` + reason | `admits` = the ACF contains a block of a listed type (subtypes count) |
| Default: Work Space template profile, else NifSkope, else `flat` | Default: user preference if it admits, else first admitting profile (later plugins first), else `acf:block-graph` |
| Plugin failure → revert, diagnostic, `flat` fallback | Same; the generic `acf:block-graph` (the `acf` plugin in the PatchWork-Plugins repository) admits any ACF and sorts last. With no admitting profile loaded, the ACF opens as **plain text** in a code tab, with a notice naming why (ADR 0016) |
| Core owns picking and selection; shading modules do not | Rust render core owns picking (hit-test on the laid-out scene) and selection |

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

- `nodes[]`: blocks of `type` (and subtypes) drawn as `circle | box | pill | hidden`; `enter`
  is the forward link whose targets become the nodes on double-click; `related` /
  `relatedIncoming` are the outgoing / incoming link labels Block Details' Connections lists
  first (e.g. a System's Endpoints and the Stitches that join it); there is no separate related
  tab. Nothing is drawn over the graph for them. `open` names a field holding a file path:
  entering the node opens that file instead, relative to the root the block belongs to (a
  `core.acf` reference opens the ACF it names; Back at its top level returns to the file that
  opened it).
  `icon` (`box | layers`, Lucide shapes the render plugins draw) marks the node's type inside
  it: the default architecture profile gives Systems `box` and groups `layers`.
- `edges[]`: a **block edge** (`type`, `from`, `to`: one arrow per block of that type, between
  the targets of two single-target links), a **link edge** (`source`, `link`: one arrow per
  target of that link) or a **crossing edge** (`type` only, a crossing type or a type whose
  subtypes are crossings — `core.abstract` draws every crossing; each block by its own type's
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

## Scenes (`pw_render::scene`, `patchwork scene`)

The render core turns *ACF + profile + focus* into a scene; the plugin lays it out
and draws it. Rules:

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
- **Direction flow** (`pw_render::view`): small, half-transparent arrowheads slide from an edge's
  `from` end to its `to` end (for Stitches, caller → owner) between the two nodes' rims — on the
  hovered or selected edge, and on the selected System's island boundary (in the edge's colour),
  so a selected System shows what flows in and out. When edges run both ways between the same two nodes (and link) there is
  no single direction, so neither shows the flow; the static end marker stays.
- **Breadcrumb:** the focus's ancestors through `enter` links, each step the parent at whose
  level the block is drawn (owning parent first, unless a group there stands in for it).
- A profile with no node rules (the fallback) shows every block, forward links as edges.
- Layout is the plugin's (`block-graph@1`: layered by forward depth; `knowledge-graph@1`: the
  `pw_render::sim` force simulation run until it cools), so the same input always draws the
  same picture, and agents can read it with `patchwork scene`.
- **Live graph (knowledge graph):** the render window keeps the simulation running, a port of
  d3-force with Neo4j Browser's settings (velocity decay 0.4, charge −400, centre 0.03, collide
  r+25, link r+r+90). Most of the cooling is precomputed so the first frame is readable; the
  rest animates and stops when cool. **Dragging a node** pins it to the pointer and reheats the
  graph so linked nodes follow; **dropped nodes stay pinned**, per graph level, also after
  leaving and re-entering it. **R** releases the pins at this level and lays it out again.
  Dragging empty space pans. The camera fits the settled layout and holds still while nodes
  move (**F** / Home refits). In fixed layouts (`block-graph@1`) nodes can be dragged and
  pinned but nothing moves by itself.

## Rules (`patchwork plugins`, `patchwork render-profiles`)

| Rule | Statement |
|---|---|
| `renderer.valid-json` | The profile file parses against the schema. |
| `renderer.unique-id` | Qualified profile ids are unique. |
| `renderer.plugin-known` | `plugin` is a built-in render plugin of this API version. |
| `renderer.type-registered` | Every type in `admits`, `nodes`, `edges` is registered. |
| `renderer.link-declared` | `enter`, `related`, `from`, `to`, `link` name links that exist (`relatedIncoming`: some type has that link and it can target the node type). |
| `renderer.enter-is-forward` | `enter` is a forward link. |
| `renderer.edge-ends-single` | Block-edge `from`/`to` links have cardinality `one`. |
| `renderer.edge-crossing` | A crossing edge's type, or a subtype of it, is a crossing type. |
| `renderer.open-field` | `open` names a field the node type declares. |

An invalid profile is dropped with diagnostics; its plugin's blocks still load.

## Built-in render plugins

| Plugin | Draws |
|---|---|
| `block-graph@1` | Any ACF: every block a box labelled "id · type · name", forward links as edges, layered layout. The fallback. |
| `knowledge-graph@1` | Profile-driven nodes and edges, entering, breadcrumbs, lifted and merged edges, force-directed layout. |

Both are the `acf` plugin's (`acf/native` in the PatchWork-Plugins repository; `patchwork-architecture`'s knowledge-graph profile names `knowledge-graph@1`); a scene with no loaded render plugin is laid out on the core's plain grid (`pw_render::grid_layout`). Done today: profile validation, admission, default choice,
scene projection, layouts, wgpu drawing (`gpu`), hit-testing, and the Tauri child-window surface
(ADR 0004). Third-party render plugins arrive later as native packages, sandboxed (WASM components),
never as TypeScript.

# The IDE, its canvas, and the `acf` plugin (design, owner direction 2026-11-02)

Status: accepted direction; phase C1 built. Refines [acf-binary-encoding §5](acf-binary-encoding.md)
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
| **`acf` plugin** | The ACF system: the **graph engine** (scene building from an ACF and a render profile, layered and force-directed layout, the live simulation, drawing nodes, edges, labels, halos, focus and explode), the generic profiles (`block-graph`, `workspace`), the block tree's and Block Details' content, the `acf:*` functions | Its **graph API** (§5): profiles of other plugins name its render plugins; functions and overlays let other plugins add visuals |
| **Other plugins** (`patchwork-architecture`, a ZAP plugin, …) | Their block types, profiles and functions; optionally their own renderer in the canvas | The IDE's and `acf`'s APIs; the registry (functions call functions) |

The view a file opens in is chosen per file type (a default the user sets, else the load order,
later plugins winning: [plugins](../contracts/plugins.md#load-order)); right-click → Open with.

## 2. The canvas protocol (C2)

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

## 3. The panel API (C3)

The right rail and its panels (a tree view, a details view) are IDE surfaces. The renderer active
in the canvas fills them: rows for a tree (id, label, depth, badges, expandable), sections of a
details view (fields, connections, actions), each with commands back to the plugin. Rust
generates every fragment (ADR 0004): the plugin returns rows and sections, the IDE renders them
with `pw-ui`. The Concept Tree and Block Details become the `acf` plugin's content in these
surfaces; nothing in the IDE names an ACF concept.

## 4. The text viewer API (C4)

Plugins extend the IDE's text viewer: **syntax highlighting** per language (a highlighter
registered for file patterns returns spans with token kinds; the IDE maps kinds to the theme),
then decorations (gutter marks, inline hints from evidence), code actions and navigation. The
language packs (ADR 0009) are the first highlighters' natural home.

## 5. The `acf` graph API (C5)

- **Profiles name `acf`'s render plugins.** `patchwork-architecture`'s knowledge-graph profile
  names `knowledge-graph@1`, which the `acf` plugin registers: the architecture plugin brings its
  types and profile, `acf` draws them (built in C1).
- **Functions and overlays.** `acf` registers functions other plugins call (through the
  registry, so the CLI and agents can too) to add visuals to an open ACF view: highlight blocks,
  attach badges or halos, draw an overlay layer (e.g. a ZAP plugin marking Systems with alerts).
  Overlays are data the graph engine merges into its display list; they never run plugin code
  inside the canvas.

## 6. The code system stays in the IDE (later stage)

Mapping ACF claims to real code, membership, crossings, islands, isolation builds, clone and
merge, and impact are one engine in the IDE, exposed as registered functions. It works on generic
claims and crossings: block packs declare which fields claim code (`paths`) and name symbols
(`symbol`) and which links are crossings, by role, so the engine never reads a field by name
(today `pw_isolate::code` reads `paths` and `symbol` by name — a known gap). The `acf` plugin draws
what it returns; `patchwork-architecture` supplies the vocabulary.

## 7. Phases

| Phase | Delivers |
|---|---|
| **C1 Renderers into `acf`** ✅ | `acf` registers `block-graph@1` (layered) and `knowledge-graph@1` (force-directed) and owns the `block-graph` and `workspace` profiles (`acf:block-graph`, `acf:workspace`); the `block-graph` plugin retires; `patchwork-architecture` keeps its types, functions and knowledge-graph profile and no longer registers a renderer |
| **C2 Canvas protocol** | retained display lists over the ABI, IDE camera and picking; `pw_render`'s scene, view and simulation move into `acf` behind it; the text viewer on the same protocol |
| **C3 Panel API** | rail, tree and details surfaces filled by the active renderer; the Concept Tree and Block Details become `acf` content |
| **C4 Text viewer API** | highlighters, then decorations, from plugins and language packs |
| **C5 `acf` graph API** | overlay and highlight functions other plugins call; ZAP as the model client |
| **C6 Code system contract** | field and link roles for claims, symbols and crossings; `pw_isolate` type-agnostic |

Until C2, the drawing, scene building and simulation stay in `pw_render` (the IDE), and render
plugins provide layout and simulation parameters as today: C1 moves ownership of the renderers
and profiles, C2 moves their machinery.

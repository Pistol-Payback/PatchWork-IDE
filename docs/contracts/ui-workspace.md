# Contract: UI workspace

Normative for `sys.ui` (`apps/desktop`, `packages/ui`, planned). This is Nif Kit's Block Tree
workspace (`packages/ui/src/workspace.ts`; Nif Kit `docs/contracts/ui-workspace.md`,
`docs/specs/workspace-navigation-documents.md`) with an ACF where Nif Kit has a NIF. Editor
behaviour takes VS Code as the reference.

## Status

Implemented as an MVP in `apps/desktop` (state and fragments in Rust: `apps/desktop/src/session.rs`,
`crates/pw-ui`; render window: `crates/pw-render` `view` + `gpu`, drawn under the transparent
page by `apps/desktop/src/render.rs` (ADR 0015); DOM glue: `apps/desktop/dist/glue.js`). Built: header (Work Space,
tabs (Workspace, Scripts, Plugins, Settings), FPS, problems), tool rail (Explorer over the whole Work
Space with lazy folders and search, Concepts list of ACF files, block types, render profiles,
Isolation), Ctrl-click multi-selection with island boundary in the graph,
render window (knowledge graph / block graph, enter, breadcrumb, zoom, pan, fit, hover),
Concept Tree (occurrence rows, file row, Simple/Full, UniQuery search, reveal on select),
Block Details (Details, Connections, Changes, Errors, Calls, Scripts),
Settings tab (General, Work Space, Plugins, Scripts sections, [below](#settings-plugins-and-scripts-nif-kits-settings)), Plugins and Scripts tabs, right-click actions registered functions declare (Rebuild on a repository), right-click on an Explorer file (**Open with** each view that can open it, the default marked; **Always open `*.ext` with …**), the load order (drag or ↑ / ↓, later wins), status bar, code tabs (shared text editor: open, edit, save with
conflict detection; references read-only). Windows only. Not yet: ACF editing, lane divider,
custom window chrome, PatchScript, Linux/macOS surfaces, Rust/TypeScript highlighting. Self-test:
`PW_DESKTOP_SELFTEST=<dir>` (scripted walkthrough with screenshots).

## Framework

- Tauri 2 desktop shell; same UI mountable in a browser build later.
- **Icons** are Nif Kit's: inline SVG on a 24-unit grid, stroked in `currentColor` (rail and
  toolbars 20 px at 1.5, inline 14–16 px at 2), from Nif Kit's own geometry and Lucide 0.556.0
  (ISC, `docs/references/lucide-license.txt`), all in `pw_ui::icons`. Unicode glyphs are not
  used as icons (only tree chevrons and the unsaved dot, as in Nif Kit). The render window draws
  its status icons from the same Lucide paths (`triangle-alert`, `check`).
- **Native Rust first (ADR 0004).** Rust generates every HTML fragment (Concept Tree rows,
  Block Details, panes), computes filtering and layout, and draws the render window through
  wgpu. TypeScript is a thin shell: the Tauri bridge, swapping Rust-made fragments into the DOM
  with htmx 2 (no HTTP, `allowEval=false`), forwarding input events, and hosting DOM-only
  libraries. Nif Kit's TS fragment renderers are ported to Rust, not copied.
- Code tabs use Nif Kit's shared text editor (a DOM library, so it stays JavaScript) (`vendor/shared-text-editor`,
  `@mods-in-exile/text-editor`, CodeMirror 6) as a hash-checked vendor snapshot. Its
  documents read and write through the workspace store's Stitches, never the disk.
  `apps/desktop/editor/main.ts` hosts one editor per open tab and is bundled with esbuild to
  `apps/desktop/dist/editor.{js,css}` (`npm install && npm run build:editor`); the bundle is
  committed so building PatchWork needs no Node. The gate verifies the snapshot hashes.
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

- **Explorer** — the whole Work Space as a file tree, like any IDE, under its **groups** (ADR
  0016: one top-level dropdown per group, any name, in Work Space order): every root, folders first,
  lazily expanded, `.git` hidden, bounded listings. Search matches any file or folder path (build
  output folders are not searched). ACF files carry an `ACF` badge and open in the render window;
  every other file opens in a **code tab**.

## Header and Warnings (Nif Kit's workspace header and notifications)

- The header is Nif Kit's: its gradient surface, square icon buttons and the Work Space box,
  then the workspace tabs (flat, rounded on top, a cream underline and raised surface on the
  selected tab, a pill count such as Plugins `7`), then FPS and the Warnings trigger at the end.
- **Warnings** (Nif Kit `notifications.ts`): the trigger is the warning icon with a count pill,
  red when any error, yellow for warnings only. Its dropdown has a `Warnings` header with
  **Dismiss all**, then one section per source — *Plugins* (rejected packs), *Active ACF ·
  file* (document rules), *Code mapping · file* — each with **Dismiss**, each item a card with
  its severity, `subject: message` and the rule id; clicking an item selects its block. A
  dismissed section stays hidden until its content changes. **Recent errors** keeps every
  error the status line reported (newest first, at most 50) until dismissed. A section lists at
  most 100 items and counts the rest. A press outside or Escape closes it.

## Activity (Nif Kit's activity indicator)

- A thin line sweeps along the header's bottom edge while any work is in flight, with a polite
  `role="status"` naming it (Nif Kit `activityIndicator.ts`). Rust reports its own background
  work by key (`Session::begin_work` / `end_work`: *Running suites*, *Analysing code changes*);
  the page glue also shows the line while a command is still running after 150 ms. It is
  presentation only: it never schedules or cancels work. Reduced motion shows a still bar.
- The matching **activity wheel** marks a control that is working (e.g. *Running…* on the Run
  button); a large wheel is for an empty panel that is still loading.

## Context menus (Nif Kit's context menu)

Right-click opens a context menu at the pointer (Nif Kit `contextMenu.ts`: icon and label per
item, arrow keys and Home / End move, Enter runs; Escape, Tab, a press elsewhere, scrolling,
resizing or blur close it). Rust decides what each menu offers (`Session::context_menu`); the
page only places and dismisses it.

**A menu belongs to the object, not the panel.** The same file or block offers the same items
wherever it appears: the Explorer, the ACF panel, document tabs, the Concept Tree, the render
window, Block Details, Warnings. A row names its object (`pw_ui::block_link`, `block_menu`,
`file_menu`), so a panel never decides what is offered and a block needs no node on the canvas.
A context can only add to a menu, never take from it:

- **The render window** adds what acts on the level it draws: *Explode* (what it contains takes
  its place at this level, until the level changes) and *Collapse to …* (for a node shown in
  place of an exploded one).
- **A row in a Stitch direction** adds *Block / Unblock calls to …* for that one function.

What a block offers follows from what it is, never from a type name:

- **Any block**: *Select*, the actions registered functions declare on its type, and *Block /
  Unblock all callers of …* when anything crosses into it: every direction into it, so no other
  System reaches it in their isolated builds.
- **A block that can be entered** (its render profile's node rule gives it something inside): *Enter*,
  which does what double-clicking its node does, from any list and at any level. A file reference
  opens its file.
- **A block naming a symbol** (an Endpoint): *Go to Endpoint* in place of *Select*, *Open
  Definition*, *Go to Declaration* (Rust: when the public name is a re-export, its `pub use`),
  *Show Callers* and *Copy Symbol*.
- **A block of a crossing type** (a Stitch): *Show Calls* and *Block / Unblock A → B* per
  direction. Its connector is the same object, narrowed to the directions drawn. A connector
  standing for several Stitches offers only their directions.

**A file** offers *Open*, *Open with* each view that can, and *Always open `*.ext` with …*.

Directions into an External System never offer blocking. The graph is drawn under the
transparent page (ADR 0015), so menus and the Warnings panel simply draw over it; a press in the
render lane closes them like a press anywhere else.

## Opening an ACF (F1)

Opening draws the graph from the ACF alone, at once. The code it describes is mapped in the
background (the watcher thread, off the session lock) and adopted when ready, only if the same
document is still open. Until then the activity line says "Mapping code", and everything that
depends on the mapping says it is pending: an Endpoint's row reads "Mapping code…", a Stitch's or
Endpoint's Calls tab says so; nothing shows a default such as "not located" or "no calls found"
(rule 5). The pack's facts come from the Work Space's fact catalogue (ADR 0021,
[workspace-store](workspace-store.md#fact-generations-adr-0021-built-pw_indexgenerations-pw_indexquery)):
a reopen whose inputs' bytes are unchanged runs no pack, only roots whose files changed are re-cut
(decided by content digests, never length and time), and the result is published as a generation.
`patchwork check` indexes fresh.

## Hot reload

- The open ACF is polled (250 ms). An edit made elsewhere — an editor, an agent, git — is
  adopted once the file has not changed for one poll: problems and code mapping are recomputed
  (with the code facts already read), and selection, level, expansion, pins and the positions
  of nodes still on screen are kept while the layout settles around new ones.
- Text that does not parse keeps the last valid version and says so in the status bar.
- The desktop's own writes (Save session) are recorded and not read back.

## Windows (Nif Kit's tab tear-out)

- **Document tabs** (the render window's ACF and code tabs) can be dragged: past 6 px a ghost
  follows the pointer; dropping on another tab reorders (the render tab stays first); Escape,
  a cancelled pointer or a drop elsewhere inside the window cancels.
- **Tear-out:** dropping a tab outside the window opens it in a **new PatchWork window** — a
  new process on the same Work Space, as in Nif Kit (one session per window) — under the drop
  point. The ACF keeps its level and selection; a code tab keeps its unsaved text (it opens
  dirty over the file's text). The tab is captured into a ticket (`.patchwork/transfers`); the
  new window adopts it once its page is ready and writes an acknowledgement; only then does the
  source close the tab. A window that does not acknowledge within 60 s leaves the tab where it
  was. At most 16 tabs move at once.
- **Drop on another window:** every window publishes its tab strip's screen rectangle
  (`.patchwork/transfers/windows/<pid>.json`). On a drop, the OS reports the top-level window
  under the pointer: another PatchWork window's tab strip (within 12 px) receives the tab — the
  ticket is addressed to it, it adopts the tab from its inbox, comes to the front and
  acknowledges, and the source closes its tab. A drop on the source window, or elsewhere on
  another PatchWork window, does nothing; anywhere else opens a new window. An ACF dropped on a
  window replaces the ACF it shows (a window shows one ACF). Windows only: elsewhere every drop
  outside opens a new window.
- **New Window** (⧉ in the header) opens another window on the same Work Space.
- Windows stay consistent through the files: each one hot-reloads the ACF and watches the code.
- Not yet: restoring windows at restart.

## Live activity

- The desktop watches the primary root's code ([live activity](../design/live-activity.md)).
  When an edit settles — by a person, an agent or git — only the changed crates are re-read; the
  code mapping and Problems refresh, and what changed is attributed to Systems and Stitches.
- Each node that contains a touched System **bursts**: a core flash swells and sparks fly from
  its centre to its rim (0.45 s), a shock glow spreads out from the rim, and the node keeps a
  tint that fades over two minutes — violet for code changes, orange when a Stitch's own symbol
  changed shape, moved or went away.
- **Blast radius** (ADR 0012): the change then travels outward through the Systems its callers
  reach, one call step every 0.6 s: a stream of particles leaves the owner's rim and runs along
  each Stitch to its caller, shrinking and fading as it goes; on impact the caller bursts in
  turn (fainter) and the stream goes on, until the last reached Systems. The edges keep a faint
  glow. The status bar adds "could affect …".
- **Missing data** (ADR 0016): data in the open ACF that the Work Space cannot place — a
  System's code (`system.code-present`), a type no loaded plugin defines
  (`block.type-registered`), a link target, an Endpoint's function — puts a dotted yellow ring
  on the node that holds it (a Group or parent System carries it for what it contains) with a
  note under the name ("code missing", "type unknown", "3 missing"), and an **In this Work
  Space** section at the top of the block's Errors tab lists each problem with its rule.
- Run results for a System whose code changed after the run are **stale**: its status icon greys
  (`n errors · stale`), and the Errors tab and Runs panel say which Systems changed since.
- **Runs started elsewhere** (`patchwork run` from the CLI, an agent) are followed live: each run
  writes its progress lines to `.patchwork/runs/<id>/progress.log` as it goes, and the window
  (polling with the ACF, `Session::poll_runs`) shows the activity line and the log in the Runs
  panel; when `run.json` lands it adopts the run like one started in the app — halos, Errors tabs,
  "Run … finished" in the status bar. A log untouched for ten minutes without a `run.json` is a run
  that stopped; the window stops showing it.
- Block Details' **Changes** tab lists the session's changes under the selected block (newest first: change,
  item, System, location that opens the code). The status bar names the Systems that changed
  and counts changes no System owns.

## Blocking a Stitch for isolated testing

- Selecting a Stitch shows **Isolated testing** in Block Details with one **Block A → B** /
  **Unblock A → B** per direction it has (ADR 0013): "block A from calling B". It sets the
  Isolation panel session's `block` policy on that direction (key `<stitch>@<A>`; saved with the
  session; Run session saves first). One Endpoint is blocked from its row inside an opened Stitch
  in a System's Connections (hover action; key `…#<endpoint>`, overriding its direction's
  policy); an Endpoint's own Details has no blocking.
- In a session run's isolated build of A, the blocked Endpoints of B are not compiled into the
  island: a stand-in fails at once, the rest of the package builds, and tests that reach it are
  set aside (reported as "Blocked Stitch reached"), not counted as failures.
- Blocking is per direction: an isolated build is made for one System at a time from its own
  outbound directions, so blocking A → B leaves C → B (even to the same Endpoint) and B → A
  untouched. A line is red when everything it carries is blocked, and has a red arrowhead when
  only part is; a System in two groups draws its Stitches on both lifted lines.
- **Directions into an External System** take no policy but `pass`: isolated builds keep
  external packages real (E1), so Block Details shows a note instead of **Block**, the Isolation
  panel shows "External: stays real" instead of the policy control, and setting another policy
  is refused (`pw_isolate::session::external_direction`, also enforced by `session policy`).

## Groups (ADR 0011)

- Groups are pills in the knowledge graph. At their owner's level they replace the Systems they
  include, and their arrows are the Stitches crossing their edge; double-click enters a group.
  Selecting a System from the tree navigates to the level it is drawn at (its group), and Up
  and the breadcrumb follow the same parents.
- Selecting a group in the Isolation panel plans the island of its Systems; sessions and runs
  accept groups. Run halos and the Errors tab show a group's totals (each System counted once).

## Runs (ADR 0008)

- **Runs** rail panel (▶): suite toggles (Tests, Fuzz, ZAP, Faults), the scope (the selected
  Systems, or every System with code), **Run** (in the background; progress in the panel and
  status bar), and the latest run: suites with status and time, findings by severity. A
  session run also lists its islands (each crate's E1 build: passed, failed, at a stub,
  blocked), non-pass boundary policies with their tier, and its proofs with status.
- The render window draws the latest run on Systems as a **badge on the bubble's rim** (a
  status badge, like a "moodle"): a warning triangle in the app's **red** token for errors and its
  **yellow** token for warnings, a cream tick for evidence without problems; the count ("n
  errors", "n warnings") is in the icon's colour. Icons carry a soft drop shadow so they read on
  any node colour, including a selected one. Inside the bubble are the type icon (a box for a
  System, layers for a group) and the name under it. A parent
  shows its subtree's totals, so a problem is visible from the top level down. Leaf Systems
  (nothing inside) are drawn smaller than Systems and groups that contain others.
- **Errors** tab in Block Details (Systems with evidence, and Stitches with findings): status
  line, this System's statistics (pass rate with 95 % CI, run time, fuzz executions, ZAP
  alerts, fault scenarios), and every finding in the subtree with its suite, location (opens in
  a code tab) and Stitch.
- The latest run loads at start from `.patchwork/runs`.

## View Definition

- A block that names a `symbol` (a Stitch) has a **Calls** tab in Block Details, opened when
  the Stitch is selected. Each Stitch in it shows where its symbol is defined in the owner's
  code, with **View Definition**, and the lines of the caller's code that mention it (syntax
  tier: matching identifiers, not resolved calls; at most 30). Planned Stitches say so;
  unresolved ones say where they were looked for.
- The Calls tab covers the whole boundary between the two Systems: **this Stitch** (caller →
  owner), the **other Stitches in the same direction** (a boundary is often a group of
  functions), and **the other direction** (owner → caller: callbacks and mutual calls), or a
  note that no Stitch goes back.
- Every code location (definitions, references, run findings) opens the file in a code tab with
  the cursor on that line, scrolled to the middle, and reveals it in the Explorer: the Explorer
  panel opens, every folder above the file expands, and the row is selected and scrolled into
  view.

## Being shown something (built)

An agent points a person at something with `patchwork:show`: a ticket addressed to the running window, the same inbox a
moved tab uses (`pw_store::transfer`). The window opens the ACF, goes to the level, selects the blocks, says why in the
status bar, comes forward and acknowledges. A window republishes its record every second, so a killed window's stale
record stops counting after 5 seconds. With several windows on a Work Space, the one most recently heard takes it. It
changes what a person sees and writes no canonical file, so it's `intent`, and agents can use it without an edit grant.

## The Ready button (ADR 0023 decision 9, built)

A person's edits are how they talk to the AI, and only they know when a batch is finished. The header's **Ready** shows
how many pending proposals haven't been sent, and otherwise where the last request stands: Sent, Taken or Answered. Its
panel says what would go and who has the last request, and takes an optional note; **Send to the AI** records a durable
request. With a note, nothing need be pending. It follows the edits ACF, whichever process wrote it, on the window's
poll, and a poll never clears a note being typed. A failed send keeps the note and says why in the status bar.

## Influence editing (ADR 0022, built)

With influence editing on (a global preference, default on; Settings, `patchwork:preferences
influenceEdits`), the person's Save never writes the real file. A code tab's Save is diffed
against what the tab shows (the file with the person's own pending proposals laid over it), under
the file's save lock and only while the file is the one the tab opened: an edit of one of their
proposals is its new revision, returning it to the file's text withdraws it, an edit elsewhere is
a new proposal, and an edit spanning several is refused (edit one at a time). An ACF edit made
through the host's edit function is split into what lands directly (types and links declared
`direct`) and one ACF proposal. The status line says so, with the proposal's id. Opening a file
shows the person's own pending proposals as the tab's draft over the real text and counts every
pending proposal on it; other people's are marked over the text with who proposed what (a mark,
never part of the text). A Work Space whose edits ACF is missing refuses the Save
(`influence.unavailable`) rather than writing directly. Every job the desktop starts (CLI and
shell lines) carries the person as its caller with the desktop's token. The desktop's own feature
actions (isolation sessions, their policies) are not editor saves and stay direct. With the
preference off, Save writes directly, is recorded in the save log, and says when the person's own
pending proposals remain on the file.

## Code tabs (center lane)

- The center lane has a document tab strip: the **render window** tab first (labelled with the
  open ACF), then one tab per open file. Selecting a tab swaps the lane; the native render
  window hides behind code tabs and resumes when its tab returns. Opening an ACF switches back
  to the render tab; code tabs stay open.
- Opening an already-open file switches to its tab. Each tab keeps its own editor, so undo
  history and unsaved text survive switching.
- The bar above the editor shows the path and Find / Undo / Redo / Save (Ctrl+F, Ctrl+Z,
  Ctrl+Y, Ctrl+S) and the cursor position. A tab with unsaved changes shows ●.
- **Saving** goes through `pw_store::files::write_file`: exact text (line endings preserved),
  written atomically, and refused with a conflict if the file changed on disk since it was
  opened or saved. Files in reference roots open **read-only** (`REF`) and are never written.
- Closing a tab with unsaved changes asks once (status bar); closing again discards them.
  Closing the active tab activates its left neighbour, else the render window.
- Binary files, non-UTF-8 files and files over 4 MiB are refused with a message, never
  opened lossily. A binary ACF opens as its text outline (block, type, name, then its members), read-only (ADR 0019).
- Highlighting is presentation only: JSON (`.json`), HTML, Nif Script / PatchScript
  from the shared editor; over that, a plugin's **highlighter** (the text viewer API, design
  `ide-canvas-and-acf-plugin.md` §4) — a registered function declaring the file patterns it
  highlights (`FunctionDecl::highlights`, e.g. `acf-graph:highlight` for `*.acf`) — returns spans with
  kinds (`key`, `string`, `number`, `literal`, `type`, `id`, `ref`, `comment`) when a tab opens
  and after each save; the desktop converts them to editor offsets and the editor colours them
  with its theme's token classes. Everything else is plain text.
- **Concepts** — just the Work Space's ACF files, filterable, one click from the render window.
- **Block types**, **Render profiles** — as before.
- **Isolation** (ADR 0005) — the island planned from the selection: a Together / Separately
  toggle, then per island its blocks and three sections — **Inbound · entry points**,
  **Outbound · dependencies**, **Internal** — one Stitch direction per row, named the way it runs
  (`CLI → Workspace Store`, which selects the Stitch) with its policy control under it (a
  two-way Stitch is two rows).
  Sessions (ADR 0010): the ACF's sessions at the top (click to load: selection, mode, suites,
  policies); a pass / stub / block / fault control on every inbound and outbound row; **Save
  session** (writes the session and its policies into the ACF) and **Run
  session** (saves, then runs in the background; the result appears in the Runs panel, the
  halos and the Errors tab). **Detach** starts a new session from the next save.

Filtering the Explorer by the selected concept is an open design:
[`docs/design/concept-file-linking.md`](../design/concept-file-linking.md).

## Render window

On desktop the render window is drawn by wgpu on the main window's surface, under a
transparent web view (**overlay mode**, ADR 0015): the page is opaque except over the centre
lane, so HTML menus, dropdowns and tooltips draw over the graph. The page forwards input over
the lane to Rust (`render_input`: pointer, double-click, right-click, wheel, and Backspace,
Escape, Home/F, R while the lane has focus), which hit-tests and decides everything. Lists about
the selection live in Block Details, not over the graph. The WASM build works the same way
(canvas under a transparent DOM).

**Views own the rail** (ADR 0017 phase 2): every file opens in the best view registered for its
type — an ACF in its render plugin (through the profiles that admit it), anything else in the
text viewer — and the right rail belongs to the active view. The ACF views show Concept Tree over
Block Details, whose content the view fills through the panel API (phase C3: tree rows,
reveal / roots keys, Block Details' identity, fields, slots and link groups — the `acf`
plugin's); the desktop renders them with `pw-ui` and adds its own tabs and sections (Calls,
Changes, Errors, the actions, Testing). Marks other plugins put over the view (overlay layers
in `.patchwork/overlays/` beside the file, the `acf-graph` API's `acf-graph:mark`) reach it with the
overlays and are drawn by the view; the text viewer shows the file's facts (path, Work Space group and root, the System
whose code it is, size) and **Views**: chips for every view registered for the file's type, the
active one marked, another opening the file in it.

Its toolbar sits on top of it: **Back**, **Fit view**, and the render profile. Back (also
Backspace) returns to the place before the last jump — the level and the selection — as a
browser goes back: each selection that changes what is selected, each level change (Enter, a
breadcrumb, selecting a block drawn at another level) and each deselect is a jump; Ctrl-click
is not, and a place is remembered once. Each open document keeps its own history (at most 100
places); blocks removed since are dropped from a place when it is restored. Going up a level is
the breadcrumb's job. Entering a node whose profile rule has `open` (a `core.acf` reference
in the Work Space view, ADR 0018) opens that file; Back at the top of the opened document returns
to the one that opened it (reopened at its top level). The **Work Space** itself
(`patchwork.workspace.json`) opens as its view, an ACF built from the definition in memory (ADR
0018 amendment 1): its groups at the top level, the Stitches between repositories drawn between
the groups and repositories that hold their Systems. The view is read-only (saving a session
into it is refused); Open with → Text edits the file, and a changed file reloads the view.

The render window is handed an **ACF** the way Nif Kit's is handed a NIF, and draws it with a
render profile ([renderer](renderer.md)). The viewport-settings profile select lists the
profiles that admit the open ACF (shown only when two or more do); the default is the first
admitting profile, else the generic `acf-graph:block-graph`.

With the default `acf-graph:knowledge-graph` profile:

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
- **Click a Stitch** (an edge, or a row in Connections) → the Stitch block is selected. The Concept
  Tree in the right rail reveals and highlights it, and **Block Details shows the Stitch block
  in the same place Nif Kit shows a selected NIF block** (fields, links, scripts, connections).
- Double-click a System → enter it; its sub-Systems become the nodes. Breadcrumb to go up.
- Faded **outside neighbours** of an entered level are drawn at their highest abstraction
  (renderer contract). Selecting one shows **Outside this level** in Block Details:
  **Expand one level** draws its sub-Systems in its place, and on one of those **Collapse to**
  folds them back. Expansions are not persisted: changing level or profile forgets them.

**Selection (Nif Kit model).** Click selects one block; **Ctrl-click** adds or removes a block
(graph and Concept Tree). The multi-selection plans an isolation island (ADR 0005): nodes outside
it are dimmed, edges carrying **inbound** crossings (entry points) are green and **outbound**
(dependencies) red; the Information bar sums islands, inbound and outbound. Box selection in the
graph and Shift-range in the tree are not built yet.

Picking is done by the Rust render core on the laid-out scene and reported as block ids; Rust owns the selection, so the
render window, Concept Tree and Block Details always agree (Nif Kit selection rule).

## Concept Tree

Nif Kit grouped-tree rules: a file row (`patchwork.acf · 34 blocks`), the file's **legend** (its
tags, the ones in use first, each with how many blocks carry it), then one row per
*occurrence* (edge path + field + slot), bounded depth (64) and rows (2000), ancestor-path cycle
detection. **Simple** rows show type title and name (`System Block Model`); **Full** adds the id
and qualified type. Simple mode also abstracts away block types a plugin marks `concealInSimple`
(Nif Kit's `concealSupporting`): they get no row and their children take their place — so
Stitches, which sit inside both of their Systems, show only in Full mode. The selected row has a
dot. Forward links build the tree — they are *placement*, for people (ADR 0014): a System in a
Group shows under the Group, not again under its owner; back links (the `owner` slot, caller,
references) appear in Block Details. The tree scrolls to the selected row only when the
selection changes, so it can be scrolled freely while a block is selected. Search with UniQuery terms: `type:stitch name:write
cli` (same key ORed, different keys and free text ANDed), plus `tag:` (a tag's id or name;
`tag:=<id>` exactly) and `class:` (what a template classifies it as) — results are a flat list.

A row shows what it is by `Registry::label` (its template's label, else its type's title), then its
tags as chips (at most three, then `+n`), then a count of the open work on it and on what it holds,
with what's here and what's inside in its tooltip, along with what it says at a glance. A template
the registry doesn't know adds an `unresolved` chip. **Clicking a tag**, in the legend, on a row or
in Block Details, filters by it: the tree lists what carries it (narrowing a search already
typed), the graph rings it and dims the rest, and the same tag again clears it. A new file starts
unfiltered.

Chips read by what they are: a tag in its declared colour, a role-bearing tag (`planned`) hollow and
dashed with its role in the text, a template's classification square and quiet, a note's state plain,
and what can't be resolved in the warning token.

## Block Details

Nif Kit's shared inspector. Its tab row is the panel's header and stays pinned at the top
while the body scrolls (no title bar; the Concept Tree's
search row is likewise its header):

- **Calls** — a selected Stitch or Endpoint opens on it. A Stitch: per direction (`CLI → Isolation`;
  a direction with no functions is left out), each function as the shared function row
  (selects the Endpoint) with its call sites indented under it (`file:line` and the line). An
  Endpoint: one **Callers** list of every place it is called (the Stitches that reference it are in Connections), each line linking to the file at
  that line and tagged with the calling System. An Endpoint's definition is in its **Details**:
  the same row, which there opens the definition when clicked, and its `file:line`.
- **Details** (default) — the block itself: what it says at a glance (notes of kinds that `show`
  as `glance`: a Summary, an Intent) above everything; *Identity* (name, type, its *Template* with
  its label and what it classifies the block as, or *Unresolved*, id, its tags, its open work); the
  actions the app offers for it (*Isolated testing* Block / Unblock on a Stitch, *Outside this
  level* Expand / Collapse); one section per other note kind, by how the kind reads, each row its
  chips (a to-do's status, class and size), its text (selects the note), what it opens and where
  to look (`open_ref`: `root:path#anchor` or `path#anchor` opens in a code tab at the heading or the
  item; a selector naming no file, such as `rust:path`, says so), its other fields as labelled
  lines, and its links; *Fields* (declared fields, under a template's labels where it has them,
  `None` when unset, open fields after); *Slots* —
  single-target links that are set (unset ones are left out). Multi-target links are not listed
  here. *Isolated testing* on a Stitch is one row per direction (`CLI → Isolation`), its state
  (*Live*, *Blocked*, *External: stays real*) and its Block / Unblock button, then one note.
- **Connections** — every link, both ways, as Nif Kit's collapsible groups: one per outgoing
  link (*Stitches*, *Endpoints*, *Subsystems*, …), then Nif Kit's single **Referenced By** list
  of the blocks linking here, each row tagged with how it links here — the link's `incoming`
  name from its block type pack (*Parent*, *In groups*, *Owned by*), else its label. Blocks an
  outgoing group already lists (a System's Stitches, which also name it) are not repeated
  there. Each group header has a disclosure, its title, its count and, with
  more than one row, a filter (UniQuery terms, as in the Concept Tree search; only that group's
  rows are re-rendered, so the box keeps focus). Every row reads `Name · Type` with no icon (the
  name selects the block), plus the block's far ends where it has them. The render profile's
  `related` / `relatedIncoming` groups come first and start open and the others closed; a type
  the profile says nothing about (a Stitch, an Endpoint) starts with all its groups open; open / closed and filters are kept while the app runs. Links a
  plugin marks `inline` (a System's `stitches`) render like Nif Kit's Extra Data: each row
  expands in place to what matters about it. A link to crossings (a System's `stitches`) is
  split by direction into **Calling** (the Stitches this System calls through) and **Callers**
  (the Stitches others call it through); a two-way Stitch is in both. Rows have no icon and name
  only the other System (*Isolation* under the CLI's Calling, *CLI* under Isolation's Callers):
  the group already gives the direction. Opened, a row lists the functions used in that direction — under Calling the other
  System's, under Callers this System's own — each as the shared function row (its
  declaration from the language pack; selects the Endpoint), with *Planned*, *External package*
  or *Not defined* where there is no definition. Other targets show their ID and values. No nested Connections: select the Stitch for those.
  Rows carry Nif Kit-style **hover actions** (the `ban` icon in red, like Nif Kit's trash can,
  shown when the row is hovered):
  on a Stitch row it blocks that row's direction (under Calling, this System calling the other;
  under Callers, the other calling this one); on a function, just that Endpoint. A blocked row keeps its icon visible, on a red tint, and
  clicking it unblocks. Directions into an External System have no action.
  An **Endpoint** is drawn with one component wherever it is listed (a System's Endpoints, a
  Stitch's, Calling / Callers rows, Calls): its declaration — return type, name, arguments — as
  one row; clicking anywhere on it selects the Endpoint, whose Details open the definition. Empty groups are not shown at all (no empty Callers, Members, …).
- **Changes · n** — only when live activity attributes changes to the block (newest first).
- **Errors · n** — only when a run has evidence for it.
- **Scripts** — PatchScript actions tagged for the block's type (`All` alone never lists one). Run is captured on exactly that block, off the UI thread; an action with required inputs opens in the Scripts tab ([patchscript](patchscript.md#admission)).

Nothing is stacked above the tab row: actions live in Details, changes in their tab.

## Bottom panes

Under the render window (and under code tabs), resizable by its top edge (the height is
remembered per viewer): **Information** (selection summary) and **Console** (built:
`pw_ui::console`, Nif Kit's Program console). The console shows build and command output as it
comes: a background job (a context-menu action such as Rebuild, or a line typed at its prompt)
streams its stderr line by line, its stdout too when typed, and ends with its outcome
(finished, or failed with the envelope's message); notices are recorded as well. A typed line
runs in the system shell (PowerShell on Windows, `sh` elsewhere; no input, so not interactive)
from the Work Space folder, with this copy's own `patchwork` CLI first on `PATH`:
`patchwork call patchwork:rebuild`, a script such as `.\scripts\promote.ps1`, any command;
`clear` empties the console and Up/Down walk the window's history. Compiler and test errors and warnings are coloured; errors badge the tab. Rust
keeps the rows, bounded (5,000 rows, 2 MiB, 16 KiB per row; discarded rows counted), and the
page only appends new rows and drops old ones (`@console`). A job starting brings the console
forward; Ctrl+` does too. Not yet: **Impact** (`patchwork impact` for the selection, unknowns
always shown), stopping a job, PatchScript as console input, and the record agents read through
the CLI ([console](console.md), planned).

## Settings, Plugins and Scripts (Nif Kit's Settings)

Built: `apps/desktop/src/settings.rs` (views and commands), `crates/pw-ui/src/settings.rs`
(HTML). Nif Kit's Settings (`settingsWorkspace.ts`, `workspaceChrome.ts` Preferences,
`pluginManager.ts`, `loadOrderView.ts`, `scriptBrowser.ts`, `scriptConfiguration.ts`) without
NIF specifics. Every change is saved at once in this copy's data folder
([workspace-store](workspace-store.md#work-space-definition-built)); there is no Save button.

The **Settings** tab is a left-edge section navigation (General, Work Space, Plugins, Scripts;
Work Space first, as Nif Kit opens Manage Work Spaces) beside the active section's editor. The
**Plugins** and **Scripts** header tabs show the same Plugins and Scripts sections on a page of
their own.

- **General** — Density (Compact / Comfortable, applied to the whole window at once), the
  header's Warnings summary (shown / hidden; validation still runs), Autosave backups (off, or
  every 1 to 1440 minutes: each code tab with unsaved changes is copied into the data folder's
  `backups`, its newest 10 kept, never over the file and never marking it saved), and where the
  data folder is (portable, or named by `PW_DATA_DIR`). A preferences file that cannot be used
  is reported here; its defaults are shown and the next change replaces it.
- **Work Space** — the definition (with **Edit the Work Space definition**, opening its
  `patchwork.workspace.json` in a code
  tab), Open Work Space… and New Window, the recent Work Spaces (Open; Forget; a missing one is
  marked and cannot be opened), the output root (`tests`), the roots by group (role, read-only,
  missing, build recipe, own ACFs) and the repositories (version control, remote, whether
  Rebuild can build them). Roots, groups, repositories and recipes are read-only here: they are
  edited in the Work Space definition.
- **Plugins** (Nif Kit's Plugin Manager) — each installed plugin with its folder, block types,
  render profiles, views, functions and native components (state, library, short sha256). Its
  native-code consent shows as a pill (waiting, allowed, refused, not built, failed). **Allow…**
  opens a review naming each library and its hash with the warning that PatchWork cannot verify
  it; only **Allow native code** records an allow, for those exact bytes; Cancel changes
  nothing. **Deny** records a refusal. Either applies on restart. PatchWork's own built-in plugins
  are listed read-only. Then the **load order** (drag a row, or ↑ / ↓; later wins; a pending
  change offers Restart; each row shows its version, and an order [plugin info](plugins.md#plugin-info) corrected is explained in the load problems), the **plugin folders** (Add folder…, Remove, Use discovery; noted when
  `PW_PLUGIN_DIRS` overrides them) and **default views**: every file pattern a view declares,
  plus any saved one, with a select of the views that open it (or the load order's winner) and
  Clear. Load problems are listed last.
- **Scripts** — where scripts are kept (saved copies, categories), with **Open the Scripts
  tab** and **Categories from plugins**.

The **Scripts** header tab is Nif Kit's Batch workspace (`apps/desktop/src/scripts.rs`,
`crates/pw-ui/src/scripts.rs`) over PatchScript ([patchscript](patchscript.md)): the scripts
plugins ship in `scripts` components and the user's saved copies. It has its own lanes, kept
in the page (`#scripts-main`); the shared editor and the console move into them while the tab
is shown and back after (`glue.js`), so open editors, undo history and console rows survive.

- **Left: the browser** over the **Program console** (the console, with Clear output). Search
  scripts; **Filters** (plugins and Saved copies by union, affected block types by union with
  `All`, and the search, by intersection; filters never change what a script runs on); **New**
  (a saved copy from a template). **Recommended Scripts**: scripts tagged for the block types of
  the Workspace selection (matching by block type tag), or tagged `All` when nothing is
  selected; they are left out of the sections below. **All Scripts**: the user's categories
  (`pw_store::script_categories`; the plugins' packs are seeded once), then **Uncategorized**.
  Sections and categories collapse; a script in several categories shows its count; a reference
  that went away stays, marked unavailable. Right-click a script (Configure, View script, Add to
  a category, Remove from this category, Copy id), a category (Rename…, Move up / down, New
  category…, Delete category) or a section (New category…, Categories from plugins, New script).
  Naming opens a row under the toolbar. Scripts that could not be used are listed with why, including any that no longer compile when a plugin session starts ([patchscript](patchscript.md#compiled-field-bindings)), unless `hideInvalidScripts` hides them. The header's Warnings show the whole [environment validation](plugins.md#environment-validation) report.
- **Right: Batch Configuration** — the script's title, pack and scope; **Scope**: what Run
  captures (the selected blocks of the open ACF, else the open ACF, else every ACF of the
  Concepts list; a `Scope Run` script runs once) and Show selection; **Inputs**: the script's
  HTML form (sanitized, bound to the values; inputs it does not bind under Other inputs) or
  controls generated from the declared types (text, numbers, checkboxes, choices from a
  `Scope Configure` handler, lists with Add, Remove, ↑ / ↓); **Run** (named for its scope),
  **Validate**, **Reset inputs** (defaults, then the Configure handler again), View script. A run
  changes private candidates only: Batch Configuration lists each changed document with what
  changed and the ones that failed, and **Apply** admits them through their mounts (revision- and
  disk-checked, all or nothing per document) or **Discard** drops them; **Undo run** restores the
  documents an applied run wrote while they are unchanged since. One run's changes wait at a time.
- **Right: Scripts** — the script or its form (**Script** / **Form**) in the shared editor:
  read-only for a plugin's script (**Edit copy** makes a saved copy), editable for a saved copy
  (**Save**, refused when the copy changed on disk since it was read), **Validate**, **Find**,
  **Undo**, **Redo**, **Import** (a `.pws` or `.form.html` into the editor, unsaved), **Export**
  (the script and its form beside it), **Close** (refused while the copy has unsaved edits).

Lists show at most 1,000 rows and say how many they left out. Typing in a text field never
replaces the field (the script search replaces only `script-list`; other fields are kept by Rust
until their button is pressed). Not yet: Nif Kit's script drag between categories, the reference
clipboard and keyboard list navigation; Cancel during a run (runs are synchronous and bounded by
the VM's budgets); the Block Details Scripts subtab; installing plugins from a folder;
per-preference conflict checks across windows (preferences are replaced whole, last write wins;
script categories compare revisions).

# Roadmap

Each phase ends with its contracts' verification entries moved from `planned` to `passing`.

## Phase 0 — Foundations ✅ (2026-10-31)

- Repo, docs, contracts, schemas, skills.
- `pw-core`: plugin-driven block type registry, ACF files and their rules, `core.*` types,
  System/Stitch checker. `pw-plugins`: manifest loading, block type packs, per-plugin diagnostics.
- Default plugins: architecture, code, flow, evidence, distributed. Example AWS user plugin.
- ACF (Abstract Concept File) format; render profiles as plugin components with Rust-side
  validation, admission and default choice; `knowledge-graph` profile for Systems/Stitches.
- `pw-render`: scene projection (entering, lifting, merging) and layouts for the two
  built-in render plugins.
- CLI: `check`, `schema`, `systems`, `stitches`, `plugins`, `blocks`, `validate`, `render-profiles`, `scene`.
- Lean model of the System graph with preservation theorems; Bend reach kernel.
- PatchWork's own System tree as an ACF (`architecture/patchwork.acf`), checked on every run.

## Phase 1 — Workspace store (`pw-store`)

- Port Nif Kit Work Spaces: named sets of folder roots from anywhere on disk.
- Revisioned source store (storage not decided; ADR 0021 withdrew SQLite as the fact store),
  BLAKE3 blobs, revisions, optimistic concurrency.
- `patchwork build / read / write / sync / publish`.
- Lean `Store.lean`: `write_atomic`, conflict rule. Concurrency fuzz test.

## Phase 2 — Code graph (`pw-index`)

- Tree-sitter frontends (Rust, TypeScript first), SCIP import.
- Symbols, call sites, derived Stitches (`stitch.undeclared` / `stitch.unused`).
- `patchwork callers / query`; revision stamping.
- Port Nif Kit `traversal.rs` bounded walks over the plugin registry (edge sets by link kind).
- Indexers emit `code.*` / `flow.*` blocks; language packs extend `code.*`.

## Phase 3 — Impact engine (`pw-impact`)

- ✅ Potential reach, `patchwork impact <symbol | file:line | --diff>` (ADR 0012), with unknowns
  always listed; blast radius in the desktop's live activity.
- ✅ Lean `Lift.lean` (`liftStitch_hidden`, `liftStitch_drawn`).
- Coverage/trace ingest as Evidence; observed reach per workload; Bend kernels for sampling;
  criticality in contracts.
- **Blast radius is incomplete and depends on a finished language pack** that fully defines the
  primitives of each language in use ([where it stands](design/blast-radius-precision.md#where-it-stands)).
- A more representative blast radius ([design](design/blast-radius-precision.md), from dogfooding
  `impact --diff` on 2026-11-01): list every changed item and file (unknown languages by
  ownership), cross-language bindings (Tauri commands, `data-cmd`, routes, env vars), data
  readers for packs and ACFs, edge kinds, reverse proof obligations; then the Rust `symbols` and
  `flow` tiers and observed reach. Benchmark: `impact --diff 9911f02~1` at `f79e487`.

## Phase 4 — PatchScript and plugins

- The master registry ([ADR 0017](decisions/0017-master-registry.md),
  [design](design/master-registry.md)): ✅ registry in process with `patchwork functions` /
  `patchwork call` (`crates/pw-host`); ✅ views by file type, the render plugin core and the rail
  owned by the active view; ✅ native loading with exact-byte admission and the SDK (3a); ✅ block-graph and knowledge-graph as libraries in the plugins repository (3b); ✅ the default plugins are real plugins: PatchWork's production code never links them, the plugins repository has its own gate (3c); next: render plugins own the right rail (text viewer by default); native loading
  with a whitelist and consent, block-graph and knowledge-graph moving into their plugin
  folders as libraries; PatchScript resolving calls through the registry; events.

- ✅ Nif Script's parser, compiler and VM ported to `.pws` (`crates/pw-script`) with registry-driven
  types (`this.Is`, `Incoming`), read-only registered-function calls, Configure handlers and HTML
  forms; ✅ plugin `scripts` components validated and run (the Scripts tab, `patchwork:script_run`);
  the first scripts plugin, `patchwork-default-scripts`, in the plugins repository. ✅ Scopes as
  jobs on one bounded scheduler, `execute: true` with consent by bytes, the structured console and
  one outcome (ADR 0025), desktop runs off the UI thread with Cancel, the Block Details Scripts
  subtab, events with script handlers (`core:selection.changed`, `core:script.finished`). What's left
  against Nif Script is [the parity audit](design/patchscript-parity-audit.md). Next: `MoveTo` /
  `Source` / `Patch` / `impact()` once code blocks exist (Phase 3).
- Accepted, not yet implemented (owner, 2026-11-05):
  [direct fields and nullable values](contracts/patchscript.md#direct-fields-and-nullable-values-accepted-not-yet-implemented)
  (`Has`/`Get`/`Set`, dot shorthand, `T?`, `null`, `??`, explicit presence checks and narrowing), braced `if`, compiler
  name lookup and typed offset bindings, and a block type hash header validated when a
  plugin session starts, with layouts pinned for execution (ADR 0030 amendment). See known gaps below.
- Otherwise proposed, for review: [PatchScript over delivered ACFs](design/patchscript-acf-runtime.md):
  the scope check and candidate-consistent reads first (S0), trait-style indexed field accessors
  typed by the registry (S1), one core traversal (S2), field roles in the descriptor identity
  (S3), compact blocks and selective reads (S4), islands as a run step
  whose ACF records the mapping (S5, S6), versioned resources, regions and capabilities (S7).
  The ACF functions move from the `acf-graph` plugin into the IDE (same `acf:*` names). Binary is for
  speed and size; a whole Work Space in one ACF, with expandable externals, AI semantic groups
  and render plugins that choose their traversal; ACFs composed of ACFs, each with its own
  plugins and renderer, references that open the other file, and reference conflicts as
  warnings (§14).
  ✅ C0 first slice: unresolved references are unknowns at the caller's System in `check`,
  `session plan` and session runs; by-name method matches are `unverified`. ✅ C0 second slice:
  calls a Stitch covers without an Endpoint are reported (`endpointMissing`), islands list the
  boundary calls an E1 facade withholds (`undeclaredCalls`), and pack limits reach `check` and
  islands (`packLimits`). ✅ C0 third slice: `stitch.endpoint-missing` is a violation for calls,
  against a shrink-only identity baseline beside the ACF (PatchWork: 241 calls to 108 functions);
  islands distinguish undeclared outbound references from outside callers; pack limits carry a
  file, crate or inventory scope. The baseline is gated on the pack's facts and limits (a pack
  that saw less never turns it stale), and writing it cannot grow it silently. ✅ Dangling
  references (broken only in a crate indexed completely), references outside functions and into
  unowned files kept, and `check --require-pack` in the gate. ✅ Selectors binding several items and shared paths reported, unresolvable
  `pub use` unresolved, the baseline's notes in the desktop's Warnings. ✅ Owners required in island closure (with
  its Lean theorem), unclaimed Systems, Runs remembering bindings, the envelope schema validated
  against real envelopes. ✅ Function values and foreign macros need an Endpoint;
  pack limits are structured in the protocol; one fixture through `check`, `session plan` and
  `session run`. ✅ Nearby Stitches named instead of "no Stitch"; Stitches whose Endpoints are all
  methods listed as unverifiable at the syntax tier. **C0 is done**; the 92 unknown dangling
  references and method Endpoints carry over to the Rust pack's semantic tier. ✅ S4a: validation
  linear in blocks and links, frozen keys a set, mounts cached per session, fewer document copies,
  synthetic fixtures with a byte-pinned binary, and a release benchmark (`scripts/bench.ps1`).
  ✅ S0: runs hold a write authority (scalar edits by default, structural with `structural: true`,
  an empty selection stays empty), registered functions read the run's candidate at its edit
  generation, a change after an incomplete read is refused, and each file is admitted in one step
  with problems compared by identity.
  ✅ W1: one Work Space ACF across both repositories, root-qualified System paths, every primary
  root indexed together, cross-repository calls checked against Stitches and Endpoints; after
  Astra's and Fable's reviews, crates in two roots left unbound and any ACF mapping the roots its
  claims name. ✅ H1: one session owner; the `acf:*` foundation functions are the IDE's (no
  native plugin needed), the CLI forwards to them, and scripts read and admit through the same
  session, completing S0. ✅ L1: a change log beside each ACF. ✅ H3, first part: each ACF keeps
  its own binding history. ✅ P1: saves without races. ✅ M1: `acf:move` / `acf:copy` carrying an
  ACF's change log, baseline and history. Next: the declared scope (H3), then A1, I1, D1; H2 (the Work Space view as a script; view types a data pack), H3 (many
  contextual ACFs), H4 (packs behind one interface), H5 (capabilities per input).
  Proposed: **Threads** (run-time connections: API calls, queues, remote data; cut by E2/E3,
  never E1) and **link states** (intact, broken, probably moved, unknown, stale) drawn as an overlay
  layer by every renderer (§15, §16).
  Cross-plugin interactions by an accept whitelist, undeclared ones reported as conflicts (§13).
  Reviewed twice by Astra and by Fable; first the built code system's honesty gaps (C0) and the
  model's costs on today's format (S4a); S4 is measured against the budgets. Island boundaries are
  each language pack's answer (`analyze-boundary`, `verify-boundary`:
  [language-packs §8](design/language-packs.md)); a pack offers a qualified Clone only once its Law is
  proven (in Bend 2 or Lean, its choice) and it passes fidelity and clone/build/test qualification
  (§9, [ADR 0020](decisions/0020-pack-laws.md), proposed); otherwise its clones are advisory. Rust
  first: Lean, crate granularity, gate 2 with the semantic tier.
- Native packages (analyzers, evidence sources, graph renderers).

## Phase 5 — Desktop UI

- ✅ Spike (Windows): wgpu + Tauri works as overlay and as a Rust-owned child window (results
  in ADR 0004). The child window came first; the desktop moved to **overlay mode** (ADR 0015)
  so HTML menus and panels draw over the graph. Still to try: Linux (X11/Wayland) and macOS
  transparency, DPI ≠ 1, input-to-photon latency through the page; replacing Tauri with our
  own host is the fallback if overlay mode fails there.
- ✅ Overlap removal, repulsion range and gravity in the force layout.
- Layout at scale: Barnes–Hut force layout off the UI path, incremental (1500 nodes take ~550 ms).
- Text rendering in wgpu: ✅ node labels; edge labels and tooltips next.
- ✅ wgpu drawing, labels (`wgpu_text`), hit-testing, zoom/pan for `block-graph@1` / `knowledge-graph@1`.
- ✅ Desktop MVP (`apps/desktop`): Nif Kit lane layout over ACF files; Concept Tree, Block Details,
  explorer, render profiles, Plugins/Settings pages; Windows.
- ✅ Panels as Rust HTML (`pw-ui`). Next: Nif Kit's lane divider, custom window chrome,
  document rail/tabs, code tabs on the shared text editor, editing through the workspace store.
- Tauri shell with Nif Kit lane layout; Concept Tree, render window, Block Details; code tabs on
  Nif Kit's shared text editor over the workspace store.

## Phase 6 — Agents at scale

- Resident query daemon (optional), MCP bridge, demand-driven CFG/data flow, contract-driven
  test selection. ✅ First cut: `impact:tests` selects from Stitch Endpoints and `code.test` items
  ([cross-repo-testing](design/cross-repo-testing.md#test-selection)); contracts don't steer it yet, and
  it's as complete as the language pack beneath it.

## Open designs

- [A Work Space root, its local version control and a resident service](decisions/0028-work-space-root-and-resident-service.md) (ADR 0028, accepted direction, not built): a Work Space root, `.patchwork` as its local version control, and one resident service
- [Derived code structure](decisions/0024-code-structure-is-derived.md) (ADR 0024, accepted direction, not
  built): the ACF is largely a database of the code. Language plugins derive code structure as templates over
  shared shapes, Endpoints are derived from observed calls, and only intent is authored, with the Stitch as
  the rule `check` compares crossings against.
- [Influence edits](decisions/0022-influence-edits.md) (ADR 0022, ✅ built; what remains is under
  *Deferred design gaps*): with influence editing on (a global preference), Save in the UI records a
  pending edit the AI reads, comments on and queries; Apply writes it to the real documents,
  warning about code-mapping breaks for ACF edits; pending edits are blocks in the Work Space's
  edits ACF, anchored by hashes, decided on by the AI before it touches that code, travel with the
  Work Space, and never feed builds or the fact catalogue; Lean models it.

- [Binary ACF](design/acf-binary-encoding.md) (agreed direction, reviewed by Astra; ADR 0019 in
  E0): an ACF is a NIF-style binary file, as Nif Kit moved to, and never a JSON file: block types as a `u64`
  (plugin index, permanent type number) in a type table with effective descriptors, plugin and
  string tables in the header, positional links with permanent keys on every authored block;
  read-only views and mounted sessions (Nif Kit's `DocumentSession`), JSON as lossless
  import/export, typed diff and three-way merge by key, CLI exploration; one ACF per repository;
  every ACF binary (2026-11-05); then PatchScript and code as blocks. ✅ E0 (ADR 0019, contract, ledgers), E1 (codec), E2 (mounted sessions, the `acf-graph` plugin's registered functions).

- [The IDE, its canvas, and the `acf-graph` plugin](design/ide-canvas-and-acf-plugin.md) (accepted
  direction): PatchWork is the IDE (layout, canvas slot, text viewer, code system); the ACF
  system is the `acf-graph` plugin's (graph engine, block tree and details content, functions, a graph
  API for other plugins). ✅ C1 (the graph renderers and generic profiles moved into `acf`;
  `block-graph` retired); ✅ C2 (canvas protocol: retained display lists, the graph engine in
  `acf`); ✅ C3 (panel API: the Concept Tree and Block Details are `acf` content); ✅ C4
  highlighters (`acf-graph:highlight`); ✅ C5 marks (`acf-graph:mark` over overlay layers); ✅ C6 code-system
  field roles (`code`, `symbol`, `packages`, `lifecycle`, `contracts`). ACF readers stay independent of the Work Space: it writes its view as an ACF
  (`.patchwork/workspace.view.acf`).

- [Console and process logs](contracts/console.md) (planned contract): every process run through
  PatchWork (builds, scripts, dev servers) recorded under `.patchwork/console/` with redaction and
  bounds, and readable, followable and controllable through registered functions
  (`console:list/read/follow/run/input/stop`). ✅ K1 logs on disk and the read functions; K2
  control, K3 interactive terminal, K4 attribution.

- [Clone, merge, build and launch](design/clone-merge-build.md) (accepted direction, ADR 0018):
  the Work Space as an ACF; clone selected Systems to a root with its own history and exact-byte
  provenance `(sha256, byteLength)`; merge back with a preview (item conflicts, new crossings,
  stale evidence), never rebase; multi-root builds and launch as Runs. History is Jujutsu now and
  Modfolio's Source system (JJ-first) later; PatchWork builds no version control. Phases W1a–W1d
  ✅ (repos, groups, lazily loaded ACF mounts, Stitches between repositories, the Work Space in
  the render window; amendment 1 ✅: the definition is the config file
  `patchwork.workspace.json`, the Stitches an ACF it names, the Work Space ACF a view built from
  it; the retired `patchwork.workspace.acf` still loads, reported, and its reader is removed one
  release later), V1,
  C1–C2, M1–M2, B1–B2, L1, R1. B1/B2/L1 first cut ✅: right-click Rebuild / Launch on repositories by
  their `build` recipes, versioned builds installed as New (PatchWork's own New/Base iteration
  is scripts, not product); known gaps: context-menu
  actions do not cross the native plugin ABI, builds are not Runs yet, a launched copy cannot be
  stopped from the IDE.

- [Language packs](design/language-packs.md) (accepted, ADR 0006): per-language *cut*, *build* and *flow*
  behind one plugin protocol wrapping tree-sitter, SCIP indexers, Charon, Clang, Joern. Phases L1–L6.
- [Isolated verification](design/isolated-verification.md) (accepted, ADR 0005; V1 ✅ selection & boundary, V2 ✅ sessions as ACF, V3 ✅ session runs and proofs (ADR 0010), V4 PatchScript next): select Systems, set
  Stitch policies (block/stub/fault/observe), run tests, fuzzers, scanners, scripts and Lean
  proofs against the isolated island; plugins adapt third-party tools. Phases V1–V9 inside.
- [Verified optimization](design/verified-optimization.md) (proposed): replace a System's
  implementation with a compacted one proven to refine a Lean model of its boundary behaviour;
  fuzzing (plain and structured templates) recovers the specification and checks the model's
  assumptions, benchmarks show the gain.
- [Code identity and externals](design/code-identity-and-externals.md) (proposed; X1 manifest
  externals ✅): external Systems and evidence tiers (manifest, FFI, dynamic, memory) so every
  interaction with code outside the Work Space is visible; identity derived from code (SCIP
  monikers + fingerprints, optional in-file pins); `patchwork map` drafts an ACF without
  overwriting curation.
- [System–code mapping research](references/system-code-mapping-research.md): precedents
  (Reflexion Models, Sonargraph, Bazel/Pants, Glean/Salsa, Frama-C slicing); keep ownership,
  build requirements and execution boundary distinct; persistent identity apart from symbol
  bindings; per-plugin capability qualification with adversarial fixtures.
- Windows: tab tear-out into a new window (Nif Kit's process-per-window model), dropping a tab
  onto another window's tabs, and New Window ✅; restoring windows at restart is not built.
- [Live activity](design/live-activity.md) (accepted; A1 hot reload, A2 `acf set/remove`, A3
  watch + incremental re-cut + diff + attribution, A4 pulses and Changes, A5 stale evidence ✅):
  A6 in part (other languages at file level, cached build units); per-file cuts not built. The watcher polls; OS
  notifications and an overflow path for huge batches are not built.
- [Concepts ↔ files in the Explorer](design/concept-file-linking.md): selecting a concept filters or
  highlights the files it covers (and the reverse). Needs the workspace store and indexer first.

## What's left, by System

The specs say what is required; the Work Space ACF says where each System stands against them. Don't
keep a list here: ask it. `acf:tags` gives this repository's tags, and
`architecture:status` (filter by `tag`, `class` or `system`) gives open to-dos, with
document freshness, evidence and conformance reported separately. To-dos start from the six-area audit
of 2026-11-03; `draft` ones are unverified and say what would verify them.

## Deferred design gaps

Deliberately not being worked on now (owner, 2026-11-03): the IDE and its plugin architecture come
first. Each is a known hole, not a surprise; pick one up when something needs it.

**Influence edits (ADR 0022).**
- D3's four-class discovery of inputs (proposed).
- MCP notifications of new proposals.
- An agent's identity is declared: it attributes, and only a person's grant lets it Apply.
- The hook does not see shell commands; the ACF skill states the rule.
- ACF admission reads the edits ACF inside the target's session, not under the edits ACF's lock: a
  proposal another process records between that read and the save is not seen by that write.
- Lean models the Apply protocol, admission and dependencies. D12's split, outside-write detection
  and block type pack checks are tested in Rust, not modelled.
- A person's own overlapping proposals are not composed in a tab; they are counted.

**Notes (N1) and tags (T1).** Built for what ADR 0022 needs, not in full.
- `basis`, and setting a note `stale` when its basis no longer matches (needs I1).
- Rekeying notes with their owner (`acf:rekey`, with D1).
- Tag `deprecated` and `legacy` roles, which §14b gives meaning in `check`: only `planned` has one.
- Overlay layers by tag.

## Known gaps

- **Hashes, compatibility and spill (ADR 0030 amendment): accepted, not built.** Any descriptor difference freezes a type today, so added optional members need their own path and `encoding.type-grown`.
  Named reads already convert an integer in a `float` field, but compiled access doesn't exist, and `script.int-range` and `script.invalid-value` don't either.
  `Mount::open` still requires exact bytes: fidelity is semantic, and the header's encoder revision and its golden tests aren't built. Consent still reloads plugins in place: it should apply on restart.
  Templates have no `show`, and `architecture.todo`, `spec` and `assessment` must declare `core.note`'s fields themselves when `extends` goes.
  Freezing still follows any descriptor difference: only what changes how a block reads should, with `encoding.type-revised`. Descriptors don't sort tags and targets, and `ordering` has no pack field.
  Order of work: typed script writes need row candidates, so overlays come before compiled bindings.
- **Review fixes (ADR 0030, 0031): accepted, not built.** The compiler still narrows on `Is("t")` (`where` included), with no `Type` narrowing, and bindings don't exist to carry hashes. Grown types, `encoding.open-field-claimed` and
  `encoding.open-field-conflict` aren't built. Common members have no reserved identity, descriptors still list them, and `memberIndex` starts at 0 for a type's own members, which is a format change.
- **Layout name lists (ADR 0030 amendment): accepted, not built.** `MemberSlot` still owns `name` and `declaring_plugin` as strings and `BlockLayout::slot` compares text. There's no `names` list, `doc_names` or
  `doc_labels`, and template labels are the registry's `BTreeMap` of text.
- **Flat block types (ADR 0031): accepted, not built.** The registry, packs, block-pack schema and code still have `extends`, ancestry and `is_a`. To do: remove `extends`
  and the descriptor's `ancestors` and `lineage` (`descriptorEncodingVersion` 4, which adds block type tags); add `tags` to `BlockTypeDecl`, so any type can carry them;
  make `children`, `references`, `notes` and `tags` common members of every layout; make link targets, `Is`, render profiles and `accepts` match type tags (54 production `is_a`
  calls); turn `core.summary`, `core.intent`, `core.reason` and `aws.api-route` into templates and the other 15 extending types flat, tagged types. `place_prefix` then covers the common
  members. Whether `code.callable`, `code.reexport` and `code.impl` stay types is the `code` pack's decision.
- **PatchScript named fields and nullability (owner, 2026-11-05; ADR 0030 amendment).** The
  [accepted contract](contracts/patchscript.md#direct-fields-and-nullable-values-accepted-not-yet-implemented)
  has no Rust implementation or Lean model yet: direct field reads/assignments, `T?`, `null`,
  lazy `??`, braced `if`, explicit `Has`/null presence checks, bool-only conditions, and sound
  narrowing with alias/write/call invalidation need parser, type checker, VM, access analysis
  and diagnostics work. Dot reads/assignments and no-index `Get`/`Set` must share semantics
  (whole-field/list operations, nullable optional reads); explicit indexed access stays checked.
  Required fields must never silently default; malformed spill values
  must remain diagnosable. Named accessors exist, but script candidates still use field maps.
  The compiler's plugin session pool and typed row bindings are pending.
  The compiled script header, `script-cache/`, `script.type-is-template`, `B.Unresolved`, [environment validation](contracts/plugins.md#environment-validation) with `patchwork:environment`, `hideInvalidScripts`, `script.frozen-type` and
  run-pinned layouts remain to implement and verify.
  `Layout.lean` still states parent-first layouts and `place_prefix` over subtypes, and the plugin info pass has no Lean model yet.
  Plugin info (ADR 0032) isn't built, and its lists need a new ABI version: `PluginInfo` has only id, version and API, with `version` a string; manifests have no `info`; `Host::load` queries and loads one plugin at a time; and packs are read before any query. Scripts load lazily. Dynamic/frozen records
  need concrete-layout bindings, including presence locations.
  Tests and a Lean model must cover null/empty/zero/false distinctions, narrowing, skipped
  releases and stale-binding rejection. This spec update changes no runtime
  behavior and implements no new encoding.

- **The Work Space has no ACFs right now (owner, 2026-11-05).** `architecture/workspace.acf`, its edits ACF and `examples/aws-shop.acf` were deleted to be rebuilt in the
  new format. Until then `patchwork check`, both gates and every test that reads them fail: `pw-host`, `pw-isolate`, `pw-index`, `pw-run`, `pw-serve`, `pw-store`, `pw-ui`,
  the CLI, the desktop and both plugins' tests use the real files. `tests/fixtures/acf/synthetic-300.acf` stays: it is `pw_core::synthetic`'s byte-pinned output.
- **Binary ACF tooling (ADR 0019).** Every ACF is binary and nothing stores JSON. A fact segment written with another descriptor version is refused, not re-cut:
  clear `.patchwork/facts` after a format change. A code tab shows a binary ACF's text outline, read-only
  (`edit::outline`). Until `acf:diff` and the merge driver exist (D1), an ACF diff is
  unreadable in git and a concurrent edit is a whole-file conflict. `patchwork.workspace.acf`'s retired reader (W1a) is still in `pw_store::workspace`.
- **Blocks as structs (ADR 0030): what's left.** `Mount`, `View` and every reader hold a `Document`, read through `BlockRef`. `ConceptFile` stays as the draft: edits and
  `acf:*` writes, PatchScript candidates (`pw_script::document`, values still `serde_json`), influence proposals, mount composition (`validate_mounted`), the fact
  store's codec and `encode` itself. So each edit lays the whole document out again, and a save goes through a draft: overlay candidates and direct row encoding
  are not built. `decode` also builds a draft first. Field and link lookup by name scans a layout's slots comparing text; handle compares come with the name lists, and an ID map only if a large layout measures slow. Reading is slower than the JSON model it replaced until that and the allocation in `links_of` / `fields_of` go: at 5k blocks validate is 11.8 ms against 4.6, a mount 16.7 against 12, a one-field edit 15.8 against 10 (`scripts/bench`, one machine). `encoding::encode` rebuilds the
  string table on every save, so a save still compacts. Bytes values (wire tag 7) decode to an array and nothing encodes them. A plugin reads rows through `RowSlot`
  only, and `acf-graph` decodes the file itself, so it doesn't see a run's candidate. Lean: `Layout.lean` covers offsets and interning, not spill or fidelity.
- The code levels ([renderer](contracts/renderer.md#the-code-levels)): `Lift.lean` models a Stitch lifted through the owning tree, and a
  code level's edges lift through items the same way, with no model of their own. Reading a System's code blocks the view; a shape draws
  the same, so a struct and a function differ by their chip alone; a reference out of the System isn't drawn; a leaf System reads as a
  container, so an outside one offers an Expand that shows nothing more.
- Island trees (ADR 0026, step 2): a tree is plain git rather than `sys.vcs`, holds whole files (no item cuts), and doesn't carry pending
  influence proposals yet (step 3). Nothing locks a file: a mark is a record until the grant and landing exist. `patchwork check` inside
  a tree reports what's past its edge, by design, so a tree has no clean check of its own. `capture` serves trees only: Runs still take the
  snapshot after their suites, and read an unreadable file as empty (`sys.run.todo.snapshot-after-execution`, ADR 0025's step 3). A
  reused capture folder doesn't remove a file that's gone, which that step needs. A test reading files at run time from outside its package
fails in a tree (10 of `acf`'s 38 unit tests), and the closure can't see that. `git` runs from `pw-run` for now, as `revision` does.
- One repository per plugin (ADR 0027): the Work Space's gate is still `scripts/plugins-gate`, not a script over
  registered functions (ADR 0025), and the Work Space definition and reference list in the app's data folder have no git history. The
  shell `build.sh` scripts of `acf` and `patchwork-architecture` copy a Linux or macOS library, so `plugins-gate.sh`
  over every root runs only there; Windows uses `plugins-gate.ps1`.
- Templates (ADR 0024): the `template.*` and `ledger.template-kept` rules, `block.template-base` and the
  unresolved classification are Rust checks only (no Lean model of the registry, like the ledger). The pack's
  total classification is tested against the grammar and an independent walk (`patchwork-rust/native/src/primitives.rs`),
  not proved: ADR 0020's Law is still proposed. `pw_isolate::code`'s no-pack fallback still reads `Cargo.toml`
  and finds Rust definitions by keyword, and `cargo:` names an external package there: language knowledge left
  in a core crate.
- Presentation (`pw_core::present`, `show`, `present`): `type.show-note`, `field.present-type` and
  `renderer.hidden-reason` are Rust checks only, and how a block reads has no Lean model: it decides what's shown,
  never what a check does. The app has one theme, so chips are checked against it alone. A selector like `rust:path`
  opens nothing yet (`open_ref` says it names no file).
- Field roles (C6): `type.field-role-unique` and `field.role-type` are Rust checks only (no
  Lean model of the registry). Isolation sessions (`pw_isolate::session`) still name the
  testing plugin's `testing.session` / `testing.stitch-policy` types and their members by name
  (AGENTS rule 2); they need type and member roles of their own.
- Canvas protocol (design `ide-canvas-and-acf-plugin.md`, C2): no Lean model. Its bounds
  (refused whole past `MAX_ANCHORS` / `MAX_ITEMS` / `MAX_GROUPS` / `MAX_TEXT_BYTES`), the wire
  format and picking are checked by `pw_render::canvas`'s tests and the native probe's round
  trip; the graph engine's projection rule keeps its Lean model (`Lift.lean`), whose Rust mirror
  moved to the `acf-graph` plugin. The rail's tree and details content is the renderer's (C3), but the
  desktop still reads the open ACF for its own sections (calls, runs, changes), context menus
  and Back, and what the view shows from `ViewInfo`; the panel API, highlighters (C4) and
  overlay layers (C5) have no Lean model either (bounded and tested in Rust); the core's overlays (run status, stale evidence, blocked
  crossings, missing data, the island, activity) are ACF-agnostic per-id data, computed by the
  IDE's code system, which reads fields by role (C6). A plugin
  that exceeds a frame budget is not yet reported (only a refused update is).

- The fact catalogue (ADR 0021) names the cargo it runs (the one on PATH) without its version
  and resolves no features (`cargo metadata --no-deps`): a cargo upgrade does not re-cut. Its Lean
  model (`Facts.lean`) covers publication, crashes and retirement over sets of files, not the
  file-system's ordering or the lock protocol itself (tested in Rust, with a child-process crash
  matrix).
- ADR 0022's and N1's and T1's remaining gaps: see *Deferred design gaps*.
- ADR 0021, from Astra's review: no retained snapshot handle yet (a cursor lives as long as its
  generation is retained); the decoded-segment cache clones facts and is bounded by encoded, not
  decoded, bytes, and supports expand into duplicate rows; refresh, publication and retirement
  happen inside reads (`derive`) rather than as separate capabilities; compaction is withdrawn
  until facts carry their unit's support; the Lean model (`Facts.lean`) has no base check or unit
  ownership; inputs are bracketed by digests, not snapshotted for the pack (A to B to A is
  missed); the crash matrix covers a killed process, not power loss.
- ADR 0021 step 4: selective reads of fact segments are not built (measured not needed: a CLI
  process decodes whole segments in about 260 ms for this Work Space, a resident process keeps
  them decoded); they need per-type record checksums to verify a partial read. The MCP adapter
  serves `initialize`, `tools/list`, `tools/call` and `ping` over stdio only (no resources,
  progress or HTTP transport).
- ADR 0021: `patchwork check` records no resolution in the catalogue (it cuts fresh; the desktop
  records one). Render plugins do not filter predicate blocks themselves: claims files cannot hold them
  (`block.predicate-authored`) and segments live under `.patchwork/`, which the Explorer skips.
- One Work Space ACF (W1, ADR 0018 amendment 2) has no Lean model of its own: root-qualified
  paths and joined facts are checked by Rust tests and `patchwork check`. `impact --diff` covers
  only the home root, and an isolated build (E1) another root's crate only through `impact:tests`,
  which names the root; incremental re-cuts re-cut each changed root on its own.
- PatchScript write authority and admission (S0) have no Lean model: the scope check on a
  candidate's delta (`pw_host::scripts::scope_violations`), problem identity
  (`pw_script::vm::problem_identities`) and `Mount::admit` are checked by Rust tests only.
  `proofs/PatchWorkProofs/Script.lean` models job isolation and outcome merging, not the scheduler's dispatch: that
  results don't depend on timing is checked by Rust tests across worker counts. Read
  dependencies record registered calls and their completeness, not yet the mounts, registry,
  indexes or shared acceptances a run consulted; native plugin functions read files themselves
  and do not see the candidate.

- Permanent numbers and allocation ledgers (ADR 0019, E0) have no Lean model; the rules are
  checked by `pw_core::ledger` and its tests. The binary encoding itself (E1) is a contract only.
- `workspace.definition` (ADR 0018 amendment 1) has no Lean model: the config loader, its bounds
  and the synthesized view are checked by Rust tests and `patchwork check` only (the mount rule
  the view's Stitches use is `Mount.lean`, unchanged). `workspace.crossing-declared` (W1c) works at
  crate level from Cargo manifests; which items cross is not checked across repositories (a
  cross-repository Stitch's Endpoints are not matched against the caller's calls, unlike
  `endpoint.symbol-called` inside one repository).

- Rust pack (ADR 0009): syntax tier only — method calls, glob imports, trait dispatch and macro
  output unresolved; no feature unification; E1 cannot substitute methods or isolate binaries;
  split/merge lineage not detected; no Lean model of item ownership. See
  `patchwork-rust/QUALIFICATION.md`.

- Runs (ADR 0008): fuzzing is not coverage-guided; fault points exist only in `serve`; test
  results are attributed per crate, not per Stitch; ZAP scans only `serve`. Session runs
  (ADR 0010) stub outbound Stitches at E1 only (functions, not methods); inbound policies are
  advisory; `fault` acts as `pass` in E1 builds; runs are stored as `run.json`; the proofs suite checks that a theorem builds and is declared, not
  that the model matches the code. Bend numbers are
  24-bit, so the roll-up carries counts, not execution totals.

- Code membership (`system.code-owned`, `system.paths-partition`, `stitch.symbol-resolves`,
  `stitch.crossing-declared`, `stitch.symbol-called`) has a Rust check only; methods are
  matched to Stitches by name, and only Rust code is checked (desktop JS glue, Lean and Bend
  files are owned but their dependencies are not read); no Lean model of file ownership yet.
  It is syntax tier: Cargo manifests and Rust item definitions, no call sites or other
  languages' dependencies until language packs land.

- External Stitches: one per consumer × external System, verified at package level (any
  reference into a claimed package); E1 isolated builds cannot substitute external packages, so
  their policies are advisory (E0) until shims land (isolation V4/V5).
- Groups (ADR 0011): group totals are Rust only (the Bend kernel folds the ownership tree);
  no Lean model of groups, many-parent scenes or `runs.group-distinct` yet.
- `docs/contracts` rules marked "Rust check" have no Lean counterpart yet (uniqueness,
  acyclicity). The Lean `SystemGraph` treats `systems` as a list without a uniqueness invariant.
- No CI workflow yet; `scripts/check.*` is the gate.
- Lean models only the System graph (its `parent` is the owner slot, so one owner holds by
  construction); the registry and document rules (acyclic forward links and owners,
  `block.owner-placed`, tag-checked targets) have no Lean model yet.
- Owner slots (ADR 0014): delete does not cascade through owner slots yet (`acf remove`
  refuses blocks others link to).

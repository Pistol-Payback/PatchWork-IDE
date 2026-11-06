# Contract: Plugins

Normative for `sys.plugins` (`crates/pw-plugins`). Follows Nif Kit's plugin model: a folder
with `plugin.json`, typed components, per-plugin diagnostics. Schema:
`schemas/plugin-manifest.schema.json`. CLI: `patchwork plugins [--plugins <dir>]...`.

PatchWork's concepts live in plugins, exactly as Nif Kit's actions do. PatchWork ships
**default plugins** for the concepts we expect most users need; users and agents extend the
concept tree with their own.

## Manifest

```json
{
  "manifestVersion": 1,
  "id": "acf-graph",
  "title": "Architecture: Systems and Stitches",
  "version": "0.1.0",
  "context": ["README.md"],
  "components": [
    { "kind": "blocks",  "id": "types", "title": "Systems and Stitches", "source": "blocks.json",
      "ledger": "blocks.ledger.json" },
    { "kind": "scripts", "id": "core",  "title": "Architecture scripts",
      "functions": ["scripts/lib.pws"],
      "actions": [{ "id": "undeclared-stitches", "title": "Undeclared stitches",
                    "source": "scripts/undeclared-stitches.pws", "form": "scripts/undeclared-stitches.form.html",
                    "scope": "block", "blockTypes": ["architecture.system"] }] }
  ]
}
```

| Component | Contents | Status |
|---|---|---|
| `blocks` | A block type pack (see [block-model](block-model.md)) | ✅ loaded and validated |
| `renderer` | A render profile for ACF files (see [renderer](renderer.md)) | ✅ validated; admission via `patchwork render-profiles` |
| `languagePack` | A language pack's program: `program` (a path inside the plugin without the platform's extension: `bin/pw-pack-rust`), `languages`, optional `onRequest` (default `false`: `true` runs it only in a Work Space naming the plugin in `languagePack`, and a Work Space naming one runs no other, [ADR 0036](../decisions/0036-full-stack-work-spaces.md)). A child process speaking the pack protocol, run only once the user allowed its exact bytes (below) | ✅ `patchwork-rust`, admitted by `pw_host::native::admit_pack` |
| `scripts` | PatchScript (`.pws`) actions and `Scope Function` functions ([patchscript](patchscript.md)): an action has `id` (1–64 lowercase letters, digits, `-`, `_`; its id is `<plugin>:<id>`), `title`, optional `description`, `source`, optional `form` (`*.form.html`), `scope` (`block`, `file` or `run`, matching its script's `Scope`), `blockTypes` (`All` and/or block types: discovery tags, never authority) optional `structural` (default `false`: the run may only edit fields and names of its blocks; `true` lets it add owned blocks, remove or rekey blocks and change links, types and, on a whole file, roots: [patchscript](patchscript.md#admission)) optional `execute` (default `false`: `true` lets it call `execute` functions once the user allows it by the bytes of its whole source, and makes `blockTypes` authority at block scope: [patchscript](patchscript.md#registered-functions)), optional `requires` (`[{ suite, roots }]`) and optional `limits` (`{ executeCalls, wallClockSeconds }`); a component may also declare `handlers` for events ([patchscript](patchscript.md#events)) | ✅ read and validated (`pw_script::catalogue`): an action whose script does not validate, whose `scope` differs, or that tags an unknown type is reported and left out |

A plugin's `description` names a block type pack as one of its features when the plugin ships
more than block types (functions, render profiles, scripts): for example "Block type pack:
`architecture.system`, …". A plugin that is only a block type pack needs no such line.

Rules: `id` equals the folder name; component paths are relative and stay inside the plugin
(`plugin.paths-contained`); files ≤ 64 KiB; ≤ 512 plugins per folder; `context` files are what
people and agents read to use the plugin. A broken plugin yields diagnostics for itself only.
Script and block plugins run no host code, so they need no enable step.

## Default plugins

Each default plugin is a repository of its own beside PatchWork, all under one plain folder,
`J:\PatchWork-Root` (ADR 0027). Each is a primary root under the Work Space's **Plugins** group, its
id the plugin's id, and **Plugins** is only that group. The
`acf-graph` plugin holds the graph renderers (`block-graph@1`, `knowledge-graph@1`), the generic render
profile `acf-graph:block-graph` and the Work Space profile `acf-graph:workspace` (groups, repositories, ACF
references and the Stitches between repositories, ADR 0018); other plugins' profiles name its
renderers ([design](../design/ide-canvas-and-acf-plugin.md), phase C1). They are **real plugins**: PatchWork's production code never links one (ADR 0025). Each repository
builds against the PatchWork checkout next to it and tests itself: its `check.ps1` /
`check.sh` runs the Work Space root's `scripts/plugins-gate` for that plugin (fmt, clippy, its tests, the release build, and
PatchWork's CLI loading it from a gate-only store). With no plugin named, that script gates every root in
the group and runs the built libraries together. PatchWork's gate never runs a plugin's own tests. PatchWork's tests of
generic behaviour use fixture plugins (`tests/fixtures/plugins`, excluded from the Work Space) and a
stub language pack (`tests/fixtures/pack-stub`), so they name no real language;
its tests of its own Work Space (its ACF, its examples) use that Work Space's plugins' data, with
stand-ins for their render plugins. A test or a gate may run a plugin; testing across repositories is
Work Space testing ([the next step](../design/cross-repo-testing.md#order)).

| Plugin | Namespace | Concepts |
|---|---|---|
| `acf-graph` | — | No block types: the graph view of ACF files. Its renderers `block-graph@1` (layered, the generic view) and `knowledge-graph@1` (force-directed, live), the `acf-graph:block-graph`, `acf-graph:knowledge-graph` and `acf-graph:workspace` profiles, and its view functions. ACF files' foundation functions (`acf:info`, `get`, `find`, `walk`, `links`, `pull`, `push`, `set`, `remove`, `convert`, `move`, `copy`) are the IDE's own since H1 (`pw_host::acf`, over the host's one session per file), reserved: a plugin registering one is reported (`plugin.function-reserved`) and the rest of it still loads. Its graph engine draws behind the IDE's canvas (C2), it fills the rail's tree and Block Details (C3), highlights ACF text (`acf-graph:highlight`, C4) and marks views for other plugins and agents (`acf-graph:mark` / `acf-graph:unmark` / `acf-graph:layers`, C5) ([design](../design/ide-canvas-and-acf-plugin.md)) |
| `patchwork-rust` | `rust` | Rust's primitives as templates over `code.*`, and the `languagePack` program `bin/pw-pack-rust`: `cut`, `symbols`, E1 `build`, `closure` |
| `patchwork-web` | `web` | A web stack's vocabulary ([ADR 0036](../decisions/0036-full-stack-work-spaces.md)): Client, CDN, Server, Database and External service as templates over `architecture.system`, connections over `architecture.stitch`, routes over `architecture.endpoint`, the `stack` render profile, the combined language pack `pw-pack-web` and `pw-web-map`, which writes a stack's ACF |
| `patchwork-typescript` | `ts` | TypeScript, JavaScript and JSX as templates over `code.*`, read by `pw-lang-ts` |
| `patchwork-svelte` | `svelte` | Components, props, stores and SvelteKit routes, read by `pw-lang-svelte` |
| `patchwork-sql` | `sql` | Tables, columns, views, functions and indexes as templates over `code.*`, and `pw-lang-sql`, the model a dialect fills |
| `patchwork-postgres` | `pg` | Policies, triggers, enums, types and extensions, and `pw-lang-postgres`, reading SQL with Postgres's parser |
| `patchwork-default-scripts` | — | Everyday PatchScript actions for any ACF |

## Built-in block type packs

The concepts the IDE itself works on ship with it (ADR 0029), in `crates/pw-plugins/packs`, and load with no plugin.
Each stands for itself in a binary ACF's plugin table, as `core` does, and a plugin can't claim its namespace.

| Pack | Concepts |
|---|---|
| `code` | The fact predicates (ADR 0021) language packs' facts are written as: `segment`, `unit`, `reference`, `limit`, and `entity` with its shapes `callable`, `impl`, `reexport`, the bases of a language's templates; `call-site` |
| `architecture` | `system`, `group`, `stitch`, `endpoint`, `spec`, `todo`, `assessment` — boundaries, reader-facing groups of Systems (ADR 0011) and cross-boundary calls. The IDE's `architecture:*` functions (`crossings`, `island`, `systems`, `status`, `context`) work on them, reserved like the ACF foundation functions |
| `testing` | `session` (selected Systems, mode, suites; owns policies), `stitch-policy` (pass / stub / block / fault on one direction of a Stitch — `stitch`, `from` — or one `endpoint` in it) — ADR 0010, 0013. The isolation system reads these by name |

**The Rust pack, `patchwork-rust`, is a plugin of that repository**, namespace `rust`: its templates and its
program, with its crate under `native/`. PatchWork's own check needs it, so PatchWork's gate builds the plugins
from their root by the Work Space's `build` recipe and allows it in the gate's store, and a root it can't reach
fails the gate. That is the one plugin program that gate runs. No production code links it. Tests of generic
behaviour hand in the stub (`pw_pack_stub::handle`, through `pw_index::pack::in_process`); the CLI's tests on
PatchWork's own code build the sibling's program and name it with `PW_LANGUAGE_PACK`, which names a pack for
whoever starts the process. Rust on real code is tested there, in `native/qualification`, a crate of tests that
depends on PatchWork's crates so the pack needn't.

`examples/plugins/aws-shop` shows a user plugin with deployment and AWS block types, and `examples/aws-shop.acf` maps a small backend with it.

## Plugin info

**ADR 0032; Plugins Plus's `KitInfo`.** Every plugin describes itself to the
registry in one struct, which load order and [environment validation](#environment-validation) read:

```rust
pub struct PluginInfo {
    pub id: String,
    pub version: PluginVersion,     // major u16, minor u8, patch u8, compared field by field
    pub api: u32,                   // the HOST_API it was built against
    pub masters: Vec<PluginMaster>, // required plugins, each with a minimum version
    pub conflicts: Vec<String>,     // plugins it can't run beside, at any version
    pub load_after: Vec<String>,    // order only: an uninstalled plugin here is ignored
    pub load_before: Vec<String>,
}

pub struct PluginMaster {
    pub id: String,
    pub min_version: PluginVersion,
}
```

A plugin with a library or built-in code passes it at query (`Plugin::info`, `pw_plugin_query`). Any other plugin,
a `languagePack` program included, has no query, so its manifest's `info` carries `masters`, `conflicts`,
`loadAfter` and `loadBefore`, with `id` and `version` from the manifest's top level; it has no `api`, since no
code of it runs in the host. A plugin with a query leaves `info` out, and its manifest's `id` and `version` must
agree with the struct (`plugin.info-mismatch`). A version that doesn't fit `u16.u8.u8` keeps the plugin out
(`plugin.version-invalid`). A native plugin waiting for consent has
no info yet: it isn't loaded, and a master naming it reports that it's waiting, not missing.

## Load order

Plugins load in an order the user sets on the Plugins page (↑ / ↓; saved as `pluginOrder` in the
copy's preferences, [workspace-store](workspace-store.md); applied on restart). Plugins it does
not list load after it, in discovery order. [Plugin info](#plugin-info) can correct it: a master always
loads before what needs it. **A plugin later in the order wins** where several
offer the same thing, as in a mod load order:

- the view a file opens in (`Host::views_for`: later plugin first, then the render plugin's
  `priority`; the built-in text viewer loads first, so it is last), unless the user set a
  **default view** for the file's type (`defaultViews`, `*.acf` → a render plugin id, from the
  Explorer's right-click **Always open `*.acf` with …**);
- the render profile an ACF is drawn with (a later plugin's admitting profiles are tried
  first; **Open with** a render plugin uses its admitting profile, or says it has none).

A plugin reuses another's block type through a template, and groups types with block type tags. No
block type extends another (ADR 0031).

## Environment validation

One validation answers "does this environment hold together?", so
nothing has to ask again while reading or running. It runs in the background whenever a **plugin
session** starts: one loaded set of plugins, begun when the IDE boots. Every plugin change applies on the Restart the IDE
offers, which starts a new one: reordering, updating, saving, and native consent, Allow or Deny, so
nothing changes under a running session. A **file session** is a different thing: one
[mount](workspace-store.md) of one file. It checks, in order:

1. **Plugins:** the host reads every manifest and native consent, queries each allowed plugin, then
   works through [plugin info](#plugin-info) before loading any:
   - **Conflicts:** a plugin naming an installed plugin stays out (`plugin.conflict`).
   - **Masters:** a plugin whose master is missing, or older than its minimum, stays out
     (`plugin.master-missing`, `plugin.master-version`, `plugin.master-waiting`). A master loading after what needs it moves
     ahead of it.
   - **Positions:** `loadAfter` and `loadBefore` move a plugin.
   A plugin left out is checked for again in everything that named it. Masters in a cycle all stay out
   (`plugin.master-cycle`), and load hints in a cycle are ignored with a warning (`plugin.load-hint-cycle`). A corrected order is
   saved to `pluginOrder` and reported (`plugin.order-corrected`), on the Plugins page and in Warnings. Then it loads them in order, with their packs and ledgers, and
   checks what crosses plugins: a template's base, a link target or a block type tag that no installed plugin
   provides, and conflicting ids or numbers.
2. **Work Space ACFs:** each file's Types section only, never its blocks, against the installed types.
   That finds its missing, changed and grown types, so a locked type is known before the file opens.
3. **Scripts:** every script's header. One that differs recompiles, which also finds a function or
   field that's gone ([patchscript](patchscript.md#compiled-field-bindings)).

**A file is validated again when it mounts**, for what the plugin session can't have seen: a file outside the Work
Space, one changed on disk, and open data a new member claims, which takes reading its blocks. Only
step 2 and that open-data check run, for that file.

The result is one report: the header's Warnings, and `patchwork:environment` for agents and the CLI, which
validates only what a call needs. **A finding disables only what it names.** A plugin that fails stays out. A script that doesn't compile
can't run. A file with a locked type is read-only, and a script that tries to run on it gets
`script.locked-type`. Everything else keeps working: nothing
here stops the IDE from opening.

## Native packages (explicit enable, later)

**Direction ([ADR 0017](../decisions/0017-master-registry.md), [design](../design/master-registry.md)):**
one master registry every capability registers into (block types, render plugins, script
functions — exposed to PatchScript and the CLI alike); a plugin that is not scripts-only owns
its code; render plugins own the render window and the right rail and are never scripted;
native code loads from a whitelist, or with the user's confirmation, by exact bytes. The
closed-registry wording below is the state before ADR 0017 is built.

`plugins/<id>/<version>/manifest.json` with `protocolVersion`, `adapter`, `entrypoint`,
`platform`, `architecture`, `files[{path, sha256, byteLength}]`; admission checks exact bytes;
enablement is stored apart (Nif Kit protocol 1). Adapters:

- `languagePack` — per-language *cut*, *build* and *flow* over JSON-RPC (ADR 0006,
  [language-packs](../design/language-packs.md)), wrapping tree-sitter, SCIP, Charon, Clang, Joern. Built as
  the `languagePack` component above, without the separate package layout: the same admission by exact
  bytes, listed with the libraries by `patchwork plugins`, `allow` and `deny`. An allowed program runs from
  `native-cache/<sha256>`, so rebuilding it isn't blocked, with a time limit per method; past it the process
  is killed and the call fails. It isn't yet sandboxed.
- `evidenceSource` — imports tests, coverage, traces, scans as `evidence.*` blocks.
- `renderPlugin` — render plugin code, registered in the master registry with the file types
  it opens (profiles alone are a `renderer` component and need no native package).

**The master registry** (`crates/pw-host`, ADR 0017 phase 1 — built): code plugins register
through a `Registrar` handed to them at load (`Plugin::info` is the query: id, version, host API
`HOST_API`; `Plugin::load` registers). Functions are `<plugin>:<name>`, versioned, typed and
checked at every call; `patchwork functions` lists them and `patchwork call` runs them (rules
`host.api-version`, `host.plugin-unique`, `host.plugin-load`). Render plugins register by file
type; a render profile naming one this host has not registered is left out
(`renderer.plugin-known`, `Host::load_plugins`).

**Built in** are PatchWork's own plugins: `console` (`console:list`, `console:read`,
`console:follow`: the record of processes PatchWork ran, [console](console.md)) and `patchwork`:
the text viewer `text@1` and
`patchwork:validate`, `patchwork:block`, `patchwork:block_types`, `patchwork:search`,
`patchwork:render_profiles`. **Everything else is plugins' own code** (ADR 0017 phase 3b): the
`acf-graph` plugin (`native`: `block-graph@1`, `knowledge-graph@1`
and the `acf-graph:*` functions) is a crate in its own repository,
built by its `build.ps1` / `build.sh` into its `bin/`, and loaded as libraries once the user allows
them (feature `export`, on only in those builds). PatchWork never links them.

**Native code** (ADR 0017 phase 3a — built): a plugin's `native` component names a library
(`{ "kind": "native", "id", "title", "library": "bin/acf_native" }`, resolved per
platform: `acf_native.dll`, `libacf_native.so`). PatchWork loads it only once **the user allowed its
exact bytes**: decisions (SHA-256 and length, allow or deny) live in the user's data
(`plugin-admission.json` in the copy's data folder — `data` beside the executable, else `%LOCALAPPDATA%\PatchWork` / `~/.local/share/patchwork` ([workspace-store](workspace-store.md)); `PW_DATA_DIR`
overrides), never in the plugin folder; changed bytes are undecided again. An allowed library is
copied to `native-cache/<sha256>` and loaded from there (the built file is never held open),
once per process, never unloaded. Undecided libraries are listed `pending`
(`plugin.native-unconfirmed`) with **Allow / Deny** in the Warnings dropdown and
`patchwork plugins allow|deny <plugin>` for the user — an agent never decides. Not built:
`plugin.native-missing`; refused to load: `plugin.native-failed`. The library speaks
`pw-plugin-abi` (a C ABI with JSON payloads, ABI version = `HOST_API`, now 7, beside a layout
fingerprint: the canvas protocol and shared documents, below); plugin authors implement
`pw_host::Plugin` in safe Rust and export it with `pw_plugin_sdk::export_plugin!`, and every
registration goes through the same `Registrar` checks as a built-in. `crates/pw-native-probe` is
the end-to-end test plugin.

**Render plugins across the ABI** (version 2, design `ide-canvas-and-acf-plugin.md` §2): a
library's render plugin is `pw_render_new` / `pw_render_drop`, `pw_render_push` (JSON: open,
changed, selection, resize, lane input, canvas `pointer` input in world coordinates with the
picked id, `overlays`, `place`, `command`; the answer says whether it took it),
`pw_render_rail`, `pw_render_panel(inst, req, core, out)` (a rail panel: `pw_render::panel`
requests and answers as JSON, `out` empty for none), and `pw_render_canvas(inst, tick, out)`: the display-list update since the
last call (`tick` ≥ 0 first advances a live animation), encoded as `PWC1`, the JSON length and
position count (`u32` LE), the JSON description, then positions as `f32` LE pairs; empty for
none. During a push or rail call the plugin calls the core through one request entry
(`select` with `additive`, `open`, `requestRedraw`, `setStatus`, `report`, `fileFacts`,
`viewContext`: the render profile). Layout and simulation are the plugin's:
there is no `pw_render_layout`. A function declaration may name the file patterns it highlights
(`highlights`, the text viewer API). Bounded: messages ≤ `MAX_MESSAGE_BYTES`, updates ≤
`pw_render::canvas::MAX_UPDATE_BYTES` and the canvas bounds, refused whole and reported.

Profiles are plugin data: the generic `acf-graph:block-graph` admits any ACF and
sorts after profiles that name their types; with no profile admitting an ACF, it opens as
its text outline, read-only (ADR 0016, ADR 0019).

A native plugin reads a document in the host's memory ([ADR 0033](../decisions/0033-shared-document-memory.md)):
`RenderCore::document` in a render plugin, and `Context::acf` in a function, answer the same snapshot the host reads,
a run's candidate included. It can't outlive the call. Nothing is copied, nothing is written through it, and the same
read code runs on both sides. A member is resolved by its permanent identity (`slot_of`); a clear present bit with a
spill means the value may be in the spill (`spilled`), and only that can say it's absent. `doc_open` refuses another
thread or a finished call, and says why. A library reads no plugin folders: it rebuilds the host's session from
`PwCore::session` and refuses it unless `Registry::index_check` matches.

Reading a block never needs a member's name. To show one, the view gives a layout's names and a handle's
text, and `member_label` gives what a block's template calls a member. A function reads on its call's thread:
off it a library is refused, not sent to the file.

## Extension points

Every way PatchWork is extended, how it is delivered, and where it stands. **Data components**
(`blocks`, `renderer`, `scripts`, `tool`) run no host code and need no enable step; **native
adapters** run code and are admitted and enabled explicitly (see *Native packages* above).
Built-ins sit behind the same interface a plugin would use, so replacing or adding one never
needs a core change. A point marked *built-in only* has its interface in Rust but no
third-party delivery yet.

| Extension point | What it plugs in | Delivered as | State | Owning decision / design | VS Code analogue |
|---|---|---|---|---|---|
| **Block type packs** | Block types, fields and links for a concept domain (architecture, code, flow, evidence, distributed, a user's own) | `blocks` component | ✅ built | ADR 0002; [block-model](block-model.md) | Language contributions, custom editors' data model |
| **Render profiles** | Which blocks become nodes and edges, entering, merged edges, the related tab | `renderer` component | ✅ built | ADR 0003; [renderer](renderer.md) | Custom editors / webview views |
| **Render plugins** | Layout and drawing code (`block-graph@1`, live `knowledge-graph@1`) | `renderPlugin` native adapter | Built-in only (closed Rust registry); third-party planned as sandboxed native packages, never TypeScript | ADR 0003, ADR 0004; [renderer](renderer.md) | Custom editors |
| **Language packs** | Per language: *cut* (code entities, symbols, dependencies → Systems and Stitches), *build* (compile an isolated selection), *flow* (control and data flow); ecosystem build units (Cargo, npm, …), and the language's templates | `languagePack` component (JSON-RPC over stdio), admitted by exact bytes | Rust pack L1–L3 built at the syntax tier (ADR 0009): a real plugin, `patchwork-rust`, qualified per its `QUALIFICATION.md`. One pack per process, which a Work Space can name (ADR 0036): routing by file isn't built. Semantic tier as facts, flow and other languages designed | ADR 0006; [language-packs](../design/language-packs.md); [code identity and externals](../design/code-identity-and-externals.md) | Language servers, SCIP indexers |
| **Tool adapters** | A third-party tool run on an island, its invocation template and result parser (ZAP, cargo-test, cargo-fuzz, Lean, TLC, …) | Registered suite functions ([cross-repo-testing](../design/cross-repo-testing.md)); a `tool` component may stay as a data-only way to declare one | Designed. Today: tests, structured fuzzing, ZAP and fault suites are built into `pw-run` | ADR 0005 §7, ADR 0008, ADR 0025; [isolated-verification](../design/isolated-verification.md) | Test controllers, task providers |
| **Evidence sources** | Imports external results (test reports, coverage, traces, scans) as evidence on Systems and Stitches | `evidenceSource` native adapter | Designed. Today: runs store their own evidence (`.patchwork/runs`) | ADR 0008; [evidence](evidence.md) | Test controllers, coverage providers |
| **Stitch policy enforcers** | How pass / block / stub / fault / observe is enforced at a Stitch: E1 build (don't link), E2 in-process, E3 network proxy, E4 OS sandbox | Native adapter per mechanism (planned) | Partial: E1 build-time facades (Rust pack, ADR 0009) and in-process fault points (`pw-fault`) at `serve`'s Stitches; E3, E4 designed | ADR 0005 §5, ADR 0008 | Debug adapters (interposition) |
| **PatchScript actions** | Nif Script–style actions (`block` / `file` / `run`) tagged with block types, and `Scope Function` functions; island layers in sessions | `scripts` component | ✅ validated, listed, configured and run (`pw-script`; the Scripts tab, `patchwork:script_run`) | ADR 0002; [patchscript](patchscript.md) | Commands, context menus, event handlers |
| **Fuzz templates** | Structured-input layouts (fixed spans, holes, repeats, derived framing) attached to inbound Stitches | `blocks` component (types such as `fuzz.template`, `fuzz.hole`) | Engine built (`pw-fuzz`); template block types and attachment designed. Today: targets are Rust code in `pw-fuzz-targets` | ADR 0008; [verified-optimization](../design/verified-optimization.md) §5 | — |
| **External System detectors** | Evidence tiers for code outside the Work Space: manifests, FFI and binary imports, dynamic loading, memory-level hooks | Part of language packs (`cut`) | Manifest tier for Cargo (from `cargo metadata` via the Rust pack, else manifest lines); other tiers designed | ADR 0007; [code identity and externals](../design/code-identity-and-externals.md) | — |
| **Statistics kernels** | Parallel analytics over run data (Bend), each mirrored by a Rust implementation | Built-in kernels in `analysis/bend/` | Built-in only: `reach.bend`, `rollup.bend` | ADR 0001 (decision 6), ADR 0008 | — |
| **Chunkers** | How file blobs become storage chunks (Xet-style content-defined, structured, syntax) | Native adapter (proposed) | Proposed; storage chunks are kept separate from ownership entities ([research](../references/system-code-mapping-research.md)) | No decision yet; [workspace-store](workspace-store.md) | — |
| **Editor language support** | Highlighting, later diagnostics and navigation in code tabs | Upstream in Nif Kit's shared editor; later supplied by language packs | Fixed set: JSON, HTML, Nif Script / PatchScript, plain text | ADR 0004; [ui-workspace](ui-workspace.md) | Grammars, language features |

Rules:

- **State is honest.** A row says *built*, *built-in only*, *partial*, *designed* or *proposed*,
  and names what exists today in its place; a capability is not claimed for a point that is only
  designed. A change that builds or changes a point updates its row in the same change.
- **One interface per point.** A built-in (a render plugin, a suite in `pw-run`, a Bend kernel)
  uses the interface third-party plugins will use, so it can be replaced without a core change.
- **Capabilities are per plugin.** A language pack or tool adapter declares what it supports
  (constructs, dependency kinds, enforcement tiers); results outside that support are reported
  as unknown or rejected, never silently approximated
  ([research](../references/system-code-mapping-research.md)).
- **Host code is opt-in.** Native adapters are admitted by exact bytes and enabled explicitly;
  anything that can modify, attack or reach beyond the Work Space (`destructive` tools such as
  an active ZAP scan) needs explicit enablement.

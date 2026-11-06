# Contract: Workspace store

Normative for `sys.workspace` (`crates/pw-store`). Work Space definitions and search are built
(ADR 0007); the revisioned store below is planned.

## Model

- **Blob** — exact file bytes. Stored once per distinct content, keyed by BLAKE3 hash (an internal detail: it dedupes unchanged files across revisions and gives the indexer a stable cache key).
- **Tree** — `path → blob hash` map for one revision.
- **Revision** — monotonically increasing integer; `{ id, parent, tree, author, message, time }`.
  `author` is `user`, `agent:<session>` or `import`. These are **session** revisions (live
  edits, optimistic concurrency), not durable history: history belongs to the VCS (Jujutsu now,
  Modfolio's Source system later), and provenance uses `(sha256, byteLength)`, never the BLAKE3
  key ([ADR 0018](../decisions/0018-clone-merge-build-launch.md)).
- **Workspace** — a Nif Kit Work Space: a named set of folder roots from anywhere on disk,
  worked on as one (see *Work Space definition*). Its derived code facts live in the Work
  Space's fact catalogue (*Fact generations*, ADR 0021), never in SQL; how the revisioned source
  store is kept is not decided. Paths are stored as `(root, relative path)`.

## Work Space definition (built)

**Creating a Work Space** (`pw_store::workspace::create`; `patchwork workspace --init`,
`patchwork:workspace_create`) writes its definition, with the folder as its one primary root and
its version control detected (`.jj`, then `.git`), and its **dedicated ACF**,
`architecture/workspace.acf`, empty, which the definition names as `acf`. A Work Space has one
dedicated ACF; any other ACF in it is the user's, for any abstraction, in the same format.
Creation is refused where a definition already is, and an ACF already at that path is adopted,
never overwritten. Creators of one folder are serialized by the definition's save lock, so a
failed creation only ever removes the ACF it made itself.

`languagePack` names the plugin whose language pack the Work Space uses (ADR 0036): a process has one pack.

`patchwork.workspace.json` at the Work Space folder: a plain, versioned config file, as Nif
Kit's Work Space profiles are (ADR 0007, ADR 0016; ADR 0018 amendment 1,
[design §3](../design/clone-merge-build.md#3-the-work-space-definition-amended-2026-11-01-a-config-file-viewed-as-an-acf)).
It is read before any plugin is found, so it is plain data (`pw_store::workspace::Definition`,
schema `schemas/workspace.schema.json`, `patchwork schema workspace`), never block data:

```json
{ "workspaceVersion": 1, "name": "PatchWork", "description": "…",
  "tests": "../PatchWork-Test", "acf": "architecture/workspace.acf",
  "groups": [
    { "name": "Patchwork", "roots": [
      { "id": "patchwork", "name": "PatchWork", "path": ".", "role": "primary", "vcs": "git",
        "exclude": ["references", "target"],
        "build": { "steps": [ … ], "outputs": [ … ] } }] },
    { "name": "References",
      "referenceManifest": { "path": "references/manifest.json", "clones": "references" } }] }
```

- **Keys.** `workspaceVersion` (`1`; any other is refused), `name`, `description`, `tests`
  (the output root, below), `acf` (the Work Space ACF, below) or, in the per-repository form,
  `stitches` (the Stitches ACF, below), `groups` (in the Explorer's
  order: `name`, `description`, `roots`, `referenceManifest`). A root has `id` (unique; the
  qualifier its ACFs mount under), `name`, `path` (relative to the definition, or absolute),
  `role`, `description`, `exclude` and its own ACFs (`architecture`, root-relative); with `vcs`
  (`jj` / `git` / `none`) it is a **repository** and may have `remote` and `build`. Unknown keys
  are refused. Problems (duplicate ids or groups, a missing primary root, an unreadable
  manifest or Stitches ACF) are reported, never fatal; `patchwork check` reports them as
  `workspace.definition`.
- **Bounded:** at most 1 MiB (larger is refused), 256 groups, 4096 declared roots and 64
  `architecture` entries per root; what is beyond a limit is not read and is reported.
- **The view** (`Workspace::view`): the Work Space as an ACF of the built-in view types, built
  in memory and read-only — `core.workspace` (`summary`, `tests`; `roots`, `groups`,
  `stitches`), a `core.group` `grp.<slug>` per group (`includes` its roots and its manifest), a
  `core.repo` (with `vcs`) or `core.root` per root with the root's id, a `core.acf` per
  `architecture` entry (`<root>.architecture`, `.2`, …) and per reference manifest
  (`<group>.manifest`, `format: reference-manifest`), plus the Stitches ACF's blocks. The
  render window opens `patchwork.workspace.json` as this view (Open with → Text edits the
  file); the desktop refuses writes into it (Save session). `patchwork check` validates it.
- **ACF stays independent of the Work Space.** No ACF reader knows the definition's format:
  `mount::View` / `Mount`, the `acf-graph` plugin (its functions and graph engine), `patchwork scene`,
  `validate` and `acf set` / `remove` read only ACF files, and a definition is not one. To be
  read as an ACF the Work Space **writes its view** (`Workspace::write_view`, `patchwork
  workspace --view`) as a plain ACF of the existing `core.*` block types to
  `.patchwork/workspace.view.acf` beside the definition (derived, ignored by version control,
  root paths absolute, rewritten only when it changes). The desktop writes it when the
  definition is opened and again when the definition changes, and opens that ACF.
- **Retired form.** A folder with no `patchwork.workspace.json` still loads its
  `patchwork.workspace.acf` (ADR 0018 W1a: an ACF of the `core.*` types, groups placing roots,
  Stitches owned by `core.workspace`), reported as `workspace.definition` until
  `patchwork.workspace.json` replaces it. A preference or argument naming a missing `patchwork.workspace.acf` opens the
  definition in that folder.
- **Rebuild and Launch** (B1/L1, built: `pw_host::make`): a repo's `build` field is its
  recipe, and nothing else knows what a repository builds. `steps` (`run` argv, per-platform
  `windows` / `unix` overrides, `env`) and `outputs` (`{from, to}`, a file or a whole folder, or `{plugins: true}`:
  the repository's plugin folders without sources or build folders) expand `{target}` (its own
  build folder in the output root), `{build}` and `{exe}`; `run` (`program` inside the installed
  build, `args`) is what Launch starts; `keep` names entries of the installed build an install
  keeps; `install` steps run once the build is installed, with `{installed}` and `{workspace}`
  (the Work Space's definition, else its folder). The Work Space's `tests` field names the
  **output root**: `builds/<UTC version>/` (each with `build.json` and per-repository logs),
  `New` (the installed build) and `target/<repo>`. An output root carries a `.patchwork-test`
  marker; Rebuild refuses a non-empty folder without it and deletes nothing outside it.
  Rebuild stages `builds/<v>.partial`, seeded from New so a partial rebuild is complete; a
  failure leaves `<v>.failed` and New untouched; success installs the build as New, unless a
  program is running from it (then nothing is deleted and the build waits in `builds/`), and
  runs the `install` steps, streaming every line on stderr. **Launch** starts the selected
  repositories' `run` programs from the Work Space folder, without PatchWork's own `PW_*`
  variables. These are the registered functions `patchwork:rebuild` / `patchwork:launch`,
  offered on `core.repo` as context-menu actions; `patchwork:preferences` reads or sets this
  PatchWork's preferences (below).
- **PatchWork building itself** is one such recipe, not a feature: PatchWork's `install` step
  (`scripts/dev-copy.*`) gives the installed copy its own `plugins` folder and the Work Space,
  and allows that build's plugin libraries by exact bytes in the copy's own consent store,
  through the copy's own CLI (`keep: ["data"]` keeps that store and its preferences across
  rebuilds). Iterating with a trusted `Base` beside `New` is development tooling:
  `scripts/promote.*` copies New over Base (refusing a running Base) and configures it.
- **Data folder and preferences** (Nif Kit's rule, built: `pw_store::prefs`): every copy of
  PatchWork keeps its data in a portable `data` folder beside its executable (`PW_DATA_DIR`
  names another, with no fallback; only when the portable folder is not writable does
  `%LOCALAPPDATA%\PatchWork` / `$XDG_DATA_HOME/patchwork` stand in). It holds the plugin
  consent store and `preferences.json` (version 2, replaced whole, at most 256 KiB):
  `workspace` — the Work Space opened when none is named, like an IDE's solution — `recent`
  (at most 10, no repeats) and `pluginDirs` (at most 32, no repeats; replaces discovery
  while one of them exists, so a moved copy discovers again; `PW_PLUGIN_DIRS` overrides it), `pluginOrder` (the load order, at most 512
  distinct ids without spaces, [plugins](plugins.md#load-order)), `defaultViews` (at most 128:
  a lowercase pattern `*.ext` → the render plugin it opens in), and the General settings:
  `density` (`compact` | `comfortable`), `showDiagnostics` (the header's Warnings summary),
  `autosaveMinutes` (0 off, else 1 to 1440) and `hideInvalidScripts` (scripts that don't compile are
  hidden, not listed with why). Every field is checked on load and on save: a file
  that breaks a rule is not used (defaults stand in, Settings reports why) and a change that
  breaks one is not written. Version 1 is migrated on load (the General settings take their
  defaults: compact, shown, 20 minutes); any other version is not used. Beside it:
  `script-categories.json` (`pw_store::script_categories`, Nif Kit's script organization: the
  user's flat, ordered categories of script ids, version 1, at most 256 categories, 20,000
  memberships and 1 MiB; writes compare the committed revision, a malformed record is reported
  and never replaced; presentation only), `script-cache/` (compiled scripts, [patchscript](patchscript.md); safe to delete) and `backups/` (`pw_store::backups`: autosave copies
  of unsaved code tabs, the newest 10 per file, at most 16 MiB each, never over the file). The
  desktop remembers each Work Space it opens; the Settings tab
  ([ui-workspace](ui-workspace.md#settings-plugins-and-scripts-nif-kits-settings)) edits every
  preference, opens another Work Space (a file dialog or a recent one, in a fresh window;
  refused while a code tab has unsaved changes) and shows the definition's roots, groups and
  repositories read-only: they, and build recipes, are edited in `patchwork.workspace.json`. Plugin
  folders and the load order apply on restart. Agents and the CLI use `patchwork:preferences`
  and `patchwork:script_categories` ([cli](cli.md)). Saved PatchScript copies live in
  `scripts/` ([patchscript](patchscript.md#storage-and-forms)).
- **What is kept about an ACF** (`pw_store::siblings`, the one place for these path rules):
  beside it and versioned with it, its **change log** `<name>.changes.jsonl` (L1; rotated to
  `<name>.changes.old.jsonl` past 4 MiB; `merge=union`) and its **Endpoint baseline**
  `<name>.endpoint-baseline.json` (C0); under its home root's `.patchwork/` (local), its
  **binding history** (H3), keyed by its identity. The change log has one JSON object per line:
  `v`, `at` (ms), `actor` (`user`, `script` with its action, `call` with the function, `outside`
  for a change seen on disk), `revision` (before, after), `fingerprint` after, `changes` (by key:
  `added`, `removed`, `renamed`, `retyped`, `field`, `links`, `roots`, `moved`, `copied`; at most
  200, `truncated` counts the rest), `unknown` (a change seen with no previous state), `note`.
  Every edit the session table saves is logged; a save that could not be logged says so to its
  caller (`changeLog` on an `acf:*` answer).
- **Moving and copying an ACF** (M1): `acf:move` carries the file and all three (the history
  rekeyed to the new identity) and `acf:copy` gives the copy its own identity, a change log that
  starts with `copied`, the original's baseline and a rekeyed copy of its history. Both refuse a
  target where any of the four exists, and a read-only root; a move refuses a file with unsaved
  edits in the process. A move writes a plan beside both ends (`.<name>.patchwork-move`), logs
  `moved` as intent, carries the siblings, then the file, logs `moved` as done and removes the
  plans; an interrupted move is rolled forward by the next `acf:*` edit of either path (a read
  says it is unfinished) or by moving again.
- **One Work Space ACF** (ADR 0018 amendment 2; PatchWork's is `architecture/workspace.acf`):
  with `acf`, one authored ACF holds the architecture of **every primary root**; roots list no
  `architecture` and there is no `stitches` file (either is reported as `workspace.definition`).
  Its Systems claim another primary root's files by a **root-qualified path** (`acf:**`,
  `pw_store::workspace::split_qualified`; a bare path is the file's own, *home*, root). Its code
  (`pw_store::search::code_files_for`) is every primary root's files, other roots' qualified by
  their id (any other ACF: its home root plus every primary root its claims name,
  `claimed_roots`), and the language pack indexes each root and joins the facts
  (`pw_index::workspace_facts`, with its incremental `workspace_facts_update`), so a call from one
  repository into another is an ordinary crossing for `patchwork check`, session plans, Runs and
  the desktop. A root the pack cannot index is a problem on the whole inventory; a crate found
  in two roots is a crate-scoped problem and its items are not bound. A root id may not be a
  selector prefix (`rust`, and `item` under ADR 0037; `SELECTOR_PREFIXES`). The view shows
  the Work Space ACF as its home repository's ACF. Reference roots are not in it. Isolated builds
  (E1) build only the home root's crates.
- **Stitches between repositories** (W1c, the per-repository form): in the ACF the definition
  names (`stitches`), whose root `core.workspace` block owns them
  (`stitches`). Their links name blocks of the repositories' ACFs by qualifier
  (`patchwork/sys.plugins`), checked on the composition
  ([block-model](block-model.md#mounted-acfs-adr-0018-w1c)); edited with `patchwork acf set` /
  `acf remove` like any ACF.

- **Groups** (ADR 0016; `core.group` blocks in the view): roots are arranged in named groups — any string (`Patchwork`,
  `Plugins`, `References`, `External Dependencies`) — which are the Explorer's top-level
  dropdowns, in definition order. A group of one root lists that root's contents directly; a
  group of several lists its roots. Groups holding a primary root start open. A group is
  placement only: what a root *is* comes from its `role`. The older ungrouped form (`roots` and
  `referenceManifest` at the top level) still loads: each primary root becomes its own group,
  reference roots go to `References`.

- **Roles:** `primary` — the code being built; ACF files and plugins are discovered only here.
  The definition is at the Work Space root (ADR 0028), found by walking up. A root's `place` says where
  it sits there, and this machine's `locations.json` in the app's data folder can put its checkout
  elsewhere. A folder with no definition at or above it opens the Work Space `PW_WORKSPACE` or the app's
  preferences name, when it's inside one of its primary roots, and a git worktree beneath a root stands
  in for that root.
  A primary root that is a plugin (a plugin's own repository, ADR 0027) or directly holds plugin
  folders is a plugin folder; otherwise folders named `plugins` within two levels are. Tools and tests find
  plugins only this way (`pw_store::workspace::plugin_dirs_near`), never by a fixed path. After those
  comes the `plugins` folder beside the program, so a portable copy loads its own and a project with
  plugins of its own keeps the bundled ones. A plugin both hold is the Work Space's, reported as
  `plugin.unique-id`.
  `reference` — read-only material; shown and searched, never discovered, built or written.
- `referenceManifest` adds one reference root per manifest entry (clones folder overridable with
  `PW_REFERENCES_DIR`; a `local` path in the manifest is used as is; an entry's `exclude` works
  as on a root).
- `exclude` hides root-relative folders from listing, discovery and search.
- Without a definition, a folder is a Work Space with one implicit primary root. Problems
  (duplicate ids, unreadable manifest) are reported, never fatal.
- **Search** (`pw_store::search`): paths (every term) and contents (whole query per line), smart
  case, filters by role and root id; bounded (default 200 hits, 1 MiB per file, 200k files per
  root, 20 hits per file; binary, `.git`, `target`, `node_modules`, `.lake` skipped); reports
  `truncated` and `rootsMissing`. CLI and desktop call the same function. Credential files
  (`.env*`, `.npmrc`, `.netrc`, private keys and certificates: `pw_store::search::is_secret`)
  match by path only; their contents are never read, so no secret reaches a result or an agent.

## Mounted ACFs (ADR 0019, built: `pw_store::mount`)

The session machinery every reader and editor of ACF files shares (the desktop, the CLI, the
`acf-graph` plugin's registered functions); Nif Kit's `DocumentSession` for ACF files.

- **View:** a bounded read-only look at an ACF in rows (ADR 0030), with incoming links; never the
  basis of a save.
- **Mount:** an editable **file session** holding rows (ADR 0030). An edit works on a draft, laid out in rows
  before it is validated. A file is promoted only if it round-trips to the same document under its
  recorded pack identities (`encoding.fidelity`). Every edit (upsert blocks and roots, or remove blocks) names the
  revision it is based on, is validated as a whole candidate (the block model with the
  repositories its links reach, `mounts_for`), and is admitted atomically or not at all. A mount runs its part of
  [environment validation](plugins.md#environment-validation). A file
  with a type the installed plugins can't read is read-only: it opens, and every edit and save is refused,
  naming the type and why ([ADR 0034](../decisions/0034-read-only-files.md)). Session handles (slot, generation) survive saves and other
  blocks' removal and go stale when their own block is removed.
- **Save:** two-phase. `prepare_save` encodes the current revision, with the installed types and
  packs, into a token bound
  to that revision and the disk baseline; `complete_save` writes only if the file on disk is still
  that baseline, through a temporary file and a rename, never in a reference root, then makes the
  bytes the new baseline. Edits made after the prepare stay unsaved.

| Rule | Statement |
|---|---|
| `session.stale-revision` | An edit based on an older revision is refused. |
| `session.read-only` | A file with a locked type is never edited or saved. |
| `session.unknown-key` | A removal names existing blocks. |
| `workspace.optimistic-concurrency` (applies) | A save is refused when the file changed on disk since it was mounted. |

## Fact generations (ADR 0021, built: `pw_index::generations`, `pw_index::query`)

The Work Space's one catalogue of derived code facts, under its home root's `.patchwork/facts/`
(git-ignored: local derived data, never committed). Lean model:
`proofs/PatchWorkProofs/Facts.lean`.

- **Inputs:** only the files the pack declares it reads (`initialize`'s `inputs`: the Rust pack's
  `*.rs`, `Cargo.toml`, `Cargo.lock`, toolchain and cargo config files) are analysis inputs and
  are handed to the pack, so an ACF, its change log, a note, a doc or a script beside the code is
  never one (a claim-only edit re-runs no analysis); a file the pack reads otherwise
  (`include_str!`, a build script's reads) is not tracked, a stated limit; an input name matches
  anywhere in the root, so a fixture manifest under `tests/` is an input (conservative). Of those: the SHA-256 of every file's bytes as
  read (never length and time), the pack's name,
  version and source digest (its sources, manifest and the workspace lock file), the tools it
  names, the build configuration, and the digest of each claims file: the ACF and every file its
  mounts read. What is recorded today and what is not: the tools are the names and versions the
  pack declares (the cargo on PATH is named, its version is not read); the configuration is the
  host's architecture and OS and the note that no features are resolved (`cargo metadata
  --no-deps`). An unreadable claims file refuses the open. **Projections:** a root's syntax segment depends on `root_analysis` (that root's files
  with the pack, tools and configuration), the facts on `analysis` (never on claims), claim
  resolution on `resolution` (the analysis plus the claims). A claim-only edit publishes a
  generation naming the same segments.
- **Layout:** `gen-<n>.json` manifests (numbered, immutable); `segments/<sha256>.acf` (one root's
  facts for one tier, sealed and content-addressed, so an unchanged root's segment is shared by
  generations); `claims/<sha256>.bin` (the exact bytes of every claims file a generation binds);
  `resolutions/<sha256>.json` (each ACF's claim-to-fact resolution recorded against a
  generation);
  `pins/<n>.pin`; `catalogue.lock`.
- **Publication point:** a manifest written to a private temporary file, flushed and renamed into
  place after every file it names is durable (flushed, renamed, the directory flushed where the
  platform allows). The newest manifest that parses and whose files exist with their recorded
  lengths is current; a reader checks each file's digest as it reads it.
- **Locks:** the catalogue lock is an operating-system file lock, so a dead holder releases it:
  exclusive to publish, compact or retire, shared to pin; acquisition waits at most 30 s, then
  reports the lock held. Order: the catalogue lock, then a generation's pin, never the reverse.
  Segments are encoded before the lock is taken, so publishers queue only for the file writes; a
  candidate equal to the current generation (the same resolution and the same sealed segments, as
  a concurrent identical analysis gives) is answered unchanged and publishes nothing.
- **Effect:** the `patchwork:*` fact reads declare `derive` (they may publish and retire local
  derived data, never sources, claims or settings): scripts and `patchwork mcp` without `--writes`
  may call them. Where no catalogue can be kept (a read-only home root, or the code plugin's fact
  types missing) they cut in memory and say so: generation 0, a cursor cuts again.
- **Opening** (`generations::open`): the inputs are read; a root whose `root_analysis` matches the
  current generation's segment is reused without running the pack; another is re-cut (only its
  changed files when the generation holds its facts and the pack, tools and configuration are the
  same) and the result is published. The desktop and the `patchwork:*` fact reads open this way;
  `patchwork check` cuts fresh.
- **Facts are blocks** (`pw_index::blocks`): a segment is an ACF in the binary encoding whose
  blocks are of the predicate types the pack declares (`initialize`'s `predicates`; the Rust pack
  names the code plugin's `code.segment`, `code.unit`, `code.entity`, `code.reference`,
  `code.limit`), checked by the block model's rules for facts before it is sealed. A fact's block
  key is its **logical key** (a digest of its root, tier, type and key fields), so it is the same
  in every generation; two contributions of one logical fact are one block
  whose `supports` counts them. A segment whose types' installed descriptors differ from the
  recorded ones is an error (re-cut), never partly read. Without the predicate types installed
  nothing is published (the fresh facts still answer, said so).
- **Tiers:** `publish_layer` adds a demand-driven tier's facts for one unit over the current
  generation, one segment per root, tier and unit, so one unit's layer can be replaced without
  touching another's. There is no compaction yet: merging a tier's units into one segment would
  lose the unit ownership a later replacement needs (Astra, 2026-11-03). A syntax re-cut updates
  the syntax tier alone (`Pinned::tier_facts`), and drops the root's layers, computed on its old
  bytes.
- **Bases:** a candidate is assembled over a base generation and refused when a generation with
  other segments was published since; a generation that only recorded a resolution names its
  base's segments, so a candidate re-bases over it.
- **Catalogue id:** `catalogue.id`, written once when the catalogue is created; cursors carry it.
- **Discovery:** what discovery found, and whether its file bound cut it short, are an input of
  the generation: a truncated discovery is published but not complete; discovery is repeated
  under the catalogue lock, so a file added or removed while the pack cut refuses publication.
- **In memory:** a process keeps the facts of segments it decoded, by digest (a sealed segment
  never changes), up to 512 MiB of segment bytes, then starts over; the desktop and `patchwork mcp`
  answer repeat reads without decoding again. `generations::open` reports its phases' times.
- **Budget:** the gate's release build reopens the Work Space's facts within 1500 ms, from the same
  generation (`scripts/check.ps1`, `check.sh`); a re-cut misses it, so it also catches a lost reuse.
- **Bounds:** generations kept (every generation naming one of the 3 newest distinct sets of
  segments, at most 64, besides pinned ones: a resolution record names its generation's segments,
  so it never retires a cursor's generation), segments per generation (4096),
  bytes per file (256 MiB) and per generation (2 GiB), bytes of one input file read for its digest
  (64 MiB; a larger one is recorded unreadable and the coverage incomplete).

| Rule | Statement |
|---|---|
| `facts.content-inputs` | Whether an input changed is decided by its bytes' digest; length and time never establish that it is unchanged. |
| `facts.stale-refused` | Under the catalogue lock the inputs are read again; a candidate whose analysis or resolution projection is not the current one (an older analysis finishing later, a claims file edited meanwhile, a tier computed against a generation whose analysis is no longer current) is refused, and the caller's facts are reported unpublished. |
| `facts.publication-point` | A manifest names only files already durable; a crash anywhere leaves the previous complete generation current. |
| `facts.recovery` | Each publication (and `recover`) first removes temporary files (their writers are gone, since writers hold the lock) and files no valid manifest names, and reports what it removed, what it could not (retried next time) and invalid manifests (kept for inspection, skipped). |
| `facts.pins` | A pinned generation is never retired; retirement tries each pin without waiting and skips a held one. A file a retained generation names is never removed. |
| `facts.resolution-current` | A resolution is recorded only against a generation whose resolution projection and segments are the current one's; a generation with other inputs or segments starts without it. |
| `facts.base-current` | A candidate is published only over the current generation's segments (its base, or a base with the same segments); one assembled over older segments is refused, never published over work it did not see. |
| `facts.claims-retained` | A generation keeps the exact bytes of the claims it bound for as long as it is retained; a read against it uses them. |
| `facts.cursor-generation` | A page's cursor names its catalogue, generation, kind and filter; a continuation reads that catalogue's generation or is refused (another catalogue, retired, or another read), never another. |
| `facts.budget-inside` | Reads stop inside the scan at their row, byte, scanned-record and time budgets, say which stopped them and hand on a cursor to the next record; the time budget runs from the request's start (opening and decoding included); a row larger than the byte budget is not returned (`row-over-budget`, a cursor at it); an empty answer over incomplete coverage (a root not indexed, a pack problem, unreadable inputs, a truncated discovery) is an unknown, not evidence of absence, and the pack's limits and unsupported constructs are listed as unknowns. |

## Influence proposals (ADR 0022, built: `pw_store::influence`)

A person's edit held in the Work Space's edits ACF (`edits` in the definition,
`architecture/workspace.edits.acf`, tracked by version control and never listed by the IDE) as a proposal the AI reads and decides on before it is
applied. A proposal (`core.influence`) is written once; its revisions
(`core.influence-revision`, named by the digest of kind, anchor, change and parent, recomputed on
every read) and its causal events (`core.influence-event`, each about one revision, with how its
author was `established`) are blocks of their own that link to it, so two branches adding to one
proposal merge line by line. State is derived (lifecycle `pending`/`applied`/`rejected`/
`superseded`; discussion `unanswered`/`answered`/`accepted`/`declined` about the **current
revision only**; conflicts: concurrent incompatible events, concurrent revisions, a digest that
does not match its content). Anchors keep the write guard (the file's digest, the exact span and
its context) apart from the whitespace-normalised digest that only tells a reformat from a change.
Reads go through a parse cache keyed by the edits ACF's digest; writes read and check the state
inside the edits ACF's session. A cursor (`influence:list` `since`) walks revisions and events as
one causal stream, parents first, bounded, returning a frontier of what it delivered. Apply is one
protocol for code and ACF targets: an OS-locked reservation per exact revision, a prepared record
with a typed expectation (`bytes` for code and block type packs, `acf` content for an ACF) under
`.patchwork/influence/operations/`, the write, an apply event about that revision (once per
operation), a completed record; recovery honours live reservations and leaves an unreadable
target unresolved. The save log is `.patchwork/influence/saves.jsonl`. Bounds: a change 256 KiB,
an event's text 4 KiB, the edits ACF 32 MiB and 200 000 blocks, a cursor read 10 000 changes.

A person's **review request** (ADR 0023 decision 9) is a `core.influence-review` block in the same stream: not an event
of one proposal, since it covers several. `review.requested` names each pending proposal of a person's that no earlier
request covers at its current revision (`proposal@revision`), with an optional note, and needs nothing pending when it
has one. `review.taken` and `review.answered` follow it. A cursor delivers them after what they cover. `influence:list`'s
`file` and `author` narrow `changes` too; the cursor walks everything, so its `next` is valid under any filter, and what a
filter left out is passed, never delivered later. `influence:wait` reads committed state, so it survives a restart, and
a request with no session listening is found by the next one.

| Rule | Statement |
|---|---|
| `influence.never-claims` | The edits ACF is never the Work Space ACF nor in a root's `architecture`: it is never a claims file or an analysis input. |
| `influence.unconsidered` | A canonical write through PatchWork (a code save, an ACF edit, a script Apply or Undo) touching a region or blocks a pending proposal anchors, or a span that no longer locates with certainty, is refused unless it names that proposal's current revision with a decision (accept or decline) recorded about it. A proposal that no longer locates at all is a note on the write's result. |
| `influence.unavailable` | A Work Space whose configured edits ACF is missing or unreadable has unavailable influence state: saves, edits and the hook refuse, never fall through to a direct write; `influence:init` recreates an empty one on a person's choice. |
| `influence.revision-bound` | A consideration, a decision and an Apply are about one exact revision; a new revision needs them again, and is made only from the current one. |
| `influence.person-applies` | Apply needs a person established by the desktop (in-process, or a job presenting its token), or an agent presenting a live grant a person issued with `influence:delegate` (`PW_DELEGATION_TOKEN`, scoped to that agent, expiring, revocable, recorded as `grantedBy`); a declared `PW_CALLER` attributes, it never approves. |
| `influence.request-person` | A review request comes from a person established by the desktop: an agent can't ask itself, and a declared person isn't one. |
| `influence.request-empty` | A request covers something, or carries a note. |
| `influence.request-taken` | The first agent to take a request holds it; a second is refused and told who has it. |
| `influence.request-untaken` | Only who took a request answers it. |
| `influence.agent-bound` | An agent holds at most 200 pending proposals and makes at most 30 a minute; past that it is refused and told why. A person isn't bounded. Ownership is the stable identity in `PW_CALLER`: `PW_SESSION` and `PW_MODEL` are metadata on every revision and event, and never decide who may revise. |
| `influence.guarded` | Apply writes only the proposal's target, only while the target is exactly the revision's base (a moved span is rebased as a new revision, never relocated), at most once per revision (a retry returns the recorded outcome), and records a prepared operation first; an ACF Apply is one session transaction (blocks, removals and roots together). Recovery never touches a live reservation and never records an application the target does not hold. |
| `influence.depends` | A proposal is applied only after every proposal it `depends` on is applied. |
| `influence.outside-detected` | A target that is not the revision's base and that neither the save log (code) nor the change log (an ACF) records is assessed `diverged`, computed and never stored: outside writes are detected, not prevented. |
| `influence.conflicts-kept` | Concurrent incompatible events are reported as conflicts, never resolved by time; a conflicted proposal is not applied. |
| `influence.mapping-confirmed` | An ACF Apply whose code-mapping report has warnings or unknowns (incomplete facts coverage included) needs a confirmation naming the report's digest (candidate, packs, facts generation, warnings, unknowns, omitted counts). |
| `influence.lock-order` | A code Save or Apply takes the target's save lock, then the edits ACF; an ACF write admits inside the target's session, then records in the edits ACF. |

## Island trees (ADR 0026, built: `pw_run::tree`)

An island's tree is a folder outside every root with a history of its own, holding one selection and its closure, laid out as the
definition places its roots: [island-branches](../design/island-branches.md#the-tree-and-its-history). `.patchwork/clone.json`
records every file. The merged-down definition at its top (`Definition::merged_down`) makes the tree a Work Space of only what it
holds: no test root, no edits ACF, no references. A folder in it opens that one, since the definition at or above it comes first.

| Mark | Is | At landing |
|---|---|---|
| `own` | The selection's files, and the specs attached to it | Merges to its origin path |
| `carried` | Brought along, with its origin path | Unchanged, nothing lands. Changed, it merges to that path |
| `cut` | A subset of an origin file: the Work Space ACF | Merges back block by block |
| `island` | Made or rewritten for the tree: the definition, manifests, lock files, plugin manifests | Never lands |

An entry names `path`, `mark`, and, unless the tree made the file, `root`, `originPath`, `sha256` and `byteLength`, with
`treeSha256` and `treeByteLength` when the tree's bytes differ. An island made inside another keeps the outermost `root` and
`originPath`, and an `island` file stays `island`. Lean: `Island.lean`. Grants and landing aren't built: nothing yet enforces a mark.

## Rules

| Rule | Statement |
|---|---|
| `clone.provenance-exact` | Every file of a tree that came from a root records its origin path and exact bytes, and every tracked file has an entry. |
| `clone.references-untouched` | Making a tree writes only the tree: no root, and no reference, changes. |
| `island.closure-complete` | A tree resolves under the pack's own locked, offline resolution with no path package outside it, or it isn't made. |
| `island.landed-by-mark` | A file lands by its entry's mark at its origin, never by where it sits; one with no entry refuses the landing, and an `island` file never lands. Modelled and tested as `landing`; no landing runs yet. |
| `workspace.bytes-canonical` | Stored bytes are returned byte-for-byte. Nothing regenerates source from a syntax tree. |
| `workspace.write-is-transactional` | `write_file`/`delete_file` either produce exactly one new revision or change nothing. |
| `workspace.optimistic-concurrency` | A write names the revision it was based on; if the file changed since, the write is rejected with `conflict` (never silently merged). |
| `workspace.snapshot-isolation` | Readers see one consistent revision for the whole query, even while a writer commits. |
| `workspace.single-authority` | During a session the workspace store is the source of truth. External on-disk edits are *imported* as a revision by `patchwork sync`, never read implicitly. |
| `workspace.crossing-declared` | A dependency of one repository on another's crate is declared by a Stitch of the Work Space's Stitches ACF ([systems-and-stitches](systems-and-stitches.md#code-membership)). |
| `workspace.definition` | The Work Space definition places every block it lists: each group is a `core.group`, each placed block exists, each root has a `path` and a known `role`. Problems are reported, never fatal (the Work Space still opens). |
| `workspace.references-read-only` | Nothing writes to, builds in, or discovers plugins/ACFs from a `reference` root. |
| `workspace.publish-explicit` | Projecting the workspace store back to the working tree (`patchwork publish`) is an explicit command. |

## Endpoints it owns

`ReadFile(path, revision?) → bytes`, `WriteFile(path, bytes, baseRevision) →
revision`, `DeleteFile(path, baseRevision) → revision`, `Snapshot(revision) →
read handle`. Built: `LoadWorkspace(dir | file) → Workspace` and
`Search(Workspace, Query) → Results`, called by `sys.cli` and `sys.ui`; and, for code
tabs at file level until revisions exist, `ReadFile(path) → (text, base)` and
`WriteFile(path, text, base) → base` (`pw_store::files`): UTF-8 text only, `base` a
content fingerprint (a stale base is a `conflict`), atomic replace under the file's P1 save lock
(two saves on one base: one wins, the other is a conflict) through a per-process temporary name,
reference roots refused.
The fact catalogue's Endpoints are `sys.index`'s: `generations::open`, `Store::for_home` and
`query::read`, called by `sys.ui` and `sys.plugins` (the `patchwork:*` fact reads).

## Open questions

- Virtual filesystem projection (WinFsp / FUSE) vs synchronized working tree. Start with the
  synchronized projection; benchmark before adding a VFS.
- Garbage collection of unreachable blobs.

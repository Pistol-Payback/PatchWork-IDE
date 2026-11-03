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
  worked on as one (see *Work Space definition*). One SQLite database (`.patchwork/workspace.pwdb`, WAL mode) per workspace;
  paths are stored as `(root, relative path)`.

## Work Space definition (built)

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
  `mount::View` / `Mount`, the `acf` plugin (its functions and graph engine), `patchwork scene`,
  `validate` and `acf set` / `remove` read only ACF files, and a definition is not one. To be
  read as an ACF the Work Space **writes its view** (`Workspace::write_view`, `patchwork
  workspace --view`) as a plain ACF of the existing `core.*` block types to
  `.patchwork/workspace.view.acf` beside the definition (derived, ignored by version control,
  root paths absolute, rewritten only when it changes). The desktop writes it when the
  definition is opened and again when the definition changes, and opens that ACF.
- **Retired form.** A folder with no `patchwork.workspace.json` still loads its
  `patchwork.workspace.acf` (ADR 0018 W1a: an ACF of the `core.*` types, groups placing roots,
  Stitches owned by `core.workspace`), reported as `workspace.definition` until it is converted
  by `patchwork workspace --migrate` (writes the config and the Stitches ACF, overwriting
  neither). A preference or argument naming a missing `patchwork.workspace.acf` opens the
  definition in that folder.
- **Rebuild and Launch** (B1/L1, built: `pw_host::make`): a repo's `build` field is its
  recipe, and nothing else knows what a repository builds. `steps` (`run` argv, per-platform
  `windows` / `unix` overrides, `env`) and `outputs` (`{from, to}` files, or `{plugins: true}`:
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
  (at most 10, no repeats) and `pluginDirs` (at most 32, no repeats; non-empty replaces
  discovery; `PW_PLUGIN_DIRS` overrides it), `pluginOrder` (the load order, at most 512
  distinct ids without spaces, [plugins](plugins.md#load-order)), `defaultViews` (at most 128:
  a lowercase pattern `*.ext` → the render plugin it opens in), and the General settings:
  `density` (`compact` | `comfortable`), `showDiagnostics` (the header's Warnings summary) and
  `autosaveMinutes` (0 off, else 1 to 1440). Every field is checked on load and on save: a file
  that breaks a rule is not used (defaults stand in, Settings reports why) and a change that
  breaks one is not written. Version 1 is migrated on load (the General settings take their
  defaults: compact, shown, 20 minutes); any other version is not used. Beside it:
  `script-categories.json` (`pw_store::script_categories`, Nif Kit's script organization: the
  user's flat, ordered categories of script ids, version 1, at most 256 categories, 20,000
  memberships and 1 MiB; writes compare the committed revision, a malformed record is reported
  and never replaced; presentation only) and `backups/` (`pw_store::backups`: autosave copies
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
  Its Systems claim another primary root's files by a **root-qualified path** (`plugins:acf/**`,
  `pw_store::workspace::split_qualified`; a bare path is the file's own, *home*, root). Its code
  (`pw_store::search::code_files_for`) is every primary root's files, other roots' qualified by
  their id (any other ACF: its home root plus every primary root its claims name,
  `claimed_roots`), and the language pack indexes each root and joins the facts
  (`pw_index::workspace_facts`, with its incremental `workspace_facts_update`), so a call from one
  repository into another is an ordinary crossing for `patchwork check`, session plans, Runs and
  the desktop. A root the pack cannot index is a problem on the whole inventory; a crate found
  in two roots is a crate-scoped problem and its items are not bound. A root id may not be a
  selector prefix (`rust`, `SELECTOR_PREFIXES`). The view shows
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
  A primary root that directly holds plugin folders (a plugins repository) is itself a plugin
  folder; otherwise folders named `plugins` within two levels are. Tools and tests find
  plugins only this way (`pw_store::workspace::plugin_dirs_near`), never by a fixed path.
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
`acf` plugin's registered functions); Nif Kit's `DocumentSession` for ACF files.

- **View:** a bounded read-only look at an ACF (either encoding), indexed by key with incoming
  links; never the basis of a save.
- **Mount:** an editable session. A binary file is promoted only if it re-encodes to its exact
  bytes (`encoding.fidelity`). Every edit (upsert blocks and roots, or remove blocks) names the
  revision it is based on, is validated as a whole candidate (the block model with the
  repositories its links reach, `mounts_for`), and is admitted atomically or not at all. Blocks the
  installed plugins cannot interpret are frozen: never upserted, and nothing is removed while any
  exist (they pin the block order). Session handles (slot, generation) survive saves and other
  blocks' removal and go stale when their own block is removed.
- **Save:** two-phase. `prepare_save` encodes the current revision in the file's encoding (JSON
  line-preserving against the text last read, binary with its recorded tables) into a token bound
  to that revision and the disk baseline; `complete_save` writes only if the file on disk is still
  that baseline, through a temporary file and a rename, never in a reference root, then makes the
  bytes the new baseline. Edits made after the prepare stay unsaved.

| Rule | Statement |
|---|---|
| `session.stale-revision` | An edit based on an older revision is refused. |
| `session.frozen` | A frozen block is never edited, and nothing is removed while frozen blocks exist. |
| `session.unknown-key` | A removal names existing blocks. |
| `workspace.optimistic-concurrency` (applies) | A save is refused when the file changed on disk since it was mounted. |

## Rules

| Rule | Statement |
|---|---|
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
content fingerprint (a stale base is a `conflict`), atomic replace, reference roots refused.

## Open questions

- Virtual filesystem projection (WinFsp / FUSE) vs synchronized working tree. Start with the
  synchronized projection; benchmark before adding a VFS.
- Garbage collection of unreachable blobs.

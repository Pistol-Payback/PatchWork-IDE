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

`patchwork.workspace.acf` at the Work Space folder (ADR 0018; ADR 0007's
`patchwork.workspace.json` still loads when there is no `.acf`). It is an ACF of the built-in
types, so it loads before any plugin is found
([design §3](../design/clone-merge-build.md)):

```json
{ "schemaVersion": 1, "roots": ["ws"], "blocks": [
  {"id": "ws", "type": "core.workspace", "name": "PatchWork",
   "links": {"roots": ["patchwork", "plugins"], "groups": ["grp.patchwork", "grp.plugins", "grp.references"]}},
  {"id": "grp.patchwork", "type": "core.group", "name": "Patchwork", "links": {"includes": ["patchwork"]}},
  {"id": "patchwork", "type": "core.repo", "name": "PatchWork",
   "fields": {"path": ".", "role": "primary", "vcs": "git", "exclude": ["references", "target"]},
   "links": {"architecture": ["patchwork.architecture"]}},
  {"id": "patchwork.architecture", "type": "core.acf", "fields": {"path": "architecture/patchwork.acf"}},
  {"id": "refs", "type": "core.acf",
   "fields": {"path": "references/manifest.json", "format": "reference-manifest", "clones": "references"}}, ...] }
```

- **Blocks.** `core.workspace` owns its roots (`roots`) and lists its groups (`groups`, in the
  Explorer's order). A `core.root` (or a `core.repo`, which *is a* root with `vcs` and
  `remote`) has `path` (relative to the definition, or absolute), `role`, `exclude`, `summary`
  and its own ACFs (`architecture` → `core.acf`). A root's block id is its root id. A
  `core.group` places any block (`includes`), groups inside groups flatten into the outermost
  one, and a root in several groups is listed under the first. A `core.acf` in the
  `reference-manifest` format is the reference library. Roots the Work Space owns but no group
  places get a group of their own. What the loader cannot place (a missing block, a wrong
  type, an ACF the Explorer does not list yet) is a problem, and `patchwork check` reports it
  (`workspace.definition`) along with the block-model rules on the file.
- **Stitches between repositories** (W1c): `core.workspace` owns them (`stitches`); their links
  name blocks of the repositories' ACFs by qualifier (`patchwork/sys.plugins`), checked on the
  composition ([block-model](block-model.md#mounted-acfs-adr-0018-w1c)).

- **Groups** (ADR 0016; in the ACF, `core.group` blocks): roots are arranged in named groups — any string (`Patchwork`,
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

## Rules

| Rule | Statement |
|---|---|
| `workspace.bytes-canonical` | Stored bytes are returned byte-for-byte. Nothing regenerates source from a syntax tree. |
| `workspace.write-is-transactional` | `write_file`/`delete_file` either produce exactly one new revision or change nothing. |
| `workspace.optimistic-concurrency` | A write names the revision it was based on; if the file changed since, the write is rejected with `conflict` (never silently merged). |
| `workspace.snapshot-isolation` | Readers see one consistent revision for the whole query, even while a writer commits. |
| `workspace.single-authority` | During a session the workspace store is the source of truth. External on-disk edits are *imported* as a revision by `patchwork sync`, never read implicitly. |
| `workspace.crossing-declared` | A dependency of one repository on another's crate is declared by a Stitch of the Work Space ACF ([systems-and-stitches](systems-and-stitches.md#code-membership)). |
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

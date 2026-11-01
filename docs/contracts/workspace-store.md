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

`patchwork.workspace.json` at the Work Space folder (ADR 0007):

```json
{ "workspaceVersion": 1, "name": "PatchWork",
  "groups": [
    { "name": "Patchwork", "roots": [ { "id": "patchwork", "path": ".", "role": "primary",
                                        "exclude": ["references", "target"] } ] },
    { "name": "Plugins", "roots": [ { "id": "plugins", "path": "../PatchWork-Plugins",
                                      "role": "primary" } ] },
    { "name": "References",
      "referenceManifest": { "path": "references/manifest.json", "clones": "references" } } ] }
```

- **Groups** (ADR 0016): roots are arranged in named groups — any string (`Patchwork`,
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

# Contract: Workspace store

Normative for `sys.workspace` (`crates/pw-store`). Work Space definitions and search are built
(ADR 0007); the revisioned store below is planned.

## Model

- **Blob** — exact file bytes. Stored once per distinct content, keyed by BLAKE3 hash (an internal detail: it dedupes unchanged files across revisions and gives the indexer a stable cache key).
- **Tree** — `path → blob hash` map for one revision.
- **Revision** — monotonically increasing integer; `{ id, parent, tree, author, message, time }`.
  `author` is `user`, `agent:<session>` or `import`.
- **Workspace** — a Nif Kit Work Space: a named set of folder roots from anywhere on disk,
  worked on as one (see *Work Space definition*). One SQLite database (`.patchwork/workspace.pwdb`, WAL mode) per workspace;
  paths are stored as `(root, relative path)`.

## Work Space definition (built)

`patchwork.workspace.json` at the Work Space folder (ADR 0007):

```json
{ "workspaceVersion": 1, "name": "PatchWork",
  "roots": [ { "id": "patchwork", "path": ".", "role": "primary",
               "exclude": ["references", "target"] } ],
  "referenceManifest": { "path": "references/manifest.json", "clones": "references" } }
```

- **Roles:** `primary` — the code being built; ACF files and plugins are discovered only here.
  `reference` — read-only material; shown and searched, never discovered, built or written.
- `referenceManifest` adds one reference root per manifest entry (clones folder overridable with
  `PW_REFERENCES_DIR`; a `local` path in the manifest is used as is).
- `exclude` hides root-relative folders from listing, discovery and search.
- Without a definition, a folder is a Work Space with one implicit primary root. Problems
  (duplicate ids, unreadable manifest) are reported, never fatal.
- **Search** (`pw_store::search`): paths (every term) and contents (whole query per line), smart
  case, filters by role and root id; bounded (default 200 hits, 1 MiB per file, 200k files per
  root, 20 hits per file; binary, `.git`, `target`, `node_modules`, `.lake` skipped); reports
  `truncated` and `rootsMissing`. CLI and desktop call the same function.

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

## Stitches it owns

`Stitch_ReadFile(path, revision?) → bytes`, `Stitch_WriteFile(path, bytes, baseRevision) →
revision`, `Stitch_DeleteFile(path, baseRevision) → revision`, `Stitch_Snapshot(revision) →
read handle`. Built: `Stitch_LoadWorkspace(dir | file) → Workspace` and
`Stitch_Search(Workspace, Query) → Results`, called by `sys.cli` and `sys.ui`; and, for code
tabs at file level until revisions exist, `Stitch_ReadFile(path) → (text, base)` and
`Stitch_WriteFile(path, text, base) → base` (`pw_store::files`): UTF-8 text only, `base` a
content fingerprint (a stale base is a `conflict`), atomic replace, reference roots refused.

## Open questions

- Virtual filesystem projection (WinFsp / FUSE) vs synchronized working tree. Start with the
  synchronized projection; benchmark before adding a VFS.
- Garbage collection of unreachable blobs.

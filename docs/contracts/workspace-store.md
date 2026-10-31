# Contract: Workspace store

Normative for `sys.workspace` (`crates/pw-store`, planned).

## Model

- **Blob** — exact file bytes. Stored once per distinct content, keyed by BLAKE3 hash (an internal detail: it dedupes unchanged files across revisions and gives the indexer a stable cache key).
- **Tree** — `path → blob hash` map for one revision.
- **Revision** — monotonically increasing integer; `{ id, parent, tree, author, message, time }`.
  `author` is `user`, `agent:<session>` or `import`.
- **Workspace** — a Nif Kit Work Space: a named set of folder roots from anywhere on disk,
  worked on as one. One SQLite database (`.patchwork/workspace.pwdb`, WAL mode) per workspace;
  paths are stored as `(root, relative path)`.

## Rules

| Rule | Statement |
|---|---|
| `workspace.bytes-canonical` | Stored bytes are returned byte-for-byte. Nothing regenerates source from a syntax tree. |
| `workspace.write-is-transactional` | `write_file`/`delete_file` either produce exactly one new revision or change nothing. |
| `workspace.optimistic-concurrency` | A write names the revision it was based on; if the file changed since, the write is rejected with `conflict` (never silently merged). |
| `workspace.snapshot-isolation` | Readers see one consistent revision for the whole query, even while a writer commits. |
| `workspace.single-authority` | During a session the workspace store is the source of truth. External on-disk edits are *imported* as a revision by `patchwork sync`, never read implicitly. |
| `workspace.publish-explicit` | Projecting the workspace store back to the working tree (`patchwork publish`) is an explicit command. |

## Stitches it owns

`Stitch_ReadFile(path, revision?) → bytes`, `Stitch_WriteFile(path, bytes, baseRevision) →
revision`, `Stitch_DeleteFile(path, baseRevision) → revision`, `Stitch_Snapshot(revision) →
read handle`.

## Open questions

- Virtual filesystem projection (WinFsp / FUSE) vs synchronized working tree. Start with the
  synchronized projection; benchmark before adding a VFS.
- Garbage collection of unreachable blobs.

# ADR 0007 — Work Spaces: one project and its reference material, worked on as one

- **Status:** accepted
- **Date:** 2026-10-31
- **Contract:** [`docs/contracts/workspace-store.md`](../contracts/workspace-store.md) (Work Space definition)
- **Refines:** ADR 0002 (Nif Kit Work Spaces), ADR 0006 §6 (reference library).

## Context

A Nif Kit Work Space is a named set of folder roots from anywhere on disk, worked on as one.
PatchWork now has its own code and 38 cloned reference projects (`references/`). Treated as one
folder, the clones swamp ACF and plugin discovery and the Explorer; treated as unrelated folders,
neither a person nor an AI can ask one question across the project *and* the material it is built
from. This is the problem Work Spaces solve.

## Decisions

1. **A Work Space definition file**, `patchwork.workspace.json`, names the Work Space and its
   roots. Each root has an `id`, a `path` (absolute, or relative to the file), a **role** and an
   optional `exclude` list of root-relative folders.
2. **Two roles.** `primary` roots hold the code being built: ACF files, plugins and (later)
   indexing come only from primary roots. `reference` roots are **read-only** material, shown and
   searched but never discovered for plugins or ACFs, built, or written.
3. **Reference roots come from the reference manifest** (`referenceManifest`:
   `references/manifest.json`, clones in `references/` or `$PW_REFERENCES_DIR`), so the reference
   library and the Work Space never disagree. A primary root excludes the folder the clones live in.
4. **No definition, no surprise:** a folder without a definition is a Work Space with one implicit
   primary root. Desktop and CLI look for the definition at or above the given folder.
5. **One search for people and AI.** `pw_store::search` is a bounded path and content search across
   roots (filter by role or root id; results carry the root id; truncation and missing roots are
   reported). The CLI (`patchwork search`) and the desktop Explorer call the same function.
6. **`patchwork workspace`** prints the roots with roles and whether each exists, so an AI agent
   can orient in one call.

## Consequences

- `crates/pw-store` gains `workspace` and `search`; the revisioned store (blobs, revisions) lands
  in the same crate later and stores paths as `(root, relative path)`.
- The Explorer shows primary roots, then a collapsible **References** group of read-only roots.
- Editing roots from the UI, per-root indexing and reference roots outside the manifest are
  future work.

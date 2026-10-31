# Design (open): concepts ↔ files in the Explorer

- **Status:** open — needs planning before any implementation.
- **Raised:** 2026-10-31, by the project owner.

## The idea

The Workspace tab is the main IDE surface: the Explorer shows the whole repository, the render
window and Concept Tree show concepts (ACF blocks). Selecting a concept could **filter or
highlight the Explorer** to the files that concept covers — select the *Workspace Store* System
and see only `crates/pw-store/**`; select a Stitch and see the files that define and call it.
The reverse direction matters too: select a file and see which concepts claim it.

## What the model already offers

| Source | Gives | Precision |
|---|---|---|
| `architecture.system.paths` (globs) | Files a System claims | Declared, coarse |
| `architecture.system.members` links | Any blocks (modules, files) inside a System | Declared, precise |
| `core.file` / `code.source-file` blocks (`path` field) | A block *is* a file | Exact |
| `architecture.stitch.symbol` + `implementation` link | The callable behind a Stitch | Exact once indexed |
| `code.call-site` → `target` (indexer, planned) | Files that call a Stitch | Derived |

## Questions to settle

1. **Mapping authority.** Is a concept's file set declared (globs, `members`), derived (indexer:
   symbols → files), or both — and which wins when they disagree? Where do disagreements surface
   (likely as `stitch.undeclared` / `system.unclaimed-file` style diagnostics)?
2. **Generic, not System-specific.** The mapping must come from plugin data, not code that knows
   "System". Candidate: a block-pack declaration such as `"fileScope": { "field": "paths" }` or
   `{ "link": "members" }`, so any plugin type (an AWS Lambda's handler file, a test's file) can
   participate.
3. **Filter vs highlight.** Hide non-matching files (focus) or dim them (context)? Persist the
   filter while navigating, or follow the current selection? How does the user clear it?
4. **Multiple Work Space roots.** Globs are root-relative today; which root does a concept's
   `paths` resolve against when several roots are open?
5. **Overlap and gaps.** Files claimed by two Systems; files claimed by none (an "unowned"
   view is itself useful to agents and to architecture contracts).
6. **Scale and freshness.** Glob matching over a large tree must be incremental and bounded;
   results must name the workspace revision they were computed for (`index.revision-stamped`).
7. **Reverse lookup.** File → concepts needs an index (path → blocks), probably maintained by
   `sys.index` alongside the code graph rather than recomputed per click.
8. **Agents.** The same mapping should be a CLI query (`patchwork files <block>`,
   `patchwork owners <path>`) so agents and the UI agree.

## Not decided

Data format, ownership (`sys.index` vs `sys.core`), UI affordance, and whether this is a
Workspace-store concern. Next step: a short ADR after the workspace store and indexer exist.

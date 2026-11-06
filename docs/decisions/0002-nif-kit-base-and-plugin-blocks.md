# ADR 0002 — Nif Kit is the base; block types come from plugins

- **Status:** accepted
- **Date:** 2026-10-31
- **Supersedes:** ADR 0001 decision 2 (Monaco); refines ADR 0001 decision 1.

## Context

Nif Kit already has almost all of PatchWork's architecture: Work Spaces (a collection of
folders from different places worked on as one), a block tree with typed links and bounded
walks, Nif Script for traversing and editing that tree, plugins with per-plugin admission,
and a shared CodeMirror-based text editor (`vendor/shared-text-editor`,
`@mods-in-exile/text-editor`). Statistical analysis, control flow, Systems and Stitches, and
distributed systems are all concepts that map naturally onto block trees.

The first iteration hard-coded code block kinds in `pw_core::blocks` (mirroring Nif Kit's
static NIF kind table). That fixes PatchWork's ontology in Rust and makes every new concept a
core change.

## Decisions

1. **Port Nif Kit, don't reinvent.** Work Spaces, block graph, walks, Nif Script (as
   PatchScript), plugin manifests/admission, UI lanes and the shared text editor are ported
   with their contracts and tests. Divergences need an ADR.
2. **Block types are data.** The core ships only `core.abstract`, `core.workspace`,
   `core.root`, `core.folder`, `core.file`. Every other type is declared in a plugin's block
   pack (`schemas/block-pack.schema.json`) and registered at load time. The registry stays the
   single authority for walking links.
3. **Abstract blocks are the foundation.** `core.abstract` can be instantiated with any fields
   and linked to anything, so a user or agent can map a concept immediately; typed blocks come
   later by promotion. How a repository is mapped is left to its people and agents.
4. **Default plugins ship the common concepts:** architecture (Systems/Stitches), code, flow,
   evidence/statistics, distributed systems. Users reuse them through templates rather than
   parallel types. *(ADR 0031: there is no `extends`.)*
5. **Main text editor = Nif Kit's shared text editor** (CodeMirror 6), consumed as a
   hash-checked vendor snapshot like Nif Kit does. Its models read/write through the
   workspace store.

## Consequences

- `pw_core::blocks` (static enum + `LINKS`) is removed; `pw_core::registry` and
  `pw_core::acf` replace it; `pw-plugins` loads packs.
- The System/Stitch checker became pack data (required and distinct links); PatchWork's own
  architecture is the ACF `architecture/patchwork.acf`.
- Lean currently models only the System graph; the generic registry/document rules need a
  Lean model (roadmap).

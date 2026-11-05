# ADR 0003 — ACF files and render profiles

- **Status:** accepted; **amended by ADR 0019**: ACF is a binary encoding, and JSON is import and
  export only. Decision 1's "JSON" no longer holds.
- **Date:** 2026-10-31

## Context

Nif Kit's render window is passed a NIF and draws it through a render plugin selected by a
render profile, with admission, a fallback and core-owned selection. PatchWork's block files
play the role NIFs play in Nif Kit, and need user-definable visuals because their block types
are user-definable.

## Decisions

1. The block file format is the **ACF — Abstract Concept File** (`.acf`, JSON,
   `schemas/acf.schema.json`; Rust `pw_core::acf::ConceptFile`). It replaces the term "block
   document".
2. The render window takes an ACF. Nif Kit's render plugin architecture is kept as is:
   closed registry of render plugins, data-only profiles from plugins, admission, default
   choice, fallback, core-owned picking, Rust-owned selection.
3. The default architecture plugin ships the `knowledge-graph` profile for Systems and
   Stitches. Clicking a Stitch selects the Stitch block: the Concept Tree (right rail, Nif
   Kit's Block Tree) reveals it and Block Details shows it where Nif Kit shows a NIF block.
4. Rust validates profiles against the block registry and decides admission and the default,
   so the CLI and agents see exactly what the UI will draw.

## Consequences

- ADR 0004 moves render plugins from TypeScript to Rust (`crates/pw-render`).
- `patchwork render-profiles [file.acf]` exposes admission to agents.
- "System Tree" is the Concept Tree rooted at Systems; the UI has no System-specific panels.

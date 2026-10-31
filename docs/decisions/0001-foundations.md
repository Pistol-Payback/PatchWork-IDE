# ADR 0001 — Foundations

- **Status:** accepted
- **Date:** 2026-10-31

## Context

PatchWork adapts Nif Kit's block-graph IDE to source code and must serve AI agents first
(CLI, structured output) and humans second (visual System graph). Design inputs: Nif Kit
(`J:\NifKit\NifKit`), VS Code as editor reference, and two design conversations on code
graphs and verification (summarised in `docs/references/design-conversations.md`).

## Decisions

1. *(Amended by ADR 0004: native Rust first; TS only as DOM glue.)* **Rust core, Tauri 2 desktop, TS + htmx UI** — identical stack to Nif Kit so its crates,
   UI renderers, Nif Script engine and plugin admission can be ported rather than rewritten.
   Toolchain pinned to Rust 1.94.0.
2. *(Superseded by ADR 0002: Nif Kit's shared text editor.)* **Monaco for code editing** — VS Code's editor component, so editing behaviour matches
   the reference IDE without embedding VS Code.
3. **Workspace store on SQLite (WAL), blobs deduplicated by BLAKE3 hash** — multi-process readers with one writer
   suits many short-lived agent CLI calls; snapshot isolation gives per-query revision
   consistency. Source bytes are canonical; the graph is derived. Revisit (LMDB, Flatgraph-
   style columnar adjacency) only with benchmarks.
4. **Tree-sitter for syntax, SCIP for semantics, demand-driven deep analysis** — cheap
   repository-wide index first; CFG/data flow computed per function on request and cached
   against the revision. Every result states which level resolved it.
5. **Lean 4 for proofs, core library only** — the System-graph model is small; Mathlib is
   added only when a proof needs it (new ADR).
6. **Bend for parallel analytics, optional** — fold-shaped statistical kernels; the Rust
   engine must remain correct without Bend installed.
7. **Agent interface = CLI JSON envelope; MCP is a thin bridge** — one Rust function per
   operation, shared by CLI, MCP and UI.

## Consequences

- Porting from Nif Kit is the default; divergences must be justified in an ADR.
- Every planned crate starts by stating its Stitches in `architecture/patchwork.acf`.

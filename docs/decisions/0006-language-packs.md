# ADR 0006 — Language packs: wrap existing tools behind one protocol

- **Status:** accepted
- **Date:** 2026-10-31
- **Design:** [`docs/design/language-packs.md`](../design/language-packs.md)
- **Refines:** ADR 0001 §4 (tree-sitter, SCIP, demand-driven deep analysis).

## Context

Isolation is first class (ADR 0005), and compiling an isolated island is where control-flow
mapping comes in. Languages differ in symbols, control flow and — most of all — in how a subset of
a program can be compiled with dependencies cut. The design research identified mature tools for
each part (tree-sitter, SCIP indexers, rust-analyzer, Joern, Fraunhofer CPG, CodeQL, Clang) and
warned against writing analyzers from scratch.

## Decisions

1. **Three jobs, separately declared:** *cut* (symbols/calls → island membership and derived
   Stitches), *build* (compile an island with outbound Stitches cut), *flow* (CFG / data flow).
2. **One plugin protocol — language packs** — native packages speaking typed JSON-RPC over stdio,
   with capabilities `syntax`, `symbols`, `flow`, `build-island`, `interpose`, `harness`. Every
   result carries revision, tier (`syntax | semantic | deep`), tool version and unknowns.
3. **Packs wrap existing tools.** Initial choices: tree-sitter (syntax, all languages), SCIP
   indexers (symbols), Charon for Rust flow, Clang for C/C++ flow, Joern as an optional heavy
   fallback. The core contains no language-specific logic.
4. **Packs plan builds; `pw-run` executes them** in the session sandbox and reports the
   enforcement tier per Stitch. Uncuttable dependencies are reported at E0, never hidden.
5. **Rust first** (PatchWork dogfoods it), then TypeScript. Charon → **Aeneas** → Lean is a
   research track toward proofs about real island code.
6. **A local reference library** (`references/manifest.json`, `scripts/references.ps1`, skill
   `reference-library`) keeps the researched projects' source at hand for building packs.

## Consequences

- `sys.index` hosts packs and owns derived facts; packs stay stateless between requests.
- New schema `language-pack.schema.json`; manifest adapter `languagePack`.
- Phases L1–L6 (+ research track R) in the design; L2/L3 also unlock ADR 0005 phases V3 and V5.

# Language references (language packs: syntax, symbols, flow, build)

Paths are relative to `references/<id>/` (or `$PW_REFERENCES_DIR/<id>/`). Surveyed 2026-10-31
at the commits in `references/lock.json`; every path was checked to exist.

## tree-sitter — `syntax` tier
Incremental parsing library; C core (`lib/src`), Rust CLI/bindings. MIT. Workspace 0.28.0 (rust-version 1.90).
- `lib/include/tree_sitter/api.h` — C API: parser, tree, edits, queries.
- `lib/binding_rust/lib.rs` — the Rust binding PatchWork would use (`wasm_language.rs`: optional WASM grammars).
- `lib/src/query.c`, `lib/src/get_changed_ranges.c` — query engine; incremental re-parse diffing.
- `docs/src/using-parsers/queries/{1-syntax,2-operators,3-predicates-and-directives,4-api}.md`, `docs/src/using-parsers/3-advanced-parsing.md` — query language, editing/incremental parsing.
- `crates/tags/src/tags.rs`, `docs/src/4-code-navigation.md` — definition/reference tagging from queries: cheap heuristic call edges.
- `crates/loader`, `crates/generate` — loading/compiling grammars at runtime.
- Gotcha: grammars live in separate repos (tree-sitter-rust, …), not here.

## scip — `symbols` tier format
Protobuf schema + Go CLI + bindings (Rust, Go, TS, Java, Kotlin, .NET, Haskell). Apache-2.0.
- `scip.proto` — the format; symbol grammar `<scheme> ' ' <package> ' ' (<descriptor>)+ | 'local '…` (~line 157); `Occurrence` (with `enclosing_range`) and `Relationship` give call edges.
- `bindings/rust/src/symbol.rs` — moniker parse/format; `bindings/rust/src/generated` — prost types.
- `docs/DESIGN.md`, `docs/scip.md` — design rationale, schema docs.
- `docs/CLI.md`, `cmd/scip/` — `lint`, `print`, `snapshot`, `test`, `stats`: validate ingested indexes.
- `docs/test_file_format.md`, `reprolang/` — snapshot test format; toy reference indexer.
- Gotcha: CLI needs Go; the Rust binding is its own crate.

## scip-typescript — TS/JS symbols
TypeScript on the TS compiler API. Apache-2.0.
- `src/main.ts`, `src/CommandLineOptions.ts` — entry and flags.
- `src/ProjectIndexer.ts`, `src/FileIndexer.ts` — tsconfig-driven indexing, per-file occurrences.
- `src/ScipSymbol.ts`, `src/Descriptor.ts` — moniker construction.
- `src/inferTsconfig.ts` — projects without tsconfig. `snapshots/` — golden outputs.
- Gotcha: Node 22/24; needs `npm install` in the indexed project.

## scip-clang — C/C++ symbols
C++ on Clang 21. Apache-2.0. Beta.
- `indexer/main.cc`, `indexer/Driver.cc`, `indexer/Worker.cc` — multi-process driver/workers.
- `indexer/SymbolFormatter.cc`, `indexer/SymbolName.cc` — monikers.
- `indexer/CompilationDatabase.cc` — consumes `compile_commands.json`.
- `docs/Design.md`, `docs/IndexingProjects.md`, `docs/CrossRepo.md`.
- Gotchas: needs a JSON compilation database; releases only x86_64 Linux / arm64 macOS (**no Windows binary**); Bazel build; no precompiled headers.

## scip-python — Python symbols
Sourcegraph's Pyright fork emitting SCIP; TypeScript. MIT.
- `packages/pyright-scip/src/main.ts`, `MainCommand.ts` — CLI.
- `packages/pyright-scip/src/indexer.ts`, `treeVisitor.ts` — AST walk emitting occurrences.
- `packages/pyright-scip/src/ScipSymbol.ts`, `symbols.ts` — monikers. `packages/pyright-internal/` — vendored Pyright.
- Gotchas: Python 3.10+, Node 16+; uses pip for package versions (`--environment` to override); may need `NODE_OPTIONS` for memory; lags upstream (`pyright-last-sync`).

## rust-analyzer — Rust symbols, VFS, incremental model
Rust language server; MIT/Apache-2.0; rust-version 1.98; salsa 0.28.5.
- `crates/rust-analyzer/src/cli/scip.rs` (~1.1k lines) — the `scip` command: direct template for the Rust pack's `symbols`. Neighbours: `crates/rust-analyzer/src/cli/{lsif,symbols,flags}.rs`.
- `docs/book/src/contributing/architecture.md` — crate layering, salsa (~line 138), VFS invariants (~line 285).
- `crates/vfs/src/{lib.rs,loader.rs,file_set.rs}`, `crates/vfs-notify` — virtual file system.
- `crates/base-db`, `crates/hir`, `crates/ide-db` — salsa database and semantic model (call edges).
- `crates/load-cargo`, `crates/project-model` — headless Cargo workspace loading.
- Gotcha: internal crates are not a stable API; prefer the `scip` CLI output.

## salsa — incremental recomputation
Rust; MIT/Apache-2.0; 0.28.5; MSRV 1.95 (toolchain file 1.99).
- `book/src/overview.md`, `book/src/how_salsa_works.md`, `book/src/tutorial/` — inputs, tracked functions, revisions.
- `book/src/plumbing/{database,maybe_changed_after,cycles,fetch}.md` — internals.
- `book/src/cycles.md` — cycle handling (recursive System graphs).
- `examples/calc`, `examples/lazy-input` — minimal databases; `lazy-input` = file-watching inputs.

## charon — Rust MIR / CFG (`flow` tier for Rust)
rustc driver exporting a crate (types, functions, traits, simplified MIR) to JSON `.llbc`; Rust (+ OCaml bindings `charon-ml`). Apache-2.0.
- `charon/src/ast/bodies/unstructured.rs` (ULLBC = CFG form), `charon/src/ast/bodies/structured.rs` (LLBC), `charon/src/ast/krate.rs`, `charon/src/export.rs` — output schema; load with `serde_json::from_reader::<charon_lib::export::CrateData>`.
- `charon/src/bin/charon/cli.rs`, `docs/usage.md` — `charon cargo …`, `--mir` level, ullbc/print options.
- `charon/src/transform/` (`control_flow`, `resugar`, …), `docs/transformations.md` — ULLBC→LLBC passes.
- `docs/output-choices/control-flow.md`, `docs/what_charon_translates.md`, `docs/limitations.md` — what you get and don't.
- `charon/src/name_matcher/` — pattern matching on item names (selecting a System's items).
- Gotchas: pinned **`nightly-2026-09-17` + `rustc-dev`**; README says beta, breaking changes planned. On Windows the root `rust-toolchain` symlink is a text stub (symlinks not preserved). OCaml only for `charon-ml`.

## aeneas — Rust → Lean (research track R)
Translates Charon LLBC to F*/Coq/HOL4/**Lean**; OCaml (dune). Apache-2.0.
- `src/Main.ml`, `src/Translate.ml` — entry (`aeneas -backend lean FILE.llbc`).
- `src/llbc/LlbcOfJson.ml` — second reader of Charon's JSON format.
- `src/extract/ExtractBuiltinLean.ml`, `src/extract/Extract.ml` — Lean emission.
- `backends/lean/` (`Aeneas.lean`, `lakefile.lean`, `lean-toolchain`) — pins **Lean v4.35.0, the same toolchain as PatchWork's proofs**.
- `documentation/{getting-started,aeneas-overview,emit-json,proof-strategies}.md`.
- Gotchas: OCaml 5 + opam; a Charon checkout must sit at the commit in `charon-pin` (`7b462d91…`, `make setup-charon`); inputs via `charon cargo --preset=aeneas`.

## d3-force — force-directed simulation
JavaScript; ISC. The model for the `acf-graph` plugin's `graph::sim` (the live knowledge graph; `pw_render::sim` until phase C2).
- `src/simulation.js` — alpha cooling (`alphaDecay`, `alphaTarget`, `alphaMin`), velocity decay, pinned `fx`/`fy`, `tick`.
- `src/{manyBody,link,collide,x,y}.js` — the forces: Barnes–Hut charge, degree-weighted springs with bias, collision radii, axis pulls.
- `src/{jiggle,lcg}.js` — deterministic jitter for coincident nodes.

## d3-quadtree — spatial index for d3-force
JavaScript; ISC.
- `src/quadtree.js`, `src/visit.js`, `src/visitAfter.js` — the Barnes–Hut traversal `manyBody.js` and `collide.js` use (for graphs larger than PatchWork's exact O(n²) forces handle).

## neo4j-browser — the Neo4j graph feel
TypeScript/React; **GPL-3.0: read, don't vendor**.
- `src/neo4j-arc/graph-visualization/constants.ts` — velocity decay 0.4, charge −400, centre 0.03, collide r+25, link r+r+90, drag alpha 0.8 / target 0.09.
- `src/neo4j-arc/graph-visualization/GraphVisualizer/Graph/visualization/ForceSimulation.ts` — precompute ≤ 300 ticks / 250 ms, then animate.
- `src/neo4j-arc/graph-visualization/GraphVisualizer/Graph/visualization/mouseEventHandlers.ts` — drag tolerance, reheat, pin on drop, hover pin.

## vscode — IDE reference
Code - OSS; TypeScript/Electron; MIT. Very large.
- `src/vscode-dts/vscode.d.ts` — stable extension API (`registerTreeDataProvider` ~line 11695; `workspace.fs` / `FileSystemProvider`).
- `src/vscode-dts/vscode.proposed.*.d.ts` (186) — e.g. `resolvers`, `fileSearchProvider`, `treeViewReveal`.
- `src/vs/workbench/contrib/files/browser/views/explorerView.ts` — the Explorer.
- `extensions/` — built-ins (`extensions/rust` is only a TextMate grammar).
- `AGENTS.md`, `CONTRIBUTING.md`.

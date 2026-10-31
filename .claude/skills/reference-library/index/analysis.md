# Analysis references (code graphs, CFG/data flow, storage, impact)

Paths are relative to `references/<id>/`. Surveyed 2026-10-31; every path was checked to exist.
**License column matters:** read everything, copy only from permissive licenses.

## joern — code property graph platform (Scala 3; Apache-2.0)
flatgraph store (since v4), Scala query DSL; ~99 MB.
- `joern-cli/frontends/` — c2cpg, javasrc2cpg, jssrc2cpg, pysrc2cpg, gosrc2cpg, **rust2cpg**, swiftsrc2cpg, kotlin2cpg, php2cpg, rubysrc2cpg, csharpsrc2cpg, abap2cpg, jimple2cpg, ghidra2cpg, x2cpg: a model for language packs.
- `joern-cli/frontends/x2cpg/src/main/scala/io/joern/x2cpg/passes/controlflow/cfgcreation/CfgCreator.scala` — shared CFG builder.
- `joern-cli/frontends/x2cpg/src/main/scala/io/joern/x2cpg/passes/controlflow/cfgdominator/` — dominators and frontiers; `joern-cli/frontends/x2cpg/src/main/scala/io/joern/x2cpg/passes/controlflow/codepencegraph/CdgPass.scala` — control dependence.
- `dataflowengineoss/src/main/scala/io/joern/dataflowengineoss/queryengine/{Engine,TaskSolver}.scala` — taint/reachability; `dataflowengineoss/src/main/scala/io/joern/dataflowengineoss/slicing/`; `dataflowengineoss/src/main/scala/io/joern/dataflowengineoss/DefaultSemantics.scala`.
- `semanticcpg/src/main/scala/io/shiftleft/semanticcpg/` — query-language layers, overlays. `joern-cli/src/universal/schema-extender/`.
- Gotchas: node/edge schema lives in the external `codepropertygraph` library (`cpgVersion` 1.7.79 in `build.sbt`); JDK 21; sbt/Bazel.

## fraunhofer-cpg — CPG library (Kotlin/JVM; Apache-2.0)
EOG, DFG, CDG, PDG; Neo4j persistence; ~94 MB.
- `docs/docs/CPG/specs/{eog,dfg,pdg,graph,overlays,inference,dfg-function-summaries}.md` — formal node/edge specs (best spec reference for `flow.*` types).
- `docs/docs/CPG/impl/{language,passes}.md` — frontend contract and pass pipeline.
- `cpg-core/src/main/kotlin/de/fraunhofer/aisec/cpg/passes/` — `EvaluationOrderGraphPass`, `ControlDependenceGraphPass`, `ProgramDependenceGraphPass`, `ControlFlowSensitiveDFGPass`, `PointsToPass`, `SymbolResolver`.
- `cpg-core/src/main/kotlin/de/fraunhofer/aisec/cpg/assumptions/Assumption.kt`, `cpg-core/src/main/kotlin/de/fraunhofer/aisec/cpg/graph/ProblemNode.kt` — assumptions and unknowns (evidence/unknowns reporting).
- `cpg-language-{cxx,java,go,python,rust,typescript,llvm,jvm,ruby,ini}/`; `cpg-concepts/` — semantic "concepts" overlay.
- Gotchas: Gradle; frontends enabled via `gradle.properties` / `configure_frontends.sh`; Go/Python/TS "experimental"; LLVM needs javacpp natives.

## codeql — QL libraries (repo MIT; **CLI/engine separately licensed; closed-source analysis needs a commercial license**)
Languages: actions, cpp, csharp, go, java, javascript, python, ruby, rust, swift.
- `shared/dataflow/codeql/dataflow/{DataFlow,TaintTracking,VariableCapture}.qll` — language-agnostic data-flow API.
- `shared/dataflow/codeql/dataflow/internal/{DataFlowImpl,DataFlowImplStage1,FlowSummaryImpl}.qll` — algorithm; flow summaries (library models).
- `shared/controlflow/codeql/controlflow/{Cfg,BasicBlock,Guards}.qll` — shared CFG; also `shared/ssa`, `shared/typetracking`, `shared/tree-sitter-extractor`.
- `docs/codeql/codeql-language-guides/analyzing-data-flow-in-*.rst`, `customizing-library-models-for-*.rst`.

## glean — typed fact store (Haskell/C++; BSD)
Angle query language; RocksDB/LMDB; ~126 MB.
- `glean/schema/source/*.angle` — per-language schemas + cross-language `codemarkup.*.angle` / `code.angle`: model for a unified symbol schema.
- `glean/website/docs/implementation/incrementality.md` — stacked incremental databases, invalidation.
- `glean/website/docs/angle/{guide,reference,efficiency}.md`; `glean/website/docs/schema/` (design, changing, derived predicates).
- `glean/lang/` — indexers incl. **scip** and **rust-scip** importers; `glean/glass/` — symbol server (ARCHITECTURE.md).
- Gotchas: cabal + Thrift + RocksDB + folly (`install_deps.sh`); Rust/Go/TS/Java only via SCIP/LSIF.

## atlas — local code graph CLI (Rust edition 2024, 1.88+; MIT; v1.7.0) — closest analogue
tree-sitter → SQLite (an `atlas.db` in the indexed project's `.atlas` folder); CLI, TUI, stdio MCP (15 tools); ~12 MB.
- `crates/atlas-engine/crates/db/src/schema.rs` — SQLite schema (compare with the workspace store / `sys.index`).
- `crates/atlas-engine/crates/filesync/src/{incremental_pipeline,dirty,detector,watcher}.rs` — content-hash dirty detection, incremental sync.
- `crates/atlas-engine/crates/graph/src/lib.rs` (impact), `graph_builder.rs`, `snapshot.rs`.
- `crates/atlas-engine/crates/analysis/src/cfg_graph.rs`, `crates/atlas-engine/crates/analysis/src/trace/` — best-effort tree-sitter CFG, variable/caller tracing.
- `crates/atlas-mcp/src/tools/`; `docs/trace-contract.md` + README "Supported languages" — per-language capability levels.
- Gotchas: calls into non-indexed symbols yield no edges; CFG is "best-effort tree-sitter … rather than a compiler CFG".

## gitnexus — code knowledge graph (TypeScript/Node; **PolyForm Noncommercial 1.0.0 — ideas only, never copy**)
CLI + MCP + web UI; LadybugDB.
- `ARCHITECTURE.md` — 19-phase ingestion; MCP tools (`impact`, `detect_changes`, `api_impact`, `pdg_query`); LadybugDB schema; epistemic `exact` / `lower-bound` reporting.
- `gitnexus/src/core/ingestion/cfg/{cfg-builder,post-dominators,control-dependence,reaching-defs}.ts`.
- `gitnexus/src/core/incremental/{subgraph-extract,write-reconciliation,escalation-gate}.ts`.
- `gitnexus/src/core/group/{cross-impact,cross-trace}.ts` — cross-repo blast radius over contract links (very close to Stitches).
- `gitnexus/src/mcp/{tools,taint-limitations,output-budget}.ts`.
- Gotchas: Node 22.18+, native prebuilds.

## codebase-memory-mcp — C MCP server over SQLite (MIT)
17 tools; vendored tree-sitter grammars (README claims 162 languages).
- `src/pipeline/pass_*.c` — multi-pass extraction (calls, definitions, gitdiff, cross_repo, k8s, docker, …).
- `src/store/` — SQLite (FTS5, in-memory build then dump, zstd snapshot).
- `src/mcp/test_impact*.c` — test-impact selection (static graph + coverage).
- `src/cypher/cypher.c` — Cypher subset over SQLite. `src/watcher/` — incremental re-index.
- `docs/SMART_CI.md`, `docs/RUNTIME_TRACE_MODEL.md` — change/test impact and runtime traces.
- Gotchas: ~1.5 GB checkout; Smart CI experimental; CBM Lens UI beta.

## code-system-graph — cross-repo system graph (Rust edition 2024, 1.96; Apache-2.0; v1.2.1)
APIs, events, schemas, packages, owners → SQLite; CLI, MCP, hooks; ~6.7 MB.
- `docs/DATA_MODEL.md` — typed node/edge/evidence keys; foreign keys reject dangling edges or missing evidence (direct model for evidence + unknowns).
- `crates/code-system-graph-store-sqlite/`.
- `crates/code-system-graph-core/src/{impact,incremental,change_analysis,corroboration}.rs`.
- `docs/{IMPACT,MCP,CLI}.md`, `docs/adr/`; `docs/EXTRACTOR_COVERAGE.md` — coverage reporting; "missing evidence is unknown, not safe".
- Gotcha: boundary-level only (no intra-procedural CFG).

## ladybug — embedded columnar property-graph DB (C++; MIT; ex-Kùzu)
Cypher, FTS, vector indices, ACID.
- `tools/rust_api/` — Rust binding (`cargo add lbug`).
- `src/function/gds/{variable_length_path,ssp_paths,bfs_graph}.cpp` — recursive/path algorithms (blast radius).
- `src/storage/`, `docs/checkpoint_recovery.md` — layout, WAL/recovery. `docs/grammar.md` — Cypher grammar.
- Gotchas: CMake/C++ to build from source; GitNexus's store.

---
name: reference-library
description: Use before designing or implementing any PatchWork subsystem that a researched project already solves — language packs (tree-sitter, SCIP, rust-analyzer, Charon, Aeneas), control/data flow and code property graphs (Joern, Fraunhofer CPG, CodeQL), code-graph storage, incremental indexing and impact (Atlas, Glean, LadybugDB, GitNexus, code-system-graph, codebase-memory-mcp), fact stores (Tantivy, TerminusDB store, redb, Flatgraph, rmcp, Datalog engines), proofs and models (Lean, TLA+, Quint), statistics (Bend, OpenTelemetry), fuzzing and property testing, ZAP security scanning, isolation proxies, VS Code and Nif Kit UI. Points at local source clones and the exact files to read.
---

# Reference library

PatchWork is built on researched prior art, not from scratch (ADRs 0001, 0002, 0005, 0006).
The source of every researched project is cloned locally so you can read real code and docs.

- **Where:** `J:\PatchWork-Root\references\<id>\`, or `$PW_REFERENCES_DIR/<id>/` if set.
  The exact commit of each clone is in `references/lock.json`; the list and purpose of each is in
  `references/manifest.json`, both beside the Work Space definition in the app's data folder (ADR 0027). Nif Kit, the base, is local at `J:\NifKit\NifKit`.
  Modfolio, the future host PatchWork pushes to, is local at `F:\Mods in Exile\Plugins Plus Page`
  (reference root `modfolio`; read only, its credential files are never searched).
- **Missing or stale?** `powershell -ExecutionPolicy Bypass -File scripts/references.ps1`
  (add `-Update` to refresh, `-Only id1,id2` for a subset, `-Root E:\…` to keep clones elsewhere).
- **Never build or execute anything inside `references/`.** Read only.
- **Search across all of them at once** (ADR 0007 — every clone is a read-only Work Space root):
  `cargo run -q -p patchwork-cli -- search "message Occurrence" --role reference` (add
  `--root scip,glean` to narrow, `--paths-only` for file names). `patchwork workspace` lists the
  root ids and whether each clone exists. Then read the files the hits point at.

## Pick the index for the task

| Task | Read | Start with |
|---|---|---|
| Language packs: syntax, symbols, SCIP monikers, call edges | [index/language.md](index/language.md) | `scip/scip.proto`, `rust-analyzer/crates/rust-analyzer/src/cli/scip.rs`, `tree-sitter/lib/binding_rust/lib.rs` |
| Rust control flow (MIR/CFG), Rust → Lean | [index/language.md](index/language.md) | `charon/charon/src/ast/bodies/unstructured.rs`, `charon/docs/usage.md`, `aeneas/documentation/getting-started.md` |
| Incremental recomputation of derived facts | [index/language.md](index/language.md) | `salsa/book/src/overview.md`, `rust-analyzer/docs/book/src/contributing/architecture.md` |
| `flow.*` block types: CFG, CDG, PDG, data flow, taint | [index/analysis.md](index/analysis.md) | `fraunhofer-cpg/docs/docs/CPG/specs/`, Joern `x2cpg/.../cfgcreation/CfgCreator.scala`, CodeQL `shared/dataflow/` |
| Code-graph store, incremental sync, impact / blast radius | [index/analysis.md](index/analysis.md) | `atlas/crates/atlas-engine/crates/db/src/schema.rs`, `code-system-graph/docs/DATA_MODEL.md`, `glean/website/docs/implementation/incrementality.md` |
| Fact store: generations, publication, pins, GC, recovery; MCP adapter; deferred Datalog (ADR 0021) | [index/fact-store.md](index/fact-store.md) | `tantivy/src/directory/managed_directory.rs`, `terminusdb-store/src/storage/label.rs`, `redb/docs/design.md` |
| Evidence, unknowns, honest partial results | [index/analysis.md](index/analysis.md) | `code-system-graph/docs/EXTRACTOR_COVERAGE.md`, `fraunhofer-cpg/.../assumptions/Assumption.kt`, `atlas/docs/trace-contract.md` |
| Lean proofs, Lake | [index/verification.md](index/verification.md) | `lean4/src/Init/SimpLemmas.lean`, `theorem-proving-in-lean4/book/TPiL/Tactics.lean` |
| TLA+ / Quint models of concurrency and ordering | [index/verification.md](index/verification.md) | `tlaplus/USE.md`, `quint/docs/content/docs/quint.md` |
| Statistics: Bend kernels, OTel spans → Stitches | [index/verification.md](index/verification.md) | `bend1/` (installed version), `opentelemetry-semconv/docs/rpc/rpc-spans.md` |
| Fuzzing, property tests, stub conformance | [index/verification.md](index/verification.md) | `cargo-fuzz/src/options/`, `proptest/proptest-state-machine/src/` |
| ZAP adapter (Automation Framework plans) | [index/verification.md](index/verification.md) | `zap-extensions/addOns/automation/.../help/contents/automation.html`, `*-min.yaml` templates |
| Stitch fault/block at the network (E3), VFS | [index/verification.md](index/verification.md) | `toxiproxy/README.md`, `toxiproxy/toxics/`, `winfsp/doc/` |
| Render window graph feel: live force layout, dragging, pinning (Neo4j) | [index/language.md](index/language.md) (d3-force, neo4j-browser) | `d3-force/src/simulation.js`, `neo4j-browser/src/neo4j-arc/graph-visualization/constants.ts` |
| IDE behaviour (explorer, tree views, virtual FS) | [index/language.md](index/language.md) (vscode) | `vscode/src/vscode-dts/vscode.d.ts` |
| Anything Nif Kit already does (blocks, scripts, plugins, renderer, UI) | `J:\NifKit\NifKit\AGENTS.md` | its `docs/contracts/` and `docs/specs/` |
| Version control, clone / merge / push, hosting (Modfolio is the remote) | `F:\Mods in Exile\Plugins Plus Page\docs\agent-guidance\product-model.md` | `docs/future-systems/modfolio-git-hosting.md`, `docs/VERSIONING_HISTORY_PROVIDER_DESIGN_2026-09-30.md`, `docs/BACKEND_JUJUTSU_REFERENCE_AUDIT_2026-10-03.md`, `docs/MODFOLIO_REPOSITORY_WORKSPACE_CONTRACT.md` |

## Rules

1. **Read before you design.** For any subsystem in the table, cite the reference files you read
   in the design doc or PR (path + what you took from it).
2. **Licenses.** Copy code only from permissive licenses (MIT, Apache-2.0, BSD), with attribution.
   **GitNexus is PolyForm Noncommercial and OpenThesis is AGPL — ideas only, never code.** WinFsp
   is GPLv3 + exceptions; CodeQL's engine/CLI need a commercial license for closed-source use.
3. **Platform gotchas** are recorded in the indexes (e.g. cargo-fuzz, Bombadil, Bend 2: not
   Windows; scip-clang: no Windows binary; Charon: pinned nightly). Check before planning work.
4. **Indexes go stale.** If a listed path is missing after `-Update`, fix the index in the same
   change. Add new references to `references/manifest.json`, run the script, then add an index
   entry with verified paths.
5. **Deeper research.** When the local references don't answer a question, use a large research
   agent (Fable via the Agent tool, or GPT-Astra via Codex `-m gpt-6-astra -s read-only` where the
   Codex CLI is installed) and record what it found in `docs/references/`.

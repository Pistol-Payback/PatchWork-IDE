# Provenance: where PatchWork's idea came from

PatchWork's core idea predates the repository. This page records its origin, as the owner asked
(2026-11-02), and traces what carried into the design and what changed. It summarises; it does
not reproduce the source.

## The source

- **"Code indexing IDEs"**, a ChatGPT conversation by the owner, late October 2026 (it cites a
  Joern release of October 17, 2026). Shared at
  <https://chatgpt.com/share/6ae5fd87-f748-83e8-8946-f0381763a20c>; the shared page shows only
  the later half, and the owner supplied the full text.
- Before it, the owner's **Nif Kit** (`J:\NifKit\NifKit`): Work Spaces, a block tree with typed
  links, Nif Script, plugins and a shared editor, built for NIF files (ADR 0002). PatchWork is
  that architecture pointed at code.

## How the conversation went

1. **The opening question.** Is there an IDE that keeps a relational database underneath, so you
   can query functions and the connections between pieces of code? Beyond "go to definition":
   highlight any code and query everything in other files that interacts with it.
2. **What exists.** Semantic indexing, code knowledge graphs and code property graphs. Surveyed:
   SciTools Understand (a cross-reference database, caller and callee views, an API, an MCP
   server), CodeCompass (SQLite or PostgreSQL underneath), Sourcetrail (a SQLite index), CodeQL
   (a relational representation queried in a Datalog-like language) and Joern (a code property
   graph). The point made: storing the graph is the easy part; resolving the relationships
   correctly is the hard part. A selection can become the start of a query: the symbols it uses
   or changes, then one graph query for everything that touches them.
3. **Control flow.** The layers of understanding (syntax trees, call graphs, control flow, data
   flow, program dependence, and the code property graph joining them), the tools that model
   control flow (Understand's flowcharts, Joern's control dependence, CodeQL's guards, LLVM's
   graphs), and why accuracy needs each language's own semantics: types, dispatch, aliasing.
   A control-flow graph describes possible paths, not certain ones. Language graphs alone cannot
   connect a front end's request to the backend route, the database function and the storage
   service it reaches; that needs **contract-aware edges** (HTTP, RPC, SQL, messaging), checked by
   runtime traces.
4. **The owner's goal.** Not a product feature: a strong foundation that maps a repository's
   relational nature, its control flow, code, structures and files, specialised per language,
   with a rich mapping and a query CLI, so the owner's AI agents can query code bases
   efficiently. Open source if it exists.
5. **Foundations.** Joern (deep analysis), Glean (persistent typed facts, incremental snapshots),
   Fraunhofer CPG (a modular library with an MCP module), CodeGraphContext, SCIP for
   compiler-backed symbols, and GitNexus as an interface reference (source-available under a
   non-commercial licence, not open source); CodeQL's engine has restrictive terms. No single
   permissive, turnkey tool did everything; the parts exist. **Evaluate candidates by counting
   correctly resolved relationships and explicitly reported unknowns, not graph nodes.**
6. **Running locally.** Glean runs locally (RocksDB, an LSP for VS Code, best on Linux); SQLite
   alternatives (Atlas, CodeCompass, Sourcetrail); a VS Code extension rather than a fork.
7. **An installable program with a CLI for agents.** A native CLI over an embedded database with
   pluggable language analyzers, separating language intelligence, graph storage and query
   execution; tiers of analysis (Tree-sitter built in, SCIP imported, deep analyzers optional),
   each answer saying which tier resolved it; agents get high-level commands and composable,
   read-only queries with timeouts and depth and size limits, stable identifiers, exact
   locations, the index revision and explicit markers of incomplete analysis; analysis
   incremental and demand-driven. Atlas as the closest reference (Rust, Tree-sitter, SQLite,
   agent CLI and MCP); LadybugDB weighed against SQLite.
8. **Performance over size.** Disk size is not the constraint (under 10 GB is fine); speed and
   memory are. Joern's Flatgraph engine and Glean's incremental facts studied again; an optional
   resident process so many agents share one warm engine.
9. **The owner's pipeline.** Build the database from a folder once; for the session the database
   is the source of truth; opening a file is a query and saving writes to it. The answer: keep the
   exact source bytes canonical and the semantic graph derived; give revisions transactional
   snapshots so concurrent agents never act on stale relationships; treat "source committed" and
   "analysis caught up" as separate events reported on every answer; one authoritative workspace
   per session, published back to Git; a virtual filesystem (VS Code providers, WinFsp, FUSE)
   only after measuring; rust-analyzer and Salsa as the closest precedent.

## What carried into PatchWork

| Idea from the conversation | Where it lives now |
|---|---|
| Query everything that interacts with a selection | the desktop's selection, the Calls and Connections tabs, `patchwork impact` (blast radius from a symbol, `file:line` or diff) |
| A local engine with a JSON CLI for agents | `patchwork` (AGENTS rule 7: one JSON envelope); registered functions (ADR 0017), `patchwork call`, `patchwork serve` |
| Analysis, storage and queries kept apart | language packs (ADR 0009, `pw-index`, the pack protocol), the code system (`pw-isolate::code`), the host's registered functions (`pw_host::acf`) |
| Tiers, and every answer saying how it was resolved | pack tiers and capabilities (`patchwork packs`), C0's unknowns, `unverified` method matches, hard rule 5 |
| Judge by resolved relationships and explicit unknowns | C0 (code-system honesty): unresolved, dangling and unverifiable references counted and reported, never dropped |
| Bounded, read-only queries with explicit incompleteness | hard rule 6; coverage and `truncated` on every walk, find and pull |
| Contract-aware edges between systems | Stitches and Endpoints (declared crossings, checked against calls); Threads for run-time connections (design §15) |
| Incremental analysis | `workspace_facts_update`, the desktop watcher, the fact catalogue's generations (ADR 0021) |
| Revisions and snapshots for concurrent agents | the Workspace Store's revisions (ADR 0007), H1's session table, P1's publication rules, H3's history generations |
| Source canonical, semantics derived | the ACF holds claims and the code is the source of truth for facts (design §11); bindings and facts are derived, never written into the ACF |
| The reference projects | `references/manifest.json` (Atlas, Glean, Joern, Fraunhofer CPG, SCIP, rust-analyzer and others), read through the `reference-library` skill |

## What changed

- **The visual layer is new.** The conversation's views were tool screenshots and diagrams.
  PatchWork's ACF files (block graphs of Systems, Stitches, Groups, notes and tags, rendered by
  plugins) came from Nif Kit. In the owner's words (vision): a semantic code database that can
  be queried, with ACF files and their encoding as its visual form.
- **Architecture as declared, checked claims.** Systems claim code, Stitches declare which
  crossings are allowed, and `check` holds the drawing to the code. The conversation indexed
  code; PatchWork also checks a declared architecture against it.
- **Isolation and evidence.** Islands, isolated builds, runs, fault injection and proofs (Lean,
  Bend) are PatchWork's own direction.
- **Storage.** Not a general SQLite or graph database: the ACF binary encoding (ADR 0019) for the
  graph, packs' facts cached locally, and the Workspace Store for revisions.
- **Not built (yet):** a virtual filesystem, Datalog-style queries, control and data flow, and
  contract-aware run-time edges (Threads). The Rust pack is still at the syntax tier, and its
  semantic tier is planned (ADR 0006 L2).

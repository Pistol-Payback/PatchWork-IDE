# Provenance: where PatchWork's idea came from

PatchWork's core idea predates the repository. This page records its origin, as the owner asked
(2026-11-02), and traces what carried into the design and what changed. It summarises; it does
not reproduce the source.

## The source

- **"Code indexing IDEs"**, a ChatGPT conversation by the owner, late October 2026 (it cites a
  Joern release of October 17, 2026). Shared at
  <https://chatgpt.com/share/6ae5fd87-f748-83e8-8946-f0381763a20c>. The shared copy shows the
  answers to three questions; the owner's opening question is not included in the share.
- Before it, the owner's **Nif Kit** (`J:\NifKit\NifKit`): Work Spaces, a block tree with typed
  links, Nif Script, plugins and a shared editor, built for NIF files (ADR 0002). PatchWork is
  that architecture pointed at code.

## What the conversation proposed

1. **A local code-graph engine for AI agents**: a native CLI over an embedded database, with
   structured JSON output (and optionally MCP), no hosted service, usable by many agents at once.
2. **Three separate systems**: language intelligence (structure, symbols, control and data flow),
   graph storage and indexing, and query execution, so storage can change without rewriting the
   analyzers or the agent tools.
3. **Tiers of analysis**: fast syntax parsing (Tree-sitter) built in; compiler-grade symbols
   imported (SCIP); deep flow analysis by dedicated analyzers (Joern, Clang). Every answer says
   which tier resolved it.
4. **Agents get real queries**: high-level commands and composable queries, read-only, with
   timeouts and depth and size limits, stable identifiers, exact locations, the index revision
   and explicit markers of incomplete analysis.
5. **Incremental and demand-driven analysis**: index cheaply first, enrich what agents ask about,
   invalidate by file hashes and dependencies instead of rebuilding.
6. **References to study**: Atlas (closest in shape: Rust, Tree-sitter, local SQLite, agent CLI),
   Joern and its Flatgraph engine, Glean's incremental facts, Fraunhofer CPG, CodeGraphContext,
   LadybugDB versus SQLite, SCIP, rust-analyzer with Salsa.
7. **The owner's pipeline**: build the database from a folder once; for the session the
   database is the source of truth; opening a file is a query and saving writes to it.
8. **The answer to that pipeline**: keep the exact source bytes canonical and the semantic graph
   derived; give revisions transactional snapshots so concurrent agents never act on stale
   relationships; treat "source committed" and "analysis caught up" as separate events, reported
   on every answer; keep one authoritative workspace per session and publish back to Git;
   consider a virtual filesystem (VS Code providers, WinFsp, FUSE) only after measuring.

## What carried into PatchWork

| Idea from the conversation | Where it lives now |
|---|---|
| A local engine with a JSON CLI for agents | `patchwork` (AGENTS rule 7: one JSON envelope); registered functions (ADR 0017), `patchwork call`, `patchwork serve` |
| Analysis, storage and queries kept apart | language packs (ADR 0009, `pw-index`, the pack protocol), the code system (`pw-isolate::code`), the host's registered functions (`pw_host::acf`) |
| Tiers, and every answer saying how it was resolved | pack tiers and capabilities (`patchwork packs`), C0's unknowns, `unverified` method matches, hard rule 5 |
| Bounded, read-only queries with explicit incompleteness | hard rule 6; coverage and `truncated` on every walk, find and pull |
| Incremental analysis | `workspace_facts_update`, the desktop watcher, F1's facts cache |
| Revisions and snapshots for concurrent agents | the Workspace Store's revisions (ADR 0007), H1's session table, P1's publication rules, H3's history generations |
| Source canonical, semantics derived | the ACF holds claims and the code is the source of truth for facts (design §11); bindings and facts are derived, never written into the ACF |
| The reference projects | `references/manifest.json` (Atlas, Glean, Joern, Fraunhofer CPG, SCIP, rust-analyzer and others), read through the `reference-library` skill |

## What changed

- **The visual layer is new.** The conversation had no picture of a code base. PatchWork's
  ACF files (block graphs of Systems, Stitches, Groups, notes and tags, rendered by plugins)
  came from Nif Kit. In the owner's words (vision): a semantic code database that can be
  queried, with ACF files and their encoding as its visual form.
- **Architecture as declared, checked claims.** Systems claim code, Stitches declare which
  crossings are allowed, and `check` holds the drawing to the code. The conversation indexed
  code; PatchWork also checks a declared architecture against it.
- **Isolation and evidence.** Islands, isolated builds, runs, fault injection and proofs (Lean,
  Bend) are PatchWork's own direction.
- **Storage.** Not a general SQLite or graph database: the ACF binary encoding (ADR 0019) for the
  graph, packs' facts cached locally, and the Workspace Store for revisions.
- **Not built (yet):** a virtual filesystem, Datalog-style queries, and deep flow analysis.
  The Rust pack is still at the syntax tier, and its semantic tier is planned (ADR 0006 L2).

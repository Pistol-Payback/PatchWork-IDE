# PatchWork — Vision

PatchWork is an **AI-driven visual IDE**. It makes code architecture explicit, queryable and
verifiable so that humans and AI agents — including agents running in separate context
windows — share one precise picture of how a repository is put together.

In one sentence (owner, 2026-11-02): **PatchWork is a semantic code database that can be
queried, with ACF files and their encoding as its visual form.** The ACF holds what people and
AI *claim* (Systems, Stitches, Groups, notes, tags), language packs supply what the code *is*
(items, references, build units), and the IDE keeps the two joined, checked and queryable
through one set of registered functions, scripts and views. Where the idea came from, and what
changed on the way, is in [provenance](provenance.md).

It rests on three ideas:

1. **Everything is a block tree.** PatchWork is Nif Kit's architecture — Work Spaces, the
   block tree, typed links, Nif Script, plugins, the shared text editor — pointed at code.
   Any concept maps into blocks: code structure, control flow, statistics, architecture,
   distributed systems. Block types are defined by plugins; PatchWork ships default plugins
   for the common concepts and users or agents add their own (an AWS plugin for their cloud,
   a domain plugin for their business). *How* a repository is mapped is left to the people
   and agents who know it; PatchWork provides abstract blocks so anything can be mapped
   immediately, and typed blocks once a concept is worth formalising.

   The flagship default concept is **Systems and Stitches**: Systems are abstract blocks with
   clear boundaries (a crate, a microservice, a module, a subsystem someone declared); the
   function/API calls that cross a boundary are Stitches, each owned by one System and called
   by the other. Entering a System reveals its sub-Systems and their Stitches.
2. **The repository is a database.** A one-time `patchwork build` imports a folder into a
   revisioned workspace database (the *Workspace Store*). For the duration of a
   session the database is the source of truth: opening a file is a query, saving is a
   transaction, and a semantic graph (symbols, calls, control flow, data flow) is kept
   incrementally in sync with the source.
3. **Evidence, not vibes.** Architecture claims are written as *contracts*. Contracts are
   discharged by evidence of different strength:
   - **Proof** — Lean 4 theorems over a formal model of the System graph.
   - **Statistics** — a statistical control-flow map (static reach + observed runtime
     frequency + confidence) that tells an agent the *blast radius* of a change. Heavy graph
     analytics are written in Bend so they parallelise for free.
   - **Tests / fuzzing / security scans** — attached to the same graph nodes.

   Statistical confidence never substitutes for a proof; it decides *where* to look.

## What the Workspace is for

PatchWork is an IDE for statistical analysis, control-flow analysis, security testing, fuzzing
and proof-based testing. The concept tree is the **unit of isolation**: select one or more
Systems, decide what happens at each Stitch crossing the selection (pass, block, stub, fault,
observe), and run tests, fuzzers, scanners, scripts and Lean proofs against that island alone.
PatchWork owns the isolation; plugins and PatchScript adapt third-party tools (ZAP, cargo-fuzz,
Lean, …) to it. Design: [`design/isolated-verification.md`](design/isolated-verification.md).

The same boundaries enable **system-level verified optimization**: recover a System's behaviour
at its Stitches (fuzzing), prove it in Lean, and swap in a faster implementation only while the
proof still holds. Design: [`design/verified-optimization.md`](design/verified-optimization.md).

## Lineage

| PatchWork concept | Borrowed from |
|---|---|
| Block tree, typed links, bounded walks, plugin-declared types | **Nif Kit** (`J:\NifKit\NifKit`) block graph — NIF kinds become plugin block type packs |
| Work Spaces: many folder roots worked on as one | **Nif Kit** Work Spaces |
| PatchScript (`.pws`) | **Nif Script** (`.nks`), same structure, code block types |
| Main text editor | **Nif Kit** `vendor/shared-text-editor` (CodeMirror-based) |
| Plugins with default concept packs | **Nif Kit** plugin manifests and admission |
| Render window drawing an ACF through render profiles | **Nif Kit** render plugins/profiles (a NIF becomes an ACF), ported to native Rust + wgpu |
| Docked layout: tree pane / render viewport / inspector | **Nif Kit** UI layout |
| Language intelligence, editor behaviour, extension surface | **VS Code** as the reference implementation |
| Agent-first CLI with structured JSON output | Nif Kit CLI/MCP + the code-graph CLI design |

## What makes it different

Code-graph tools (Joern, CodeQL, GitNexus, Codebase-Memory-MCP, Atlas) index code. Verification
tools (Lean, TLA+, Antithesis, ZAP) check behaviour. None of them give the *architecture* a
first-class, editable, visual identity that both the index and the verifiers attach to.
PatchWork's System tree is that identity: the index tells you **what is connected**, the
contracts say **what must stay true**, and the evidence says **what is actually happening**.

## Non-goals (for now)

- Replacing compilers or language servers. PatchWork consumes them (tree-sitter, SCIP, LSP).
- Reconstructing source from an AST. Source bytes stay canonical; the graph is derived.
- A hosted service. Everything runs locally; agents talk to a CLI (and optional MCP bridge).

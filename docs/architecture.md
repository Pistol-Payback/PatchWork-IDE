# Architecture

PatchWork's own System tree is the ACF [`architecture/patchwork.acf`](../architecture/patchwork.acf),
validated by `patchwork check` and drawable with `patchwork scene`. This page is the prose companion; when they disagree,
the ACF wins and this page is wrong.

```
                         ┌──────────────────────── sys.ui (Tauri + TS, presentation only) ─────────────────────┐
                         │  Concept Tree  │  Render window (wgpu surface)  │ Block Details  │   Code Editor       │
                         └───────┬────────┴───────────────┬────────────────┴───────┬────────┴─────────┬─────────┘
                                 │ typed frames (Rust owns semantics, selection, undo)                │
 agents ──► sys.cli ─────────────┼──────────────────────────────┬─────────────────────────────────────┘
  (JSON envelope)                ▼                              ▼
                         sys.core (block engine) ◄──── sys.plugins (block type packs, scripts)
                                 │                     sys.script (PatchScript VM)
                                 │                              │
                                 ▼                              ▼
             sys.workspace (revisioned store) ──snapshot──► sys.index (code graph) ──query──► sys.impact (blast radius)
                                                                                              │
                                                     sys.verify (contracts · Lean · evidence) ◄┘
```

## Layers

| System | Crate / path | Owns | Never does |
|---|---|---|---|
| `sys.core` | `crates/pw-core` | Block type registry, ACF files and their rules, `core.*` types, System/Stitch checker | I/O; hard-coding concept types |
| `sys.workspace` | `crates/pw-store` *(planned)* | Work Space roots, file bytes, revisions, transactions, snapshots | Parse code |
| `sys.index` | `crates/pw-index` *(planned)* | Symbols, call sites, CFG, data flow per revision; tree-sitter + SCIP import | Mutate source |
| `sys.impact` | `crates/pw-impact` *(planned)*, `analysis/` | Potential/observed reach, impact reports, test selection | Claim proofs |
| `sys.script` | `crates/pw-script` *(planned)* | PatchScript parser, compiler, bounded VM | Run host code |
| `sys.plugins` | `crates/pw-plugins`, `plugins/` | Manifest validation, discovery, block type packs; default concept plugins | Bypass admission |
| `sys.verify` | `proofs/`, `architecture/contracts/` | Lean model, contracts, evidence ledger | — |
| `sys.isolate` | `crates/pw-isolate` | Islands of selected blocks and their boundary (inbound / outbound / internal); Lean-mirrored | Run anything (that is `pw-run`, V3) |
| `sys.render` | `crates/pw-render` | Scene projection, layout, render plugins, picking; wgpu drawing (next) | Touch the DOM |
| `sys.cli` | `apps/cli` | `patchwork` binary | Hold state between calls |
| `sys.ui` | `apps/desktop`, `crates/pw-ui` | Tauri shell, session state, Rust-generated HTML fragments; thin JS DOM glue | Compute anything Rust can |

## Core principles (inherited from Nif Kit)

1. **One engine, many hosts.** The same Rust crates serve the CLI, the desktop app, an
   optional MCP bridge and (later) a WASM build. Hosts are thin.
2. **Native Rust first (ADR 0004).** Everything that computes — including rendering, layout
   and HTML generation — is Rust. TypeScript only glues Rust output into the DOM. The web
   build is the same Rust compiled to WASM and is second class.
3. **One registry walks links.** `pw_core::registry::Registry`, built from the plugins' block
   packs, is the only description of how blocks connect. Tree view, graph view, PatchScript
   `walk()` and impact traversal all read it; none of them know a concept type by name.
4. **Bounded everything.** Walks, queries, scripts and plugin loads carry explicit limits
   (depth, visits, bytes, time). A truncated result says it was truncated.
5. **Source bytes are canonical.** The workspace store keeps exact bytes. The graph is derived and
   versioned; it never regenerates source from an AST.

## Session data flow

1. `patchwork build` imports the Work Space's folder roots (any number, from anywhere on
   disk) into the workspace store and runs the cheap repository-wide index into the fact
   catalogue (ADR 0021).
2. During a session the workspace store is authoritative. Opening a file = `Stitch_ReadFile`; saving =
   `Stitch_WriteFile`, a transaction producing revision *n+1*.
3. Each revision invalidates derived facts for the touched files; the indexer recomputes
   lazily (Salsa-style), and every query reports the revision it answered for.
4. Deep analysis (CFG, data flow) is demand-driven: computed when an agent or view asks for
   a function, then cached against the revision.
5. `patchwork publish` projects the workspace store back to the working tree for git and external tools.

## Technology choices

See [`docs/decisions/`](decisions/). Summary: Rust 1.94 workspace; Tauri 2 desktop shell with
Rust-generated HTML swapped by a thin TS layer; wgpu render window; Nif Kit's shared text editor (CodeMirror) for code;
plugin-defined block types; sealed fact generations queried through registered functions,
never SQL (ADR 0021); tree-sitter for fast syntax, SCIP for compiler-grade symbols; Lean 4 for
proofs; Bend for parallel graph analytics.

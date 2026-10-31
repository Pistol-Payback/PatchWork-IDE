# Design (accepted): language packs — cut, build and flow for isolated islands

- **Status:** accepted — [ADR 0006](../decisions/0006-language-packs.md).
- **Date:** 2026-10-31
- **Depends on:** [isolated verification](isolated-verification.md) (ADR 0005), block model, plugins.
- **References:** `references/manifest.json` (skill `reference-library`), especially tree-sitter,
  SCIP and its indexers, rust-analyzer, Salsa, Charon, Aeneas, Joern, Fraunhofer CPG, CodeQL,
  Atlas, Glean.

## 1. Problem

Isolation is first class. To run tests, fuzzers, scanners and proofs on an island, PatchWork must
(1) know which code belongs to the island and which calls leave it, (2) **compile** the island
with its outbound Stitches blocked or stubbed, and (3) understand control and data flow inside it
for blast radius, fuzz targets, coverage and statistics. All three are language specific; none
may be written from scratch per language, and none may leak language knowledge into the core.

## 2. Three jobs, kept separate

| Job | Question | Needs | Not |
|---|---|---|---|
| **Cut** | What belongs to the island; which calls cross it? | Symbols, references, call edges, module graph | A CFG |
| **Build** | How is the island compiled with outbound Stitches cut? | The build system and the language's substitution mechanism | Analysis |
| **Flow** | What paths exist inside the island? | CFG, data flow, call graph per function | Compiling |

Separating them lets a language support what it can: TypeScript may have excellent symbols and
builds but a weaker CFG; a legacy language may have only syntax. Results always say which tier
produced them.

## 3. The language-pack protocol

A **language pack** is a plugin native package (`adapter: "languagePack"`) that runs as an
external process and speaks typed JSON-RPC over stdio (the LSP/SCIP model). It wraps existing
tools; PatchWork defines the protocol and the shared block types.

### Capabilities (declared in the manifest, negotiated at start)

| Capability | Request → result | Maps to blocks | Analysis tier |
|---|---|---|---|
| `syntax` | files → symbols, spans | `code.source-file`, `code.symbol` subtypes | `syntax` |
| `symbols` | workspace revision → definitions, references, calls (SCIP) | `code.call-site.target`; **derived Stitches** (`stitch.undeclared`/`stitch.unused`) | `semantic` |
| `flow` | function id @ revision → CFG, values, data flow (on demand) | `flow.cfg`, `flow.basic-block`, `flow.value` | `deep` |
| `build-island` | island + policies → build directory, build/test commands, stub set | E1 enforcement (ADR 0005 §5) | — |
| `interpose` | island + policies → instrumentation for in-process policies | E2 enforcement | — |
| `harness` | inbound Stitches → fuzz/property harness sources | targets for `cargo-fuzz`, `proptest`, … | — |

Every response carries `revision`, `tier`, `tool` (+ version) and `unknowns` (dynamic dispatch,
macros, generated code, unindexed files) — the `impact.unknowns-surfaced` and
`index.revision-stamped` contracts apply.

### Core responsibilities (no language knowledge)

- Request routing by file → pack; on-demand `flow` with caching keyed by (function, revision).
- Mapping results into ACF blocks and the code graph store (`sys.index`).
- Deriving Stitches: a call whose caller and callee lie in different Systems (`paths`, `members`)
  is a Stitch candidate; compare with declared Stitches.
- Island build orchestration: ask the pack for an island build plan, run it under the session's
  sandbox (`pw-run`), report the enforcement tier achieved.
- Incremental invalidation (Salsa-style) when the workspace store advances a revision.

## 4. Provider choices (initial)

| Language | `syntax` | `symbols` | `flow` | `build-island` |
|---|---|---|---|---|
| **Rust** (first, dogfooded) | tree-sitter-rust | `rust-analyzer scip` | **Charon** (rustc MIR → ULLBC/LLBC) | cargo: stub crates via `[patch]`, feature gates; `#[pw_stitch]` for E2 |
| TypeScript/JS | tree-sitter | `scip-typescript` | tree-sitter intra-procedural CFG (Atlas-style) | tsconfig `paths` / import-map aliasing to stubs |
| C/C++ | tree-sitter | `scip-clang` (`compile_commands.json`) | Clang CFG | link-time `--wrap` / weak-symbol stubs |
| Python | tree-sitter | `scip-python` | tree-sitter CFG | `sys.modules` stub injection |
| Fallback (any) | tree-sitter grammar | — | **Joern** CPG (optional, heavy JVM, ~1.7 GB) | E3/E4 only (network/OS isolation) |

**Platform notes (reference survey 2026-10-31, skill `reference-library`):** Charon pins a
nightly (`nightly-2026-09-17` + `rustc-dev`) and is beta; scip-clang ships no Windows binary
(Bazel build); scip-typescript needs Node 22/24; Joern needs JDK 21. Packs detect and report these,
and a Windows host may run a pack under WSL.

**Rust + Aeneas:** Charon's output is also Aeneas's input, which translates Rust to pure Lean
models; its Lean backend pins Lean v4.35.0, the same toolchain as `proofs/`. That gives a path from an island's *real code* to Lean proofs that the Stitch contracts
reference (ADR 0005 §8). Treated as a research track, not a dependency.

## 5. Isolated builds (the Build job)

The pack returns a **build plan**, never runs it itself:

```json
{
  "island": ["sys.workspace", "sys.index"],
  "dir": ".patchwork/runs/<run>/build",
  "files": [{ "path": "stubs/pw-plugins/src/lib.rs", "content": "…generated stub…" }],
  "commands": { "build": ["cargo", "build", "--offline", "-p", "pw-store", "-p", "pw-index"],
                "test":  ["cargo", "test",  "--offline", "-p", "pw-store", "-p", "pw-index"] },
  "enforcement": { "stitch.index.query.cli": "E1", "stitch.plugins.load.cli": "E0" },
  "unknowns": [{ "kind": "dynamicDispatch", "detail": "trait object registry in pw-plugins" }]
}
```

Rules: generated stubs implement the owner's signature and, when a contract exists, carry a
conformance obligation (ADR 0005 §8); builds run offline in the session sandbox; anything the
pack cannot cut is reported at E0, never silently linked.

## 6. Phases

| Phase | Delivers | Exit criteria |
|---|---|---|
| **L1 Protocol** ✅ (ADR 0009: protocol v1, host `pw-index`, built-in packs in process; manifest kind and schema file remain) | Manifest kind `languagePack`, JSON-RPC schema (`schemas/language-pack.schema.json`), host in `pw-index` | A stub pack answers `syntax` for a file; results land as blocks |
| **L2 Rust symbols** ⚠️ syntax tier done (ADR 0009: tree-sitter items, use-resolved references, call crossings vs declared Stitches); rust-analyzer/SCIP semantic tier remains | Rust pack wrapping `rust-analyzer scip`; Stitch derivation | Derived vs declared Stitches for PatchWork itself: `stitch.undeclared` / `stitch.unused` report |
| **L3 Rust island build** ✅ (ADR 0009: `patchwork island`, facades with pass/stub/block, bypasses refused at build time) | `build-island` for cargo; stub generation | `session run` builds and tests one island of PatchWork with an outbound Stitch stubbed (E1) |
| **L4 Rust flow** | Charon-backed `flow` for one function | `flow.cfg` for a function renders in the block graph |
| **L5 Second language** | TypeScript pack (scip-typescript + tree-sitter CFG + path aliasing) | Same L2–L4 exit criteria on a TS sample |
| **L6 Fallback** | Joern adapter as optional `flow` provider | Joern CPG for a Java/Go sample maps to `flow.*` |
| **R Aeneas** (research) | Charon → Aeneas → Lean for a small Stitch | A Lean lemma about real Rust code checks in `lake build` |

## 7. Open questions

- JSON-RPC over stdio vs embedding (WASM) for light packs; start with stdio (process isolation).
- Where derived facts live (SQLite in the workspace store vs per-pack caches): `sys.index` owns
  them; packs are stateless between requests except for their own tool caches.
- Mapping SCIP monikers to stable block ids across revisions.

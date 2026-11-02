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
| `analyze-boundary` (proposed, §8) | selection + observations + baseline → entry points, dependencies both ways, shared state and effects, outside summaries, candidate exclusions, unknowns | island plan; exclusions with evidence | pack's choice |
| `verify-boundary` (proposed, §8) | plan + built artifact + run evidence → exclusions that held, policies enforced, counterexamples | Run receipt | pack's choice |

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

## 8. Boundary analysis and verification (proposed, 2026-11-02)

Owner direction: this is **relative to each language pack**. PatchWork asks a pack what it can
establish about an island's boundary; the pack chooses how. A compiler is one strategy, not a
requirement, and one pack may use different strategies for different questions. A pack that
cannot establish executable isolation can still map and trace. (Research by Astra, 2026-11-02;
refines [patchscript-acf-runtime](patchscript-acf-runtime.md) §6 and §11.)

### The missing model: code outside the island

Packs already say what they can map, resolve, reproduce and isolate. They must also answer:
*given these entry points and this configuration, what can omitted code still call back into,
read, mutate, initialize or cause to execute, and how do you know?* Examples: an omitted scheduler
invokes a callback registered inside the island (the callback stays an island entry point); a
permitted call returns a `Store` whose `commit()` reaches the real database crate although the
declared `write_invoice` Endpoint is blocked (Rust's qualification already lists "methods of
re-exported types stay reachable"); a handle or resource returned across a Stitch permits a later
operation that blocking the Endpoint does not revoke.

### One host rule for exclusions

Every exclusion names **what** is outside, **outside of what**, **under which conditions** and
**on what evidence**. "`db::commit` is absent from artifact X" and "`db::commit` cannot influence
`close_order` from entry points Y under model Z" are both valid and different. "No edge found" is
a search result; the host promotes it to an exclusion only when the pack declares adequate
coverage for that property, and checks that the evidence matches the requested operation,
configuration and snapshot. An unknown spoils only the claims it could affect.

The CLI answers these separately; one item can answer differently on each row:

| Question | Evidence |
|---|---|
| Does the selected System own this code? | the authored ACF claim, its resolved binding, the selection manifest |
| Was it active in this configuration? | compiler or provider facts for the exact target, features, test mode, generated inputs and toolchain |
| Did the original implementation enter the island artifact? | build and link provenance with origin information (an absent symbol name alone is not enough: code can be inlined or instantiated elsewhere) |
| Could it influence this Endpoint or effect? | a conservative dependence result for stated entry points, outside summaries and coverage; an unresolved callback, FFI edge or dynamic loader leaves it unknown |
| Could the running island perform this operation anyway? | the enforcement mechanism for that effect (withheld implementation, constrained handle, broker, database privilege, sandbox policy) and the paths it covers |

### Two protocol results

- **`analyze-boundary(selection, observations, baseline)`** → entry points; dependencies in
  **both directions** (from the island's entry points toward the selected observation, and from
  the surrounding program toward the island: callers, registrations, callbacks, shared
  resources); shared state and resource effects; **outside summaries**; candidate exclusions, each
  with its assumptions and evidence; unknowns. For each crossing, a witness path or the unresolved
  mechanism. *Observations* name the behaviour under test (an Endpoint's return value, a database
  write, a state transition, an emitted event): code can matter to one behaviour of a System and
  not another (interprocedural slicing, Horwitz–Reps–Binkley). The *baseline* is the configured
  original, resolved however the pack chooses (below).
- **`verify-boundary(plan, builtArtifact, runEvidence)`** → which exclusions held, which policies
  the host actually enforced, and any counterexample with a source-to-effect path. The host
  records it against the exact artifact and configuration (a Run receipt).

**Outside summaries are not test stubs.** An analysis summary for a scheduler may say "can invoke
any registered callback"; a deterministic test stub may invoke one callback once. Both are
useful; treating the stub's narrower behaviour as the outside model would produce false
exclusions (Averroes's placeholder library for omitted code; Kani's harness-specific stubs from a
separate contract). Each pack qualifies its summary assumptions for its language.

**Crossings carry more than control flow.** A Stitch records what crosses besides calls: returned
mutable handles, registered callbacks, shared globals, file or connection rights, privileges
(KSplit, SOAAP).

### Sequence, per pack

1. **Select from the ACF** (instant, no build): Systems, inbound entry points, outbound policies,
   the behaviour under test.
2. **Resolve the baseline in its original context**, by the pack's strategy, cached per input.
   Examples:

   | Pack | Possible evidence | Claim it can support |
   |---|---|---|
   | Rust | compiler facts for a target and feature set (typed IR for source behaviour; monomorphized instantiations and statics for generated code; precedents: rustc's monomorphization collector, ThinLTO summaries), plus build provenance | a particular implementation was excluded from this island build |
   | Python | parsed imports, registration analysis, instrumented execution | a callback ran in this workload; with dynamic imports unresolved, others may still be reachable |
   | PostgreSQL | a catalog snapshot, trigger definitions, a disposable database with known privileges | a trigger can fire on this write; the island's test role was denied a write to a named external table |

3. **Compute the boundary in both directions** (`analyze-boundary`). Analysing only the narrowed
   clone loses the second direction.
4. **Substitute and build** (`build-island`, §5): facades, stubs, harnesses, resource policies;
   the pack plans, `pw-run` executes.
5. **Verify** (`verify-boundary`): inspect the artifact, try known bypasses, and where practical
   replay boundary interactions captured from the original program against the island, comparing
   the selected return value, state change or effect (carving and replaying differential unit
   tests, Elbaum et al.). Report which inputs were replayed.

So: what belongs to a System comes from the ACF first; what may safely be omitted comes from the
configured original; what the isolated program can actually do comes from inspecting and running
the island. A full executable build is needed only when the claim depends on linking, loading or
execution.

### Qualification by falsification

A pack is qualified by trying to break its exclusions: an independently instrumented execution
that reaches something the pack classified unreachable, for the same inputs and configuration, is
a counterexample. A run that reaches nothing unexpected supports that workload only. (Across 1,000
Android apps, 13 static analysers missed on average 61% of dynamically executed methods, Samhi et
al., ISSTA 2024: specific to that study, but the reason to qualify by falsification.)

**First fixture (Rust).** One island, four paths: a declared free-function Stitch; a method
reachable through a returned type; a callback registered inside and invoked outside; a
feature-gated implementation. Run under two configurations. The pack must explain one genuinely
excluded item, expose the method bypass, keep the callback as an entry point, and change its
answer when the feature changes. Then change the facade and verify which bypass the new artifact
actually closes. The test: can an agent ask "why is this outside, and what would make that answer
false?" and get a checkable answer.

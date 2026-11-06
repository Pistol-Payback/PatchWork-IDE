# Design (accepted): language packs — cut, build and flow for isolated islands

- **Status:** accepted — [ADR 0006](../decisions/0006-language-packs.md).
- **Date:** 2026-10-31
- **Depends on:** [isolated verification](isolated-verification.md) (ADR 0005), block model, plugins.
- **Depended on by:** blast radius, which is only as complete as a pack's facts: it needs a finished pack that fully defines
  each language's primitives ([where it stands](blast-radius-precision.md#where-it-stands)).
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

A **language pack** is a plugin's `languagePack` component: a program that runs as an external
process and speaks typed JSON-RPC over stdio (the LSP/SCIP model). It wraps existing tools; PatchWork
defines the protocol and the shared block types.

### What an entity is

An entity names a **template** (`rust.struct`) and its **base**, the block type it's stored as. The plugin declares both ([block-model](../contracts/block-model.md#templates)), so the pack
emits what the registry resolves. Its tags are how the host reads it without knowing the language; these are
the protocol's classes (`pw_index::class`):

| Tag | Means to the host |
|---|---|
| `code.callable` | Can be called: an Endpoint candidate, a coverage target |
| `code.method` | Called through a receiver or type, so the syntax tier can't resolve its callers |
| `code.interface` | A contract others implement: calls through it are dispatched |
| `code.container` | A type with members, which change with it |
| `code.module`, `code.impl`, `code.macro`, `code.test` | What those are, to selectors, impact and completeness |
| `code.reexport` | Another name for an item: follow its `target` |
| `code.part` | Structure under an item, not an item: no path, selector or impact report resolves to it |

`initialize` also declares `inputs`: `names` and `suffixes` say what a cut reads, and `sources` which of those
re-cut one unit at a time. Any other input changing re-cuts everything.

### Capabilities (declared in the manifest, negotiated at start)

| Capability | Request → result | Maps to blocks | Analysis tier |
|---|---|---|---|
| `syntax` | files → symbols, spans | `code.unit`, `code.entity` and their templates | `syntax` |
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
| **Rust** (first, dogfooded; `patchwork-rust`, its own repository) | tree-sitter-rust | `rust-analyzer scip` | **Charon** (rustc MIR → ULLBC/LLBC) | cargo: stub crates via `[patch]`, feature gates; `#[pw_stitch]` for E2 |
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

`closure` answers `{ roots: [{ id, path, files }], select: [{ root, file }] }` with `units` (each with the edge that brought it,
`why`), `files` (each `as` `selected`, `package`, `input` or `module`), `externals`, `unknowns`, `relations` and `truncated`. It takes
every root at once, because a dependency can cross them. Its units also carry their `workspace`.

`tree` takes `{ top, roots: [{ id, dir }], units, env }`, after a host has captured a closure at `top`. A pack rewrites what stops it
building there, resolves it offline, and answers `{ rewritten, dropped, outside, problems }` with paths relative to `top`. `env` maps a
variable to a file in the tree, for a build configuration that names one. A pack with nothing to rewrite answers with empty lists.

| Phase | Delivers | Exit criteria |
|---|---|---|
| **L1 Protocol** ✅ (ADR 0009: protocol v1, host `pw-index`; the `languagePack` manifest kind, `schemas/language-pack.schema.json`, admission and a time limit per method are built, and a process has one pack) | Manifest kind `languagePack`, JSON-RPC schema (`schemas/language-pack.schema.json`), host in `pw-index` | A stub pack answers `syntax` for a file; results land as blocks |
| **L2 Rust symbols** ⚠️ syntax tier done (ADR 0009: tree-sitter items, use-resolved references, call crossings vs declared Stitches); the semantic tier reports (`symbols:report`, run on request, changing no fact or check), and publishing it as a fact layer remains | Rust pack wrapping `rust-analyzer scip`; Stitch derivation | Derived vs declared Stitches for PatchWork itself: `stitch.undeclared` / `stitch.unused` report |
| **L3 Rust island build** ✅ (ADR 0009: `patchwork island`, facades with pass/stub/block, bypasses refused at build time) | `build-island` for cargo; stub generation | `session run` builds and tests one island of PatchWork with an outbound Stitch stubbed (E1) |
| **L3b Rust closure** ✅ (ADR 0020, ADR 0026: `closure` over cargo packages across roots, its Lean law, `island:branch_plan`) | The least packages a selection needs, with why each is there, its externals and its unknowns | A law proved in `law/`, the Rust held to it, and a plan over PatchWork's own Systems |
| **L3c Rust tree** ✅ (ADR 0026: `tree`, the qualification in `native/qualification/tests/tree.rs`) | A captured closure made to stand on its own: members, dev dependencies, `[env]`, the lock file | A closure across two repositories tests in its tree under `--locked --offline`; a wrong sibling isn't built |
| **L4 Rust flow** | Charon-backed `flow` for one function | `flow.cfg` for a function renders in the block graph |
| **L5 Second language** ⚠️ syntax tier done (ADR 0036: `patchwork-web`'s combined pack, with Svelte and SQL) | TypeScript pack (scip-typescript + tree-sitter CFG + path aliasing) | Same L2–L4 exit criteria on a TS sample |
| **L6 Fallback** | Joern adapter as optional `flow` provider | Joern CPG for a Java/Go sample maps to `flow.*` |
| **R Aeneas** (research) | Charon → Aeneas → Lean for a small Stitch | A Lean lemma about real Rust code checks in `lake build` |

The semantic tier feeds [ADR 0024](../decisions/0024-code-structure-is-derived.md): language plugins derive
code structure as templates over shared shapes, and Endpoints from observed calls.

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

## 9. Pack Laws (proposed, owner direction 2026-11-02)

**Direction (owner).** Every language pack has a clearly defined **Law**. A pack is a *reliable
islanding pack* only if it reliably maps its language, for every code layout, to ACF. The goal:
click a System, or any block with code attached, clone it **and all of its dependencies** into its
own repository, and have it compile in its own isolate that can be tested. The Law is what the
pack claims; **Bend 2 and Lean are options a pack may use to verify it does what it claims**
(owner), not requirements. Bend 2 (`references/bend2`): `LAWS.bend` declares rules, `PROOF.bend`
proves them, and the compiler refuses an edit that breaks one. Lean 4: what PatchWork's own
`proofs/` use.

### What a Law is

A pack declares its Law against a **tool-neutral common-law signature** that lives with
PatchWork's pack protocol, so the host can read what a pack claims and what it proved whatever
the checker. The laws are stated over the pack's **language model**: data types for that
language's units (files, modules, items, build units), references, configurations (targets,
features), and the pack's functions over them (`map`, `resolve`, `closure`, `plan`). Every
islanding pack claims the **common laws**; a pack may add its own. It verifies them in the
checker it chooses: `law/LAWS.bend` + `law/PROOF.bend` (Bend 2), or a `lake` project in `law/`
(Lean 4).

**Pack laws** (the pack proves them; it knows units and references, not Systems):

| Law | Statement (over every layout the model admits) |
|---|---|
| **Total classification** | every input is either *in the model* (mapped) or *classified unsupported* with a reason; nothing is silently dropped (the property Fable found broken today: unresolved references vanish) |
| **Reference completeness** | every reference between units is resolved or classified unknown, never neither |
| **Closure** | `closure(selection, config)` is a fixed point of `resolve`: every reference from inside it resolves inside it, to a declared external package, or to a recorded unknown |
| **Exclusion soundness** | an exclusion is emitted only with the evidence and coverage its property needs (§8); only at tiers whose model expresses dependence (types, dispatch); a syntax-tier model classifies unresolved calls as unknown instead |
| **Determinism** | the same inputs give the same mapping |
| **Declared gaps** | the pack lists what its model leaves out (macros, build scripts, generated code, …) |

**Host laws** (PatchWork proves them in Lean, `proofs/`, from the pack's answers): **unique
ownership** (every mapped unit owned by exactly one block, or reported unowned:
`system.paths-partition`), **binding policy** (name- or entity-following selectors: the binder in
`pw-isolate`; patchscript-acf-runtime §11), **crossing completeness over Systems** (given
reference completeness, every reference between units of different Systems is a crossing or an
unknown).

**Observed, not proven:** **self-contained clone** (the build reads nothing outside the clone and
the allowed outside set: the pinned toolchain and the read-only package cache). It depends on
build scripts, the environment and `include!`, which no model contains, so it is checked by gate 3
under a filesystem-restricted sandbox.

"For all code layouts" therefore means: **for every layout the model admits, and every other
layout is detected and reported** (total classification). That is necessary, not sufficient (a
pack could classify everything unsupported), so the Fidelity gate publishes the share of units
mapped against unsupported per corpus. A pack widens its model over time; it never claims a layout
its model does not cover.

### What a proof does and does not establish

A Law is proven about the model and the pack's functions in the checker's semantics, not about
the real compiler. Two gaps stay open and are closed by qualification, never by the proof (hard rule 5:
evidence is honest):

1. **Model fidelity:** does the model describe the language as the real toolchain sees it
   (macros, build scripts, generated code, conditional compilation)? Qualified by falsification
   (§8): fixtures and real repositories where an independent run or the real compiler
   contradicts the model are counterexamples.
2. **Implementation conformance:** does the pack's running mapper compute what the proven
   functions compute? Either the mapper's core *is* the proven code, compiled (Bend 2 compiles to
   C or JavaScript; Lean compiles too), or the pack's Rust (or other) mapper is differential-tested
   against the proven functions on the fixture corpus, as PatchWork's Rust mirrors Lean models.

### "Reliable islanding pack": three gates

| Gate | Passes when |
|---|---|
| **Law** | the pack's proof of the common laws and its own passes in its chosen checker (Bend 2 with `--verdict`, its proven kernel; or Lean's `lake build`); the record names the checker and version |
| **Fidelity** | the pack's qualification fixtures (§8 first fixture; Rust's `QUALIFICATION.md` rows) and a corpus of real repositories: no counterexample; every unsupported layout reported |
| **Clone, build, test** | for every System (and code-bearing block) of the corpus: clone with its closure into a fresh repository, build it offline in its isolate under a filesystem-restricted sandbox, run its tests; it builds, the tests run, and the build read nothing outside the clone and the allowed outside set. Qualification runs the clone machinery itself, unreleased, so the gate is not circular |

A pack that passes all three offers a **qualified Clone** (enforcement and exclusions claimed). Any
other pack is a *mapping* pack and offers an **advisory clone** (ADR 0018 decision 4: unknowns
listed at E0, no enforcement claimed, labeled as such).

**Rust first:** Lean, at crate granularity. Gate 2 needs an independent oracle, the semantic tier,
so it is scheduled with that tier; until then Rust offers advisory clones.

**Making the laws non-vacuous** (Astra, third review). Each law is stated so that it cannot pass
by saying nothing:

| Law or gate | Precise form |
|---|---|
| Total classification, reference completeness | over an **input inventory independent of the mapper's outputs** (every file, region and candidate reference the pack's parser sees): each candidate reference gets a resolved edge, a bounded target set, or an attributed unknown. An extractor that never emits method calls otherwise has "nothing missing" by its own model. |
| Unique ownership (host) | stated for a unit, a configuration and an ownership relation: overlapping *observations* by two packs (Rust and SQL) are legitimate; competing claims for the same *exclusive* owner are an ambiguity that keeps both observations and refuses the ownership-dependent conclusion. |
| Closure | the **least** closure reachable from the captured selection under named dependency relations, configuration and external policy (returning the whole repository is a fixed point that defeats islanding); selected units, copied build dependencies, declared externals and unknowns are recorded separately. |
| Exclusion soundness | a property about behaviour under named assumptions, with a witness of the right kind: "omitted from the clone", "cannot influence this return value" and "cannot write the database" each need a different witness; crossing and exclusion laws cover **mixed-pack seams** (ORM → SQL → trigger). |
| Self-contained clone | proved about what the modelled plan permits; observed for what the real build and tests read, execute and write under an isolated, declared **execution base**: the pinned toolchain and SDK and the permitted dependency inputs (the read-only package cache for pinned externals). An offline build can still read an undeclared file from the developer's machine, so the sandbox, not the offline flag, is the check. |
| Binding, determinism | results bound to exact source and provider snapshots, configuration, resolver and pack identities and accepted binding decisions; *lost* and *ambiguous* specified; result order deterministic; the inputs that make old evidence stale listed. |
| Gate 1 | proves named propositions over the model. |
| Gate 2 | reports the corpus, the independent oracle, the unsupported cases and the counterexamples; passing it cannot close fidelity for unseen programs. |
| Gate 3 | exercises **admitted** selections (positive cases) and verifies **refusal or qualified unknowns** on negative fixtures (unsupported layouts are required fixtures, not failures); skipped or absent tests are recorded explicitly. |

**Qualification is per pack and per published profile** (a named configuration: target, features,
test mode). A selection whose code spans several packs (Rust and SQL) gets a qualified Clone only
if every pack on it is qualified for the profile in use and the seams between them are covered;
otherwise the clone is advisory.

**"Every code layout"** keeps an explicit domain: every input in the declared inventory gets an
outcome; every layout the model admits satisfies the proved laws; correspondence with the real
toolchain is qualified for the published profile and corpus. Proving a narrow profile and
refusing a broader claim is a successful qualification result.

**Rust first, concretely:** crate or library-package granularity for one pinned profile, with
fixtures for a free-function Stitch, a method reached through a returned value, a callback
invoked from outside, a feature-gated alternate implementation, and a **build script or generated
input** the first profile must account for or explicitly refuse. A green crate build alone cannot
qualify function-level extraction or show that an Endpoint is blocked.

### Clone with all dependencies

ADR 0018 decision 4 lets each outbound dependency be copied in or referenced back. The owner's
default for click-to-clone is **copy in**: the clone holds the selection and its whole closure
(other Systems' code it depends on included), so it compiles on its own; externals stay package
dependencies (`cargo:serde`), pinned to the versions the origin resolved. Outbound Stitches stay
policy-controlled (pass / stub / block) inside the isolate. Inbound callers stay behind and are
covered by the merge preview (patchscript-acf-runtime §6).

### If a pack chooses Bend 2: its limits

From `references/bend2/README.md` (2026-10-30):

- **No native Windows** (WSL works). Windows is first-class for PatchWork (AGENTS rule 8), so
  Bend 2 is a **qualification-time** tool: Laws are checked in CI on Linux (and in WSL locally);
  the IDE never needs Bend 2 to run, and a pack's qualification status is shipped with it.
  Proven code compiled to C or JavaScript can run on Windows if a pack chooses that path.
- **The checker is unproven; `--verdict` uses a proven kernel**, but parsing and translation into
  it are not. Qualification uses `--verdict` and records the Bend version.
- **Numbers are `Nat`, `U32`, `F32`; strings are linked lists; no JSON:** the language model
  works over interned identifiers (numbers), not text; parsing stays in the pack's native mapper,
  whose output the model consumes.
- **Young compiler, one C file per program, no incremental builds:** fine for a law kernel;
  another reason the mapper itself may stay Rust with differential tests.

### Relation to PatchWork's own proofs

Lean (`proofs/`) stays the proof system for PatchWork's own invariants (System graph, store,
mounts, isolation closure). A pack's Law is **pack-owned**, in Bend 2 or Lean: it ships with the
pack, is checked in the pack's repository, and describes one language. Decided in
[ADR 0020](../decisions/0020-pack-laws.md) (proposed).

### Open questions

- How a pack's qualification status (Law, Fidelity, Clone/build/test) is recorded: in its
  manifest, signed by the gate run, and shown in Settings → Plugins.

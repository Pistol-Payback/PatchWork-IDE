# Design (proposed): system-level verified optimization

- **Status:** proposed — a use case of [isolated verification](isolated-verification.md)
  (ADR 0005) and [language packs](language-packs.md) (ADR 0006); no ADR yet.
- **Date:** 2026-10-31
- **Depends on:** code membership (Systems resolve to real files and crates), isolation phases
  V2–V5, the Rust language pack (Charon → Aeneas), the evidence model.
- **References:** `references/manifest.json` — charon, aeneas, lean4, cargo-fuzz, proptest, bend1.

## 1. Idea

Take one System (or a selection of Systems) and replace its implementation with a smaller or
faster one that provably behaves the same at its boundary. The System abstraction supplies the
boundary: inbound Stitches are the behaviour to keep, outbound Stitches are what the
implementation may assume about the rest of the program.

Example: Modfolio's CAS System. Many endpoints and services call it. Select it, fuzz every
inbound Stitch, recover what it actually does, prove that a compacted implementation does the
same, and swap it in.

## 2. Terms

| Here | Established term | Prior art |
|---|---|---|
| Verified optimization | Refinement; verified / proof-preserving transformation; correct by construction | CompCert, Aeneas |
| Prove new ≡ old for one change | Translation validation, equivalence checking | Alive2 |
| Search for a better equivalent | Superoptimization; equality saturation | STOKE; e-graphs (`egg`) |
| Shrink to exercised behaviour | Software debloating | CHISEL, RAZOR |
| Recover the spec from runs | Specification mining, likely invariants | Daikon |
| Old vs new on the same inputs | Differential testing / fuzzing | — |
| Inputs with a declared shape | Structure-aware, grammar- or generator-based fuzzing | libprotobuf-mutator, `arbitrary` + cargo-fuzz, proptest |

## 3. Who does what

A proof covers every input but only relative to a specification and a model; fuzzing samples
inputs but needs neither. Each does the job the other cannot:

| Step | Job | Tool | Evidence kind |
|---|---|---|---|
| 1. Isolate | Island = the System; inbound Stitches are entry points; outbound Stitches stubbed | `pw-isolate`, Stitch policies | — |
| 2. Discover | Run plain and structured fuzzing over every inbound Stitch; record inputs, outputs, traces | fuzz adapters | tests / fuzzing |
| 3. Specify | Mine candidate rules from traces (AI proposes; a person confirms) | spec mining, Bend over traces | statistics (never proof) |
| 4. Model | Lean model of what the System *means*; confirmed rules as theorems about it | Lean | proof (of the model) |
| 5. Transform | Propose a compacted implementation; accept a change only if the proof still holds | AI + Lean | — |
| 6. Refine | Prove the real code refines the model (Rust → Lean via Charon/Aeneas) | Aeneas, Lean | proof |
| 7. Check assumptions | Differential fuzzing old vs new; fault the model's assumptions (I/O, concurrency, limits) | fuzz adapters, Stitch faults | tests / fuzzing |
| 8. Measure | Show the transformation is faster or smaller | benchmarks, Bend statistics | statistics |

For a new System, start at step 4: write the specification first and the proof drives every
later optimization. For an existing System, step 2 is mandatory — the code is the only
specification there is.

## 4. Honesty rules

- **A proof is only as good as its specification.** Behaviour that fuzzing never reached is not
  in a mined specification, so a compaction may drop it. Each compacted System reports, per
  inbound Stitch: *proven*, *fuzzed only* (with coverage), or *unknown*.
- **A proof holds inside its model.** The model's assumptions (I/O, concurrency, panics, limits,
  the trusted Rust → Lean translation) are listed on the evidence and checked by step 7.
- **Proofs say nothing about speed.** Step 8 is measured, with confidence intervals.
- Statistics never discharge a proof obligation (AGENTS rule 5).

## 5. Structured fuzzing

A **fuzz template** is a block tree with holes, attached to an inbound Stitch:

```text
Page                              (template)
├─ TextBox Widget
│  └─ ⟨hole: any JSON value⟩
└─ Message Widget
   ├─ ⟨hole: channel name — string 1..64⟩ → ⟨hole: any⟩
   └─ ⟨hole: any⟩
```

- **Holes** carry generators: bounded string, number range, one-of, derived from a schema, any.
- **Structure may vary** within limits set on the template: add, drop, repeat or reorder
  children; omit required fields.
- **Shrinking stays inside the template**, so a failing case is still a readable input
  (a small Modfolio page, not random bytes).
- Block types are plugin data (`fuzz.template`, `fuzz.hole`, `fuzz.generator`); a domain plugin
  can derive templates from its own schemas.
- Bend aggregates coverage per Stitch and branch; low coverage marks where a mined
  specification is weak.

## 6. Prerequisites and order

1. **Code membership** ✅ — every System resolves to files and crates; undeclared crossings are
   reported per island ([systems-and-stitches](../contracts/systems-and-stitches.md#code-membership)).
2. Isolation V2–V5: sessions, first runs, stubs at outbound Stitches, fuzz adapters.
3. Language pack L-phases for Rust: Charon → Aeneas translation of an island.
4. Fuzz templates: the layout engine is built (`pw-fuzz`, ADR 0008: fixed spans, holes, repeats, choices, derived framing, shrinking); plugin block types for templates and a coverage-guided adapter remain.
5. A first end-to-end run on a small PatchWork System before an external one like Modfolio's CAS.

## 7. Open questions

- How much of a mined specification can be checked automatically before a person confirms it?
- Granularity of a swap: a whole System, or one Stitch's implementation at a time?
- Aeneas's Rust subset (no `unsafe`, limited concurrency): which Systems qualify today?

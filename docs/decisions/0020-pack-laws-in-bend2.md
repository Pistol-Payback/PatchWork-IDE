# ADR 0020 — Pack Laws in Bend 2: reliable islanding packs, qualified by three gates

- **Status:** proposed (draft for the owner's review, 2026-11-02); [design](../design/language-packs.md#9-pack-laws-in-bend-2-proposed-owner-direction-2026-11-02)
  (language-packs §8–§9).
- **Date:** 2026-11-02
- **Amends:** ADR 0006 (language packs: a pack now declares a Law and a qualification status),
  ADR 0018 decision 4 (click-to-clone copies the closure in by default), and the verification
  ladder in `docs/verification.md` (a pack Law is a proof about the pack's model, beside Lean's
  proofs about PatchWork's own model).
- **Model:** Bend 2 (`references/bend2`, HigherOrderCO/Bend at 2026-10-30): `LAWS.bend` declares
  rules, `PROOF.bend` proves them, the compiler refuses a change that breaks one, `--verdict`
  checks with a proven kernel. Not Bend 1 (`bend-lang` 0.2.38), which stays the analysis
  accelerator in `analysis/bend` (`docs/verification.md`).
- **Research:** Astra, 2026-11-02 (island boundaries, language-packs §8); Fable's review of the
  built code system (patchscript-acf-runtime §11, "Known gaps").

## Context

The owner's goal: click a System, or any block with code attached, clone it and all of its
dependencies into its own repository, and have it compile in its own isolate that can be tested.
That is only as reliable as the language pack that maps the code: which code a block owns, what it
depends on, what crosses its boundary, and what the build reads. Fable found the built Rust pack
and code system silently dropping what they cannot resolve (method calls, glob imports, macro
items), so an island can look closed when it is not, against hard rule 5.

Packs are written per language and grow over time, often by agents. Tests alone show that the
fixtures pass; they do not say what holds for layouts nobody wrote a fixture for. PatchWork
already uses Lean for its own invariants, as models with Rust mirrors; a pack needs the same kind
of guarantee, shipped and checked with the pack, in a form an agent changing the pack cannot
quietly break. Bend 2 is built for exactly that: declared laws the compiler enforces by demanding
proof on every edit.

## Decisions

1. **Every language pack declares a Law.** A pack ships `law/LAWS.bend` and `law/PROOF.bend`. The
   laws are stated over the pack's **language model** (Bend data types for the language's units,
   references, build units and configurations) and the pack's functions over it (`map`,
   `resolve`, `closure`, `plan`).
2. **Common laws, instantiated by every pack**, plus any the pack adds: **total classification**
   (every input is mapped or reported unsupported with a reason; nothing is silently dropped),
   **unique ownership**, **crossing completeness** (a reference between Systems is a crossing or
   an unknown), **closure** (a fixed point of `resolve`), **self-contained clone** (the build
   plan reads nothing outside the clone), **exclusion soundness** (language-packs §8), **binding
   policy** (name- or entity-following), **determinism**. "Every code layout" means every layout
   the model admits; every other layout is detected and reported. The common-law signature lives
   with PatchWork's pack protocol, so the host can tell which laws a pack proved.
3. **A reliable islanding pack passes three gates**, each recorded with its tool versions and
   inputs:
   1. **Law:** `bend PROOF.bend --verdict` passes for the common laws and the pack's own.
   2. **Fidelity:** the pack's qualification fixtures (its `QUALIFICATION.md`, including the
      language-packs §8 boundary fixture) and a corpus of real repositories produce no
      counterexample against the real toolchain, and every unsupported layout in them is
      reported. Qualification is by falsification.
   3. **Clone, build, test:** for every System and code-bearing block of the corpus, a clone with
      its closure builds offline in its isolate, its tests run, and the build read nothing outside
      the clone.
   A pack that passes only some gates is a **mapping pack**: it maps and traces, and the IDE says
   what it lacks. **Clone is offered only for blocks whose code every involved pack qualifies for
   all three.**
4. **The proof is about the model; the gaps are named.** A Law proves the pack's model and
   functions in Bend's semantics. Model fidelity (does the model match the real toolchain:
   macros, build scripts, generated code, conditional compilation) is closed only by the Fidelity
   gate. Implementation conformance is closed either by running the proven Bend code itself
   (compiled), or by differential tests of the pack's native mapper against the Bend functions on
   the fixture corpus, as Rust mirrors Lean today. Statistics and tests never stand in for the Law,
   and the Law never stands in for the Fidelity gate.
5. **Click-to-clone copies the closure in** (amends ADR 0018 decision 4's default): the clone holds
   the selection and everything its closure names, other Systems' code included; external packages
   stay pinned dependencies at the versions the origin resolved; outbound Stitches keep their
   pass / stub / block policies in the isolate; inbound callers stay behind and are covered by the
   merge preview (patchscript-acf-runtime §6). Referencing back stays available as a choice.
6. **Bend 2 is a qualification-time tool.** It has no native Windows (WSL only) and Windows is
   first-class (AGENTS rule 8), so Laws are checked in the pack repository's CI on Linux and in
   WSL locally; PatchWork never needs Bend 2 to run. A pack's qualification status ships with it
   (in its manifest, bound to the exact pack bytes that were qualified) and shows in Settings →
   Plugins.
7. **Lean stays PatchWork's proof system.** Lean (`proofs/`) proves PatchWork's own invariants
   (System graph, store, mounts, isolation closure); Bend 2 Laws are pack-owned and describe one
   language. PatchWork's isolation-closure theorem and a pack's closure law meet at the protocol:
   the host's closure assumes the pack's `resolve` satisfies the common closure law.

## Consequences

- The pack protocol (`schemas/language-pack.schema.json`) gains the common-law signature and the
  qualification record; `analyze-boundary` / `verify-boundary` (language-packs §8) are the
  operations the Law is about.
- The Rust pack is a mapping pack until its Law and gates pass; Clone stays unavailable for it
  meanwhile. Its first Law covers the paths E1 enforces today (free functions, the method
  bypass reported, the callback kept as an entry point, the feature-gated case).
- The known gaps in the built code system (patchscript-acf-runtime §11, phase C0) are exactly the
  total-classification and crossing-completeness laws failing; C0 fixes them in Rust first, and
  the Law then keeps them fixed.
- Pack repositories gain a Linux (or WSL) CI step with a pinned Bend 2 version; Bend 2's checker
  is young and its parser and translation are unproven, so the recorded version matters and a
  checker bug is treated like any other tool bug: the qualification is re-run.
- Bend 2's model works over numbers (`Nat`, `U32`), not text (strings are linked lists; no JSON):
  parsing stays in the pack's native mapper, and the model consumes its interned output.
- AGENTS rule 3 ("contracts move together") extends to packs: a pack change that alters what its
  mapper computes updates its Law, or the Law gate fails.

## Open questions

1. Where the common-law signature lives: PatchWork's protocol schema with a Bend rendering, or a
   shared Bend package on the Bend hub.
2. Whether the first Rust Law waits for the semantic tier, or proves today's syntax tier with
   method calls classified unsupported.
3. The size and makeup of the Fidelity corpus per language, and who maintains it.
4. How qualification is signed (by the gate run, against the pack's exact bytes) and when it
   expires (a new Bend 2, compiler or pack version).

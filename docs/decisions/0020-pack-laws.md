# ADR 0020 — Pack Laws: what a pack claims, how it proves it, and three qualification gates

- **Status:** proposed (draft for the owner's review, 2026-11-02); [design](../design/language-packs.md#9-pack-laws-proposed-owner-direction-2026-11-02)
  (language-packs §8–§9).
- **Date:** 2026-11-02
- **Amends:** ADR 0006 (language packs: a pack now declares a Law and a qualification status),
  ADR 0018 decision 4 (click-to-clone copies the closure in by default), and the verification
  ladder in `docs/verification.md` (a pack Law is a proof about the pack's model, beside Lean's
  proofs about PatchWork's own model).
- **Proof options (owner):** Bend 2 and Lean are **options a pack may use to verify it does what
  it claims**, not requirements. Bend 2 (`references/bend2`, HigherOrderCO/Bend at 2026-10-30):
  `LAWS.bend` declares rules, `PROOF.bend` proves them, the compiler refuses a change that breaks
  one, `--verdict` checks with a proven kernel. Lean 4 (`references/lean4`): what PatchWork's own
  `proofs/` use. Bend 2 is not Bend 1 (`bend-lang` 0.2.38), which stays the analysis accelerator
  in `analysis/bend`.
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
fixtures pass; they do not say what holds for layouts nobody wrote a fixture for. A pack therefore
states what it claims (its Law) in a form PatchWork can read, and backs it with a proof in a
checker the pack chooses, plus qualification against the real toolchain.

## Built

The Rust pack's closure law: `patchwork-rust/law` (Lean 4), run by the Plugins gate, with `closure` in the pack held to it by a
differential test. The common-law signature, the manifest's qualification record and the other laws aren't built.

## Decisions

1. **Every language pack declares a Law: what it claims.** The Law is stated over the pack's
   **language model** (its units, references, build units and configurations) and the pack's
   functions over it (`map`, `resolve`, `closure`, `plan`). The **common-law signature** is
   tool-neutral and lives with PatchWork's pack protocol, so the host can read which laws a pack
   claims and which it proved, whatever the checker.
2. **Pack laws and host laws are split** (Fable's second pass). A pack knows units and
   references, not Systems, so it proves only what it can know; the host proves what it computes
   from the pack's answers, in PatchWork's Lean proofs where the System graph already lives.
   - **Pack laws** (every islanding pack): **total classification** (every input is mapped or
     reported unsupported with a reason; nothing silently dropped), **reference completeness**
     (every reference between units is resolved or classified unknown), **closure** (a fixed
     point of `resolve`), **determinism**, and its **declared model gaps**. **Exclusion soundness**
     (language-packs §8) is a pack law only at tiers whose model expresses dependence (types,
     dispatch); a syntax-tier model treats every unresolved call as unknown instead.
   - **Host laws** (Lean, `proofs/`): **unique ownership** (the partition of claims,
     `system.paths-partition`), **binding policy** (the selector binder in `pw-isolate`), and
     **crossing completeness over Systems** (given reference completeness from the pack).
   "Every code layout" honestly means the classifier is **total**: necessary, not sufficient, since
   a pack could classify everything unsupported. The Fidelity gate therefore publishes, per corpus,
   the share of units mapped against unsupported, so a Law's usefulness is visible.
3. **The pack chooses how to verify its Law.** Accepted checkers: **Bend 2** (`law/LAWS.bend`,
   `law/PROOF.bend`, checked with `--verdict`) and **Lean 4** (a `lake` project in `law/`). The
   qualification record names the checker and its version. Another checker can be accepted by a
   later ADR; tests and statistics are never a checker (hard rule 5).
4. **A reliable islanding pack passes three gates**, each recorded with its tool versions and
   inputs:
   1. **Law:** the pack's proof of the common laws and its own passes in its chosen checker.
   2. **Fidelity:** the pack's qualification fixtures (its `QUALIFICATION.md`, including the
      language-packs §8 boundary fixture) and a corpus of real repositories produce no
      counterexample against the real toolchain, and every unsupported layout in them is
      reported. Qualification is by falsification.
   3. **Clone, build, test:** for every System and code-bearing block of the corpus, a clone with
      its closure builds offline in its isolate under a **filesystem-restricted sandbox** (E4),
      its tests run, and the build read nothing outside the clone **and the allowed outside set**:
      the pinned toolchain and the read-only package cache holding the pinned external
      dependencies, nothing else. "Self-contained clone" is this **observed** property, not a
      law: whether a build reads outside depends on build scripts, the environment and
      `include!`, which no language model contains. Qualification runs the clone machinery
      itself, unreleased, so the gate is not circular.
   Each law is stated non-vacuously (over an input inventory independent of the mapper, least
   closure, behavioural exclusions with witnesses, a declared execution base; gate 3 split into
   admitted positive cases and required refusals on negative fixtures), as language-packs §9
   specifies. Qualification is **per pack and per published profile** (target, features, test
   mode); a mixed-pack selection is qualified only when every pack on it is, for that profile, and
   the seams between them are covered.
   A pack that passes all three offers a **qualified Clone**: enforcement and exclusions are
   claimed. Any other pack is a **mapping pack** and offers an **advisory clone** (owner confirmed, 2026-11-02), as ADR 0018
   decision 4 already allows: unknowns listed at E0, no enforcement claimed, labeled as such.
5. **The proof is about the model; the gaps are named.** A Law proves the pack's model and
   functions in the checker's semantics. Model fidelity (does the model match the real toolchain:
   macros, build scripts, generated code, conditional compilation) is closed only by the Fidelity
   gate. Implementation conformance is closed either by running the proven code itself (Bend 2
   compiles to C or JavaScript; Lean compiles too), or by differential tests of the pack's native
   mapper against the proven functions on the fixture corpus, as PatchWork's Rust mirrors its Lean
   models. The Law never stands in for the Fidelity gate.
6. **Click-to-clone copies the closure in** (amends ADR 0018 decision 4's default and
   clone-merge-build §4.1 step 2, "Default: reference"): the clone holds
   the selection and everything its closure names, other Systems' code included; external packages
   stay pinned dependencies at the versions the origin resolved; outbound Stitches keep their
   pass / stub / block policies in the isolate; inbound callers stay behind and are covered by the
   merge preview (patchscript-acf-runtime §6). Referencing back stays available as a choice.
7. **Checkers run at qualification time, not in the IDE.** PatchWork never needs Bend 2 or a
   pack's Lean project to run. Bend 2 has no native Windows (WSL only) while Windows is first-class
   (AGENTS rule 8), so a Bend 2 Law is checked in the pack repository's CI on Linux and in WSL
   locally; Lean runs on both. A pack's qualification status ships with it (in its manifest, bound
   to the exact pack bytes that were qualified) and shows in Settings → Plugins.
8. **PatchWork's own invariants stay in Lean** (`proofs/`: System graph, store, mounts, isolation
   closure). A pack's Law is pack-owned and describes one language. They meet at the protocol: the
   host's isolation-closure theorem assumes the pack's `resolve` satisfies the common closure law.

## Consequences

- The pack protocol gains a schema file (`schemas/language-pack.schema.json`, which does not
  exist yet) with the common-law signature and the qualification record (checker, version, gates
  passed, pack bytes); `analyze-boundary` / `verify-boundary` (language-packs §8) are the
  operations the Law is about.
- **Rust first: Lean, at crate granularity.** Gate 1 in Lean over a syntax-tier model is feasible
  with the repository's toolchain and skills. Gate 2 needs an independent oracle, which is the
  semantic tier (rust-analyzer / SCIP), so it is scheduled with that tier; gate 3 at crate
  granularity is close to what `patchwork island` does today; item granularity stays unsupported
  (`PatchWork-Plugins/patchwork-rust/QUALIFICATION.md`). Until then the Rust pack is a mapping pack with advisory clones.
- **One capability vocabulary.** The protocol's capabilities map onto the operations:

  | Operation (patchscript-acf-runtime §11) | Protocol capabilities (language-packs §3, §8) | Law functions |
  |---|---|---|
  | map | `syntax`, `symbols` | `map` |
  | resolve | `symbols`, `flow`, `analyze-boundary` | `resolve`, `closure` |
  | reproduce | `build-island` | `plan` |
  | isolate | `interpose`, `harness`, `verify-boundary` | (observed, gate 3) |
- The known gaps in the built code system (patchscript-acf-runtime §11, phase C0) are exactly the
  total-classification and reference-completeness laws failing (and the host's crossing completeness with them); C0 fixes them in Rust first, and
  the Law then keeps them fixed.
- Choosing Bend 2: a Linux (or WSL) CI step with a pinned version; its checker is young and its
  parser and translation are unproven, so the recorded version matters; its model works over
  numbers (`Nat`, `U32`), not text, so parsing stays in the pack's native mapper. Choosing Lean:
  PatchWork's own toolchain and skills (`lean-proofs`) apply.
- AGENTS rule 3 ("contracts move together") extends to packs: a pack change that alters what its
  mapper computes updates its Law, or the Law gate fails.

## Open questions

1. The size and makeup of the Fidelity corpus per language, and who maintains it.
2. How qualification is signed (by the gate run, against the pack's exact bytes) and when it
   expires (a new checker, compiler or pack version).

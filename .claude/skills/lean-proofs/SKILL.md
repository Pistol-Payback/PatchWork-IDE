---
name: lean-proofs
description: Use when adding or changing an invariant, a System-graph operation, a workspace-store rule, or anything in proofs/. Covers modelling a PatchWork rule in Lean 4, proving preservation/soundness, building with lake, and keeping the Rust mirror in sync.
---

# Lean proofs

Toolchain: `proofs/lean-toolchain` (Lean v4.35.0 via elan). Core library only — no Mathlib
without an ADR. Binaries: `~/.elan/bin/lake`, `~/.elan/bin/lean` (on PATH after a new shell).

## Build

```bash
cd proofs && lake build
```

A build with `sorry` prints a warning — treat it as a failure; never commit `sorry`.

## Patterns

**Operation preservation** — for each mutating CLI operation:

```lean
def addStitch (g : SystemGraph) (s : Stitch) : SystemGraph := ...
theorem addStitch_wellFormed (g s) (hg : g.WellFormed) (hs : s.WellFormed g) :
    (g.addStitch s).WellFormed := ...
```

The hypotheses are the operation's preconditions; the Rust code must check exactly those.

**Decidable checker** — for each `Prop` invariant the Rust side checks:

```lean
def check (g : SystemGraph) : Bool := ...
theorem check_iff (g) : g.check = true ↔ g.WellFormed := ...
```

The Rust port then only has to match `check`, a small executable spec.

## Workflow

1. State the rule in the owning `docs/contracts/*.md` with a rule id.
2. Model it in `proofs/PatchWorkProofs/<Area>.lean`; import it from `PatchWorkProofs.lean`.
3. Prove; useful tactics in core: `simp [defs]`, `intro`, `rcases`, `obtain`, `exact`,
   `List.mem_cons`, `List.mem_filter`, `List.any_eq_false`, `List.all_eq_true`.
4. Mirror in Rust with a unit test per theorem-relevant case.
5. Point the architecture contract's `verification` entry at `file#theorem` with `status: passing`.
6. If you cannot prove it, record the gap in `docs/roadmap.md` "Known gaps" — do not weaken
   the statement silently.

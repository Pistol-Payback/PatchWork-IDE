# Verification: proofs, statistics and evidence

PatchWork is built *with* the method it sells. Every architectural claim about PatchWork
itself lives in a contract (`contracts/`), and every contract names how it is discharged.

## Evidence ladder

| Strength | Kind | Tool | Lives in |
|---|---|---|---|
| 1 (strongest) | **Proof** — holds for all inputs of the formal model | Lean 4 (via `elan`/`lake`) | `proofs/` |
| 2 | **Decidable check** — a proved-sound checker run over real data | Lean-specified, Rust-implemented | `crates/*` + `proofs/` |
| 3 | **Statistical** — observed frequency + confidence over workloads | Bend kernels, Rust ingest | `analysis/` |
| 4 | **Test / fuzz / scan** | cargo test, fuzzers, ZAP | `tests/` |

Rules:

- Statistical confidence **never** replaces a proof. Statistics decide *where to look*;
  proofs decide *what is true of the model*; tests decide *whether the code matches the model*.
- Every evidence record names the revision it was produced against. Stale evidence is shown
  as stale, never silently reused.
- An impact report must list its **unknowns** (dynamic dispatch, unobserved paths,
  un-indexed languages). Hiding an unknown is a contract violation (`impact.unknowns-surfaced`).

## Lean 4 — `proofs/`

- Toolchain pinned in `proofs/lean-toolchain` (currently `leanprover/lean4:v4.35.0`).
- Build: `lake build` from `proofs/` (or `scripts/check.ps1`).
- No Mathlib yet — the model is small and core Lean keeps builds at seconds. Add Mathlib only
  when a proof genuinely needs it, and record that in an ADR.
- Pattern per CLI mutation: a Lean `def` mirroring the operation, a `WellFormed` invariant,
  and a `*_wellFormed` preservation theorem. Pattern per checker: a `Bool` function plus a
  `check_iff` theorem, so the Rust port only has to match a tiny, proved spec.
- Current theorems (`PatchWorkProofs/SystemGraph.lean`): `Stitch.check_iff`,
  `SystemGraph.check_iff`, `addStitch_wellFormed`, `addSystem_wellFormed`,
  `removeSystem_wellFormed`. (`PatchWorkProofs/Isolation.lean`): `side_*_iff`,
  `side_exhaustive`, `crosses_iff`, `side_complement`, `selected_in_island`,
  `island_mono_fuel`, `child_in_island`, `island_mono_sel`. (`PatchWorkProofs/Lift.lean`):
  `lift_visible`, `lift_in_island`, `liftStitch_hidden`, `liftStitch_drawn`.
  (`PatchWorkProofs/Layout.lean`, ADR 0030): `place_prefix`, `place_aligned`, `place_disjoint`,
  `intern_get`, `intern_keeps`, `intern_eq_iff`.
  (`PatchWorkProofs/Mount.lean`, ADR 0018): `rename_wellFormed`, `union_wellFormed`,
  `Stitch.wellFormed_mono`. (`PatchWorkProofs/Facts.lean`, ADR 0021): `publish_refuses_stale`,
  `publish_sound`, `crash_sound`, `retire_sound`, `retire_keeps_pinned`, `retire_keeps_named`.
  (`PatchWorkProofs/Influence.lean`, ADR 0022): `propose_files`, `record_files`,
  `analysis_unchanged`, `apply_guarded`, `apply_writes_only_its_file`, `apply_once`,
  `recover_sound`, `recover_idempotent`, `merge_keeps_left`, `merge_keeps_right`,
  `write_considers`, `write_decided`, `depends_applied`; the Apply protocol: `reserve_exclusive`,
  `prepare_needs_base`, `complete_once`, `recover_respects_live`, `recover_sound'`,
  `recover_idempotent'`.

## Statistical control-flow analysis — `analysis/`

Three layers, kept separate in storage and in reports:

1. **Potential reach** — static: everything reachable through calls, Stitches, data flow.
2. **Observed reach** — dynamic: what instrumented runs actually exercised, per workload.
3. **Impact model** — combines reach, frequency, criticality (from contracts), regression
   history and confidence.

Frequency is not risk: a permission branch hit once in a thousand runs can be the most
critical node in the report. Criticality comes from contracts, not from counts. Observed
frequencies are always conditioned on a named workload, and correlated paths are never
combined by naive multiplication of edge probabilities.

### Bend — `analysis/bend/`

Bend (`bend-lang` 0.2.38, HVM 2.0.22, installed via `cargo install`) is used for graph
analytics that are naturally tree/fold shaped: reach summation, Monte-Carlo path sampling,
information-gain scoring for test selection. Bend parallelises every `fold`/`bend` branch.

- `bend run-rs file.bend` — portable interpreter (works on Windows, used in CI).
- `bend run-c` / `run-cu` — native C / CUDA backends (need gcc / nvcc; optional).
- `reach.bend` — seed kernel: folds a call tree, returns observed reach and unobserved-node
  count.

Bend is an analysis accelerator, not a dependency of the core: the Rust engine must produce
correct (if slower) results without it.

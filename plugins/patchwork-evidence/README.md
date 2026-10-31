# patchwork-evidence

Contracts and the evidence that discharges them, plus the raw material for statistical
control-flow analysis.

- `evidence.contract` → `constrains` any block; `verifiedBy` owns `evidence.record`s.
- `evidence.workload` owns `evidence.observation`s (`hits` out of `runs` for one block).
- `evidence.criticality` marks how bad a failure of a block would be.

Keep these three ideas separate when mapping: **reach** comes from links, **frequency** from
observations, **criticality** from contracts and criticality blocks. Never infer one from
another. See `docs/contracts/evidence.md`.

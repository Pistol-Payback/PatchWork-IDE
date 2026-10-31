# Contract: Architecture contracts and evidence

Normative for `sys.verify` and `sys.impact`. Schema:
`schemas/architecture-contract.schema.json`. Instances: `architecture/contracts/*.json`.

## Architecture contracts

A machine-readable claim about a System, Stitch or symbol. One file per contract:

```json
{
  "id": "workspace.write-is-transactional",
  "category": "safety",
  "constrains": ["sys.workspace", "stitch.workspace.write-file.editor"],
  "statement": "A write either produces exactly one new revision or leaves the store unchanged.",
  "verification": [
    { "kind": "proof", "ref": "proofs/PatchWorkProofs/Store.lean#write_atomic", "status": "planned" },
    { "kind": "test", "ref": "crates/pw-store/tests/write.rs", "status": "planned" }
  ]
}
```

Categories: `safety` (must never happen), `liveness` (must eventually happen), `security`
(an attacker must never achieve), `performance` (measurable limit), `optimization` (what to
minimise/maximise), `structure` (boundary/dependency rules).

Verification kinds, strongest first: `proof`, `check`, `statistical`, `test`, `fuzz`,
`scan`, `review`. Status: `planned`, `passing`, `failing`, `stale`.

## Evidence

An Evidence block records one verification run: `{ contract, kind, ref, revision, result,
producedAt, tool, details }`. Rules:

| Rule | Statement |
|---|---|
| `evidence.revision-stamped` | Evidence names the workspace revision (or git commit) it ran against. |
| `evidence.stale-visible` | Evidence older than the last change to anything it covers is shown as `stale`. |
| `evidence.no-upgrade` | Statistical or test evidence never marks a `proof` obligation as satisfied. |
| `impact.unknowns-surfaced` | An impact report lists every unresolved edge class it skipped (dynamic dispatch, unindexed languages, unobserved paths). |

## Impact reports

Schema: `schemas/impact-report.schema.json`. Keeps **potential reach** (static),
**observed reach** (per named workload, with sample counts), **criticality** (from
contracts), **confidence**, **proof obligations**, **recommended tests** and **unknowns** as
separate fields. Frequency never stands in for criticality.

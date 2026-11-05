# Contract: Architecture contracts and evidence

Normative for `sys.verify` and `sys.impact`. Schema:
`schemas/architecture-contract.schema.json`. Instances: `architecture/contracts/*.json`.

## Architecture contracts

A machine-readable claim about a System, Stitch or symbol. One file per contract:

```json
{
  "id": "workspace.write-is-transactional",
  "category": "safety",
  "constrains": ["sys.workspace", "ep.workspace.write-file"],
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

## Runs (ADR 0008)

A run executes suites against selected Systems and stores
`.patchwork/runs/<UTC id>/run.json` (`pw_run::Run`): revision, suites (`ran` / `skipped` /
`failed` with a note), findings, per-System statistics and the subtree roll-up.

| Rule | Statement |
|---|---|
| `runs.revision-stamped` | A run records the git commit it ran against (`+dirty` when tracked files had changes), a **snapshot** digest of its effective inputs (every tracked and untracked, not-ignored file's path and bytes), so different working trees never share an identity, and the toolchain versions it used. |
| `runs.findings-attributed` | Every finding names a System that exists in the ACF (by code membership: the failing file, the crate's owner, the server's owner, the faulted Stitch's caller) and, when one applies, a Stitch. |
| `runs.nothing-dropped` | A suite that cannot run (tool missing, System not selected, build failure) is recorded as `skipped` or `failed` with its reason. |
| `runs.rollup-checked` | The Bend roll-up is kept only when the Rust mirror agrees; otherwise the run says the Rust numbers were kept and why. |

| `runs.session-isolated` | A session run (ADR 0010) builds each crate owned inside an island against facades of the Systems outside it, under the session's policies, and records per boundary Stitch the policy and the tier achieved (E1 outbound, E0 inbound, E2 faults where a fault point exists). A failure at a stub is a stub hit, not an error. |
| `runs.group-distinct` | A group's totals (ADR 0011) sum the own counters of the distinct Systems it contains through forward links; a System reached through two paths counts once. Systems keep rolling up through the ownership tree (Bend, checked by Rust). |
| `runs.proofs-named` | The proofs suite builds exactly the Lean modules named by `proof` verifications of contracts constraining the island's blocks, and grades each theorem `passing`, `failing`, `missing`, `incomplete` (`sorry`) or `planned`; only `passing` counts as a checked proof. |

Severities: test failing in every run, fuzz panic/hang/abort, ZAP High/Medium, a server that
does not survive a fault → **error**; flaky test, ZAP Low, an ungraceful but surviving fault
→ **warning**; ZAP Informational → **info**. Proofs: failing or missing → **error**, `sorry`
→ **warning**; a stub reached in a session run → **info**.

## Evidence

An Evidence block records one verification run: `{ contract, kind, ref, revision, result,
producedAt, tool, details }`. Rules:

| Rule | Statement |
|---|---|
| `evidence.revision-stamped` | Evidence names the workspace revision (or git commit) it ran against. |
| `evidence.stale-visible` | Evidence older than the last change to anything it covers is shown as `stale`. For runs (Rust check, `pw_run::stale`): a run records a digest of each System's own files (`digests`); a System whose files differ now — or that gained or lost files — is stale, and so is every node that contains it. Runs made before digests were recorded are of unknown staleness and are never marked. The desktop greys stale halos (`· stale`) and says so in the Errors tab and the Runs panel. |
| `evidence.no-upgrade` | Statistical or test evidence never marks a `proof` obligation as satisfied. |
| `impact.unknowns-surfaced` | An impact report lists every unresolved edge class it skipped (dynamic dispatch, unindexed languages, unobserved paths). |

## Impact reports

Reach is only as complete as the language pack's facts: blast radius isn't reliable until a finished pack fully defines
the primitives of each language in use ([where it stands](../design/blast-radius-precision.md#where-it-stands)). A report
never claims more: what the facts can't resolve is an unknown, not an absence.

`patchwork impact <symbol | file:line | --diff [rev]>` (ADR 0012, `pw-impact`) builds one.
Schema: `schemas/impact-report.schema.json`. Keeps **potential reach** (static),
**observed reach** (per named workload, with sample counts), **criticality** (from
contracts), **confidence**, **proof obligations**, **recommended tests** and **unknowns** as
separate fields. Frequency never stands in for criticality.

- **Potential reach** walks resolved references backwards from the target's items (bounded:
  depth 8, 5000 items; `truncated` when cut). Reached items carry their owning System and the
  `via` path; a step that calls a Stitch's own symbol names that Stitch; the Systems reached
  are listed too.
- **Unknowns** (`impact.unknowns-surfaced`, Rust check `crates/pw-impact/tests/unknowns.rs`):
  method calls and trait dispatch, macro output, other-language files in touched Systems, no
  runtime evidence, and a cut walk — whenever they apply.
- `observed` is empty and `criticality` unset until coverage ingest and contract criticality
  exist; frequency never fills either.

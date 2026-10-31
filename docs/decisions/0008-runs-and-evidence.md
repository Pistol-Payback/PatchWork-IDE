# ADR 0008 — Runs: tests, structured fuzzing, ZAP and fault injection as evidence on Systems

- **Status:** accepted
- **Date:** 2026-10-31
- **Refines:** ADR 0005 (isolated verification: first runs, fault policies), ADR 0006 (tools
  behind adapters), the evidence contract.
- **Design inputs:** [verified optimization](../design/verified-optimization.md) §5 (structured
  fuzzing), [code identity and externals](../design/code-identity-and-externals.md).

## Context

PatchWork exists to gather evidence about Systems: statistics, control flow, security testing,
fuzzing and proofs, on isolated islands. Until now its own architecture had proofs and structural
checks but no executed evidence. The first slice runs PatchWork's own tools against PatchWork
and shows the results where the architecture lives: on the System blocks in the render window.

## Decisions

1. **A run** (`pw-run`, System `sys.run`) takes a selection of Systems (with their sub-Systems)
   and a set of suites, executes them against the primary root, and stores one
   `.patchwork/runs/<UTC id>/run.json` with the git revision (`+dirty` when the tree changed).
   Suites that cannot run are recorded as `skipped` or `failed` with the reason, never dropped.
2. **Every result is a finding on a System** (and Stitch, when one applies), attributed through
   code membership: a test failure or panic by the file it names, a crate build failure by the
   crate's owner, a ZAP alert by the System owning the server, a fault by the Stitch faulted.
   Severity: error, warning, info.
3. **Suites:**
   - **tests** — each selected System's crates, `cargo test` repeated *n* times (default 5) in a
     separate target directory. Failing every time → error; failing sometimes → flaky (warning).
   - **fuzz** — `pw-fuzz`, a format-agnostic **structured** fuzzer: inputs are layout trees over
     bytes (fixed spans left alone, holes generated and mutated, repeats and choices varying the
     structure, derived lengths/counts/CRCs recomputed; a rare mutation breaks framing on
     purpose and says so). Panics are caught and shrunk within the layout; a watchdog reports
     hangs; one process per target, and an abort is replayed with the in-flight input recorded.
     Not coverage-guided.
   - **zap** — `patchwork serve` (`sys.serve`, localhost-only, read-only HTTP JSON API over the
     CLI) is the scan target: ZAP's Automation Framework imports its OpenAPI document and runs a
     passive and a bounded active scan; High/Medium → error, Low → warning.
   - **faults** (reliability) — `pw-fault` puts a fault point before every outbound Stitch of
     `serve`; each Stitch gets an injected error, panic and 1.5 s stall at rate 0.5
     (`PW_FAULTS`). Graceful means: JSON envelope every time, 503 for errors, 500 for panics,
     stalls only slow the faulted calls, the server survives.
4. **Statistics** per System: pass rate with a 95 % Wilson interval, run-time mean and spread,
   failing and flaky tests, fuzz executions/crashes/hangs, ZAP alerts by risk, fault scenarios
   survived. **The roll-up** of each subtree is computed by a Bend kernel generated from the
   System tree (`analysis/bend/rollup.bend`) and checked by a Rust mirror; the run records which
   engine's numbers it kept.
5. **The desktop** shows the latest run: halos on Systems in the render window (red errors,
   yellow warnings, green evidence without problems; parents show their subtree), an **Errors**
   tab in Block Details with findings, locations (open in a code tab), Stitches and statistics,
   and a **Runs** rail panel to choose suites, run the selected Systems in the background and
   watch progress. The CLI has `patchwork run`, `patchwork runs` and `patchwork serve`.

## Consequences

- New Systems: `sys.serve`, and under Verification `sys.run`, `sys.fuzz`, `sys.fault`; every
  crate dependency between them is a declared Stitch.
- Evidence is executed, revision-stamped and attributable, but it is **evidence, not proof**
  (`evidence.no-upgrade`).
- Known limits: fuzzing is not coverage-guided; fault points exist only in `serve`; tests are
  attributed per crate (not per Stitch); ZAP scans only `serve`; runs are not yet ACF blocks
  (isolation V2) and do not yet stub outbound Stitches of an island (V4).

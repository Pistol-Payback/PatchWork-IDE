---
name: blast-radius
description: Use before modifying a function, Stitch or System that other code depends on, when asked what a change could break, when choosing which tests to run, or when working on statistical control-flow analysis or Bend kernels in analysis/.
---

# Blast radius

Rules: `docs/contracts/evidence.md` (impact reports), `docs/verification.md`.

## By hand (when the language pack has no facts)

1. `patchwork links <system>` for the System you are changing. Every **Endpoint** whose symbol
   you touch reaches the Systems on the other side of the Stitches that reference it.
2. Repeat for each caller System (depth ≤ 3) to build the potential reach by hand.
3. Read the `contracts` on those Stitches — they set criticality, not call frequency.
4. Search callers with grep for symbols inside your System.
5. Write down unknowns (dynamic dispatch, macros, FFI, unindexed languages) in your summary.

## Evidence from runs (ADR 0008)

```bash
patchwork run --select sys.isolate --suites tests,fuzz      # one System and its sub-Systems
patchwork run --suites tests --repeat 10                    # reliability: flaky tests
patchwork runs                                              # stored runs; `patchwork runs <id>`
```

A run attributes every finding to a System (and Stitch) and stores
`.patchwork/runs/<id>/run.json`. Before changing a System, read its latest findings and
statistics (pass rate with Wilson interval, fuzz crashes and hangs, ZAP alerts, fault scenarios
survived). After changing it, re-run the same suites on it and its callers. Suites that could not
run are listed as `skipped`/`failed` with the reason — report them, don't read them as passes.

## `patchwork impact` (ADR 0012)

```bash
patchwork impact pw_isolate::plan                 # a function, type (with its methods) or module
patchwork impact crates/pw-isolate/src/lib.rs:180 # the item spanning a line
patchwork impact --diff HEAD                      # what your uncommitted changes could affect
patchwork call impact:tests                       # before a commit: run the tests of the Endpoints reached
```

Read in this order: `unknowns` → `contracts`/`proofObligations` → `potential` with
`criticality` → `observed` per workload → `recommendedTests`. Never drop an unknown from what
you report.

Blast radius is only as complete as the language pack's facts, and the pack isn't finished: close a gap in
reach in the pack, not with a workaround in the impact engine. Don't write a full test suite for it yet: test the bug or
behaviour at hand.

**Known blind spots** ([blast-radius precision](../../../docs/design/blast-radius-precision.md)):
the report does not yet list changed items that have no resolved caller (method calls are
unresolved at the syntax tier), changed files in languages without a pack (JS, HTML, CSS),
configuration and data (block type packs, ACFs, `tauri.conf.json`), or calls made by name across
languages (`invoke('x')`, `data-cmd="x"` → Tauri commands). Before trusting a diff report, list
the changed files yourself (`git diff --name-only <rev>`) and review whatever the report leaves
out. When you hit a new blind spot, add it to that design doc.

## Statistics rules

- Frequency ≠ risk. A rarely hit authorization branch can be the most critical node.
- Observed frequencies are only meaningful per named workload.
- Never multiply edge probabilities along correlated paths.
- Statistics choose where to look; proofs decide what is true.

## Bend kernels (`analysis/bend/`)

```bash
bend run-rs analysis/bend/reach.bend
bend run-rs analysis/bend/rollup.bend    # the run roll-up kernel (pw-run generates `main`)
```

`run-rs` works everywhere; `run-c`/`run-cu` need gcc/nvcc. Shape kernels as `fold` over a
tree or `bend` generators so HVM parallelises them. Kernels are accelerators: the Rust
engine must give the same answer without them.

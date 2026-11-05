# ADR 0010 — Isolated verification sessions: sessions as ACF, runs on E1 islands, proofs as evidence

- **Status:** accepted
- **Date:** 2026-10-31
- **Refines:** ADR 0005 (isolated verification, phases V2 and V3), ADR 0008 (runs),
  ADR 0009 (E1 isolated builds).

## Context

Islands (V1) could be planned from a selection and one System built in isolation (E1,
`patchwork island`), but a selection, its policies and the evidence a run produced lived only in
the desktop or on the command line. Runs tested crates with all their real dependencies, and
the Lean proofs named by contracts were never run as part of a run.

## Decisions

1. **Sessions are ACF blocks** of the default `patchwork-testing` plugin: a `testing.session`
   (`mode`, `suites`, `summary`; `selects` → Systems; owns `policies`) and one
   `testing.stitch-policy` per boundary direction whose policy was set (`policy`
   pass / stub / block / fault, optional `fault` spec; `stitch` → the Stitch, `from` → the
   calling System, optional `endpoint` → one Endpoint it overrides, ADR 0013; a direction into
   an External System only takes `pass`, since isolated builds keep external packages real). Sessions are
   read by shape — a block with a `selects` link — so a plugin may extend these types;
   creating them uses the default ids after checking the registry knows them.
2. **Line-preserving ACF edits** (`pw_core::edit`): block upsert and removal keep every other
   line byte for byte, so a session or policy change is a small git diff (new block lines, the
   roots line). A file in another layout is rewritten in the one-block-per-line layout once.
   The CLI, the desktop and `pw-isolate` reach it through declared `Stitch_EditAcf` Stitches.
   *(Retired by ADR 0019: an ACF is binary, so there are no lines to preserve.)*
3. **Session runs** (`pw_run::run_session`, `patchwork session run <id>`): the session's
   Systems, mode and suites (default tests and proofs). Per island:
   - **tests** build every crate owned inside the island in an E1 projection. Stitches to
     Systems outside the island go through facades under the session's policies; Stitches to
     Systems inside stay real. A failure at a stub is expected under `stub` and reported as a
     stub hit; any other failure is an error on the System. `fault` acts as `pass` at E1 and is
     reported with its tier.
   - **faults** inject only on Stitches whose policy is `fault`, with the session's spec
     (default `error@0.5`), where a fault point exists (E2).
   - **proofs** (new suite, also in plain runs): every `proof` verification of a contract that
     constrains a block of the island names a module and a theorem
     (`proofs/<Lib>/<Mod>.lean#Theorem`); each module is built once with `lake`. Status:
     `passing`, `failing` (does not build), `missing` (no such declaration), `incomplete`
     (`sorry`), `planned`. Failing and missing are errors; incomplete is a warning.
   The run records the session id, per island the boundary policies with the tier each
   achieved and every crate's isolated build, and the proof results.
4. **Desktop**: the Isolation panel lists the ACF's sessions (load one: its Systems become the
   selection, its mode, suites and policies the panel's), puts a pass / stub / block / fault
   control on every inbound and outbound Stitch, and offers **Save session** and **Run
   session** (saves, then runs in the background). The Runs panel shows a session run's islands
   and proofs; findings reach the render window's halos and the Errors tab as for any run.
5. **Proofs are evidence about their models.** A passing proof says the Lean model holds; the
   contract says what that model stands for. Tests and statistics never satisfy a proof
   obligation (`evidence.no-upgrade`).

## Consequences

- A session round-trips through the ACF and git: `patchwork session new` / `policy` write one
  line each; `architecture/patchwork.acf` carries `session.isolation` (sys.isolate with a
  stubbed Indexer Stitch, tests and proofs).
- Inbound policies are advisory (E0): an island's callers are outside it, so nothing is cut.
- `record` and `observe` policies (ADR 0005 §5) and E2 interposition remain V5; per-Stitch
  test attribution and Lean-backed stubs remain V9.

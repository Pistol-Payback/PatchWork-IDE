# patchwork-testing

Isolated verification sessions (ADR 0005, ADR 0010).

- `testing.session` → `selects` the Systems under test (they become one island, or one per
  System with `mode: separately`), owns its `policies`, and names the `suites` to run.
- `testing.stitch-policy` → the `stitch` it governs and its `policy`:
  - `pass` — the real call (default for boundary Stitches without a policy);
  - `stub` — replaced by a stub; tests that reach it fail at a `PatchWork stub:` marker;
  - `block` — removed: code that calls it does not build;
  - `fault` — fails at runtime (`fault`: `error`, `panic` or `delay:<ms>`, at a rate) where the
    Stitch has a fault point; elsewhere it passes and the run says so.

Sessions live in the same ACF as the Systems they select, one block per line, so they diff
cleanly in git. `patchwork session new|policy|list|run` edits and runs them; the desktop's
Isolation panel does the same.

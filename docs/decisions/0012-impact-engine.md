# ADR 0012 — Impact engine: potential reach through calls and Stitches

- **Status:** accepted
- **Date:** 2026-10-31
- **Refines:** roadmap Phase 3; contract `impact.unknowns-surfaced`; live activity (blast radius).

## Context

PatchWork could say what changed (live activity) but not what a change could affect. The
impact report schema and the `blast-radius` skill described `patchwork impact`; `sys.impact` was
planned. The language pack now resolves references to items, and code membership maps items to
Systems and calls to the Stitches they cross — enough for a first, honest potential reach.

## Decisions

1. **New crate `pw-impact` (`sys.impact`).** Potential reach walks resolved references
   *backwards* from the target's items (callers, transitively), bounded by depth (default 8)
   and size (5000 items), and says when a bound cut it (`truncated`).
2. **Targets:** a qualified path (a type brings its methods), `file:line` (the innermost item
   spanning it), or `--diff [rev]` (`git diff -U0`; items spanning changed lines).
3. **Report** (`schemas/impact-report.schema.json`): `potential` lists reached items (with owner
   and `via` path), the Stitches crossed (only the Stitch whose symbol a step calls; a crossing
   through other items reaches the System without naming a Stitch) and the Systems reached;
   `contracts` and `proofObligations` from contracts constraining what is touched;
   `recommendedTests` as `cargo test -p` for the crates of touched Systems; `observed` empty
   until coverage runs are ingested. `criticality` stays empty: contracts carry none yet, and
   frequency never stands in for it.
4. **Unknowns are always listed** when they apply: method calls and trait dispatch (not
   resolved at the syntax tier), macro output, other-language files in touched Systems, no
   runtime evidence, and a cut walk.
5. **Blast radius in the desktop:** after each code change, the watcher computes what the
   changed items' callers reach; those Systems get a faint outer ring and those Stitches a faint
   glow (fading with the activity heat), and the status bar says "could affect …".
6. **Lean `Lift.lean`:** `lift` (nearest visible ancestor), `lift_visible`, `lift_in_island`,
   `liftStitch_hidden` (ends lifting to one node ⇒ the Stitch is internal to its island) and
   `liftStitch_drawn`; contract `render.lift-hides-internal`. The Rust mirror also follows
   group parents (ADR 0011); the model covers the owning tree.

## Consequences

- `patchwork impact pw_isolate::plan` reaches 18 items in six Systems through six Stitches (the
  four that name `plan`, and two further along the callers), with the isolation contracts'
  proofs as obligations.
- Reach is an over-approximation along resolved calls and an under-approximation where calls
  are unresolved — which is why those classes are always reported as unknowns.
- Not yet: observed reach from coverage, criticality in contracts, Bend sampling of reach.
- Dogfooding on a real 33-file diff found what the report misses and why — changed items with no
  resolved caller, other-language and data files, calls by name across languages, type-mention
  noise — and plans the fixes: [blast-radius precision](../design/blast-radius-precision.md).

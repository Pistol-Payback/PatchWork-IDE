# ADR 0013: Stitches join Systems; Endpoints are the code

Status: accepted (2026-10-31)

## Context

Until now an `architecture.stitch` was one function call across a boundary: one `symbol`, one
`owner`, one `caller`. PatchWork's own ACF had 97 of them between only 71 pairs of Systems, the
same function used by two callers was two "Stitches", and the knowledge graph drew a bundle of
them on every line. A Stitch is meant to be the abstract connection between two Systems — what a
reader sees — not one of the functions that make it up.

## Decision

1. **Endpoint** (`architecture.endpoint`): a function or API in the code (`symbol`,
   `signature`, `status`, `contracts`). It belongs to the System whose code defines it, through
   the System's `endpoints` link (forward, owned).
2. **Stitch** (`architecture.stitch`): the connection between two Systems (`systems`, exactly
   two, different) through the Endpoints of either one that the other uses (`endpoints`,
   references — the Stitch owns none of them). One Stitch per pair of Systems. It carries a
   `summary`, `contracts` and `status`. Both of its Systems list it (`stitches`, forward,
   not owned): it sits inside both, a block with two parents (NifSkope). The Stitch type is
   `concealInSimple` (Nif Kit's `concealSupporting`, as for material blocks): the Concept Tree's
   Simple mode abstracts Stitches away, Full mode shows them under each System.
3. **Direction is derived per Endpoint.** An Endpoint the Stitch references, owned by System B,
   means A calls B through it. A Stitch using Endpoints of both sides goes both ways. Each side
   whose Endpoints are referenced gives one **crossing** (one direction), which is what isolation
   classifies, what an island's boundary lists and what the graph draws (one edge per direction,
   one line without arrowheads when both).
4. **Generic mechanism.** Crossing types declare a `sides` link and a `via` link
   (`crossing: "sides" | "via"`, cardinality `many`); the old `endpoint: provider | consumer`
   link roles are gone. Generic ACF rules: `block.crossing-two-sides`, `block.crossing-via-owned`,
   `block.crossing-unique`. The registry answers `crossing(type)` and `is_crossing_side(type)`.
5. **Policies are per direction, with Endpoint overrides.** A session policy names the Stitch,
   the calling System (`from`) and optionally one Endpoint; its key is `<stitch>@<caller>` or
   `<stitch>@<caller>#<endpoint>`. Blocking a Stitch means "block A from calling B": in A's
   isolated build every Endpoint of B the Stitch references gets the stand-in, unless an
   Endpoint has its own policy. Fault points use the Endpoint key.
6. **Code rules move to Endpoints:** `endpoint.symbol-resolves` (its symbol is defined in its
   owner's code) and `endpoint.symbol-called` (with a pack, code on the Stitch's other side uses
   it; reported on the Stitch). `stitch.crossing-declared` still needs a Stitch between two
   Systems whose code depends on each other.

## Consequences

- `patchwork.acf` was migrated: 97 call-level Stitches became 57 Endpoints (one per owner and
  symbol) and 71 Stitches; contracts that constrained a call now name its Endpoint.
- Between two Systems the graph draws one Stitch, so clicking a line selects exactly that
  connection. Lines between groups still carry several Stitches; a line is red only when every
  direction it carries is blocked, and gets a red arrowhead when only some are.
- The Lean model (`SystemGraph.lean`) gains Endpoints, the one-per-pair rule and derived
  crossings (`Stitch.crossings`, `crossing_joins`); Isolation and Lift reason about crossings.
- Policy keys and fault-point names changed format; old sessions must be re-saved.

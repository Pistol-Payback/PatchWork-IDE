# ADR 0024: Code structure is derived, intent is authored

- **Status:** accepted direction (owner, 2026-11-04). The Rust pack as a plugin, templates and Rust's primitives
  are built ([block-model](../contracts/block-model.md#templates)). Derived Endpoints aren't: until they land,
  [systems-and-stitches](../contracts/systems-and-stitches.md) describes what runs today.
- **Refines:** ADR 0021 (facts are blocks), ADR 0006 and ADR 0009 (language packs), ADR 0013 (crossings).
- **Design:** [derived-code-structure](../design/derived-code-structure.md).

## Context

The ACF is, in large part, a database derived from the code. It lacks the primitive block types and
wrappers to map Rust's structures, and Endpoints have stood in for that gap: blocks written with
`acf set`, usually by an agent answering `stitch.endpoint-missing`.

`symbols:report` measured what that costs: 221 functions cross a System boundary with no Endpoint, and
`check` passes because it can't see method calls. Writing 221 more blocks would record by hand what the
code already says, and drift again.

## Decision

1. **What can be observed is derived.** Code structure is mapped by the language plugin into blocks, not
   written by anyone. An agent or person never authors a block for a thing the code already states.

2. **Authored blocks hold only intent:** what the code can't say.

3. **Rust's primitives are templates.** A template supplies registry-resolved presentation and
   classification for an existing block type. The ACF retains its base type and template identity.
   Missing presentation falls back gracefully; missing semantics remain explicitly unresolved. A new
   block type is justified only by a difference in structure (fields or link slots) or in
   machine-checked behaviour.

4. **An Endpoint is derived.** It's a function another System calls, not a block anyone writes. The label
   comes from the observed call. "Endpoint" stays the word for it.

5. **The Stitch is the authored rule.** A Stitch says two Systems may connect. Its `systems` stay
   authored, and what it's made of (its Endpoints) is derived. This is what can't be derived: if every
   crossing were derived, a new one would look legitimate. So `check` compares derived crossings with
   Stitches, and a crossing with no Stitch is a violation.

6. **Intent on a function attaches by identity.** A contract, policy, note or tag names the function by
   `symbol`. If the function is renamed or moved, the attachment reports `lost` or `ambiguous`, and never
   rebinds silently.

7. **A derived answer states its tier.** At the syntax tier, method calls aren't seen, so Endpoint use is
   incomplete, never "nothing calls this". Completeness needs the semantic tier.

## Consequences

- The 208 authored Endpoint blocks and `workspace.endpoint-baseline.json` go, and the 221 gaps stop being
  a list of work: they appear once the primitives do. Rule 10 allows the direct change.
- A Stitch's `endpoints` link stops being authored. `stitch.endpoint-missing` is replaced: a crossing is
  allowed by its Stitch, not by a per-function block.
- Island policies naming an Endpoint move to `symbol`.
- `block.predicate-authored` keeps derived blocks in fact segments under `.patchwork/`, in the ACF
  encoding, so `workspace.acf` shrinks to intent. "The ACF" means both, read together.
- `check` depends on the semantic tier for a complete answer, so its cost matters: about a minute of
  analysis per run today.
- The Rust pack must become a real plugin first: templates are a plugin's to register.

## Not decided here

- Whether a Stitch may ever be narrower than "these two Systems may connect", such as an allowed set of
  functions. Today's per-Endpoint Stitch can express that, and this loses it unless a tag or contract
  brings it back.
- Whether `Derive` reads belong in the `navigation` profile.

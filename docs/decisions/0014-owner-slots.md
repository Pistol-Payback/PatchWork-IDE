# ADR 0014 — Owner slots: placement is for people, ownership is for agents

- **Status:** accepted
- **Date:** 2026-11-01
- **Refines:** ADR 0011 (groups), ADR 0013 (Stitches and Endpoints).

## Context

`subsystems` did two jobs: it placed a System in the tree and it owned it. A Group could only
*include* Systems that their owner already listed, so every grouped System showed twice in the
Concept Tree — under PatchWork and under each Group. Yet a System nested in Groups is still in
PatchWork's scope; it should not have to be a direct child to count as a sub-System.

The ACF exists so a person can read a system as a map. Where a block sits in that map is a
visual fact; who owns it (scope, isolation, Runs, delete) is a semantic one, and it is what an
agent reads. Nif Skope keeps them apart the same way: a `Ref` puts a block in the tree, a `Ptr`
points at a block without placing it.

## Decisions

1. **Owner slots.** A link declared `owner: true` is the type's owner slot: a `back` link of
   cardinality `one` naming the block that owns this one (`link.owner-slot`,
   `type.one-owner-slot`). It is plain pack data; nothing in Rust knows the word System.
2. **Forward links place; ownership is read in one place.** `pw_core::acf::ownerships` /
   `owners` give each block's owner: its owner slot, or an `owned` forward link (which places
   and owns at once, e.g. a System's `endpoints`). A placing-only link (`delete: back`) owns
   nothing. The ACF checks, crossing directions, the render window's containment, Runs' System
   tree, isolation's crossing sides and **islands** all read ownership through it. An island
   (`pw_isolate::island`) closes over what its members own, the unowned blocks they link to
   (Stitches, `members`), and what a Group includes (a Group owns nothing, so what it places is
   what it stands for) — matching Lean `Isolation.inIsland`, which closes over `parent`.
3. **Rules.** `block.single-owner` counts owner slots and owned links together;
   `block.owner-acyclic` forbids owning oneself through owners; `block.owner-placed` requires a
   forward-link path from the owner to the block, so a person finds every block somewhere inside
   its owner.
4. **Architecture pack.** `architecture.system` and `architecture.group` get an `owner` slot
   (`incoming: Owns`); `subsystems` becomes placing-only (`delete: back`, `incoming: Placed
   under`). In `architecture/patchwork.acf` each System and Group names its owner, and
   PatchWork's `subsystems` lists only its Groups and the Systems no Group there includes, so the
   tree shows each System once per place a person would look for it.

## Consequences

- The Concept Tree needs no special rule: it shows exactly what the placing links say.
- The render window behaves as before: a Group still stands in for what it includes, and
  Collapse and outside-neighbour lifting follow the owner.
- Placement and ownership are two facts to keep in step; `block.owner-placed` catches drift at
  `patchwork check`.
- Known gaps (roadmap): delete does not cascade through owner slots; the owner rules have no
  Lean model beyond `SystemGraph.parent` being a function.

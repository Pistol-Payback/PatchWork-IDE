# Contract: Systems and Stitches

Normative. Types: `plugins/patchwork-architecture/blocks.json`. Lean model:
`proofs/PatchWorkProofs/SystemGraph.lean`. PatchWork's own System tree:
`architecture/patchwork.acf`, checked by `patchwork check`.

Systems and Stitches are the default `patchwork-architecture` plugin's block types
(`architecture.system`, `architecture.stitch`). Their generic rules come from
[block-model](block-model.md); the rules below are the plugin's extra invariants.

## Definitions

- **System** — an abstract block with a declared boundary. It may correspond to a crate, a
  package, a microservice, a module, or be purely conceptual (`kind: "abstract"`). Users and
  agents declare Systems so that any context window can understand where code belongs.
- **Sub-System** — a System whose `parent` is another System. Containment forms a forest.
- **Stitch** — a function or API call that crosses a System boundary. A Stitch has exactly
  one **owner** (the System that defines/exports the callable) and one **caller** (the
  System that invokes it). The same callable used by two callers is two Stitches with the
  same `name` and `symbol`; this keeps "who depends on whom" explicit per edge.

```
   ┌──────────┐      Stitch       ┌──────────┐
   │ System B │ ────────────────► │ System A │     arrow points caller → owner
   └──────────┘                   └──────────┘     owner = A, caller = B
```

Rendering: the plugin's `knowledge-graph` profile ([renderer](renderer.md)); interaction in
[ui-workspace](ui-workspace.md).

## Rules

Rule ids appear verbatim in `patchwork check` output (`violations[].rule`).

Every invariant is plain pack data enforced by the generic ACF rules
([block-model](block-model.md)); nothing in Rust knows the words System or Stitch.

| Invariant | Pack data | Rule id(s) | Also proved |
|---|---|---|---|
| Ids are unique | — | `block.unique-id` | |
| A sub-System's parent exists; containment is a tree | `subsystems`: forward, owned | `block.link-target-exists`, `block.single-owner`, `block.tree-acyclic` | |
| Both ends of a Stitch are declared Systems | `owner`, `caller`: `required`, `cardinality: one`, target `architecture.system` | `block.required-link`, `block.link-target-exists`, `block.link-target-type` | Lean `SystemGraph.check_iff` |
| A Stitch crosses a boundary (owner ≠ caller) | `distinctLinks: [["owner","caller"]]` | `block.links-distinct` | |
| Contract ids on a Stitch resolve | `contracts` field | `block.contract-exists` (`patchwork check`) | |
| Removing a System is safe only when no Stitch names it | — (operation rule) | — | Lean `removeSystem_wellFormed` |
| Adding a Stitch whose ends exist keeps the graph valid | — (operation rule) | — | Lean `addStitch_wellFormed` |

## Visibility across levels

When viewing System *P*, a Stitch whose owner is inside sub-tree *A* and whose caller is
inside sibling sub-tree *B* is drawn as an edge between the children of *P* that contain
them. Stitches between two Systems inside the same child are hidden at that level and
appear when the child is entered. (Lean lemma: planned, `liftStitch`.)

## Derivation

Stitches can be **declared** (written in an ACF such as `architecture/patchwork.acf`) or **derived** by
the indexer: any resolved call site whose callee's file maps to a different System than the
caller's file. Derived Stitches that are not declared are reported as `stitch.undeclared`
(warning), and declared Stitches with no supporting call site as `stitch.unused` (warning),
once `sys.index` exists.

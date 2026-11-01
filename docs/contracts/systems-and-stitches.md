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
- **Group** (ADR 0011) — an abstract container for readers ("Plugins", "Rendering"). A System
  owns it through `subsystems`; it `includes` Systems or groups without owning them, so a System
  can be in several groups while keeping one owner. A group owns no code and no Stitch names it.
  Its code, crossings, island and evidence are derived from the distinct Systems it contains,
  and at its owner's level it stands in for them in the render window.
- **Stitch** — a function or API call that crosses a System boundary. A Stitch has exactly
  one **owner** (the System that defines/exports the callable) and one **caller** (the
  System that invokes it). The same callable used by two callers is two Stitches with the
  same `name` and `symbol`; this keeps "who depends on whom" explicit per edge.
- **Two-way boundaries** (A calls B and B calls A: callbacks, mutual recursion, events) are two
  Stitches, one owned by each System. Direction matters for isolation: isolating A makes the
  first an outbound dependency and the second an inbound entry point, each with its own policy.
  The desktop's Calls tab shows both directions together.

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

## Code membership

Systems encapsulate real code; isolation is only as honest as that mapping. `patchwork check`
(when the ACF declares any `paths`) and every island plan (`patchwork session plan`, the desktop
Isolation panel) map the ACF onto the Work Space's **primary** roots (ADR 0007). Implementation:
`pw_isolate::code` — generic over types: a block owns code through its `paths` field, a crossing
block names its implementation in `symbol` and may be `status: "planned"`.

| Rule id | Statement |
|---|---|
| `system.code-owned` | Every source file (`rs lean bend hvm js ts html css py ps1 sh`) in a primary root is owned by a System. |
| `system.paths-partition` | A file belongs to exactly one System: the **most specific** matching glob wins (most literal characters); a tie between Systems is a violation. A file owned by a sub-System is part of its parent's code. |
| `stitch.symbol-resolves` | A Stitch's `symbol` is defined in its owner's code, unless `status: "planned"`. Defined elsewhere or nowhere is a violation; an owner with no readable code is `unknown`, not a violation. |
| `stitch.symbol-called` | With a language pack, a Stitch's resolved `symbol` is used — called, or named in a type or path, not merely imported — by a function its caller (or a sub-System) owns. A method is matched by name only (`by-name`: receivers are not resolved at the syntax tier); otherwise unused is a violation. `check` reports `stitchUse` (`called`, `byName`, `uncalled`). |
| `system.selector-bound` | Every item selector in `paths` (`file-glob#Item`, `rust:qualified::path`) binds to at least one item; a lost one is reported with its last binding and candidates of equal fingerprint (*probable rename or move*, *ambiguous*, *no candidate*), never rebound silently. |
| `stitch.crossing-declared` | A runtime dependency from code owned by System B on code owned by System A (B and A not nested) needs a Stitch owned by A (or a sub-System) and called by B (or a sub-System). |
| `external.mapped` | A runtime dependency on a package outside the Work Space is claimed by a System's `packages` (an **external System**, `kind: "external"`). One violation per unclaimed package, naming its users. |
| `external.crossing-declared` | A System using a package an external System claims needs a Stitch owned by that external System (or a part of it) and called by the System (or a part of it). One violation per System and external System, naming the packages. |

- **External Stitches:** a Stitch owned by an external System names a claimed package's crate
  path as its `symbol` (`tauri` for `cargo:tauri`; another crate is a `stitch.symbol-resolves`
  violation). With a language pack it is *used* when code its caller owns refers into any
  package its owner claims — calls, types, paths and imports alike, since a derive needs only its
  `use`. External Systems are roots (one, or several under an `External` group — the ACF's
  choice); E1 builds keep them real (E0).

- **Item selectors** (with a language pack, ADR 0009): `crates/x/src/lib.rs#helper` (items named
  `helper`, or a `Type::method` suffix, in matching files) or `rust:pw_isolate::code::glob_match`
  (a qualified item). They beat file patterns; methods follow their type and module contents
  their module. A file keeps one owner; a selector *carves* an item out of it.
- **Exact symbols and call crossings** (with a pack): a Stitch `symbol` resolves to the exact item,
  re-exports followed. Every resolved reference from one System's function to another System's
  item is a call crossing; `stitch.crossing-declared` applies to it as to crate dependencies, and
  the crossing records the Stitch whose symbol it is, when one is.
- Globs: `*` and `?` within a segment, `**` across segments; relative to the primary root.
  Globs matching nothing are reported as `emptyGlobs`, not violations. A System marked
  `status: "planned"` (code not written yet) is listed in `plannedSystems` and its globs are not
  checked.
- **Analysis tier `syntax`:** dependencies come from Cargo manifests (`[dependencies]` and
  `[target.*.dependencies]`; dev and build dependencies are not runtime crossings) and symbols
  from Rust item definitions at the start of a line. The Rust language pack (ADR 0006) replaces
  both with `semantic` facts; call-site Stitches then follow *Derivation* below.
- An island plan reports, per island, its file count, crates, **undeclared crossings on its
  boundary** (coupling an isolated run cannot cut — unknowns, never hidden), members with
  no code mapped, and its **external crossings** (package, consumer, claiming System, evidence
  tier). External crossings are always outbound from the code that depends on them.
- External crossings are found at evidence tiers `manifest` → `ffi` → `dynamic` → `memory` →
  `unknown`; only `manifest` (Cargo) is built. Design:
  [code identity and externals](../design/code-identity-and-externals.md).

## Visibility across levels

When viewing System *P*, a Stitch whose owner is inside sub-tree *A* and whose caller is
inside sibling sub-tree *B* is drawn as an edge between the children of *P* that contain
them. Stitches between two Systems inside the same child are hidden at that level and
appear when the child is entered. (Lean lemma: planned, `liftStitch`.)

## Derivation

Stitches can be **declared** (written in an ACF such as `architecture/patchwork.acf`) or **derived** by
the indexer: any resolved call site whose callee's file maps to a different System than the
caller's file. Derived Stitches that are not declared are reported as `stitch.undeclared`
(the call-site refinement of `stitch.crossing-declared`)
(warning), and declared Stitches with no supporting call site as `stitch.unused` (warning),
once `sys.index` exists.

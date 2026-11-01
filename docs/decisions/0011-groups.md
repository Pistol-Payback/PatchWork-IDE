# ADR 0011 — Groups: abstract containers that own nothing

- **Status:** accepted
- **Date:** 2026-10-31
- **Refines:** ADR 0003 (ACF and render profiles), ADR 0005 (isolation), ADR 0008 (runs).
- **Refined by:** ADR 0014 — ownership moved from `subsystems` to an owner slot; `subsystems`
  now only places.

## Context

PatchWork's purpose is to let people read a system through its ACF instead of through the
code: the code stays as flat and fast as it needs to be, and the abstraction lives in the map.
Readers want containers that carry meaning — "Plugins", "Rendering", "Verification" — and the
same System often belongs in more than one of them. System containment cannot express that:
`subsystems` is an owned link, each block has one owner (`block.single-owner`), and code
membership, islands and the Stitch checks rely on that tree.

## Decisions

1. **Two structures.** Ownership stays a tree: every file, item and System has exactly one
   owning System. Meaning is a second, many-parent structure made of **groups**.
2. **`architecture.group`** (default `patchwork-architecture` plugin): a System lists a group
   under `subsystems` (the group is owned like any child); the group `includes` Systems or other
   groups through a **non-owning** forward link, so one System can be in several groups. A group
   has no `paths` and no Stitch names it as owner or caller.
3. **Everything about a group is derived** from what it includes. The engine recognises a group
   by shape, not by type name (`pw_isolate::is_group`: not a crossing end, but contains crossing
   ends through forward links):
   - **Code:** the union of its Systems' code (no file is counted twice; ownership is unchanged).
   - **Isolation:** selecting a group plans the island of the Systems it includes; sessions and
     runs accept groups (`can_root`).
   - **Evidence:** a group's totals sum the own counters of the **distinct** Systems it contains
     (`runs.group-distinct`), in Rust; the Bend kernel keeps folding the ownership tree.
   - **Render window:** at a level, a node drawn inside another node of the same level is
     hidden, so a group stands in for what it includes; Stitch ends lift to every visible
     ancestor (owning parents first), so a group's arrows are the Stitches crossing its edge.
     Entering a group shows its Systems, and every Stitch crossing its edge with the System at
     the other end as a faded outside neighbour. A System's breadcrumb, Up and "navigate to"
     follow the parent at whose level it is drawn.
4. `architecture/patchwork.acf` groups PatchWork into *Model & Plugins*, *Code Understanding*,
   *Verification & Evidence* and *Desktop & Agents*, plus a cross-cutting *Plugins* group that
   overlaps them (Plugin Host, Render Core, Rust Language Pack).

## Consequences

- Readers and agents can name a group ("the Plugins container") and resolve it through the ACF
  to exact Systems, files, functions and call sites.
- An end in several visible groups draws one arrow per group: overlap is shown, not hidden.
- Group totals are not checked by Bend, and the Lean models do not cover groups yet (roadmap
  known gaps). `patchwork check` is unchanged: groups never decide ownership.

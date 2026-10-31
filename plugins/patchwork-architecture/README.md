# patchwork-architecture

Use when a repository has boundaries worth naming: crates, services, layers, bounded contexts,
or any grouping a reader in another context window needs to understand.

- `architecture.system` — one boundary. Nest with `subsystems`. Point `members` at the code
  blocks (modules, files, functions, or any block) that live inside it.
- `architecture.group` — a grouping for readers (Plugins, Rendering, a layer). A System lists
  it under `subsystems`; it `includes` Systems owned elsewhere, without owning them, so one
  System can be in several groups. It owns no code; its code, Stitches, isolation and evidence
  are derived from what it includes. At its owner's level it stands in for its members.
- `architecture.stitch` — one cross-boundary call. Owned by the System that defines it
  (`ownedStitches` on the owner, plus `owner`), called by another (`caller`). The same
  callable used by two callers is two Stitches. `implementation` points at the function or
  endpoint block.

Rules beyond the block model (owner ≠ caller, safe removal) are in
`docs/contracts/systems-and-stitches.md` and proved in `proofs/`.

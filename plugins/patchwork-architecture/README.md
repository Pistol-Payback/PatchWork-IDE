# patchwork-architecture

Use when a repository has boundaries worth naming: crates, services, layers, bounded contexts,
or any grouping a reader in another context window needs to understand.

- `architecture.system` — one boundary. Nest with `subsystems`. Point `members` at the code
  blocks (modules, files, functions, or any block) that live inside it.
- `architecture.group` — a grouping for readers (Plugins, Rendering, a layer). A System lists
  it under `subsystems`; it `includes` Systems owned elsewhere, without owning them, so one
  System can be in several groups. It owns no code; its code, Stitches, isolation and evidence
  are derived from what it includes. At its owner's level it stands in for its members.
- `architecture.endpoint` — a function or API in a System's code (`symbol`) that another
  System reaches. Owned by that System (`endpoints`). `implementation` points at the function or
  endpoint block.
- `architecture.stitch` — the connection between two Systems (`systems`, exactly two): the
  Endpoints of either one the other uses (`endpoints`). One Stitch per pair; direction comes
  from which System owns each Endpoint. Listed under both of its Systems
  (`stitches`, not owned, `inline`: they expand in place in a System's Connections); hidden in
  the Concept Tree's Simple mode. ADR 0013.

Rules beyond the block model (two different Systems, one Stitch per pair, safe removal) are in
`docs/contracts/systems-and-stitches.md` and proved in `proofs/`.

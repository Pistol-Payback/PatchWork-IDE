---
name: patchwork-architecture
description: Use before any change that adds a crate/package/module, moves code between Systems, adds a cross-System call, or edits architecture/patchwork.acf. Finds the owning System, its Stitches and contracts, and keeps the System tree valid.
---

# PatchWork architecture (Systems and Stitches)

Contract: `docs/contracts/systems-and-stitches.md`, `docs/contracts/block-model.md`.

## 1. Locate

```bash
cargo run -q -p patchwork-cli -- children                     # roots
cargo run -q -p patchwork-cli -- children sys.patchwork       # sub-Systems
cargo run -q -p patchwork-cli -- links sys.workspace          # owned Stitches out; owner/caller in
cargo run -q -p patchwork-cli -- scene architecture/patchwork.acf --focus sys.patchwork
```

Match the file you are changing against each System's `paths` field. If nothing matches,
the code is unowned: declare or extend a System before writing it.

## 2. Classify the change

| Change | Required update |
|---|---|
| New crate / package / service | New `architecture.system` block (`kind`, `paths`, `summary`) listed in its parent's `subsystems` |
| New public function called from another System | New `architecture.endpoint` block (field `symbol`) in the owner's `endpoints`, referenced from the `endpoints` of the Stitch between the two Systems (ADR 0013) |
| Two Systems start talking for the first time | New `architecture.stitch`: `systems` [caller, owner], `endpoints` [the Endpoints used], kept in the lowest System containing both (`stitches`); one Stitch per pair |
| Same Endpoint gains another caller System | Reference it from the Stitch between that System and the owner — never a second Endpoint |
| Signature/behaviour change to an Endpoint | Treat as API change: update every System across its Stitches; check its `contracts` |
| Remove a System | Allowed only when no Stitch joins it (Lean `removeSystem_wellFormed`) |
| New block type or link field | A plugin block pack (skill `block-mapping`), never Rust |
| New crate depends on another System's crate | A Stitch for that crossing, or `check` reports `stitch.crossing-declared` |
| One function in a shared file belongs to another System | An item selector in that System's `paths`: `crates/x/src/util.rs#helper` or `rust:x::util::helper` |
| Stitch for something not built yet | Field `status: "planned"` (its `symbol` is then not resolved) |
| New dependency on a package outside the Work Space | Add it to `sys.external`'s `packages` (PatchWork keeps all its trusted externals in one System; split one out only when people need to reason about it), else `check` reports `external.mapped`; a System using External for the first time needs `stitch.ext.<caller>` (owner `sys.external`, `symbol` = a claimed crate path), else `external.crossing-declared` |

Stitch ids: `stitch.<owner-short>.<verb-noun>.<caller-short>`. System ids: `sys.<name>` /
`sys.<parent>.<child>`.

## 3. Validate

```bash
cargo run -q -p patchwork-cli -- check
```

`check` runs the Rust language pack (functions, exact symbols, call crossings; `patchwork packs`
shows what it resolves) and also maps every System's `paths` onto the repo (code membership): unowned source files,
overlapping globs, Stitch symbols that do not resolve in their owner, and crate dependencies
between Systems with no Stitch are violations. `session plan --select <ids>` shows an island's
files, crates and any undeclared crossings on its boundary.

Before claiming a System is isolated, build it: `patchwork island --select sys.x` compiles its
crate against facades exposing only its declared outbound Stitches (E1). A refused build names
the call that bypasses the boundary: declare a Stitch for it or route through an existing one.
`--policy stitch.id=stub` proves a substitution is live (tests reaching it fail at the marker).

Exit 0 = valid. Exit 1 = `data.violations[]` with `rule` ids from the contract — fix the
document, never relax the rule. If a rule itself must change, follow `lean-proofs` and update
contract + Rust + Lean together.

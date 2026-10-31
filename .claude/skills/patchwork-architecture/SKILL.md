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
| New public function called from another System | New `architecture.stitch` block: links `owner`, `caller`; field `symbol`; add it to the owner's `ownedStitches` |
| Same callable gains another caller System | Another Stitch (same `name`/`symbol`, new `id`, new `caller`) |
| Signature/behaviour change to an owned Stitch | Treat as API change: update every caller; check its `contracts` |
| Remove a System | Allowed only when no Stitch touches it (Lean `removeSystem_wellFormed`) |
| New block type or link field | A plugin block pack (skill `block-mapping`), never Rust |
| New crate depends on another System's crate | A Stitch for that crossing, or `check` reports `stitch.crossing-declared` |
| Stitch for something not built yet | Field `status: "planned"` (its `symbol` is then not resolved) |
| New dependency on a package outside the Work Space | Add it to an external System's `packages` under `sys.external` (or a new `kind: "external"` System), or `check` reports `external.mapped` |

Stitch ids: `stitch.<owner-short>.<verb-noun>.<caller-short>`. System ids: `sys.<name>` /
`sys.<parent>.<child>`.

## 3. Validate

```bash
cargo run -q -p patchwork-cli -- check
```

`check` also maps every System's `paths` onto the repo (code membership): unowned source files,
overlapping globs, Stitch symbols that do not resolve in their owner, and crate dependencies
between Systems with no Stitch are violations. `session plan --select <ids>` shows an island's
files, crates and any undeclared crossings on its boundary.

Exit 0 = valid. Exit 1 = `data.violations[]` with `rule` ids from the contract — fix the
document, never relax the rule. If a rule itself must change, follow `lean-proofs` and update
contract + Rust + Lean together.

---
name: patchwork-architecture
description: Use before any change that adds a crate/package/module, moves code between Systems, adds a cross-System call, or edits architecture/systems.json or pw_core block kinds/links. Finds the owning System, its Stitches and contracts, and keeps the System tree valid.
---

# PatchWork architecture (Systems and Stitches)

Contract: `docs/contracts/systems-and-stitches.md`, `docs/contracts/block-model.md`.

## 1. Locate

```bash
cargo run -q -p patchwork-cli -- systems                      # roots
cargo run -q -p patchwork-cli -- systems --parent sys.patchwork
cargo run -q -p patchwork-cli -- stitches sys.workspace              # owned + called
```

Match the file you are changing against each System's `paths` globs. If nothing matches,
the code is unowned: declare or extend a System before writing it.

## 2. Classify the change

| Change | Required update |
|---|---|
| New crate / package / service | New System (`kind`, `parent`, `paths`, `summary`) |
| New public function called from another System | New Stitch: `owner` = defining System, `caller` = calling System, `symbol` |
| Same callable gains another caller System | Another Stitch (same `name`/`symbol`, new `id`, new `caller`) |
| Signature/behaviour change to an owned Stitch | Treat as API change: update every caller; check its `contracts` |
| Remove a System | Allowed only when no Stitch touches it (Lean `removeSystem_wellFormed`) |
| New block kind or link field | `blocks.rs` + `block-model.md` together; owned links must be forward |

Stitch ids: `stitch.<owner-short>.<verb-noun>.<caller-short>`. System ids: `sys.<name>` /
`sys.<parent>.<child>`.

## 3. Validate

```bash
cargo run -q -p patchwork-cli -- check
```

Exit 0 = valid. Exit 1 = `data.violations[]` with `rule` ids from the contract — fix the
document, never relax the rule. If a rule itself must change, follow `lean-proofs` and update
contract + Rust + Lean together.

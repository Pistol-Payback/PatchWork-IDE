---
name: block-mapping
description: Use when mapping any concept (code structure, architecture, control flow, statistics, cloud/distributed infrastructure, a business domain) into a PatchWork block tree, choosing between abstract and typed blocks, or authoring/extending a plugin block type pack.
---

# Mapping concepts into blocks

Contracts: `docs/contracts/block-model.md`, `docs/contracts/plugins.md`. Decision: ADR 0002.

## 1. See what already exists

```bash
cargo run -q -p patchwork-cli -- blocks                       # every registered type
cargo run -q -p patchwork-cli -- blocks distributed.function  # fields + links incl. inherited
cargo run -q -p patchwork-cli -- plugins                      # who declares what; read each `context` file
```

Add `--plugins <dir>` (repeatable) to include more plugin folders, e.g. `--plugins plugins --plugins examples/plugins`.

## 2. Choose the lightest mapping that works

| Situation | Do |
|---|---|
| A default type fits | Use it (`architecture.system`, `code.function`, `distributed.channel`, ...). |
| A container that carries meaning for readers ("Plugins", "Rendering") and may overlap others | `architecture.group` under the owning System's `subsystems`, `includes` the Systems (ADR 0011). It owns no code; never give it `paths` or move ownership into it. |
| One-off or still-forming concept | `core.abstract` block: any `fields`, `children` / `references` links. |
| A concept that recurs, needs validation or UI | New type in a plugin pack, `extends` the closest existing type. |
| Provider/language specialisation | Extend the general type (`aws.lambda extends distributed.function`), add fields only. |
| The same structure, classified or labelled differently | A **template** in the pack's `templates` (ADR 0024): an existing type plus tags and a label. A new field or link slot is a real type. |

Never create a parallel type for something a default type already models — walks, scripts and
impact analysis only understand your type if it *is a* the general one.

## 3. Author a pack

`plugins/<id>/plugin.json` (`id` = folder name) with a `blocks` component pointing at
`blocks.json`; namespace `[a-z][a-z0-9-]*`, not `core`. Link-field checklist:

- `role: forward` only for containment/tree edges; everything else `back`.
- `delete: owned` only if the target cannot exist without the source (requires `forward`).
- `cardinality: one` for single references (owner, caller, `of`).
- `kind` names the edge class walks will filter on (`call`, `dataFlow`, `stitch`, ...).
- Write a short `README.md` and list it in `context` — it is how other agents learn the pack.

## 4. Validate

```bash
cargo run -q -p patchwork-cli -- plugins --plugins plugins          # pack rules, per plugin
cargo run -q -p patchwork-cli -- validate my.acf            # document rules
```

Fix by the `rule` id in `violations`. Example of the whole flow: `examples/plugins/aws-shop` +
`examples/aws-shop.acf`.

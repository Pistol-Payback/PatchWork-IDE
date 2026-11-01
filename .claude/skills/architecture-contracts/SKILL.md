---
name: architecture-contracts
description: Use when writing or updating a machine-readable architecture contract (architecture/contracts/*.json), attaching contracts to Systems/Stitches, or recording verification evidence and its status.
---

# Architecture contracts

Schema: `schemas/architecture-contract.schema.json`. Rules: `docs/contracts/evidence.md`.

## Write one

```json
{
  "id": "<system-short>.<claim-slug>",
  "category": "safety | liveness | security | performance | optimization | structure",
  "constrains": ["sys.x", "ep.x.function"],
  "statement": "One falsifiable sentence. Say exactly when it applies.",
  "scenarios": ["optional adversarial or edge cases"],
  "verification": [
    { "kind": "proof | check | statistical | test | fuzz | scan | review", "ref": "path#anchor", "status": "planned" }
  ]
}
```

File name = `<id>.json` in `architecture/contracts/`. Reference it from every Stitch it
constrains (the `contracts` field of its block in `architecture/patchwork.acf`); `patchwork check`
fails with `block.contract-exists` if the file is missing.

## Rules of thumb

- A statement an adversary could not falsify is not a contract. Ambiguous timing ("revocation
  takes effect…") must say *when*.
- Order verification entries strongest first. Plan a `proof` for safety/security claims about
  the model, and a `test`/`fuzz` that the code matches the model.
- Only flip `status` to `passing` when you ran it in this change; otherwise leave or mark `stale`.
- Statistical evidence never satisfies a `proof` entry.

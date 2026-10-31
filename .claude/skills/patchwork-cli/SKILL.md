---
name: patchwork-cli
description: Use when adding or changing a `patchwork` CLI command, its JSON output, exit codes, or an MCP bridge to it.
---

# PatchWork CLI

Contract: `docs/contracts/cli.md`. Envelope schema: `schemas/cli-envelope.schema.json`.
Code: `apps/cli/src/main.rs`.

## Adding a command

1. Put the logic in the owning crate (`pw-core`, `pw-store`, …) as a plain Rust function —
   the CLI only parses args, calls it and wraps the result. An MCP tool must call the same function.
2. Add a `Command` variant with clap doc comment (becomes `--help`).
3. Return `Ok((ok, data))`: `ok=false` means "ran, found violations" (exit 1); return
   `Err(msg)` for usage/I/O errors (exit 2). Never print to stdout yourself.
4. Graph-derived data includes `revision` and `analysis`; limited data includes `truncated`.
5. If the command crosses into another System, add the Stitch to `architecture/patchwork.acf`.
6. Update the command table in `docs/contracts/cli.md` (status ✅).

## Rules

- One JSON object on stdout per run; logs to stderr.
- No prompts; no hidden state between invocations.
- Mutations take `--base-revision` and reject stale writes.

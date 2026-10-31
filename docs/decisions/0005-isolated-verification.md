# ADR 0005 — Isolated verification: Systems as the unit of isolation

- **Status:** accepted
- **Date:** 2026-10-31
- **Design:** [`docs/design/isolated-verification.md`](../design/isolated-verification.md)

## Context

PatchWork's purpose is evidence-driven development: statistical and control-flow analysis,
security testing, fuzzing and proof-based testing. The owner wants to select one or more
Systems, decide what happens at the Stitches crossing that selection, and run tests, fuzzers,
scanners, scripts and proofs against that isolated island — with Nif Kit's selection model and
Nif Script's scopes as the interaction and composition model, and plugins adapting third-party
tools (ZAP, Lean, cargo-fuzz, …).

## Decisions

1. **Adopt the design** in `docs/design/isolated-verification.md`: islands, boundary
   (inbound / outbound / internal / external), Stitch policies (pass, block, stub, fault,
   record, observe) with reported enforcement tiers E0–E4, sessions and runs as ACF blocks,
   tool adapters as plugin components, PatchScript scopes as the script layers, and phases V1–V9.
2. **Multi-selection defaults to one island** (`together`); `separately` (one island per
   selected System) is one click away.
3. **Sessions live in the Work Space** as `sessions/*.acf`; run outputs go to `.patchwork/runs/`
   and are not committed.
4. **In-process Stitch interposition (E2) targets Rust first**; other languages use network
   (E3) and OS (E4) isolation until their indexers exist.
5. **Destructive tools** (active scanners, fuzzers against services) require explicit plugin
   enablement **and** a one-time confirmation per session.
6. **Windows sandboxing** starts with Job Objects and a per-session proxy; containers (Docker,
   WSL) are optional where present.
7. **Boundary semantics are plugin data.** A link declaration may carry
   `endpoint: "provider" | "consumer"`; isolation classifies any block whose type has one
   provider and one consumer endpoint link. Nothing in Rust knows "System" or "Stitch".

## Consequences

- New crate `pw-isolate` (`sys.isolate`) with a Lean model (`proofs/PatchWorkProofs/Isolation.lean`)
  and a decidable Rust mirror; later `pw-run`, `pw-stitch`, `pw-script` per the design.
- The desktop gains multi-selection (Nif Kit Ctrl-click) and an Isolation panel; the knowledge
  graph shows the island and its boundary.
- The CLI gains `patchwork session …`, starting with `session plan`.

# PatchWork

An AI-driven visual IDE built on Nif Kit's architecture. Anything — code, control flow,
statistics, architecture, distributed systems — maps into a **block tree** whose block types
come from plugins. The default architecture plugin gives repositories a tree of **Systems**
joined by **Stitches** (the function/API calls that cross System boundaries); stored in a revisioned
content-addressed workspace, indexed into a code graph, and checked with **Lean proofs** and
**statistical control-flow analysis** so agents know what a change can break.

Built on Nif Kit (Work Spaces, block tree, Nif Script, plugins, shared text editor), with VS
Code as the editor reference.
Start with [`docs/vision.md`](docs/vision.md) and [`docs/architecture.md`](docs/architecture.md).

## Layout

| Path | What |
|---|---|
| `crates/pw-core` | Block engine: type registry, ACF files, System/Stitch checker |
| `crates/pw-plugins` | Plugin loading: manifests, block packs, diagnostics |
| `plugins/` | Default concept plugins: architecture, code, flow, evidence, distributed |
| `examples/` | Example user plugin (AWS) and ACF (Abstract Concept File) |
| `apps/cli` | `patchwork` CLI — JSON envelope on stdout |
| `architecture/` | PatchWork's own System tree and architecture contracts (dogfooded) |
| `proofs/` | Lean 4 model and theorems (`lake build`) |
| `analysis/bend/` | Bend kernels for statistical analysis |
| `schemas/` | JSON Schemas for the architecture doc, contracts, CLI envelope, impact reports |
| `docs/` | Vision, architecture, contracts (normative), ADRs, roadmap |
| `.claude/skills/` | Agent skills |

## Toolchains

| Tool | Version | Install |
|---|---|---|
| Rust | 1.94.0 (pinned) | rustup |
| Lean 4 / Lake | v4.35.0 (pinned in `proofs/lean-toolchain`) | [elan](https://github.com/leanprover/elan) |
| Bend / HVM | 0.2.38 / 2.0.22 | `cargo install hvm bend-lang` |

## Quick start

```bash
cargo run -p patchwork-cli -- check
```

```bash
cargo run -p patchwork-cli -- stitches sys.workspace
```

Full gate (fmt, clippy, tests, architecture check, Lean, Bend):

```bash
pwsh scripts/check.ps1
```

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
| `crates/pw-plugins` | Plugin loading: manifests, block type packs, render profiles, diagnostics |
| `crates/pw-host` | The master registry (ADR 0017): plugins register functions and render plugins; `patchwork functions` / `call`; native loading with the user's consent |
| `crates/pw-plugin-abi`, `crates/pw-plugin-sdk` | The C ABI to native plugin libraries, and the SDK to write one in safe Rust (`export_plugin!`) |
| `crates/pw-render` | Render core: scene projection, layout, view/hit-testing, wgpu drawing (`gpu` feature) |
| `crates/pw-ui` | Panels as Rust-generated HTML: Concept Tree, Block Details, explorer, panes |
| `apps/desktop` | The PatchWork desktop app (Tauri 2 + native wgpu render window) |
| `../Plugins/*` | PatchWork's plugins, each its own repository (ADR 0027, ADR 0029), together the Work Space's **Plugins** group: ACF graph, default scripts and Rust |
| `examples/` | Example user plugin (AWS) and ACF (Abstract Concept File) |
| `apps/cli` | `patchwork` CLI — JSON envelope on stdout |
| `../architecture/` | The Work Space's System tree and architecture contracts (dogfooded), at the Work Space root (ADR 0028) |
| `proofs/` | Lean 4 model and theorems (`lake build`) |
| `analysis/bend/` | Bend kernels for statistical analysis |
| `schemas/` | JSON Schemas for the architecture doc, contracts, CLI envelope, impact reports |
| `docs/` | Vision, architecture, contracts (normative), ADRs, roadmap |
| `.codex/skills/` | Skills, shared by every agent |

## Portable folder

A Rebuild installs a complete, portable PatchWork: the IDE, the CLI, plugins, `docs/`, `skills/` and `START-HERE.md`. New
projects start from [`docs/agents/setup.md`](docs/agents/setup.md).

## Toolchains

| Tool | Version | Install |
|---|---|---|
| Rust | 1.94.0 (pinned) | rustup |
| Lean 4 / Lake | v4.35.0 (pinned in `proofs/lean-toolchain`) | [elan](https://github.com/leanprover/elan) |
| Bend / HVM | 0.2.38 / 2.0.22 | `cargo install hvm bend-lang` |

## Run the app

```bash
cargo run -p patchwork-desktop
```

Opens the current folder as the Work Space. The Explorer shows the whole repository; the Concepts
rail button lists its `.acf` files. Open one (try
`architecture/workspace.acf`, PatchWork's own architecture). In the render window: click to
select, double-click a ringed System to enter it, Backspace to go up, wheel to zoom, drag to pan,
Home to fit. Clicking a Stitch (an edge, or a row in a System's Stitches tab) selects it in the
Concept Tree and shows it in Block Details. Pass folders or an `.acf` to choose the Work Space:
`cargo run -p patchwork-desktop -- path/to/folder`.

## Quick start (CLI)

```bash
cargo run -p patchwork-cli -- check
```

```bash
cargo run -p patchwork-cli -- links sys.workspace
```

Full gate (fmt, clippy, tests, architecture check, Lean, Bend):

```bash
pwsh scripts/check.ps1
```

# AGENTS.md

PatchWork is an AI-driven visual IDE: Systems + Stitches over a revisioned code graph, verified
with Lean and statistical control-flow analysis. Read [`docs/vision.md`](docs/vision.md) once.

## Routing

| Work | Owning contract / spec | Skill |
|---|---|---|
| Any change that crosses a System boundary, adds a crate, moves a module | [systems-and-stitches](docs/contracts/systems-and-stitches.md), `architecture/workspace.acf` | `patchwork-architecture` |
| Weighing a review or a proposal; a fix that adds a new concept | | `simplest-fix` |
| Mapping a concept into blocks; new block types or plugins; templates and block type tags (ADR 0031); plugin info and environment validation (ADR 0032) | [block-model](docs/contracts/block-model.md), [plugins](docs/contracts/plugins.md) | `block-mapping` |
| New invariant, Lean model, theorem | [verification](docs/verification.md) | `lean-proofs` |
| Architecture contracts, evidence | [evidence](docs/contracts/evidence.md) | `architecture-contracts` |
| Blast radius, statistical analysis, Bend | [evidence](docs/contracts/evidence.md), [verification](docs/verification.md), [blast-radius-precision](docs/design/blast-radius-precision.md) | `blast-radius` |
| Work Space roots (primary / reference), cross-root search, workspace store | [workspace-store](docs/contracts/workspace-store.md), ADR 0007 | `reference-library` |
| Clone / merge Systems, version control, multi-root builds, launch, Modfolio as remote | [clone-merge-build](docs/design/clone-merge-build.md), ADR 0018 | `reference-library`, `blast-radius` |
| Island branches: a System and its closure, a whitelist, landing (design stage) | ADR 0026, [island-branches](docs/design/island-branches.md) | `reference-library`, `blast-radius` |
| CLI commands, JSON output | [cli](docs/contracts/cli.md) | `patchwork-cli` |
| Work Space root, places and locations, `.patchwork`, Work Space revisions, root moves, the resident service, registered sessions (accepted direction, not built) | ADR 0028 | `reference-library` |
| PatchScript, plugins, the master registry; one repository per plugin | [patchscript](docs/contracts/patchscript.md), [plugins](docs/contracts/plugins.md), ADR 0017, ADR 0027, [master-registry](docs/design/master-registry.md), [patchscript-acf-runtime](docs/design/patchscript-acf-runtime.md) (proposed) | — |
| Desktop UI | [ui-workspace](docs/contracts/ui-workspace.md) | — |
| Human UI edits as influences: Save records, Apply writes; check pending proposals before writing | ADR 0022, [workspace-store](docs/contracts/workspace-store.md#influence-proposals-adr-0022-built-pw_storeinfluence) | `acf` |
| Console, process logs and their access from the CLI (planned) | [console](docs/contracts/console.md) | `patchwork-cli` |
| Render window, render profiles / plugins for ACF files | [renderer](docs/contracts/renderer.md) | `block-mapping` |
| Runs: tests (repeated), structured fuzzing, ZAP, fault injection; findings on Systems | [evidence](docs/contracts/evidence.md#runs-adr-0008), ADR 0008 | `blast-radius` |
| Testing across repositories and plugins: PatchScript as the harness, suites as registered functions (design stage) | ADR 0025, [cross-repo-testing](docs/design/cross-repo-testing.md) | `blast-radius` |
| Isolated testing, fuzzing, scanning, proofs on selected Systems (design stage) | [isolated-verification](docs/design/isolated-verification.md) | `lean-proofs`, `blast-radius` |
| Language support: symbols, control flow, isolated builds; `patchwork packs`, `patchwork island` | [language-packs](docs/design/language-packs.md), ADR 0009, ADR 0020 (pack Laws, proposed), `patchwork-rust/QUALIFICATION.md` | `reference-library`, `patchwork-architecture` |
| Mapping a web stack: servers, TypeScript, Svelte, SQL, Postgres; `stack.config.json`; domains inside a database, an item's one owner; jobs, subroutines, floating tables | ADR 0036 to 0039, `patchwork-web/README.md` | `patchwork-architecture` |
| Looking up how a researched project does something | `references/manifest.json` at the Work Space root (ADR 0028), `patchwork search --role reference` | `reference-library` |
| Binary ACF encoding, permanent type numbers, allocation ledgers; blocks in memory as structs, offsets | ADR 0019, ADR 0030, [acf-encoding](docs/contracts/acf-encoding.md), [design](docs/design/acf-binary-encoding.md) | `block-mapping` |
| Derived code structure: templates, Rust primitives, derived Endpoints, authored intent | ADR 0024, [derived-code-structure](docs/design/derived-code-structure.md) | `block-mapping` |
| How agents query and traverse a Work Space: questions, answers, System scope | [ai-traversal-and-query](docs/design/ai-traversal-and-query.md) (proposed), [cli](docs/contracts/cli.md) | `acf` |
| What's left on a System: specs, to-dos, tags | `architecture:status`, [roadmap](docs/roadmap.md#whats-left-by-system) | `acf` |
| Connecting a project or agent: MCP, hooks, skills, the portable folder | [setup](docs/agents/setup.md), [agent-workflow](docs/contracts/agent-workflow.md#agent-setup) | `patchwork-setup` |
| Calling the CLI or MCP tools from outside | [cli](docs/contracts/cli.md) | `using-patchwork` |
| Creating a project's first ACF | [systems-and-stitches](docs/contracts/systems-and-stitches.md) | `acf-authoring` |
| How to work here | [agent-workflow](docs/contracts/agent-workflow.md) | `acf` |

## Hard rules

1. **Native Rust first (ADR 0004).** Anything that can run without a DOM is Rust — including
   rendering (wgpu), layout and HTML fragment generation. TypeScript is only the Tauri/DOM glue
   and the host for DOM-only libraries. Performance is a feature.
2. **Types are plugin data.** Only the registry built from block type packs describes how blocks
   connect. Never hard-code a concept type in Rust or TS; add or extend a plugin type. The one
   exception is a plugin's own code naming its own plugin's types (ADR 0017: the
   built-in `architecture:*` functions know `architecture.system`); core code never does.
3. **Contracts move together.** A rule change updates the contract doc, its Rust mirror and
   its Lean model (or the roadmap's known gaps) in the same change.
4. **Architecture is code.** New boundaries or cross-System calls update
   `architecture/workspace.acf` (the one Work Space ACF: every repository, other roots' files
   qualified by root id, `acf:…`) — with `patchwork acf set` / `acf remove`, which refuse
   invalid edits; `patchwork check` must pass. **An ACF is binary (ADR 0019). JSON is import and
   export only (`acf:pull`, `acf:push`, `acf:convert`, block input to `acf:set`), never a stored ACF:** a `.acf` holding
   JSON is an unconverted file to fix, not a format to keep or plan around. Block types, fields and links carry permanent `number`s;
   publish a pack's allocations with `patchwork plugins ledger <plugin> --publish`.
5. **Evidence is honest.** Statistics never satisfy a proof obligation; impact reports list
   their unknowns; stale evidence is marked stale.
6. **Bounded everything.** Walks, queries, scripts and plugin loads carry limits and report truncation.
7. **CLI output** is one JSON envelope on stdout; logs on stderr (`patchwork mcp` speaks the
   MCP protocol on stdout instead).
8. Safe Rust (one exception: the native plugin boundary — `pw_host::native`,
   `pw-plugin-sdk`'s export glue, ADR 0017, and `pw_core::shared`, the document memory plugins
   read — and nothing else);
   UTF-8 + LF; Windows and Linux are both first-class; `cargo` with `--locked` in CI.
9. Nif Kit (`J:\NifKit\NifKit`) is the base (ADR 0002): port its Work Spaces, block graph,
   Nif Script, plugins, UI and shared text editor with their tests, minus NIF specifics.
10. **Greenfield until production (owner, 2026-11-02).** No legacy support: no backward
    compatibility, migration paths, retired-form readers or deprecation periods. Change a format,
    file layout or API directly and update every caller, fixture and data file in the same change.
    Robustness is not legacy support: crash recovery, concurrency guards and honest reporting stay.

## Testing

Boundaries are what make testing fast: work in one repository, and test that repository and the
Stitches it crosses.

- **While working:** the tests the change touches (`cargo test -p <crate>`, or the one that failed).
- **Commits, pushes and pulls happen only when the owner says.** Work stays uncommitted in isolation on its branch until
  all of it is finished, and finishing a step is not a reason to commit, push or pull.
- **Gates run only when the owner says to commit.** Never run a gate before that, however large the change: while working,
  the targeted tests above are the check. When the owner says to commit, run the steps below, then commit.
- **Before a commit:** `patchwork call impact:tests` says which Stitch Endpoints the change reaches, runs
  their tests with other repositories stubbed, and says what it couldn't cover. Add a test for what it
  lists as `uncovered`, rather than running the other repository's suite. A crossing it lists as
  `missing` is an error in the ACF: every interaction between Systems or repositories needs a Stitch.
  Blast radius is incomplete until the language pack is finished, so `incomplete` is its usual verdict
  and a clean report isn't proof ([where it stands](docs/design/blast-radius-precision.md#where-it-stands)).
- **Once the owner says to commit:** that repository's own gate, once, on the final head: `scripts/check.ps1` / `check.sh`
  here, `check.ps1` / `check.sh` in a plugin. Not after every commit.
- **The Work Space gate** (`scripts/plugins-gate.ps1` / `.sh` at the Work Space root) is for a change that
  really spans repositories: a boundary or Stitch changed, or a move across them.

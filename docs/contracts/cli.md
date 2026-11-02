# Contract: CLI (`patchwork`)

Normative for `sys.cli` (`apps/cli`). The CLI is the primary AI interface; an MCP bridge,
when added, must call the same Rust functions and return the same `data` payloads.

## Output envelope

Every invocation prints **exactly one** JSON object on stdout
(`schemas/cli-envelope.schema.json`):

```json
{ "patchwork": "0.1.0", "status": "ok" | "violations" | "error", "data": { ... } }
```

- Logs, progress and human text go to **stderr** only.
- Exit codes: `0` ok · `1` ran and found violations · `2` usage, I/O or internal error.
- Results that are cut off by a limit carry `"truncated": true` and the limit that applied.
- Results derived from the code graph carry `"revision"` and `"analysis": "syntax" |
  "semantic" | "deep"` describing how relationships were resolved.

## Commands

| Command | Status | Purpose |
|---|---|---|
| `check [file.acf] [--write-baseline [--allow-new]] [--require-pack]` | ✅ | Validate an architecture ACF (`--write-baseline` writes today's `stitch.endpoint-missing` findings to `<name>.endpoint-baseline.json` beside it; refused without pack facts or with pack problems, and refused when it would add findings unless `--allow-new`; `code.baselineWritten` lists what it added and removed) (default `architecture/patchwork.acf`): block rules, `contracts` ids and, when blocks declare `paths`, code membership (`code`: files, unowned, crates, crossings, undeclared, symbols, planned, externals, unmappedExternals, `emptyGlobs`; with a language pack also `pack`, `entities`, `carved`, `calls`, `callsReachingEndpoints`, `endpointUse` (`called`, `unverified`, `uncalled`), `unresolved` (`count`, `systems`: per System the pack's unresolved references, kinds and first sites), `endpointMissing` (per consumer, provider and joining Stitches: references a Stitch covers that none of its Endpoints names, with kinds and first items), `endpointFindings` (how many are calls, the `stitch.endpoint-missing` findings checked against the baseline), `baseline` (`present`, `skipped` with the reason when no pack facts exist, `staleSuppressed` and why; `--require-pack` makes a skip the violation `baseline.skipped`), `dangling` (`broken`, `unknown` counts and the first 50), `unattributed` (references into files no System owns), `memberRefs` (references to members the pack does not index), `multiBound` (selectors binding several items), `duplicatePaths` (`count` and the first 50: paths the pack gives to several items), `orphans` (Systems placed but owned by nothing: `island.owner-missing`), `unclaimedSystems`, `unverifiableStitches` (all their Endpoints are methods, at the syntax tier); `codeMapping` says why `code` is null when no block type declares a `code` role; the envelope's unknown fields are required by `schemas/cli-envelope.schema.json`, and `apps/cli/tests/envelope.rs` validates real `check` and `session plan` envelopes against it, and `apps/cli/tests/one_fixture.rs` drives one fixture through `check`, `session plan` and `session run` and asserts the same unknowns in all three, `packLimits` (`unsupported`, `problems` counts, and the first, each with its `scope`: file, crate or inventory), `lost`, `plannedSystems`; saves bindings to `.patchwork/index/bindings.json`; rules in [systems-and-stitches](systems-and-stitches.md#code-membership)). Also checks the Work Space: what loading `patchwork.workspace.json` (or the retired `.acf`) and its Stitches ACF reported (`workspace.definition`), and its view (built from the definition, ADR 0018 amendment 1) against the block model; `workspace`: `file`, `stitches`, `roots`, `mounts` (repositories its links reach), `repoCrossings` (each dependency of one repository on another's crate, with the Stitches declaring it; `workspace.crossing-declared`). A repository's own ACF is mapped onto that repository (`Workspace::code_root`); crates of the Work Space's other repositories are crossings, not externals. `acf set` / `acf remove` validate a file whose links reach mounts on the composition. |
| `children [block] [--file]` | ✅ | A block's forward-link children, or the ACF's roots. |
| `links <block> [--file]` | ✅ | A block's outgoing and derived incoming links by label. |
| `session plan --select a,b [--mode together\|separately] [--file]` | ✅ | Plan isolation islands for a selection: members, inbound / outbound / internal crossings (ADR 0005), and per island its `code` (files, crates, undeclared crossings, unmapped members, external crossings with tier, `unresolved`: the pack's unresolved references inside the island, `undeclaredOutbound`: references from the island to items no declared Stitch's Endpoint names, `outsideCallers`: such references from outside into the island, `packLimits`: the pack's limits on the island's files or crates and every inventory-wide one, `dangling` and `unattributed` references starting in it; all its unknowns; `analysis: "syntax"`). |
| `session list [--file]` | ✅ | Sessions in the ACF (ADR 0010): id, name, mode, suites, selected Systems, policies. |
| `session new <id> --select a,b [--mode together\|separately] [--suites tests,proofs] [--name] [--file]` | ✅ | Create or update a session (`testing.session`) with a line-preserving edit; re-saving keeps its policies. Refuses non-Systems, unknown suites and edits that would invalidate the ACF. |
| `session policy <session> <key> pass\|stub\|block\|fault [--fault error\|panic\|delay:<ms>[@rate]] [--file]` | ✅ | Set a policy in a session (a `testing.stitch-policy` block, ADR 0013) on one direction of a Stitch, `<stitch>@<calling System>` ("block A from calling B"), or on one Endpoint in it, `<stitch>@<calling System>#<endpoint>` (overrides the direction). The calling System must be one of the Stitch's two; a direction into an External System only takes `pass` (external packages stay real in isolated builds). |
| `acf set <block-json \| @file> [--root ids] [--file]` | ✅ (transitional) | Create or replace blocks (one block or an array, inline or from a file) with the line-preserving editor; refuses edits that make the ACF invalid. For agents: change Systems, Stitches and groups this way. The `acf` plugin's registered `acf:set` / `acf:remove` / `acf:convert` (`patchwork call acf:set --arg file=… --arg blocks=…`) are the lasting surface (ADR 0019); these subcommands stay while the plugin needs the user's consent to load and PatchWork's own gate runs no plugin code. |
| `acf remove <id>… [--file]` | ✅ | Remove blocks and their roots entries; refused while other blocks still link to them (the result would be invalid). |
| `session run <session> [--file]` | ✅ | Run a session: per island, tests in E1 projections under its policies, faults at `fault` directions and Endpoints, the Lean proofs its contracts name. Stores the run (with `session`, `islands` (each with its `unresolved`, `undeclaredOutbound`, `outsideCallers` and `packLimits` unknowns), `proofs`); exit 1 when a finding is an error. |
| `island --select sys.x [--policy <stitch>@<caller>[#<endpoint>]=pass\|stub\|block]… [--default pass] [--file]` | ✅ | Build one System's package in isolation (E1, ADR 0009) against facades exposing only the Endpoints its outbound Stitch directions reference (ADR 0013); run its unit tests. Reports blocked bypasses (call sites), stub hits, blocked Stitches reached (their tests set aside), failures and limits. Exit 1 on a bypass or a failure other than at a stub or a blocked Stitch. |
| `impact [symbol \| file:line] [--diff [rev]] [--depth 8] [--max 5000] [--file]` | ✅ | Potential reach through calls and Stitches as an impact report (`schemas/impact-report.schema.json`, ADR 0012): reached items, Stitches and Systems with `via` paths, contracts and proof obligations, recommended tests, and unknowns — always listed when they apply. |
| `packs` | ✅ | Language packs and their declared capabilities, including what they do not resolve. |
| `run [--select ids] [--suites tests,fuzz,zap,faults,proofs] [--repeat 5] [--fuzz-seconds 10] [--zap-minutes 3] [--zap path] [--file]` | ✅ | Run suites against Systems (ADR 0008); stores `.patchwork/runs/<id>/run.json` and prints the run: suites, findings on Systems/Stitches, statistics, roll-up. Exit 1 when a finding is an error. Progress on stderr. |
| `runs [id]` | ✅ | Stored run ids (newest first), or one run. |
| `serve [--port 0] [--file]` | ✅ | Localhost-only, read-only HTTP JSON API over these commands (`/api/openapi.json`, workspace, search, check, plan, blocks). Prints one envelope with the URL, then serves; honours `PW_FAULTS`. |
| `workspace [--migrate \| --view]` | ✅ | The Work Space: name, definition file, roots with role (`primary` / `reference`), path, read-only, exists; problems as violations (ADR 0007). `--migrate` converts a retired `patchwork.workspace.acf` into `patchwork.workspace.json` and its Stitches ACF (`architecture/workspace.acf`), overwriting neither (`from`, `definition`, `stitches`, `violations`: what the old reader could not place). | `--view` writes the Work Space view (an ACF of `core.*` blocks built from the definition) to `.patchwork/workspace.view.acf` beside it, for the ACF tools (`scene`, `acf:*`), which never read the definition itself.
| `search <text…> [--role primary\|reference] [--root a,b] [--paths-only\|--content-only] [--max n]` | ✅ | Bounded path and content search across the project and its reference roots in one query; hits carry `root`, `path`, `line`, `text`; reports `truncated` and `rootsMissing`. |
| `functions` | ✅ | The master registry (ADR 0017): every registered function — `name`, `version`, owning `plugin`, `params` (name, type, required), `returns`, `effects` — newest version first, with any context-menu `actions` (label, `appliesTo`, args, `selection`); the render plugins with the file types they open; the code plugins loaded; host diagnostics. |
| `call <plugin>:<fn>[@version] [--arg name=value]… [--args '{json}']` | ✅ | Call a registered function (the newest version unless one is named) and print `{ function, result }`. Arguments are checked against the declaration: unknown or missing ones are refused, text is converted to the declared type (`int`, `bool`, `list` as `a,b`). The same functions PatchScript scripts call (read-only ones). Built in: `patchwork:rebuild` (`repos`, `launch`) and `patchwork:launch` (`repos`) build the Work Space's repositories by their recipes into its output root and start the installed build; `patchwork:preferences` (`workspace`, `forget`, `pluginDirs`, `pluginOrder`, `defaultViews` as `*.ext=view` with `*.ext=` clearing, `density`, `showDiagnostics`, `autosaveMinutes`) reads or sets this PatchWork's preferences, checked before anything is saved, and `patchwork:script_categories` (`create` with `scripts`, `delete`) reads or edits the Scripts tab's categories; `patchwork:scripts` lists every PatchScript script (plugins' actions and saved copies, with problems), `patchwork:script_validate` (`script`, `args`) validates one without running it, and `patchwork:script_run` (`script`, `files`, `select`, `args`, `apply`) runs one on ACF files, each on its own candidate, writing only with `apply` ([patchscript](patchscript.md#runs)) (Rebuild streams every build line on stderr, `[repo] …`, as it comes) ([workspace-store](workspace-store.md#work-space-definition-built)). |
| `plugins` | ✅ | Load plugins; list each with its block types, render profiles and `native` components with their admission state (`loaded`, `pending`, `denied`, `missing`, `failed`, `sha256`); report diagnostics. |
| `acf convert <files…> [--check] [--to binary\|json] [--out]` | ✅ | JSON ⇄ binary ACF (ADR 0019). `--check` round-trips each file through the binary encoding (exact decode, byte-identical re-encode) and reports `jsonBytes`, `binaryBytes`, `ratio`, `frozen`, writing nothing; otherwise one file to `--out` (never in place before the cutover). |
| `plugins ledger <plugin> [--publish]` | ✅ | Each block pack of the plugin against its allocation ledger (ADR 0019): numbering and ledger violations, `unpublished` allocations; `--publish` writes the ledger (new numbers added, numbers no longer declared retired), refused while a published number would change meaning. |
| `plugins allow <plugin>` / `plugins deny <plugin>` | ✅ | Record **the user's** decision on a plugin's native libraries, by their bytes as they are now (ADR 0017). Agents never run these on the user's behalf. |
| `blocks [type]` | ✅ | List registered block types, or one type with inherited fields and links. |
| `validate <file.acf>` | ✅ | Validate an ACF against the registry. |
| `render-profiles [file.acf]` | ✅ | List render profiles; with an ACF, each profile's admission and the default. |
| `scene <file.acf> [--profile] [--focus]` | ✅ | Opens the ACF headless in the renderer its profile names (the canvas protocol) and reports what the view shows: `view` (focus, breadcrumb, nodes with `container` / `context` / `parent`, connectors with the blocks and directions they stand for), `positions` (one per node), `canvas` counts. |
| `schema <block-pack\|acf\|render-profile\|plugin-manifest\|workspace>` | ✅ | Emit a JSON Schema (`workspace`: `patchwork.workspace.json`, `schemas/workspace.schema.json`). |
| `build <root>` | planned | Import a folder into the workspace store and index it. |
| `sync` / `publish` | planned | Import external edits / project the workspace store to disk. |
| `read <path>` / `write <path>` | planned | Read / write a file through the workspace store (optimistic concurrency). |
| `callers <symbol> --depth n` | planned | Bounded caller walk. |
| `cfg <symbol>` / `dataflow <file:line>` | planned | Demand-driven deep analysis. |
| `impact <symbol\|diff>` | planned | Blast-radius report (`schemas/impact-report.schema.json`). |
| `query --file q.sql` | planned | Read-only SQL over fact tables, with time/row limits. |
| `script run <file.pws>` | planned | Run PatchScript against a candidate revision. |
| `prove` | planned | Run `lake build` in `proofs/` and record evidence. |

Global options: `--plugins <dir>` (repeatable) — more folders of plugin folders, after the Work
Space's own (ADR 0016);
`--workspace <file|dir>` — the Work Space definition, or a folder holding
`patchwork.workspace.json` (default: the current folder).

## Rules

- Commands are stateless; state lives in the workspace store.
- Mutating commands accept `--base-revision` and refuse to write over a newer revision.
- No interactive prompts. Missing input is an `error`, not a question.

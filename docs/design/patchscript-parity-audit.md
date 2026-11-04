# PatchScript against Nif Script: the parity audit

- **Status:** the list of what's left of the PatchScript port. Every `missing` row is an `architecture.todo` on
  `sys.script` (`patchwork-architecture:status`, slug in the row). A row closes when its to-do closes, with evidence.
- **Audited:** 2026-11-04, PatchWork at `1f8da18`, Nif Kit at `df78387c`: `crates/nif-workspace/src/script_*.rs`,
  `scripts.rs`, `native_run.rs`, their tests, and `docs/contracts/batch-scripting.md`, `script-packs.md`,
  `concurrency.md`, `plugin-execution.md`, `docs/specs/builtin-scripts.md`, `script-scope-scheduling.md`,
  `docs/roadmap/script-scope-scheduling.md`.
- **Direction:** [patchscript](../contracts/patchscript.md), [ADR 0025](../decisions/0025-patchscript-is-the-test-harness.md),
  [cross-repo-testing](cross-repo-testing.md), [patchscript-acf-runtime](patchscript-acf-runtime.md).

**Classes.** `built`: PatchScript has it, with a test. `missing`: it should exist and doesn't. `excluded`: left out
on purpose, and a doc says why. `n/a`: NIF-specific. `seam`: out of this work, and the row names the interface it plugs
into. `proposed`: a design section the owner hasn't accepted, so it isn't counted as missing.

## Language

| Feature | Class | PatchScript | To-do / reason |
|---|---|---|---|
| One scope, `Name`, `Struct`, `Input`, `Scope Configure` first | built | `parser`, `compiler` | |
| Types: checked `int`, finite `float`, `bool`, `string`, `json`, arrays, structs | built | `value`, `compiler` | |
| Control flow, operators, hex, bitwise, shifts, escapes, comments | built | `parser`, `vm::binary` | |
| `Scope Function`, namespaces, depth 16, no recursion, 64 compiled, 256 / 4 MiB | built | `compiler::Namespace`, `Linker` | |
| A saved `Scope Function` copy joins the namespace | missing | plugins' functions only | `saved-functions` |
| `validate`, `configure`, form descriptors, schema fingerprint | built | `inputs`, `lib` | |
| `where` filters the **captured** scope | missing | an `If` around the body, evaluated mid-run on the changing candidate, so a block skipped by `where` can't be told from a job that ran | `where-at-capture` |
| Runtime errors carry their source line | missing | parse errors only | `runtime-error-lines` |
| `(AI)` suffix on `Name`, Jev | excluded | | [patchscript](../contracts/patchscript.md#not-carried-over-yet): Jev not carried over |
| `Resource` declarations, `sel:`/`add:` bytes | excluded | `script.resource-unsupported` | contract: "take a Work Space path as a string Input" |
| Math values (`vec3`, `quat`, `transform`) | excluded | diagnosed | contract, "Not carried over" |
| Engine handles (`skeleton`, `clip`, …), retargeting, MOPP, Havok | n/a | | NIF |
| `screenshot` and navigation are absent from the language | built | unknown function | test ported: `script_validation` |

## Built-ins and handles

| Feature | Class | PatchScript | To-do / reason |
|---|---|---|---|
| Strings, numbers, conversion, arrays, `sort`, `json` accessors | built | `functions` | |
| Trigonometry gives the same bits on Windows and Linux (`det_math`) | missing | `f64::sin` and friends, which follow the platform's libm | `det-math` |
| `print`, `report`, `fail` | built | `vm` | structure: see Console |
| `walk`, bounded, by id or handle | built | `document::walk` | moved: `one-traversal` |
| `Id`, `Name`, `Type`, `Is`, `Field`, `SetField`, links, `Rename`, file members | built | `document::MEMBERS` | |
| `file.GetDiagnostics()`, `GetScopeKind()`, `GetBlock(index)`, `block.GetIndex()`, `IsEquivalent(b)`, `ReplaceEquivalent(b)` | missing | | `document-members` |
| `GetStringUsage`, `RemapStrings`, `UpdateBounds`, `UpdateTangents`, MOPP members | n/a | | NIF |
| `rawJSON` | excluded | `Field`, `SetField` | contract's changes table |
| Typed field access (`GetInt("/x")`, `Count`, `SetInt`, …) | missing | `Field` + json accessors | `field-accessors` (design §3, §4, owner direction §0.3) |
| `emit`: a `Scope Run` script's documents, kept by the host | missing | `this` is a scratch document nothing can leave | `emit-outputs` |
| Script notes and tags (`Notes`, `Note`, `SetNote`, `Tagged`, `HasTag`) | missing | | `notes-tags-members` (roadmap, N1/T1) |
| `MoveTo`, `Source`, `Patch`, `impact()` | excluded | | contract: wait for code blocks (Phase 3) |

## Runs and budgets

| Feature | Class | PatchScript | To-do / reason |
|---|---|---|---|
| Scope captured once; validated once; continue and report | built | `scripts`, `builtin` | |
| Write authority, `structural`, scope check on the whole delta | built | `scope_violations` | |
| Candidate-consistent reads, read dependencies | built | `DocView`, `reads` | |
| One admission per file, two-phase save | built | `Mount::admit` | |
| A `Scope Configure` script with unset inputs is refused headless (`form_required`) | missing | it runs on defaults | `form-required` |
| Headless `--jobs` | missing | | `scope-scheduler` |
| New outputs only (`nif-kit run`) | excluded | Apply admits through the mount | contract, Runs: the Work Space's files are the documents |
| Steps, calls, storage, walks, report lines, edit bytes | built | `Limits` | |
| Cumulative function input and output, 64 MiB each | missing | one value's size only | `io-budget` |
| Time bound on a run | missing | `Limits::time` defaults to none | `time-unbounded` |
| A run's `Path` reaches a function | missing | `<root id>/<rel>` isn't a path a function resolves | `this-path-unusable` |
| Candidate memory reserved before work | missing | | `aggregate-budgets` |
| Steps per slice | n/a | the flag is read before every step, which is stricter | |
| Preview with before and after | missing | `patchwork:script_preview` gives counts | `preview-diff` |

## Scheduling (Nif Kit `script-scope-scheduling`, ADR 0025 decision 14)

| Feature | Class | PatchScript | To-do / reason |
|---|---|---|---|
| `Scope File` and `Scope Block` are jobs, on one bounded scheduler | missing | one document at a time, one VM across a file's blocks | `scope-scheduler` |
| `Scope Run`, `Scope Function`, `Scope Configure` stay sequential | built | | |
| Each job has private VM state and a private candidate | missing | | `scope-scheduler` |
| Complete read, write and effect scope shown before a block job runs in parallel; unknown or overlapping work is sequential, in captured order | missing | | `block-isolation` |
| No whole-document copy per block; scoped results composed into one owning candidate | missing | | `block-isolation` |
| Aggregate limits reserved before dispatch; a bounded dispatch window | missing | | `aggregate-budgets` |
| Results independent of timing | missing | | `scope-scheduler` |
| Output in captured order | missing | | `ordered-output` |
| One job's failure or panic stops only itself; a failed document publishes nothing | missing | a failed block ends its document's run | `job-failure` |
| Cancel stops dispatch, refuses unfinished results; the commit is one linearization point | missing | | `publication-cancel` |
| A function declares what it shares | missing | | `function-shares` |

## ADR 0025: execution, console, outcome

| Feature | Class | PatchScript | To-do / reason |
|---|---|---|---|
| `execute: true` on an action, at any scope | missing | `script.write-function` for all | `scripts-cannot-execute` |
| Consent by the bytes of the script and every function source | missing | | `execute-consent` |
| Preview calls no `execute` function, and marks what follows as conditional | missing | | `preview-execute` |
| A refused or failed `execute` call is a result the script reads | missing | | `execute-results` |
| `warn`, `error`, `pass()`; line and job on every message | missing | plain text | `structured-console` |
| Counts survive the line cap | missing | | `structured-console` |
| One outcome from facts: `passed`, `failed`, `inconclusive`, `crashed`, `cancelled` | missing | | `run-outcome` |
| `patchwork:script_run` fails on anything but `passed` | missing | | `sys.plugins.todo.script-run-exits-zero` |
| `run:expect`, `run:wait`, an unwaited handle is `inconclusive` | missing | | `handle-roles` |
| A run's messages readable with `console:read` | missing | the desktop's panel only | `console-sessions` |
| `run:start` workers, capture, session limits | seam | `pw-run` registers functions with the handle roles `handle-roles` adds | design §2, §3 |
| `CallHandle`, `CallHandleEach`, handle catalogue | seam | an `execute` function like any other; needs nothing else from the engine | design §9 |
| Language plugins' functions | seam | they register as functions | design §4 |
| `audience: development`, execution bases | seam | filtered at `catalogue::read`; needs the execution base `pw-run` makes | design §6 |

## Forms, plugins, desktop

| Feature | Class | PatchScript | To-do / reason |
|---|---|---|---|
| HTML forms, sanitizer, `data-pw-*`, `pw-sf-*` | built | `form_html` | |
| Plugin `scripts` components, saved copies, catalogue bounds | built | `catalogue` | |
| Applicability tags, Recommended, All Scripts, Filters, categories | built | `pw-ui::scripts`, desktop | |
| Namespace pinned for a run | built | a run holds its `Scripts` | |
| Pending Apply / Discard, Undo per file, Undo all | built | desktop | |
| A desktop run off the UI thread, with Cancel and progress | missing | synchronous | `desktop-cancel` |
| Block Details' Scripts subtab, a run captured on one block | missing | | `block-details-scripts` |
| Drag between categories, reference clipboard | missing | | `categories-drag` |
| Events with script handlers (ADR 0017 §4b) | missing | no event registry | `script-events` |

## Tests

| Nif Kit test | Class | PatchScript |
|---|---|---|
| `scripts`, `scripts_typed`, `script_structs`, `script_json`, `script_inputs`, `script_array_inputs`, `script_configure`, `script_form_html`, `script_library`, `script_namespace`, `script_validation` | built | ported |
| `script_run`, `scope_run`, `script_packs`, `script_plugins` (their general cases) | missing | `test-ports` |
| `script_math`, `script_transfer`, `core_scripts` | n/a | NIF, or excluded with math |
| `script_*_memory` | n/a | counting allocators over Nif Kit's wasm ledger; the budgets here are tested through `aggregate-budgets` |

## Design sections not accepted

These stay `proposed`, and building them is the owner's call: `workspace` value and `NewFile` (H2), field roles in
descriptors (S3), compact blocks (S4), islands in a run (S5, S6), resources and capabilities (S7). Slot ops and
descriptor guards in §4 wait for S4: over today's JSON-backed blocks, a slot would be a map lookup under another name.

# PatchScript against Nif Script: the parity audit

- **Status:** the list of what's left of the PatchScript port. Every row that was `missing` was an `architecture.todo`
  on `sys.script`, closed with its evidence; its receipts are in `architecture/workspace.receipts.jsonl`. Nothing is
  missing now, apart from the owner's calls at the end.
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
| A saved `Scope Function` copy joins the namespace | built | plugins' functions only | `saved-functions` |
| `validate`, `configure`, form descriptors, schema fingerprint | built | `inputs`, `lib` | |
| `where` filters the **captured** scope | built | an `If` around the body, evaluated mid-run on the changing candidate, so a block skipped by `where` can't be told from a job that ran | `where-at-capture` |
| Runtime errors carry their source line | built | parse errors only | `runtime-error-lines` |
| `(AI)` suffix on `Name`, Jev | excluded | | [patchscript](../contracts/patchscript.md#not-carried-over-yet): Jev not carried over |
| `Resource` declarations, `sel:`/`add:` bytes | excluded | `script.resource-unsupported` | contract: "take a Work Space path as a string Input" |
| Math values (`vec3`, `quat`, `transform`) | excluded | diagnosed | contract, "Not carried over" |
| Engine handles (`skeleton`, `clip`, …), retargeting, MOPP, Havok | n/a | | NIF |
| `screenshot` and navigation are absent from the language | built | unknown function | test ported: `script_validation` |

## Built-ins and handles

| Feature | Class | PatchScript | To-do / reason |
|---|---|---|---|
| Strings, numbers, conversion, arrays, `sort`, `json` accessors | built | `functions` | |
| Trigonometry gives the same bits on Windows and Linux (`det_math`) | built | `f64::sin` and friends, which follow the platform's libm | `det-math` |
| `print`, `report`, `fail` | built | `vm` | structure: see Console |
| `walk`, bounded, by id or handle | built | `document::walk` | moved: `one-traversal` |
| `Id`, `Name`, `Type`, `Is`, `Field`, `SetField`, links, `Rename`, file members | built | `document::MEMBERS` | |
| `file.GetDiagnostics()`, `GetScopeKind()`, `GetBlock(index)`, `block.GetIndex()`, `IsEquivalent(b)`, `ReplaceEquivalent(b)` | built | | `document-members` |
| `GetStringUsage`, `RemapStrings`, `UpdateBounds`, `UpdateTangents`, MOPP members | n/a | | NIF |
| `rawJSON` | excluded | `Field`, `SetField` | contract's changes table |
| Typed field access (`GetInt("/x")`, `Count`, `SetInt`, …) | built | `Field` + json accessors | `field-accessors` (design §3, §4, owner direction §0.3) |
| `emit`: a `Scope Run` script's documents, kept by the host | built | `this` is a scratch document nothing can leave | `emit-outputs` |
| Script notes and tags (`Notes`, `Note`, `SetNote`, `Tagged`, `HasTag`) | built | | `notes-tags-members` (roadmap, N1/T1) |
| `MoveTo`, `Source`, `Patch`, `impact()` | excluded | | contract: wait for code blocks (Phase 3) |

## Runs and budgets

| Feature | Class | PatchScript | To-do / reason |
|---|---|---|---|
| Scope captured once; validated once; continue and report | built | `scripts`, `builtin` | |
| Write authority, `structural`, scope check on the whole delta | built | `scope_violations` | |
| Candidate-consistent reads, read dependencies | built | `DocView`, `reads` | |
| One admission per file, two-phase save | built | `Mount::admit` | |
| A `Scope Configure` script with unset inputs is refused headless (`form_required`) | built | it runs on defaults | `form-required` |
| Headless `--jobs` | built | | `scope-scheduler` |
| New outputs only (`nif-kit run`) | excluded | Apply admits through the mount | contract, Runs: the Work Space's files are the documents |
| Steps, calls, storage, walks, report lines, edit bytes | built | `Limits` | |
| Cumulative function input and output, 64 MiB each | built | one value's size only | `io-budget` |
| Time bound on a run | built | a job's five minutes and a run's hour, checked between steps; a call in this process can't be interrupted, which is `pw-run`'s workers' to fix | `time-unbounded` |
| A run's `Path` reaches a function | built | `<root id>/<rel>` isn't a path a function resolves | `this-path-unusable` |
| Candidate memory reserved before work | built | | `aggregate-budgets` |
| Steps per slice | n/a | the flag is read before every step, which is stricter | |
| Preview with before and after | built | `patchwork:script_preview` gives counts | `preview-diff` |

## Scheduling (Nif Kit `script-scope-scheduling`, ADR 0025 decision 14)

| Feature | Class | PatchScript | To-do / reason |
|---|---|---|---|
| `Scope File` and `Scope Block` are jobs, on one bounded scheduler | built | one document at a time, one VM across a file's blocks | `scope-scheduler` |
| `Scope Run`, `Scope Function`, `Scope Configure` stay sequential | built | | |
| Each job has private VM state and a private candidate | built | | `scope-scheduler` |
| Complete read, write and effect scope shown before a block job runs in parallel; unknown or overlapping work is sequential, in captured order | built | | `block-isolation` |
| No whole-document copy per block; scoped results composed into one owning candidate | built | | `block-isolation` |
| Aggregate limits reserved before dispatch; a bounded dispatch window | built | | `aggregate-budgets` |
| Results independent of timing | built | | `scope-scheduler` |
| Output in captured order | built | | `ordered-output` |
| One job's failure or panic stops only itself; a failed document publishes nothing | built | a failed block ends its document's run | `job-failure` |
| Cancel stops dispatch, refuses unfinished results; the commit is one linearization point | built | | `publication-cancel` |
| A function declares what it shares | built | | `function-shares` |

## ADR 0025: execution, console, outcome

| Feature | Class | PatchScript | To-do / reason |
|---|---|---|---|
| `execute: true` on an action, at any scope | built | `script.write-function` for all | `scripts-cannot-execute` |
| Consent by the bytes of the script and every function source | built | | `execute-consent` |
| Preview calls no `execute` function, and marks what follows as conditional | built | | `preview-execute` |
| A refused or failed `execute` call is a result the script reads | built | | `execute-results` |
| `warn`, `error`, `pass()`; line and job on every message | built | plain text | `structured-console` |
| Counts survive the line cap | built | | `structured-console` |
| One outcome from facts: `passed`, `failed`, `inconclusive`, `crashed`, `cancelled` | built | | `run-outcome` |
| `patchwork:script_run` fails on anything but `passed` | built | | `sys.plugins.todo.script-run-exits-zero` |
| `blockTypes` as authority at block scope; a committed approval for unattended runs | built | `refuse_outside`, `committed_approvals` | Fable's review of §5 |
| `requires`: a required suite never started is `inconclusive` | built | `Options::requires`, from what start functions report | `run.required-covered` |
| `execute` calls and wall clock limited apart from the VM's, from the manifest | built | `Limits::execute_calls`, `action_limits` | |
| An `execute` job has nothing to Apply; a blocked wait returns `cancelled` | built | `script.execute-edit`, `DocView::cancel` | |
| `run:expect`, `run:wait`, an unwaited handle is `inconclusive` | built | | `handle-roles` |
| A run's messages readable with `console:read` | built | the desktop's panel only | `console-sessions` |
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
| A desktop run off the UI thread, with Cancel and progress | built | synchronous | `desktop-cancel` |
| Block Details' Scripts subtab, a run captured on one block | built | | `block-details-scripts` |
| Drag between categories, reference clipboard | built | | `categories-drag` |
| Events with script handlers (ADR 0017 §4b) | built | no event registry | `script-events` |

## Tests

| Nif Kit test | Class | PatchScript |
|---|---|---|
| `scripts`, `scripts_typed`, `script_structs`, `script_json`, `script_inputs`, `script_array_inputs`, `script_configure`, `script_form_html`, `script_library`, `script_namespace`, `script_validation` | built | ported |
| `script_run`, `scope_run`, `script_packs`, `script_plugins` (their general cases) | built | `test-ports` |
| `script_math`, `script_transfer`, `core_scripts` | n/a | NIF, or excluded with math |
| `script_*_memory` | n/a | counting allocators over Nif Kit's wasm ledger; the budgets here are tested through `aggregate-budgets` |

## Design sections not accepted

These stay `proposed`, and building them is the owner's call: `workspace` value and `NewFile` (H2), field roles in
descriptors (S3), compact blocks (S4), islands in a run (S5, S6), resources and capabilities (S7). Slot ops and
descriptor guards in §4 wait for S4: over today's JSON-backed blocks, a slot would be a map lookup under another name.
So do static block types through links and `Incoming`: those accesses are checked when they run, by the same rules.

## Review (Astra, at `6dc9106`)

Nine findings, each fixed with a test in `crates/pw-host/tests/scripts.rs`, `crates/pw-script/tests/scheduling.rs` or
`outcome.rs`. Three shared pieces came out of them: `pw_host::Invocation`, carried through nested calls; a structured
result for a function run on its own; and `pw_store::mount::SaveReceipt`, from inside the save's lock.

| Finding | Fix |
|---|---|
| Event dispatch bypassed effects, and recursion escaped the budget | Handlers are reads, at load and at the call; nested dispatch spends one budget |
| Undo could erase a save made after the commit | Commit receipts |
| Outputs could fail while a run reported `passed` | They make the run `crashed`, naming what was saved |
| Oversized requests lost their tail | Refused before anything runs, in the CLI and the desktop |
| Reservations ended before results did | What outlives a job is reserved up front; block copies are charged |
| `where` ran outside the budgets and Cancel | Capture is a phase of the run |
| Handle completion failed open | A `lifecycle` answer; only `terminal` closes, only `matched: true` counts |
| Handlers lost their console | `FunctionRun` keeps it; a failed handler can't stop a dispatch |
| `scripts allow` didn't check the caller | The same `user:` rule as a committed approval |

The width test now raises the run's limit to eight and asserts it was admitted that wide. `Script.lean` proves outcome
merging and abstract independence, not the compiler's access summaries, dispatch, memory or cancellation.

## The owner's calls

- **An edit script needs `pass()` to exit 0.** The outcome table says a run with no verdict is `inconclusive`, and that
  exits 1 even when its edits applied. The default scripts declare `pass()`, and applied documents are reported apart
  from the verdict. Astra recommends keeping this.
- **Native functions run in sequence.** The ABI's function declaration carries no `shares` yet, so a script calling one
  can't be shown isolated. Adding it is a plugin API change; Astra calls this a safe performance limit, not urgent.
- **A test copy's Rebuild doesn't allow its own actions yet.** Design §5 says it should, as it does for libraries; that
  belongs with execution bases (`audience: development`, §6). Astra recommends deferring it until their identity and
  approval scope are defined.

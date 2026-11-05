# Contract: PatchScript (`.pws`)

Normative for `sys.script` (`crates/pw-script`, built; the first scripts plugin is
`patchwork-default-scripts`, in its own repository). PatchScript is Nif Script
(Nif Kit `docs/specs/builtin-scripts.md`, syntax revision 2) over ACF block trees: NIF blocks
become ACF blocks whose types are plugin data. Grammar, typing and VM rules carry over unchanged
unless listed here. The accepted field-access specification below (owner, 2026-11-05) is not
implemented yet; the existing accessor table describes the current engine. Implementation and
proof gaps are tracked in [the roadmap](../roadmap.md#known-gaps).

## Carried over from Nif Script

- One `Scope <Kind> [where <cond>] … end` per file, optional `Scope Configure` before it.
- Headers: `Name "…"`, `Struct … endstruct`, `Input <type> X = default`.
- Types: `int` (checked i64), `float`, `bool`, `string`, `json`, `array<T>`, structs, handles.
- Control flow: `if/else/endif`, `For (T x : coll) … loop`; `//` comments; no recursion.
- Edits run against an isolated **candidate** and are admitted only if the base revision is
  still current (maps directly onto `workspace.optimistic-concurrency`).
- Bounded execution: step, call, storage, walk, report and edit budgets.
- `report()` and `print()` for output, with `warn`, `error`, `fail` and `pass()` ([Console and
  outcome](#console-and-outcome)); an optional sibling `*.form.html` binds inputs with
  `data-pw-input`.

## Changes for ACF block trees

| Nif Script | PatchScript |
|---|---|
| `Scope Block` / `File` / `Run` / `Function` | same; `Scope Block where this.Is("architecture.system")` replaces per-type scopes (`this.Type == "t"` when the script reads fields) |
| NIF handles (`block`, `file`, skeleton, clip, …) | `block` and `file` only; types are plugin data: `this.Type`, `this.Is("code.callable")` (matches block type tags) |
| `walk(root, "sceneChildren" \| "allReferences")` | `walk(root, "tree" \| "allReferences" \| <link label>)`; `tree` follows forward links, the ones the Concept Tree is built from |
| typed NIF field access, `rawJSON` | `Field(name)` (`json`), `SetField(name, value)`, registry-typed accessors (`Has`, `Size`, `Get`, `Set`, …), link members, `Rename(id)` ([Handles](#handles-blocks-and-files-over-a-candidate)) |
| engine commands | registered functions (ADR 0017), by qualified name: `read` always, `execute` when the action declares it |
| `emit(transfer, name)` | `emit(this, name)`: a `Scope Run` script's document |
| `Resource`, math values, Havok, MOPP, Jev | not carried over (diagnosed) |

Not yet: moving code between Systems (`MoveTo`), source text and spans (`Source`, `Patch`)
and `impact(handle, depth)`; they wait for code blocks (Phase 3) and `patchwork impact`.

## Examples

```pws
// Report the units called by a unit whose `declared` field is false.
Name "Undeclared callers"
Scope Block where this.Is("code.unit")
    For (block S : this.Incoming("calls"))
        if this.Field("declared").Type("") == "bool" && !this.Field("declared").GetBool("")
            report(S.Name + " calls " + this.Name)
        endif
    loop
end
```

```pws
// Make the selected functions whose name starts with a prefix members of a target block.
Name "Claim functions"
Input string Prefix = ""
Input string Target = "m0"
Scope File
    block target = this.Block(Target)
    For (block b : this.SelectedBlocks)
        if b.Is("code.callable") && startsWith(b.Name, Prefix)
            target.AddLink("members", b)
        endif
    loop
end
```

Inputs are never handles (Nif Kit's rule): a script names a block by an input string and
looks it up (`this.Block(Target)`). Both examples run in `crates/pw-script/tests/scripts.rs`
(`contract_examples_run`).

## Engine (`crates/pw-script`)

A port of Nif Kit's engine (`crates/nif-workspace/src/script_*.rs`, `scripts.rs`) with its
tests, minus NIF specifics. Modules: `parser` (bounded parser, AST), `inputs` (input and struct
metadata, argument binding, form descriptors, schema fingerprint), `compiler` (type checking,
lowering), `vm` (the bounded VM, runs), `functions` (pure built-ins: strings, numbers,
conversion, arrays, `json`), `document` (block and file handles over a candidate ACF),
`form_html` (the script HTML form sanitizer), `configure` (`Scope Configure`), `catalogue`
(plugins' `scripts` components and saved copies), `access` (what a compiled script can read,
write and call), `schedule` (scopes as jobs), `console` (messages, counts and the outcome). It
depends on `pw-core` only; the host supplies registered functions through a trait.

The parity list against Nif Script is [patchscript-parity-audit](../design/patchscript-parity-audit.md).

### Handles: blocks and files over a candidate

A run works on a private **candidate**: a copy of one ACF's `ConceptFile`. `this` is a
`block` in `Scope Block`, a `file` in `Scope File` and `Scope Run` (an empty scratch ACF in
`Scope Run`). Members dispatch to one table in `document`, typed at compile time; there is no
other access to the document and no JSON write-back.

| Handle | Member | Type | Notes |
|---|---|---|---|
| block | `Id` | string | read-only |
| block | `Name` | string | read/write (`""` clears it) |
| block | `Type` | string | read-only, qualified (`architecture.system`) |
| block | `Is(t)` | bool | whether the block's type tags include `t` (ADR 0031) |
| block | `Field(name)` | json | `null` when absent |
| block | `SetField(name, value)` | — | value: any scalar, array or `json`; `null` removes it |
| block | `GetLinkFields()` | array<string> | link labels present on the block |
| block | `GetLinks(label)` | array<block> | targets in this ACF (qualified mounts are skipped) |
| block | `SetLinks(label, blocks)` | — | replaces the label's targets |
| block | `AddLink(label, b)` | — | appends unless present |
| block | `Incoming(label)` | array<block> | blocks linking here with `label` (`""`: any label) |
| block | `Rename(id)` | — | changes the id and every link to it in this ACF |
| block | `Has(f)` | bool | present (an empty list is present) |
| block | `Size(f)` | int | 0 when absent, 1 for a set scalar |
| block | `TypeOf(f [, i])` | string | `string`, `int`, `float`, `bool`, `json`, or `none` when missing or out of range |
| block | `Get(f [, i])` | the field's type, or `json` | index 0 by default; fails the job when missing, so test with `Has` or `Size` |
| block | `GetString`, `GetInt`, `GetFloat`, `GetBool(f [, i])` | that type | for fields the compiler can't type |
| block | `Set(f, v [, i])` | — | checked against the field's declared type; `i == Size` appends to a list; `script.unknown-field`, `script.field-type` |
| block | `Append(f, v)`, `RemoveAt(f, i)`, `Clear(f)` | — | lists; `Clear` removes the field |
| block | `LinkCount(l)`, `Link(l, i)` | int, block | targets in this ACF |
| block | `Notes(kind)`, `Note(kind)` | array<string>, string | a note kind's texts (`summary` or a qualified type or template; `""` is every note); `""` when none |
| block | `SetNote(kind, text)` | — | one note per kind, `<owner>.<kind>`; needs `structural` when it's new; the host stamps it at Apply |
| block | `Tagged(tag)`, `HasTag(tag)` | bool | a tag's key or name |
| block | `GetIndex()` | int | its position in the file |
| block | `Unresolved` | bool | its template isn't registered |
| block | `IsEquivalent(b)` | bool | exact equality, identity aside |
| block | `ReplaceEquivalent(b)` | — | points every link at `b` and removes this block; needs the whole document in scope, and `structural` |
| file | `Path` | string | the ACF's Work Space path (`""` for the scratch document) |
| file | `Blocks` | array<block> | every block, in document order |
| file | `SelectedBlocks` | array<block> | the captured scope's blocks in this file |
| file | `Block(id)` | block | fails the run when there is none |
| file | `Has(id)` | bool | |
| file | `NewBlock(type, id)` | block | a known type, a new id |
| file | `Remove(b)` | — | removes the block, its root entry and links to it |
| file | `GetDiagnostics()` | array<string> | the candidate's block-model problems, as `rule subject: message` |
| file | `GetScopeKind()` | string | `document` or `blocks`: what the run captured |
| file | `GetBlock(i)` | block | by position |

`walk(root, kind)` returns `array<block>` breadth-first from a block: `"tree"` follows the
links the registry marks as ownership (placement), `"allReferences"` every link, any other
string that link label; bounded by the run's walk budget, on `pw_core::traversal`, as `acf:walk`
is. Types are plugin data: nothing in the engine names a concept type.

With a literal field and a known block type (from `where this.Type == "t"` or inside
`if b.Type == "t"`), the compiler checks the accessor against the registry: an unknown name is
`script.unknown-field`, a value of the wrong type `script.field-type`, and `Get` has the field's
own type. Otherwise the same checks run at run time. `Field` and `SetField` stay the explicit JSON
form.

**`Is` classifies; `Type` narrows.** A block type tag promises no fields (ADR 0031), so `Is` never gives
a block a known type: another flat type can carry the same tag with different fields. A literal
`B.Type == "t"` does, and because `Type` is always the base type, it covers `t`'s templates, whose layout
is `t`'s. A literal naming a template is `script.type-is-template`: use `Is`. Only that test, `where this.Type
== "t"` and `file.NewBlock(t, id)` give a block a known type. `blockTypes` and link targets don't, since both
match by tag, so any other block is a plain `block`: its fields resolve at run time against its concrete
layout, and `B.x` has the type `json?`. Absence is null, while a stored JSON null is a present `json` value,
so `??` and `== null` act on absence only.

`B.Is(t)` on a block whose template isn't registered reads its base type's tags: they still hold, since a
template only adds. What the template would add is unknown, so a false answer may mean unknown, and
`B.Unresolved` says so.

### Direct fields and nullable values

**Owner decision, 2026-11-05.** Declared block fields use property syntax. Given a block handle
`myBlock`, a required string field `title`, an optional string field `label`, and an optional
boolean field `enabled`:

```pws
string title = myBlock.title
myBlock.title = "Updated"

string? label = myBlock.label
string displayLabel = myBlock.label ?? "Untitled"

if myBlock.Has("label") {
    print(myBlock.label)
}

if myBlock.Has("enabled") && myBlock.enabled == true {
    print("This block is enabled")
}

myBlock.label = null
```

`B.Name` stays
the block's display name, so a field called `name` is a separate member, read as `B.name`. Braced
`if condition { ... }` is accepted alongside the existing `if ... endif` spelling, with the
same condition and narrowing rules. Built-in names remain as documented (`block`, `print`).

Keep the explicit `Has`, `Get` and `Set` operations. Dot syntax is shorthand for the same
field operations, with identical typing, nullability, validation, authority and compiled bindings:

| Spelling | Equivalent operation |
|---|---|
| `B.label` | `B.Get("label")` |
| `B.label = value` | `B.Set("label", value)` |
| `B.Has("label")` | Explicit presence predicate; there is no implicit dot-condition equivalent |

In this accepted specification, no-index `Get(name)` reads the whole field and no-index
`Set(name, value)` replaces it, including a whole list. Optional reads return `T?`; this replaces
the current engine's missing-value failure for no-index `Get`, described in the table above.
An explicit indexed operation (`Get(name, i)`, `Set(name, value, i)`) accesses an element and
retains its bounds/missing-element checks; `i == Size` appends on an indexed list write.
The explicit typed `GetString`/`GetInt`/`GetFloat`/`GetBool` accessors remain strict operations.

- **Required and optional.** A required field exposes `T`; an optional field exposes `T?`.
  Fields should normally be declared required (`required: true`); choose optionality only
  when absence has a meaningful purpose, rather than making every field nullable.
  For `stringList`, `T` is `array<string>`: an absent list is null, a present empty list is
  empty. Null means absence, never `0`, `false`, `""` or the string `"null"`. The runtime
  invents no primitive default. A required field missing in an invalid record produces a
  diagnostic, not a default or a nullable result.
- **Use and fallback.** `null` can be assigned to a nullable type. Assigning or passing `T?`
  where `T` is required needs a presence check or `??`. `x ?? fallback` evaluates `x` once
  and evaluates the fallback only when `x` is null; the fallback must have a compatible type.
  `x == null` and `x != null` test absence and presence explicitly.
- **Presence and conditions.** `B.Has("field")` explicitly tests whether the field has a
  value on this block, not merely whether the type declares it. A value in the spill counts, wrong-kind
  or null included. An undeclared name on a plain block is simply false. A present empty string, zero,
  false or empty list returns true. `!= null` is also an explicit presence check for a typed
  nullable value. `??` supplies a fallback; it is not a field-existence operator. Conditions
  require `bool`; there is no implicit presence or truthiness conversion from `T?`, strings
  or numbers. An unguarded `if myBlock.enabled` is a type error when `enabled` is `bool?`.
  Use `if myBlock.Has("enabled")` for presence, or
  `if myBlock.Has("enabled") && myBlock.enabled == true` for present-and-true. The explicit
  fallback `if myBlock.enabled ?? false` also produces a boolean value condition.
- **Narrowing.** `B.Has("field")` with a literal name and `B.field != null` narrow the
  checked field from `T?` to `T` in the successful branch. A successful local-value null check
  does the same for that value. Short-circuit `&&` carries a left-hand presence check into its
  right-hand operand. A computed-name `Has` does not narrow an unrelated literal field.
  A repeated field read is narrowed only while the receiver and field remain unchanged;
  an assignment, possible
  aliasing write or call that could change them invalidates that knowledge. Capture a local
  value when it must stay narrowed across an edit or call.
- **Writes.** `B.field = value` checks the declared type; assigning `null` clears an optional
  field and is an error for a required field. Known violations are compile errors
  (`script.field-type`); unresolved ones fail at run time. Writes still go through the private
  candidate, budgets, scope checks, validation and admission. A compiled offset grants no
  additional write authority.
- **Resolution.** Dot access names a field, never a byte offset. A known block type resolves
  the field and its requiredness at compile time; an unknown name is `script.unknown-field`.
  With an unknown concrete type, resolution and type checks occur against the actual block
  at run time; an unknown field is an error, not an absent optional value. Existing named
  accessors remain available for computed names, open fields and names that conflict with
  built-in handle members. Built-in members keep their existing meaning; direct fields do
  not shadow them. Dot and literal-name `Get`/`Set` accesses share one resolution path;
  shorthand must not bypass checks or introduce different missing-value behavior.
- **Stored data outside its slot.** Nullability describes a declared field's absence. A value in
  a row's spill is never read as absent, so a binding checks the spill whenever the present bit is
  clear and the block has one. Two spilled values are valid and read as their field's kind: an
  integer in a `float` field reads as that `float`, and an `int` above `i64::MAX` is a valid record
  whose typed read fails with `script.int-range`, because `int` is a checked `i64`; `Field(name)`
  still returns it. Raw JSON nulls and wrong-kind values stay invalid: a typed read fails with
  `script.invalid-value`, and is never treated as missing. A declared `json` field may hold a JSON-null payload: that is
  a present `json` value, distinct from nullable absence. Explicit JSON access remains
  available for inspection.

Required fields are the normal choice; optional scalars are appropriate when absence is
meaningful. A related group with its own structure or lifecycle belongs in linked blocks
(for example `core.note` and the types tagged with it).
A template classifies an existing type; it does not add field slots. Optional inline fields
still reserve their row space; removing optional declarations alone does not remove the
current presence bitmap.

### Compiled field bindings

**The header, validation and refusal are built; offsets are not:** every field still resolves by name on a
draft ([known gaps](../roadmap.md#known-gaps)).

A binding depends on one thing: the [block type hash](acf-encoding.md#in-memory-adr-0030) it was
resolved against. Block types have no version number. Changing a type changes its hash, no other
type's change can reach it (ADR 0031), and a change a binding doesn't read costs a recompile and
nothing else.

The compiler has no file open, so it lays out the installed types in a pool of its own for the plugin
session, and resolves `(type id, block type hash, name)` to the full permanent member identity and a typed
binding: offset, kind and presence information. A name alone cannot map to one global offset. It finds
the handle with `find`, never `intern`, and compares it against the layout's
[name list](acf-encoding.md#in-memory-adr-0030); `Field(name)` does the same at runtime in the file
session's pool. A compiled script holds offsets and member identities, never a handle, so nothing about it
depends on a pool.

**A compiled script starts with what it needs.** Its header lists `(type id, block type hash)` for every
type its accesses depend on, `(function, signature hash)` for every registered function it calls, the
hash of its source, covering every `Scope Function` helper it compiles in so that changing a helper
recompiles its callers, and the format version. Compiled scripts are cached in the data folder's
`script-cache/`. The cache is only a cache: a missing or unreadable entry compiles again, and nothing
else is stored.

**Every script is validated when a plugin session starts**, as part of
[environment validation](plugins.md#environment-validation). The IDE compares every script's header
with its source and the installed types and functions, and recompiles each one that differs, so nothing is checked when a script
runs. A script that doesn't compile can't run: it is listed with why, or hidden with the
`hideInvalidScripts` preference. A script saved during a session is validated when it's saved. Skipping
plugin releases does not skip this, and a plugin-wide boolean is not the invalidation mechanism. The CLI
and MCP load one script per call, so a process validates only the script it runs.

**Frozen blocks are the one per-file result.** A frozen block keeps offsets the installed type doesn't
share, so a script whose header names a type frozen in a file doesn't run on that file:
`script.frozen-type` names the type, before any block is read. A file with no frozen blocks needs
nothing: every layout in it is an installed one.

**No read checks a hash.** A validated script stays good for the session, so a statically bound access is an
offset and nothing else. A polymorphic or computed-name access uses the hash as a key to find its
binding, not as a check: such accesses resolve
against the concrete layout and cache by its type id, block type hash and name/member, never by name or type
name alone. Offsets, presence locations, stride and arenas all come from that concrete layout;
only the common members sit at one offset on every type. Dynamic access to a frozen record resolves through
its recorded descriptor; installed layouts cannot be assumed to describe it.

The host continues to compute layouts. Because a binding keeps the hash it was compiled against, two
branches that changed a type differently can't share offsets, even in a process that has only ever
seen one of them. A block type hash
is not authorization and does not replace script source, function, capability or semantic
dependency checks. Compiler, VM and Lean support for hash bindings remain implementation work.

### Registered functions

A script calls the functions plugins register (ADR 0017) by their qualified name on a call
line: `json r = acf:info(Path)`. Arguments are positional in the declaration's order,
checked at compile time against its parameter types (`text`/`path`/`block` → `string`,
`int`, `bool`, `list` → `array<string>`); missing trailing optional ones are left out; the
result is `json`. A script may call **read** functions (`effects: read`, or `derive`: a read
that may also write local derived data, such as the fact catalogue). `intent`, which writes
influence proposals, comments and decisions, counts as a write: a script changes
documents through its handles and candidate, never through a function that writes on its own
(`script.write-function`). An Apply or Undo touching blocks a pending influence proposal anchors
is refused until the proposal is decided (ADR 0022 D10). A call is one VM step; its input and
output count against the job's `io_bytes` (64 MiB each way). The host supplies signatures and
calls through a trait; the CLI and agents call the same functions with `patchwork call`.

**Execution (ADR 0025 decision 5).** An action with `execute: true`, at any scope, may also call
`execute` functions; a plain `.pws` file and any other action get `script.write-function`. A
`Scope Function` compiles in its caller's job, so it has what its caller has. It grants no process,
file or network authority of its own.

- **Consent** is by a digest of the action's declaration (its `blockTypes`, `requires` and `limits`
  included) and the exact bytes of the script and every function source it loads, so changing a
  helper is undecided again (`script.execute-undecided`, `script.execute-denied`). It's the user's:
  `patchwork scripts allow <action>` with `PW_CALLER=user:<name>`, or the Scripts tab's button. An agent
  never decides; refusing needs nobody. Native code and programs keep their own admission.
- **The caller needs the capability too.** Consent says the action may run; the `execute` capability
  says this caller may start it, so an `edit` client of `patchwork mcp` can run ordinary scripts and
  can't start an allowed `execute` action (`capability.missing`). `Context::invocation` carries what a
  call may do through everything it starts, with its Cancel and deadline, and only ever narrows.
- **`blockTypes` are authority here.** Otherwise a discovery tag, at block scope they say what an
  `execute` action may run on: a selected block they don't cover refuses its document before anything
  runs (`script.execute-scope`). `All` is any block.
- **Unattended runs** have no user to ask. `patchwork.approvals.json`, beside the Work Space's
  definition, lists `{ action, sha256, approvedBy }`, and a headless host honours what's committed at
  `HEAD`: never the working file, so an uncommitted edit grants nothing, and no environment variable
  ever does. `patchwork scripts approve <action>` adds an entry for a person (`PW_CALLER=user:<name>`)
  to review and commit. It's only as strong as that review. A user's denial wins.
- **Limits of its own:** `execute` calls have their own budget, apart from `calls`, and an action's
  manifest may set it and the run's wall clock (`limits: { executeCalls, wallClockSeconds }`), bounded
  by the host's maxima.
- **Required work:** an action's `requires` (`[{ suite, roots }]`, `roots` being `primary` or a root's
  id) names what it must start. The runtime tracks only whether each was started for each root, from
  the `suite` and `root` a start function reports. A miss is `inconclusive`, whatever the script
  declared (`run.required-covered`), and the result's `missing` lists it.
- **Results are evidence.** An `execute` job has nothing to Apply: a change to its candidate is refused
  (`script.execute-edit`).
- **Preview** calls no `execute` function: `patchwork:script_preview` lists it with `skipped`, the
  calls after it with `conditional`, and can't end better than `inconclusive`. At block scope, each
  document's `reaches` lists what the selection would reach.
- **A failed `execute` call is a result:** `{ ok: false, error }`, so a gate can say what it couldn't
  run and a negative test can check the refusal. A failed read still stops its job.

**Handles.** A function may declare a `handle` role, which the engine tracks and nothing else: `start`
(its result's `handle` names something started), `wait` (blocks inside the host call on its `handle`
argument, since the VM has no way to suspend; it spends no steps, and its time isn't the job's) and
`expect` (waits, wanting its `outcome` argument). A wait's result says how the work stands in
`lifecycle`: only `terminal` closes the handle; `pending` and `cancelled` leave it open; anything else
is an error and leaves it open, so a missing answer never reads as a finished one. An `expect` counts
only on `terminal` with `matched: true`. A handle never waited for is `inconclusive`. Cancel reaches a blocked call through `DocView::cancel`: it kills the job's
workers and the call returns `cancelled`; a cancelled job's open handles then go to
`Functions::cancel_handles`. This is the seam `pw-run` fills: it registers `run:start`, `run:wait` and `run:expect` with these roles and
owns the workers ([cross-repo-testing](../design/cross-repo-testing.md) §3). `CallHandle` is an
`execute` function like any other.

During a run, a function reading the run's own document reads the **candidate**, never the saved
file (`Functions::call_on` gets a `DocView`: the document's path, the candidate and its **edit
generation**, bumped by every edit; a host function reading the file through `Context::acf` gets
that candidate). The view lives for one call only. Every call is recorded on the run's result as
a **read** (`reads`: function, generation, `complete`); an answer saying `truncated: true` or
`complete: false` is incomplete, and in v1 a change made in a run that read an incomplete answer
is refused (`script.incomplete-read`).

Further runtime design: [patchscript-acf-runtime](../design/patchscript-acf-runtime.md).
Direct fields, nullable values and hash-bound offset access above are accepted; the remaining
proposals, including islands as a run step, are not normative until accepted.

### Not carried over (yet)

`Resource` declarations (`script.resource-unsupported`), math values (vectors, quaternions,
transforms), Havok/skeleton handles, native helper effects, Jev calls. They are diagnosed, not
ignored.

### Runs

The scope is captured once when Run starts: the selected blocks of the open ACF, else the open
ACF, else every ACF of the Work Space's primary roots (the Concepts list); `Scope Run` runs once
on a scratch document. Source and arguments are validated first; an invalid run loads nothing.
`where` filters the capture: a block it leaves out is no job, and later edits can't change what
was captured. A `Scope Configure` script whose inputs aren't all given is refused headless, since
its form would fill them (`script.form-required`).

### Scopes are jobs

PatchScript is a batch language: a run covers a whole selection. **Which worker ran a job, and when,
doesn't change a run's result**, unless Cancel, a deadline or something outside the run intervenes. The
law (Nif Kit `script-scope-scheduling`, ADR 0025
decision 14):

| Scope | Scheduling |
|---|---|
| `Scope File` | Each captured file is a job with a private candidate, run concurrently |
| `Scope Block` | Each captured block is a job, concurrently where isolation is shown; otherwise in sequence, in captured order, on one candidate |
| `Scope Run` | One job |
| `Scope Function` | Runs inside its caller's job, and never schedules anything |
| `Scope Configure` | One handler; no job |

- **A job is private:** its own VM state, budgets and candidate. Statements, loops and calls stay
  sequential inside it.
- **Isolation is shown, never assumed** (`pw_script::access`). The compiler walks the whole program,
  called functions included. Block jobs hold `W(A) ∩ (R(B) ∪ W(B)) = ∅` when they write nothing, or
  write only `this` and read only `this` and call nothing, since a function reads the candidate. An
  alias, a parameter or a loop variable could be any block, so it counts as elsewhere. Unknown work
  runs in sequence, and the result's `schedule.sequentialBecause` says why.
- **No document per block.** An isolated job shares the captured document and copies the block it
  changes. Those changes compose once into one candidate, in captured order, and are validated once.
- **In sequence**, each job sees the ones before it, handles a job renames follow into later jobs,
  and a job that fails or panics is taken back out, so later jobs read as if it never ran.
- **A function declares what it shares** (`shares`: a port, a database, a file). `None` declares
  nothing. A script calling a function with no declaration, or one sharing a resource, runs all its
  jobs in sequence. A read in this process shares nothing; a `derive` shares the fact catalogue;
  a native function declares nothing until the ABI carries it.
- **Limits are reserved before work starts** (`Limits::run`): steps, calls, edit bytes and kept
  console bytes are divided by the number of jobs up front, so a job's budget is `min(its own, share)`
  and which job runs out can't depend on what finished first. Memory is charged for as long as each
  thing lives. What outlives a job (the captured document, its candidate, a block copy, kept messages
  and call records, emitted documents) is reserved in captured order before anything starts, and an
  item that doesn't fit is refused alone, `script.limit`. What a job holds only while it runs (VM
  storage, a rollback journal) is reserved at dispatch, and waits for room. Dispatch runs at most twice
  the workers past the oldest unfinished job.
- **Capture is a phase of the run:** `where` spends from the run's steps and calls, under its Cancel
  and wall clock, and the result's `schedule.capture` says what it spent. What it spends leaves less
  for the jobs. A run has a wall clock, an hour by default; a job, five minutes of its own time. A call in this
  process can't be interrupted, so its time is seen when it returns: a worker's deadline is `pw-run`'s.
- **Results come back in captured order**, each job's messages in statement order, with progress
  reporting finished and total only. A document keeps its first 200 lines; counts cover them all.
- **One job's failure stops only that job,** a panic included. A document with a failed, crashed or
  cancelled job publishes nothing, and its other jobs still run, so their findings are seen.
- **Workers:** `min(cores, 4)` by default, narrowed by `jobs`. One worker gives the same result.

### Admission

Each document's candidate is validated against the block model. A candidate must have no
block-model problem its document did not have, compared **by identity** (rule, subject, message,
with the run's renames applied), so trading one problem for another of the same rule is refused
(`script.invalid-candidate`).

**Write authority (S0).** A run holds either `AllBlocks` (a file run with no selection) or
`Selected(keys)`; an empty block selection stays empty (the host never widens it; callers that
mean every block say so). The candidate's whole delta is checked before it is offered for Apply
(`script.scope-violation`, refused, at most 50 listed):
- **scalar edits** (fields and name) of selected blocks are allowed by default;
- **structural edits** need the action's `structural: true` ([plugins](plugins.md); a plain
  `.pws` file: `patchwork:script_run`'s `structural`): adding blocks owned (directly or through
  other added blocks) by a selected block, removing or rekeying selected blocks, changing their
  links or type;
- a block removed and created again under its key is a **new** block, never the removed one;
- another block changes only as the consequence of an authorized removal or rekey (links to it
  dropped or renamed, and likewise in the roots); any other change to the roots needs
  `structural` and `AllBlocks`.

A changed document is **admitted** in **one step** through its `pw_store::mount::Mount`
(`Mount::admit`: the revision it was read at must be current, frozen blocks unchanged, the
graph rules checked on the final candidate, then published as one revision) and saved with the
two-phase save (the file on disk must still be the one read), all or nothing per document; a
refused run (`refused` on the result) is never admitted. A commit returns a **receipt**: the exact
bytes it replaced and wrote, read inside the save's lock, which Undo checks against. Nothing rereads
the file to find out what it wrote. Documents apply in captured order, and the
check of Cancel before each commit is the one linearization point: a document committed before it's
seen stays committed and undoable, and a later one isn't touched. The desktop asks before applying
(Apply / Discard), and Undo restores a document's prior bytes while the file is unchanged since.
A desktop run happens off the UI thread, and a window holds one run's results for Apply at a time;
Cancel stops dispatch and running jobs at their next VM step, and nothing unfinished is offered. Block Details' Scripts subtab lists actions tagged for
the block's type (`All` alone never does); its Run captures exactly that block, and a stale target
refuses rather than falling back. A preview names each changed block's before and after, bounded.

A `Scope Run` script's documents leave by `emit(this, name)`: validated, at most 16 and 64 MiB,
kept in the data folder's `outputs/` under a name nothing else took. An output never replaces a file.
Outputs that can't be kept make the run `crashed`, with those already saved still named. A run takes
at most 10,000 files, and more is refused before anything starts (`script.too-many-files`): a bound
never narrows what `passed` covers.

### Console and outcome

| Statement | Effect |
|---|---|
| `print`, `report` | Information |
| `warn(message)` | A warning. Doesn't affect the outcome |
| `error(message)` | An error, and the job carries on. The outcome can't be `passed` |
| `fail(message)` | An error, and the job stops |
| `pass()` | The job's verdict: what it set out to establish holds |

A message has a severity, its text, its source line and its job. Runtime errors say their line too.
**Counts aren't subject to the line cap:** a dropped line never drops an error. A job writes at most
10,000 lines, 16 KiB each, 1 MiB in all; past that it stops with `script.limit`.

One outcome, set from facts, never from text:

| Outcome | When | Exit |
|---|---|---|
| `passed` | Every job finished, declared `pass()`, reported no error and waited for every handle, and the run started all it requires | 0 |
| `failed` | A job reported an error or called `fail`, or a candidate was refused | 1 |
| `inconclusive` | A job finished with no verdict or left a handle unwaited, a required suite wasn't started, or nothing ran | 1 |
| `crashed` | The VM, a budget or the host stopped a job | 1 |
| `cancelled` | It was cancelled | 1 |

Jobs merge to the worst of these, so a run passes only if every job does, and a run with no job
doesn't pass. `inconclusive` publishes its candidate, since the work finished; only the verdict is
missing. `patchwork:script_run` fails with `script.outcome` on anything but `passed`, the run's
whole result in the failure's `result`, so the CLI exits nonzero and nothing reads text. Whether
documents were applied is reported apart from the verdict: `applied` counts them, each document says
so, and the failure's message names both, so `applied: 1, outcome: inconclusive` can't be misread as
a change that didn't land. Each run is
a console session ([console](console.md)), so `console:read` gives an agent its messages.

### Events

A plugin's `scripts` component may declare `handlers` for events (ADR 0017,
[master-registry](../design/master-registry.md) §4b): `{ event, function, priority, filters }`. An
event is declared before it's dispatched (`Registrar::event`); `patchwork:events` lists them. A
handler is a `Scope Function`, whose inputs take the event's parameters by name, or a registered
function, which must be a read: another is refused at load, and the call would be too, since handlers
run with the navigation capability only. Dispatch calls the matching handlers, highest priority first,
each within 100,000 steps and two seconds. A handler keeps its console: its result carries its
messages and counts. One that fails or reported an error is reported and the others run, and only one
that didn't can stop the dispatch, by returning `true`. Dispatches nest at most four deep, and a nested
one spends the same call's 1,000,000 handler steps and deadline, under its Cancel, rather than
starting another allowance. A script handler runs on a scratch document: it reads, and changes
nothing. The core's first events
are `core:selection.changed` and `core:script.finished`, dispatched on the UI thread.

### Storage and forms

Saved copies (Edit copy) live in the data folder's `scripts/` as `<uuid>.pws` with
`<uuid>.form.html` beside, and `<uuid>.json` metadata (title, origin, content hash); replacing
one needs the hash it was read with. Forms bind inputs with `data-pw-input` (`data-pw-field`,
`data-pw-entry`, `data-pw-bit`, `data-pw-min-items`, `data-pw-max-items`), lists render as a
`data-pw-list` placeholder, and author classes render as `pw-sf-*`; otherwise Nif Kit's
allowlist and limits apply unchanged (Nif Kit
`docs/contracts/shared-form-controls.md#script-html-forms`).

### Configure handlers

`Scope Configure` binds `Files: array<FileInfo>` with `name`, `ref` (a Work Space path, or
`sel:<path>` for a selected file), `kind` (`acf` or `unknown`), `blocks` (the block count; 0
when not read) and `selected`. `set` and `choices` work as in Nif Script; the handler runs on
a scratch document with a 100,000-step limit and changes nothing.

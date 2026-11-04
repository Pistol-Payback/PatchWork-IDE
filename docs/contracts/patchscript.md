# Contract: PatchScript (`.pws`)

Normative for `sys.script` (`crates/pw-script`, built; the first scripts plugin is
`patchwork-default-scripts` in the plugins repository). PatchScript is Nif Script
(Nif Kit `docs/specs/builtin-scripts.md`, syntax revision 2) over ACF block trees: NIF blocks
become ACF blocks whose types are plugin data. Grammar, typing and VM rules carry over unchanged
unless listed here.

## Carried over from Nif Script

- One `Scope <Kind> [where <cond>] … end` per file, optional `Scope Configure` before it.
- Headers: `Name "…"`, `Struct … endstruct`, `Input <type> X = default`.
- Types: `int` (checked i64), `float`, `bool`, `string`, `json`, `array<T>`, structs, handles.
- Control flow: `if/else/endif`, `For (T x : coll) … loop`; `//` comments; no recursion.
- Edits run against an isolated **candidate** and are admitted only if the base revision is
  still current (maps directly onto `workspace.optimistic-concurrency`).
- Bounded execution: step, call, storage, walk, report and edit budgets.
- `report()` and `print()` for output; an optional sibling `*.form.html` binds inputs with
  `data-pw-input`.

## Changes for ACF block trees

| Nif Script | PatchScript |
|---|---|
| `Scope Block` / `File` / `Run` / `Function` | same; `Scope Block where this.Is("architecture.system")` replaces per-type scopes |
| NIF handles (`block`, `file`, skeleton, clip, …) | `block` and `file` only; types are plugin data: `this.Type`, `this.Is("code.callable")` (subtype-aware) |
| `walk(root, "sceneChildren" \| "allReferences")` | `walk(root, "tree" \| "allReferences" \| <link label>)`; `tree` follows forward links, the ones the Concept Tree is built from |
| typed NIF field access, `rawJSON` | `Field(name)` (`json`), `SetField(name, value)`, link members, `Rename(id)` ([Handles](#handles-blocks-and-files-over-a-candidate)) |
| engine commands | registered functions (ADR 0017), read-only, by qualified name |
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
(plugins' `scripts` components and saved copies). It depends on `pw-core` only; the host
supplies registered functions through a trait.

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
| block | `Is(t)` | bool | subtype-aware, through the registry's ancestry |
| block | `Field(name)` | json | `null` when absent |
| block | `SetField(name, value)` | — | value: any scalar, array or `json`; `null` removes it |
| block | `GetLinkFields()` | array<string> | link labels present on the block |
| block | `GetLinks(label)` | array<block> | targets in this ACF (qualified mounts are skipped) |
| block | `SetLinks(label, blocks)` | — | replaces the label's targets |
| block | `AddLink(label, b)` | — | appends unless present |
| block | `Incoming(label)` | array<block> | blocks linking here with `label` (`""`: any label) |
| block | `Rename(id)` | — | changes the id and every link to it in this ACF |
| file | `Path` | string | the ACF's Work Space path (`""` for the scratch document) |
| file | `Blocks` | array<block> | every block, in document order |
| file | `SelectedBlocks` | array<block> | the captured scope's blocks in this file |
| file | `Block(id)` | block | fails the run when there is none |
| file | `Has(id)` | bool | |
| file | `NewBlock(type, id)` | block | a known type, a new id |
| file | `Remove(b)` | — | removes the block, its root entry and links to it |

`walk(root, kind)` returns `array<block>` breadth-first from a block: `"tree"` follows the
links the registry marks as ownership (placement), `"allReferences"` every link, any other
string that link label; bounded by the run's walk budget. Types are plugin data: nothing in
the engine names a concept type.

### Registered functions

A script calls the functions plugins register (ADR 0017) by their qualified name on a call
line: `json r = acf:info(Path)`. Arguments are positional in the declaration's order,
checked at compile time against its parameter types (`text`/`path`/`block` → `string`,
`int`, `bool`, `list` → `array<string>`); missing trailing optional ones are left out; the
result is `json`. Only **read** functions may be called (`effects: read`, or `derive`: a read
that may also write local derived data, such as the fact catalogue; `intent`, which writes
influence proposals, comments and decisions, counts as a write): a script changes
documents through its handles and candidate, never through a function that writes on its own
(`script.write-function`). An Apply or Undo touching blocks a pending influence proposal anchors
is refused until the proposal is decided (ADR 0022 D10). A call is one VM step; its time and output size count against the
run's budgets. The host supplies signatures and calls through a trait; the CLI and agents call
the same functions with `patchwork call`.

During a run, a function reading the run's own document reads the **candidate**, never the saved
file (`Functions::call_on` gets a `DocView`: the document's path, the candidate and its **edit
generation**, bumped by every edit; a host function reading the file through `Context::acf` gets
that candidate). The view lives for one call only. Every call is recorded on the run's result as
a **read** (`reads`: function, generation, `complete`); an answer saying `truncated: true` or
`complete: false` is incomplete, and in v1 a change made in a run that read an incomplete answer
is refused (`script.incomplete-read`).

Proposed next (not normative until accepted): [patchscript-acf-runtime](../design/patchscript-acf-runtime.md)
— indexed, registry-typed field accessors (`Has`, `Size`, `TypeOf`, `Get`, `Set`, …) and
islands as a run step.

### Not carried over (yet)

`Resource` declarations (`script.resource-unsupported`), math values (vectors, quaternions,
transforms), Havok/skeleton handles, native helper effects, Jev calls. They are diagnosed, not
ignored.

### Runs

The scope is captured once when Run starts: the selected blocks of the open ACF, else the open
ACF, else every ACF of the Work Space's primary roots (the Concepts list); `Scope Run` runs once
on a scratch document. Source and arguments are validated first; an invalid run loads nothing.
Each document runs as one candidate and is validated against the block model; documents run one
at a time, a failure is reported and the run continues. A candidate must have no block-model
problem its document did not have, compared **by identity** (rule, subject, message, with the
run's renames applied), so trading one problem for another of the same rule is refused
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
refused run (`refused` on the result) is never admitted. The desktop asks before applying
(Apply / Discard), and Undo restores a document's
prior bytes while the file is unchanged since. Each document lists at most 200
`print`/`report` lines. Output goes to the console. One run at a time; Cancel stops at the next
VM step and admits nothing further.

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

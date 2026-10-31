# Contract: PatchScript (`.pws`)

Normative for `sys.script` (`crates/pw-script`, planned). PatchScript is Nif Script
(Nif Kit `docs/specs/builtin-scripts.md`, syntax revision 2) with NIF block types replaced
by code block kinds. Grammar, typing and VM rules carry over unchanged unless listed here.

## Carried over from Nif Script

- One `Scope <Kind> [where <cond>] … end` per file, optional `Scope Configure` before it.
- Headers: `Name "…"`, `Input <type> X = default`, `Resource <type> X = Input`.
- Types: `int` (checked i64), `float`, `bool`, `string`, `json`, `array<T>`, structs, block handles.
- Control flow: `if/else/endif`, `For (T x : coll) … loop`; `//` comments; no implicit recursion.
- Edits run against an isolated **candidate revision** and are admitted only if the base
  revision is still current (maps directly onto `workspace.optimistic-concurrency`).
- Bounded execution: step, allocation and walk budgets.
- `report()` and `print()` for output; optional sibling `*.form.html` with `data-pw-input`.

## Changes for code

| Nif Script | PatchScript |
|---|---|
| `Scope Block` / `File` / `Run` / `Function` | same; `Scope Block where this.Is("architecture.system")` replaces per-kind scopes |
| handle type `block` | `block` only; types are plugin data: `this.Type`, `this.Is("code.function")` (subtype-aware) |
| `walk(root, "sceneChildren" \| "allReferences")` | `walk(root, "tree" \| "allReferences" \| <link kind>...)` |
| `Entry.GetLinkFields()/GetLinks()/SetLinks()` | same, against the plugin-built registry |
| edit transform fields | `Rename()`, `MoveTo(system)`, `Source` (read-only text), `Patch(span, text)` |
| — | `this.Incoming(label)` (derived incoming edges), `AddLink(label, block)` |
| — | `impact(handle, depth)` returns the impact report as `json` |

## Examples

```pws
// Report Stitches this System calls that were derived but never declared.
Name "Undeclared stitches"
Scope Block where this.Is("architecture.system")
    For (block S : this.Incoming("caller"))
        if !S.Field("declared")
            report(S.Name + " is called by " + this.Name)
        endif
    loop
end
```

```pws
// Make every source file under a path a member of a System.
Name "Claim modules"
Input string Prefix = "crates/pw-store/"
Input block Target = "sys.workspace"
Scope Block where this.Is("code.source-file") && startsWith(this.Path, Prefix)
    Target.AddLink("members", this)
end
```

The `.pws` grammar is a superset-by-substitution of `.nks`; a port of Nif Kit's
`script_parser.rs` / `script_compiler.rs` / `scripts.rs` is the intended starting point.

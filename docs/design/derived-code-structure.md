# Derived code structure

**Status: design for [ADR 0024](../decisions/0024-code-structure-is-derived.md), accepted direction
(owner, 2026-11-04). Steps 2 to 4 are built; steps 1 and 5 aren't.** How the ACF comes to hold the code as blocks, with people and agents
writing only what the code can't say.

## The layers

| Layer | Comes from | Examples | Lives in |
|---|---|---|---|
| Code structure | Derived by the language plugin | Struct, trait, impl, function | Fact segments |
| Endpoint | Derived: a function another System calls | Label on a function block | Fact segments |
| Stitch | Authored: these two Systems may connect | `sys.ui` may use `sys.core` | The ACF |
| System, Group | Authored: how the code is divided | `sys.core`, its claimed paths | The ACF |
| Intent on code | Authored, attached by identity | Contract, policy, note, tag | The ACF |

## Why the Stitch stays authored

If every crossing is derived, nothing can be wrong: a new one simply appears. Something must state what's
allowed, and the System graph is that statement. `check` becomes one comparison:

```text
derived crossings  -  Stitches  =  violations
Stitches  -  derived crossings  =  unused (reported)
```

On today's code that gives one violation, `sys.ui` to `sys.render`, and 4 unused Stitches between
workspace Systems.

Per-function allow-lists, which authored Endpoints gave, are lost. Where a function's use matters, intent
attaches to it (below). Whether a Stitch needs more than that is open in ADR 0024.

## Templates

A template reuses an existing type's layout, and supplies registry-resolved presentation and classification for an existing block type. The ACF
retains its base type and template identity. Missing presentation falls back gracefully; missing semantics
remain explicitly unresolved.

Any plugin can create one from the registry: an existing type, plus tags and label overrides.

```json
{ "id": "struct", "number": 3, "base": "code.entity", "label": "Struct",
  "tags": ["code.container", "rust.value-type"] }
```

**The test.** A template can only set tags and labels on what its base already has. Adding a field or a link
slot means a real type. Link slots count as structure: `code.impl`'s `forType` and `implements` make it a
type unless they move to a shared base.

**A difference that changes behaviour** declares a role or constraint. A label alone means nothing to a check,
so CLI, MCP and scripts read the same meaning render plugins do. Render plugins interpret it, but don't own
it.

**Storage.** A block keeps two things and copies nothing else:

```json
{ "id": "…", "type": "code.symbol", "template": "rust.struct" }
```

- `type` is always the base, because a block naming only its template couldn't say what it is once the template
  is gone.
- Labels and tags come from the registry at runtime, so a changed label needs no rewrite and makes no merge
  conflict.
- A template has a permanent number in its plugin's ledger, so a binary ACF can record it. Facts carry that
  number, not a link, because a tag link on every fact would cost more than the shape saves.

**When a template is missing.**

| | Behaviour |
|---|---|
| Presentation | Falls back to the base type |
| Classification | Unresolved: never read as the base type, and never "not a struct" |
| The stored block | Keeps its base type and template identity; a save mustn't drop them |

An unregistered template can't say whether it carried semantics, so every missing template counts as
unresolved classification. `check` lists them with their counts.

## Rust's primitives

The Rust plugin registers these. A shared callable shape sits under function and method, so they and the code
plugin's types need one base. `kind` on `code.entity` already carries most of this, and the first step is
giving that vocabulary a registered home.

| Primitive | Likely form |
|---|---|
| Function, method | Template on the shared callable shape |
| Struct, enum, union, type alias | Template on a symbol shape |
| Trait | Template; needs `members` |
| Impl | Type: `forType` and `implements` are structure |
| Field, constant, static | Template on a symbol shape |
| Module, crate | Existing `code.*` shapes |

The list is a proposal. The test above decides each one.

**Decided (built).** The table above was the proposal; applying the test changed it:

| Primitive | Form | Why |
|---|---|---|
| Module, crate | Templates on `code.entity`, not `code.module` | A fact must be a predicate, and those shapes weren't; they added links no fact fills, so they're retired |
| Struct, enum, union, alias, variant, field, const, static, associated const and type | Templates on `code.entity` | Their differences are classification. A field's type and a type's generics are its `signature`, which every entity has |
| Trait | Template on `code.entity` | `members` doesn't need a slot: each member names its trait as `parent`, the field that also gives fields their type and methods their impl |
| Function, method, associated function, trait method (required, provided), trait impl method, test, proc macro, foreign function, closure | Templates on `code.callable` | That's a real type: `receiver` and `qualifiers` are structure only callables have |
| Impl (inherent, trait, negative) | Templates on `code.impl` | `forType` and `implements` are structure. They're fields, not links: an authored or fact block can't link to a fact, whose key doesn't survive an edit |
| Re-export, glob re-export | Templates on `code.reexport` | `target` is structure, and following it is machine-checked behaviour |
| Generic, lifetime and const parameters | Templates on `code.entity`, and in the owner's `signature` | They matter to facades and to reading a bound |
| Item-position macro call, extern block, extern crate | Templates on `code.entity` | Each is a place something can be hidden; `rust.unknown-expansion` says so |
| Package | `code.unit`, as it was | Language-neutral: no template |
| Reference | `code.reference`, as it was | Its `kind` vocabulary could be templates too; its shape is step 1's |

`code.symbol`, `package`, `module`, `source-file`, `function`, `type`, `interface`, `field`, `constant` and
`test` are retired: authored blocks don't state code structure, and nothing used them. `flow.*` now targets
`code.callable`. `code.entity` loses `kind`, since the template says it, and its key becomes the template plus
`file`, `startByte` and `path`.

A `code.part` entity (field, variant, parameter, closure, crate root, macro call) is in the facts, and no
path resolves to it: a field and a method can share a name, and references resolve to items. It's addressed by
its own path form: `Type.name`, `Type.0`, `Item::<T>`, `f::{closure#0}`.

## Derived Endpoints

A function block is an Endpoint when a reference from another System reaches it. It's a derived label, so it
needs no block of its own: `Workspace::primary` is an Endpoint because `sys.ui` calls it.

- **Direction** comes from the observed call, as it does per Endpoint today.
- **`architecture:context`** lists a System's Endpoints from facts, not links.
- **Islands** take a policy by symbol: `<stitch>@<caller>[#<symbol>]`.

## Intent attached by identity

A contract, policy, note or tag on a function names it by `symbol`. It's stored in the ACF, because the fact can
be re-cut at any time. At each generation, the binding resolves to `unique`, `ambiguous`, `incomplete` or `lost`,
as a claim's does (ADR 0021 decision 3). A rename leaves it `lost` with candidates, and it's never moved
silently.

Authored to fact is not a link between blocks. A fact's logical key includes `startByte`, so inserting a line
earlier in a file changes it. A key that survives compaction doesn't survive an edit, and `symbol` is the
durable half.

## Tiers

| Tier | Sees | Derived Endpoints |
|---|---|---|
| `syntax` | Paths and free functions | Incomplete: says so |
| `semantic` | Methods, by `rust-analyzer scip` | Complete, within its stated unknowns |

Publishing the semantic tier needs a column on `code.reference`, so an occurrence can be matched to its
reference, and a layer through the fact catalogue. See [language-packs](language-packs.md).

## Order

1. **Publish the semantic tier as facts**, with the column. Agents get method callers here, before any block
   model change.
2. **Make the Rust pack a plugin.** Templates are a plugin's to register. Built.
3. **Add templates**, with their storage, fallback and `check` listing. Built.
4. **Register Rust's primitives** and map facts onto them. Built.
5. **Derive Endpoints.** `check` compares crossings with Stitches, and the authored Endpoints, their baseline
   and `stitch.endpoint-missing` go.

Each step leaves the system working. Step 5 is the only one that removes anything.

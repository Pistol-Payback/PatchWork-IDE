# Rust language pack

A plugin ([plugins](../../docs/contracts/plugins.md)): a block type pack, `blocks.json`, holding Rust's
primitives as templates ([ADR 0024](../../docs/decisions/0024-code-structure-is-derived.md)), and a
`languagePack` program, `bin/pw-pack-rust`, which PatchWork runs as a child process over the pack protocol
once you allow its exact bytes:

```bash
cargo build --release --locked -p pw-pack-rust
patchwork plugins allow rust
```

The program goes in this folder's `bin/`. `scripts/check.ps1` and `check.sh` do this for the gate's own
store, and the Rebuild does it for a test copy.

## What Rust maps to

Every item is a `code.entity` fact, or a subtype, naming a template. The test for a template: it only sets
tags and labels on what its base already has. A difference in fields or link slots is a real type, and
`patchwork-code` owns those, since no other language would want a different shape:

| Shape | Adds | Templates |
|---|---|---|
| `code.entity` | | `crate`, `mod`, `struct`, `enum`, `union`, `type-alias`, `trait`, `variant`, `field`, `const`, `static`, `assoc-const`, `assoc-type`, `macro`, `macro-call`, `extern-crate`, `foreign-mod`, `foreign-static`, `foreign-type`, `type-param`, `lifetime-param`, `const-param` |
| `code.callable` | `receiver`, `qualifiers` | `fn`, `method`, `assoc-fn`, `impl-method`, `required-method`, `provided-method`, `test`, `closure`, `foreign-fn`, `proc-macro` |
| `code.impl` | `forType`, `implements` | `impl`, `trait-impl`, `negative-impl` |
| `code.reexport` | `target` | `reexport`, `glob-reexport` |

- A package is a `code.unit`, and a reference a `code.reference`: both are language-neutral, and neither
  gets a template.
- A trait's `members` aren't a link: each trait item, like each field, variant and method, names what it's
  written in as `parent`. A trait is a template because of that.
- Generics and lifetimes are in `signature`, and each parameter is an entity under its item: `Item::<T>`,
  `Item::<'a>`.
- `#[derive]`, `#[cfg]` and other attributes that change what an item means are in `attrs`, as written.

## Tags

A tag means something to a check, so CLI, MCP, scripts and render plugins all read the same one. The `code.*`
tags are the pack protocol's classes, which the host reads without knowing Rust
([language-packs](../../docs/design/language-packs.md)); `code.part` marks structure under an item, which no
path, selector or impact report resolves to. `rust.*` tags are this plugin's.

Run `patchwork call patchwork:templates` for what a Work Space holds of each. Every construct the parser sees is
mapped or reported: [QUALIFICATION.md](QUALIFICATION.md) shows which, and `cut::DECLARATIONS` is the table,
held to the grammar by a test.

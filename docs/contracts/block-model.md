# Contract: Block model

Normative. Rust: `crates/pw-core/src/registry.rs` (types), `document.rs` (instances),
`core-blocks.json` (built-in types). Schemas: `schemas/block-pack.schema.json`,
`schemas/acf.schema.json`. CLI: `patchwork blocks [type]`, `patchwork validate <doc>`.

PatchWork is Nif Kit's block graph (`nif-core`: blocks, typed link fields with
`Role`/`DeletePolicy`, derived incoming edges, `graph.rs` projection, `traversal.rs` bounded
walks) with one change: **block types are data, not code.** Nif Kit's 57 NIF kinds are a
static table; PatchWork's types are declared by plugins in *block type packs*, so users and agents
can map any concept — code, architecture, control flow, statistics, distributed systems,
business processes — into a block tree.

## Principle: mapping is open

How a repository is mapped into blocks is left to the people and agents working on it and to
the repository's context. PatchWork guarantees a *foundation*, not a taxonomy:

1. **Abstract blocks always work.** `core.abstract` can be instantiated directly with any
   fields and `children`/`references` links to any block. A concept nobody has modelled yet
   is never blocked on writing a plugin.
2. **Promote when it repeats.** Once a concept recurs, declare a type for it in a plugin
   (`extends` the closest existing type) and get field validation, typed links and UI.
3. **Extend, don't fork.** Provider- or language-specific types extend the default plugins'
   types (`aws.lambda` extends `distributed.function`), so walks, scripts and impact rules
   written against the general type keep working.

## Built-in types (`core.*`)

| Type | Purpose |
|---|---|
| `core.abstract` | Root of the type hierarchy; open fields; `children` (forward, owned), `references` (back). |
| `core.note`, `core.summary`, `core.intent`, `core.reason` | Context on a block, owned through its `notes` link (`core.abstract`): `text` (at most 4 KiB), `status`, `basis`, and `author`, `created`, `updated` set by the host, never the caller (RFC 3339 in UTC). `edit: direct`, with their owning link. `check` never interprets a note's text. A plugin adds its own kinds by extending `core.note`, and says how they read ([Presentation](#presentation)). |
| `core.tag` | A label a repository declares in its ACF (`description`, `color` as `#rgb` or `#rrggbb`, `root`, `lifecycle`), applied by a block's `tags` link (`core.abstract`, a direct reference link). PatchWork ships none and names none in code; `acf:tags` lists what an ACF registers. It describes; it never places or owns. Notes and tags are rows on their block, never graph nodes. |
| Tag roles | `lifecycle: planned` on a tag means blocks carrying it aren't built yet, so their code isn't expected, **whatever the tag is called**: the role decides, never the name. `check` lists each role-bearing tag and how many blocks it suppresses. Because such a tag changes checks and islands, applying it, or changing a shared tag's role, is an influence, not a direct edit. `deprecated` and `legacy` roles are specified in §14b and stay deferred. |
| `core.workspace` | A Work Space: the folder roots and repositories from anywhere on disk worked on as one (Nif Kit Work Spaces); owns its `roots`, lists its `groups`, owns the `stitches` between repositories. A **view type** (ADR 0018 amendment 1): the Work Space view is built in memory from `patchwork.workspace.json` with `core.group`, `core.root`, `core.repo` and `core.acf`; the Stitches ACF the definition names has a `core.workspace` root linking only `stitches`. |
| `core.root` | A folder in the Work Space: `path`, `role` (`primary` / `reference`), `exclude`; its own ACFs (`architecture` → `core.acf`). |
| `core.repo` | A repository: extends `core.root` with `vcs` and `remote`. |
| `core.group` | Placement only, for any block (`includes`); owns nothing. |
| `core.acf` | A reference to another ACF, loaded lazily (`path`, `format`: `acf` or `reference-manifest`). |
| `core.folder`, `core.file` | Physical structure under a root; a file's identity is `sha256` + `byteLength`. |

Everything else ships in plugins — see [plugins](plugins.md) for the defaults.

## Derived and authored

**Accepted direction (ADR 0024); templates and Rust's primitives are built, derived Endpoints aren't.** What
the code states is derived by language plugins into blocks, and authored blocks hold only intent: Systems,
Stitches, contracts, notes and tags. A new block type is justified only by a difference in structure or
machine-checked behaviour ([derived-code-structure](../design/derived-code-structure.md)).

### Templates

A **template** supplies registry-resolved presentation and classification for an existing block type. The ACF
retains its base type and template identity. Missing presentation falls back gracefully; missing semantics
remain explicitly unresolved. Any plugin declares them in its block type pack:

```json
{ "namespace": "rust", "templates": [
  { "id": "struct", "number": 3, "base": "code.entity", "label": "Struct",
    "tags": ["code.container", "rust.value-type"], "labels": { "signature": "Definition" } }] }
```

- `id` is qualified like a type's (`rust.struct`) and shares its namespace with the pack's types. `base` is a
  registered type of any pack; a block of it or a subtype can name the template.
- `label` replaces the type's title wherever a block is shown (`Registry::label`). `labels` override members
  the base already has. `tags` are what it means to a check: CLI, MCP, scripts and render plugins read the same
  ones (`Registry::classification`), and a render plugin never owns them. A tag is a string, not a `core.tag`.
- **The test:** a template sets tags and labels on what its base has. A new field or link slot is a real type.
- **Storage:** a block holds `type`, always the base, and `template`, its id. Labels and tags are read at
  runtime and never copied, so a changed label rewrites nothing. In a binary ACF a block names an entry of the
  template table, one small number however many blocks use it ([acf-encoding](acf-encoding.md)).

| When a template isn't registered | |
|---|---|
| Presentation | The base type's title |
| Classification | `Unresolved`: never read as the base type, and never "not a struct". Every missing template counts, since one that's gone can't say whether it carried semantics |
| The stored block | Keeps its type and template through every read and save, binary included |
| `check` | `unresolvedTemplates` lists them with counts, the claims file's and the facts' together. Not a violation |

### Presentation

How a block reads comes from the registry and from nothing else: `pw_core::present` is the one answer the render
plugins, `acf:get` (`presentation`), the CLI, MCP and scripts all read, so a render plugin owns drawing and never
meaning (ADR 0024). Nothing in it names a plugin's type.

- `show` on a **note kind** says how the kind reads on its block; inherited, a subtype may declare its own, and with
  none it's `row`.

| `show` | Reads | Built-in or shipped |
|---|---|---|
| `glance` | First, at the top of its block; its text is the block's tooltip and what a hovered node says | `core.summary`, `core.intent`, `core.reason` |
| `work` | Open work: counted on its block and once on everything holding that block through forward links | `architecture.todo` |
| `pointer` | Points elsewhere: what it opens is the row | `architecture.spec` |
| `row` | Listed on its block | `core.note`, `architecture.assessment` |

- `present` on a **field** says how it reads on a note's row: `text` (what the row says), `chip` (a short state),
  `locators` (selectors of where to look: `root:path#item`, `path#item`, `rust:path`), `doc` (a document it opens,
  `root:path#anchor` or `path#anchor`), `hidden` (bookkeeping, only in the note's own details). A field with none shows
  as a labelled line, so a kind that declares nothing still says everything it holds.
- Neither is part of the effective descriptor: both are presentation, not interpretation.
- **Tags:** a role (`lifecycle`) reads apart from a plain tag, because it changes what checks do; a template's tags are
  classification and read apart from both. A tag's `color` that isn't `#rgb` or `#rrggbb` shows no colour.
- **Open work** is `Presenter::open` (on the block) and `open_within` (on it and what it holds). Lifting it is bounded
  (`MAX_LIFT`), and past the bound `Presenter::cut` says the counts are a lower bound.

## Block type packs

A **block type pack** is a set of block type definitions (types, their fields and links, with
their permanent numbers): a plugin's `blocks` component, or the **built-in block type pack**
(`core-blocks.json`, compiled into `pw-core` and always loaded, even with no plugins). Say
"block type pack", never just "pack" or "core pack": language packs are something else.

```json
{ "namespace": "architecture",
  "types": [{ "id": "endpoint", "title": "Endpoint", "extends": "core.abstract",
    "fields": [{ "name": "symbol", "type": "string" }],
    "links": [{ "label": "implementation", "kind": "reference", "targets": ["core.abstract"],
                "role": "back", "delete": "back", "cardinality": "one" }] }] }
```

- Type ids are qualified `<namespace>.<id>`; `extends` defaults to `core.abstract`.
- Fields: `string | int | float | bool | stringList | json`, optional `required`, optional
  `role` — what the code system reads the field as (phase C6 of
  [ide-canvas-and-acf-plugin](../design/ide-canvas-and-acf-plugin.md)): `code` (globs of code
  the block claims, `stringList`), `symbol` (the code symbol it names, `string`), `packages`
  (ecosystem packages outside the Work Space it stands for, `stringList`), `lifecycle`
  (`string`; `planned`: not built yet), `contracts` (contract ids, `stringList`). Core code
  finds these by role (`Registry::field_for`, `role_value`, `planned`), never by field name;
  crossings likewise by their links' `crossing` role. One field per role per type
  (`type.field-role-unique`), of the role's type (`field.role-type`).
  Fields and links are inherited. `openFields` accepts undeclared fields (not inherited).
- Link fields (Nif Kit `LinkField`): `label`; `kind` (edge class for UI/walks: `child`,
  `stitch`, `call`, `reference`, `controlFlow`, `dataFlow`, or any plugin-defined string);
  `targets` (a target may be any subtype); `role` (`forward` builds the tree, `back` is
  navigational); `delete` (`owned` deletes the target with the source, `back` drops the link);
  `cardinality` (`one | many`, default `many`); `required` (every block of the type sets it).
- **Placement and ownership are separate facts** (ADR 0014). Forward links *place* a block in
  the tree: what a person sees. Ownership is what scope, isolation, Runs and delete read: what
  an agent reads. A block is owned through its type's **owner slot** (`owner: true` on a `back`
  link of cardinality `one`, Nif Skope's `Ptr`: e.g. a System's `owner`), or through an `owned`
  forward link (e.g. a System's `endpoints`, which places and owns at once). A link that only
  places (`subsystems`, a Group's `includes`) owns nothing. Rust reads ownership through
  `pw_core::acf::ownerships` / `owners` only.
- `distinctLinks`: groups of `one` links whose targets must differ on a block (e.g. a
  plugin's `from` and `to`). Inherited.
- `concealInSimple`: the Concept Tree's Simple mode abstracts blocks of the type away (Nif Kit
  `concealSupporting`): no row, their forward-link children in their place. Inherited.
- `edit: "direct" | "influence"` (ADR 0022 D12) on a type or a link: how a person's edit of it lands
  with influence editing on. `direct` (notes, tags: context with no structural implication) is
  written at once; `influence`, the default, is held as a proposal the AI reads. Inherited; a
  frozen type is an influence; behaviour, not interpretation (not in the effective descriptor).
- `predicate: true` (ADR 0021): the type's blocks are **facts**, derived by an analysis and
  published by the fact catalogue, never claims. A claims file holding one is invalid
  (`block.predicate-authored`), so no edit (`acf:set`, `acf:push`, a script, the desktop) authors
  one; fact segments are checked by every other document rule (`validate_facts`). The flag
  classifies, never authorizes: a fact is visible only once the publisher admits it. `key`: the
  predicate's key fields, which with the type, root and tier are a fact's logical identity (its
  block key in a segment). Both are part of the effective descriptor and inherited (`key` unless a
  subtype declares its own).
- `incoming` on a link: its name seen from its targets (`subsystems` → `Placed under`, `owner`
  → `Owns`, `includes` →
  `In groups`, `systems` → `Stitches`). Block Details tags each row of its **Referenced By**
  list with it; without one, the link's label is the tag.
- `inline` on a link: Block Details' Connections shows its targets inline — each row expands in
  place to the target's ID, values and own Connections (Nif Kit's Extra Data).
- `crossing: "sides" | "via"` on a `many` link marks the block as a **crossing** (ADR 0013: a
  Stitch's two Systems and the Endpoints it references). Each `via` item is owned, through a
  forward link, by one side — its provider — and the other side is its consumer; each side
  whose items are referenced is one direction. Isolation classifies directions against an island
  (ADR 0005). A crossing type declares exactly one of each. ACF rules: `block.crossing-two-sides`
  (exactly two different sides), `block.crossing-via-owned`, `block.crossing-unique` (one
  crossing of a type per pair).
- Packs may reference other packs' types in any order; the registry resolves them as a set.

### Pack rules (`patchwork plugins`)

| Rule | Statement |
|---|---|
| `pack.namespace-valid` | Namespace matches `[a-z][a-z0-9-]*`. |
| `pack.namespace-reserved` | `core` is reserved for built-ins. |
| `pack.namespace-unique` | One plugin per namespace. |
| `pack.references-resolve` | Every `extends`/`targets` type and every template's `base` exists once all packs are loaded. |
| `type.id-valid`, `type.unique-id` | Local ids are well formed and unique in the pack. |
| `type.extends-acyclic` | Every type reaches `core.abstract`. |
| `type.link-label-unique`, `type.field-name-unique` | No redeclaration, including inherited ones. |
| `link.owned-is-forward` | An `owned` link is a `forward` link. |
| `link.has-targets` | Every link names at least one target type. |
| `link.owner-slot` | An owner slot is a `back` link of cardinality `one`. |
| `type.one-owner-slot` | A type has at most one owner slot, including inherited ones. |
| `type.distinct-links-declared`, `type.distinct-links-single` | `distinctLinks` name existing `one` links. |
| `link.crossing-many`, `type.crossing-paired` | Crossing links have cardinality `many`; a crossing type has one `sides` and one `via` link. |
| `type.field-role-unique`, `field.role-type` | A type gives each field role (`code`, `symbol`, `packages`, `lifecycle`, `contracts`) to at most one field, inherited included, and that field has the role's type. |
| `block.notes-bound` | At most 256 notes of one kind on a block, on every write path. |
| `type.edit-direct`, `link.edit-direct` | `"edit": "direct"` (ADR 0022 D12) only on a type with no code-role field that is not a predicate, and only on a reference link (back, not owned, not an owner slot, no crossing role). |
| `type.show-note`, `field.present-type` | Only a note kind declares `show`; `present` is `text`, `chip` or `doc` on a `string`, `locators` on a `string` or `stringList`, `hidden` on anything. |
| `type.key-predicate`, `type.key-field` | Only a predicate declares `key`, and each key field is one of its fields (inherited included). |
| `template.id-valid`, `template.unique-id` | A template's local id is well formed, and unique among the pack's types and templates. |
| `template.label-member` | A template labels only members its base has: it adds none. |

A pack that breaks a rule is rejected **as a whole** with a diagnostic naming its plugin;
every other pack still loads.

### Permanent numbers and the allocation ledger (ADR 0019)

Every type in a pack has a permanent `number` (≥ 1, unique in the pack), and every field and link
a type declares has one (≥ 1, unique among that type's own fields and links; inherited members
keep their declaring type's number). Every template has one too, in a number space of its own. A binary ACF names a type as `(plugin index << 32) | number`
and a member by its number, so numbers never follow declaration order: moving a declaration
changes nothing.

A pack's **allocation ledger** (`<pack>.ledger.json`, named by the manifest component's
`ledger`; the built-in block type pack's is `crates/pw-core/src/core-blocks.ledger.json`) is its published
record of every number it allocated: per type its number, local id and members (number, name,
kind), each template's number and local id, plus retired types, members and templates. `patchwork plugins ledger <plugin>` reports the pack
against it; `--publish` adds new allocations and retires numbers the pack no longer declares.
Rust: `pw_core::ledger`. Lean: none (a named proof gap).

| Rule | Statement |
|---|---|
| `pack.numbers-assigned` | Every type, every member it declares and every template has a number (≥ 1). Required for plugins' packs and the built-in block type pack. |
| `type.number-unique`, `template.number-unique` | Type numbers are unique in the pack, and template numbers among its templates. |
| `type.member-number-unique` | A type's own fields and links have unique numbers. |
| `ledger.type-kept` | A published type number still names the same local id, unless the ledger retired it. |
| `ledger.member-kept` | A published member number still names the same member and kind, unless retired. |
| `ledger.template-kept` | A published template number still names the same local id, unless retired. |
| `ledger.number-not-reused` | A retired type, member or template number is never used again. |
| `ledger.version`, `ledger.namespace` | The ledger is version 1 and for the pack's namespace. |

A numbering or ledger violation rejects the pack as a whole, like the rules above. Numbers the
ledger does not know yet are new allocations, reported as unpublished, not violations.

## ACF files

An **ACF (Abstract Concept File)**, extension `.acf`, is a JSON file of blocks — what a NIF is
to Nif Kit. The render window draws ACFs ([renderer](renderer.md)); the Concept Tree and Block
Details show and edit them.

ACF is a general format, as JSON is: one file format for any abstraction a user models (an
architecture, a domain, a deployment, a plan), each ACF using whichever plugins' block types fit
it. A Work Space has exactly **one dedicated ACF**, the one its definition names (`acf`, created
with the Work Space: [workspace-store](workspace-store.md#work-space-definition-built)), which
maps its code; every other ACF in it is the user's, free in purpose, and opened, edited and
checked with the same tools.

```json
{ "schemaVersion": 1, "roots": ["sys.shop"],
  "blocks": [{ "id": "sys.shop", "type": "architecture.system", "name": "Shop",
               "fields": { "kind": "service" }, "links": { "subsystems": ["sys.orders"] } }] }
```

Links are values on the source block (`label → [blockId]`); incoming edges are always
derived. Ids are stable across revisions where the producer can match them (symbol
identity, SCIP moniker), unlike Nif Kit's positional `b17` ids.

### Document rules (`patchwork validate`)

| Rule | Statement |
|---|---|
| `acf.schema-version`, `acf.roots-exist` | Supported version; roots are blocks. |
| `block.unique-id` | Block ids are unique. |
| `block.type-registered` | The block's type is registered. |
| `block.template-base` | A registered template names a base the block's type is, or extends. An unregistered one isn't a violation: `check` lists it. |
| `block.required-field`, `block.field-type`, `block.field-declared` | Fields match the type (open types accept extras). |
| `block.link-declared`, `block.link-cardinality` | Link labels exist on the type; `one` links have ≤ 1 target. |
| `block.link-target-exists`, `block.link-target-type` | Targets exist and are a subtype of an allowed target. |
| `block.required-link` | Every `required` link is set. |
| `block.links-distinct` | Links in a `distinctLinks` group point at different blocks. |
| `block.single-owner` | A block has at most one owner (its owner slot or an `owned` link). |
| `block.tree-acyclic` | Forward links never form a cycle. |
| `block.owner-acyclic` | No block owns itself through its chain of owners. |
| `block.owner-placed` | A block is placed somewhere under its owner (a forward-link path leads from the owner to it), so a reader finds it in its owner's scope. |
| `block.predicate-authored` | No block of a predicate type is in a claims file: facts live in the fact catalogue's segments (ADR 0021). |

Shared non-owned forward targets are allowed: the tree shows one row per *occurrence*, as in
Nif Kit's grouped tree.

### Mounted ACFs (ADR 0018, W1c)

A link target may name a block of **another ACF** by qualifier: `patchwork/sys.host` is block
`sys.host` of the ACF mounted as `patchwork`. In the Work Space's Stitches ACF (and its view)
the qualifier is a root's id, and the mounted file is that root's own ACFs (its `architecture`
in `patchwork.workspace.json`). Mounts are loaded
lazily, only those a file names (`ConceptFile::qualifiers`). The rules run on the
**composition** (`ConceptFile::compose`: each mounted block renamed `q/id`, its links to its own
file renamed the same way) and report on the file's own blocks; each mounted file is checked on
its own (`ConceptFile::validate_mounted`). Mounts do not nest.

| Rule | Statement |
|---|---|
| `acf.mount-known` | A qualified target names a mount the Work Space has (reported once, instead of `block.link-target-exists`). |
| `block.id-unqualified` | A block id does not contain `/`, which names a mount. |

Lean (`proofs/PatchWorkProofs/Mount.lean`): renaming a graph's Systems injectively keeps it well
formed (`rename_wellFormed`), and the union of well-formed graphs over disjoint Systems is well
formed (`union_wellFormed`); each Stitch between mounts then keeps the whole valid by
`addStitch_wellFormed`. That is why checking each repository on its own and then only the Work
Space's own Stitches is enough.

## Walks

Nif Kit `traversal.rs`: `walk(roots, edges, order, maxVisits, maxEdges, maxDepth)` with
`Continue | SkipChildren | Stop`. `edges` is `tree` (forward links), `allReferences`, or a
set of link `kind`s (`["call", "stitch"]`). Every walk is bounded and reports `truncated`.

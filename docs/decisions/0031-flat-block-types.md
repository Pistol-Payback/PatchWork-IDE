# ADR 0031 — Block types are flat: templates reuse a layout, tags group types

- **Status:** accepted (owner, 2026-11-05). Built, except `Type` narrowing in the compiler; see
  [known gaps](../roadmap.md#known-gaps).
- **Date:** 2026-11-05
- **Amends:** ADR 0002 decision 4 (extending default types), ADR 0024 (tags belonged to templates),
  ADR 0030 decisions 2 and 3 and its amendment, [block-model](../contracts/block-model.md),
  [acf-encoding](../contracts/acf-encoding.md),
  [patchscript-acf-runtime](../design/patchscript-acf-runtime.md) §4, §9 and §13.

## Context

`extends` let a type inherit another type's fields and links. It gave two things. Reusing fields
saved a few lines of declaration. Treating related types as one kind is what link targets, `Is` and
render profiles relied on.

It cost far more than that. A subtype's row holds its parent's members, so a change in one plugin
moved the offsets of another plugin's fields, and the second plugin had no release in which to
record it. Of the 19 types that used `extends`, four added no field at all.

Templates already cover reuse: `patchwork-rust` maps a whole language with 37 templates and no types.
Block type tags cover grouping.

## Decisions

1. **There is no type inheritance.** `extends` is removed. A block type declares every member it
   has, and no block type's layout depends on another's.
2. **Every block has the common members.** `children`, `references`, `notes` and `tags` belong to the
   block format, at the same offsets on every type, after the header. They aren't inherited from
   anything: changing them is a format change. `*` is what a link target or a profile says to mean
   any block, now that `core.abstract` isn't a root. Descriptors don't list them. Their identity is
   `(core, 0, 1…4)`, type number 0 being reserved, and wire member indices 0 to 3 are theirs. `core.abstract` stays as the free-form type with open
   fields that any concept can use, and is not a root other types descend from.
3. **A template reuses a layout.** A template names a base block type and guarantees its layout, so
   whatever reads the base reads the template. It adds labels, tags and presentation, and no slots. If the base type changes, its templates change with
   it. `core.summary`, `core.intent` and `core.reason` become templates of `core.note`.
4. **Sharing a layout is the reason for a template.** Use one when anything should keep reading the
   block as its base type. Otherwise a concept declares its own flat type, as `architecture.todo`
   does, even if another type has the same fields: a small type costs little, and it gets its own
   field names, rules and independence from its base. A tag can't replace a template here, because
   a tag promises no members; making it promise them would bring inheritance back as interfaces.
5. **Block type tags are carried at compile time, by any block type or template.** Changing one
   freezes nothing. They are declared
   in a pack, and they group types: a block's type tags are its type's plus its template's, and every
   type carries its own qualified id as one. They are not `core.tag` blocks.
6. **Block tags are assigned at runtime.** They are the existing `core.tag` blocks on a block's `tags`
   link, per repository and editable. Nothing structural depends on them: no link target, layout or
   validity rule reads one.
7. **Grouping reads type tags.** A link target, `Is(t)`, a render profile's `type` and an accepted
   type match a block whose type tags include that name. `architecture.todo` declares
   `tags: ["core.note"]`, so a `notes` link targeting `core.note` accepts it without knowing it
   exists.
8. **`Is` classifies and `Type` narrows.** A tag proves no fields, so `Is` never gives a block a known
   type. A literal `B.Type == "t"` does, and covers `t`'s templates, as does `NewBlock(t)`. `blockTypes` and
   link targets match by tag, so they give none, and any other block is a plain `block` resolved at run
   time. This replaces "closest common ancestor".
9. **A type's hash covers its own descriptor.** No other type's change can reach it, so a compiled
   script depends only on the types it reads (ADR 0030 amendment: there is no `layoutVersion`).

## Consequences

- A member's offset is shared across types only for the common members. Anything else resolves against
  the block's own layout, so `lineage` and ancestor lists leave the descriptor
  (`descriptorEncodingVersion` 4) and block type tags join it.
- A type repeats fields another type also declares. That costs a few lines of pack and is what keeps
  the layouts independent.
- Whether the three `code.*` types that add fields stay separate, or become templates of `code.entity`
  with those fields declared on it, is a decision for the `code` pack.
- Renaming: "base type" means a template's base. "Parent" and "child" mean the block tree only.

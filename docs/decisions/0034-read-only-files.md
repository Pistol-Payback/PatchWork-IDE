# ADR 0034 — A file PatchWork can't fully read is read-only

- **Status:** accepted (owner, 2026-11-05).
- **Date:** 2026-11-05
- **Replaces:** frozen blocks, in [ADR 0019](0019-binary-acf.md), and where
  [ADR 0022](0022-influence-edits.md), [ADR 0030](0030-blocks-are-structs.md) and
  [ADR 0031](0031-flat-block-types.md) rely on them.

## Context

A block whose type's plugin is missing, or whose installed type reads it differently, can't be interpreted through
that type. Frozen blocks answered this one block at a time: shown, written back byte for byte, with every string and
block index they used pinned, so the rest of the file could still be edited.

That promise didn't hold. Validation judged a frozen block by its type's name, so it reported `block.field-type` or
`block.type-registered` on a block that was right for the type it recorded, and `Mount::admit` refused any edit with a
finding. No test edited around a real frozen block. The cost stayed: a second table path in layout, recorded types in
the encoder, per-block rules in mounts and scripts, and a state every new reader had to remember.

## Decisions

1. **A type is locked** when a block in the file uses it and its plugin is missing or its installed descriptor differs
   incompatibly. Compatible changes lock nothing, as before.
2. **One locked type makes the file read-only.** Nothing in it can be edited or saved: the rule is `session.read-only`,
   and it names the type and why. Restoring the plugin reopens the file for editing, with no trace.
3. **What stays is the soundness rule.** A locked type's blocks decode through the file's embedded descriptors, and no
   installed definition applies to them. A block's `ty` is `p.t (locked)`, a name no registry holds, so every lookup
   by name finds nothing, as with a missing plugin, and no reader has to remember. `type_name` and `to_block` keep the
   true name for an export. Their values are shown, with no declared fields or links.
4. **Validation doesn't judge what it can't read.** A read-only file reports `acf.read-only` once per locked type and
   nothing else, so false findings can't bury the cause, and a gate over such a file fails.
5. **Every read takes the registry.** `read_document` and `View::open` need it, so the same file reads the same way
   everywhere and no path can miss that it's locked. A file composed into another reads its locked types under the
   same name, so links into them aren't judged, and the mounting file stays editable.
6. **The encoder writes only types it can resolve.** Recorded types, byte-exact write-back and index pinning are gone.
7. **Scripts don't run on a read-only file** (`script.locked-type`). A run reads its draft, whose blocks carry their true
   type names, so an installed definition would apply.
8. **`PwTable.shown` holds that name in shared memory,** and a table is locked when it differs from `name`. That changes
   the layout, so `ABI_VERSION` moves.

## Consequences

- Someone missing one plugin can't edit a file that uses it at all, shared files like `workspace.acf` included. A
  template's blocks are safer here: they read through their base type and lock nothing.
- `encoding.fidelity`'s promise narrows: a compatible pack update or a new encoder revision never locks a file. An
  incompatible update does, visibly.
- ADR 0033's publication cost no longer reproduces: over six paired runs at 5k blocks, mount went from 16.77 to 16.88 ms
  and a one-field edit from 15.82 to 15.86 ms, against `2ed1c2f`.
- There are no migration paths (AGENTS rule 10, until production). After an incompatible change the way back is the old
  plugin, or exporting the file to JSON and importing it again, which a read-only file still allows.
- `session.frozen`, `script.frozen-type` and the `frozen` keys in function results are gone, renamed or replaced above.

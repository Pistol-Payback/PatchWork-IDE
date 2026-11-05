# ADR 0030 — Blocks in memory are structs, read by offset

- **Status:** accepted and built (owner, 2026-11-05). What's left is in the
  [known gaps](../roadmap.md#known-gaps).
- **Date:** 2026-11-05
- **Amended by:** ADR 0031: block types are flat, so decisions 2 and 3 no longer mention inheritance.
- **Amends:** [patchscript-acf-runtime](../design/patchscript-acf-runtime.md) §4 and §5 (dense
  16-byte slots, per-document interner, guarded slot caches), ADR 0017 (every value crossing the
  native boundary is JSON).
- **Reference shapes:** Plugins Plus's `FixedString.hpp` (`FixedStringPool`, `FixedStringPtr`,
  `FixedStringIDMap`), Nif Kit's `Header.strings` with blocks holding indices, `FloatBits`.
- **Lean:** `proofs/PatchWorkProofs/Layout.lean`.

## Context

The binary file interned its strings and stored members by position, but a loaded ACF did not:
every block held its own strings and a map of JSON values, so each block carried its own field
names. Block types declare a handful of members, and plugins add types at run time.

## Decisions

1. **A block is a row of a struct.** One fixed-stride table per layout. A row is a 16-byte header
   (key, name, template, spill), the members, and one present bit per member.
2. **The host computes every layout, from the effective descriptor.** It works for a plugin's type
   at run time and for a frozen block whose plugin is gone. Plugins never pass a layout: packs are
   data, and the host would be
   trusting a plugin's claim about its memory.
3. **The common members first.** Every layout starts with them, so **their offsets are the same on
   every type** (`place_prefix`). The type's own members follow, and the present bits sit after the
   members. Memory order is not wire order. *(ADR 0031 replaced the parent-first rule.)*
4. **Slots have no tags; the kind comes from the descriptor.** Strings are 4-byte handles, numbers 8
   bytes, a bool 1, lists and links an 8-byte span into an arena. The 16-byte tagged value of the
   runtime design stays for what isn't in a row.
5. **What doesn't fit goes to the block's spill.** An undeclared member, a null, a value of the wrong
   kind: the encoding contract says these round-trip and validation reports them, so a row can't
   refuse them. "Checked at decode" meant reported, not refused.
6. **One append-only pool per file session,** shared by its generations and candidates, so a candidate's
   string has the handle every other candidate gets. Equality is a handle compare inside one pool
   (`intern_eq_iff`); across sessions compare the text. A handle is an index, not a pointer.
7. **Externals read by offset.** A plugin resolves a member once, by its permanent identity
   (declaring plugin, type number, member number), to a `RowSlot`, and keeps it with the layout's
   hash. `PwCore`'s `doc_open`, `doc_row`, `doc_slot` and `doc_text` hand it a block's bytes borrowed
   for the call, so it shares no Rust type with the host (`ABI_VERSION` 5). No member name crosses.
8. **A pack update never locks a file.** `encoding.fidelity` is semantic (owner, 2026-11-02), and is
   checked under the pack identities the file recorded; the next save records the installed ones.
9. **One read model, one edit form.** `Mount`, `View` and every reader hold a `Document` and read
   through `BlockRef`. `ConceptFile` is the draft: an edit takes one, changes it, and it is laid out
   in rows over the session's pool before validation, which runs only on rows. A type neither the
   registry nor the file holds has an empty layout, so all its blocks' members are spill and validation
   can report them. A frozen block keeps its recorded layout.

## Amendment — Script fields and hash bindings (owner, 2026-11-05)

**Accepted, not yet implemented.** Script authors read and assign named properties
(`B.label`, `B.label = "Updated"`); the compiler interns their names and resolves them to typed
row bindings. A compiled script's header lists the block type hash of each dependency. When a plugin session
starts (boot, including the restart that applies a plugin change) one [environment validation](../contracts/plugins.md#environment-validation) (ADR 0032)
checks plugins, the Work Space's ACF types and every script, recompiling scripts that differ, and a
mount validates its own file. A finding disables only what it names. No read checks a hash. Layouts stay pinned during execution. This supersedes
the earlier proposed per-access descriptor guard for statically bound script fields, not the
native plugin ABI's `RowSlot`/hash contract. Concrete-type dispatch and presence checks remain.

The host still computes layouts. Because a binding keeps its hash, two branches that changed a type differently
can't share offsets. Field names remain source-level conveniences; permanent member
identities and typed offsets remain the compiled representation. FixedString handles are
pool-local and are rebound by text when crossing sessions.

Keep explicit `Has`, `Get` and `Set`; `B.field` and `B.field = value` are shorthand for
`B.Get("field")` and `B.Set("field", value)`, including their nullability and checks. Fields
should normally be required (`T`); optional fields expose `T?` and `null` clears them. There is
no implicit primitive default. `Has("field")` explicitly checks presence, even for a present
false boolean; `!= null` also checks typed nullable presence. `??` supplies a fallback, not an
existence test. Conditions require `bool`; nullable values have no implicit condition conversion.
Literal-name `Has` and null checks narrow the checked value while it remains unchanged,
including across the right side of short-circuit `&&`. These rules do not change spill preservation or
make invalid records valid. The complete specification is in the
[PatchScript contract](../contracts/patchscript.md#direct-fields-and-nullable-values-accepted-not-yet-implemented);
Rust, descriptor/schema, publication and Lean work is tracked in the
[roadmap](../roadmap.md#known-gaps).

## Amendment — Hashes, compatibility and spill (owner, 2026-11-05)

**Built, except what compiled access needs; see [known gaps](../roadmap.md#known-gaps).**

- **One hash, no version (owner).** `descriptorSha256`, the **block type hash**, is the check for a block
  type, and there is no `layoutVersion`. A layout is computed from its descriptor, so a matching hash
  means a good binding. A version only ever repeated what the hash says, and could be forgotten or
  collide across branches. A separate layout hash would save some rebinds and miss changes a script's
  static types depend on, such as a link's targets, so it isn't kept.
- **Only what changes how a block reads freezes it.** Added optional members, tags, link targets and
  other link properties don't. The mount lays such a type's blocks out in the installed layout, so new
  members read as null and first assignment writes a slot that already exists. No row changes stride
  while mounted. The recorded descriptor decodes and checks fidelity, and the next save writes the
  installed one.
- **New members can't lose open data.** A value already held under a new member's name moves into the
  slot if it fits, and otherwise stays in the spill with a diagnostic. The block isn't frozen.
- **Spill is never absence.** A clear present bit with a non-zero spill index means look in the spill.
  An integer in a `float` field reads as that float. An `int` above `i64::MAX` is valid and round-trips,
  but its typed read fails with `script.int-range`, because PatchScript's `int` is a checked `i64`.

## Amendment — Names belong to the layout (owner, 2026-11-05)

**Built.**

A script compiles a field by name and a render plugin reads it by offset, so names are an edge case for
what displays or resolves them. Slots hold no strings. A `BlockLayout` holds one pointer to a list of
`FixedStringPtr`, and `names[i]` is the name of `slots[i]`.

The list is on the layout, not the registry's block type, because handles belong to a session's pool and
the registry has none, and because a frozen block's names are its recorded descriptor's, which the installed
type may not share. A lookup uses `find`, so a mistyped name can't grow an append-only pool. A template's
labels are a list of the same shape in the session's template table, with 0 meaning the real name.

## Consequences

- On the real Work Space ACF (564 blocks) rows take 48,696 bytes against 86,160 for 16-byte slots,
  and a round trip through rows is exact.
- Numeric members are 64-bit: packs have no narrower kind.
- Reads are safe Rust over bytes (`from_ne_bytes`), so rows need no alignment guarantee from the
  allocator and rule 8 holds. A plugin reads through `RowSlot`, not by casting to a struct.

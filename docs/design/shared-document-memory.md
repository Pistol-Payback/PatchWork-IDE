# Shared document memory

**Status: proposal for review (owner direction, 2026-11-05). Nothing here is accepted or built.** It
replaces the row-by-row read path of [ADR 0030](../decisions/0030-blocks-are-structs.md) decision 7 for
traversal, and needs its own ADR once reviewed.

A plugin asks the host for a pointer to a document's structures, holds matching struct definitions, and
walks the host's real memory. There is one copy of the data, and the IDE owns it. This is how NVSE plugins
read game objects, without the reverse engineering: both sides compile the same definitions.

## The problem

Externals must fetch by offset, not by string name (ADR 0030). The ABI built for that answers one question:
this field of this block, given its key. `doc_open`, `doc_row`, `doc_slot`, `doc_text`, `doc_spill`, `doc_names`
and `doc_labels` in `pw-plugin-abi` are all of it.

`acf-graph`, the main render plugin, can't move onto those calls. A session that tried to stopped and reported
why, reading the host code and running a probe:

- It can't list blocks or read a file's roots.
- It can't learn a row's concrete type or template.
- It can't read link targets, string lists, JSON values, or anything in a block's spill by name.
- `RenderPlugin::panel` gets no core, so rows aren't reachable from a panel.
- `doc_open` reads the file through `Documents`, so it can't see a mount's state or a run's candidate.
- The logic the view needs takes `&Document`: `Presenter`, `acf::owners`, `pw_isolate::crossings`,
  `render::related`, `Loaded::admissions`. A plugin can't be handed a `Document` across the C ABI, and copying
  that logic would give the CLI and the graph two answers.

So `acf-graph` decodes the file itself (`native/src/graph/mod.rs`, `read_document`) into a private copy. That
decodes twice, costs the memory twice, and misses unsaved state and candidates.

Adding about ten more calls and making the logic generic over a read trait would work. This proposal avoids both.

## The design

### One call, one header

`doc_open` returns a pointer to a `#[repr(C)]` header describing a document generation. Everything the plugin needs
hangs off it as pointer and length pairs. There is no call per field, per block or per link.

```rust
#[repr(C)]
pub struct PwDocument {
    pub size: u32,                  // of this struct, checked at load
    pub layout: [u8; 32],           // hash of the shared definitions
    pub generation: u64,
    pub tables: PwSlice<PwTable>,   // one per layout: its rows and its PwLayout
    pub blocks: PwSlice<PwBlockAt>, // BlockIx to (table, row)
    pub roots: PwSlice<PwTarget>,
    pub targets: PwSlice<PwTarget>, // link arena
    pub lists: PwSlice<u32>,        // string list arena
    pub values: PwSlice<PwValue>,   // JSON arena
    pub entries: PwSlice<PwEntry>,  // object arena
    pub spills: PwSlice<PwSpill>,
    pub templates: PwSlice<PwTemplate>,
    pub keys: PwSlice<PwKeySlot>,   // key handle to BlockIx
    pub strings: PwStrings,
}
```

`PwTable` carries its `TypeIx` ([below](#types-are-found-by-index)), the type's identity (plugin handle, type number,
qualified name handle), its block type hash, stride and present offset, and its `PwLayout`: slots with kind, offset,
identity, and `names[i]` beside them.

### One view, both sides

A new small crate, `pw-document-view`, holds these definitions and `DocumentView<'a>`, a read-only view over a
`PwDocument`. It has no dependencies beyond `core`. `BlockRef`, `FieldsRef`, `LinksRef` and `ValueRef` move onto it.

The host's `Document` builds its arrays in these layouts and hands out a view of them. `Presenter`, ownership,
crossings and the rest take `DocumentView`, so **the same code runs in the host and in a plugin**, reading the same
bytes, and there's still one answer. No read trait, no duplicated logic and no call boundary per read.

### Types are found by index

The block type hash only checks. It answers "does this file's type still match the installed one?" at mount, and "is
this script's header still good?" when a plugin session starts. It never finds anything: it isn't unique, because a
descriptor holds no type id, and comparing 32 bytes per table is the slow way to find something.

Today `Registry.types` is a `BTreeMap<String, RegisteredType>`, so every `reg.get(ty)` and `matches` walks a tree
comparing strings, on the hot path of validation and rendering. Instead:

- **The registry stores types in a `Vec`,** and each gets a dense `TypeIx` when the plugin session starts. A
  name-to-index map stays, used once to turn `"p.t"` into its index.
- **A table holds its `TypeIx`,** so a block reaches its type in two array reads: block to table, table to type.
- **Block type tags are indices too,** so `matches` can be a bit test against a type's tag set, not a string search.
- **A plugin or a compiled script resolves names to indices once,** then uses the indices.

Two rules keep this safe:

- **`TypeIx` is never stored.** It changes when the load order does, so no file, script header or cache holds one.
  Files keep plugin plus permanent type number, which is what those numbers are for, and a header keeps the type id.
- **A frozen block has no `TypeIx`.** Its type may be gone or changed, so its table says none, and it keeps its
  recorded descriptor and name.

### What a plugin keeps

The definitions and code, not the data. `pw_core` no longer needs to be compiled into a plugin to read an ACF. A
plugin may still use `pw_core` for other things, and `acf-graph` still loads its own `Registry`
([open question 7](#open-questions)).

### Writes

Never through these pointers. A plugin reads memory and writes through registered functions, which go through
admission like any write. The structures are immutable for a generation, which is what makes sharing them safe.

## What has to change in `Document`

| Today | Needed |
|---|---|
| `Target`, a Rust enum | `PwTarget`, a tagged `u32` pair or one `u64` |
| `Tagged`, a Rust enum | `#[repr(C)] PwValue { tag, payload }`, 16 bytes |
| `(u32, u32)`, `(FixedStringPtr, Tagged)` tuples | `#[repr(C)]` structs, since tuple layout isn't guaranteed |
| `Spill` of two `Vec`s, one per block | Spans into two flat arenas |
| `Vec<Table>` with `Arc<BlockLayout>` | A stable table of `PwTable`, built with the document |
| `MemberSlot`, `SlotKind` | `#[repr(C)]`; `SlotKind` as `#[repr(u8)]` |
| `FixedStringIdMap` of `Option<(ptr, V)>` | `#[repr(C)]` open-addressed slots, with 0 as empty |
| `FixedStringPool`: `OnceLock` chunks of entries | A chunk table of `{ ptr, len }` entries (below) |
| `TypeEntry`, `TemplateEntry` holding `String` | Handles into the pool |

Rows need nothing: they're already plain bytes at a known stride.

### Strings

The pool is append-only and shared by a file session's generations, and reading it takes no lock. Chunks never move.
A plugin needs a table of chunk pointers and the rule `place(i)`, which is pure arithmetic and can live in the shared
crate. Its `Vec<u8>`-backed text becomes pointer and length. `find` by text needs the pool's hash index, which is a
`Mutex<HashMap>` today, so `PwStrings` either exposes a frozen open-addressed index per generation or leaves `find` as
a host call. See [open question 3](#open-questions).

## Lifetime

A view is good while the host keeps the generation alive. `Document` generations are immutable, and each edit makes a
new one, so memory never changes under a reader.

Today's pin lasts one host call, which covers a push or a rail. Two additions:

- **`panel` gets the core,** as `pw_render_push` has: the `pw_render_panel` signature changes.
- **A held view is out of scope for the first cut.** A plugin that caches across calls keeps derived data and the
  `generation` it came from, and asks again when that moves. A lease (`doc_retain` / `doc_release`) can come later if
  a real need appears.

## Candidates

`doc_open` should resolve through what the host already knows: a run's candidate if there is one (`acf::current`), else
the mount, else a read. A candidate today is a draft, not rows, so it's laid out on demand, or the overlay work below
makes it cheap.

An overlay could later be a second `PwDocument` plus a "patched blocks" table the view consults. Not part of the first
cut.

## Compatibility

Three checks, cheapest first:

1. `ABI_VERSION` at load, as today: a plugin built for another version is refused.
2. `PwDocument.size` and `layout`, the hash of the shared definitions, checked once when a view is built, so a
   definition changed without a version bump fails loudly and never misreads.
3. Compile-time `size_of` and `offset_of` assertions in the shared crate, so a build can't change a layout silently.

Native plugins are consented code, and already run in-process with full access: read-only is a convention here, not
a sandbox. That's unchanged by this design.

`#[repr(C)]` makes this reachable from C or C++ plugins, which the current JSON-free read path isn't.

## What this replaces

- `doc_row`, `doc_slot`, `doc_spill`, `doc_names` and `doc_labels` go. `doc_text` goes if strings are readable
  directly. `RowReader`, `RowSlot`, `Member` and `Spilled` become methods on the view, keeping the spill rule: a clear
  present bit with a non-zero spill index means look in the spill.
- The Rust `RemoteRows` wrapper goes.
- `Documents`' separate label table can go if labels live in `PwTemplate`.

## Why a hash once found tables

This was separate, and is fixed. Two types with identical fields share a block type hash, because a descriptor
holds no type id, and `slot_by_ref` and `doc_spill` find a table by hash alone, so the second type's lookups fail and a
set member can read as absent. That's fixed on the current ABI (`2a61bbb`). Here, a table is reached from its block, and
its type is in `PwTable`, so a hash is never used to find anything.

## Plan

1. Move the registry to a `Vec` with `TypeIx`, tags as indices, and tables holding their index. This stands alone,
   changes no ABI, and can be measured on its own with `scripts/bench`.
2. Size the `Document` reshaping with a spike: `Tagged`, `Target` and the spill in `#[repr(C)]` form, measured with
   `scripts/bench`.
3. Create the shared crate, move the read types onto `DocumentView`, and keep `Document` as its owner.
4. Move `Presenter`, ownership, crossings and the other readers to the view. Every suite stays green throughout.
5. Change the ABI to one `doc_open`, bump it, and give `panel` the core.
6. Move `acf-graph` onto the view and drop `read_document` from it.
7. Add candidates to `doc_open`.

## Open questions

1. **Is a fixed layout worth it next to a read trait?** This design trades a stability promise on memory layout for
   fewer calls and one code path. Does that promise cost more over time than a call-based ABI?
2. **How much does the reshape cost the host?** Flat arenas may help or hurt edits, which rebuild a whole document today.
3. **`find` by text from a plugin.** Frozen index per generation, a host call, or linear search for rare lookups?
4. **Pool growth during a read.** Handles in a generation are always readable, but is reading the chunk table without a
   lock sound when another thread appends? It needs an atomic publication rule.
5. **Pointers across DLLs on Windows.** Allocators don't matter for reads, but check there's no hidden dependency on
   one, for example through `Box<[T]>` layout.
6. **Fat pointers.** `Box<[T]>` and `&str` have no stable layout. Is everything in the design really `PwSlice`?
7. **The registry.** `acf-graph` calls `pw_plugins::load` for its own `Registry`, a second copy. Should the registry be
   shared the same way? It's much less flat than a document.
8. **Is `pw-document-view` depending on nothing achievable?** `ValueRef::to_json` needs `serde_json`, so that may be a
   feature, or stay in `pw_core`.
9. **Lean.** What should be proved about the view: bounds on every span?
10. **Mounted documents.** A `Mount` holds a plain `Document`, and a mount's generation would need an `Arc` to be pinned.
11. **How much does string lookup cost today?** Validate is 12.1 ms at 5k blocks against 4.6 for the old JSON model. How
    much of that is `reg.get` and `matches`? A profile should come before the registry change, or at least beside it.
12. **Tag sets.** A bit set per type needs tag indices assigned at session start. Is a small sorted list as fast, with
    fewer limits on how many tags exist?
13. **Type identity across files.** Two files can record a type under different local indices, so `TypeIx` is what
    makes them comparable in one session. Does anything else need that, such as mounted documents?

## For reviewers: what to research

Check the design against what already exists, and say what it should borrow or be replaced by:

- **Apache Arrow's C Data Interface:** a stable `repr(C)` description of columnar arrays shared across libraries with no
  copy, with a release callback for lifetime. It's the closest prior art for a header of pointers and a lifetime rule.
- **`rkyv`, Cap'n Proto, FlatBuffers:** zero-copy formats, where the file's bytes could *be* the in-memory structure.
  Could the ACF file itself be the shared memory, mapped, removing the decode step?
- **`abi_stable`, `stabby`:** Rust crates for stable layouts across dynamic libraries. Do they replace hand-written
  `repr(C)` definitions?
- **`zerocopy`, `bytemuck`:** checked casts from bytes to structs, for safer views.
- **SQLite's `sqlite3_vtab` and similar:** an alternative shape, where a plugin reads through cursors, not memory.
- **Game modding practice:** NVSE, SKSE and CommonLib, for how versioned struct definitions are maintained, and what
  has gone wrong.

## Rejected so far

- **Each plugin keeps its own copy of the data.** What `acf-graph` does today: double the memory, stale, and blind to
  candidates.
- **About ten more ABI calls.** Each is simple, but they add up to a second read API, and a call per field.
- **Read trait over `Document` and the row ABI.** Keeps one answer, but costs a generic rewrite of the readers on top of
  those calls.
- **Host computes presentation and returns results.** Less work, but the plugin no longer reads by offset.

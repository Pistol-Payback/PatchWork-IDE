# Shared document memory

**Status: accepted direction (owner, 2026-11-05, after Astra's reviews); being built.** It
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
hangs off it as pointer and length pairs. There is no call per field, per block or per link. It's built once, when the
snapshot is published, so `doc_open` builds nothing and scans nothing.

```rust
#[repr(C)]
pub struct PwDocument {
    pub generation: u64,            // process-wide, never reused
    pub tables: PwSlice<PwTable>,   // one per layout: its rows and its PwLayout
    pub blocks: PwSlice<PwBlockAt>, // BlockIx to (table, row)
    pub roots: PwSlice<PwTarget>,
    pub targets: PwSlice<PwTarget>, // link arena
    pub lists: PwSlice<u32>,        // string list arena
    pub values: PwSlice<PwValue>,   // JSON arena
    pub entries: PwSlice<PwEntry>,  // object arena
    pub spills: PwSlice<PwSpill>,
    pub templates: PwSlice<PwTemplate>,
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
- **Indices are stable for the process.** A plugin session starts only at boot, so nothing changes them while it runs,
  consent included. The header refresh button rescans files and leaves plugins alone.

### What a plugin keeps

The definitions and code, not the data. `pw_core` no longer needs to be compiled into a plugin to read an ACF.

A plugin never builds its own `Registry`: a host index and a plugin index could mean different types, so indices come
from the host. Before `acf-graph` moves, the metadata its profile admission, scene construction and `Presenter` read
is listed and supplied as small immutable records or occasional host queries. A full shared registry isn't needed.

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

The pool is append-only and shared by a file session's generations, and chunks never move, but the set of chunks grows
and a directory that changes isn't safe to read. So each published snapshot carries an **immutable string directory**: a
small array of chunk pointers and a handle limit, fully initialized before publication. It points at the shared text
and copies none of it. The limit also bounds every range the Rust view borrows, so it never makes a slice over entries
another thread is still initializing.

`find` by text stays a **host call**. It's for occasional name resolution, and it keeps the pool's hash index private.
Traversal uses indices and resolved handles, so it never needs it. For the same reason the key table isn't exported:
`doc_find(key)` returns a `BlockIx`.

Rows are plain bytes with no alignment guarantee, so the view reads them with byte-based reads, as `Document` does.

## Lifetime


A snapshot is immutable, and a publish never changes one. An `Arc` holds everything reachable from it: rows, layouts,
arenas, the string directory and template metadata. So:

- **`Mount` holds `Arc<Document>`.** An edit publishes a new snapshot and leaves the old one alive for whoever holds it.
- **A nested host call may write while a plugin holds a view.** That publishes a new snapshot, and the view stays on the
  old one until the callback ends. Reopening gets the new one.
- **The pin is a guard,** released on every exit path, and no document lock is held across plugin code.
- **The Rust view exists only inside a callback:** `with_view(core, path, |view| …)`. Its lifetime is tied to that
  guard, and a safe constructor can't invent one from a raw pointer. Holding a view past the callback, or passing it to
  asynchronous work, is not allowed in the first cut.
- **`panel` gets the core,** as `pw_render_push` has: the `pw_render_panel` signature changes.

A plugin that caches across calls keeps derived data and the `generation` it came from, and compares it next time.
**`generation` is a process-wide counter,** allocated at process scope, not in a `Host` or a plugin library, and never
reused. Every distinct readable snapshot gets its own, including candidates and reopened documents. Repeated borrows of
one snapshot keep its number. So equal numbers mean interchangeable input, and no other identity is needed.

## Candidates

`doc_open` resolves through what the host already knows: a run's candidate if there is one, else the mount, else a read.
A candidate is **laid out when it's published**, so borrowing stays predictable and the cost shows up in producing the
candidate, not during rendering. An existing view stays a snapshot after a write, and reopening gets the new candidate.

An overlay could later be a second `PwDocument` plus a "patched blocks" table the view consults. Not part of the first
cut.

## Compatibility

**Compatible binaries load, and incompatible binaries are refused. Rebuilding is required after an ABI change.** There is no
evolution across versions, because PatchWork has no need for it yet.

- `ABI_VERSION` is checked when a plugin loads, before any header is read, so no bootstrap prefix is needed. Any
  incompatible change to a reachable representation **or its interpretation** bumps it: nested structures, tag values and
  sentinels included. Sharing a crate helps, but separately built binaries can hold different revisions of it.
- Compile-time `size_of` and `offset_of` assertions in the shared crate cover every reachable type, recursively.
- Every span is checked once, when the snapshot is built: bounds, overflow, and empty slices as a null pointer of length 0.
- Supported targets are 64-bit, in one process.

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
2. `Mount` holds `Arc<Document>`, and snapshots get process-wide generations.
3. Reshape `Document` into `#[repr(C)]` arrays, measured with `scripts/bench`.
4. Create the shared crate, move the read types onto `DocumentView`, and keep `Document` as its owner.
5. Move `Presenter`, ownership, crossings and the other readers to the view. Every suite stays green throughout.
6. Lay candidates out at publication, and resolve them in `doc_open`.
7. Change the ABI to one `doc_open`, bump it, and give `panel` the core.
8. List what `acf-graph` needs of the registry, supply it, move the plugin onto the view, and drop `read_document`.

## Open questions

1. **How much does the reshape cost the host?** Flat arenas may help or hurt edits, which rebuild a whole document today.
   Measure publication, renderer traversal, candidate reads, edits with an old snapshot pinned, allocations and peak memory.
2. **Tag sets.** A dense bit set scales with types times tags; a small sorted list may be better when membership is sparse.
3. **How much does string lookup cost today?** Validate is 12.1 ms at 5k blocks against 4.6 for the old JSON model.
4. **Is `pw-document-view` depending on nothing achievable?** `ValueRef::to_json` needs `serde_json`, so that may be a
   feature, or stay in `pw_core`.
5. **Lean.** What should be proved about the view: bounds on every span?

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

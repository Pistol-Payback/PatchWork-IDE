# ADR 0033 — Plugins read documents in the host's memory

- **Status:** accepted (owner, 2026-11-05). Built; see [the design](../design/shared-document-memory.md#plan).
- **Date:** 2026-11-05
- **Design:** [shared document memory](../design/shared-document-memory.md).
- **Replaces:** [ADR 0030](0030-blocks-are-structs.md) decision 7.

## Context

Externals fetch by offset, and the ABI built for that answered one question: this field of this block,
given its key. `acf-graph` couldn't list blocks, read links or reach a mount or a candidate through it, so
it decoded the file into a private copy, which cost the memory twice and showed neither unsaved state nor
a run's candidate.

## Decisions

1. **One call, one header.** `doc_open` answers a pointer to a `#[repr(C)]` `PwDocument`, and everything hangs
   off it as pointer and length pairs. There's one snapshot per file and session, the host owns it, and the
   desktop and every library read the same one. A CLI command or host function reading a file no session holds decodes
   its own for that call.
2. **`&PwDocument` is the view.** `Document` owns the arrays and derefs to the header, so the same read code
   runs in the host and in a plugin. Validation, `Presenter`, ownership and crossings all take it.
3. **It stays in `pw_core`.** A separate crate was proposed, but a plugin compiles `pw_core` anyway for the
   logic, and it would have orphaned `impl ConceptFile` and `Block`. What the crate was for, keeping raw memory
   in one audited place, is `pw_core::shared`: the only `unsafe` in `pw_core`, which denies it everywhere else,
   and a named exception in AGENTS.md rule 8.
4. **No Rust enums or `bool` in this memory.** Tags are integers converted with a check where they're read,
   so a stale binary can't reach undefined behaviour.
5. **Reads are bounds-checked, so publication validates nothing extra.** Each array is taken from a live `Vec`,
   and everything past the header is safe indexing. A wrong span panics and misreads nothing, so walking every
   row at publication would only move that failure earlier. Handles are checked against the snapshot's limit
   on every read, and nesting is bounded by the encoding's `NESTING`.
6. **A core for every call.** `pw_plugin_call` and `pw_render_panel` get `PwCore`, so a function in a library
   reads what its host holds, a run's candidate included. A renderer reads what's on show instead
   ([ADR 0035](0035-unapplied-edits-are-what-is-shown.md)).
7. **`doc_open` is bound to its call.** It takes the call's scope, refuses another thread or a finished call,
   and says why it refused. What a call opens is pinned until it ends, and a view can't outlive the `&PwCore`
   it came from.
8. **A wrong binary is refused at load.** Beside `ABI_VERSION`, a plugin compares `pw_core::shared::LAYOUT`,
   a fingerprint of sizes, offsets, tags, sentinels and the text of the definitions and the ABI crate, so a forgotten bump isn't memory read wrongly.
9. **A target is its key and its block.** Reading a key needs no row, and an unresolved target still has one.
10. **A library rebuilds the host's registry.** It asks for the session once, builds the `Registry` from the host's packs
    with the same code, and refuses it unless `Registry::index_check`, which covers type ids and tags in index order,
    matches. No plugin reads plugin folders. `Documents` takes the same registry, so a plain read lays a file out as a
    mount does.

## Consequences

- Publication costs almost nothing: over six paired runs at 5k blocks, mount goes from 16.77 to 16.88 ms and a
  one-field edit from 15.82 to 15.86 ms. An earlier 13% didn't reproduce.
- A library is built against the definitions it loads with. There is no evolution across versions.
- `doc_row`, `doc_slot`, `doc_spill`, `doc_names`, `doc_labels`, `doc_text`, `RowReader` and `RemoteRows` are gone.
- The view's memory model is checked: the document, string and layout tests run under Miri, which found a real
  bug in the first cut.

# Fact store references (ADR 0021: generations, publication, pins, recovery, queries)

Paths are relative to `references/<id>/`. Surveyed 2026-11-02; `scripts/check_reference_index.py`
checks every path. Read, never vendor, unless a later decision adds a dependency (redb only after
a missed measured target).

## tantivy — search engine with immutable segments (Rust; MIT)
The closest model for the catalogue: segments sealed once, `meta.json` the publication point,
searchers pinning a published state, GC of files no meta names.
- `src/directory/managed_directory.rs` — `garbage_collect` computes the living files **under the meta lock**, so a reader that loaded a list never loses a file; `atomic_write`; on Windows a delete of an open file fails and is retried later.
- `src/indexer/segment_updater.rs`, `src/indexer/segment_register.rs` — committing and merging segments; `src/directory/directory_lock.rs` — the lock files.

## terminusdb-store — immutable layers, labels (Rust; Apache-2.0)
- `src/storage/label.rs`, `src/storage/directory.rs` — a label names one layer; `set_label` succeeds only from the version it read (compare-and-swap publication).
- `src/storage/locking.rs` — labels in files under OS locks (shared to read, exclusive to set).

## redb — embedded key-value store (Rust; MIT/Apache-2.0)
First engine candidate (a secondary index only), and the reference for durable commit ordering.
- `docs/design.md` — commit strategies, what is flushed before the root swap, recovery after a crash.
- `src/transaction_tracker.rs` — readers pinning a transaction while the writer frees pages.

## glean — fact store with stacked databases (Haskell/C++; BSD)
- `glean/website/docs/implementation/incrementality.md` — stacked incremental databases, unit ownership, facts kept by their supports.
- `glean/db/Glean/Query/Incremental.hs` — queries over a stack.

## flatgraph — Joern's in-memory graph (Scala; Apache-2.0)
Only if a compact accelerator is measured to be needed.
- `README.md`, `core/` — per-type columns, bidirectional adjacency, the serialized form.

## roaring-rs — compressed bitmaps (Rust; MIT/Apache-2.0)
- `roaring/src/bitmap/` — `u32` sets for supports and membership.

## fst — finite-state transducers (Rust; MIT/Unlicense)
- `src/raw/mod.rs`, `src/map.rs` — an immutable sorted map built once per generation, for entry-point search.

## petgraph — graph algorithms (Rust; MIT/Apache-2.0)
The clone's default branch is the core rewrite: the algorithms (SCC, dominators, shortest paths)
are in the released 0.8 crate on crates.io (its algo module), not here.
- `crates/core/src/graph/` — the new storage-agnostic graph traits.

## rmcp — the official Rust MCP SDK (Rust; MIT/Apache-2.0)
The provisional adapter exposing registered functions as MCP tools built at runtime.
- `crates/rmcp/src/handler/server.rs`, `crates/rmcp/src/model.rs` — the server handler and the `Tool` model.

## datafrog — minimal semi-naive Datalog (Rust; MIT/Apache-2.0)
The smallest model for a bounded stratified evaluator of our own (decision 9).
- `src/variable.rs`, `src/join.rs`, `src/treefrog.rs` — variables, joins, leapfrog.

## ascent — Datalog as a Rust macro (Rust; MIT)
- `README.md` — lattices, stratification.

## crepe — compile-time stratified Datalog (Rust; MIT/Apache-2.0)
- `src/lib.rs` — stratification.

## nemo — rule engine over columnar tries (Rust; MIT/Apache-2.0)
- `README.md` — a deferred evaluator candidate.

## egglog — e-graphs and Datalog (Rust; MIT)
- `README.md` — a deferred evaluator candidate (its core-relations kernel).

## oxigraph — RDF store with spareval (Rust; MIT/Apache-2.0)
- `lib/spareval/` — a SPARQL evaluator usable over custom datasets (n-ary facts need reification).

## datafusion — Arrow query engine (Rust; Apache-2.0)
- `datafusion/physical-plan/src/recursive_query.rs` — recursive queries; read for budgets inside operators.

## differential-dataflow — incremental computation (Rust; MIT)
- `README.md` — incremental maintenance of rules over changing collections.

## cozo — Datalog graph database (Rust; MPL-2.0: read, don't vendor)
- `README.md` — stored relations queried by Datalog, with time travel.

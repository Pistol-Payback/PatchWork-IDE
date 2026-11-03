# Fact store references (ADR 0021)

Clones in `references/<id>`; licences in `references/manifest.json`. These are read, not vendored,
unless a later decision adds one as a dependency (redb only after a missed measured target).

| Question | Read | Why |
|---|---|---|
| Publication point, readers pinning a published state, GC of unreferenced files | `tantivy/src/directory/managed_directory.rs` (`garbage_collect`, `atomic_write`), `tantivy/src/indexer/segment_updater.rs`, `tantivy/src/directory/directory_lock.rs` | `meta.json` is the publication point; GC computes the living files **under the meta lock**, so a reader that loaded a list never loses a file; on Windows a delete of an open file fails and is retried later |
| Immutable layers, compare-and-swap of a label | `terminusdb-store/src/storage/label.rs`, `terminusdb-store/src/storage/directory.rs`, `terminusdb-store/src/storage/locking.rs` | a label names one layer; `set_label` succeeds only from the version it read; labels live in files under OS locks |
| Durable commit ordering, crash recovery, MVCC readers | `redb/docs/design.md` (commit strategies, recovery), `redb/src/transaction_tracker.rs` | what a commit must flush before the root swap; readers pinning a transaction while the writer frees pages |
| Stacked generations, ownership, support sets | `glean/website/docs/implementation/incrementality.md`, `glean/glean/db/Glean/Database/Open.hs` | a fact is visible in a stacked database by its units' ownership; deleting a unit removes the facts it alone supported |
| Per-type columns, bidirectional adjacency | `flatgraph/README.md`, `flatgraph/core/src/main/java/flatgraph/` | only if a compact accelerator is measured to be needed |
| Support and membership sets | `roaring-rs/roaring/src/bitmap/` | compressed `u32` sets for supports |
| Entry-point search over sealed sorted keys | `fst/src/raw/mod.rs`, `fst/src/map.rs` | an immutable map built once per generation |
| Graph algorithms over projections | `petgraph/src/algo/` (`tarjan_scc`, `dominators`) | bounded walks report coverage, these give the algorithms |
| MCP tools built at runtime from function declarations | `rmcp/crates/rmcp/src/handler/server.rs`, `rmcp/crates/rmcp/src/model.rs` (`Tool`) | the adapter over `pw_host`'s registry (A1) |
| Deferred Datalog evaluator (decision 9) | `datafrog/src/variable.rs`, `ascent/README.md`, `crepe/src/lib.rs`, `nemo/`, `egglog/`, `oxigraph/lib/spareval/`, `datafusion/datafusion/physical-plan/src/recursive_query.rs`, `differential-dataflow/` | compare a small bounded stratified evaluator of our own against these, on the same bounds |
| A query surface over stored relations | `cozo/` (MPL-2.0: read, don't vendor) | stored relations plus Datalog, with time travel |

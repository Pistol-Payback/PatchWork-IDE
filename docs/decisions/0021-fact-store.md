# ADR 0021 — The fact store: facts as blocks in sealed generations, queried without SQL

- **Status:** accepted (owner, 2026-11-02). Built: steps 1 to 4 of the order of work and the MCP
  adapter (see *Implementation*); selective reads are measured as not needed yet.
- **Date:** 2026-11-02
- **Amends:** the Workspace Store contract (`docs/contracts/workspace-store.md`), which plans one
  SQLite database per Work Space; ADR 0007 where it assumes that store; the patchscript-acf-runtime
  design's I1 (inputs record), which this ADR makes the generation manifest.
- **Research:** Astra, [fact-store research](../design/fact-store-research-2026-11-02.md) (ten
  layers, licences, process models, a benchmark plan; confidence 7/10). Fable's review of it
  (2026-11-02), whose order and corrections this ADR adopts, and Fable's additions to this draft
  (2026-11-02): the predicate flag, tool versions, excluding changed files, resolution in the
  generation, facts never versioned, seeking by type, and the gate. Astra's review of this draft
  at `10f6e7d`: dependency projections, pinned claims, fact identity, the predicate flag as
  classification, a recovery protocol, one publication authority, selective reads as planned
  work, the whole publication path first, and two wording corrections. The owner's origin conversation
  ([provenance](../provenance.md)).

## Context

PatchWork is "a semantic code database that can be queried, with ACF files and their encoding as
its visual form" (vision). It holds two kinds of data, queried together: **claims** (ACF blocks
that people and AI author: Systems, Stitches, Groups, notes, tags) and **facts** (what language
packs observe in the code: items, references, build units, per root, pack and tier). Today the
facts are one serialized blob per Work Space (`pw_index::cached_workspace_facts`, keyed by each
file's length and modified time) and the claims are ACF files; the joins are computed in memory by
`pw_isolate::code::membership`.

The owner rejects SQL as the agents' query surface and wants a store agents query quickly
through the CLI and MCP, assembled from existing work rather than invented. Astra surveyed ten
layers. **Current evidence prioritizes repeated analysis and invalidation; storage costs remain
unmeasured.** At 100x (1 million items, 5 million references) bidirectional adjacency has a lower
bound of about 56 MB, an arithmetic bound, not a measurement. What is slow today is re-cutting on
open and invalidating too coarsely (the F1 finding), and what is hard is correctness: stale
analyses, crashes mid-publication, and caches that trust metadata over bytes.

## Decisions

1. **No SQL surface.** Agents, scripts and the desktop query through the registered functions
   (`pw_host`), with PatchScript as the composable, bounded language, reached from the CLI
   (`patchwork call`) and MCP (an adapter over the same registry, provisionally `rmcp`, building
   tools at runtime from function declarations). SQLite is withdrawn from the Workspace Store
   contract as the fact or query store.

2. **Facts are blocks, with a defined identity.** A pack's predicates are **block types in its
   pack** (permanent numbers, ledgers, field roles), a fact is a **block**, and a **generation
   segment is a sealed file in the ACF binary encoding**, kept apart from authored claims by file,
   never by codec: one descriptor model (the registry), one codec, one fuzz target (Fable). Before
   any fact is written this way, its addressing is fixed (Astra), so segment layout never decides
   semantic identity:
   - **Logical fact key:** the predicate's permanent identity plus the fact's declared key fields,
     scoped by root, pack, tier and build configuration. Wire indices and record offsets are
     file-local positions, never identities.
   - **References between facts** name logical keys (as a link to another file names a mounted
     key), so a reference resolves across segments and survives compaction.
   - **Duplicates and support:** two contributions of the same logical fact are one fact with
     several supports (Glean); replacing or deleting an input removes its support, and a fact with
     none left disappears.
   - **Compaction** preserves logical keys, references, supports, provenance and every query
     result; a test compares results before and after.

   **`predicate: true` classifies; it does not authorize.** A type says it is a predicate in its
   pack (today types carry no kind, only links do), and the flag is **part of the effective
   descriptor identity** (so changing it is a descriptor change, never a reinterpretation of
   existing data) and is inherited by subtypes. With it: `acf:set`, `acf:push` and script edits
   refuse to author one; render profiles and the Work Space view skip them; the claim-specific
   rules (ownership, placement, code membership) do not run on them, while generic schema and link
   validation still does. A block carrying the flag is **not** an observation: facts become
   query-visible only through the publisher's admission, with validated provenance and support.

3. **One input catalogue, with projections.** Freshness has one mechanism but several dependency
   digests (Astra). The catalogue records every input unit: **source bytes** (content digests of
   the bytes actually analysed, not length and time), build configuration (cargo features, cfg
   flags, target), pack identity and tier, the **identity and version of every external tool the
   pack ran** (its grammar, rust-analyzer, Charon), and each claims file's fingerprint. Each
   consumer depends on a projection of it:
   - **analysis** (the facts) on source, configuration, pack and tool inputs, never on claims, so a
     claim-only edit does not re-run source analysis;
   - **resolution** (which fact each claim resolved to) on the analysis inputs plus the claims;
   - **a note's `basis`** (N1) on what the note describes (its owner block's content, and a
     System's code digest), **excluding the note's own bookkeeping**, so writing a note does not
     make it stale;
   - **H3's binding history** on the resolution's projection.
   Length and time may only schedule work; they never establish that an input is unchanged.
   **Claim-to-fact resolution is part of each generation:** the publisher derives the record
   mapping every claim (an ACF key and member) to the fact it resolved to or to an explicit
   unresolved state. That is where H3's bindings live from now on; the binding history is the
   memory across generations (what a lost claim resolved to before, for its rename candidates).

4. **One publication authority, with a recovery protocol.** One Work Space catalogue and one
   publisher own publication and retention for every root; a root's input is identified in the
   catalogue (a read-only reference root is an input, never written; a root shared by two Work
   Spaces is published by each of them, as each one's input). Segments may live elsewhere, but a
   query **never selects each root's "latest" on its own**: it pins one catalogue generation.
   P1's ownership (one writer per file, never stealing) is reused; its mechanism is not enough
   (Astra: P1's save lock is a per-file marker that survives a crash, with no reader pins and no
   recovery). The protocol:
   - **Publication point:** the catalogue manifest's atomic replacement. Order: write each segment
     to a private temporary file, flush and close it, validate it, rename it into place, flush the
     directory where the platform allows; then write the new manifest the same way. A manifest
     names only segments already durable.
   - **Stale analyses are refused:** under the publication lock the publisher compares the
     candidate's input token and base generation with the catalogue's current inputs; an older
     analysis that finishes later is refused (as H3's generation check does for histories). A
     demand-driven tier finishing against obsolete inputs is refused the same way.
   - **The input token describes the bytes actually analysed:** the publisher hashes what it hands
     the pack, or the pack reports digests of what it read; a tool that rereads a mutable file
     after hashing is detected by comparing those digests. *(As built: the publisher brackets the
     cut between two digests of the inputs, before the cut and again under the catalogue lock; any
     change between them refuses publication. It misses only a file changed and changed back to
     its original bytes while the pack read it; the pack reports no digests of its own.)*
   - **Restart and cleanup:** on start the publisher reads the newest valid manifest, removes
     temporary and unreferenced segment files no retained manifest names, and reports what it
     removed. A crash at any point leaves the previous complete generation readable.
   - **Lock ordering:** the catalogue lock, then a generation's pin, never the reverse. A reader
     takes a shared pin on a generation under a brief catalogue lock and keeps it for its query or
     cursor. Retirement takes the catalogue lock, **tries** each candidate generation's exclusive
     pin without waiting, skips a pinned generation, and retains any segment another retained
     generation shares. A pin is never stolen; a crashed reader's pin is released by the operating
     system's file lock.
   - Limits on layers, segments, pinned generations, retained bytes and manifest size are admitted
     before anything is opened; the publisher compacts or refuses rather than a query omitting
     layers.

5. **Pinned claims.** Composed ACFs (`core.acf`) are loaded lazily today, which conflicts with
   "a query sees one generation". Decided: a generation **retains the exact bytes of every claims
   file it binds** (the home ACF and every file it composes or mounts) for as long as it is
   pinned, as part of the generation, so every query and every continuation against generation G
   sees the same claims and the same stored resolutions. A newer edit of a claims file is the next
   generation's business. Test: page one of a query succeeds, a mounted ACF changes, page two
   resumes against the same claims and returns consistent results.

6. **Incremental and demand-driven.** The syntax tier is cut eagerly; semantic and deep tiers
   (rust-analyzer, Charon, control and data flow) are computed **on request** for the units asked
   about, and published as layers (Fable, from the origin conversation). Invalidation follows the
   pack's declared dependency closure (a manifest, feature or macro change re-cuts the units it
   affects, or the coverage says incomplete); support sets follow decision 2, with conservative
   whole-unit replacement as the first, honest implementation.

7. **Bounded inside operators.** One budget record caps rows and bytes emitted, records scanned,
   edges visited, depth, intermediate rows and bytes, decoded bytes, rounds, time and pins,
   checked inside each operator, not only on output (Astra: pagination, top-N, round limits and
   cancellation tokens each cover a part); analysis work is bounded too. Positive results may be
   truncated with a frontier; negative and universal results ("no undeclared crossing") require
   complete coverage or say unknown. Every answer names its generation, coverage, consumed budget
   and unknowns.

8. **An engine only when a measured target is missed.** The first store is sealed segment files of
   today's facts in our encoding, read whole, with in-memory indexes per generation. Selective
   reads are **planned reader work**, not a property the code has today (Astra: the decoder takes
   the whole byte slice, and checksums cover whole sections). The format's block directory (each
   block's type entry, record offset and length) and sorted key table are what selective reads
   build on, over `Read + Seek`; before relying on them, decide how a selective read validates
   integrity without scanning the whole Blocks section on every CLI invocation (per-record or
   per-type checksums in an optional extension section, kind 0x8000 and above, or validation once
   at publication with the manifest pinning a segment digest). The benchmark includes the shared
   string table's cost, decoded-memory limits and the existing 256 MiB file bound.
   A storage engine is chosen only when a sealed-file read misses a measured target; the first
   candidate then is **redb** (MIT/Apache, safe API, sealed multi-reader mode; Astra's ranking),
   as a secondary index, not the foundation. LMDB stays out (its open call is `unsafe` at our call
   site, rule 8). Fjall and RocksDB are excluded as shared live stores by their process models.

9. **Datalog is deferred, and no evaluator is pre-selected.** When recursive rules are needed,
   compare a small bounded stratified evaluator over typed tuples (our own, with work budgets
   inside operators) against the candidates Astra found (spareval, DataFusion, Nemo,
   egglog-core-relations), on the same bounds and platform suite. SPARQL over n-ary facts needs
   reification on every tuple, which counts against it (Fable).

10. **What we borrow.** Glean: predicates, schema evolution, stacked generations, input
    ownership and support sets. Joern's Flatgraph and LadybugDB: per-type columns and
    bidirectional adjacency, if a compact accelerator is measured to be needed. TerminusDB's store:
    immutable layers and compare-and-swap publication. Salsa: dependency-tracked recomputation
    inside the publisher (when the toolchain allows). roaring: support and membership sets. fst or
    Tantivy: entry-point search, pinned in the same generation. petgraph: bounded graph
    algorithms over projections that report their coverage. Atlas, codebase-memory-mcp and
    code-system-graph: the shape of the MCP tools (discover, then query; coverage and continuation
    bound to a generation).

## Order of work

1. **The first complete publication path, built together** (Astra: a cache that serves independent
   readers needs all of it), with its correctness cases as acceptance tests written against it as
   it is built:
   - the input catalogue and its projections, the generation manifest, admission, coverage
     records, pins and recovery (decisions 3 to 5 and 7), over sealed segment files of today's
     facts, replacing F1's single-blob cache: the user-felt win (a fast reopen) and the research's
     experiment zero are the same work;
   - acceptance cases: a stale analysis (A starts at input 7, B at input 8 finishes first, A tries
     to publish); a demand-driven tier finishing against obsolete inputs; a real child-process
     crash matrix on NTFS and a Linux filesystem, killing the publisher around segment close and
     manifest swap; a file whose bytes change while its length and modified time do not (F1's
     cache fails this today); a reader acquiring a generation while retirement runs; a segment
     shared by two generations retained while either is pinned; an interrupted compaction; a
     mounted claims file changing between two pages of one query;
   - **the cases go into the gate** (`scripts/check.ps1` and `check.sh`, so both platforms), with
     P1's publication races, so they cannot regress silently.
   A private prototype may come first; nothing serves readers before the whole path exists.
2. The bounded registered functions over a pinned generation (A1's code-fact reads: entities,
   references, units, including a file range as input).
3. Facts as blocks (decision 2): logical fact keys and references, the predicate flag, the Rust
   pack's predicates declared as block types, facts written in the ACF encoding, claim-to-fact
   resolution per generation; compaction preserving keys and results.
4. Selective reads and their integrity (decision 8), throughput benchmarks, and an engine only if
   a target is missed. With fast reopen in place, **the gate gets a release-build open-time
   budget** for the Work Space ACF (rule 1: performance is a feature; this is the number the
   owner felt).

## Consequences

- The Workspace Store contract loses its SQLite plan (amended with this ADR's acceptance). The
  revisioned source store it describes is a separate question and not decided here.
- Packs declare fact predicates as block types: the registry, ledgers and the codec carry facts
  too, and a pack's predicate change follows the same allocation rules as its block types.
- One freshness mechanism with projections: H3's history and N1's note `basis` take their inputs
  from the catalogue, each through its own projection.
- F1's facts cache is replaced by the generation manifest (done: it trusted length and modified
  time, so a change that kept both was missed; the catalogue decides by content digests).
- **Fact generations are local derived data and are not committed to version control.** A clone, a
  fresh checkout or CI re-analyses. Generation identity and retained historical views still exist
  locally (pins, continuations, the resolution history); only claims (ACFs), their change logs and
  baselines travel in version control.

## Implementation

- **Step 1** (`pw_index::generations`, Workspace Store contract *Fact generations*): the input
  catalogue with its projections (`root_analysis`, `analysis`, `resolution`), sealed
  content-addressed segments per root and tier, numbered manifests as the publication point,
  OS-lock pins and the catalogue lock, stale-candidate refusal under the lock (by re-reading the
  inputs), recovery on every publication, retained claims bytes, demand-driven layers and
  compaction. Every acceptance case of step 1 is a test in the gate. The Rust pack reports its
  source digest and tools. F1's cache is gone. Lean: `Facts.lean`.
- **Step 2** (`pw_index::query`, `pw_host::facts`): `patchwork:facts`, `patchwork:entities`,
  `patchwork:references`, `patchwork:units`, over a pinned generation, with cursors bound to the
  generation and the filter, and budgets checked inside the scan.
- **Step 3** (`pw_index::blocks`, block-model contract): `predicate` and `key` on block types
  (part of the effective descriptor, `descriptorEncodingVersion` 2; inherited);
  `block.predicate-authored` keeps facts out of claims files, so every edit path refuses to author
  one; segments are ACFs of the code plugin's five predicate types in the binary encoding, named by
  the pack's `predicates` declaration (never by core code); logical keys from root, tier, type and
  key fields; `supports` for repeated contributions; compaction keeps every key (tested).
- **Step 4, measured** (release build, Windows, this Work Space: two roots, 351 files, 3,975
  entities, 55,781 references, 4.5 MB of segments): a cold cut and publication 3.6 s; a warm open
  by one CLI process about 400 ms (80 ms process start and plugin load, 11 ms reading and
  digesting the inputs, about 260 ms decoding the segments); a resident `patchwork mcp` answers
  entity, reference and unit reads in 48 to 68 ms after its first call (315 ms), inside the proposed
  warm-lookup target of 100 ms. No target is missed, so **no engine** (decision 8), and
  **selective reads stay planned**: a CLI process decodes whole segments, a resident one keeps them
  decoded. When selective reads are built, integrity per read needs per-type record checksums (an
  extension section): a whole-file digest cannot verify a partial read. The gate carries a
  release-build budget of 1500 ms for the warm open.
- **Decision 1** (`patchwork mcp`, CLI contract): the registered functions as MCP tools over stdio,
  built at run time from their declarations, read-only unless `--writes`; written in the CLI (no
  new dependency) for the part of the protocol agents use; rmcp stays the candidate for the rest.
- **Decided in building:** the catalogue lives under the home root (`.patchwork/facts`); segments
  are one per root and tier (per unit for a layer; compaction since withdrawn, see below); a
  fact's logical key leaves the layer's unit out, so merging layers keeps it. References between
  facts name the target's qualified path (a reference's `resolved`), resolved across segments by
  the reader; links between fact blocks across segments are not used yet. Claim-to-fact
  resolution is a record per ACF in each generation (`Store::record_resolution`,
  `Pinned::resolution`): the desktop records its mapping (bindings and lost claims) against the
  generation it opened; a record against a generation whose claims or facts have since changed is
  refused; compaction keeps the records, a generation with other inputs starts without them. H3's
  binding history beside the ACF stays the memory across generations (rename candidates).

- **After Fable's review of 6573083:** retention counts distinct sets of segments, so resolution
  records no longer retire a cursor's generation; every file the ACF's mounts read is bound as
  claims (decision 5), so editing a mounted ACF changes the resolution projection; the fact reads
  declare `derive` and cut in memory where no catalogue can be kept; two facts sharing a logical
  key with different content are refused, never merged (the refusal found real loss the review
  thought impossible: a grouped re-export, `pub use m::{A, B}`, put several items at one start
  byte, and a file compiled into two crates resolved one reference two ways; 360 facts of this
  Work Space had been merged away. An entity's key now includes its `path`, a reference's its
  `resolved`); the cursor's filter digest is a stable
  encoding; an unreadable claims file refuses the open; the pack's source digest covers the
  workspace lock file. Still as built and stated: decision 5 binds the ACF and its mounts' files,
  not ACFs composed lazily inside a mounted root beyond its `architecture` list; build
  configuration is the host triple and "no features resolved"; tool versions are the pack's
  declared literals. The gate's budget step adds a release build to every gate run.

- **After Astra's review of 6573083 (with Fable's comments):**
  - **Bases** (`facts.base-current`): a candidate assembled over older segments is refused, so
    two publishers over one generation never lose each other's layers; a resolution-only
    generation names the same segments, so publications re-base over it.
  - **Compaction is withdrawn.** Merging a tier's units into one segment lost the unit ownership a
    later replacement needs (old facts of a replaced unit stayed visible). Layers stay one
    segment per root, tier and unit, bounded by the segment limit; compaction returns when facts
    carry their unit's support. A syntax re-cut updates the syntax tier alone and drops the root's
    layers, computed on the old bytes.
  - **Coverage** carries discovery truncation and pack problems; reads list the pack's limits and
    unsupported constructs among their unknowns.
  - **Cursors** carry the catalogue's id (written once into the catalogue), so a cursor is never
    resumed against another catalogue whose generation numbers coincide.
  - **Inputs:** discovery is repeated under the lock, so a file added during the cut refuses
    publication. The guarantee stays the weaker one: the bracketing digests detect a change but
    do not prove which bytes the pack read (a file changed and changed back, A to B to A, while
    the pack read B, is labelled A). The durable answer is an immutable input snapshot handed to
    the pack, with the pack protocol change.
  - **Budgets** run from the request's start; a row larger than the byte budget is an explicit
    `row-over-budget` outcome; the unresolved count is taken in the scan.
  - **Durability:** the crash matrix proves recovery from a killed process, not from power loss:
    the standard library gives no directory sync on Windows, and a directory-sync error is not
    reported elsewhere.
  - Not yet built, in the roadmap: a retained snapshot handle with a bounded cursor lifetime, a
    shared decoded view admitted by its decoded size (today the cache clones facts and counts
    encoded bytes, and supports expand into duplicate rows), querying separated from
    maintenance as capabilities, and the Lean model's base and ownership semantics.

## Open questions

- Segment granularity: per file, per build unit or per crate, and how compaction merges them.
- How far composed ACFs are discovered at publication (all reachable files, or those named by the
  home ACF and its mounts), and the bound on that walk.
- Whether the desktop or a resident process is the usual publisher, and how a CLI invocation
  acquires publication when neither runs.
- Where the catalogue lives for a Work Space whose roots span several repositories (the
  definition's folder, or the home root).
- The proposed latency targets (warm lookup p95 under 100 ms, bounded impact p95 under 500 ms,
  cancellation p99 under 100 ms) need the owner's agreement before qualification.

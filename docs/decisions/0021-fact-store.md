# ADR 0021 — The fact store: facts as blocks in sealed generations, queried without SQL

- **Status:** proposed (draft for the owner's review, 2026-11-02).
- **Date:** 2026-11-02
- **Amends:** the Workspace Store contract (`docs/contracts/workspace-store.md`), which plans one
  SQLite database per Work Space; ADR 0007 where it assumes that store; the patchscript-acf-runtime
  design's I1 (inputs record), which this ADR makes the generation manifest.
- **Research:** Astra, [fact-store research](../design/fact-store-research-2026-11-02.md) (ten
  layers, licences, process models, a benchmark plan; confidence 7/10). Fable's review of it
  (2026-11-02), whose order and corrections this ADR adopts, and Fable's additions to this draft
  (2026-11-02): the predicate flag, tool versions, excluding changed files, resolution in the
  generation, facts never versioned, seeking by type, and the gate. The owner's origin conversation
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
layers. Its own numbers show that **storage is not the bottleneck**: at today's size the fact set
is small, and even at 100x (1 million items, 5 million references) bidirectional adjacency has a
lower bound of about 56 MB. What is slow is re-cutting on open and invalidating too coarsely
(the F1 finding), and what is hard is correctness: stale analyses, crashes mid-publication, and
caches that trust metadata over bytes.

## Decisions

1. **No SQL surface.** Agents, scripts and the desktop query through the registered functions
   (`pw_host`), with PatchScript as the composable, bounded language, reached from the CLI
   (`patchwork call`) and MCP (an adapter over the same registry, provisionally `rmcp`, building
   tools at runtime from function declarations). SQLite is withdrawn from the Workspace Store
   contract as the fact or query store.

2. **Facts are blocks.** A pack's predicates are **block types in its pack** (permanent numbers,
   ledgers, field roles), a fact is a **block**, and a **generation segment is a sealed file in
   the ACF binary encoding**, kept apart from authored claims by file, never by codec. One
   descriptor model (the registry), one codec, one fuzz target, no second representation to keep
   in step (Fable). Claims and facts keep separate authority: claims are authored and edited
   through sessions; facts are published only by the analysis publisher and never edited.
   **A type says it is a predicate** (`"predicate": true` in its pack; today types carry no kind,
   only links do): the registry then knows which types are facts, so `acf:set`, `acf:push` and
   script edits refuse to author one, render profiles and the Work Space view skip them, and the
   claim rules (ownership, placement, code membership) never run on them. Keeping facts apart by
   file is not enough once one registry describes both.

3. **One generation manifest is the single freshness record.** A generation binds: the claims
   snapshot (each ACF's fingerprint, and each composed or mounted ACF's), the fact segments, the
   descriptor identities, and an **input token** per input unit. The input token covers exactly
   the set the H3 binding-history header and the N1 notes' `basis` cover: **source bytes**
   (content digests, not length and time), the ACF fingerprint, pack identity and tier, the
   **identity and version of every external tool the pack ran** (its grammar, rust-analyzer,
   Charon), and build configuration (cargo features, cfg flags, target). One mechanism, three users: history, notes
   and facts never disagree about freshness (Fable). Length and time may only schedule work; they
   never establish that an input is unchanged.
   **Claim-to-fact resolution is part of the generation:** the publisher derives, for each
   generation, the record mapping every claim (an ACF key and member) to the fact it resolved to or
   to an explicit unresolved state. That is where H3's bindings live from now on: the resolution
   is per generation, and the binding history is the memory across generations (what a lost
   claim resolved to before, for its rename candidates). This makes "one mechanism" concrete.

4. **Publication and pinning reuse P1's owner.** The publisher captures an input token, analyses,
   writes a private segment, closes and validates it, then, under the publication lock, compares
   the token and base generation with the current inputs: **an older analysis that finishes later
   is refused** (as H3's generation check does for histories). It then writes one manifest
   atomically; an interrupted publication leaves the previous complete generation. A reader pins a
   generation (a shared pin taken under a brief catalogue lock) for the life of its query or
   cursor; retirement never steals a pin. Limits on layers, segments, pinned generations and
   retained bytes are admitted before anything is opened, and the publisher compacts or refuses
   rather than a query silently omitting layers.

5. **A pinned generation versus lazy mounts.** Composed ACFs (`core.acf`) are loaded lazily on
   entry today, which conflicts with "a query sees one generation". Decided: a generation records
   the fingerprint of every claims file a query may reach (the home ACF and every file it composes
   or mounts, discovered when the generation is published); a query reads each composed file **at
   the recorded fingerprint** (from the mount cache when it matches). A file whose bytes no longer
   match is **excluded** from the query and the query's coverage is marked incomplete there, naming
   the file: it never reads the new bytes into an answer built on the old generation, since mixed
   versions give inconsistent results.

6. **Incremental and demand-driven.** The syntax tier is cut eagerly; semantic and deep tiers
   (rust-analyzer, Charon, control and data flow) are computed **on request** for the units asked
   about, and published as layers (Fable, from the origin conversation). Invalidation follows the
   pack's declared dependency closure (a manifest, feature or macro change re-cuts the units it
   affects, or the coverage says incomplete); support sets follow Glean's ownership model when
   a fact has several contributors, with conservative whole-unit replacement as the first,
   honest implementation.

7. **Queries are bounded inside operators.** One budget record caps rows and bytes emitted,
   records scanned, edges visited, depth, intermediate rows, rounds, time and pins, checked inside
   each operator, not only on output (Astra: pagination, top-N, round limits and cancellation
   tokens each cover a part). Positive results may be truncated with a frontier; negative and
   universal results ("no undeclared crossing") require complete coverage or say unknown. Every
   answer names its generation, coverage, consumed budget and unknowns.

8. **An engine only when a measured target is missed.** The first store is sealed segment files of
   today's facts in our encoding, with in-memory indexes per generation. Reading a segment whole is
   the **first implementation, not the format's limit**: the encoding's block directory (each
   block's type entry, record offset and length) and sorted key table, read over `Read + Seek`,
   already let a reader load one type's blocks, or one key, without the rest of the file (ADR 0019,
   `acf-encoding.md`). A CLI call per agent query at 100x will need that; a per-type index is an
   optional extension section (kind 0x8000 and above) if scanning the directory is measured too
   slow.
   A storage engine is chosen only when a sealed-file scan misses a measured target; the first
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

1. **The publisher, with its correctness cases as acceptance tests** (one step: the cases are
   written against the publisher as it is built, and they decide its design):
   - a stale analysis: A starts at input 7, B at input 8 finishes first, then A tries to publish;
   - a real child-process crash matrix on NTFS and a Linux filesystem, killing the publisher
     around segment close and manifest swap;
   - a file whose bytes change while its length and modified time do not (F1's cache, which
     trusts metadata, fails this today);
   built as the input token and generation manifest (decision 3) over sealed segment files of
   today's facts, replacing F1's single-blob cache: the user-felt win (a fast reopen) and the
   research's experiment zero are the same work. **The cases go into the gate**
   (`scripts/check.ps1` and `check.sh`, so both platforms), with P1's publication races, so they
   cannot regress silently.
2. Coverage records and the pin protocol (decisions 4 and 7), then the bounded registered
   functions over a pinned generation (A1's code-fact reads: entities, references, units,
   including a file range as input).
3. Facts as blocks (decision 2): the predicate flag, the Rust pack's predicates declared as block
   types, facts written in the ACF encoding, claim-to-fact resolution per generation.
4. Throughput benchmarks, and an engine only if a target is missed (decision 8). With fast reopen
   in place, **the gate gets a release-build open-time budget** for the Work Space ACF (rule 1:
   performance is a feature; this is the number the owner felt).

## Consequences

- The Workspace Store contract loses its SQLite plan (amended with this ADR's acceptance). The
  revisioned source store it describes is a separate question and not decided here.
- Packs declare fact predicates as block types: the registry, ledgers and the codec carry facts
  too, and a pack's predicate change follows the same allocation rules as its block types.
- Three freshness mechanisms become one: H3's history header and N1's note `basis` take their
  input set from the manifest's input token.
- F1's facts cache is replaced by the generation manifest. Until then it is known to trust
  length and modified time (a change that keeps both is missed); recorded in the roadmap's known
  gaps.
- **Facts are local and never versioned.** Generations live under each root's `.patchwork/`,
  which git ignores; a clone, a fresh checkout or CI re-analyses. Only claims (ACFs), their change
  logs and baselines travel in version control.

## Open questions

- Segment granularity: per file, per build unit or per crate, and how compaction merges them.
- How far composed ACFs are discovered at publication (all reachable files, or those named by the
  home ACF and its mounts), and the bound on that walk.
- Whether the desktop or a resident process is the usual publisher, and how a CLI invocation
  acquires publication when neither runs.
- The proposed latency targets (warm lookup p95 under 100 ms, bounded impact p95 under 500 ms,
  cancellation p99 under 100 ms) need the owner's agreement before qualification.

# Design (agreed direction): binary ACF, mounted sessions, PatchScript traversal, code as blocks

- **Status:** agreed direction (owner decisions and the Astra review, 2026-11-01, §0);
  [ADR 0019](../decisions/0019-binary-acf.md). **E0 built:** ADR 0019, the
  [encoding contract](../contracts/acf-encoding.md), permanent numbers on every pack and the
  allocation ledgers (`pw_core::ledger`, `patchwork plugins ledger`). **E1 built:** the codec
  (`pw_core::encoding`), frozen blocks, pack identities,
  `patchwork acf convert`. **E2 built:** the session machinery (`pw_store::mount`: views, mounts,
  revisions, handles, frozen blocks, save tokens) and `acf:info/get/find/walk/links/pull/push/set/remove/convert`,
  registered first by the `acf-graph` plugin and, since H1 (patchscript-acf-runtime §8), by the IDE itself
  over one session per file (`pw_store::mount::Sessions`); the `acf` subcommands forward to them. Next: E2b (tree and renderer into `acf`), E3 (diff, merge).
- **Date:** 2026-11-01
- **Stored form (owner, 2026-11-05):** an ACF is binary. JSON is import and export only, never a
  stored ACF; a `.acf` holding JSON is an unconverted file. No part of this design has a JSON-on-disk
  phase.
- **Direction (owner):** ACF moves to a NIF-style binary encoding, as Nif Kit moved from JSON to
  NIF encoding (too heavy to store and modify); files are mounted (loaded into memory) to be
  read, edited, diffed and merged, then saved. A block's type is a `u64`: a plugin id (index into
  the file's plugin table) plus the type's number within that plugin; the header lists the
  plugins used and a string table. Versioned. Agents explore ACFs through the CLI; a file, a
  block or a subtree can be ported to JSON when it really needs to be. PatchScript (Nif Script's
  port) traverses ACFs as Nif Script traverses NIFs.
- **Review:** Astra, 2026-11-01 (design review of decisions, items 1–10); adopted except where §0
  says otherwise.
- **Read first (Nif Kit, `J:\NifKit\NifKit`):** `crates/nif-codec/src/lib.rs` (`decode`,
  `encode_against`, `Reader`/`Writer`; unknown types decoded as opaque at line 250),
  `crates/nif-core/src/lib.rs` (`NifDocument`, `Header`, `Block`, `NifString`, `FloatBits`),
  `crates/nif-core/src/fields.rs` (typed accessors), `crates/nif-core/src/structure.rs` (removal
  refused while opaque links could be renumbered, lines 406–422),
  `crates/nif-workspace/src/session.rs` (`DocumentSession`: open with fidelity check,
  `Mutation` → `stage` → `admit`, `expected_revision`, `prepare_save` / `complete_save`),
  `crates/nif-workspace/src/lib.rs` (`pull_document`, `prepare_push`, `diff_documents`),
  `crates/nif-workspace/src/script_parser.rs`, `script_compiler.rs`, `scripts.rs` (Nif Script;
  private script acceptance), `crates/nif-core/src/traversal.rs` (`visit_blocks`),
  `docs/specs/builtin-scripts.md`, `docs/specs/working-model.md` (why JSON was dropped),
  `docs/roadmap/working-model.md` (decode 187 → 27 ms, model heap 97.3 → 20.7 MB).

## 0. Decisions (2026-11-01)

1. **Types:** the owner's `u64` = `(plugin table index) << 32 | permanent type number`, stored
   once per type in a type table; each block names its type-table entry by varint.
2. **Permanent numbers (review):** a pack's type and member numbers are allocated permanently
   in its manifest, not taken from declaration order; moving a declaration changes nothing. A
   release is checked against the pack's published allocation ledger; retired numbers are never
   reused (also across branches that allocated independently).
3. **Two hashes (review):** each plugin entry carries the exact pack bytes' `(sha256,
   byteLength)` (which pack wrote this file); each type entry carries the hash of its canonical
   **effective descriptor** (does the installed type interpret this block the same way?).
   Neither admits native code (ADR 0017).
4. **Three identities (review):** the **wire index** (one encoding of one file; local links),
   the **session handle** (`session, slot, generation`; live views, scripts, Back), and the
   **authored key** (immutable across saves, renames, moves and branches).
5. **Every independently editable authored block has a permanent key (owner).** Existing ids
   (`sys.workspace`) become keys; new blocks get a user-supplied or a generated key. Links on disk
   stay positional. A plugin may also declare a type's children atomic values (no keys).
6. **Rekey is an explicit migration (owner).** A normal rename changes the display name only;
   changing a key records an alias old → new, reports affected writable files and unavailable
   mounts, rejects cycles and reuse, migrates policy selectors through their parser, and never
   rewrites past evidence.
7. **One ACF per repository; mounts only cross repositories (owner).** *(2026-11-02, owner:
   a whole Work Space is also encapsulated in one ACF, composed of the repositories' ACFs; any
   ACF may compose others, composition nests, each file keeps its own plugins and renderer, and
   reference conflicts between files are warnings:
   [patchscript-acf-runtime §14](patchscript-acf-runtime.md).)* Compact encoding makes
   large ACFs practical, so a repository's architecture is one file (the derived code ACF is its
   own file). Mounts exist for repository boundaries: separate histories, ownership, clones and
   forks, read-only reference roots. They stay (built in W1c, proven in `Mount.lean`) on
   condition that they prove fully reliable in E2–E3's tests; otherwise they are revisited.
8. **Binary is the only stored form (owner, 2026-11-05):** one conversion of every ACF in the Work
   Space, waiting on nothing; merge drivers follow in their own phase. JSON remains lossless
   import/export.
9. **Binary first, then PatchScript, then code as blocks**, with one PatchScript candidate-write
   test pulled forward before conversion.

## 1. What carries over from Nif Kit, and what cannot

| Nif Kit | ACF | Why it differs |
|---|---|---|
| Hand-written codec per block type; unknown types opaque | **One generic codec driven by effective descriptors** | Plugins add types at run time |
| Block id = binary index; links are indices; deleting renumbers | **The same on disk**, plus authored keys and session handles | Other files, merges, policy keys, evidence and `--select` name blocks |
| Type = index into the header's type-name list | `u64` (plugin, permanent number) in a type table with descriptors | Plugin types need identity and versioning |
| Floats as exact bits | Same (`f64` bits) | Hex-string floats were 10× larger |
| Resident `DocumentSession`, fidelity on open, admitted mutations, two-phase save | Same, plus a bounded **read-only indexed view** | Partial reads must not pay for a full verified mount |
| JSON projection (file, block); typed diff | Same, plus **subtree** projection bound to its base | — |
| No merge | **Typed three-way merge by key** | ADR 0018 clones and merges back |
| Nif Script over NIF | PatchScript over mounted ACFs; master-registry functions | — |

## 2. Format (`ACF\0`, format version 1)

Little-endian, safe Rust readers over slices or `Read + Seek`; every count, offset, length,
nesting depth and varint is checked before allocation, and corrupt input is refused.

- **Header:** magic, format version, required-feature flags, and a bounded **section
  directory**: each section's offset, byte length, element count and checksum.
- **Plugin table:** `pluginIdStr, versionStr, packRawSha256[32], packRawByteLength:u64`. Index 0
  is PatchWork's built-in `core`.
- **String table:** UTF-8 (identifiers and property names must be valid UTF-8; other bytes go in
  `bytes` values). Modelled on the two string designs the owner's projects already use:
  - **In memory, interned** (Plugins Plus's `FixedString`, `J:\MSVC repos\VP-Private    nvse_plugin_example\FixedString.hpp`: `FixedStringPool::intern` returns a `FixedStringPtr`
    handle compared by identity, its hash computed once and cached). A mounted session interns
    every string once; keys, names and field values are handles, so equality is a handle compare.
    Unlike `FixedString`, ACF strings are **case-sensitive** (keys such as `sys.workspace` are
    exact).
  - **On disk, indexed** (Nif Kit's `NiString` / NifSkope's header string table: blocks hold
    indices into the header's table). While a file is mounted the table only grows; it is
    **compacted at save** *(amended, proposed: save is not compaction; compaction runs only within a
    measured budget or into a new generation: [patchscript-acf-runtime §5](patchscript-acf-runtime.md))*,
    when the generic codec knows every string slot from the descriptors
    and can remap them exhaustively, except the slots frozen records pin.
- **Type table:** `localType:u64le` (plugin index << 32 | permanent type number),
  `qualifiedNameStr`, `descriptorEncodingVersion`, the **effective descriptor** bytes and their
  `sha256`. The effective descriptor lists the type's members (a `MemberRef` is its plugin, type
  number and permanent member number) and carries what interpretation needs: its block type tags
  and allowed targets (ADR 0031), field
  value domains, requiredness, openness, link kind, role, targets, cardinality, **set or
  sequence**, delete policy, owner and crossing rules, distinct-link groups. Presentation text stays outside the hash.
- **Mount table:** the repositories this file's links reach (`patchwork`, `plugins`).
- **Block directory:** wire index → `(typeEntry, recordOffset, recordLength)`, and a key → index
  lookup: `info`, `get` and one level of children read only what they need.
- **Blocks:** the exact record is in the [contract](../contracts/acf-encoding.md#sections). Members carry a
  descriptor-local index, with 0 to 3 the common members and a type's own starting at 4 (ADR 0031), and
  open fields and links carry their names.
  Member indices are translated to `MemberRef` before files are compared.
- **Roots.**
- **Values:** signed and unsigned integers (bounded canonical varints), exact float bits, UTF-8
  string, bytes, bool, null, array, object (duplicate keys refused).

**Versioning rules (review):**

| Change | Rule |
|---|---|
| Same effective descriptor, different pack bytes | Report the provenance difference; typed edits proceed after registry validation. |
| Added optional field or link | Not frozen (ADR 0030). The mount lays every block of the type out in the installed layout, so the member reads as absent and its first assignment writes its slot; the next save writes the installed descriptor. An open value under that name is claimed or kept in the spill, never dropped ([acf-encoding](../contracts/acf-encoding.md)). Absent, present-with-default and null stay distinct. |
| Changed tags, link targets or other link properties, or an existing member's `required` | Not frozen: blocks mount in the installed layout, normal validation reports any that break the new rule, and the next save writes the installed descriptor. |
| Removed or renumbered member, retyped or renamed field, new required field, changed `predicate` or `key` | Retire the old member numbers. The blocks freeze until they're imported again: there are no migration paths (AGENTS rule 10). |
| Missing plugin or unsupported descriptor | Show what the core decoder understands, name the missing definition on that block, freeze its record. Never resolve an incompatible type by name alone. |

**Frozen records:** a frozen block, and the string and block slots it uses, are pinned: no
renumbering, compaction, deletion or structural edit whose effect on them cannot be proven.
Unrelated scalar edits are allowed when validation shows their dependencies intact. A fully
opaque future extension pins the whole index space it could use (Nif Kit's rule).

## 3. Sessions and views

- **Read-only indexed view:** bounded reads through the block directory and key lookup (no full
  verification); serves `info`, `get`, `find`, `walk`. A query stopped by a budget returns
  `truncated`, the limiting budget and a revision-bound continuation. A truncated validation never
  authorizes a save or a merge.
- **Editable mount (`AcfSession`, Nif Kit's `DocumentSession`):** *(amended, owner 2026-11-02: fidelity is a semantic round-trip with byte-exact frozen records and an encoder revision in the header: [patchscript-acf-runtime §10](patchscript-acf-runtime.md))* fidelity re-encode and graph
  checks on promotion; mutations staged, validated (block model, mounts) and admitted atomically
  with revisions; stale revisions refused. *(Amended, proposed: delete keeps stable slots and drops its per-delete link scan;
  [patchscript-acf-runtime §5](patchscript-acf-runtime.md), S4a.)* Deleting a block renumbers wire indices and rewrites
  this file's links; handles and keys do not change.
- **Save:** a save token binds the prepared bytes, the captured revision and the disk baseline;
  writers to the destination are coordinated, the baseline verified, the file replaced
  atomically, then the token completed. A failed write leaves the session dirty; edits after a
  prepared save stay dirty when it completes.
- **One Rust owner** serializes publication. The CLI attaches to a running session explicitly, so
  an agent always knows whether it reads the saved file or the desktop's candidate.

## 4. JSON, diff, merge

- **Projection:** a lossless graph projection of a file, a block or a subtree (JSON with explicit
  tags for bytes, exceptional floats and wide integers). Reproducing the original bytes is a
  separate guarantee (needs table order, frozen bytes and encoding metadata, or a baseline
  binding). A subtree pull carries its base digest and revision, its keys and its boundary
  references; a push edits only that scope (Nif Kit's `prepare_push(json, baseline)`).
- **Diff:** typed, by key and `MemberRef`.
- **Merge (review):**

```text
merge(base, origin, clone, selectionManifest):
    verify base identity (sha256, byteLength) and clone lineage
    decode all inputs under their recorded descriptors
    normalize type ids, member ids and link targets to logical identities (keys, MemberRefs)
    restrict the clone's edits and deletions to exported keys plus explicit additions
      (a block never exported to a narrowed clone is outside the merge domain, never "deleted")
    for each key in the merge domain:
        origin == clone            → take origin
        origin == base             → take clone
        clone == base              → take origin
        one side deleted           → delete/edit conflict
        both added this key        → add/add conflict
        descriptors not compatible → schema conflict
        else merge display name, fields and link slots independently
    validate roots, links, composed mounts, ownership, crossings (graph conflicts: a cycle, a
      dangling link, two Stitches for one pair)
    compute new code crossings, stale evidence and required re-runs
    return a preview bound to the exact three inputs
```

  Fields and single links merge by the same three-way rule per member (absent, null and default
  distinct; floats by stored bits; open JSON values atomic in v1). Many-links merge as **sets** by
  target membership when the pack declares set semantics, otherwise as **sequences** against the
  base using target keys; incompatible moves, ambiguous duplicates or inserts into the same gap
  are a whole-slot conflict in v1 (group order matters: ADR 0016). An unkeyed singleton is
  addressed `(ownerKey, memberId)`; an unkeyed sequence is atomic unless the pack supplies
  immutable element keys. Identity is never inferred from position, name or content. Conflicts are
  typed records (address, reason, base/ours/theirs values or blob references, input digests),
  kept in the preview or the clone's VCS state; resolution picks a side or supplies a typed value
  and revalidates; apply rechecks that the heads still match the preview. Derived code ACFs are
  regenerated, never merged.
- **Version control:** a git diff text converter and merge driver and a jj merge tool, qualified
  on Windows and Linux; a jj conflict with more sides than the adapter supports stays unresolved.

## 5. The `acf-graph` plugin and its registered functions (owner, 2026-11-01)

**The CLI is registered functions.** As in Nif Kit (`crates/nif-workspace/src/commands.rs`: one
registry of commands, each with a name, whether it mutates, and typed arguments and result,
exposed by the CLI's `Commands` (schemas) and `Live` (invoke) and by Nif Script by name), and as
NVSE and Plugins Plus expose a register API, PatchWork's surface is the master registry
(ADR 0017): `patchwork functions` lists every registered function with its schema, `patchwork
call <plugin>:<fn>` invokes one, and PatchScript calls the same functions. No new capability gets
a hand-written subcommand; today's subcommands move onto registered functions over time.

*Amended 2026-11-02 (owner): the functions below are the IDE's, auto-registered with the same
`acf:*` names; the `acf-graph` plugin keeps the tree view and the renderer
([patchscript-acf-runtime §1](patchscript-acf-runtime.md)).*

**ACF files are the `acf-graph` plugin's** (a first-party plugin, with a native
crate like the others):

- **Functions** it registers, each typed and marked read or mutating (`Effects`), bounded, one
  JSON envelope (rule 7), wire indices shown with their snapshot revision:
  `acf:info`, `acf:get` (a block by key), `acf:find`, `acf:walk` (link kinds, depth, budgets),
  `acf:links` (outgoing and incoming), `acf:pull` (a file, block or subtree as JSON, bound to its
  base), `acf:push`, `acf:set`, `acf:remove`, `acf:convert`, and later `acf:diff`, `acf:merge`,
  `acf:rekey`. They replace `patchwork acf set / remove / convert`, which stay meanwhile: the `acf`
  plugin is native, so it loads only once the user allows its bytes, and PatchWork's own gate runs
  no plugin code; architecture edits (AGENTS rule 4) must work without it until it ships allowed
  by default or the subcommands become thin forwards to it.
- **The concept tree view** (today `pw-ui`'s tree) and **the generic ACF render plugin**
  (block-graph moves into it, with the Work Space profile): it owns the render window and the
  right rail for ACFs like any render plugin.
- **What stays in PatchWork's core:** what must work before any plugin loads or that every plugin
  shares: the codec (`pw_core::encoding`), the Work Space loader, the block model's validation, and
  the **session machinery** (read-only views, editable mounts, handles, save tokens) that the host
  exposes to plugins through the registry (as the render plugin core is exposed to render
  plugins). Without the `acf-graph` plugin, an ACF still opens as its text outline (ADR 0016, ADR 0019).

## 6. PatchScript over ACF (master-registry phase 4)

Refined (proposed, 2026-11-02) by [patchscript-acf-runtime](patchscript-acf-runtime.md): the IDE
delivers the document, values are read through trait-style accessors, and §2's in-memory model
becomes traits-style storage.

Port Nif Script (scopes `Block`, `File`, `Run`, `Configure`, `Function`; `walk`; typed get/set;
private-candidate writes). An invocation captures its selection, file, revision, mounted read
revisions and allowed effects. Field paths resolve through the recorded descriptor. `walk` follows
link kinds and, when asked, one hop into a mount *(amended, proposed: a cross-file hop budget,
default 1 and at most 8, counted against the walk's budgets; a stop at the budget is incomplete
coverage: [patchscript-acf-runtime §14](patchscript-acf-runtime.md))*, under a shared visit, edge and byte budget;
reading a mounted block grants no write. One writable ACF per invocation in v1; admission rechecks
the write revision and every read the mutation relied on. Functions registered once serve
`patchwork call` and PatchScript.

## 7. Mapping Systems to code reliably (code as blocks)

Today: `paths` globs own files, item selectors carve items, Endpoint `symbol`s resolve through the
syntax-tier Rust pack, calls and Cargo dependencies between Systems need Stitches, and
`.patchwork/index/bindings.json` keeps each selector's binding (path, line, fingerprint) so a
rename is a candidate, never a silent rebind. Weak spots: path moves change ownership implicitly,
methods/traits/macros match by name, only Rust has a pack, identity is a name plus a fingerprint.

The derived **code ACF** (`.patchwork/index/code.acf`, `code.*` types) is a rebuildable,
revisioned **view**: authored selectors, pins, accepted rebindings and System intent stay durable
outside it. A curated item has a persistent key; an observed item has a snapshot binding (repo
revision, build configuration, pack and tier, symbol or occurrence, span, fingerprint). A lost
binding is kept so regeneration does not erase what is needed to reconnect it. It is rebuilt
incrementally (pw-index's changed-unit replacement, invalidated by exports, manifests, features,
ownership rules or pack versions), published as complete generations atomically, and checked
against a clean rebuild. Facts keep separate provenance: a **possible** call (pack), a
**resolved** target for a configuration (semantic resolver), an **observed** call (a Run), an
**enforced** boundary (an isolation build). Writing a fact into a binary ACF does not strengthen
its evidence (rule 5).

## 8. Phases and gates

| Phase | Delivers |
|---|---|
| **E0 Contract** | ADR 0019 (amends ADR 0003's JSON rule, AGENTS.md's one-block-per-line and text wording, ADR 0016's plain-text fallback for ACFs: a core-readable bounded text outline instead); `docs/contracts/acf-encoding.md`; pack allocation ledger and permanent numbers; Rust mirrors; Lean model or named proof gaps (the mount theorem does not cover decoding, key allocation or merge) |
| **E1 Codec** | generic codec, effective descriptors, frozen records, JSON import and export |
| **E2 Sessions + the `acf-graph` plugin** | read-only views, editable mounts, handles, save tokens in the host; `acf:info/get/find/walk/links/pull/push/set/remove/convert` (the `acf-graph` plugin's at first; the IDE's since H1), reached by `patchwork call` (the hand-written `acf` subcommands retire); one PatchScript candidate-write test |
| **E2b Tree and renderer into `acf`** | refined as phases C1–C6 of [ide-canvas-and-acf-plugin](ide-canvas-and-acf-plugin.md): C1 ✅ (the graph renderers and the generic and Work Space profiles are the `acf-graph` plugin's); then the canvas protocol, the panel API (block tree, Block Details), the text viewer API and `acf`'s graph API |
| **E3 Diff, merge, drivers** | typed diff, three-way merge with previews and conflicts, git and jj drivers on Windows and Linux |
| **Conversion** ✅ | every ACF binary and every JSON path removed (2026-11-05) |
| **E5 PatchScript** | the full Nif Script port over mounted ACFs |
| **E6 Code as blocks** | derived code ACF, symbols tier, pins |

**First measurements (E1, sizes only):** every ACF in both repositories round-trips exactly
with byte-identical re-encodes (`patchwork acf convert --check`). `architecture/patchwork.acf`
(193 blocks): 46,588 → 22,915 bytes (0.49); `patchwork.workspace.acf`: 4,209 → 3,640 (0.86);
`PatchWork-Plugins/architecture/plugins.acf`: 4,325 → 3,809 (0.88); `examples/aws-shop.acf`
(12 blocks): 2,474 → 3,879 (1.57). Self-describing descriptors cost a fixed amount per type, which
small files feel (aws-shop's five types extend `distributed.*` types with many members); large
files gain. Storing descriptors through the string table (E1) cut aws-shop from 6,169 bytes. Times
are not measured yet (E2's gate).

**Qualification (review).** Run on binary ACFs; a failure is a bug to fix, never a reason to store JSON:

1. **Fidelity and safety:** both repositories' ACFs keep keys, roots, typed values and link
   order; exact no-op binary saves; frozen-record preservation; mixed pack versions; malformed
   input refused; stale writers refused; failed saves recovered; historical JSON bases merged
   against two binary descendants.
2. **Agent and desktop parity:** using only registered functions (`patchwork call acf:…`), an agent finds a System, traces an incoming
   Stitch to its Endpoint in another repository, creates a branch, links it, validates it and
   reads it back; the desktop keeps its selection across another block's deletion; a missing
   plugin gives a readable view; the Work Space loads before plugin discovery.
3. **Merge:** independent sibling edits, reordered links, delete/edit, same-key additions,
   narrowed clone omissions and a jointly invalid graph; real git and jj on Windows and Linux;
   exact provenance; unresolved conflicts never land.
4. **Performance:** budgets set before measuring, for `architecture/patchwork.acf` (45,692 bytes,
   189 blocks), the Work Space and generated code graphs: cold and warm p50/p95 for the first CLI
   answer, the desktop's first tree, a full verified mount, a one-field edit and save, and a merge
   preview; peak memory; bytes read for one block; VCS delta for one edit; decode, composition,
   validation, membership and rendering timed separately. A smaller file alone does not qualify.
5. **Mounts:** cross-repository references pass every test above; otherwise decision 7 is
   revisited.

## 9. Open questions

1. Whether the compacted string table and the blocks are written in a **canonical order** (strings
   by first use in key order, blocks by key) so a one-field edit changes few bytes in version
   control, or in session order (faster saves). Compaction itself happens at save (§2).
2. Generated key format for new blocks (readable slug from the name, or opaque).
3. Where PatchScript's syntax departs from Nif Script (link kinds, mounts, keys).

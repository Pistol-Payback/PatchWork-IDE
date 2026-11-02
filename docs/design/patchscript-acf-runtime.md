# Design (for review): PatchScript over delivered ACFs — traits-style values, compact blocks, islands

- **Status:** proposed, for the owner's review. Nothing here is built unless marked ✅.
  Reviewed by Astra (2026-11-02, at `aa4ad8b`); the changes adopted from that review are folded
  in and listed in §12.
- **Date:** 2026-11-02
- **Refines:** [acf-binary-encoding](acf-binary-encoding.md) §2 (values, string table) and §6
  (PatchScript over ACF), [ide-canvas-and-acf-plugin](ide-canvas-and-acf-plugin.md) §6 (the code
  system stays in the IDE), the [patchscript](../contracts/patchscript.md) contract's handles and
  runs, and [clone-merge-build](clone-merge-build.md) (clones and merges, ADR 0018).
- **Read first:**
  - Nif Kit (`J:\NifKit\NifKit`): `docs/specs/builtin-scripts.md` ("Registered objects and
    properties": `Entry.GetInt("/shaderFlags")`, `Count`, `SetInt`…; scope enforcement at
    acceptance), `crates/nif-core/src/fields.rs`, `crates/nif-core/src/traversal.rs`.
  - Plugins Plus (`J:\MSVC repos\VP-Private\nvse_plugin_example`): `AuxVars.h` (`AuxValue`: a
    16-byte tagged union), `TraitMap.hpp` (`Fixed_TraitMap`: an inline array that becomes a map;
    shared copies), `FixedString.hpp` (interned strings), `ExtendedForm.hpp` (traits per form),
    `OBS_Traits.hpp` (the Form Traits script functions).
  - PatchWork: `crates/pw-core/src/acf.rs` (`ConceptFile`, `Block`), `registry.rs`,
    `crates/pw-script/src/document.rs` (the handle member table), `crates/pw-host/src/scripts.rs`
    (runs, apply, undo), `crates/pw-store/src/mount.rs`.

## 0. Owner direction (2026-11-02)

1. **The IDE delivers the ACF to the script.** The ACF loader, the in-memory model, the block
   registry, traversal, validated edits and the session machinery are the IDE's (`pw-core`,
   `pw-store`); the IDE already has everything a script needs. The `acf` plugin is the ACF
   visualizer (its renderers, panels and `acf:*` functions); a script never needs it loaded.
2. **Scripts traverse block by block through their scope**, as Nif Script does: `Scope Block`
   gives `this` each captured block, `Scope File` each document, `Scope Run` a scratch document.
3. **Values of plugin block types are read like Plugins Plus traits**: a few generic, indexed
   accessors on every block (has / size / type / get / set), not per-type commands. Registration
   gives the compiler the schema, so it can check and optimize what NVSE resolves at run time.
4. **Blocks are stored like traits**: interned keys, a small tagged union of primitive values,
   small inline maps. This is the in-memory half of the binary ACF.
5. **Islanding is one step of a run, not the foundation.** When the user generates an island for a
   script, an ACF carries the island's location and mapping.
6. **Registration, not extension.** Plugins register block types into the IDE's registry; no
   plugin extends another plugin's existing type, and plugins do not register per-type script
   methods to read their own values.

## 1. Who owns what

| Piece | Owner | Notes |
|---|---|---|
| Block registry (types, fields, links, roles, ancestry, permanent numbers) | IDE: `pw_core::registry`, built from every block pack by `pw-plugins` | Plugins contribute data only |
| ACF codec, in-memory model, validation, validated edits | IDE: `pw_core::{encoding, acf, edit}` | |
| Sessions: mounts, revisions, handles, two-phase save | IDE: `pw_store::mount` | |
| **Traversal** (one bounded walk: ownership tree, link kinds, incoming) | IDE: a new `pw_core::traversal` | Today it is written three times: `acf:walk` in the `acf` plugin, `walk` in `pw-script`'s `document`, `owners`/`ownerships` in `pw_core::acf`. All three move onto it. |
| Code system: claims by role, membership, crossings, **islands**, clone, merge, impact | IDE: `pw-isolate`, `pw-impact`, the VCS adapter | Reads fields by role, never by name (C6 ✅) |
| PatchScript engine (parser, compiler, VM, forms, catalogue) | IDE: `pw-script` (sys.script) ✅ | Depends on `pw-core` only |
| Delivering a document to a run, apply, undo | IDE: `pw-host::scripts` ✅ (to be moved onto sessions, §2) | |
| Drawing ACFs, the Concept Tree and Block Details, `acf:*` | `acf` plugin | The visualizer; scripts do not call through it |
| Types, roles, profiles, functions with real logic | Each plugin | e.g. `patchwork-architecture` |

## 2. How a run receives its ACF

```text
capture target       selection of the open ACF │ the open ACF │ the Work Space's ACFs │ scratch │ an island (§6)
open                 the IDE opens (or reuses) the document's session: one revision, one registry
candidate            a copy-on-write candidate of the session's model (§5): unchanged blocks are shared
run                  Scope Block: this = each captured block │ Scope File: this = the document │ Scope Run: scratch
                     reads anywhere in the document (and, when asked, one hop into a mount: read only)
                     writes only to the candidate
accept               validate (block model) → scope check (below) → pending (Apply / Discard)
apply                admitted through the session (revision current, disk baseline unchanged) → Undo
```

- **Scope check (restored from Nif Kit; first, S0).** The captured scope is either
  `AllBlocks` (a file or Work Space run) or `Selected(keys)`, and `Selected([])` stays empty: it
  never widens to the whole file (today `pw-host::scripts` turns an empty block selection into
  every block). Before a candidate is offered for Apply, its **complete delta** against the
  session revision is checked: a change to a block outside `Selected(keys)`, or to the roots or
  topology under that scope, refuses the candidate (`script.scope-violation`). Traversal may read
  outside the selection; it grants no write. Astra reproduced the gap on today's VM: selecting
  only `f1`, following its `calls` link to `u2` and setting `u2.label` is accepted.
- **Registered functions read the candidate (S0).** Today a read function such as `acf:info(Path)`
  opens the saved file, so a script that edited a block and then calls it sees stale data. The
  host passes a **host-owned read view** of the run's candidate (with its revision) through the
  function boundary; a function never reopens the run's document by path. Mandatory acceptance
  test: edit a link, call a registered read function, and check that it sees that exact candidate
  and revision.
- **One writable document per invocation** (unchanged from acf-binary-encoding §6); documents of
  a multi-document run still run one at a time, each its own candidate.

## 3. Reading and writing values: trait-style accessors

### What Plugins Plus does

`OBS_Traits.hpp` registers a handful of generic functions over any form. A trait is always a
vector of tagged values (a single value is a vector of one), so every function is an index into
it:

| Plugins Plus (alias) | Arguments | Returns |
|---|---|---|
| `HasFormTrait` (`TR_Exists`) | form, trait | 1 if present |
| `GetFormTraitSize` (`TR_Size`) | form, trait | number of values |
| `GetFormTraitType` (`TR_Type`) | [index], form, trait | the value's tag (−2: missing or out of range) |
| `GetFormTrait` (`TR_Get`) | [index], form, trait | the value, in its own type |
| `SetFormTrait` (`TR_Set`) | value, [index], form, trait | sets it |
| `…TraitOverwrite` (`TRO_*`) | as above, plus linked form, slot, priority | per-relationship values |

### PatchScript members

Every field is a **sequence of values**: a scalar field holds 0 or 1 value, a list field holds
any number (bounded). One rule covers both, as one `AuxVector` covers both.

| Member | Like | Type | Notes |
|---|---|---|---|
| `B.Has(f)` | `HasFormTrait` | bool | present (an empty list is present) |
| `B.Size(f)` | `GetFormTraitSize` | int | 0 when absent; 1 for a set scalar |
| `B.TypeOf(f [, i])` | `GetFormTraitType` | string | `string`, `int`, `float`, `bool`, `block`, `json`, or `none` when missing or out of range |
| `B.Get(f [, i])` | `GetFormTrait` | the field's type | index defaults to 0; fails the run when missing (use `Has` / `Size` first) |
| `B.GetString / GetInt / GetFloat / GetBool(f [, i])` | Nif Kit's typed getters | that type | for fields whose type the compiler cannot know (open fields, dynamic names) |
| `B.Set(f, v [, i])` | `SetFormTrait` | — | checked against the field's declared type; `i == Size` appends to a list |
| `B.Append(f, v)`, `B.RemoveAt(f, i)`, `B.Clear(f)` | — | — | lists; `Clear` removes the field (an optional field becomes absent) |
| `B.LinkCount(l)`, `B.Link(l, i)` | the same pattern for links | int, block | targets in this document |
| `B.GetLinks(l)`, `B.SetLinks(l, bs)`, `B.AddLink(l, b)`, `B.Incoming(l)` | — | ✅ today | unchanged |
| `B.Field(f)`, `B.SetField(f, v)` | Nif Kit's raw JSON | json | ✅ today; kept as the explicit JSON form (open JSON values, whole lists) |

`Id`, `Name`, `Type`, `Is(t)`, `Rename`, and the `file` members stay as they are (contract table).
Loops are plain indices: `for i in 0..B.Size("paths")`. `walk(root, kind)` stays for traversal
across the graph and moves onto `pw_core::traversal`.

Not carried over: `TRO_*` (values on a relationship with a priority fallback). A relationship
that needs data is a block, as a Stitch is.

## 4. The compiler: checked and optimized through the registry

NVSE resolves a trait name at run time; PatchScript knows the schema at compile time.

- **Static block types.** A block expression has a static type when the compiler can know it:
  - `this` in `Scope Block`: the action's `blockTypes` (their closest common ancestor; `All` gives
    `core.abstract`), or an explicit `Scope Block architecture.system`;
  - `B.Link(l, i)`, `B.GetLinks(l)`: the link's declared `targets` (closest common ancestor);
  - `B.Incoming(l)`: the **sources**, not the targets (`column.Incoming("columns")` returns
    tables): the closest common ancestor of every type that declares a link `l` whose targets
    admit `B`'s type; with no declaring type known, `core.abstract`;
  - `file.NewBlock(t, id)` with a literal `t`: `t`;
  - inside `if B.Is("t")` (literal), `B` is narrowed to `t` in that branch.
  Otherwise its type is `core.abstract`, and every access is checked at run time.
- **Field resolution.** With a literal field name and a known static type, the compiler resolves
  the name to its permanent member (`MemberRef`: declaring plugin, declaring type number, member
  number; a member number alone is not unique: `code.symbol.qualifiedName` and its subtype
  `code.function`'s `signature` are both member 1), then to that member's **dense slot** in the
  type's effective descriptor, and emits a direct access op on the slot. An unknown name is a compile error (`script.unknown-field`); a value
  of the wrong type passed to `Set` is a compile error (`script.field-type`); `Get` returns the
  declared type instead of `json`. Inherited fields resolve through ancestry.
- **Dynamic access.** A computed field name, an open field (`openFields`) or a block whose type
  is only `core.abstract` compiles to a lookup op: the name is interned once per run, resolved
  through the block's type at run time, and cached per (type, name).
- **Ops.** The VM gains `GetMember { member, index }`, `SetMember { member, index }`,
  `SizeMember { member }` (direct), and the `…Dyn` forms (lookup). Neither builds JSON: values move
  between the block store and VM registers as the 16-byte values of §5.
- **Roles.** A script may also name a field by role (`B.Get(role:"code")`, resolved through
  `Registry::field_for`), so a script over claims works on any pack that declares the role. (Open
  question: syntax.)

## 5. Blocks in memory: traits-style storage

### Today

```rust
ConceptFile { schema_version, roots: Vec<String>, blocks: Vec<Block> }
Block { id: String, ty: String, name: Option<String>,
        fields: serde_json::Map<String, Value>,      // a heap String per key, ~32-byte values
        links: BTreeMap<String, Vec<String>> }        // labels and targets as Strings
```

Every key is a heap `String` repeated in every block, values are JSON values, lookups compare
strings, and a script run clones the whole document.

### Proposed (safe Rust; no `union`)

```rust
/// 16 bytes, Plugins Plus's AuxValue: a tag and an 8-byte payload. Covers every wire value tag
/// (acf-encoding): signed and unsigned (values above i64::MAX), exact float bits, null.
enum Value { Null, Bool(bool), Int(i64), UInt(u64), Float(f64 /* exact bits */), Str(Sym),
             Bytes(BlobIx), Json(JsonIx) }
/// A link target: a block of this document, or a qualified block in a mounted repository.
enum Target { Local(BlockIx), Mounted(MountIx, Sym /* key */) }

struct Block {
    key: Sym,                 // the authored key, interned
    ty: TypeIx,               // index into the document's type table (u64 identity on disk)
    name: Option<Sym>,
    members: Slots,           // indexed by the type's dense slot (MemberRef -> slot, §4)
    open: Option<Box<[(Sym, Values)]>>,   // openFields only
}
/// One member's values. Absent and empty stay distinct (absent, present-with-default and null
/// are distinct on the wire).
enum Values { Absent, Empty, One(Value), Many(Box<[Value]>), Links(Box<[Target]>) }

/// The resident model: an immutable shared base plus a small edit overlay per candidate.
struct Document { base: Arc<Base>, overlay: BTreeMap<BlockIx, Arc<Block>>, added: Vec<Arc<Block>>,
                  removed: BTreeSet<BlockIx> }
struct Base { strings: Interner, types: TypeTable, blocks: Box<[Block]>, roots: Box<[BlockIx]>,
              json: Vec<serde_json::Value>, blobs: Vec<Box<[u8]>> }
```

- **Keys are slots.** A field or link is addressed by the dense slot its full `MemberRef` gets in
  the type's effective descriptor (permanent numbers come from the pack ledgers); names are looked
  up in the registry only for display, JSON and dynamic access.
- **`Slots` is a prototype decision, not fixed.** Today's architecture ACF has 217 blocks: 183
  hold at most one field and 110 have no links. Candidates to measure: a sparse sorted
  `(slot, Values)` array per block; a dense array for types whose blocks fill most slots; and
  Plugins Plus's inline-then-map (`Fixed_TraitMap`). Eight inline entries in each of two maps per
  block would mostly hold nothing.
- **The registry decides the variant.** A field's `FieldType` (`String`, `Int`, `Float`, `Bool`,
  `StringList`, `Json`) fixes its value kind, checked once at decode or edit.
- **Strings are interned** per document (Plugins Plus's `FixedString`, case-sensitive), matching
  the binary file's string table (acf-binary-encoding §2): equality is an index compare.
- **Shared base, small overlay** (`Fixed_TraitMap`'s `isCopy`): a script candidate, an undo
  snapshot or an island's ACF is the session's immutable base plus an overlay of the blocks it
  changed, added or removed. Cloning a `Vec<Arc<Block>>` still copies one handle per block;
  the overlay copies nothing for unchanged blocks.
- **Selective reads.** Today `View::open` reads every byte, decodes every block and scans every
  link to build incoming adjacency, so a first `get` costs the same as a full load (Astra: about
  32 ms for a synthetic 20,000-block graph in either encoding, though binary is 0.83 MB against
  2.14 MB). Read views use the block directory and key index to decode only what `get` and forward
  traversal touch, and build incoming adjacency on first use. A verified selective read needs an
  integrity unit smaller than the one checksum on the Blocks section: **checksummed pages** of
  block records (format version 2).
- **File boundaries follow ownership.** Self-describing descriptors cost a fixed amount per type
  per file (the 12-block AWS example is 157% of its JSON; the 217-block architecture graph is
  50%). Keep one ACF per repository (acf-binary-encoding decision 7) and do not split one graph
  into many small files.
- **JSON stays at the edges**: projection, `acf:pull` / `push`, `Field` / `SetField`, and open
  JSON values (atomic, in the `json` arena).
- **Cost of the change.** Everything that reads `Block.fields` or `links` today switches to
  accessor methods over the registry. That is why it lands with the binary cutover
  (acf-binary-encoding §8), measured under cutover gate 4 (memory, decode, one-field edit), not
  on its own. Size targets are set before measuring, as that gate requires.

## 6. Islands as a step of a run

A script normally runs on a delivered ACF (§2). When the user asks for an island (or an action
requires one), islanding is one more step before the run:

1. **Plan.** The IDE's code system (`pw-isolate`) turns the selected Systems into an island:
   closed under ownership, `together` or `separately`, its boundary as inbound and outbound
   Stitches, its files and items from claims read by role (C6 ✅), and what it cannot map.
2. **Clone.** The VCS adapter copies the island's files into a new folder and records each file's
   exact-byte identity `(sha256, byteLength)` as the merge base (ADR 0018).
3. **Record.** The island's own copy of the ACF (narrowed to the island's blocks) carries an
   **island record**: one block of a type in the IDE's built-in pack (proposed `core.island`):
   fields `folder`, `mode`, `originRoot`, `originChange`, `base` (the `snapshot-json-v1`
   manifest's identity); links `members` → the Systems; and per member System its cloned paths
   and items. Planning and enforcement are recorded **separately**, because they differ (today
   the Rust pack carves items out of files, but its build unit is the whole library package;
   methods on re-exported types stay reachable; function-level extraction is unsupported):
   `selectedItems`, `buildClosure` (what the build actually includes), `configuration` (features,
   target, pack and tier), `enforced` (boundaries the build or sandbox enforces, with tier),
   `unresolved` (crossings the pack could not resolve), `setAside` (tests not run, and why).
   The origin's ACF is not touched: a run never churns the real architecture file.
4. **Run.** The script receives the island's ACF like any other (§2). File access inside the
   island folder (read and write text, list, create, remove; confined to the folder, bounded) is
   a later handle (§8, S6), not part of the first island step.
5. **Apply = merge.** Bringing the island back is ADR 0018's three-way merge with its preview.
   The preview **re-cuts the prospective merged bytes** before anything lands, so a newly
   undeclared crossing refuses the merge (conflicts, new crossings, stale evidence, tests to
   re-run); after Apply the index is refreshed. Discard deletes the island folder; nothing reached the origin.

## 7. Engine changes (against what is built)

| Where | Change |
|---|---|
| `pw-script/src/document.rs` | Add the §3 members to `MEMBERS`; `Kind` gains `Int`, `Float`, typed `Block(type)`; `Field`/`SetField` stay |
| `pw-script/src/compiler.rs` | Static block types (§4), field resolution by registry, `script.unknown-field`, `script.field-type`, narrowing by `Is` |
| `pw-script/src/vm.rs` | `GetMember` / `SetMember` / `SizeMember` and their `…Dyn` forms; per-run name interning and (type, name) cache |
| `pw-script` walk | Calls `pw_core::traversal`; the `acf` plugin's `acf:walk` does too |
| `pw-host/src/scripts.rs` | Runs open the document's session (`pw_store::mount`) and take a candidate from it; scope check at acceptance; read functions get the candidate for the run's document |
| `pw_core` | New `traversal` module; field roles in the effective descriptor or an analysis-schema identity (`encoding.rs`, S3); later (with the cutover) the §5 model behind accessor methods |
| `pw-isolate` + VCS adapter | Island plan → clone → island ACF with its record (§6) |
| Contracts | `patchscript.md` (handles table, runs, diagnostics), `block-model.md` (the island type), `acf-encoding.md` (in-memory model note); Lean: the scope check as an invariant on accepted candidates |

## 8. Phases

| Phase | Delivers | Depends on |
|---|---|---|
| **S0 Scope and candidate reads** | `AllBlocks` / `Selected(keys)` with `Selected([])` empty; complete-delta scope check before Apply; runs on session candidates; host-owned read views through the function boundary; the mandatory acceptance test (§2) | — |
| **S1 Accessors** | §3 members over today's model; static types (`Incoming` by sources) and field resolution to `MemberRef` and slot (§4); tests ported from Nif Kit's typed-field tests | S0 |
| **S2 One traversal** | `pw_core::traversal`; `walk`, `acf:walk` and ownership on it | — |
| **S3 Semantic descriptors** | field roles (and other analysis semantics) in a versioned effective descriptor or a separately checked analysis-schema identity; a change invalidates bindings, island plans and affected evidence (§11) | — |
| **S4 Compact blocks** | prototype `Slots` layouts, the base-plus-overlay model and selective reads with checksummed pages (§5), measured against today's implementation; then direct ops without JSON | the binary cutover (E3) |
| **S5 Islands** | plan → clone → island ACF with record → run → merge preview | ADR 0018 clone and merge phases |
| **S6 Files in islands** | a folder/file handle confined to the island | S5 |
| **S7 Pack routing and capabilities** | packs declare file types, dialects, ecosystems, selector prefixes and the operations they support; the IDE routes through the registry (§11) | — |

## 9. Not doing

- **Per-type script methods for reading a plugin's own values.** The accessors cover every type.
  A plugin still registers functions for real logic (add a Stitch while checking its rules).
- **Extending another plugin's type.** Plugins register their own types; subtyping (`extends`)
  stays the way to specialize.
- **Plugin-registered scopes for ACFs.** Scopes stay `Block`, `File`, `Run`, `Configure`,
  `Function`. Handles for other file types (a language pack's source files) are a later, separate
  design.
- **`TRO_*`-style values on links.**

## 10. Open questions

1. `TypeOf` returns names (`"int"`) or numbers (NVSE returns codes)?
2. `Set(f, v, i)` with `i > Size`: an error (proposed), or pad?
3. Static typing of `this`: closest common ancestor of `blockTypes` (proposed), or require
   `Scope Block <type>` for checked access?
4. Syntax for role-based access (`B.Get(role:"code")` or a separate `B.GetRole("code")`).
5. The island record's type: `core.island` in the IDE's built-in pack (proposed), or a type of the
   testing plugin, next to its session types?

## 11. Code mapping: claims in the ACF, facts outside, packs by file

**In the ACF: claims only.** A block's claims are authored strings in fields that carry a role
(C6 ✅): `code` (file globs `crates/x/**`, item selectors `crates/x/src/lib.rs#helper` and
`rust:pw_isolate::code::glob_match`), `symbol` (an Endpoint's exact item), `packages` (an external
System's `cargo:tauri`). The ACF holds no spans, lines or syntax.

**Outside the ACF: derived facts, rebuildable.** `.patchwork/index/bindings.json` (where each
selector last bound: path, line, fingerprint; a selector that stops binding is *lost*, with
candidates, never rebound silently), the code index (`pw-index`), and later the derived code ACF
(`.patchwork/index/code.acf`, `patchwork-code` types: regenerated, never merged;
acf-binary-encoding §7).

**Custom types map through roles.** The code system asks the registry which field of a block's
type has the `code`, `symbol` or `packages` role (`Registry::field_for`); it never names a type
or a field. Any plugin's type that declares a `code` field gets membership, crossings, islands
and impact; subtypes inherit the role.

**The file chooses the language.** A System has no language; its claimed files do. The IDE
expands claims into files, routes each file to its language pack (cut: items, symbols,
references, calls; binding item selectors), and derives membership and crossings from the
results without language knowledge. A qualified selector names its pack by prefix (`rust:`).

**Gap: routing.** Routing is hard-coded today (`.rs` → the Rust pack: `crates/pw-index/src/lib.rs`;
the selector parser knows `rust:` explicitly: `crates/pw-isolate/src/code.rs`), and only Rust has
a pack; other files map by whole file. Proposed: a pack's manifest declares its file types,
dialects (a SQL file is PostgreSQL or SQLite by project configuration, not by extension),
ecosystems (`cargo`, `npm`) and selector prefix, and the IDE routes files and selectors through
the registry, as it routes files to render plugins. Phase **S7**.

**Capabilities per operation.** A `code` role makes a field discoverable for membership; it
does not make a System islandable (island roots separately need a crossing-side type or a group
holding one: `pw_isolate`'s `can_root`) or testable. A pack declares, per operation, what it
supports: **map** (bind claims to items), **resolve** (dependencies and crossings), **reproduce**
(build or recreate the unit: a crate, a database schema) and **isolate** (run tests with
boundaries enforced). The IDE offers each feature only where the needed operations exist: a
database schema diagram works with map and resolve alone.

**Semantic identity (S3).** The effective descriptor's hash covers value kinds and requiredness
but not field roles: two registries differing only in whether a `stringList` field is `code` or
`packages` encode identical descriptors (Astra), yet the code system reads them differently.
Roles, and any other semantics analysis depends on, go into a versioned descriptor or a separate
analysis-schema identity; a change invalidates bindings, island plans and the evidence that
relied on them (rule 5: stale evidence is marked stale).

**Stress case: databases.** A database pack declares `db.schema`, `db.table`, `db.column`,
`db.foreign-key` (a block with source and target column links, ordering and delete behaviour),
`db.trigger`, and so on; the VM names none of them, and generic scripts traverse them at once. A
PostgreSQL pack binds them to DDL files, migrations and catalog identities (map, resolve); a
schema that lives in a running database rather than in files is a claim the pack resolves
against a connection, recorded with its source like any derived fact. Reproducing or testing a
particular database configuration is a separate capability, claimed only when the pack has it.

## 12. Review: Astra, 2026-11-02 (at `aa4ad8b`)

Ratings: code tracing and isolation **7/10**, block extension and flexibility **8/10**,
performance and compaction **6/10**. Adopted:

| Finding | Where it changed |
|---|---|
| Writes outside the selected block are accepted; an empty selection widens to the whole file | §2 scope check; phase S0 first |
| Read functions open the saved file, not the candidate | §2 host-owned read views; mandatory acceptance test |
| A role change does not change the descriptor hash | §11 semantic identity; phase S3 |
| Island planning and enforcement differ (package build unit, reachable re-exported methods) | §6 record fields; merge preview re-cuts merged bytes |
| A member number is not unique across a subtype | §4 `MemberRef` → dense slot; §5 keys are slots |
| `Incoming` returns sources, not targets | §4 static types |
| `code` role ≠ islandable ≠ testable; routing hard-coded | §11 capabilities per operation, routing by file type and dialect |
| First `get` decodes the whole file | §5 selective reads, lazy incoming adjacency, checksummed pages |
| Inline maps mostly empty; `Vec<Arc<Block>>` clone copies handles; `u64`, absent vs empty, mounted targets | §5 prototype `Slots`, base plus overlay, `UInt`, `Values::Absent`/`Empty`, `Target::Mounted` |
| Small files pay for descriptors | §5 file boundaries follow ownership |

Measured by Astra (release build, warm cache, `View::open` + first `get`): the 217-block
architecture graph 0.50 / 0.53 ms JSON vs 0.57 / 0.59 ms binary (p50 / p95); a synthetic
20,000-block graph 31.9 / 36.2 ms vs 32.4 / 38.4 ms. All four current ACFs round-trip exactly.

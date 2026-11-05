# Design (for review): PatchScript over delivered ACFs — traits-style values, compact blocks, islands

- **Status:** proposed, for the owner's review. Nothing here is built unless marked ✅.
  Reviewed twice by Astra (2026-11-02: at `aa4ad8b`, mostly against the built code; at `2f914d3`,
  as a future design; a third time at `bf2de79`) and twice by Fable (at `c6509d9`, and at
  `bf2de79`); the changes adopted
  are folded in and listed in §12. Owner decisions are recorded in §10 and §12; what stays open (§10
  questions 1–4) is naming and syntax that can wait for implementation.
- **Date:** 2026-11-02
- **Amended by ADR 0031 (owner, 2026-11-05):** block types are flat. There is no `extends`, and
  "subtype" and "inherited" below are superseded. A static type is exactly one block type: a block type
  tag classifies and proves no fields, and matching reads block type tags.
- **Accepted amendment (owner, 2026-11-05; not yet implemented):** direct named fields,
  nullable values with explicit presence checks, and block type hashes for compiled offset bindings.
  These parts of §3/§4 are now governed by the [PatchScript contract](../contracts/patchscript.md#direct-fields-and-nullable-values-accepted-not-yet-implemented)
  and ADR 0030's amendment; other proposed parts keep their status above.
- **Stored form (owner, 2026-11-05):** an ACF is binary and JSON is import and export only. "Cutover" in the review records below is history, not a pending gate.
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
   `pw-store`); the IDE already has everything a script needs. The `acf-graph` plugin is the ACF
   visualizer (its renderers, panels and `acf:*` functions); a script never needs it loaded.
2. **Scripts traverse block by block through their scope**, as Nif Script does: `Scope Block`
   gives `this` each captured block, `Scope File` each document, `Scope Run` a scratch document.
3. **Values of plugin block types are read like Plugins Plus traits**: a few generic, indexed
   accessors on every block (has / size / type / get / set), not per-type commands. Registration
   gives the compiler the schema, so it can check and optimize what NVSE resolves at run time.
4. **Blocks are stored like traits**: interned keys, a small tagged union of primitive values,
   and, per block, a **dense array of its type's slots** (owner, agreeing with Fable: no per-block
   maps). This is the in-memory half of the binary ACF.
5. **Islanding is one step of a run, not the foundation.** When the user generates an island for a
   script, an ACF carries the island's location and mapping.
6. **Registration, not extension.** Plugins register block types into the IDE's registry; no
   plugin extends another plugin's existing type, and plugins do not register per-type script
   methods to read their own values.
7. **New types only when needed; the adding plugin owns the stack; interactions are accepted
   (owner, 2026-11-02).** An ACF is handled by a few language plugins. A plugin adds a block type
   only to represent a paradigm the default types cannot; when it does, it owns the whole stack:
   it decides how its types interact with every other type. Interactions between different
   plugins' types are declared by a simple per-plugin **whitelist** ("this plugin accepts these
   block types"); types that meet without a declared interaction are a **conflict** (§13).

## 1. Who owns what

| Piece | Owner | Notes |
|---|---|---|
| Block registry (types, fields, links, roles, ancestry, permanent numbers) | IDE: `pw_core::registry`, built from every block type pack by `pw-plugins` | Plugins contribute data only |
| ACF codec, in-memory model, validation, validated edits | IDE: `pw_core::{encoding, acf, edit}` | |
| Sessions: mounts, revisions, handles, two-phase save | IDE: `pw_store::mount` | |
| **Traversal** (one bounded walk: ownership tree, link kinds, incoming) | IDE: a new `pw_core::traversal` | Today it is written three times: `acf:walk` in the `acf-graph` plugin, `walk` in `pw-script`'s `document`, `owners`/`ownerships` in `pw_core::acf`. All three move onto it. |
| Code system: claims by role, membership, crossings, **islands**, clone, merge, impact | IDE: `pw-isolate`, `pw-impact`, the VCS adapter | Reads fields by role, never by name (C6 ✅) |
| PatchScript engine (parser, compiler, VM, forms, catalogue) | IDE: `pw-script` (sys.script) ✅ | Depends on `pw-core` only |
| Delivering a document to a run, apply, undo | IDE: `pw-host::scripts` ✅ (to be moved onto sessions, §2) | |
| The ACF functions (`acf:info/get/find/walk/links/pull/push/set/remove/convert`, later `diff/merge/rekey`) | IDE, auto-registered (owner, 2026-11-02) | Names unchanged; built in H1 (`pw_host::acf`), reserved, over one session per file |
| Drawing ACFs, the Concept Tree and Block Details, view functions (`acf-graph:highlight/mark/unmark/layers`) | `acf-graph` plugin | The visualizer; it may register more functions but need not |
| Types, roles, profiles, functions with real logic | Each plugin | e.g. `patchwork-rust` |

**ACF functions are the IDE's (owner, 2026-11-02).** The host reserves each foundation
function id at startup (before plugins load), so the CLI and PatchScript resolve the same
registered implementation with or without the visualizer; a plugin registering a reserved id is
refused (`plugin.function-reserved`). The IDE owns the script language and the
ACF foundation, so it auto-registers the ACF functions itself: `acf:info`, `get`, `find`, `walk`,
`links`, `pull`, `push`, `set`, `remove`, `convert`, later `diff`, `merge`, `rekey`, implemented
over `pw_core` and `pw_store` (one traversal, sessions, validated edits). Their names stay
`acf:*`, so scripts, agents and docs do not change; the IDE reserves those names. The `acf`
plugin is the visualizer: its renderers, profiles, panel content and view functions
(`acf-graph:highlight`, `mark`, `unmark`, `layers`). As a plugin it *could* register more functions, but
it does not have to, and the foundation ones are not its. Consequences: architecture edits
(AGENTS rule 4) work with no native plugin loaded, so the hand-written `patchwork acf set / remove
/ convert` subcommands become thin forwards to the IDE's functions; scripts reach every ACF
function without the plugin.

**The derived code ACF is a cache.** It lives under `.patchwork/index/`, git-ignored, rebuilt
from bindings and the packs; it is never merged, never the identity of anything, and is outside
the merge, fidelity and canonical-order rules that apply to authored ACFs (Fable).

**ACF is the common graph, not the store of everything.** Users, agents, scripts and renderers
navigate ACFs. Authored architecture, ownership claims, declared Endpoints and Stitches live in
them; a derived ACF is a versioned projection of code or database facts. Source bytes stay with
their repository, catalog snapshots with their provider, executable environments with the island
runner, Run receipts with the evidence store, and merge ancestry with version control (as the
Work Space definition is its own config file and ACF only presents it, ADR 0018 amendment 1).

## 2. How a run receives its ACF

```text
capture target       selection of the open ACF │ the open ACF │ the Work Space's ACFs │ scratch │ an island (§6)
open                 the IDE opens (or reuses) the document's session: one revision, one registry
candidate            a copy-on-write candidate of the session's model (§5): unchanged blocks are shared
run                  Scope Block: this = each captured block │ Scope File: this = the document │ Scope Run: scratch
                     reads anywhere in the document, and across composed files within the
                     cross-file hop budget (§14): read only
                     writes only to the candidate
accept               validate (block model) → scope check (below) → pending (Apply / Discard)
apply                admitted through the session (revision current, disk baseline unchanged) → Undo
```

- **Scope check (restored from Nif Kit; first, S0).** The captured scope is either
  `AllBlocks` (a file or Work Space run) or `Selected(keys)`, and `Selected([])` stays empty: it
  never widens to the whole file (today `pw-host::scripts` turns an empty block selection into
  every block). Before a candidate is offered for Apply, its **complete delta** against the
  session revision is checked against the write authority of S0 decision 1 (below, which is
  authoritative): a change to a block outside `Selected(keys)` refuses the candidate
  (`script.scope-violation`), and so does a structural change (adding, deleting or rekeying
  blocks, ordered links, ownership, roots) unless the action declares `structural: true` and the
  placement and graph checks pass. Pinned test: adding an owned child under a selected block is
  refused by default and admitted with structural authority. Traversal may read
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
- **Every analysis result carries its coverage.** `truncated: false` says a walk hit no limit;
  it does not say the answer holds outside what was searched. A result, and above all a negative
  one ("no caller", "no crossing", "unused"), names its **searched universe** (which documents,
  roots and mounts, at which generations) and whether it is complete there or unknown beyond it.
  Example: in a clone of Billing, `Incoming(close)` is empty, but Reporting in the origin calls
  `Billing.close`; the result is "none in this clone; unknown in the origin". Anything that
  authorizes a change from an absence (a merge preview, an Apply, a "safe to remove") needs a
  complete answer over the consumers it affects, or reports that it cannot establish one.
- **Coverage is a frontier, not a path property** (Astra, third review). An empty result has no
  path that could cross a warned reference, so coverage cannot be read off returned paths. A
  query's coverage lists every **source that could contribute** to its answer and what happened
  to each: searched (at which generation), **unavailable** (file missing, plugin missing, external
  collapsed, a lookup failed), or out of budget. Example: Reporting.acf can call `Billing.close`
  but Reporting is unavailable; `Incoming(Billing.close)` returns nothing, and its coverage names
  Reporting as unsearched, so a merge preview withholds "safe to remove". The same frontier
  governs island exclusions, reverse indexes (an index published without a source covers less,
  and says so), merge previews and script Apply. A renderer hiding an edge never changes it.
- **First acceptance case** for the whole design: *remove `Billing.close` while Reporting is
  unavailable.* The CLI explains which caller population is unsearched, the island keeps that
  unknown, the merge preview withholds its safe-removal conclusion, and reopening the graph in a
  different renderer gives the same answer.

### Decisions S0 must settle first

1. **Write authority** (Fable's second pass, narrowed by Astra's third review for v1).
   `Selected` binds **stable identities** in **one authored home file** and its captured
   generation; qualified keys (other files) may be read and traversed, never selected, and a
   composition or the Work Space ACF grants read scope only. Under `Selected(keys)`:
   - **Scalar edits** (fields and name) of selected blocks are allowed by default.
   - **Structural edits need explicit authority** declared by the action (`structural: true` in
     its catalogue entry, shown before Run): adding blocks (only as owned children placed under a
     selected block), deleting or rekeying selected blocks, changing ordered links, changing
     ownership. Roots change only under `AllBlocks` with structural authority.
   - Another block's incoming relation may change only through a selected block's own links.
   - **Delete and recreate under the same key does not inherit the grant**: the new block is a
     new identity and needs structural authority and the placement rule.
   - Admission compares the **final delta** against the captured generation, including aliases
     and incoming-relation effects. Nif Kit's final scope and topology check is the precedent.
2. **Candidate-view identity and lifetime.** Several edits can happen at one session revision, so
   a read view handed to a registered function names the candidate and its **edit generation**;
   each call sees a fixed snapshot of that generation; the view expires with the invocation. Test:
   two reads separated by a second edit see the two generations.
3. **Read dependencies and incomplete results.** The host records every document, mount,
   registry, index and analysis-schema generation a run consulted (conservatively: everything it
   opened). A function that reads an unavailable source, a query a budget stops, or a provider with
   no stable snapshot yields a qualified result; ordinary reporting may show it, but an Apply that
   depends on a complete answer is refused.
4. **One atomic admission.** Scope, graph rules, the write revision and every consulted read
   generation are validated on the same final candidate, then published once. Today the host
   turns a candidate into edits, applies them in a loop and then saves (`pw-host/src/scripts.rs`,
   `apply`); S0 replaces that with one batch. A failed check or save leaves the candidate pending
   and the session unchanged; a multi-document invocation admits each document atomically and
   reports each outcome (no document is half-applied). Because nothing is atomic **across**
   documents, compositions and the Work Space ACF are **read-only for scripts** (§14) until
   multi-document transactions are designed; a script writes one authored file per invocation.
   S0 runs on today's clone-based candidate; it does not wait for S4.
5. **Refinements (Astra, third review).** Every registered read of the run's document, including a
   call through a plugin adapter, resolves to the same host-owned candidate and edit generation;
   tests cover two reads separated by an edit and an attempt to reuse an expired view. Read
   dependencies record consulted **and failed** lookups, directory and reverse-index coverage
   (the frontier above), shared-acceptance generations and provider snapshots; in v1 a mutation
   that depends on an answer whose completeness cannot be established is refused. Admission
   compares violations **by identity**, not by count per rule: today the host compares counts,
   applies edits in a loop and then saves, so an edit can trade one violation for another of the
   same rule unnoticed; that is the replacement's first regression test. A stale candidate is
   retried only by rerunning; a failed save leaves the candidate pending.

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

**Accepted addition (owner, 2026-11-05; not yet implemented).** Ordinary declared fields use
`B.label` and `B.label = "Updated"` as shorthand for `B.Get("label")` and
`B.Set("label", "Updated")`. Keep explicit `Has`, `Get`, `Set`. Fields should normally be
required (`T`); optional fields expose `T?` when absence has meaning.
`null` denotes absence and clears an optional field, never supplies a primitive default.
`B.label ?? "Untitled"` supplies an explicit, lazily evaluated fallback, not an existence check.
`if B.Has("label") { ... }` explicitly tests presence and narrows the field while it stays
unchanged; a typed `!= null` check also narrows. A present empty string, zero, false or empty
list passes `Has`. Conditions require `bool`: no implicit nullable-presence or truthiness
conversion. `B.Has("enabled") && B.enabled == true` checks present-and-true, with narrowing
on the right side of short-circuit `&&`; `B.enabled ?? false` supplies a boolean fallback.
Braced `if` is accepted
alongside `if ... endif`. Missing required fields and invalid typed values are diagnostics.
See the contract for narrowing invalidation, dynamic access and full rules. These examples
describe the accepted language addition, not the current parser.

No-index `Get` and `Set` operate on the whole field, including a whole list, identically to
dot reads/assignments. Optional no-index reads return null when absent. Explicit indexed
operations and typed getters retain their missing-element/value checks. Computed field names
use explicit methods. The table below describes the accepted target, not today's accessor
defaults; see the contract's current-engine table for the implemented behavior.

Every field is a **sequence of values**: a scalar field holds 0 or 1 value, a list field holds
any number (bounded). This is the indexed-access view, as one `AuxVector` covers both.

| Member | Like | Type | Notes |
|---|---|---|---|
| `B.Has(f)` | `HasFormTrait` | bool | present (an empty list is present) |
| `B.Size(f)` | `GetFormTraitSize` | int | 0 when absent; 1 for a set scalar |
| `B.TypeOf(f [, i])` | `GetFormTraitType` | string | `string`, `int`, `float`, `bool`, `block`, `json`, or `none` when missing or out of range |
| `B.Get(f)`, `B.Get(f, i)` | `GetFormTrait` | whole field `T`/`T?`, or element type | no index: same as dot read, absent optional returns null; explicit index: fails when missing/out of range |
| `B.GetString / GetInt / GetFloat / GetBool(f [, i])` | Nif Kit's typed getters | that type | for fields whose type the compiler cannot know (open fields, dynamic names) |
| `B.Set(f, v)`, `B.Set(f, v, i)` | `SetFormTrait` | — | no index: same as dot assignment, replaces whole field; explicit index: element write, `i == Size` appends to a list |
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

NVSE resolves a trait name at run time; PatchScript uses the registry to bind named fields.
The hash-bound offset design below is accepted (owner, 2026-11-05), not yet implemented.

- **Static block types.** A block expression has a static type when the compiler can know it:
  - `this` in `Scope Block`: the action's `blockTypes` if that is exactly one type, or an explicit
    `Scope Block architecture.system`;
  - `B.Link(l, i)`, `B.GetLinks(l)`: the link's declared `targets` if that is exactly one type and no
    tag;
  - `B.Incoming(l)`: the **sources**, not the targets (`column.Incoming("columns")` returns
    tables): the one type that declares a link `l` whose targets admit `B`'s type, if there is
    exactly one;
  - `file.NewBlock(t, id)` with a literal `t`: `t`;
  - inside `if B.Type == "t"` (literal), `B` is narrowed to `t` in that branch, which covers `t`'s
    templates. `B.Is("t")` classifies and narrows nothing: a flat type can carry that tag with other
    fields.
  Otherwise it is a plain `block`, and every access is checked at run time.
- **Field resolution.** The compiler interns field names in a bounded FixedString pool. For
  `B.label`, or a literal-name accessor with a known static type, it resolves
  `(block type hash, name handle)` to a permanent `MemberRef` (declaring plugin, declaring type
  number, member number) and a typed row binding: byte offset, kind and presence information.
  A member number or field name alone is not globally unique. Required direct fields return
  `T`, optional direct fields `T?`; unknown names are `script.unknown-field` and incompatible
  assignments are `script.field-type`. Names remain
  readable in source; scripts never supply raw offsets. Pool-local handles crossing sessions
  are re-interned by text.
- **Hash bindings.** Types have no version number. A compiled script's header lists the block type
  hash of each dependency. When a plugin session starts (boot, including the restart that applies a
  plugin change) the IDE validates every script and recompiles those that differ, so two branches that
  changed a type differently can't share offsets. One that doesn't compile can't run, and is listed
  with why or hidden. Plugin release versions and plugin-wide flags do not substitute for this. A
  frozen type is the per-file exception (`script.frozen-type`). A validated script stays good for
  the session, so
  statically bound reads do not repeat the check.
- **Dynamic access.** A computed field name, an open field (`openFields`) or a block whose type
  is a plain `block` needs resolution against its **concrete descriptor** at run time,
  cached per (block type hash, name/member), plus the semantic generation for role lookups.
  Runtime-created names are interned within the run's limits. A type name alone is insufficient
  across composed/frozen files. Only the common members share an offset across types (ADR 0031);
  everything else, presence locations, row stride and arenas included, comes from the concrete
  layout. Frozen or incompatible
  records stay inspectable (reads) without typed writes; they cannot use the installed type's
  offsets without binding to their own recorded layout.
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

*(Amended by ADR 0030, built in `pw_core::{strings, layout, document}`: tagless struct rows replace
the 16-byte `Values` slots below, and the pool is per session rather than inside `Base`. The accepted 2026-11-05 amendment replaces §4's per-access script guard
with a hash header validated when a plugin session starts and layouts pinned during execution. The following
dense-slot sketch is historical design, not the current row representation.)*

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
/// `Many` and `Links` index arenas so `Values` stays 16 bytes (a `Box<[Value]>` would make it 24).
enum Values { Absent, Empty, One(Value), Many(ListIx), Links(LinkListIx) }

/// The resident model: an immutable shared base plus a small edit overlay per candidate.
struct Document { base: Arc<Base>, overlay: BTreeMap<BlockIx, Arc<Block>>, added: Vec<Arc<Block>>,
                  removed: BTreeSet<BlockIx> }
struct Base { strings: Interner, types: TypeTable, blocks: Box<[Block]>, roots: Box<[BlockIx]>,
              json: Vec<serde_json::Value>, blobs: Vec<Box<[u8]>> }
```

- **Keys are slots.** A field or link is addressed by the dense slot its full `MemberRef` gets in
  the type's effective descriptor (permanent numbers come from the pack ledgers); names are looked
  up in the registry only for display, JSON and dynamic access.
- **`Slots` is a dense per-type slot array** (owner, agreeing with Fable): the effective
  descriptor already gives every member a dense slot, so a block holds a boxed array of exactly
  its type's slot count (`Box<[Values]>`, 16 bytes per slot), indexed directly by slot, with
  `Values::Absent` for unset members. No keys are stored per block and no map is ever built; a
  the original compiled access was one bounds-checked index behind a descriptor guard
  (superseded by ADR 0030 and §4's hash-bound row access). The cost is
  one 16-byte entry per declared member whether set or not: `architecture.system` declares 10
  members, so 160 bytes per System block; a block of a type with no members holds an empty array.
  Per-block maps (inline or Plugins Plus's vector-then-map) are not worth it for ACF, whose types
  declare their members up front; only `openFields` blocks keep a small side vector of
  `(name, Values)` for undeclared fields.
- **Wide types are bounded.** 200,000 resident blocks of a type with 1,000 declared members cost
  3.2 GB of slots alone. Slot arrays are **instantiated on demand** (a one-block `get` decodes one
  record, never a type's whole population), the aggregate of resident slots and pinned
  generations is budgeted, and fixture C includes a wide, mostly empty plugin type.
  `size_of::<Values>()` is checked on every supported target.
- **Measured in S4:** total resident cost (arrays, arenas, indexes) against the budgets. A sparse
  fallback for wide, mostly empty types is **a later owner decision**, taken only on S4's
  measurements.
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
  block records. There is **one** format version: it carries the pages, the fences and the
  fixed-width indexes below together, and a change to it updates every file at once (rule 10).
- **The whole seek path is bounded.** Paged records alone do not bound a cold `get`: the string
  table, the sorted key entries and the block directory are variable length, so finding one record
  could still scan them. The format specifies a bounded top-level directory, key pages with
  fence keys, addressable string pages, and block-directory restart offsets (or fixed-width
  entries); metadata and records are verified from one immutable generation; a one-key lookup has
  a maximum byte and page budget.
- **Reverse queries at scale.** Lazy incoming adjacency makes the first reverse query a full scan,
  paid again by every fresh CLI process, and a half-built index could make a high fan-in Endpoint
  look unused. Large derived graphs publish a **generation-bound reverse index** with the forward
  data (or persist one on first demand); candidates apply their edge additions and removals over
  it; until the relevant index is complete, `Incoming` reports incomplete coverage (§2).
- **Overlays need their own arenas and limits.** A candidate may add strings, open JSON values and
  roots, so the overlay holds candidate-local arena additions, root edits, tombstones and index
  deltas, not only changed blocks. Small overlays can pin large historical bases (a candidate, an
  Undo entry and an island view may each hold a different generation after compaction): retained
  bytes are charged across live generations, overlay depth and retention are limited, and
  reclamation is defined after Apply, Discard, Undo eviction and a failed publication.
- **Save is not compaction.** String compaction can renumber references across unchanged pages,
  so a one-field edit would rewrite much of the file. A logical save preserves existing slots;
  physical compaction runs on save only when it fits a measured budget, otherwise into a new
  generation when no reader, Undo entry or frozen record pins the old one. Gated on bytes
  rewritten, version-control delta, peak memory and exact frozen-record preservation.
- **File boundaries follow ownership.** Self-describing descriptors cost a fixed amount per type
  per file (the 12-block AWS example is 157% of its JSON; the 217-block architecture graph is
  50%). Keep one ACF per repository (acf-binary-encoding decision 7) and do not split one graph
  into many small files. An authored sub-composition (§14) pays this per-file cost too, so a graph
  is split into a separate file only when its plugins or its renderer genuinely differ.
- **JSON stays at the edges**: projection, `acf:pull` / `push`, `Field` / `SetField`, and open
  JSON values (atomic, in the `json` arena).
- **The model is the cost today, not JSON** (Fable, from the code; consistent with Astra's
  timings, where binary is smaller but not faster). Fixed first, on today's model (phase S4a):
  - validation is O(N·(N+E)) (a DFS per owned block in `check_ownership`, `ownerships` computed
    twice) and runs on every edit: make it O(N+E) and cache effective descriptors per type;
  - a script run holds five to seven full copies of the document, and every check re-reads and
    re-decodes each mounted ACF from disk: overlay candidates (above) and mounts cached per
    session;
  - frozen keys are a `Vec` probed per block, so a missing plugin makes decode quadratic: a set;
  - delete is O(E) per block.
- **The format's indexes:** a fixed-width
  block directory, a string offset array, fixed-width sorted keys, lazily checked per-section
  checksums (with the paging and fences above), so the format can do partial reads.
- **Small files.** A descriptor lists each member with its number and a string, and each type a
  32-byte hash; a shorter hash per distinct descriptor would bring the aws-shop class closer to JSON.
- **Bytes values** (wire tag 7) decode to a JSON array and nothing encodes them: a known gap
  ([roadmap](../roadmap.md#known-gaps)).
- **Cost of the change.** Everything that reads `Block.fields` or `links` today switches to
  accessor methods over the registry. S4's measurements are checked against the budgets below;
  they never hold binary back. Byte-pinned fixtures and a release benchmark are checked in (the baseline file has
  changed size three times across the docs: 189, 193 and now 217 blocks).
- **Budgets.** Numerical budgets on named Windows and Linux machines, for cold and
  warm p50 and p95, bytes and pages read, peak and retained memory, and bytes written, covering:
  `get`, one level of children, first and repeated `Incoming`, a bounded multi-hop walk, a full
  verified mount, a one-field edit / Apply / Undo, island creation, merge preview and compaction.
  Inputs: the real authored ACFs plus derived graphs of 100k–1M blocks with high fan-in, sparse
  and dense types, long strings and concurrent readers. Doubling the graph with the lookup and the
  edit held fixed must leave the one-key read within budget, and candidate creation must allocate
  in proportion to the changed data. Selective reads and full verification are timed separately.
  The timings in §12 measure today's reader and cannot establish these.

  **Measured (S4a, 2026-11-02; release, Windows, one machine; `scripts/bench.ps1`; synthetic
  documents of `core.abstract` blocks, so A–C here are sizes, not the real files):**

  | ms (best of runs) | A (217) | B (5k) | C (200k) |
  |---|---|---|---|
  | JSON / binary size | 21 KB / 10 KB | 512 KB / 245 KB | 21.6 MB / 11.7 MB |
  | validate | 0.14 | 4.6 | 377 |
  | binary decode / encode | 0.15 / 0.22 | 4.7 / 5.3 | 253 / 430 |
  | read-only view open | 0.29 | 6.4 | 413 |
  | verified mount open | 0.52 | 12 | 713 |
  | one-field edit (copy + full validation) | 0.29 | 10 | 620 |

  Against the starting budgets: A and B are within them; at C a verified mount (budget
  2.5 / 5 s) is within, and a one-field edit (300 / 800 ms) is over its p50 because every edit
  still copies and fully validates the document: what S4's base-plus-overlay and incremental
  checks remove. A one-block `get` is not measured yet (it needs S4's selective reads). Fable's proposed
  starting budgets (release, p50 / p95), for A = the architecture file (217 blocks), B = a
  generated 5k-block graph, C = a generated 200k-block code ACF:

  | Metric | A | B | C |
  |---|---|---|---|
  | First CLI answer, cold | 60 / 120 ms | 150 / 300 ms | 400 / 800 ms |
  | `get` one block, warm | 1 / 3 ms | 2 / 5 ms | 5 / 15 ms |
  | Bytes read for one block | whole file | ≤ 64 KB | ≤ 64 KB + record |
  | Full verified mount | 5 / 10 ms | 60 / 120 ms | 2.5 / 5 s |
  | One-field edit and save, warm | 3 / 8 ms | 15 / 40 ms | 300 / 800 ms |
  | Script run, one block changed | 5 / 10 ms | 40 / 100 ms | 1 / 2 s |
  | Merge preview, three inputs | 10 / 25 ms | 150 / 400 ms | n/a (regenerated) |
  | Peak RSS / binary size | — | ≤ 8× | ≤ 6× |
  | Missing-plugin decode / normal | ≤ 1.5× | ≤ 1.5× | ≤ 1.5× |
  | Small-file size / JSON | — | — | ≤ 1.1 (aws-shop class; an estimate until measured) |

  Plus a fixture **D**: C's logical graph spread across many files in a composition, measured for
  the cold first answer, the first reverse query, a one-file refresh, wide-type peak RSS, and bytes
  written by a one-field save versus a compaction. Sharing tables in the generated Work Space
  projection does not shrink independently distributed authored files.

## 6. Islands as a step of a run

A script normally runs on a delivered ACF (§2). When the user asks for an island (or an action
requires one), islanding is one more step before the run:

1. **Plan.** The IDE's code system (`pw-isolate`) turns the selected Systems into an island:
   closed under ownership, `together` or `separately`, its boundary as inbound and outbound
   Stitches, its files and items from claims read by role (C6 ✅), and what it cannot map. The
   selection is instant; what may safely be left out is the language pack's answer
   (`analyze-boundary`: both directions, outside summaries, exclusions with evidence), and what
   the built island can actually do is `verify-boundary`'s
   ([language-packs §8](language-packs.md)). Each pack chooses how it establishes these; a
   compiler is one strategy.
2. **Clone.** The VCS adapter copies the island's files into a new folder and records each file's
   exact-byte identity `(sha256, byteLength)` as the merge base (ADR 0018).
3. **Record.** The island's own copy of the ACF (narrowed to the island's blocks) carries an
   **island record**: one block of the testing plugin's island type, next to its session types
   and read by role (not a `core.*` type: an island is a testing concept, hard rule 2; Fable):
   fields `folder`, `mode`, `originRoot`, `originChange`, `base` (the `snapshot-json-v1`
   manifest's identity); links `members` → the Systems; and per member System its cloned paths
   and items. Planning and enforcement are recorded **separately**, because they differ (today
   the Rust pack carves items out of files, but its build unit is the whole library package;
   methods on re-exported types stay reachable; function-level extraction is unsupported):
   `selectedItems`, `buildClosure` (what the build actually includes), `configuration` (features,
   target, pack and tier), `enforced` (boundaries the build or sandbox enforces, with tier),
   `unresolved` (crossings the pack could not resolve), `setAside` (tests not run, and why).
   **The block references; the host owns.** The record block is editable like any block, so it
   is not authoritative: it holds the mapping and *references* a host-owned **clone manifest**
   (folder, base, provenance) and immutable **Run receipts** (enforcement per boundary, direction,
   operation, configuration and run, issued only by the executor). Lifecycle operations (Discard,
   merge) resolve the folder through the manifest, never from the block's fields; a script may
   annotate evidence but never issue it. The origin's ACF is not touched: a run never churns the
   real architecture file.
4. **Run.** The script receives the island's ACF like any other (§2). File access inside the
   island folder (read and write text, list, create, remove; confined to the folder, bounded) is
   a later handle (§8, S6), not part of the first island step.
5. **Apply = merge.** Bringing the island back is ADR 0018's three-way merge with its preview.
   The preview **re-cuts the prospective merged bytes** before anything lands, so a newly
   undeclared crossing refuses the merge (conflicts, new crossings, stale evidence, tests to
   re-run); after Apply the index is refreshed. Two more rules keep it honest:
   - **The analysis input manifest.** The right three merge inputs can still be analysed against
     the wrong world: a referenced repository advances, a feature changes, or the catalog a
     resolver used gains a trigger. A preview, an Apply and a Run's evidence each bind an input
     manifest: consulted mount and index generations, resolver and analysis-schema identities,
     configuration, external snapshot identities, and the dependencies of negative queries.
     Apply rechecks it; what cannot be pinned or revalidated leaves the preview advisory.
   - **Origin consumers.** A clone leaves inbound callers behind, so a preview relying on an
     absence ("nothing calls this any more") covers the affected consumers in the origin, or
     says it cannot establish the claim (§2, coverage). Discard deletes the island folder; nothing reached the origin.

## 7. Engine changes (against what is built)

| Where | Change |
|---|---|
| `pw-script/src/document.rs` | Add the §3 members to `MEMBERS`; `Kind` gains `Int`, `Float`, typed `Block(type)`; `Field`/`SetField` stay |
| `pw-script/src/compiler.rs` | Registry checks already exist for narrowed types; remaining: direct field syntax, `T?`, `null`, lazy `??`, braced `if`, presence narrowing, compiler name interning, typed row bindings and type/layout-version dependencies (§4) |
| `pw-script/src/vm.rs` | Shared `Get`/`Set` and dot operations, dynamic concrete-layout caches, nullable values, explicit presence predicates and bool-only conditions; session validation of hash headers with pinned layouts; cross-session names rebound by text |
| `pw-script` walk | Calls `pw_core::traversal`; so does `acf:walk`, which the IDE registers (§1) |
| `pw-host/src/scripts.rs` | Runs open the document's session (`pw_store::mount`) and take a candidate from it; scope check at acceptance; read functions get the candidate for the run's document |
| `pw_core` | New `traversal` module; field roles in the effective descriptor or an analysis-schema identity (`encoding.rs`, S3); the §5 model behind accessor methods |
| `pw-isolate` + VCS adapter | Island plan → clone → island ACF with its record (§6) |
| Contracts | `patchscript.md` (handles table, runs, diagnostics), `block-model.md` (the island type), `acf-encoding.md` (in-memory model note); Lean: the scope check as an invariant on accepted candidates |

## 8. Phases

| Phase | Delivers | Depends on |
|---|---|---|
| **C0 Code-system honesty** ✅ (done, 2026-11-02; first slice: unresolved references kept as unknowns at the caller's System through `check`, `session plan`, `island_code` and session-run evidence; a same-named method is `unverified`, never satisfying `endpoint.symbol-called`. ✅ second slice: Endpoint-aware declarations reported as `endpointMissing` (`stitch.endpoint-missing` reserved; enforcing it is an owner decision: 727 references on PatchWork itself), call-level undeclared crossings on island boundaries (`undeclaredCalls`), pack `unsupported` / `problems` in `check` and on islands (`packLimits`). ✅ third slice (Astra's order): every kind kept per caller and target; `stitch.endpoint-missing` a violation for calls, with an identity baseline beside the ACF that may only shrink (PatchWork: 241 calls, 108 targets, 34 pairs); islands split into `undeclaredOutbound` and `outsideCallers`, with no build prediction; pack limits scoped to a file, a crate or the inventory. ✅ fix after Fable's review: the baseline is not compared without pack facts and is not reported stale while the pack reports problems or inventory-wide limits (or for entries a scoped limit touches); `--write-baseline` is refused in those cases and refuses to grow without `--allow-new`; serve applies the same rule. ✅ fourth slice: **dangling references** (externals filtered first; broken only where the target crate was indexed completely, `code.dangling`; PatchWork itself: 0 broken, 92 unknown); references outside functions kept as crossings from their file; references into unowned files counted as unattributed; member references counted; the baseline write carries forward entries a scoped limit suppresses; `check --require-pack` (used by the gate) fails a skipped baseline. ✅ fifth slice: selectors binding several items (`multiBound`) and paths shared by several items (`duplicatePaths`; PatchWork: 5) reported; an unresolvable `pub use` names nothing instead of its `use` line; the desktop's Warnings show the baseline report's notes (`baseline.skipped`, `baseline.suppressed`) in an "Endpoint baseline" group. ✅ sixth slice: island closure follows ownership only for crossing ends (an orphan placed under a System never enters by placement; `island.owner-missing`; Lean `orphan_not_in_island`); `unclaimedSystems` and `codeMapping`; Runs remember bindings; the envelope schema requires the unknown fields, validated against real `check` and `session plan` envelopes (which also caught `analysis: "syntax (language pack)"` missing from the schema). ✅ seventh slice: a function used as a value and another System's macro need an Endpoint like a call (types, constants and statics stay reported); pack limits are structured in the protocol (`limits`: `file`, `krate`), so the host no longer parses text; one fixture through `check`, `session plan` and `session run` asserts the same unknowns in all three (with a `fixture-testing` pack, since PatchWork's tests never load the default plugins). ✅ eighth slice: an undeclared crossing names the Stitches near it (`near`: "other direction", "parent level") instead of "no Stitch", in `check` and the Isolation panel; a Stitch whose referenced Endpoints are all methods is listed as unverifiable at the syntax tier (`unverifiableStitches`; PatchWork: 2). **Carried to the Rust pack's semantic tier:** the 92 unknown dangling references on PatchWork (paths the syntax tier resolves through re-exported modules), as a pack-resolution fixture; method Endpoints become verifiable there | the built code system stops dropping what it cannot resolve (§11, "Known gaps in the built code system"): unresolved references, pack `unsupported` and `problems` counted per System and per island boundary in `check`, `session plan` and run evidence; call-level undeclared crossings on island boundaries; Endpoint-aware `declared_by`; multi-binding selectors and duplicate entity paths reported; unresolved re-exports; owners required in island closure (`island.owner-missing`, with the matching `Isolation.lean` change); files outside every pack diagnosed (`code.unhandled`), and a System with no claim at all (`system.unclaimed`, info); a Stitch with no Endpoint matching a call is `stitch.endpoint-missing`, not "declared"; by-name method matches reported as **unverified** (`endpointUse.byName`), never satisfying `endpoint.symbol-called`; unknowns carried in the CLI envelope (`schemas/cli-envelope.schema.json` gains them); Runs write bindings too; a call whose receiver, destination System or Endpoint cannot be identified is kept as an unknown **at its source** (its caller's System, or the inventory scope), never dropped for lack of a crossing to attach to; declaration matching is Endpoint- and direction-aware; the outcomes are pinned for `check`, `session plan` and run evidence on **one** fixture, and `island_code` (which today filters only `m.crossings`) gets them too, not just the full code report | — |
| **S0 Scope and candidate reads** ✅ (done with H1, 2026-11-02: the `acf:*` read functions are the IDE's and read the run's candidate, so a script that edits and then calls `acf:get` sees its edit; Astra's decisive test passes. Built: write authority checked on the whole delta, `script.scope-violation`; scalar by default, structural with the action's `structural: true`; `Selected([])` stays empty and `AllBlocks` is explicit; delete-and-recreate is a new identity; registered functions read the candidate through `DocView` at its edit generation, a view living for one call; every call recorded as a read, and a change after an incomplete read refused, `script.incomplete-read`; one admission per file, `Mount::admit`, with problems compared by identity, renames applied. **Left for later phases:** read dependencies on mounts, registry, indexes and shared acceptances, and coverage frontiers on results, arrive with the reads that consult them, S1 and §6; native plugin functions read files themselves and do not see the candidate until the ACF functions move into the IDE, §1) | the four decisions of §2 first; `AllBlocks` / `Selected(keys)` with `Selected([])` empty; complete-delta scope check; runs on session candidates; host-owned read views with edit generations; recorded read dependencies and coverage on results; one atomic admission; the mandatory acceptance test (§2) | — |
| **W1 One Work Space ACF** ✅ (2026-11-02; with the review fixes: a root id may not be a selector prefix (`rust`), a crate found in two roots is ambiguous and its items are not bound (a crate-scoped problem), and any ACF maps every root its claims name, not only the configured one) (owner decision, 2026-11-02; ADR 0018 Amendment 2) | `acf` in `patchwork.workspace.json`; root-qualified System paths (`plugins:…`); every primary root indexed together, files of other roots qualified by their root id; cross-repository calls are ordinary crossings, checked against Stitches and Endpoints; `check`, session plans, Runs and the desktop map the one file; PatchWork's and the plugins repository's ACFs and the Stitches ACF merged into `architecture/workspace.acf` and retired | C0 |
| **H1 One session owner** ✅ (2026-11-02: `pw_store::mount::Sessions`, one per process in `pw_host::acf::sessions`, a reopened session counting its revisions on; the ten functions in `pw_host::acf`, reserved, `plugin.function-reserved` reporting a plugin's copy without failing its load; the CLI's `acf set/remove/convert` forward to them; script runs read and admit through the table, so an Apply after another edit of the file is refused as stale; the `acf-graph` plugin keeps `highlight/mark/unmark/layers` and no longer depends on `pw-store`. **Not yet:** the desktop's own edits write the file directly (its next save is refused by the baseline check when another writer got there first), so its sessions join the table in a later step) (Fable's Track B; Astra 1, 2) | a host-owned session table (`pw_store::mount::Sessions`: one `Mount` per path per process, generation-stamped, `Mount::save`'s baseline check the cross-process guard); `acf:info/get/find/walk/links/pull/push/set/remove/convert` registered by `pw_host` over it and reserved (`host.name-reserved`); the CLI's `acf set/remove/convert` forward to them; scripts open through the table; the `acf-graph` plugin keeps its renderers, panels and view functions; the desktop writes through the table (a save after an agent's edit is refused as stale). Acceptance: edit a candidate, then every public read path returns that generation | S0 |
| **H1b The desktop through the table** | the desktop's own ACF writes (saving an isolation session today; graph edits later) apply and save through the session table, so every edit in the process has one path | H1 |
| **L1 Change log** (owner decision, 2026-11-02) | every edit the session table saves is appended to a log **beside** the ACF (`<name>.changes.jsonl`): semantic changes by stable key (block added or removed, name, type, field, links, roots), who made it (the user in the desktop, a script action, a registered call, with an optional `note` of intent), revisions and the fingerprint after; a change made outside PatchWork is recorded when it is seen, with its difference when the previous state is known and as unknown otherwise; bounded and rotated. Read by AI to learn what the user wants changed: an edit of an architecture ACF is often a request on the code | H1b |
| **P1 Publication without races** (Astra, verified; Fable agreed) | `complete_save` with a per-process temporary name and a fail-closed lock held across the baseline check, the write and the rename; `acf:push`'s `base` compared inside the session operation, against the mount's baseline; "saved, change log not written" returned to the caller, never only printed; qualification tests: two processes saving one file, a push over a reopened session, the desktop re-mapping while `check` writes the history, a pack changing tier between snapshots | H1, L1 |
| **M1 Lifecycle operations** ✅ (2026-11-02: `acf:move` and `acf:copy` in `pw_host::acf`; the sibling path rules in one place, `pw_store::siblings`; a move plan beside both ends, rolled forward by the next edit or by moving again; the change log records `moved` as intent and done, and `copied`) (Fable, Astra) | `acf:move` and `acf:copy` carrying a file's four siblings (the ACF, its change log, its Endpoint baseline, its binding history): a change-log entry as intent before the renames and as done after, an interrupted move finished or rolled back when the table next opens the file | P1 |
| **A1 The agent surface** (Fable, Astra) | edit functions answer `Ok` with `refused: true` and typed diagnostics (rule, subject, `related` keys, the member, the allowed targets, a `fix` hint) instead of a joined string; `patchwork acfs` (the catalogue of a Work Space's ACFs from their view root blocks and history headers) and a doctor; bounded read functions over the code facts (`patchwork:entities`, `references`, `units`) | H3 |
| **I1 Inputs record** (S0 decision 3, §6 input manifest; Astra: the smallest form) | each result carries a plain record of the inputs it read, with identities and generations, and one `is_current` check; consumers add the inputs they actually read | — |
| **D1 Typed diff, then merge** | `acf:diff` by key and member (the review of an AI-written ACF and the git text converter binary ACFs need), then `acf:merge` when agents combine branches; `acf:rekey` with it | M1 |
| **F1 Fast open** ✅ (2026-11-02: `Session::map_in_background`, a `MapRequest` the watcher maps off the lock and `adopt_mapping` adopts for the same document only; pending statuses in rows and Calls tabs; `pw_index::cached_workspace_facts`) (owner: opening the Work Space ACF is slow; measured: reading and validating it takes ~10 ms, re-mapping both repositories' code on every open takes seconds) | the graph is drawn from the ACF alone, at once; code is mapped in the background and adopted when ready; every status that depends on it shows **pending** meanwhile, never a default such as uncalled or unverified (rule 5 in the UI); the pack's facts are cached on disk by file fingerprints, re-cut incrementally, under the same fail-closed per-path lock as other writers | — |
| **N1 Note blocks** (✅ the types, stamps and data conversion; the rest in the roadmap's known gaps; owner, 2026-11-02: Summary, Intent, Reason, the NifSkope way; §14b) | `core.note` (a `text` field) with `core.summary`, `core.intent`, `core.reason`, linked by an inline, **owned** `notes` link on `core.abstract` (never shared: a note travels with its block through clones and extraction; a reason for several Systems belongs on their Group); each note carries `author`, `created` and `updated` (RFC 3339, UTC), a `status` and a `basis` fingerprint from the inputs record, not a second mechanism; every pack's own `summary` fields (including the core view types') retired in the ledger and their data converted to notes in the same change; note ids derived from their owner and rekeyed by `acf:move`/`acf:rekey` | F1 |
| **T1 Tags** (✅ the type, `acf:tag` and queries; the rest in the roadmap's known gaps; owner, 2026-11-02; §14b) | `core.tag` blocks declared per repository, applied by a `tags` reference link on `core.abstract`; roles give a tag meaning to the IDE (`lifecycle: planned / deprecated / legacy`, replacing the `status: planned` field); `acf:find` and `acf:walk` by tag, `this.Tagged()` in scripts, overlays by tag; tagging logged in the change log | N1 |
| **B1 Binary on disk** ✅ (2026-11-05) | every ACF binary, JSON for import/export only; AGENTS rule 4's one-block-per-line clause is retired. The git `textconv` (`acf:diff`) and a **key-level merge driver** arrive with D1, so concurrent edits on sibling branches merge; until then an ACF conflict is a whole-file conflict | — |
| **Later, from Fable's list** | a background drift checker over every ACF (link states as an overlay and a `patchwork status` envelope); `patchwork test <acf>`; the Rust semantic tier (ADR 0006 L2: method calls); a codec fuzz target and a `convert --check` corpus in the gate; descriptor migrations (`patchwork acf migrate`); snapshots by fingerprint for recovery; `patchwork map` (a draft ACF from build units). Not added: a second store for derived facts, or ACF locking across machines (version control's job) | — |
| **H2 The Work Space view as data** (Fable's Track A′) | a read-only `workspace` value in PatchScript (roots, groups, references; filled by the host from the config); `NewFile(path)` in `Scope Run`, confined to a declared output folder; the Work Space view types (`core.workspace/root/repo/group/folder/file`) move from `core-blocks.json` to the IDE's `patchwork` data pack, numbers kept (`core.abstract` and `core.acf` stay in the format); the view becomes the built-in action `patchwork:workspace-view`, with each repository opening the Work Space ACF focused on its Systems and Stitches between repositories derived from it; `Workspace::view` retires | H1 |
| **H3 Many contextual ACFs** (Fable's Track C) | bindings keyed per ACF; a declared scope per ACF, so ownership rules apply within it and the rest is "not described here"; a `patchwork.view` root type for generated views (intent, generator, revision, scope, source); bounded read functions over the code facts (`patchwork:entities`, `references`, `units`) for agents writing claims at depth | H2 for the view type |
| **H4 Packs behind one interface** (Astra 4, 5) | membership and indexing call packs through a language-pack registry, never the Rust pack directly; isolation reads testing sessions through a declared semantic interface or a plugin adapter, not the testing plugin's member names (AGENTS rule 2) | — |
| **H5 Capabilities per input** (Astra 7) | each System says what its pack can do for it (bind, build in isolation, extract, clone), so a precisely mapped System never looks extractable or isolatable when it is not; E1 for crates of other roots | S7 |
| **S1 Accessors** ✅ (2026-11-04: §3's named accessor methods over today's model, resolved against the registry where the type is known: `where this.Is("t")` and `if b.Is("t")`; elsewhere the same checks run at run time) | Named accessor methods and tests ported from Nif Kit's typed-field tests; direct fields, nullable types and version-bound row accesses are S1b, not built | S0 |
| **S1b Direct fields and nullable values** (accepted, owner, 2026-11-05; not built) | Explicit `Has`/`Get`/`Set`, dot shorthand, `T?`, `null`, lazy `??`, braced `if`, explicit presence checks, bool-only conditions and sound narrowing; compiler FixedString interning, full member identities and typed row bindings; the block type hash header, plugin session validation, pinned layouts and dynamic/frozen concrete-layout caches (§3/§4 and the PatchScript contract); schema, descriptor, Rust and Lean support pending | S1; ADR 0030 rows for offset bindings |
| **S2 One traversal** ✅ (2026-11-04: `pw_core::traversal`, under `walk` and `acf:walk`; ownership keeps its own walk, since it computes owners rather than visiting) | `pw_core::traversal`; `walk`, the IDE's `acf:walk` and ownership on it | — |
| **S3 Semantic descriptors** | field roles (and other analysis semantics) in a versioned effective descriptor or a separately checked analysis-schema identity; a change invalidates bindings, island plans and affected evidence (§11) | — |
| **S4a Model costs on today's format** ✅ (2026-11-02: linear validation with per-type lookups cached and ownerships computed once, iterative cycle check, memoized owner chains, placement searched only for indirectly placed blocks; frozen keys a set; `MountCache` for mounted ACFs in script Apply and the desktop; `Mount::open` keeps one copy and indexes without cloning, edits find blocks by index; `pw_core::synthetic` fixtures, a byte-pinned `tests/fixtures/acf/synthetic-300.acf`, and `scripts/bench.ps1` / `.sh`; results in §5 "Measured") | O(N+E) validation with cached descriptors; overlay candidates and mounts cached per session; frozen keys as a set; delete without a scan of every link; byte-pinned fixtures and a release benchmark with the budgets (§5) | — |
| **S4 Compact blocks** (needs S4a's baseline) | prototype `Slots` layouts, the base-plus-overlay model with arenas and retention limits, the bounded seek path, the reverse index and save-without-compaction (§5), measured against the budgets | — |
| **S5 Islands** (needs S7's per-input capabilities; a qualification runner exercises clone before qualified Clone ships) | plan → clone (host-owned manifest; by default with the whole closure copied in) → island ACF with its record → run (receipts) → merge preview with its input manifest and origin-consumer coverage | ADR 0018 clone and merge phases; S0; `analyze-boundary` / `verify-boundary` (language-packs §8); a qualified Clone needs packs qualified by the three gates (Law, Fidelity, Clone/build/test: language-packs §9, ADR 0020); otherwise an advisory clone (owner confirmed) |
| **S6 Files in islands** | a folder/file handle confined to the island | S5 |
| **S7 Resources, regions and capabilities** | packs consume versioned resources and regions (files by default); capabilities negotiated per operation and input; claim binding policies; the IDE routes through the registry (§11) | — |

## 9. Not doing

- **Per-type script methods for reading a plugin's own values.** The accessors cover every type.
  A plugin still registers functions for real logic (add a Stitch while checking its rules).
- **Extending a type.** There is no `extends` (ADR 0031). Plugins register their own flat types,
  reuse a layout through a template, and group types with block type tags.
- **Plugin-registered scopes for ACFs.** Scopes stay `Block`, `File`, `Run`, `Configure`,
  `Function`. Handles for other file types (a language pack's source files) are a later, separate
  design.
- **`TRO_*`-style values on links.**

## 10. Open questions

1. `TypeOf` returns names (`"int"`) or numbers (NVSE returns codes)?
2. `Set(f, v, i)` with `i > Size`: an error (proposed), or pad?
3. ~~Static typing of `this`~~: exactly one type, else a plain `block` (ADR 0031).
4. Syntax for role-based access (`B.Get(role:"code")` or a separate `B.GetRole("code")`).
5. ~~The island record's type~~: the testing plugin's, read by role (resolved on Fable's review).

**Owner decisions the reviews raise:**

6. ~~Claims a type does not own~~ (resolved by the owner, §0.7 and §13): no type is extended.
   The plugin that adds `db.schema` owns its stack and declares its interactions (an owner slot
   to `architecture.system`, its own claim); the architecture plugin's whitelist accepts it, or
   the pairing is a conflict the user sees and resolves. Ownership closure then brings the schema
   into the System's islands.
7. ~~Fidelity~~ (decided by the owner, 2026-11-02: **semantic**). acf-binary-encoding requires a byte-exact re-encode on mount
   (`pw-store/src/mount.rs`, `Mount::open`). Both Fable passes and this design recommend
   **semantic**: a semantic round-trip for interpretable records, byte-exact splicing of frozen
   records, an encoder revision in the header, and the cutover gate's "exact no-op save" kept as
   the determinism check. Byte equality is already incompatible with §5's "save is not
   compaction": a logically saved file keeps dead string slots that a fresh re-encode drops, so no
   logically saved file would mount again. What fidelity protects is information the reader cannot
   interpret, and that is exactly the frozen records. Details (Astra, third review): the exact
   original bytes stay the disk and version-control baseline, and a no-op save preserves them;
   semantic equality for understood records is defined down to unsigned integers, float bits,
   bytes versus numeric arrays, absent versus empty, ordered links, qualified targets and
   representable invalid data; for frozen records both the bytes **and the meaning of every table
   index they contain** are preserved, so a compaction that cannot preserve that meaning does not
   compact those tables; each encoder revision keeps a byte-exact golden test.
8. ~~Why binary~~ (resolved by the owner, 2026-11-02): **for speed and size.** A dense code
   mapping format that is small and opens quickly even when Work Spaces become massive. The
   order stays: S4a (model costs), the fixed-width indexes, the S4 prototype measured against
   the budgets, then the cutover, so the binary format delivers both.

## 11. Code mapping: claims in the ACF, facts outside, packs by file

**In the ACF: claims only.** A block's claims are authored strings in fields that carry a role
(C6 ✅): `code` (file globs `crates/x/**`, item selectors `crates/x/src/lib.rs#helper` and
`rust:pw_isolate::code::glob_match`), `symbol` (an Endpoint's exact item), `packages` (an external
System's `cargo:tauri`). The ACF holds no spans, lines or syntax.

**Outside the ACF: derived facts, rebuildable.** `.patchwork/index/bindings.json` (where each
selector last bound: path, line, fingerprint; a selector that stops binding is *lost*, with
candidates, never rebound silently), the code index (`pw-index`), and later the derived code ACF
(`.patchwork/index/code.acf`, `code.*` types: regenerated, never merged;
acf-binary-encoding §7).

**Custom types map through roles.** The code system asks the registry which field of a block's
type has the `code`, `symbol` or `packages` role (`Registry::field_for`); it never names a type
or a field. A type that declares a `code` field becomes **discoverable for membership**;
crossings, islands and impact depend on what the packs can do for it (capabilities, below).
The registered resolver interprets the claim; the role only finds it.

**Resources and regions choose the pack.** A System has no language; the things it claims do.
A claim expands into **versioned resources**: a provider, an identity, a snapshot, an optional
**region**, and an interpretation context (dialect, configuration). Files are the default
provider; a database catalog, a generated artifact or a live service are others. Each resource or
region is routed to the pack registered for it, and a pack may emit **child regions** for another
pack (SQL embedded in a Rust string, a procedure body inside a migration, an ORM mapping that
names database identifiers). The IDE derives membership and crossings from the results without
language knowledge. A qualified selector names its pack by prefix (`rust:`). Bindings record the
resource and region, not only path, line and fingerprint.

**When packs overlap.** Two packs claiming the same region get a deterministic result: the
declared tie-break decides which pack's units are authoritative, both observations are kept, and
a recursive hand-back (pack A emits a child region pack B hands back to A) is refused after a
bounded depth with `code.region-cycle`. Existing packs acquire roles for session and policy types
through their block type packs (S7); two packs providing the same role for one type is
`pack.role-ambiguous`.

**Binding policy per claim.** A curated selector follows either the **name** or the **entity**.
Moving the original `ledger::post` to `ledger::apply` and creating a different `ledger::post` in
the same change leaves a name selector bound exactly once, to the wrong function, and a policy
attached to the original would follow the replacement. An entity-following claim treats that as
an ambiguous replacement that needs confirmation, and keeps the last accepted binding with its
provenance. File globs keep following whatever occupies their path.

**Open roles and typed claims.** The role set is a closed five-variant enum and a role's value
must be a string or string list (`registry.rs`), so a pack declaring `"role": "schema"` is
rejected whole and a structured claim (a database resource, a service reference) cannot exist.
Proposed: packs **declare roles** (name, value shape, the pack that resolves it) in their block
pack; `code` accepts typed claims as well as globs; roles enter the descriptor or analysis-schema
identity and the ledger (S3), so a role change is never a silent reinterpretation. A declared
role is **namespaced** like a type (`db.schema-claim`); today's five (`code`, `symbol`,
`packages`, `lifecycle`, `contracts`) are the IDE's built-in roles and keep their bare names; two
packs declaring the same qualified role is a load error (`pack.role-duplicate`). Using another
pack's role on one's own field is an interaction and needs that pack's acceptance (§13).

**One claim field, many kinds of claim.** `type.field-role-unique` keeps one `code` field per
type, but that field holds a list of **typed claims**, each naming its kind (a glob, an item
selector, a database resource, a service reference) and so its resolving pack; a System can claim
its Rust code and its schema in one list. A role declared by one pack names the pack(s) that
resolve it in the declaration itself (a declaration, not an acceptance; §13 governs links).

**Symbols across languages.** An Endpoint's `symbol` resolves through the pack that owns the
symbol's unit, not the caller's pack: a Rust caller and a TypeScript Endpoint are resolved by each
side's pack and joined by the host, so a cross-language Stitch is checkable instead of `Missing`.

**Units, not files.** Membership, island counts, run digests and staleness are computed over
files with a fixed list of source extensions (`code.rs` `SOURCE_EXTENSIONS`): a `.sql` or
`.proto` file a glob owns never enters membership, so a schema change never marks a run stale,
and nothing says it was skipped. Proposed: a **unit** is whatever a pack gives an identity to
(a file, an item, a catalog object, a generated artifact), with its own digest from its provider
(file bytes, a catalog snapshot); staleness and islands count units; a claimed file no pack
handles gets a diagnostic (`code.unhandled`), never silence.

**Gap: routing.** Routing is hard-coded today (`.rs` → the Rust pack: `crates/pw-index/src/lib.rs`;
the selector parser knows `rust:` explicitly: `crates/pw-isolate/src/code.rs`), and only Rust has
a pack; other files map by whole file. Proposed: a pack's manifest declares its file types,
dialects (a SQL file is PostgreSQL or SQLite by project configuration, not by extension),
ecosystems (`cargo`, `npm`) and selector prefix, and the IDE routes files and selectors through
the registry, as it routes files to render plugins. A resource may go to **several packs**
(a file holding Rust and embedded SQL), with a declared tie-break rather than the user's load
order; the selector parser becomes "prefix → pack" from the registry, and an unparseable
selector is reported as unparseable (today `py:pkg.mod.f` parses as a glob and reports an empty
glob). Externals are ecosystem-qualified by any pack (`npm:`, `pip:`), not only `cargo:`.
Session and policy types get roles too (`pw_isolate::session` still reads them by name).
Phase **S7**.

**Known gaps in the built code system** (Fable, verified in source at `c6509d9`; phase **C0**):
- method calls across Systems produce no crossing and no unknown: the Rust pack leaves them
  unresolved and the crossing loop skips unresolved references (`code.rs`, the `references` loop);
- `endpoint.symbol-called` is satisfied by any same-named method on any receiver;
- a Stitch between two Systems "declares" every call between them, without consulting its
  Endpoints, so `check` can say "declared" for a call the E1 facade then withholds;
- island unknowns come from Cargo manifests only (`island_code` reads crossings, not calls), so a
  System carved by item selectors inside a shared crate reports no undeclared crossings and then
  fails its build;
- pack `unsupported` and `problems` (syntax errors, missing module files, the walk cap, `cargo
  metadata` failures) never reach `check`, `session plan` or run evidence; a `cargo metadata`
  failure shows up as every selector unbound, blaming the ACF;
- island closure admits an unowned forward target by placement, wider than the Lean model;
- a selector binding several items records only the first; same-named methods on several impl
  blocks share one path;
- an unresolvable `pub use` "resolves" to the `use` line; `pub use x::*` yields nothing;
- bindings are written only by `check` and the desktop, so a Run that sees a rename first reports
  it missing with no candidates.

**Capabilities per operation and input.** A `code` role makes a field discoverable for
membership; it does not make a System islandable (island roots separately need a crossing-side
type or a group holding one: `pw_isolate`'s `can_root`) or testable. A pack declares, per
operation, what it supports: **map** (bind claims to items), **resolve** (dependencies and
crossings), **reproduce** (build or recreate the unit: a crate, a database schema) and **isolate**
(run tests with boundaries enforced). Capabilities are negotiated **per operation and input**,
and the pack's advertised maximum is separate from its result for a request: a PostgreSQL pack
may reproduce tables and indexes, resolve the procedure bodies it can inspect, and decline
isolation for an external trigger it cannot observe. The IDE offers each feature only where the
needed operations succeeded: a database schema diagram works with map and resolve alone.
Crossings carry a domain-defined **relation kind** (call, read, write, execute, constraint
effect, observed runtime operation), since a trigger firing on a write or a privilege allowing
execution has no caller source line. What omitted code can still reach (callbacks, returned
handles, shared state, privileges) and how exclusions are evidenced is the pack's boundary
analysis ([language-packs §8](language-packs.md)): every exclusion names what is outside, outside
of what, under which conditions and on what evidence.

**Semantic identity (S3).** The effective descriptor's hash covers value kinds and requiredness
but not field roles: two registries differing only in whether a `stringList` field is `code` or
`packages` encode identical descriptors (Astra), yet the code system reads them differently.
Roles, and any other semantics analysis depends on, go into a versioned descriptor or a separate
analysis-schema identity; a change invalidates bindings, island plans and the evidence that
relied on them (rule 5: stale evidence is marked stale).

**Stress case: databases (end to end).**

| Step | Model |
|---|---|
| Claims | `sys.orders` claims a schema or selected catalog objects through a logical **database resource**; the application System claims its ORM models; the boundary declares the database operations exposed (read orders, execute `close_order`) |
| Types | `db.schema`, `db.table`, `db.column`, `db.index` (ordered key expressions), `db.foreign-key` (ordered source/target column pairs, delete behaviour), `db.trigger` (event, handler), `db.procedure`, `db.migration` (a transition between schema states); the VM names none of them, and generic scripts traverse them at once |
| Binding | authored keys bind to observations from DDL, migration replay or a transaction-consistent catalog capture; disagreement between those sources is kept as **drift** |
| ORM ↔ database | the application pack finds the ORM model, mapping and call site; the database pack the table, column or procedure in a catalog snapshot; a resolver joins them with provenance on both ends (two things named `Order` are a candidate; an explicit mapping, resolved SQL or a runtime observation is stronger) |
| Crossings | an application call to `close_order` crosses into `sys.orders`; a trigger it fires that writes another System's audit table is a second crossing; a foreign key inside `sys.orders` is internal; each crossing records its relation kind |
| Island | closure over the tables, columns, indexes, constraints, triggers, procedures, roles and extensions needed, plus a declared fixture or data snapshot, reproduced in an owned disposable database; a boundary is enforced only where the adapter demonstrates it for that operation; a catalog-only pack still maps and analyses |
| Live-only schema | the ACF keeps a logical resource reference and selector; the provider resolves the connection and returns a snapshot identity, engine and dialect, visibility and capture time; if the capture role cannot read trigger bodies, "no trigger dependencies" is unavailable, not false; credentials stay with the provider |

A live catalog can change without a repository diff, and applying migration source does not
establish the deployed schema: **source merge and database deployment stay separate**, and a
captured catalog state has its own generation and reproduction recipe.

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
| Inline maps mostly empty; `Vec<Arc<Block>>` clone copies handles; `u64`, absent vs empty, mounted targets | §5 dense per-type slot arrays (no per-block maps), base plus overlay, `UInt`, `Values::Absent`/`Empty`, `Target::Mounted` |
| Small files pay for descriptors | §5 file boundaries follow ownership |

Measured by Astra (release build, warm cache, `View::open` + first `get`): the 217-block
architecture graph 0.50 / 0.53 ms JSON vs 0.57 / 0.59 ms binary (p50 / p95); a synthetic
20,000-block graph 31.9 / 36.2 ms vs 32.4 / 38.4 ms. All four current ACFs round-trip exactly.

### Second review: Astra, 2026-11-02 (at `2f914d3`, as a future design)

Ratings as designed: code tracing and isolation **8/10**, block extension and flexibility
**8/10**, performance and compaction **7/10**. Verdict: adopt, with coverage on every analysis
result, versioned resources and regions as pack input, and a fully specified selective seek path.
Adopted:

| Finding | Where it changed |
|---|---|
| A complete local search can give a confident wrong negative (a clone hides origin callers) | §2 coverage on every result; §6 origin consumers |
| Previews and Runs can be analysed against a world that has since changed | §6 analysis input manifest; §2 S0 decision 3 |
| A name selector stays bound while its entity is replaced | §11 binding policy per claim |
| An editable island record can overstate enforcement or redirect Discard | §6 the block references a host-owned manifest and Run receipts |
| File-only discovery, routing and identity | §11 resources and regions, child regions, relation kinds |
| Capability claims are blanket | §11 negotiated per operation and input; `code` role only discovers |
| A slot computed for a parent type can read the wrong member of a subtype | Originally a descriptor guard; now ADR 0030's prefix offsets and §4's hash-bound concrete-layout bindings, including presence locations |
| Variable-length tables leave a cold `get` unbounded | §5 bounded seek path |
| First reverse query is a full scan; a partial index looks like "unused" | §5 generation-bound reverse index |
| Overlays need arenas and can pin old generations | §5 overlay arenas, retention limits, reclamation |
| Save-time compaction rewrites unchanged pages | §5 save is not compaction |
| S4 waits for the cutover it should gate | §5, §8 S4 gates the cutover; budgets listed |
| Write set, view identity, read dependencies and admission undefined | §2 decisions S0 must settle first |

Reversed, on this review: "the file chooses the language" (now resources and regions),
compaction on every save (now conditional), and S4 after the cutover (now before it).

### Owner decision 6 (2026-11-02): interactions by whitelist

Adopted as §0.7 and §13: plugins add types only when needed, own the stack of the types they add,
and declare interactions with other plugins' types by an accept whitelist; undeclared
interactions are conflicts.

### Review: Fable, 2026-11-02 (at `c6509d9`)

Ratings (weighted toward what is built): code tracing and islands **4/10**, block extension and
flexibility **5/10**, performance and compaction **4/10**. Verdict: ACF is the right substrate
for authored architecture, the island record, sessions and scripting; not for derived code
facts (a cache) or, as specified, for non-file domains, which need pack-defined claims and units
in the engine rather than a different store. Adopted:

| Finding | Where it changed |
|---|---|
| The code system drops what it cannot resolve; plan and build disagree | §11 known gaps; phase C0 |
| Roles closed and string-only; no structured claims | §11 open roles and typed claims |
| Code is files: fixed extensions, files vanish silently | §11 units, not files; `code.unhandled` |
| One pack per file; one selector prefix; `cargo:` only | §11 several packs per resource, prefix → pack, any ecosystem |
| Session types read by name | §11 session and policy types get roles |
| The model, validator and clones are the cost, not JSON | §5 model costs; phase S4a |
| Variable-width indexes prevent partial reads | §5 fixed-width indexes before cutover |
| Descriptors make small files grow | §5 small files |
| `Values` with a boxed slice is 24 bytes; keyed maps cost 512 bytes empty | §5 sketch uses arena indices; dense per-type slot arrays (owner agrees) |
| Bytes values do not round-trip; the baseline keeps moving | §5 fixed before cutover; byte-pinned fixtures |
| Budgets unnamed | §5 Fable's starting budgets |
| The compiler has no registry | §7 |
| The island record in core breaks rule 2 | §6 testing plugin's type; §10 question 5 resolved |
| The derived code ACF should be a cache | §1 |
| Relax "registration, not extension"; fidelity as byte equality; cutover before measurement | §10 owner decisions 6–8 |

### Second review: Fable, 2026-11-02 (at `bf2de79`)

Ratings as designed: code tracing and isolation **6/10**, block extension and flexibility
**6/10**, performance and compaction **5/10**. Adopted:

| Finding | Where it changed |
|---|---|
| §13 stated two incompatible acceptance rules | §13 one rule: the reached plugin accepts |
| Extension as an interaction contradicts the block model; `aws.*` would conflict | §13 `extends` is free; typed links only |
| Default whitelists incomplete (flow → code) | §13 lists derived from the packs' actual targets |
| `core.abstract` is a bypass | §13 stated: the whitelist governs typed links only |
| Closure ignores acceptance | §13 closure excludes unaccepted and local interactions |
| `acceptances` needs a config version | §13 `workspaceVersion` |
| Materialized Work Space ACF rewrites per save; contradicts lazy loading | §14 virtual composition, materialized only on export |
| Edits routing home vs one writable document | §2 S0 decision 4, §14: compositions read-only for scripts |
| Cross-file reference warnings would let `check` pass a broken Stitch | §14 declared Stitches stay errors |
| Qualifier segments, cycles, hops, islands across files undefined; nesting needs code changes | §14 qualifier paths, `acf.composition-cycle`, hop budget, closure over compositions, code changes listed |
| Per-file default views have no shared home; pack versions across files | §14 `view` on `core.acf`; frozen incompatible blocks |
| `Mount.lean` covers only warning-free parts | §14 proofs paragraph |
| Sub-compositions pay the small-file cost | §5 split only when plugins or renderer differ |
| Two format versions for one cutover | §5 one version |
| Guard must key on the descriptor hash; cache shape | §4 |
| S0 write set still a question; qualified keys | §2 S0 decision 1 |
| C0 lacks decisions: endpoint-missing, by-name, owner rule, envelope, Runs write bindings, unclaimed Systems | §8 C0 row |
| One claim field per type; role resolvers; cross-language symbols | §11 typed claims, role resolvers, symbols across languages |
| Fidelity | §10 question 7: semantic (owner confirmed) |
| Groups spanning files | §14 lowest authored composition; Stitches ACF across repositories |
| Host laws vs pack laws; self-contained clone; gate circularity; ADR 0018 conflicts | ADR 0020, language-packs §9 |

### Owner confirmations, 2026-11-02 (after Fable's second pass)

Confirmed: **semantic fidelity** (§10 question 7); AI groups in the **lowest authored composition**
that references all their members, the Stitches ACF across repositories (§14); the **virtual Work
Space ACF** (§14); **advisory clones** for packs not qualified by ADR 0020's gates.

### Third review: Astra, 2026-11-02 (at `bf2de79`)

Ratings as designed: code tracing and isolation **8/10**, block extension and flexibility
**8/10**, performance and compaction **7/10**. Recommends proceeding with C0, and holding S0 until
its write and admission rules are explicit (now in §2). Several findings (the flow → code default,
fidelity, the groups' home) were already fixed at `02f9106` / `49c9a58`. Adopted:

| Finding | Where it changed |
|---|---|
| Coverage must include unavailable sources, not only returned paths | §2 coverage frontier; first acceptance case; §14 warnings |
| Wrong ADR 0019 decision cited | §14 (decision 9; decision 7's merge-domain protection kept) |
| `acf:walk` still the plugin's in §7; reserved ids | §7, §8 S2; §1 note (`plugin.function-reserved`) |
| Whitelist: subtypes and wildcards, `core.abstract`, separate acceptance / roles / ownership, bounded diagnostics, invalidation both ways, matrix test | §13 |
| Composition: canonical home identity, diamonds, escaping, write home file, provenance directory, ownership conflicts, pack versions as provenance | §14 |
| Proof claim too strong for diamonds | §14 proofs plan |
| S0 write authority, candidate reads through adapters, failed lookups, violations by identity | §2 S0 decisions 1 and 5 |
| C0 unknowns without destination, same-fixture outcomes, `island_code` | §8 C0 row |
| Dynamic cache keyed by type name; wide types; sparse fallback as an owner decision | §4, §5 |
| Two packs on one region; role acquisition | §11 |
| Groups in diamonds; groups as island roots | §14 |
| S4 needs S4a; S5 needs S7; qualification runner | §8 |
| Laws pass vacuously; gate 3 positive vs refusal cases; execution base; mixed-pack qualification | ADR 0020, language-packs §9 |
| Fidelity equality definition | §10 question 7 |
| Budgets need a many-file fixture | §5 budgets |

### Review: Fable, 2026-11-02 (at `cac2efa`, the C0 code)

Adopted: the baseline must not compare when the pack saw less (fixed in code: skipped without
facts, staleness suppressed under pack problems, inventory-wide limits or scoped limits on the
entry's Systems; writing refused in those cases and refused to grow without `--allow-new`; serve
applies it); the remaining C0 order and the silent drops it lists (§8 C0 row); relation kinds
before Threads, `thread.used` unverified, observed provenance, required / optional per
operation, unenforced required Threads as E0 (§15); the completeness gate on `Missing`, more link
states, stale as a separate dimension, overlay generations (§16).

### Research: Astra, 2026-11-02 (boundaries of islands)

Adopted into [language-packs §8](language-packs.md), relative to each pack (owner): a model of
the code outside the island; one host rule for exclusions (what, outside of what, conditions,
evidence); `analyze-boundary` and `verify-boundary`; outside summaries kept distinct from test
stubs; crossings that carry handles, callbacks, state and privileges; qualification by
falsification; and a first Rust fixture (free-function Stitch, method through a returned type,
callback invoked outside, feature-gated implementation).

### Reviews: Astra and Fable, 2026-11-02 (ACF boundaries against the AI-authored use case, at `d1f369c` plus W1)

Both found the format primitive clean (`pw-core` depends on nothing and names no concept;
`pw-script` depends on `pw-core` alone) and the boundary breaks one layer up. Adopted:

| Finding | Where it changed |
|---|---|
| A root id and a selector prefix share `:` (`rust:` is unreachable as a root) (Fable) | W1: `SELECTOR_PREFIXES`, a reserved root id reported |
| Entity paths assumed unique across roots (Astra 3, Fable) | W1: a crate in two roots is ambiguous, its items unbound, a crate-scoped problem; a scoped identity (resource, package, configuration) is H3/S3 work |
| Only the configured Work Space ACF reaches other roots (Astra 6) | W1: `claimed_roots`, every root an ACF's claims name |
| The W1 view dropped the navigation view (Fable) | W1: the view keeps groups and repositories, the home repository links the Work Space ACF; H2 replaces it with a script |
| The `acf:*` functions are the plugin's and read the saved file; four writers edit one file uncoordinated (Astra 1, 2; Fable) | H1; S0 marked partial |
| The Work Space view types sit in the format's built-in block type pack (Fable) | H2 |
| Many contextual ACFs collide on bindings and ownership rules (Fable) | H3 |
| Generic code calls the Rust pack and reads the testing plugin's members (Astra 4, 5) | H4 |
| Mapping precision exceeds extraction capability (Astra 7) | H5 |

The review texts (Astra's two briefs, Fable's review and plan) are the owner's records, not
part of this repository.

### H3, first part: per-ACF binding history and a declared scope (proposed, 2026-11-02; for review)

**The problem (verified, Astra).** Each ACF owns its claims, but every ACF mapped onto one
root shares one saved binding history, `.patchwork/index/bindings.json` in that root
(`pw_index::bindings_path`). A binding is the last observed resolution of a claim: for
`symbol:ep.core.validate`, "`pw_core::acf::ConceptFile::validate` in `crates/pw-core/src/acf.rs`,
line 51, kind `method`, fingerprint `…`". The next snapshot uses it to tell a rename from a
deletion: a lost name's candidates are items of equal fingerprint and kind
(`pw_isolate::code`, `lost` with `probable rename` / `ambiguous` / `no candidate`), and accepting
one stays explicit. `save_bindings` keeps the previous entries whose names are lost **now** and
adds the current ones, so a save drops every entry the saving ACF did not produce: checking
`payments.acf` then `editor.acf` erases what would let the next `payments.acf` check suggest a
rename. Two ACFs whose blocks share ids can also read each other's observations. The writers are
`patchwork check` (`code_facts`, `save` on), the desktop (`session::map_code`, on every mapping)
and Runs (`pw_run::Context::load`).

**What stays where.**

| Information | Kind | Lives in |
|---|---|---|
| The claim: `symbol: pw_core::acf::ConceptFile::validate`, `paths: ["crates/pw-core/**"]` | authored | the ACF |
| An accepted rename (the claim rewritten to the new path) | authored | the ACF, through `acf:set`, logged in the change log (L1) |
| The last observed resolution of each claim (path, file, line, kind, fingerprint) | observed, per snapshot | the binding history, **per ACF**, outside the ACF |

Not in the ACF, because an observation changes whenever code moves (every `check` would rewrite
the authored file), is pack-tier-dependent, and mixing it with claims would blur what is asserted
and what was seen (hard rule 5; §11 "claims in the ACF, facts outside"). `check` already writes
the history (it never writes the ACF). History is not rebuildable from today's source: after a
rename the old observation is the only evidence, so a fresh clone has weaker rename help until it
accumulates history (stated, not hidden).

**Decisions proposed.**

1. **Identity.** An ACF's history is keyed by `Workspace::acf_identity`: `<root id>:<path in that
   root>` (`patchwork:architecture/workspace.acf`), `/`-separated; a file outside every root by its
   absolute path. The full path, so two `architecture.acf` files stay distinct. **Moving or
   renaming an ACF starts a new history** (v1); the change log (L1) records the move, and carrying
   history across a move is a later, explicit operation.
2. **Storage.** `.patchwork/index/bindings/<16-hex FNV-1a of the identity>.json` under the root the
   ACF's home code is in, holding `{ "acf": <identity>, "bindings": { … } }`; a file whose `acf`
   differs (a hash collision) is treated as absent, never read. Local and git-ignored (as
   `.patchwork/` is today).
3. **Migration.** An ACF with no history of its own reads the old shared `bindings.json` once as
   its starting history (read-only; the old file is never written again and can be deleted
   later), so no rename memory present today is lost.
4. **Every reader and writer uses the identity:** `check`, the desktop's mapping (the open
   document's path; with no path, nothing is saved), Runs, and any later caller; the keys inside
   (`selector:<system>:<selector>`, `symbol:<endpoint>`) are unchanged.
5. **Concurrent saves of one history** (two windows checking one ACF): a save takes a lock file
   (`create_new`), re-reads the history under it, applies "keep lost, add current", writes a
   sibling temporary file and renames it into place, then removes the lock. A lock older than 30 s
   is taken as abandoned; one held longer than 5 s fails the save with a message (the snapshot's
   result stands; only its memory is not written). Retained-lost names from either save survive.
6. **Tests.** Astra's sequence (check A, check B, rename an item A describes, check A: its
   candidate survives); the same block id in two ACFs keeping separate observations; two paths with
   one file name; eight concurrent saves of one history keeping every lost name; the legacy seed
   read once. A draft implementation exists (set aside until this review): `pw_index`
   `bindings_path(root, acf)`, `load_bindings(root, acf)`, `save_bindings(root, acf, current, lost)`,
   `pw_store::workspace::Workspace::acf_identity`.

**The second fix: a declared scope (separate, same phase).** `system.code-owned` requires every
source file of the mapped roots to be owned by a System, so an ACF of only the plugin system fails
on sight, whatever else exists. Proposed: an ACF declares its scope (a root-level field read by
role: the folders or globs it describes, default the whole roots it maps); `system.code-owned` and
`system.paths-partition` apply inside the scope; files outside it are reported as "not described
here" (info, never a violation); and **references crossing the scope stay reported** (a call from
inside to a System this ACF does not describe is an unknown at the boundary, as C0 keeps
unresolved references, not a silent drop). The gate-checked Work Space ACF declares every primary
root. Open for review: where the scope is declared (a field on the root System, or a
`patchwork.view` root type from H3's third item), and whether `check` should require the scope to
be explicit for a non-Work-Space ACF.

**Questions for the reviewer.** Is the identity right (path, not a stable id stored in the ACF,
which would survive moves but needs authoring)? Is a lock file the right concurrency guard on
Windows and Linux, or should saves go through the H1 session table instead? Should the history
be versioned beside the ACF (paths and fingerprints, no lines) so it travels between machines, or
stay a local cache? Does the scope rule keep hard rule 5 (unknowns listed) for what crosses it?

**Fable's review (at `7309e2c`): correctness under concurrent use 6/10, fit with the use case
7/10. Adopted; these replace the decisions above where they differ.**

| Finding | Decision |
|---|---|
| A stable id inside the file is what a copy duplicates; a path is not (Fable's reason for a path identity) | Path identity kept; the same file under two Work Space definitions has two histories (stated) |
| "The change log records the move" is false: nothing records a rename of the ACF, and the change log, the Endpoint baseline and the history are all path siblings | `acf:move` (next step): one function through the session table that moves the file and its siblings together |
| A hashed file name with a collision "treated as absent" loses a history silently | The file is named by the sanitized identity plus a short hash; a file whose recorded identity differs is reported, never read or overwritten |
| The table is per process and holds ACF documents; the history is another file written by three processes | Its own discipline: an in-process mutex, a lock file taken with `create_new`, **never stolen** (a held lock fails the save and says so, with the lock's path and age), writes to a sibling temporary file renamed into place |
| A crash mid-write corrupts the history, and `load_bindings` then returns nothing without a word | An unreadable history is reported, kept aside as `.corrupt`, and replaced on the next save |
| The history has no pack identity; observations are pack-tier dependent | The history's header records the pack (`rust 0.1.0 (syntax)`) and a digest of the claims it was observed against; history from another pack is reported and not consulted; claims changed since are reported (the history is still consulted, per claim) |
| The migration seed can point an ACF at another ACF's item under the same block id | Stated: one-time, self-correcting on the first save, and reported when it happens |
| Runs key the history by the Run's root | Runs key it by the Run's ACF (`opts.acf_path`) |
| New outcomes need envelope entries | `check` reports `code.bindingHistory` (`identity`, `file`, `notes`); the scope's outcomes (`notDescribed`, `outsideScope`) get theirs with the scope |
| The scope must narrow the ownership rules, not the indexed universe: filtering the file list drops crates from unit discovery and misclassifies calls into them as external | The full universe is always indexed; `system.code-owned` and `system.paths-partition` apply inside the scope; files outside it are counted as "not described here"; references crossing it get their own kind, `outsideScope`, with the target's path; the scope is declared on a view-level block, and an ACF without one keeps today's whole-root behaviour |
| CI and fresh clones have no history; islands start empty | Stated; clone and island creation (§6) copy the relevant entries of the origin's history |
| A System of a partial map whose closure reaches outside the scope cannot be islanded at E1 | Cross-referenced to §11's per-input capabilities |

**Astra's follow-up on Fable's review: adopted.**

| Finding | Decision |
|---|---|
| A changed ACF should not make its whole history read as current, yet an unrelated edit should keep rename help for unchanged claims | Compatibility per claim: each binding records the claim it was observed for and is used only while that claim is unchanged; the document digest is reported when it differs |
| Atomic writes and locks alone let an older analysis overwrite a newer one | The history carries a generation; a save names the generation it read and is refused, and reported, when a newer one was published |
| The shared history cannot say which ACF owned an entry; seeding every new history from it gives wrong suggestions | Not used as a seed; its presence is reported. Clone and island transfer (§6) must validate and translate document and root identities |
| `acf:move` (the file, its change log and baseline together) needs recovery if interrupted | Required of `acf:move`: a move plan recorded first, the files moved, the plan removed; an interrupted move is finished or rolled back the next time the table opens the file |

**Built (2026-11-02):** per-ACF history (identity, file, header with pack, claims digest and
generation, per-claim compatibility, fail-closed generation-checked saves, reports in
`code.bindingHistory`), through `check`, the desktop and Runs. **Next:** `acf:move`, then the
declared scope.

### Owner decision, 2026-11-02: user changes are logged beside the ACF

The owner plans a record of user changes (a System added, an edge edited) that an AI reads to
understand what the user wants changed. Decided: a file **next to** the ACF, not a section in
it. The ACF stays state and the log history and intent; an append-only line file merges cleanly
(`merge=union`) and keeps the binary ACF compact; clones and islands do not carry it by default.
It is atomic enough because the session table is its one writer and each entry records the
ACF's fingerprint after the save: a file whose fingerprint does not match the log's last entry
changed outside PatchWork, and that is recorded rather than lost (phase L1).

## 13. Interactions between plugins' types: the accept whitelist (owner, 2026-11-02)

**Direction.** When an ACF loads, a few language plugins handle it. A plugin registers a new block
type only to represent a paradigm the default types (core and the default plugins) cannot. A
plugin that adds types **owns the whole stack**: it decides how they interact with any other
type. If ten plugins each add types and none defines how they interact, that is a **conflict**,
recognized as such, not a graph that silently mixes them.

**Today.** A pack may already point its links at another plugin's types: `db.schema` could declare
an owner slot targeting `architecture.system`, and `pack.references-resolve` only checks that the
type exists. Nothing asks the plugin whose type is targeted, and nothing reports two plugins'
types meeting without either one saying how.

**The whitelist.** A block type pack may declare `accepts`: the other plugins' block types (exact
qualified ids, block type tags, or a namespace such as `db.*`) that may interact with its own
types.

```json
{ "namespace": "architecture",
  "accepts": ["db.schema", "testing.island", "aws.*"],
  "types": [ … ] }
```

- **What counts as an interaction:** a **typed link or owner slot** declared by plugin A whose
  targets match a type of plugin B. Carrying another plugin's block type tag is free, and `core.*`
  types are universal; links whose targets are `core.abstract` reach anything by design, so the
  whitelist governs typed links only.
- **One rule:** an interaction is declared when A declares the link (its `targets`: A's half,
  as today) **and the plugin whose type is reached (B) accepts A's linking type** (B's half). B is
  never bypassed: A listing B's types in A's own `accepts` does not accept anything on B's behalf.
  A child declaring an owner slot to `architecture.system` is accepted only by `architecture`.
- **Conflict rules** (diagnostics, with both plugins named):
  - `pack.interaction-unaccepted` at registry build: a pack's link targets or owner slot reach
    another plugin's type whose plugin does not accept the linking type. The pack still loads; the
    interaction is marked unaccepted.
  - `block.interaction-unaccepted` at document validation: two blocks of different plugins are
    linked through an unaccepted interaction. The block model reports it like any rule; edits and
    scripts that would create one are refused (`script.scope-violation`'s sibling for graph rules).
  - `plugin.types-isolated` (info): a loaded plugin's types neither accept nor are accepted by any
    other loaded plugin while sharing a document with other plugins' blocks. Sharing a file
    without interacting is legitimate, so this is a summary, not a conflict.
  - Diagnostics are computed from **actual interactions** (declared links and owner slots, and
    actual linked blocks), never pairwise over every loaded plugin, and are **aggregated** per
    (source type, member, target type): with the missing acceptance, an affected count and a
    bounded list of examples.
- **The user resolves a conflict** in Settings → Plugins: accept the pairing, remove a plugin, or
  leave it reported. Where an acceptance lives (owner, 2026-11-02):
  - **Shared:** an acceptance that changes what a graph means goes in the Work Space config
    (`patchwork.workspace.json`, a plain versioned file), under `acceptances`:
    `[{ "plugin": "architecture", "accepts": ["db.schema"], "note": "…" }]`. Everyone who opens
    the Work Space, and every agent or CI run, sees the same graph and the same conflicts.
  - **Local, for trying things out:** a provisional acceptance in PatchWork's preferences, shown
    as *local* on every diagnostic and result it affects. It never satisfies a check that
    authorizes a change (a merge preview, an Apply, a qualification), and never enters evidence
    as anything but provisional. "Make shared" moves it into the Work Space config.
  - Never in a plugin's folder (copying a plugin cannot widen what others accept).
  A Work Space acceptance is shown as the Work Space's, not the plugin's.
- **Registry and descriptor:** `accepts` is part of the pack, so it enters the pack's identity;
  the acceptance a document relied on is part of its analysis input (§2, read dependencies), so
  removing an acceptance marks the evidence that relied on it stale.
- **Tags and wildcards.** Acceptance matches the **concrete type of the linking block**: if
  `architecture` accepts `db.*` and a third plugin's `vendor.special` carries the tag `db.table`, it
  is *not* accepted until `architecture` accepts `vendor.*` or the exact type (explicit opt-in).
  Carrying a tag stays free; an interaction needs the opt-in. For a link whose declared
  targets include `core.abstract`, acceptance is checked against the **actual target block's**
  type at document validation, so the universal-core exemption cannot bypass the whitelist.
- **Link acceptance, role consumption and ownership are separate.** Accepting a reference permits
  that reference. Only an accepted **ownership** member (owner slot or owned forward link) can
  affect island closure. Consuming another pack's role, or a renderer traversing a link, never pulls
  a block into an island. Settings and the Work Space config name plugins by their canonical ids.
- **Changes in either direction invalidate.** Narrowing an acceptance can invalidate a positive
  result; widening one can invalidate an earlier "no dependency" result, so both mark the evidence
  that relied on them stale. A cross-file edge is checked with the pack versions each file pinned
  and the Work Space's shared acceptances; a local acceptance stays provisional.
- **Closure respects acceptance.** Ownership is read generically from owner slots and owned
  forward links (`pw_core::acf::ownerships`), and island closure uses it. A block reached only
  through an unaccepted or merely local interaction is **not** pulled into an island; it is listed
  as an unknown of the island, so a local acceptance can never widen what a merge or Apply relies on.
- **Config version.** The Work Space config refuses unknown fields
  (`pw-store/src/workspace.rs`), so adding `acceptances` raises `workspaceVersion`; older builds
  then refuse the file by design (the config's compatibility rule).

**Why a whitelist and not extension.** It keeps each plugin the single owner of its types (no
plugin edits another's), makes every cross-plugin interaction explicit and checkable, and turns
"many plugins, no defined interactions" into a reported conflict instead of an ambiguous graph.
The database case: the database plugin adds `db.schema` with an owner slot to
`architecture.system` and its own claim; `architecture` accepts `db.*`; ownership closure brings
the schema into the System's islands; without the acceptance, the user sees
`pack.interaction-unaccepted` naming both plugins.

**The default plugins' whitelists**, from the cross-namespace targets the packs declare today
(checked in each plugin's `blocks.json`): `code` links to `architecture.stitch`; `flow` links
to `code.call-site` and `code.function`; `testing` links to `architecture.endpoint`, `.group`,
`.stitch` and `.system`; `evidence` and `distributed` reach no other namespace. Under the one rule:
`architecture` accepts `code.*` and `testing.*`; `code` accepts `flow.*`. That is the whole list on
day one; a default plugin's whitelist is reviewed with its pack like any other declaration. User
plugins that only extend default types (the `aws.*` example) need no acceptance; one that links
to a default plugin's types is accepted by that plugin or reported as a conflict. The gate
checks the **acceptance matrix** against the default packs, so a default installation never
diagnoses its own graph (Astra found the flow → code gap that an earlier draft had).

**Evidence.** The acceptances a result relied on (shared or local) are an input to that evidence:
removing or narrowing one marks it stale (`evidence.stale-visible` gains acceptances as a covered
input), and evidence that relied on a local acceptance is provisional.

**Contracts this changes when accepted:** workspace-store (`acceptances` in
`patchwork.workspace.json`), evidence (`evidence.stale-visible`: acceptances as an input),
block-model (`accepts`, the three rules, namespaced roles),
`schemas/block-pack.schema.json`, plugins (Settings → Plugins conflict review), and a Lean note:
acceptance is a graph-wide rule over the composed registry, like `block.link-target-type`.

## 14. One ACF for the whole Work Space (owner direction, 2026-11-02; shape proposed)

**Direction (owner).** Binary is for **speed and size**: a dense code-mapping format that is
small and opens quickly even for massive Work Spaces. A whole Work Space is **encapsulated in one
ACF**, so every System connection and interaction across it is visible at once. The user may
expand external dependencies when they want them. AI creates **semantic groups** so people can
understand and traverse the whole code base visually. Render plugins use the traversal that suits
the code base: a 3D view may suit one Work Space, a schema-like view a backend one.

**Owner decision (2026-11-02, W1): one authored Work Space ACF.** The repositories of a Work
Space call each other (the plugins call PatchWork's crates), so their architecture is **one
authored file**, not one per repository plus a Stitches ACF: the config names it (`acf`), its
Systems claim other primary roots' files by root-qualified paths (`plugins:acf/**`), and the
language pack indexes every primary root together so cross-repository calls are checked like any
other (ADR 0018 Amendment 2, ADR 0019 decision 9 amended). Reference roots are left out. This
supersedes the per-repository composition below for such a Work Space; the virtual composition
stays the plan for Work Spaces that keep one ACF per repository and for scale (§5).

**How it fits what is decided (before W1).** Each repository keeps its authored architecture ACF (ADR 0019
decision 9, acf-binary-encoding §0 decision 7: separate histories, ownership, clones, forks and read-only reference roots), and the
Work Space definition stays a config file (ADR 0018 amendment 1). The **Work Space ACF** is one
binary file that composes them (owner, 2026-11-02: composed; see "ACFs composed of ACFs" below):

- **A virtual composition** (Fable's second pass; owner confirmed, 2026-11-02): the Work Space ACF is a small
  generated file holding only a directory of its members (each root's authored ACFs, the derived
  code ACFs at the depth asked for, collapsed externals) plus the Stitches ACF. Member sessions
  open lazily when a view, a walk or a script reaches them. It is **materialized** into one file
  only on export. Materializing everything and republishing it on every save in any repository
  would bring back the whole-file rewrites §5 removes, for a saving of kilobytes of descriptors.
- **Where it lives:** under the Work Space's `.patchwork/` (git-ignored), regenerated when the
  config or the member list changes (not when a member's content changes).
- **Edits route home.** An edit to a block is admitted through the session of the file that owns
  it, so history, review and merge stay per repository; a reference root's blocks are read-only.
  Scripts treat the Work Space ACF and any composition as **read-only** and write one authored file
  per invocation (§2, S0 decision 4).
- **One graph for reading.** `Scope File` on the Work Space ACF reads the whole Work Space;
  traversal, coverage (§2) and islands work across files within the cross-file hop budget below.

**External dependencies, expandable.** Externals start collapsed: one block per external System
(`packages`), with its crossings. Expanding one asks its pack to map the dependency's code (at
the tier available) into the Work Space ACF as read-only blocks under that external System;
collapsing removes them. Expansion is per Work Space and recorded in its config, so everyone sees
the same depth.

**AI semantic groups.** An agent proposes Groups (ADR 0011: they place and own nothing), so they
change what people see, never ownership, islands or evidence. Proposed groups arrive as a
reviewable change, with the reasoning in each group's description; the user accepts, edits or
discards them. Several groupings can coexist as views ("by domain", "by layer", "by team"). A
group lives in the **lowest authored composition that references all its members** (one file's
groups in that file; groups spanning files in the authored ACF that composes them); for groups
spanning repositories that is the Work Space's Stitches ACF, whose `core.workspace` root is
widened to link groups as well as Stitches. Never in the generated Work Space ACF (Fable's second
pass; owner confirmed, 2026-11-02). In a diamond (two compositions both compose the members) there
may be several lowest compositions: the group records the **author's chosen home**. A group in
the view a person owns (a schema and services group) goes in the backend composition; the Stitches
ACF holds Work-Space-wide groups or those with no suitable writable composition.
**Groups and islands:** accepting a visual group never changes an existing island. Selecting a
group as an island root expands it to its members and changes the selection; the plan captures
those members and their generations, so a later AI regrouping cannot change an approved run (the
code already follows group inclusions in `pw_isolate::island`).

**Render plugins choose their traversal.** A render plugin already owns the canvas and rail for
the files it opens (ADR 0017); it also chooses how it walks the graph, through the IDE's one
traversal (`pw_core::traversal`: which link kinds, which depth, which groups, collapsed or
expanded externals). The Work Space chooses its default view (`defaultViews`), so a code-heavy
Work Space can open in a 3D force view and a backend Work Space in a schema view, and the user can
switch with Open with.

**Scale this implies.** One Work Space ACF can reach hundreds of thousands of blocks, so the §5
requirements stop being optional: the bounded seek path, selective reads, a generation-bound
reverse index, dense slot arrays, the shared base plus overlay, and budgets on Fable's fixture C
(a 200k-block graph). Renderers draw what is in view (groups collapsed, externals
collapsed), never the whole graph at once.

### ACFs composed of ACFs (owner, 2026-11-02)

**Direction (owner).** An ACF can be composed of many ACFs. That gives scope: one ACF can use
different plugins, and a different renderer, than another. Clicking a reference opens the other
ACF. This needs some orchestration between the files, and **reference conflicts are warnings**.

**Composition generalizes mounts.** Mounts today (block-model "Mounted ACFs") let a file link to
another file's blocks by qualifier (`patchwork/sys.host`), only across repositories, and "mounts
do not nest". Composition lifts both limits:

- **Any ACF may compose others**, inside a repository as well as across them, through `core.acf`
  reference blocks (already a core type: `path`, loaded lazily). A composed ACF's blocks are
  addressed by a **qualifier path**: at the top a root's id, below it the **key of the `core.acf`
  block** that composes the file (`patchwork/backend/db/orders.table`), so composition **nests**;
  the Work Space ACF is the top of the tree. A cycle of compositions is an error in the composing
  file (`acf.composition-cycle`).
- **Code changes nesting needs:** today `qualifier()` splits once at `/` (`pw-core/src/acf.rs`),
  `compose()` leaves a mounted file's own qualified links untouched, and `block.id-unqualified`
  forbids `/` in ids. Nesting needs qualifier paths, re-qualification of a member's qualified links
  relative to its composing file, and the id rule kept (a block id still contains no `/`).
- **One canonical home per file.** Every composed file has one **home identity** (its root and
  path, through aliases when moved); a qualifier path is a **view path**, a way to navigate to
  it, never a second identity. If A composes B and C and both compose D, D appears at two view
  paths and is one file: island membership, incoming edges, coverage and edits deduplicate by home
  identity. Qualifier paths define their escaping (a key containing `/` is escaped), are relative
  to the composing file, and survive file moves through recorded aliases.
- **Writes name their home file.** A write in the generated Work Space ACF or any composition
  names one explicit writable home file and its captured generation; routing by repository root
  alone is not enough when two ACFs share a repository. Scripts, the CLI and the desktop follow the
  same rule.
- **The projection directory records provenance.** The generated Work Space ACF's directory lists,
  per member: its home identity, the source generation it was read at, its descriptor identities
  and its coverage. **"Published"** (this generation is internally consistent) and **"complete
  for this query"** (no unavailable or collapsed source on the query's frontier) are separate
  fields: a published generation can still have externals collapsed or members unavailable.
- **Composed ownership conflicts.** Two valid files can give the same unit incompatible owners:
  every reference resolves, yet the ownership conclusion is invalid. That is
  `acf.ownership-conflict` (error on the composition): the affected island and merge claims are
  withheld until it is resolved. It is not one of the reference warnings.
- **Pack versions and permissions.** A member's frozen descriptors and slot caches resolve in its
  **home file's descriptor context**. Opening a referenced file selects its renderer under the
  normal plugin grants; a file's plugin table is provenance, never permission to load native code
  (ADR 0017 consent still applies).
- **Cross-file hops are budgeted.** A walk crosses into a composed file only within the run's
  cross-file hop budget (default 1, at most 8), each hop counted against the walk's visit and byte
  budgets; a stop at the budget is reported as incomplete coverage (§2), not as absence.
- **Islands across files.** A block in a composed file owned by a System in another file (a schema
  in `backend/db.acf` owned by `patchwork/sys.orders`) enters that System's island: closure runs
  over the composition, and the island's narrowed ACF is itself a composition of narrowed members.
- **Each ACF keeps its own scope:** its own plugins (the packs its blocks use, recorded in its
  plugin table) and its own default renderer. A backend schema ACF can use a database plugin and a
  schema renderer while the architecture ACF above it uses `patchwork-architecture` and a 3D view.
  - **Renderer:** today `defaultViews` is keyed by file extension in the user's preferences
    (`pw-store/src/prefs.rs`), which nobody else sees. A per-file default view lives on the
    composing file's `core.acf` block (`view`), so everyone sees it; preferences keep a per-user
    override.
  - **Plugins and registry:** one registry per session (§2); whitelists are per pack and apply
    everywhere, with the Work Space's shared acceptances on top, so there is no per-file accept
    context. A member written with another version of a pack opens with that version's
    descriptors: blocks whose types are incompatible are frozen (read-only), the rest are editable.
- **Navigation:** a `core.acf` block, or any link whose target is in another ACF, is a
  reference. Clicking it opens that ACF in its own renderer (Back returns). A renderer may also
  draw a composed ACF *inline*, collapsed or expanded, through the one traversal, when it knows
  the other file's types; otherwise it draws the reference as a single node that opens the file.
- **Authority stays per file.** Each ACF is authored, versioned and saved on its own (by the
  repository that owns it); an edit is admitted through that file's session (edits route home);
  a reference root's files are read-only. The Work Space ACF is the composed, rebuildable view
  over them, kept under `.patchwork/`, never the source of truth for a repository's blocks.

**No separate join file type (owner, 2026-11-02).** Joining ACFs needs two things, and both
already exist: *which files belong together* (roots, repositories, paths: hand-edited, so it is
the plain config `patchwork.workspace.json`) and *how they connect* (Stitches, references, groups
spanning files: typed, linked, validated blocks, so they are an ACF: the Stitches ACF and
`core.acf` references). A third format would duplicate one of them and need its own codec, viewer,
merge and CLI. Instead, composing is a **role**, not a format:

- A **composing ACF** is an ordinary `.acf` file marked by its **root block's type**:
  `core.composition` (new built-in type, proposed) for an authored composition, `core.workspace`
  for the top one. The IDE and render plugins open such a file as a composition: one node per
  composed file (opening it in its own renderer, or expanding it inline), plus the links between
  them.
- The **Work Space ACF is generated** from `patchwork.workspace.json` plus the Stitches ACF it
  names, cached under `.patchwork/`, never edited by hand: the top composition.
- **Smaller compositions are authored** like any ACF (a backend ACF joining a schema ACF and a
  services ACF), versioned in their repository.

**Orchestration between files.** The IDE keeps composed files consistent:

- **Sessions:** opening a composition mounts each file it reaches lazily, in its own session;
  one writable file per invocation (§2) still holds, and a change in one file refreshes the views
  that compose it.
- **Keys and renames:** cross-file references use authored keys (ADR 0019 decision 5); a rekey
  records an alias, so references from other files keep resolving and are reported for update.
- **Deletes and moves:** deleting a block that other files reference is allowed in its own file;
  the references become dangling and are reported (below).
- **Plugins:** a composed file whose plugin is not loaded opens read-only with frozen records
  (ADR 0019); references into it still navigate.

**Reference conflicts are warnings.** Inside one file, the block model's rules stay errors. A
problem with a navigation reference **between files** is a **warning** on the referencing block,
because the other file is edited, versioned and loaded independently. **Declared Stitches are the
exception:** a Stitch's sides and Endpoints, and the crossings checked against them
(`workspace.crossing-declared`, `stitch.crossing-declared`), are architecture declarations, so
`patchwork check` keeps their failures as **errors** even across files (AGENTS rule 4, hard rule
5): a Stitch whose side vanished fails the check instead of passing as a warning. Warnings:

| Warning | When |
|---|---|
| `acf.reference-dangling` | the target key no longer exists in the referenced file |
| `acf.reference-type` | the target exists but is not a type the link allows |
| `acf.reference-unaccepted` | the interaction is not accepted (§13) by the files' plugins or the Work Space |
| `acf.reference-unavailable` | the referenced file is missing, unreadable, or its plugin is not loaded |
| `acf.reference-aliased` | the target was rekeyed; the reference resolves through an alias |

A warning never blocks opening, editing or saving either file. It does affect what may be
concluded: a warned reference, an unavailable file, a missing plugin or a collapsed external on a
query's **frontier** makes that query's coverage incomplete there (§2), whether or not a returned
path crosses it, and a check that authorizes a change (a merge preview, an Apply, a qualification)
treats it as unknown, not as absent.

**Proofs.** `Mount.lean` proves that renaming keeps a graph well formed and that the union of
well-formed graphs over disjoint Systems is well formed (`union_wellFormed` needs both inputs well
formed and disjoint). That does not extend to nesting by itself: in a diamond, D's second
occurrence is either the same Systems (disjointness fails) or a renamed duplicate (identity is
wrong). The proof plan is therefore: (1) define **canonicalization** (one home identity per file,
deduplication of diamonds); (2) prove the **resolved projection** of a finite composition sound,
reusing `union_wellFormed` over canonical members; (3) prove separately which **unresolved
frontiers must be reported** (the coverage rule of §2). That warnings are always reported, never
hidden, is also covered by tests (every warning rule has a fixture that must report it).

**Contracts this changes when accepted:** block-model (`core.composition`; "Mounted ACFs":
composition nests, any ACF may compose others, qualifier paths, `acf.composition-cycle`, the
warning table for navigation references, declared Stitches staying errors), acf-encoding
(qualifier paths in the mount table), plugins (the `acf` row's functions move to the IDE; per-file
default views on `core.acf`), workspace-store (`workspaceVersion` for `acceptances`), ADR 0019
decision 9 (amended for nested composition; decision 7's merge-domain protection, "a block never
exported to a narrowed clone is outside the merge domain", is kept), acf-encoding
(`encoding.fidelity` becomes the semantic rule of §10 question 7).

## 14b. Notes and tags: context for people and agents (owner direction, 2026-11-02; proposed)

**Direction (owner).** Blocks carry short human- and AI-written context: a **Summary** (what it
is), an **Intent** (what the user wants from it) and a **Reason** (why it exists), each optional.
They are blocks, the NifSkope way (as `NiAlphaProperty` hangs off a node), not members of every
block. Notes carry when they were written and last updated, in a global time with no time zone
ambiguity, which model or person wrote them, and a status. Blocks also carry **tags**, defined per
repository, for context at a glance and fast queries: `legacy`, `planned`, `deprecated`,
`experimental`, so an AI doing a cleanup can ask for everything tagged `deprecated`.

**Notes (phase N1).**

- **Types.** `core.note`, the base, with `core.summary`, `core.intent` and `core.reason` extending
  it; a plugin adds its own kinds the same way (`architecture.decision`, `architecture.question`).
- **Attached** by an inline, **owned** `notes` link declared on `core.abstract`, so every type has
  it and the tree and details panel show notes as rows on their block, never as graph nodes.
  Owned, never shared: a note travels with its block through clones, islands and extraction; a
  reason that explains several Systems belongs on their Group (Fable, Astra).
- **Fields** of every note:

  | Field | Type | Meaning |
  |---|---|---|
  | `text` | string, bounded (4 KiB) | the note itself |
  | `author` | string | who wrote it: a model (`claude-opus-5-5`, `gpt-astra`), `user:<name>`, or a script (`script:<action id>`) |
  | `created`, `updated` | string, **RFC 3339 in UTC** (`2026-11-02T17:22:45.120Z`) | when it was written and last changed. Always UTC with `Z`, millisecond precision; never a local time or an offset, so two machines in different zones agree and sort the same. Only the UI converts to the viewer's local time, for display |
  | `status` | string: `draft`, `current`, `stale`, `superseded` | whether it is still believed. `stale` is set, never inferred silently, when its basis no longer matches (below) |
  | `basis` | string | the fingerprint of what it described when written (the owner block's content, and for a System its code's digest), from the inputs record (I1), so a Summary that outlives the code it summarised is reported stale rather than shown as current |

- **Writing.** `acf:set` sets `created` (if absent), `updated` and `author` itself, from the call
  (`author` is the caller's declared identity; the host never trusts a client-supplied time);
  scripts get `this.Notes("intent")`, `this.Note("summary")` and a `SetNote(kind, text)` that does
  the same. Ids are derived from the owner (`sys.orders.summary`, `.intent`, `.reason`; a second
  note of a kind gets `<owner>.<kind>.<slug>`) and are rekeyed by `acf:move` / `acf:rekey` with their owner.
- **Conversion (greenfield, in N1's change).** Every pack's own `summary` field (the architecture
  and testing packs', and the four core view types' in `core-blocks.json`) is retired in its
  ledger; the data becomes `core.summary` notes; the Work Space view generator emits notes.
  `check` never interprets note text.

**Tags (phase T1).**

- **Vocabulary per repository.** A tag is a block, `core.tag` (`name`, `description`, an optional
  `color`, and an optional **role**), declared in the ACF that describes that repository; a Work
  Space ACF holding several repositories declares each tag with the root it belongs to
  (`root: plugins`), and a tag of another root is a different tag even with the same name. The
  IDE ships no fixed list; it suggests `legacy`, `planned`, `deprecated` and `experimental` when a
  repository declares none.
- **Applied** by a `tags` link on `core.abstract` (a **reference**, not owned: one tag marks many
  blocks; removing a tag in use is refused like any linked block). Tags describe; they never
  place or own (as Groups, ADR 0011).
- **Roles give a tag meaning to the IDE**, read by role like fields (no tag name is ever
  hard-coded, rule 2): `lifecycle: planned` (the code is not expected to exist yet: what
  `status: planned` means today, which this replaces), `lifecycle: deprecated` (still built,
  slated for removal: `check` reports new references into it), `lifecycle: legacy`. A tag
  without a role is plain context.
- **Queries.** `acf:find` gains `tag` (blocks carrying it, bounded, truncation reported), `acf:walk`
  can filter by tag, scripts get `this.Tagged("deprecated")` and `HasTag`, and the renderer's
  overlay layers can colour by tag. An agent doing a cleanup asks for `deprecated` and `legacy`
  blocks and their incoming links in one call.
- **History.** Tagging and untagging are link changes, so the change log (L1) records who tagged
  what, when and why (`note`).

**What this replaces.** The per-type `summary` fields and the `status: planned` lifecycle field
(both retired in their ledgers, data converted, greenfield). The rest of the block model is
unchanged.

## 15. Threads: run-time connections (owner direction, 2026-11-02; proposed)

**Direction (owner).** A Stitch represents a connection between Systems that the code needs to
compile, build and link. Some connections are softer: a System calls a web server's API, publishes
to a queue, or reads a database over the network. It does not rely on the other side to compile,
build or even exist locally. Those are **Threads**.

| | Stitch | Thread |
|---|---|---|
| Needed to compile or link | yes | no |
| Other side exists locally | yes | not necessarily: another System of the Work Space, or an external service |
| Joins through | Endpoints (code symbols) | a **route**: protocol plus method and path, topic, queue, table or address; optionally mapped to an Endpoint (the handler) or a `distributed.endpoint` |
| Found by | the language pack resolving symbols | the pack spotting client calls (URLs, routes, topics; weak at the syntax tier), configuration, and observed traffic (OpenTelemetry spans) |
| Cut in an island by | E1, at build time | E2 (in-process interposition) or E3 (a network proxy); never E1 |

**The type.** `architecture.thread`, owned by the architecture plugin beside `architecture.stitch`
(it is not a core type: rule 2). Fields: `protocol` (`http`, `grpc`, `amqp`, `kafka`, `sql`, …),
`route` (a pattern: `POST /invoices/{id}`, a topic, a table), `direction` (`request`, `publish`,
`subscribe`, `remote-read`, `remote-write`), `summary`, `contracts`, `status`. Links: `from` (the
calling System, crossing role `sides`), `to` (the target System, internal or external, crossing
role `sides`), `handler` (optional: the Endpoint that serves the route, crossing role `via`). It
uses the same crossing roles as a Stitch, so the IDE's code system stays generic (C6, §11); a
Thread differs from a Stitch by its links' **relation kind** (§11), which is remote, not link-time.
The `distributed` pack's `calls` / `publishes` / `subscribes` / `reads` / `writes` describe the
same connections between cloud components; they map onto Threads (a `distributed.service` calling
a `distributed.endpoint` is a Thread whose route is that endpoint's), accepted by the architecture
plugin (§13), rather than a second model.

**Rules (proposed).**

| Rule | Statement |
|---|---|
| `thread.crossing-declared` | A remote call the pack finds (a client call with a resolvable route, a topic or table name) from code System A owns to a route System B serves, or to an external service, needs a Thread from A to B whose `route` matches. Reported per (A, B, route). |
| `thread.route-served` | A Thread's route is served by its target: the target's code registers a handler for it (pack fact), or it maps to the target's Endpoint, or traffic shows it served. Otherwise the Thread is **broken** or **unknown** (§16). |
| `thread.used` | A Thread is used: the pack sees the call, or traffic shows it. An unused Thread is reported like an uncalled Endpoint (`endpoint.symbol-called`). |

A dynamic URL, a host from configuration or an environment variable is an **unknown** at the
caller's System (the C0 rule), never a missing Thread.

**In islands.** A Thread whose target is outside the island is part of the boundary, with
run-time policies: **pass** (the real network), **stub** (a mock server, or a recorded replay of
captured interactions), **block** (the proxy refuses the connection with a defined error),
**fault** (latency, errors, cut connections; Toxiproxy is in the reference library). The island
record states, per Thread, which tier actually enforced it (E2 interposition of the client, E3
proxy, E4 sandboxed network); a Thread no mechanism can cut is listed as **unenforced**, never
reported as blocked. Language packs declare which client libraries they can interpose
(`interpose`, language-packs §3), and the boundary analysis (language-packs §8) lists Threads
among what omitted code can still reach.

**Evidence.** Threads are often only partly known, which the coverage frontier (§2) already
handles: "no caller of `POST /invoices`" is unknown wherever traffic was not observed or the
caller's code could not be resolved. Static evidence (`possible`), configuration (`resolved` for a
configuration), traffic (`observed`) and proxy enforcement (`enforced`) keep their separate
provenance (acf-binary-encoding §7).

**Prerequisite (Fable's review).** A Thread reuses the `sides` / `via` crossing roles, and the
only thing distinguishing it from a Stitch is the link's **relation kind**, which the registry
does not have yet. Shipped before it, `crossings()` would treat a Thread like a Stitch: it would
"declare" every call between its two Systems, `session policy` would accept pass / stub / block on
it and an E1 build would report it enforced. So relation kinds, carried on the pack's link
declaration and read by `crossings()` and `items()`, land **before** `architecture.thread`, and
the first Thread test is that a Thread never satisfies a missing Stitch. Also:
- `thread.used`: an unused Thread is **unverified** (as name-only methods are), not a violation,
  until a pack resolves routes; route spotting is weak at the syntax tier.
- `thread.route-served`: observed traffic is `observed` provenance; it shows the route was served,
  but it does not satisfy a static rule.
- The type records **required / optional per operation** (a field, not prose), and a run with an
  unenforced **required** Thread is reported as **not isolated** (E0) for that island, not merely
  listed.

**Two independent questions** (Astra). A Stitch asks: does the caller use an Endpoint the
callee exposes, and can the island build with the declared facade? A Thread asks: which
configured destination and operation can it reach, and during this test was the request passed,
stubbed, blocked or left unenforced? Checkout may compile with Payments offline and still be
unable to complete a purchase, so **run-time does not mean optional**: whether a Thread is
required or optional is recorded per operation, separately. Declaration matching includes the
relation kind, so **a Thread never satisfies a missing Stitch, and a Stitch never satisfies a
missing Thread** (the first acceptance test). A successful request is an observation for that
destination and configuration; no observed request leaves usage unknown outside the observed
traffic. The UI says "run-time connection".

**Naming.** In code, "thread" also means a concurrency thread, which language packs and flow
analysis talk about. Docs and UI say **Thread** (capitalised, a run-time connection) for the block
type and "OS thread" or "concurrency" for the other.

## 16. Link states: intact, broken, probably moved, unknown, stale (owner direction, 2026-11-02)

**Direction (owner).** When a System calls functions that no longer exist, show it visually as a
broken Stitch or Thread. The design rule that makes it honest: **broken** (there is evidence the
target is gone) is never shown for **unknown** (we cannot tell).

| State | Stitch: when | Thread: when | Drawn as |
|---|---|---|---|
| **Intact** | its calls resolve to an Endpoint's item | the route is served (`thread.route-served`) | a normal line |
| **Broken** | an Endpoint's symbol no longer exists in its owner's code (`SymbolStatus::Missing`); or a call names an item in a crate the pack indexed **completely**, and that item is gone (a **dangling** call) | the target no longer serves the route, or the target block was removed | a cut line (split, red), with the call sites listed |
| **Probably moved** | the Endpoint's binding is *lost* with exactly one candidate of equal fingerprint (`probable rename or move`, already computed) | the route moved to a new path with the same handler | a cut line with a "Rebind to `x::y`?" action |
| **Unknown** | unresolved references on it, methods matched only by name (`unverified`), pack limits on either side, an unavailable file (§2 frontier) | a dynamic URL, an unreachable target, no traffic observed | a grey dashed line |
| **Stale** | its evidence predates a change to either side (`evidence.stale-visible`) | same | a faded line (as stale halos are drawn today) |

**The same completeness gate applies to `Missing`** (Fable's review). `SymbolStatus::Missing`
today arises both when the item is gone and when the owner's crate was not indexed (a failed
`cargo metadata` leaves every symbol missing), so "broken" for a missing Endpoint symbol also
requires that the owner's crate was indexed completely; otherwise it is unknown. Since "indexed
completely" rarely holds for a Rust crate with `macro_rules!` or `include!`, broken will be rare
at the syntax tier, which is honest. More states and rules:
- **No Endpoints** (a Stitch that declares a dependency but names nothing) and **planned** (code not
  written yet) are states of their own, drawn distinctly; an **uncalled** Endpoint (a violation)
  marks its Stitch.
- **Stale is a second dimension**, not a state on the same scale: a line can be broken and stale;
  staleness fades it, it does not replace the state.
- **The overlay is evidence**: it carries the generation it was computed from, so a renderer never
  draws yesterday's break as today's.

A Stitch with several Endpoints can be **partly broken**: the line shows a break marker and its
details list which Endpoints or calls are gone. States combine by severity: broken over probably
moved over unknown over stale over intact, with every contributing cause kept.

**Computed once, drawn everywhere.** The IDE's code system computes the state per Stitch and
Thread (with its causes, sites and coverage) and publishes it as an **overlay layer** through the
mechanism the `acf-graph` plugin already offers (`acf-graph:mark`, overlay layers, phase C5). Every renderer,
the 3D view, a schema view and the Block Details (which lists the broken call sites with file and
line), shows the same answer; a renderer may choose how to draw a state, never whether a state
applies. The same states feed `check`, `session plan` and the merge preview: **broken** may block
a merge or an Apply, **unknown** may only withhold a conclusion, never assert one.

**Dangling calls (added to C0).** Today the crossing loop skips a reference whose path resolves
(`resolved: Some(path)`) to an item no entity has (`crates/pw-isolate/src/code.rs`, the
`f.entity(to)` check), so a call to a deleted function disappears. C0 keeps it as a **dangling**
reference at the caller's System: **broken** when the target crate was indexed completely (no pack
limits on it, no unfollowed `pub use`, no macro-generated items it could be), **unknown**
otherwise. A dangling call into another System's crate marks the Stitch between them broken
(or unknown) per the table above.

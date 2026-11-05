# Contract: ACF encoding (binary, format version 1)

Normative for the ACF codec (ADR 0019; [design](../design/acf-binary-encoding.md)).
**Status:** built (E1): `pw_core::encoding` (`encode`, `decode`, `read_acf`, `descriptor`,
`pack_identity`), `patchwork acf convert`; editable sessions over it in `pw_store::mount` and the
`acf-graph` plugin's functions (E2). **An ACF is this binary encoding and nothing else.** JSON is a projection for import and export
(`acf:pull`, `acf:push`, `acf:convert`), never a stored ACF. Where the code doesn't conform yet:
the [roadmap's known gaps](../roadmap.md#known-gaps).
Lean: `Layout.lean` for layouts and interning (ADR 0030); byte decoding is a named proof gap
(ADR 0019).

## Conventions

- Little-endian. `varuint` = LEB128, at most 10 bytes, canonical (no redundant continuation
  bytes); `varint` = zigzag `varuint`. A non-canonical or overflowing varint is
  `encoding.varint-invalid`.
- `str` = a `varuint` index into the string table. `opt str` = `varuint` index + 1, 0 = absent.
- Every count, length, offset and nesting depth is checked against the section bounds and the
  limits below **before** anything is allocated. A violation refuses the file
  (`encoding.bounds`); nothing is guessed or repaired.

| Limit | Value |
|---|---|
| File size | 256 MiB |
| Sections | 32 |
| Strings | 16 Mi entries, 1 MiB each |
| Types | 65 536 |
| Blocks | 16 Mi |
| Members per block | 65 536 |
| Targets per link | 1 Mi |
| Nesting of open values | 64 |

## Header (fixed, 24 bytes)

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | magic `41 43 46 00` (`ACF\0`) |
| 4 | 2 | format version `u16` = 1 (`encoding.version`: any other is refused) |
| 6 | 2 | reserved, 0 |
| 8 | 8 | required-feature flags `u64` (a set bit this reader does not know is refused: `encoding.feature-unknown`); none defined in version 1 |
| 16 | 4 | section count `u32` |
| 20 | 4 | CRC-32C of bytes 0–19 |

## Section directory

Follows the header: per section `kind u16, reserved u16, offset u64, byteLength u64, count u32,
crc32c u32` (28 bytes). Sections lie inside the file, do not overlap, and appear once each;
the checksum covers the section's bytes (`encoding.checksum`). Kinds, all required in version 1
unless noted:

| Kind | Section |
|---|---|
| 1 | Strings |
| 2 | Plugins |
| 3 | Types |
| 4 | Mounts (may be empty) |
| 5 | Block directory |
| 6 | Keys |
| 7 | Blocks |
| 8 | Roots |
| 9 | Templates (may be empty) |

Unknown kinds below 0x8000 are refused; kinds from 0x8000 are optional extensions, skipped
unless a feature flag requires them.

## Sections

- **Strings:** `count` entries of `varuint length, bytes` (valid UTF-8; `encoding.utf8`). Index 0
  is the empty string. No duplicates.
- **Plugins:** per plugin `str id, str version, packRawSha256 [32], packRawByteLength u64`. Index 0
  is always PatchWork's built-in `core` pack; the others are the plugins whose types the file uses,
  in first-use order. A plugin with no known pack is recorded with an empty version and a zero
  hash.
- **Types:** per type, in first-use order: `localType u64` (`pluginIndex << 32 | permanentTypeNumber`),
  `str qualifiedName`, `descriptorEncodingVersion u16`, `varuint length`, the descriptor in its
  **stored form** (the layout below with every string as a `str` index into this file's table, so
  strings are shared across types), then `descriptorSha256 [32]`: the SHA-256 of the descriptor's
  **canonical form** (the same layout with strings inline as `varuint length, bytes`), which does
  not depend on the file. A reader rebuilds the canonical form and checks the hash. This is the
  [block type hash](#in-memory-adr-0030).
- **Mounts:** per mount `str qualifier`. Mount 0 is always the empty qualifier: **this file**, for a
  link to a key it does not contain (an invalid document still round-trips); the others are the
  repositories its links reach (ADR 0018), in first-use order.
- **Block directory:** per block, in wire-index order: `varuint typeEntry, u64 recordOffset
  (into the Blocks section), varuint recordLength`.
- **Keys:** per keyed block `str key, varuint wireIndex`, sorted by key bytes (binary search);
  keys unique (`encoding.key-unique`).
- **Templates** (ADR 0024): per template by first use, `u64 localTemplate`, `str qualifiedName`.
  `localTemplate` is `(pluginIndex << 32) | number`, 0 when the writer knew only the name. The name is what
  survives the plugin being gone, so a save keeps a template no registry holds.
- **Blocks:** per block a record: `varuint template` (0 for none, else 1 + its entry in Templates; frozen is
  the reader's judgment, never stored), `opt str displayName`, `varuint memberCount`, then per member `varuint memberIndex` (a [common member](#common-members)'s
  index, or 4 + its position in the type's descriptor) and its value: a field's is a **tagged value** (so a value that does not match
  its declared kind still round-trips; validation reports it), a link's is `targets`; then
  `varuint openFieldCount` and per field `str name, tagged value`; then `varuint openLinkCount` and
  per link `str label, targets` (fields and links the descriptor does not declare). `targets` is
  `varuint count` and per target `varuint ref`: `ref = 2·i` is wire index `i` of this file,
  `ref = 2·(m·2³² + k) + 1` is key string `k` in mount `m`. Keys live in the Keys section, not in
  the record.
- **Roots:** `targets`.

## Common members

`children`, `references`, `notes` and `tags` belong to the format, so a descriptor doesn't list them and
`memberCount` doesn't count them. Their shapes are fixed here, and changing one is a format change.

| Member | Identity `(plugin, type, number)` | Wire `memberIndex` |
|---|---|---|
| `children` | `(core, 0, 1)` | 0 |
| `references` | `(core, 0, 2)` | 1 |
| `notes` | `(core, 0, 3)` | 2 |
| `tags` | `(core, 0, 4)` | 3 |

Type number 0 is reserved for them: real types start at 1, so no plugin's member can collide. A type's
own members start at wire index 4. In memory they are the first four slots of every layout, so
`names[i]` and `doc_slot` treat them like any other member.

## Effective descriptor (`descriptorEncodingVersion` 4)

Layout (`s` = a string: inline in the canonical form, a `str` index in the stored form):
`varuint tagCount, s…` (the type's block type tags, ADR 0031), then `varuint memberCount` and per
member, ordered by member number: `u32 memberNumber, s name, u8
memberKind (0 field, 1 link)`, and for a field `u8 valueKind (0 string, 1 int, 2 float, 3 bool, 4
stringList, 5 json), u8 required`, for a link `s kind, u8 role (0 forward, 1 back), u8 delete (0
owned, 1 back), u8 cardinality (0 one, 1 many), u8 ordering (0 sequence, 1 set), u8 owner, u8
crossing (0 none, 1 sides, 2 via), u8 required, varuint targetCount, s…`; then `u8 openFields`,
`varuint distinctGroupCount` and per group `varuint count, s…`; then `u8 predicate` and `varuint
keyCount, s…` (a predicate's key fields, ADR 0021: a type that becomes or stops being a predicate
has another descriptor, so existing data is never reinterpreted). Titles, descriptions and other
presentation text are not part of it. Every type and member must have its permanent number
(`encoding.type-unnumbered`).

## Values

Every field value is a **tagged value**: `u8 tag` then — 0 null; 1 false; 2 true; 3 `varint`
(fits `i64`); 4 `varuint` (unsigned beyond `i64`); 5 `f64` bits, exact (finite only); 6 `str`; 7
`varuint length, bytes`; 8 array (`varuint count, values`); 9 object (`varuint count`, then `str
key, value`, keys unique, in their order). Nesting is bounded (64).

## Decoding rules

- **Determinism:** strings are interned in a fixed order (plugin ids and versions, type names,
  mounts, keys in wire order, then record contents, roots and descriptor strings), types and
  plugins in first-use order, keys sorted. Encoding a decoded file reproduces its bytes.
- **Added optional members:** when the installed descriptor is the recorded one plus optional
  members with new numbers, the type isn't frozen, and the mount has one layout for it: the
  **installed** one. The recorded descriptor only decodes the records and checks fidelity. Each block
  is laid out in the installed layout at mount, with the new member's present bit clear, so it reads
  as null and its first assignment writes a slot that is already there. No row changes stride while
  mounted, and a binding meets the new layout through its hash. The next save writes the installed
  descriptor. Any other difference is incompatible.
- **Open data a new member claims:** a type with `openFields` may already hold a value under the name a
  later version declares. The value is never dropped. If it fits the member's kind it moves into the
  slot and reports `encoding.open-field-claimed`. If it doesn't, it stays in the block's spill, is
  reported as `encoding.open-field-conflict` and reads as any wrong-kind spilled value does; the block
  isn't frozen. A member's name decides this, not its number, and an explicit assignment replaces
  the value because that is a deliberate write.
- **Self-describing:** a block whose type's plugin is missing, or whose installed descriptor hash
  differs incompatibly, decodes through its embedded descriptor and is **frozen**: shown with its
  values and the missing definition named, written back byte-for-byte, and pinned with every
  string and block index it uses (no renumbering, compaction, deletion or structural edit whose
  effect on it is unproven). A type is never resolved by qualified name alone when its descriptor
  is incompatible.
- **Same descriptor, different pack bytes:** decoded normally; the provenance difference is
  reported.
- **Fidelity:** an editable mount requires that re-encoding the decoded document, under the pack
  identities the file recorded, reproduces it byte-for-byte (`encoding.fidelity`). A pack update
  therefore never locks a file: the next save records the installed packs.

## In memory (ADR 0030)

`pw_core::document::Document` lays a decoded file out in rows; `pw_core::layout` and
`pw_core::strings` are normative for offsets and handles.

- **Row:** `key u32, name u32, template u32, spill u32`, the members, then one present bit per
  member, rounded up to 8 bytes.
- **Member order:** the common members (`children`, `references`, `notes`, `tags`), then the type's
  own by member number, each naturally aligned. A common member's offset is the same on every
  type; any other offset belongs to its layout alone (ADR 0031).
- **Slots:** string 4 (handle), int 8, float 8 (exact bits), bool 1, json 4 (arena index),
  stringList and link 8 (span).
- **Spill:** a value a slot can't hold (undeclared, null, another kind, an `int` above `i64::MAX`, an
  integer in a `float` field) stays with its block and round-trips. Its present bit is clear, so **a
  clear bit with a non-zero spill index in the header means look in the spill**: only a clear bit
  with no entry there is absent. Every reader follows this rule, a plugin's `RowSlot` included.
- **Block type hash:** `descriptorSha256`, the one check for a block type (ADR 0030). A layout is
  computed from the descriptor, so the same hash means the same layout, and a binding is good exactly
  while its hash matches. Types have no version number. A change a binding doesn't read, such as a
  link's allowed targets, also moves the hash, and the script compiles again. A difference
  against the file's recorded hash means compare the descriptors: only that says grown or frozen.
  How members are placed belongs to the format, so a stored binding also records the format version.
- **Member names:** a `BlockLayout` keeps its slots free of strings and holds one pointer to a list
  of name handles, where `names[i]` is the name of `slots[i]`. The list belongs to the layout, not
  the registry: handles belong to a session's pool, and a frozen block's names are the ones its
  recorded descriptor gives. A lookup by name calls `find`, never `intern`, so an unknown name can't
  grow the pool, then compares handles. A name `find` doesn't know is on no block.
- **Handles:** comparable inside one session's pool only; 0 is none. A handle is never written to
  a file, kept across sessions or hashed: the canonical form holds a name's text.

## Rules

| Rule | Statement |
|---|---|
| `encoding.version` | The format version is one this reader supports. |
| `encoding.feature-unknown` | No required-feature flag this reader does not know. |
| `encoding.bounds` | Every count, offset, length and depth is within the section and the limits. |
| `encoding.checksum` | Header and section checksums match. |
| `encoding.varint-invalid` | Varints are canonical and do not overflow. |
| `encoding.utf8` | Strings are valid UTF-8. |
| `encoding.key-unique` | Keys are unique and sorted. |
| `encoding.fidelity` | An editable mount re-encodes to the same bytes under its recorded pack identities. |
| `encoding.descriptor`, `encoding.value` | Descriptors and tagged values are well formed (known kinds and tags, finite floats, unique object keys). |
| `encoding.type-unknown`, `encoding.type-unnumbered` | Encoding refuses a type neither installed nor recorded by the file it was decoded from, and an installed type or member without its permanent number. |

Notes (decoding succeeds; reported by `decode` and `patchwork acf convert`):
`encoding.type-missing` (a type's plugin is not installed: its blocks are frozen),
`encoding.type-changed` (the installed descriptor differs incompatibly: its blocks are frozen),
`encoding.type-grown` (the installed descriptor only adds optional members: nothing is frozen),
`encoding.open-field-claimed` (a new member took an open value of its kind),
`encoding.open-field-conflict` (an open value doesn't fit a new member of its name: it stays in the spill),
`encoding.pack-differs` (the recorded pack bytes differ from the installed ones).

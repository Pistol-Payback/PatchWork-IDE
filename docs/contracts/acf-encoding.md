# Contract: ACF encoding (binary, format version 1)

Normative for the ACF codec (ADR 0019; [design](../design/acf-binary-encoding.md)).
**Status:** built (E1): `pw_core::encoding` (`encode`, `decode`, `read_acf`, `descriptor`,
`pack_identity`), `patchwork acf convert`; editable sessions over it in `pw_store::mount` and the
`acf-graph` plugin's functions (E2). Every ACF reader accepts both encodings (the **dual
reader**); ACF files stay JSON on disk ([block model](block-model.md#acf-files)) until the cutover.
Lean: none (byte decoding is a named proof gap, ADR 0019).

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
  not depend on the file. A reader rebuilds the canonical form and checks the hash.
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
  the reader's judgment, never stored), `opt str displayName`, `varuint memberCount`, then per member `varuint memberIndex` (its position in the
  type's descriptor) and its value: a field's is a **tagged value** (so a value that does not match
  its declared kind still round-trips; validation reports it), a link's is `targets`; then
  `varuint openFieldCount` and per field `str name, tagged value`; then `varuint openLinkCount` and
  per link `str label, targets` (fields and links the descriptor does not declare). `targets` is
  `varuint count` and per target `varuint ref`: `ref = 2·i` is wire index `i` of this file,
  `ref = 2·(m·2³² + k) + 1` is key string `k` in mount `m`. Keys live in the Keys section, not in
  the record.
- **Roots:** `targets`.

## Effective descriptor (`descriptorEncodingVersion` 2)

Layout (`s` = a string: inline in the canonical form, a `str` index in the stored form):
`varuint ancestorCount, s…` (qualified names, nearest first, the type itself excluded), then
`varuint memberCount` and per member, ordered by `(declaringPluginId, declaringTypeNumber,
memberNumber)`: `s declaringPluginId, u32 declaringTypeNumber, u32 memberNumber, s name, u8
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
- **Self-describing:** a block whose type's plugin is missing, or whose installed descriptor hash
  differs incompatibly, decodes through its embedded descriptor and is **frozen**: shown with its
  values and the missing definition named, written back byte-for-byte, and pinned with every
  string and block index it uses (no renumbering, compaction, deletion or structural edit whose
  effect on it is unproven). A type is never resolved by qualified name alone when its descriptor
  is incompatible.
- **Same descriptor, different pack bytes:** decoded normally; the provenance difference is
  reported.
- **Fidelity:** an editable mount requires that re-encoding the decoded document reproduces the
  file byte-for-byte (`encoding.fidelity`).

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
| `encoding.fidelity` | An editable mount re-encodes to the same bytes. |
| `encoding.descriptor`, `encoding.value` | Descriptors and tagged values are well formed (known kinds and tags, finite floats, unique object keys). |
| `encoding.type-unknown`, `encoding.type-unnumbered` | Encoding refuses a type neither installed nor recorded by the file it was decoded from, and an installed type or member without its permanent number. |

Notes (decoding succeeds; reported by `decode` and `patchwork acf convert`):
`encoding.type-missing` (a type's plugin is not installed: its blocks are frozen),
`encoding.type-changed` (the installed descriptor differs: its blocks are frozen),
`encoding.pack-differs` (the recorded pack bytes differ from the installed ones).

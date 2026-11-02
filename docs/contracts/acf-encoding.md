# Contract: ACF encoding (binary, format version 1)

Normative for the ACF codec (phase E1, ADR 0019; [design](../design/acf-binary-encoding.md)).
**Status:** contract only; nothing reads or writes this format yet. ACF files stay JSON
([block model](block-model.md#acf-files)) until the cutover. Rust mirror: `pw_core::acf::encoding`
(E1). Lean: none (byte decoding is a named proof gap, ADR 0019).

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

Unknown kinds below 0x8000 are refused; kinds from 0x8000 are optional extensions, skipped
unless a feature flag requires them.

## Sections

- **Strings:** `count` entries of `varuint length, bytes` (valid UTF-8; `encoding.utf8`). Index 0
  is the empty string. No duplicates.
- **Plugins:** per plugin `str id, str version, packRawSha256 [32], packRawByteLength u64`. Index 0
  is PatchWork's built-in `core` pack. Only plugins whose types the file uses are listed.
- **Types:** per type `localType u64` (`pluginIndex << 32 | permanentTypeNumber`), `str
  qualifiedName`, `descriptorEncodingVersion u16`, `varuint descriptorLength`, `descriptor bytes`,
  `descriptorSha256 [32]` (SHA-256 of the descriptor bytes). A `localType` appears once.
- **Mounts:** per mount `str qualifier` (a repository's root id, ADR 0018).
- **Block directory:** per block, in wire-index order: `varuint typeEntry, u64 recordOffset
  (into the Blocks section), varuint recordLength`.
- **Keys:** per keyed block `str key, varuint wireIndex`, sorted by key bytes (binary search);
  keys unique (`encoding.key-unique`).
- **Blocks:** per block a record: `varuint flags` (bit 0: frozen — written as decoded, never
  edited), `opt str displayName`, `varuint memberCount`, then per member `varuint memberIndex`
  (into the type's descriptor), `value`; then `varuint openCount` and per open field `str name,
  tagged value`. A link member's value is `varuint count` and per target `varuint ref`: `ref = 2·i`
  is wire index `i` of this file, `ref = 2·(m·2³² + k) + 1` is key string `k` in mount `m`. Keys
  live in the Keys section, not in the record.
- **Roots:** `varuint count`, wire indices.

## Effective descriptor (`descriptorEncodingVersion` 1)

Canonical bytes, hashed for the type entry: `varuint ancestorCount, ancestors (u64 localType or
qualified-name str)`, then per member, ordered by `(declaringPluginId, declaringTypeNumber,
memberNumber)`: `str declaringPluginId, u32 declaringTypeNumber, u32 memberNumber, str name,
u8 memberKind (0 field, 1 link)`, and for a field `u8 valueKind, u8 required`, for a link `str
kind, u8 role, u8 delete, u8 cardinality, u8 ordering (0 sequence, 1 set), u8 owner, u8 crossing
(0 none, 1 sides, 2 via), u8 required, varuint targetCount, targets`; then `u8 openFields`,
`varuint distinctGroupCount` and the groups. Titles, descriptions and other presentation text are
not part of it.

## Values

| Value kind | Encoding |
|---|---|
| string | `str` |
| int | `varint` |
| float | `f64` bits (`u64`), exact |
| bool | `u8` 0 / 1 |
| stringList | `varuint count, str…` |
| json (open fields, `json` fields) | tagged value |

Tagged values: `u8 tag` then — 0 null; 1 false; 2 true; 3 `varint`; 4 `varuint` (unsigned beyond
`i64`); 5 `f64` bits; 6 `str`; 7 `varuint length, bytes`; 8 array (`varuint count, values`); 9
object (`varuint count`, then `str key, value` with keys unique and in string-table order).

## Decoding rules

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

# ADR 0019 — Binary ACF: NIF-style encoding, permanent type numbers, keys, mounted sessions

- **Status:** accepted; built in phases — [design](../design/acf-binary-encoding.md) (reviewed by
- **Amended by [ADR 0034](0034-read-only-files.md):** frozen blocks are gone. A file with a type the installed plugins
  can't read is read-only.
  Astra, 2026-11-01), [encoding contract](../contracts/acf-encoding.md).
- **Date:** 2026-11-01
- **Amends:** ADR 0003 (ACF is JSON), AGENTS.md rule 4 (one block per line) and ADR 0016 (an ACF
  no profile admits opens as plain text).
- **Model:** Nif Kit's NIF encoding and working model (`J:\NifKit\NifKit`:
  `crates/nif-codec`, `crates/nif-core`, `crates/nif-workspace/src/session.rs`,
  `docs/specs/working-model.md`), which moved from JSON to NIF encoding because JSON was too heavy
  to store and modify (decode 187 → 27 ms, model heap 97.3 → 20.7 MB).

## Context

ACF files were JSON (ADR 0003): readable, but large, slow to parse and edit, and every type name,
field name and id repeated as a string. Nif Kit hit the same wall with JSON and moved to the NIF
encoding, with files mounted in memory to be read and edited and JSON kept as an on-demand
projection. ACF differs from NIF in two ways that shape the encoding: its block types come from
plugins at run time (Nif Kit's codec is compile-time), and its blocks are named from outside the
file — other repositories' ACFs (ADR 0018), merges, isolation policy keys, evidence, the CLI.

## Decisions

1. **ACF is a binary, self-describing encoding** (`ACF\0`, versioned; [contract](../contracts/
   acf-encoding.md)). JSON is lossless import and export of a file, a block or a subtree, never
   the stored form.
2. **A block type is a `u64`**: the plugin's index in the file's plugin table `<< 32 |` the type's
   permanent number in that plugin's pack, stored once per type in a type table with its
   qualified name and effective descriptor; blocks name their type-table entry.
3. **Permanent numbers, an allocation ledger.** Every type, field and link in a block type pack has a
   permanent `number`. A pack's published ledger records every number it ever allocated; a
   published number keeps its meaning, a retired one is never reused, and moving a declaration
   changes nothing (rules `pack.numbers-*`, `ledger.*`, [block model](../contracts/block-model.md)).
4. **Two hashes.** The file's plugin table carries each pack's exact `(sha256, byteLength)`; each
   type entry carries the hash of its canonical effective descriptor. Neither admits native code
   (ADR 0017).
5. **Positional links, permanent keys.** Inside a file blocks are addressed by index and links
   are indices, as in NIF. Every independently editable authored block also has a permanent
   **key** (today's ids, e.g. `sys.workspace`); cross-file references, merges, policy keys,
   evidence and the CLI use keys. A rename changes the display name; a **rekey** is an explicit
   migration that records an alias. Live views and scripts hold session handles (slot,
   generation).
6. **Mounted sessions.** Files are read through bounded read-only views or mounted into an
   editable session (Nif Kit's `DocumentSession`: fidelity check, admitted mutations with
   revisions, two-phase save).
7. **Typed diff and a three-way merge by key**, with previews, typed conflicts and git / jj
   drivers; a block never exported to a narrowed clone is outside the merge domain.
8. **Binary is the only stored form (amended, owner, 2026-11-05).** Every ACF in the Work Space's
   repositories is binary, converted in one change that waits on nothing. There is no dual reader
   and no JSON-on-disk phase. Merge drivers follow in their own phase, and the design's §8
   qualification tests binary ACFs: a failure is a bug to fix, never a reason to store JSON.
9. **One ACF per repository; mounts only across repositories.** A repository's architecture is
   one file (a derived code ACF is its own file). Cross-repository references (ADR 0018) stay on
   condition that they pass the design's qualification.
   *(Amended 2026-11-02, owner decision; ADR 0018 Amendment 2: a Work Space whose definition names
   one Work Space ACF (`acf`) keeps its whole architecture, across repositories, in that one file,
   and its Systems claim other roots' files by root-qualified paths. "One ACF per repository"
   still holds for a Work Space without `acf`.)*
10. **Then PatchScript, then code as blocks.** PatchScript (Nif Script's port) traverses mounted
    ACFs; the language pack writes a derived code ACF that maps code items to Systems.

## Consequences

- Block type packs change: numbers on every type and member, an optional ledger per pack (phase E0).
- `git diff` on an ACF needs PatchWork's text converter; GitHub's web view shows
  a binary file. `patchwork acf pull` gives JSON whenever a person or tool needs text.
- The plain-text fallback for ACFs becomes a bounded text projection PatchWork's core can produce
  without any plugin.
- Not covered by Lean: byte decoding, key allocation and merge. The design names them as proof
  gaps; the mount theorems (`Mount.lean`) still hold for the composed graph.

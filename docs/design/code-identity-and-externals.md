# Design (proposed): external boundaries, derived code identity, `patchwork map`

- **Status:** proposed. Phases X1 (manifest-tier external crossings) and X1b (Stitches to
  external Systems, checked against resolved references) are built.
- **Date:** 2026-10-31
- **Depends on:** code membership ([systems-and-stitches](../contracts/systems-and-stitches.md#code-membership)),
  Work Spaces (ADR 0007), language packs (ADR 0006).
- **References:** `references/manifest.json` — scip (`scip.proto`: symbols and monikers), glean
  and atlas (incremental, fingerprinted facts), rust-analyzer (SCIP export), tree-sitter.

## 1. Problem

A cloned repository rarely maps cleanly. Its code calls code that is not in the Work Space:
packages, other repositories, OS APIs, system DLLs, network services and, for mods and
plugins, a host program's memory. An island whose boundary leaves these out looks cut when it
is not. AI working on the repository must **see every external interaction and record a
decision about it**.

Second, blocks must point at code *inside* files — a function, a region — in a way that
survives edits, renames and moves, including in code we may not modify.

## 2. External boundaries

### 2.1 External Systems

Code we do not own is a System with `kind: "external"`: no `paths`, an identity instead —
`packages` (`cargo:serde`, `npm:react`, `nuget:…`), a DLL name, a repository, or a target
binary with its hash. External Systems are **roots**: the Work Space's Systems do not own
them. How finely to split them is the ACF author's choice: one external System per project the
reader needs to reason about, or — when the dependencies are few and trusted — **one** external
System claiming every package, as `architecture/patchwork.acf` does. When there are several, an
`External` **group** (ADR 0011) can include them so the graph shows one boundary.

### 2.2 How an external crossing is known

Every external crossing carries the evidence that found it:

| Tier | Source | Certainty |
|---|---|---|
| `manifest` | `Cargo.toml`, `package.json`, `.csproj`, `go.mod`, CMake `find_package` | The dependency exists; which calls are used is unknown |
| `ffi` | `extern "C"`, `#[link]`, P/Invoke, a binary's PE/ELF import table | Exact symbol |
| `dynamic` | `LoadLibrary`/`GetProcAddress`, `dlopen`/`dlsym` with literal names | Likely symbol |
| `memory` | Raw addresses, signature (byte-pattern) scans, hooks/detours, vtable patches, function pointers cast from integers | Location known, meaning not |
| `unknown` | Names or addresses computed at run time | Reported as unknown, never dropped |

Language packs supply `ffi`, `dynamic` and `memory` facts (`cut` job); `manifest` needs only
manifest parsing and is built now for Cargo.

### 2.3 Memory-level Stitches (mods, injected DLLs)

A memory-level Stitch records what it relies on: the **target binary and version hash**, the
offset or byte pattern, the expected calling convention and signature. When the target's hash
changes the Stitch becomes **stale** instead of silently wrong — the same staleness rule as
evidence (AGENTS rule 5).

### 2.4 Decisions

For each external crossing, AI or a person records one decision in the ACF:

| Decision | ACF | Isolation effect |
|---|---|---|
| Map it | An external System claims the package (`packages`) | Visible boundary; policy chooses pass/stub |
| Declare use | One Stitch per consumer System and external System, owned by the external System; `symbol` names a claimed package's crate path (`tauri`). Required for every mapped use (`external.crossing-declared`); verified when code the caller owns refers into any package the owner claims (`stitch.symbol-called`) | A visible, checked boundary with its own policy |
| Declare calls | Finer Stitches from the consumer to single external items (`ffi` tier and up) | Per-call policies |
| Stub | A Stitch policy `stub` (isolation V4) | Shim: mock crate, proxy DLL, `LD_PRELOAD` (E2) |
| Accept | Mapped, policy `pass`, noted as a known unknown | Reported, not enforced |

External crossings are always **outbound** from an island. Library calls can usually be
interposed; memory-level interaction usually cannot and is reported at E0, never claimed as cut.

## 3. Derived code identity

Identity is derived from the code, not written into it, and is kept apart from the facts that
currently bind it (corrected after [research](../references/system-code-mapping-research.md)):

1. **Persistent entity identity vs current binding.** What the ACF names (a selector such as
   `crates/pw-isolate/src/code.rs#glob_match`, a Stitch `symbol`) is PatchWork's persistent
   identity. Each snapshot **re-binds** it to a current symbol and span through the language
   pack. Symbols — SCIP monikers like `cargo pw-core 0.1.0 registry/Registry#endpoints().` or
   a pack's qualified item path — are bindings, **not** rename-stable identities: they encode
   names and package versions, so a rename or move changes them.
2. **Fingerprints and anchors are evidence, not proof.** A hash of an item's normalized syntax
   (plus its last span, or a quote anchor for unnamed regions) helps find a lost binding again.
   Equal hashes prove equal content, not lineage: a copied function has the same hash in two
   places, and every edit changes the hash. A rebind found this way is a **candidate**
   (`probable rename`, `ambiguous`) until confirmed; splits, merges, duplicates and ambiguous
   moves stay explicit. Diff mapping keeps coordinates current across known edits but cannot
   decide the identity of a replaced or split region. Structural differencing (GumTree) is
   prior art for move/rename candidates.
3. **In-file pins**, optional: `// patchwork: system=sys.cas` on a module or region, for intent
   that cannot be derived. Pins override derived identity and are never required.

**Storage chunks are not ownership units.** A function can span storage chunks and a chunk can
hold several functions. Ownership attaches to logical entities (items, modules, resources); a
chunked workspace store (Xet-style, with chunker plugins) is a separate storage concern that
mapping does not wait for.

Why not IDs written into every file by default: reference roots are read-only, binaries have
no source, copy-paste duplicates IDs, markers cause merge noise, and some formats have no
comments. Pins remain available where they help.

## 4. `patchwork map` — drafting an ACF from a raw repository

- **Systems** from build units: Cargo workspace members, npm/pnpm workspaces, `.csproj`, CMake
  targets, Go modules.
- **Stitches** from references between units (language pack `cut` facts).
- **External Systems** from manifests, imports and FFI, each crossing with its tier.
- Everything generated is **derived** (with tier and confidence) and lives in the index, not in
  the ACF.

**Regeneration never overwrites curation.** The ACF holds decisions — merged or renamed
Systems, planned Stitches, external decisions — that refer to derived facts by moniker or
package id. Re-mapping after a change updates derived facts and reports drift: Stitches whose
symbol vanished, new undeclared crossings, stale memory-level Stitches.

## 5. Phases

| Phase | Scope | Done when |
|---|---|---|
| **X1 Manifest externals** ✅ | Cargo runtime dependencies outside the Work Space → external crossings; `packages` on Systems; rule `external.mapped`; islands list externals | PatchWork maps its externals; `session plan` shows them per island |
| **X1b External Stitches** ✅ | External Systems as roots; a Stitch per consumer × external System; rules `external.crossing-declared`, `stitch.symbol-resolves` (claimed package), `stitch.symbol-called` (resolved references, imports included); E1 builds keep externals real and say so | PatchWork's one External System has a declared, drawn and verified Stitch from each of the 12 Systems that use it |
| X2 Other manifests | `package.json`, `.csproj`, `go.mod`, CMake | A mixed repo reports every manifest dependency |
| X3 FFI and binaries | `extern`/P/Invoke via language packs; PE/ELF import tables | A DLL's imports appear as `ffi` crossings |
| X4 Dynamic and memory | `dynamic`/`memory` tiers; target hashes; staleness | A mod's hooks show as memory Stitches that go stale on a game update |
| X5 Identity | Monikers + fingerprints in the index; in-file pins | A renamed function keeps its Stitch |
| X6 `patchwork map` | Draft ACF + drift report | Mapping a fresh clone yields a valid ACF; re-mapping keeps curation |

## 6. Open questions

- Granularity of an external System: one per package, or per ecosystem group (default: group).
- Transitive dependencies: list only direct ones (default), with transitive counts as context?
- Where pins live for formats without comments (a sidecar file next to them?).

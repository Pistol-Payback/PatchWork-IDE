# Design (accepted direction): clone, merge, build and launch

- **Status:** accepted direction ([ADR 0018](../decisions/0018-clone-merge-build-launch.md));
  **W1a built** (`core.repo` / `core.group` / `core.acf`; the definition as an ACF, replaced by
  `patchwork.workspace.json` in amendment 1, §3), **W1b
  built** (each repository's ACF maps onto its own files; `PatchWork-Plugins/architecture/plugins.acf`),
  **W1c built** (qualified references into mounted ACFs, the Work Space's six Stitches between
  repositories, `workspace.crossing-declared`, Lean `Mount.lean`), **W1d built** (the block-graph
  plugin's `workspace` profile; a hidden node shows as what it contains; edges to mounted blocks
  lift onto their repository; `open` node rules; Back across documents) — **W1 complete**; later
  phases in §9.
- **Date:** 2026-11-01
- **Read first:** Jujutsu (`E:\Modfolio Backend References\jj\docs`: `conflicts.md`,
  `working-copy.md` § Workspaces, `glossary.md` § Change ID, `operation-log.md`,
  `technical/concurrency.md`); Modfolio's Source plan
  (`F:\Mods in Exile\Plugins Plus Page\docs\future-systems\modfolio-git-hosting.md`, owner
  decisions 1–8 and design-gate items 1–10), its JJ audit
  (`docs/BACKEND_JUJUTSU_REFERENCE_AUDIT_2026-10-03.md`) and its exact-byte encoding
  (`docs/VERSIONING_HISTORY_PROVIDER_DESIGN_2026-09-30.md` § `snapshot-json-v1`). Modfolio is the
  `modfolio` reference root; read only.
- **Builds on:** islands and E1 builds (ADR 0009, [language packs](language-packs.md) §5),
  runs (ADR 0008), blast radius (ADR 0012), owner slots (ADR 0014), Work Space groups (ADR 0016),
  the master registry and native-plugin consent (ADR 0017).

## 1. The idea in one picture

```text
 select Systems ──► plan ──► clone ──► edit + prove in isolation ──► merge preview ──► merge
      │              │         │                 │                          │            │
      │      island + reach    new root,     Runs on the clone        conflicts, new    new change
      │      copy/reference    own history,  (E1 build, tests)        crossings, stale  in origin;
      │      unknowns listed   provenance                              evidence, reruns  evidence stale
      └──► make (build) ──► launch                                          (dry run)     → re-run
```

Everything is a plan first and an action second, every action is a Run, and nothing rewrites
history. PatchWork supplies the System-aware parts; the history underneath is Jujutsu now and
Modfolio's Source system later.

## 2. Layers

| Layer | Owner | Holds |
|---|---|---|
| Durable history | **VCS**: Jujutsu (git-backed, colocated) today; Modfolio Source (JJ through a Modfolio backend) later | changes, commits, change ids, merges, remotes |
| Byte identity | `(sha256, byteLength)`, Modfolio's `(rawSha256, rawByteLength)` | provenance, merge bases, build inputs/outputs, plugin admission |
| Session store | `sys.workspace` (planned revisioned store) | live edits, optimistic concurrency, agent writes between VCS changes |
| System layer | PatchWork | selection by System, item cut and merge (language packs), architecture check, evidence, blast radius, builds, launch |

`sys.vcs` is the only System that runs `jj` / `git`. It exposes a small interface:

```text
Vcs {
  status(root)                         -> { change_id, commit_id, dirty, conflicts[] }
  init_colocated(root)                 -> ()            // `jj git init --colocate` on an existing Git repo
  new_repo(path)                       -> ()            // a clone's own history
  read_at(root, commit, path)          -> bytes         // merge bases
  find_bytes(root, (sha256, len))      -> Option<(commit, path)>   // provenance lookup
  describe_and_commit(root, message)   -> change_id     // `jj commit -m`
  log(root, revset, limit)             -> [change]      // bounded
}
```

v1 shells out to the `jj` CLI with bounded output and timeouts; a `jj-lib` binding is a later
optimisation, not a dependency. A root without JJ is offered `jj git init --colocate` (the user
confirms; Git keeps working beside it).

## 3. The Work Space definition (amended 2026-11-01: a config file, viewed as an ACF)

> **Amendment (accepted 2026-11-01).** W1a made the definition an ACF
> (`patchwork.workspace.acf`). It goes back to a plain, versioned config file, as in Nif Kit
> (Work Spaces are profiles in `<data>/profiles/profiles.json`). Reasons: ACF files are for
> visuals and code mapping, not settings; ADR 0019 makes ACF a binary encoding with JSON only
> as import/export, so a definition kept as ACF stops being hand-editable text; and a config
> file is validated by a schema of its own instead of a block model plus a structural reader.
> The ACF *view* of the Work Space stays: it is built from the config in memory.

### 3.1 The file

`patchwork.workspace.json` next to the Work Space: JSON, UTF-8, LF, hand-editable,
`workspaceVersion: 1` (the loader's existing grouped form; the new fields are optional and
additive, and an older PatchWork refuses them as unknown fields rather than misreading them).
It is read before any plugin is found, so it is plain serde, never block data.

```json
{
  "workspaceVersion": 1,
  "name": "PatchWork",
  "description": "PatchWork, its default plugins and the reference library it is built from.",
  "tests": "../PatchWork-Test",
  "stitches": "architecture/workspace.acf",
  "groups": [
    { "name": "Patchwork", "description": "The PatchWork repository: crates, apps, proofs, docs.",
      "roots": [{ "id": "patchwork", "name": "PatchWork", "path": ".", "role": "primary",
                  "vcs": "git", "exclude": ["references", "target", "node_modules", "tests/fixtures", ".claude"],
                  "architecture": ["architecture/patchwork.acf"],
                  "build": { "steps": [], "outputs": [], "run": {}, "keep": ["data"], "install": [] } }] },
    { "name": "Plugins", "roots": [{ "id": "acf-graph", "name": "ACF graph", "path": "../Plugins/acf-graph", "role": "primary", "vcs": "git", "build": {} },
                                   { "id": "patchwork-rust", "name": "Rust", "path": "../Plugins/patchwork-rust", "role": "primary", "vcs": "git", "build": {} }] },
    { "name": "References", "description": "Read-only reference material.",
      "referenceManifest": { "path": "references/manifest.json", "clones": "references" } }
  ]
}
```

| Key | Meaning |
|---|---|
| `workspaceVersion` | `1`; any other value is refused. |
| `name`, `description` | Shown in the title bar, Settings and the view's `core.workspace` block. |
| `tests` | The test root (B1/L1): `builds/`, `New/`, `Base/`. Relative to the file, or absolute. |
| `stitches` | Optional: the ACF holding the Stitches between repositories (§3.2). Relative to the file. |
| `groups[]` | In Explorer order: `name` (any, unique), `description`, `roots[]`, `referenceManifest`. A group is placement only. |
| `roots[]` | `id` (unique, the qualifier for mounted ACFs), `name`, `path` (relative to the file, or absolute), `role` (`primary` / `reference`), `description`, `exclude` (root-relative folders), `architecture` (the root's own ACFs, root-relative). A root with `vcs` (`jj` / `git` / `none`) is a **repository**: also `remote` and `build` (the recipe of [workspace-store](../contracts/workspace-store.md#work-space-definition-built), unchanged). |
| `referenceManifest` | `path` (e.g. `references/manifest.json`) and `clones` (`PW_REFERENCES_DIR` overrides): one reference root per entry, expanded lazily as today. |

The ungrouped older form (top-level `roots` / `referenceManifest`) keeps loading. Unknown keys
are refused (`deny_unknown_fields`). **Bounds:** the file is at most 1 MiB; at most 256 groups,
4096 declared roots and 64 `architecture` entries per root; every violation is a
`workspace.definition` problem, never a silent truncation. A JSON Schema is published as
`schemas/workspace.schema.json` (`patchwork schema workspace`).

### 3.2 Where the cross-repository Stitches go

Into **an ordinary ACF that the config names** (`stitches`), `architecture/workspace.acf` for
PatchWork. Its root is a `core.workspace` block that links only `stitches`; the Stitch blocks
are the architecture plugin's `architecture.stitch`, between ids qualified by root
(`plugins/sys.acf` ↔ `patchwork/sys.workspace`), exactly the blocks W1c put in the Work Space
ACF. It is edited with `patchwork acf set` / `acf remove` (and later in binary, like any ACF),
validated against the mounts its qualifiers name (`acf.mount-known`, Lean `Mount.lean`
unchanged), and `workspace.crossing-declared` reads its Stitches.

*Considered and not chosen:* each repository's own ACF declaring the Stitches it depends on
(`plugins.acf` holding `plugins/… → patchwork/…`). It would spread one Work Space-level fact
across repositories, make a repository's ACF depend on how a particular Work Space names its
siblings (the qualifier is a Work Space root id), and change the mount rule so an ACF can
reach a sibling of the root that holds it. It can come later as a second source of Stitches.

### 3.3 The Work Space view, synthesized

`Workspace::view()` (pw-store) builds the ACF the `workspace` render profile and
`patchwork check` read, in memory, with the built-in **view types** (`core.workspace`,
`core.group`, `core.root`, `core.repo`, `core.acf`; they stay in `core-blocks.json`, with the
same permanent numbers):

| From the config | Block in the view |
|---|---|
| the Work Space | `core.workspace` with the Stitches file's root id (else `ws`): `summary`, `tests`; `roots` → each declared root; `groups` → each group; `stitches` → the Stitches file's |
| a group | `core.group` `grp.<slug of name>` (unique; `grp.patchwork`): `summary`; `includes` → its roots and its manifest |
| a root | `core.repo` when it has `vcs`, else `core.root`, id = root id: `path`, `role`, `exclude`, `summary`, `vcs`, `remote`, `build`; `architecture` → its ACFs |
| an `architecture` entry | `core.acf` `<root>.architecture` (`.2`, `.3`, … for more): `path` |
| a `referenceManifest` | `core.acf` `<group slug>.references`, `format: reference-manifest`, `path`, `clones` |
| the Stitches file | its blocks as written |

Roots expanded from a reference manifest are not blocks (they load when the manifest is
entered, as in W1d). The view is **read-only**: opening `patchwork.workspace.json` in the
render window shows it (Open with → Text edits the file itself), and edits in the view are
refused with a pointer to the file (or, for a Stitch, to the Stitches ACF). Node ids are the
ones W1 used, so search hits, the `core.repo` actions (Rebuild, Launch) and the profile keep
working unchanged.

### 3.4 Migration

- PatchWork's own Work Space is converted in the same change: `patchwork.workspace.json` and
  `architecture/workspace.acf` (the seven Stitches) replace `patchwork.workspace.acf`.
- `patchwork workspace --migrate [--workspace <dir|file>]` converts any other one: it reads a
  `patchwork.workspace.acf` with the W1a reader and writes the two files, refusing to overwrite
  either.
- Until then the loader still reads a `patchwork.workspace.acf` when a folder has no
  `patchwork.workspace.json`, and reports `workspace.definition`: *retired form; run
  `patchwork workspace --migrate`*. The fallback and the W1a reader are removed one release
  later (roadmap).
- A saved preference or `-Workspace` argument naming a missing `patchwork.workspace.acf` opens
  the definition in that folder, so test copies installed before the change keep opening.

### 3.5 What else stays

- **Ownership and placement.** The Work Space owns its roots; groups only place (ADR 0014).
- **Lazy loading.** A root's ACFs and the reference manifest are read only when entered or
  when a check needs them; every load is bounded and reports truncation.
- **External.** `sys.external` stays a System in `architecture/patchwork.acf`; an External
  group of repositories waits, as before.
- **Build from the selection** (B1/B2): unchanged. Functions declare `appliesTo: ["core.repo"]`;
  the context menu on a `core.repo` node of the view lists Rebuild, Rebuild and Launch, and
  Launch, driven by the root's `build` recipe
  ([workspace-store](../contracts/workspace-store.md#work-space-definition-built)). PatchWork
  building itself adds nothing to the product: its recipe's `install` step and the
  `scripts/promote.*` New → Base copy are its own development tooling. Not yet: actions across
  the native plugin ABI, a Run per build, stopping a launched program, and pack-derived targets.

## 4. Clone

### 4.1 Plan (`patchwork clone --select sys.x[,sys.y] --plan`)

1. The island of the selection (`pw_isolate`): files, item selectors, crates, inbound and
   outbound crossings, unknowns.
2. Outbound reach, depth-bounded (blast radius in the *dependency* direction): every System the
   selection calls. For each, the plan proposes **copy** (bring it into the clone) or
   **reference** (keep calling the origin across a cross-root Stitch, as the plugins repository
   references `pw-host`). Default: reference, unless the dependency is private to the selection.
   *(Proposed in ADR 0020: the click-to-clone default becomes copy-in of the whole closure;
   reference stays a choice.)*
3. Inbound callers stay behind; they are listed so the user knows what will *not* see the
   clone's changes until a merge.
4. The cut per file: whole file, or items carved by selectors through the language pack's cut
   (Rust: the item plus the `use`s, `mod` declarations and visibility it needs). What the pack
   cannot cut (macros, `build.rs`, generated code, FFI) is an **unknown**, reported at E0 and
   copied as text only if the user accepts it.
5. The result is a JSON plan (CLI envelope) and a preview in the render window: the selection,
   copied dependencies, referenced dependencies, unknowns, and the target folder.

### 4.2 Materialise (`patchwork clone … --apply --into ../name`)

- A new folder, a **new history** (`jj git init`), the cut files, a manifest that builds them
  (Cargo workspace with path dependencies for the referenced Systems), its own
  `architecture.acf` (the cloned Systems, owner slots kept, Stitches to referenced Systems
  turned into cross-root Stitches), and `.patchwork/clone.json`:

```json
{
  "cloneVersion": 1,
  "origin": {"root": "patchwork", "changeId": "kxqvt…", "commitId": "3f2a…"},
  "selection": ["sys.workspace"],
  "entries": [
    {"path": "crates/pw-store/src/search.rs", "originPath": "crates/pw-store/src/search.rs",
     "sha256": "…", "byteLength": 18342},
    {"path": "crates/pw-store/src/util.rs", "originPath": "crates/pw-core/src/util.rs",
     "selector": "crates/pw-core/src/util.rs#glob", "sha256": "…", "byteLength": 911}
  ],
  "manifestDigest": {"format": "snapshot-json-v1", "sha256": "…"},
  "references": [{"system": "sys.core", "root": "patchwork"}],
  "unknowns": []
}
```

  `manifestDigest` is the SHA-256 of the `[path, sha256, byteLength]` triples of the origin
  bytes in Modfolio's `snapshot-json-v1` canonical encoding, so a later Modfolio host can verify
  the base without PatchWork.
- The new root joins `patchwork.workspace.json` with `clonedFrom` pointing at the origin root.
- The first change of the clone is committed with a description naming the origin change id.
- **Prove:** an E1 build and the selection's tests run as a Run on the clone. The clone shows as
  *unproven* until that Run passes.

### 4.3 Rules

- `clone.provenance-exact`: every cloned file or item has its origin path and exact-byte
  identity; nothing enters the clone without one (new files made later are the clone's own).
- `clone.references-untouched`: cloning never writes to the origin or to a reference root.
- Item cuts are bounded and reported like every other walk (AGENTS rule 6).

## 5. Merge

### 5.1 Inputs

- **base** — the origin bytes named in `clone.json` (or the last merge's base), read from the
  origin's history by commit id and verified by `(sha256, byteLength)`; a mismatch stops the
  merge (`vcs.exact-bytes`).
- **ours** — the origin's current change.
- **theirs** — the clone's current change.

### 5.2 Preview (`patchwork merge --from <clone-root> --preview`)

| Layer | What the preview computes |
|---|---|
| Items | Per cloned item: unchanged / theirs only / ours only / both (conflict). Item-level through the language pack's **merge plugin**; whole files fall back to a text three-way merge. A conflict shows on its item, in the render window, not as a wall of markers. |
| Files | Files new in the clone (map them into the origin: which System owns them), files deleted in the clone. |
| Architecture | The merged ACF and code membership: new crossings, Stitches the merge needs, `patchwork check` on the merged result. A crossing the origin has not declared refuses the merge until it is declared. |
| Evidence | Which runs, proofs and contracts become stale (`merge.evidence-stale`); blast radius on the merged diff gives the recommended re-runs. |
| Unknowns | Everything merged as text without the pack's understanding, listed. |

The preview writes nothing.

### 5.3 Apply (`patchwork merge --from <clone-root> --apply`)

- Refused while the preview has conflicts or the merged architecture fails (`merge.previewed`,
  `merge.architecture-checked`).
- Writes the merged bytes into the origin's working copy and creates one new change whose
  description names the clone's change ids and the base `manifestDigest` (`vcs.no-rewrite`:
  nothing recorded is amended, squashed or rebased).
- Marks the stale evidence stale and offers the recommended Run.
- The clone then **advances its base** to the merged state (a merge in the clone, not a rebase)
  or is archived; both are the user's choice.

### 5.4 Conflicts

Conflicts are resolved in the clone: `patchwork merge --into-clone` merges the origin's current
state into the clone as a new change (JJ records the conflict first-class if the user wants to
resolve later), the user resolves, and the clone merges back. This matches Modfolio's rule:
refuse landing on conflict, return it for client resolution, JJ may hold conflicts locally.

## 6. Make (build)

### 6.1 Targets are pack data

A language pack answers `targets(root)` with what can be built:

```json
{"targets": [
  {"id": "patchwork-desktop", "root": "patchwork", "systems": ["sys.ui"], "kind": "application",
   "launch": {"program": "patchwork-desktop"}},
  {"id": "block_graph_native", "root": "plugins", "kind": "native-plugin",
   "install": {"to": "block-graph/bin"}, "admission": "plugin block-graph"}
]}
```

and `build_plan(targets, profile, out_dir)` with commands, outputs and unknowns — the isolated
Build job's shape (language-packs §5) without facades. PatchWork never hard-codes `cargo`; the
Rust pack does.

### 6.2 A multi-select build (`patchwork make --select … [--launch]`)

1. Map the selected Systems and roots to targets.
2. Order them by cross-root Stitches (`builds-against`): PatchWork's crates before the plugins
   that build against them.
3. Run every step as one Run (ADR 0008): streamed to the UI, bounded (time, output), each step's
   result attached to the Systems it built, failures attributed. Outputs are recorded by
   `(sha256, byteLength)`.
4. Output folders are PatchWork-owned (`<root>/target/patchwork/<profile>` or a configured
   folder), never a folder a running program holds (`make.owned-output`). This is what the gate
   learnt the hard way (`CARGO_TARGET_DIR`).

### 6.3 Plugins and consent

A `native-plugin` target installs into its plugin's `bin/`, which makes that plugin *pending*
again (ADR 0017: new bytes). After the Run, the Warnings dropdown offers **Allow this build**
naming the plugin and the exact bytes just built. Allowing is always the user's click; an agent
never allows (`patchwork plugins allow` stays a user command).

## 7. Launch

- `patchwork launch <target>` (or `make --launch`) starts the target's program as a process
  PatchWork owns: listed in the UI, stopped with the session, its output streamed
  (`launch.owned`, same rule as `run.targets-owned`).
- **PatchWork itself:** a running PatchWork cannot replace its own executable on Windows. A
  self-build goes to its own output folder; PatchWork offers to restart into it. Plugin-only
  changes need no restart: native plugins load from the hash-named cache, so a reload picks up
  newly allowed bytes.

## 8. Modfolio as the remote

- When Modfolio's Source system exists, a primary root's remote is a Modfolio repository and
  push/pull go through the JJ client with Modfolio's backend; PatchWork calls `sys.vcs`, never
  Modfolio APIs directly. Until then, Git remotes work through JJ's Git backend.
- A PatchWork clone is the local case of a Modfolio fork: an independent history narrowed to
  what was selected. When both live on Modfolio, the clone can become a real fork (fork-as
  role, path roles) and merging back becomes a landing through Modfolio's per-ref queue; the
  preview (§5.2) is what PatchWork adds before submission.
- ACFs are source files and travel with the repository. How evidence (runs, proofs) travels is
  an open question for Modfolio's Source design gate; PatchWork does not generalize a Modfolio
  pipeline to carry it.
- Push is always explicit (`push.explicit`); PatchWork never pushes on its own.

## 9. Phases

| Phase | Delivers | Exit criteria |
|---|---|---|
| **W1a Types and loader** ✅ | `core.repo`, `core.group`, `core.acf`; `core.file` hash → `sha256` + `byteLength`; `pw-store` loads `patchwork.workspace.acf` (the JSON still loads; amendment 1 makes the JSON the definition and the ACF a view) | The Explorer, plugin discovery and reference roots behave exactly as before, from the ACF |
| **W1b Plugins repo architecture** ✅ | `PatchWork-Plugins/architecture/plugins.acf`: one System per plugin, the native crates as their code | `patchwork check` passes on each repo against its own files |
| **W1c Lazy mounts, cross-repo Stitches** ✅ | qualified cross-ACF references (block-model rule: contract, Rust, Lean); bounded lazy loading; `workspace.crossing-declared` | Removing the plugins → PatchWork Stitch makes `check` fail |
| **W1d The Work Space in the render window** ✅ | Work Space profile; repos clickable at the top level; enter a repo → its Systems; enter References → loads lazily | Click from the Work Space into PatchWork's Systems and back |
| **V1 VCS adapter** | `sys.vcs` over the `jj` CLI: status, log, read_at, find_bytes, commit; colocated init offer | Bounded log and byte lookup on PatchWork's own repo; clear report when `jj` is missing |
| **C1 Clone plan** | `patchwork clone --plan`: island, reach, copy/reference, cut, unknowns; render preview | A plan for `sys.workspace` lists its files, references to `sys.core`, and no hidden unknowns |
| **C2 Clone apply** (first cut ✅ for ADR 0026's island trees, `pw_run::tree`: whole files, plain git, `clone.json` with marks; not yet: item cuts, `jj`, a Work Space root, a prove Run) | materialise, `clone.json` with `snapshot-json-v1` digest, Work Space root, first change, prove Run | A clone of one PatchWork System builds and passes its tests in its own root |
| **M1 Merge preview** | three-way per item (Rust merge plugin) and per file; architecture and evidence layers | A preview of an edited clone shows item conflicts, a new crossing and the stale runs |
| **M2 Merge apply** | land as a new change; stale evidence; base advance; merge-into-clone | Round trip: clone, edit, merge back, re-run passes; no recorded change rewritten |
| **B1 Make** (first cut ✅: repo `build` recipes with `run` / `keep` / `install`, versioned builds installed as New, `patchwork:rebuild`) | pack `targets` / `build_plan`; ordered multi-root build as a Run; owned outputs; `appliesTo` on functions; per-repo build settings | `make --select` builds PatchWork's CLI and both native plugins in order, into owned folders |
| **B2 Make in the UI** (first cut ✅: right-click Rebuild on selected repos, background job, notice) | multi-select build from the tree and render window; streamed Run; Allow-this-build offer | Building `block-graph` from the IDE ends with the plugin pending and the offer shown |
| **L1 Launch** (first cut ✅: Launch from the recipe's `run`; not yet: stop, owned processes) | owned processes; self-build restart; plugin reload | Launch the built desktop app from the IDE and stop it |
| **R1 Modfolio remote** | after Modfolio's Source design gate: remote config, push/pull via JJ backend, clone as fork | Decided with Modfolio's gate; nothing before it |

## 10. Rules to add (contracts when built)

| Rule | Statement |
|---|---|
| `vcs.no-rewrite` | No PatchWork operation amends, squashes, rebases or deletes a recorded change. |
| `vcs.exact-bytes` | Provenance and merge bases are `(sha256, byteLength)`; a mismatch stops the operation. |
| `clone.provenance-exact` | Every cloned file or item records its origin path and exact-byte identity. |
| `clone.references-untouched` | Clone writes only the new root. |
| `merge.previewed` | Apply is refused unless the preview for the same base, ours and theirs has no conflicts. |
| `merge.architecture-checked` | The merged ACF passes `patchwork check` before bytes are written. |
| `merge.evidence-stale` | Evidence about merged code is stale after a merge. |
| `make.owned-output` | Builds write only to PatchWork-owned output folders. |
| `launch.owned` | Launched programs are processes PatchWork owns and can stop. |
| `push.explicit` | Nothing is pushed except by an explicit user command. |
| `workspace.crossing-declared` | A build dependency from one root into another has a cross-root Stitch. |

## 11. Open questions

1. **Item merge depth.** How far the Rust merge plugin goes beyond whole items (imports, impl
   blocks, attributes) before it falls back to text; measured on PatchWork's own history.
2. **Evidence on the remote.** Whether runs and proofs travel with pushes (and how Modfolio
   admits them) — Modfolio's design gate.
3. **Clone as JJ workspace vs. new repository.** A JJ workspace shares history (cheap, but the
   clone is not independent); a new repository matches Modfolio forks. The design picks the new
   repository; JJ workspaces may still serve short-lived experiments.
4. **Session store and VCS changes.** When the revisioned session store lands, which events
   record a VCS change (explicit commit only, or also accepted agent batches).
5. **Projected identities.** If a clone omits parts of files, Modfolio's projected identities
   (design-gate item 5) decide how a partial view is named on the host.

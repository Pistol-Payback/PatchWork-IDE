# Design (proposed): live activity — code edits light up their Systems and Stitches

- **Status:** accepted; phases A1–A5 are built (A3 by polling, see §6); A6 in part (other languages at file level, cached units; per-file cut not built).
- **Date:** 2026-10-31
- **Depends on:** code membership and `stitch.symbol-called`
  ([systems-and-stitches](../contracts/systems-and-stitches.md#code-membership)), the Rust pack
  (ADR 0009), groups and scene lifting (ADR 0011), runs and evidence (ADR 0008).
- **References:** `references/manifest.json` — rust-analyzer (VFS, change sets), salsa
  (incremental invalidation), glean and atlas (fingerprinted, incremental facts).

## 1. Goal

The ACF is the map people read instead of the code. When code changes — typed by a person,
written by an agent, pulled from git — the map should show *where*, as it happens: the Systems
that own the changed code pulse, the Stitches whose calls changed pulse along their arrow, and
code that no System owns is called out. The signal comes from the code and its mapping, never
from an agent announcing what it does, so every edit counts the same.

## 2. What exists

| Piece | Today |
|---|---|
| ACF hot reload | ✅ The desktop polls the open ACF (250 ms), waits one quiet poll, adopts the edit in place (selection, level, pins and the positions of unchanged nodes kept), keeps the last valid version when the text does not parse, and ignores its own writes (content hash). |
| Code → items | The Rust pack cuts the whole primary root: items with qualified paths, spans and fingerprints; references attributed to their enclosing function. |
| Items → Systems | `Membership.entity_owner` (file globs and item selectors, most specific wins); Endpoint symbols resolved exactly; call crossings with the Endpoint they reach and its Stitch (ADR 0013). |
| Showing it | Scene lifting to every visible ancestor (groups included); halos per System from runs. |

What is missing: noticing code edits, re-reading only what changed, comparing it with what was
there, and a way to show change that is not a run result.

## 3. Pipeline

```
watch ──► settle ──► re-cut ──► diff ──► attribute ──► show
 (files)   (quiet)    (pack)    (items,   (Systems,     (pulse, heat,
                                 calls)    Stitches,     Changes list)
                                           unowned)
```

### 3.1 Watch

- OS notifications (`ReadDirectoryChangesW`, inotify; the `notify` crate) on every **primary**
  root, with a polling fallback where notifications are unavailable (network drives).
- Ignored: what search already skips (`.gitignore`, `target/`, `.patchwork/`, `node_modules/`).
- Saves from the desktop's own code tabs are known at once and skip the watcher.
- Bounded (hard rule 6): at most N events per batch; an overflow (the OS dropped events, a
  branch switch) falls back to one full re-cut and says so.

### 3.2 Settle

A batch closes after ~200 ms without events for its files (editors write in several steps;
agents write many files). Half-written files that do not parse are kept at their last good
facts and reported, as for the ACF.

### 3.3 Re-cut (incremental)

- The pack protocol gains a `files` subset for `cut`; the host keeps the previous facts.
- **Rust, first step:** re-cut the build targets (crates) that own a changed file — the module
  tree needs the crate's context, and a crate of tens of files cuts in milliseconds.
- **Later:** per-file cuts with cached module contexts, invalidated like salsa queries.
- Facts are cached per file content hash in `.patchwork/index/`, so a restart is warm.
- Budget: one-file edit in PatchWork attributed within 250 ms; exceeding it is reported.
- Other languages (desktop JS glue, Lean, Bend) have no pack: a change is attributed at file
  level to the owning System only.

### 3.4 Diff

Per changed file, old facts against new:

| Change | How it is detected |
|---|---|
| Item added / removed | Path present on one side only. |
| Item renamed or moved | Removed + added with equal fingerprint (the `Lost` logic of ADR 0009). |
| Body changed | Same path, different fingerprint. |
| Signature changed | Same path, different `signature` — a boundary change when the item is a Stitch symbol. |
| Text-only change (comments, layout) | File bytes changed, no item fingerprint did: file-level, shown faintly. |
| Call added / removed | References from a function to an item, present on one side only. |

### 3.5 Attribute

- A changed item → its owner (`entity_owner`, carving included) → every visible ancestor
  through scene lifting (groups too).
- A **Stitch** is touched when its symbol item changed (signature changes are marked as
  boundary changes), or when a call to its symbol was added, removed or sits in a changed
  function of its caller's code. Calls to methods are matched by name (`by-name`) and shown as
  such.
- A new call between two Systems with no Stitch between them raises
  `stitch.crossing-declared` live, as a warning on the caller.
- **Unowned code:** a new file or item no System owns is reported as *unowned* (Problems,
  status bar, a marker on the deepest System whose folder holds it) — the cue to update the
  ACF.
- Deleted Stitch symbols raise `stitch.symbol-resolves` live.

### 3.6 Show

- **Pulse:** a short ring (≈1.5 s) on each touched node at the current level, and a light
  travelling along each touched Stitch arrow from caller to owner. Boundary changes and
  warnings use their own colours; reduced-motion settings replace animation with a static mark.
- **Heat** (proposal): after the pulse, a faint glow that fades over minutes, so a burst of
  agent edits leaves a readable trail; cleared on demand.
- **Changes list:** a Changes tab in Block Details (and a rail panel for everything):
  changed items per System with file:line, kind of change and time; click opens the code.
- **ACF edits** flash too: on hot reload, blocks added or changed in the ACF pulse.
- Pulses never alter run halos: activity is not evidence.

## 4. Agents edit the ACF through the CLI

- `patchwork acf set <block-json | @file> [--root] [--file]` — create or replace blocks with
  the line-preserving editor (`pw_core::edit`), refusing any edit that would make the ACF
  invalid; one JSON envelope with the blocks written.
- `patchwork acf remove <id>… [--file]` — remove blocks, refusing removals that leave dangling
  links (the safe-removal rules of systems-and-stitches).
- The desktop shows the result through hot reload; the git diff is one line per block.
- AGENTS.md gains: change Systems, Stitches and groups with `patchwork acf set/remove`, then
  `patchwork check`.

## 5. Evidence stays honest

A run's evidence for a System whose code changed after the run is **stale**
(`evidence.stale-visible`): its halo desaturates and its Errors tab says what changed since.
Live activity therefore also tells you which results to re-run, without ever counting as a
result itself.

## 6. Phases

| Phase | Delivers | Exit criteria |
|---|---|---|
| **A1 ACF hot reload** ✅ | Poll, settle, adopt in place, keep last valid, ignore own writes | Editing `patchwork.acf` elsewhere updates the render window within a second, keeping level, selection and layout |
| **A2 `acf set/remove`** ✅ | CLI commands over `pw_core::edit`; AGENTS.md rule | An agent adds a group with one command; `check` passes; the desktop shows it |
| **A3 Watch, re-cut, diff** ✅ | Watcher, settle, crate-level incremental cut, item and call diff, attribution | Saving a function in `pw-isolate` reports that item on `sys.isolate` within 250 ms |
| **A4 Show** ✅ | Pulses on nodes and Stitch arrows (lifted to groups), Changes list, unowned and live crossing warnings | Editing code pulses its System at every level; an unowned new file is flagged |
| **A5 Stale evidence** ✅ | Runs marked stale per System by changed code | Halos of changed Systems desaturate until re-run |
| **A6 Finer and wider** (part) | Per-file incremental cut; file-level activity for other languages | JS, Lean and Bend edits pulse their System |

What is built (2026-10-31):

- **A3** polls the primary root's source files and manifests every 400 ms (OS notifications
  are not used yet) and releases a batch once a poll sees no further change. The Rust pack's
  `cut` takes `changed` and re-cuts only the units that own those files (`cutUnits`); the host
  merges them into the cached facts (`pw_index::pack_facts_update`; a changed manifest re-cuts
  everything). A one-file edit in PatchWork takes ≈ 100 ms in a release build, most of it
  `cargo metadata`. `pw_index::diff` names added, removed, moved, body and signature changes and
  added or removed calls; `pw_isolate::code::attribute` maps them to Systems and Stitches
  (`item`, `call`, `stitch`, `boundary`, `text`, `unowned`). The code mapping and Problems are
  refreshed with the new facts.
- **A4** pulses (1.5 s) and then glows (fading over 120 s): touched Systems light every node
  that contains them at the current level; touched Stitches light the edges that carry them;
  Stitch boundary changes are orange, other changes violet. Block Details lists the session's
  changes under the selected block (newest first, each opening its code). The status bar says
  what changed, including changes no System owns. Not built yet: the overflow path for huge
  batches and live `stitch.crossing-declared` warnings beyond the refreshed Problems.

A6 so far: the incremental cut reuses the facts' build units (`cut` takes `units`, so no
`cargo metadata` runs) and re-cuts only for `.rs` changes; edits to other files (desktop JS,
Lean, Bend, scripts) are attributed to their owning System at file level (`text`) without a
re-cut (≈ 5 ms). A one-file Rust edit re-cuts its crate (≈ 80 ms for `pw-isolate`, release).
Per-file cuts with cached module contexts are not built.

## 7. Decisions on the review questions

1. Pulse and heat: a 1.5 s pulse, then a glow fading over 120 s.
2. "Changed since": the session start.
3. The edit, plus the blast radius since ADR 0012: Systems the changed items' callers reach get
   a faint outer ring, the Stitches crossed a faint glow, and the status bar says "could
   affect …".
4. Unowned code: the status bar, Problems (`system.code-owned`) and the Changes list.
5. Stitch boundary changes (signature, move, removal) have their own colour (orange).

## 8. Risks

- Branch switches and formatters touch hundreds of files: batching, the overflow path and
  per-batch summaries keep the graph readable.
- Method calls resolve by name only (syntax tier): Stitch pulses for methods may be wrong; they
  are marked `by-name`.
- Watching large Work Spaces: bounded queues, ignored folders and a polling fallback; the cost
  is reported in the status bar, never silent.

# ADR 0022 — Influence edits: human changes the AI reads before they are applied

- **Status:** proposed (draft for review by Astra and Fable before anything is built, 2026-11-03).
- **Date:** 2026-11-03
- **Owner direction:** the conversation of 2026-11-03 (recorded below as decisions D1–D7).
- **Builds on:** ADR 0021 (the fact catalogue: what reads real code), the change log beside each
  ACF (L1, `pw_store::changes`), sessions and saves (H1, P1, `pw_store::mount`), binding history
  (H3), note blocks (N1, design §14b of [patchscript-acf-runtime](../design/patchscript-acf-runtime.md),
  proposed), overlay layers beside an open file (`ui-workspace` contract), preferences
  (`pw_store::prefs`), ADR 0018 and Modfolio's Source system for version control.
- **Amends, on acceptance:** the UI Workspace contract (Save and Apply), the Workspace Store
  contract (where pending edits live), the CLI contract (`influence:*` functions), the plugins
  contract (the plugin declaring the types), and the preferences record.

## Context

PatchWork is an AI-first IDE. A person steers the AI less by typing into a chat than by **editing
what they look at**: a few lines of real code, pseudo-code in place of a function body, a renamed
block, a new System, subsystems moved under another parent, a new block type. Today a save writes
the file. For an AI-first IDE that throws away the most useful signal, the person's *intent*: once
written, an edit is indistinguishable from the code around it, and a structural ACF edit (a new
System, a re-parenting) immediately breaks the ACF's mapping onto the code, which every later
analysis then reports as damage rather than as a wish.

The owner's direction is that such edits are **influences**: recorded as changes the AI reads,
comments on and queries against, laid over the real code, and applied to the real documents only
when the person says so.

## Decisions

**D1. Save records; Apply writes (owner).** With influence editing on, **Save** in any editor of
the UI (a code file, an ACF in the graph, tree or details panel, a block pack) records the change
as an **influence edit** and leaves the real file untouched. **Apply** writes pending edits into
the real documents in the repository or Work Space. The owner called it "push"; this ADR names it
**Apply** in the UI and the functions, since `acf:push` and a version-control push already exist
(a reviewer or the owner may overrule the name).

**D2. Every kind of UI edit is an influence (owner).** Code (real or pseudo-code), ACF content,
renames, new blocks, structural changes (a new System, re-parented subsystems) and block-type
changes in a pack are all influence edits. Structural changes in particular stay pending, so the
real ACF's mapping onto the code keeps holding while the AI uses the person's intended structure.

**D3. Pending edits never feed real analysis.** Builds, tests, isolated runs, `patchwork check`
and the fact catalogue (ADR 0021) read the real files only. A pending edit is a claim about what
the person wants, not code. Whoever wants the effect of a pending edit asks for it explicitly
(D6's `influence:check`), computed in memory and never published.

**D4. Applying an ACF edit warns about the code mapping (owner).** Before writing, Apply checks
the candidate ACF the way `patchwork check` does and lists every code-mapping problem the change
would introduce: files no System owns any more, crossings no Stitch declares, Endpoints whose
symbol stops resolving, claims losing their binding (with H3's rename candidates), Systems whose
globs now match nothing. The person applies anyway, cancels, or hands the list to the AI. Mapping
problems are **warnings** that need a confirmation; the change log records that the edit was
applied over them. An edit that would make the ACF **invalid** under the block model is refused,
as `acf:set` refuses it today.

**D5. Pending edits travel in version control (owner).** They are human intent, shared with
collaborators: committed through the UI's local version control — JJ and Modfolio's Source system
first, Git where it is the preferred one (ADR 0018). JJ snapshots the working copy, so a pending
edit is part of the current change without a step of its own.

**D6. Edits are blocks of a plugin's types, in an edits ACF.** (Proposed shape; reviewers below.)

- **Types** (rule 2: plugin data; a default plugin, provisionally `patchwork-influence`, namespace
  `influence`):
  - `influence.edit` — one pending change. Fields: `kind` (`code`, `pseudo`, `acf`, `pack`),
    `author`, `created`, `updated` (RFC 3339 UTC, as N1's notes), `status`, `anchor` (json, below),
    `change` (json, bounded: a text diff for `code` and `pseudo`, block upserts and removals for
    `acf`, a pack diff for `pack`), `base` (the digest of the bytes the edit was made against).
    Links: `about` (references to the blocks it concerns: the System that owns the code, the
    Endpoint, the edited block), `realizes` (on a `code` edit the AI wrote: the `pseudo` edit it
    turns into code).
  - The discussion of an edit (the AI's comments, the person's answers) is **N1 note blocks**
    owned by the edit (`core.note` and kinds), not a type of its own; until N1 is built,
    `influence.note` stands in with the same fields.
- **Status:** `proposed` → (`answered`, when the AI commented) → `applied` or `rejected`; and
  `stale`, set when its anchor no longer resolves (below). Set by functions, never inferred
  silently; the change log records each transition and who made it.
- **Anchor:** for code, the root-qualified file, the span (lines and bytes) and a short context
  fingerprint around it; re-resolved against the current bytes (and each fact generation, for the
  enclosing item's path) the way H3 binds claims, so an edit follows code that moved and reports
  `stale` when the code it was made against changed underneath. For ACF and pack edits, the file's
  identity and the block or type keys.
- **Where:** one edits ACF per repository, so each repository's edits travel in its own history
  (D5): `<root>/patchwork.edits.acf` (one block per line until the binary cutover, B1; merged by
  the key-level driver after it). Edits about the Work Space ACF live in the home root's. The tree
  hides edit blocks by default (`concealInSimple`); the influence view and the overlay show them.
- **Bounds:** a `change` of at most 256 KiB; at most 10 000 pending edits per edits ACF; Apply of
  several edits is one transaction per file.

**D7. A global preference turns it off (owner).** `influenceEdits` (default on) in PatchWork's
preferences (`pw_store::prefs`, `patchwork:preferences`), like Nif Kit's preferences: a property
of the app, never of a Work Space. Off, Save writes straight to the file like any IDE; ACF saves
still go to the change log (L1), so the AI still sees them, without a pending stage.

## How it works

- **Editing.** The editor shows the real file with the pending edits laid over it (the overlay
  layers beside an open file already exist), marked by author and status. Several pending edits
  on one region are shown together, each applicable on its own; the second to apply meets D4's
  base check like any save.
- **The AI's side.** Registered functions, reachable from the CLI, scripts and MCP:
  `influence:list` (filters: status, kind, file, block, author, `since` a change-log revision;
  paged and bounded like the fact reads), `influence:get`, `influence:check` (an edit's effect
  computed in memory: the candidate file, the code-mapping problems of D4 for an ACF edit),
  `influence:comment` (a note on the edit, status `answered`), `influence:propose` (the AI's own
  pending edit, for instance the code realizing a pseudo-code edit). The person's actions,
  `influence:apply` (with `confirm` for D4's warnings) and `influence:reject`, are functions too,
  so a script or a permitted agent can call them; they declare the `write` effect, so read-only
  callers and `patchwork mcp` without `--writes` never apply anything.
- **Noticing a save.** A saved edit is an edit of the edits ACF, logged in its change log (L1) as
  the user's. The AI polls `influence:list since=<revision>`; MCP notifications are a later step
  (the adapter serves no notifications yet).
- **Applying.** A `code` edit applies through `pw_store::files::write_file` with the edit's `base`: a file
  changed underneath is a conflict, never a silent merge. An `acf` edit applies through the ACF
  session (H1) with the block model's validation (refused when invalid) and D4's mapping check
  (warnings, confirmation). A `pseudo` edit is never applied: it is realized by a `code` edit.
  A `pack` edit applies to the block pack file and goes through the ledger rules (permanent
  numbers, `patchwork plugins ledger`). Applied edits stay in the edits ACF as history with status
  `applied` until the person clears them (bounded, D6).

## Consequences

- The person's intent is data: the AI can be asked "what does the user want here", and every
  answer can cite the edit, its author and its time.
- The real ACF and code stay consistent with each other between Applies; the mapping problems a
  structural change would cause are seen before they happen, by the person and the AI.
- A second layer of state exists in every repository. Its merge, its review and its clean-up are
  costs: the edits ACF is versioned and merged like any ACF, and applied edits are cleared on
  request.
- Code saves with the preference off are not logged anywhere today (only ACF saves are): the AI
  sees them through version control and the desktop's live activity. Whether code saves get a log
  of their own is an open question.

## Open questions for review

1. **One edits ACF per repository, or per Work Space?** Per repository travels with the code it is
   about (D5); per Work Space is one place to look.
2. **The anchor's re-resolution:** context fingerprints, H3-style bindings by item path, or both;
   and what `stale` means for an edit inside a function that was moved and changed.
3. **Pseudo-code realization:** must the AI's realizing `code` edit always link `realizes`, and is
   the pseudo edit closed automatically when the realization is applied?
4. **Conflicts between pending edits** of two people (or a person and the AI) on one region: shown
   side by side and applied one at a time (proposed), or merged into one pending edit?
5. **Lean:** the lifecycle (statuses, which transitions apply writes) and D3 (pending edits never
   reach real analysis) are small enough to model; D4's warnings are not proofs.
6. **Naming:** Apply (proposed) or Push (the owner's word).

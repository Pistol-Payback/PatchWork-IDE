# ADR 0022 — Influence edits: human changes the AI reads before they are applied

- **Status:** proposed (for review by Astra and Fable before anything is built, 2026-11-03). The
  owner's decisions are D1–D11; what is proposed beyond them is marked so.
- **Date:** 2026-11-03
- **Owner direction:** the conversation of 2026-11-03 (recorded below as decisions D1–D11).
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
the real documents in the repository or Work Space. The name is **Apply** (owner), in the UI and
the functions, kept apart from `acf:push` and a version-control push.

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

**D5. One edits ACF per Work Space, travelling with it (owner).** Pending edits are human intent,
shared with collaborators. They live in **one edits ACF per Work Space**, not one per repository:
the Work Space's default ACFs (its dedicated ACF and its edits ACF) are generated when the Work
Space is created and synced when it is opened, so every PatchWork user has them, and Modfolio will
push whole Work Spaces. The Work Space's local version control carries it — JJ and Modfolio's
Source system first, Git where it is the preferred one (ADR 0018); JJ snapshots the working copy,
so a pending edit is part of the current change without a step of its own. A repository checked
out without PatchWork has no edits file and needs none. Edits about different repositories are
told apart by their root-qualified anchors (`plugins:acf/…`), as the Work Space ACF's claims are.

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
- **Status** (D9): `proposed` → `answered` (the AI commented or asked) → `applied`, `rejected`
  (by the person) or `declined` (by the AI, with a reason note); `realized` for a `pseudo` edit
  whose realizing `code` edit was applied; and `stale` when its anchor no longer resolves (D8).
  Set by functions, never inferred silently; the change log records each transition, who made it
  and when. Tags (T1) can mark edits too (`declined` ones, a topic).
- **Anchor** (D8).
- **Where** (D5): the Work Space's edits ACF, `architecture/workspace.edits.acf` beside its
  dedicated ACF (one block per line until the binary cutover, B1; merged by the key-level driver
  after it). The tree hides edit blocks by default (`concealInSimple`); the influence view and the
  overlay show them.
- **Bounds:** a `change` of at most 256 KiB; at most 10 000 pending edits per edits ACF; Apply of
  several edits is one transaction per file.

**D7. A global preference turns it off (owner).** `influenceEdits` (default on) in PatchWork's
preferences (`pw_store::prefs`, `patchwork:preferences`), like Nif Kit's preferences: a property
of the app, never of a Work Space. Off, Save writes straight to the file like any IDE; ACF saves
still go to the change log (L1), so the AI still sees them, without a pending stage.

**D8. Anchors are hashes (owner).** An edit carries the hash of the code it was made on and is
found again by it; every edit carries its global date and time (`created`, `updated`, RFC 3339 in
UTC with `Z`). Proposed, with the pack's item fingerprints (each code item in the fact catalogue
already carries one): the anchor holds
- the **hash of the exact span** edited, found again anywhere in the file or Work Space;
- the **enclosing item** (`orders::checkout`) and its fingerprint, so an edit follows a function
  that moved or lines that shifted;
- and the outcome is three-valued: both hashes match (the edit stands as made); the item changed
  but the span is still there (anchored, marked "the code around it changed"); the span is gone
  (`stale`, shown to the person and the AI, never dropped or moved elsewhere).
For ACF and pack edits the anchor is the file's identity, the block or type keys and the hash of
the blocks as they were.

**D9. The AI decides, and its decision is recorded (owner).** The AI reads a pending edit and
decides: apply it as is, realize it (pseudo-code into code), answer it with a comment or a
question, or decline it. A declined edit is never dropped: it is marked `declined` with a note
saying why, and can be tagged, so "everything the AI declined" is one query.

**D10. The AI checks pending edits before it touches that code (owner).** Proposed enforcement:
every write a function makes (`acf:set`, `acf:push`, script edits, `influence:propose`, a code
write) to a region a pending human edit anchors is **refused unless the write names the edits it
considered** (`considered: [ids]`); each named edit then records the AI's decision (D9). So the
AI cannot change code without having looked at what the person asked for there.

**D11. Formal model (owner): Lean covers it.** `proofs/PatchWorkProofs/Influence.lean`: what
builds and the fact catalogue read is a function of the real files alone (no sequence of saves,
comments or declines changes it); Apply is the only transition that writes a real file, only the
file its edit anchors, and only when the file still matches the edit's hash (a stale edit is
refused); every status change is an allowed transition, and nothing leaves a final status but
clearing; a write overlapping a pending edit succeeds only when it names it (D10). D4's warnings
are checks, tested, not proofs.

**Pseudo-code realization** is described in the **ACF skill** (owner): the general guide to how the
IDE is meant to be used, how ACFs are created and queried and what they are for, including how
the AI turns a `pseudo` edit into a realizing `code` edit (`realizes`) and closes it (`realized`).

## How it works

- **Editing.** The editor shows the real file with the pending edits laid over it (the overlay
  layers beside an open file already exist), marked by author and status. Several pending edits
  on one region are shown together, each applicable on its own; the second to apply meets the
  hash check (D8) like any save.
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
- A second layer of state exists in every Work Space. Its merge, its review and its clean-up are
  costs: the edits ACF is versioned and merged like any ACF, and applied edits are cleared on
  request.
- Code saves with the preference off are not logged anywhere today (only ACF saves are): the AI
  sees them through version control and the desktop's live activity. Whether code saves get a log
  of their own is an open question.

## Open questions for review

1. **Two pending edits on the same lines** (the person's and the AI's, or two people's). Proposed:
   both kept and shown side by side, each applied on its own; once one is applied, the other is
   checked against the new code (D8) and still fits or becomes `stale`. The alternative is to merge
   them into one pending edit.
2. **D10's enforcement:** which writes it covers (every code and ACF write, or only the AI's), and
   whether a person's own direct writes (influence editing off, D7) are held to it.
3. **Code saves with influence editing off** are not logged today (only ACF saves are): whether
   they get a log of their own, so the AI sees them as it sees ACF saves.
4. **Syncing default ACFs on open** (D5): what "synced" does to an existing edits ACF that an older
   PatchWork wrote (greenfield: rewritten to the current form), and whether a missing dedicated ACF
   is recreated empty or reported.

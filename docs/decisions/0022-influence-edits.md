# ADR 0022 — Influence edits: human changes the AI reads before they are applied

- **Status:** proposed (2026-11-03). The owner's decisions are D1–D12; what is proposed beyond
  them is marked so. First review at `1cc1333` folded in (*Review* below); the reviewer's
  answers to the open questions are proposals until the owner rules.
- **Date:** 2026-11-03
- **Owner direction:** the conversation of 2026-11-03 (recorded below as decisions D1–D12).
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

**D12. Block types say what a person may edit directly (owner).** A block pack declares, per type
and per field, whether a human edit is **direct** (written at once, even with influence editing
on) or an **influence** (pending, D1). Context with no structural implication on the code is
direct: the Summary, Intent and Reason notes (N1) and their text, which people and the AI read to
understand the system. Everything else is an influence by default. Proposed shape:
- `"edit": "direct" | "influence"` on a type (its blocks, created or removed, and all their
  fields) and on a field (that field only); default `influence`; inherited, a field's own
  declaration winning over its type's. `core.note` and its kinds declare `direct`.
- **Refused by the pack rules:** `direct` on a field with a code role (`code`, `symbol`,
  `packages`, `lifecycle`, `contracts`), on a link, and on a predicate type (ADR 0021): those are
  structure. A field becoming direct never makes its block's links or other fields direct.
- A direct edit is still logged (L1) with its author and time, so the AI sees it; it is never
  pending and never needs Apply. It is behaviour, not interpretation, so it is not part of the
  effective descriptor (ADR 0019) and changing it reinterprets no data.
- Saving a direct field **applies it at once**: no separate human diff is kept, since the field
  itself records who last edited it and when (N1's `author`, `updated`).
- **Who the person is** (owner, deferred): user names are stored in the IDE's preferences and
  default, optionally, from a linked GitHub or Modfolio account; an AI writes its model id. This
  is the human half of the caller identity the review asks for; it is built later.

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

## Review at 1cc1333 (folded in; proposals unless marked otherwise)

The reviewer read the code cited and found the design consistent with what is built, with one
rule to add, one mechanism to change and one claim to scope.

**Fit with what is built.**

- **D3 needs a rule:** the edits ACF is **never mounted or referenced by a claims ACF**. The
  catalogue binds the home ACF and its mounts as claims (ADR 0021 decision 5); an edits ACF a
  claims ACF mounted would become a claims input. It is a sibling the definition names, never a
  `core.acf` reference; `check` refuses a claims ACF linking into it.
- **Caller identity** is missing for D9: the change log's actors are `User`, `Script`, `Call` and
  `Outside` (`pw_store::changes::Actor`), and no caller declares who it is, so "the AI declined"
  has nothing to key on. A declared caller identity (a model id, `user:<name>`), checked by the
  host and recorded by the change log, is a prerequisite (N1 needs it too).
- **Code Apply** must not inherit the code-save race: `write_file` checked the base and wrote
  without P1's lock. **Fixed** (`7a37ca6`): code saves now take the file's save lock and a
  per-process temporary name, with a concurrency test.
- **The overlay is new editor work:** today's overlay layers are marks a view draws; showing
  pending text over the real file is a text-level overlay in the shared text editor, not built.
- **Preferences fit D7**; autosave backups never become influences.
- **Work Space creation** writes only the dedicated ACF; generating the edits ACF (D5) is part of
  building this ADR.

**Anchors (D8), revised.** The pack's item fingerprint hashes the item's tokens without comments
and without its own name, so it is the right **follower** (a renamed or moved function keeps it;
H3's rename candidates use the same property) but the wrong **classifier** (any token change in a
long function flips it, and a reformat keeps it while breaking an exact-bytes hash). Revised:
- follow by **fingerprint and kind**, the path for display only;
- hash the span with the **same token normalisation** as the fingerprint, and keep the exact bytes
  separately for applying the diff: tokens equal with bytes different means "reformatted:
  re-applying needs a merge", never `stale`;
- search **within the item**, else report candidates; never a silent follow (as H3 refuses to
  rebind silently), with an offset tiebreak for identical lines in one item;
- **outside any item** (top-level code, non-Rust files): the file's identity plus a hash of the
  context lines around the span;
- every verdict names the **fact generation** it was evaluated against, with its coverage and
  unknowns, as fact reads do.

**D10, revised: three layers, and what it proves.** The host can enforce it at its chokepoints:
every ACF write passes through the session table (the host's edit function, the desktop's save,
script Apply) and every desktop code write through `write_file`; a `considered` set is checked
there against the pending anchors, across processes, since the edits ACF is read under P1's lock.
Bypasses: the script undo path writes files directly; external editors and version control arrive
as outside changes; and the AI that matters most, an agent such as Claude Code editing with its
own tools, never calls a PatchWork function. So:
1. **enforce** at the host's chokepoints, for every writer through the host whatever its actor
   (the host cannot tell an AI from a script); the script undo path joins them;
2. **detect** after the fact: an outside write that invalidates a pending anchor marks the edit
   `overridden` and reports it;
3. for agents with their own tools, a **pre-tool hook** (on edit, write and shell tools) that lists
   the pending edits for the file and stops, plus the rule in the ACF skill.
A `considered` list proves the edit was named, not that it was read: D9's decision record is the
real artefact.

**D11, scoped.** Provable: save, comment, decline and propose leave the real files unchanged, so
any analysis defined as a function of the files is unchanged (a theorem over the transition
relation, as `Facts.lean` states soundness); apply writes exactly one file, only when its digest
equals the edit's base; the status machine and its final states; D10 restricted to writes the model
mediates. Not provable as written: that builds, tests and isolated runs never read pending edits
(they are external processes: a test obligation, including that an island clone copying the edits
ACF feeds nothing); and D10's "every write" (only host-mediated writes).

**Proposed answers to the open questions** (for the owner):
1. Two pending edits on one region: keep both, apply each on its own, re-anchor the other
   afterwards, and flag overlapping pending edits at save time so the AI sees them together; never
   merge them.
2. D10 covers every write through the host, whatever the actor; a person's own save over their own
   pending edit gets a prompt in the desktop that supplies `considered`, never a refusal; outside
   writes are detected, not prevented.
3. Code saves with influence editing off: logged minimally (path, before and after digests, actor,
   time) in one Work Space file, local and git-ignored, since version control carries the content.
4. Syncing on open: a missing edits ACF is recreated silently (it is state); a missing dedicated
   ACF is reported and creation offered (it is the user's document); an older edits ACF is
   rewritten only when it decodes without frozen blocks, otherwise reported and left as it is.

**Also missing, now part of the design.**
- **Status as events, not a field:** two branches changing one edit's status conflict on merge.
  Transitions are appended note blocks, which merge by union like the change log; the current
  status is the latest by time.
- **Same author, same region** replaces their pending edit rather than stacking a second.
- **Pack edits allocate permanent numbers at Apply**, never at save, so two pending pack edits do
  not collide.
- **Apply across files** is per file and can half-succeed: report per file, and keep the prior
  bytes for undo, as script runs do.
- **Reference roots:** an edit about a reference root can stay pending as a wish; Apply is refused
  by the read-only check.
- **Honest reporting:** `influence:check` and stale verdicts carry the generation, coverage and
  unknowns; a corrupt edits ACF turns influence editing off with a warning instead of blocking
  every save.
- **Bounds:** the span search, notes per edit; applied edits are cleared on Apply, the change log
  being their history (replacing D6's bounded pile of applied edits).

## Open questions for the owner

The four answers above, and caller identity: for people, a user name in the IDE's preferences,
optionally from a linked GitHub or Modfolio account (owner, deferred, D12); for agents, how the
host trusts a declared model id.

# ADR 0022 — Influence edits: human changes the AI reads before they are applied

- **Amended by [ADR 0035](0035-unapplied-edits-are-what-is-shown.md):** a renderer shows the file with the person's own
  unapplied edits, and the IDE never lists the edits ACF.
- **Status:** accepted for implementation (owner, 2026-11-03: "continue the implementations until
  completion"); built as described under *Implementation*. The owner's decisions are D1–D12; where
  an open question had no ruling, the reviewers' proposed answer is what is built, marked so, for
  the owner to confirm or change.
- **Date:** 2026-11-03
- **Builds on:** ADR 0021 (the fact catalogue), the change log beside each ACF (L1,
  `pw_store::changes`), sessions and saves (H1, P1, `pw_store::mount`, `pw_store::files`), binding
  history (H3), note blocks (N1) and tags (T1) in [patchscript-acf-runtime](../design/patchscript-acf-runtime.md)
  §14b (proposed), preferences (`pw_store::prefs`), Work Space creation
  (`pw_store::workspace::create`), ADR 0018 and Modfolio's Source system.
- **Amends, on acceptance:** the UI Workspace, Workspace Store, block-model, plugins and CLI
  contracts, and the preferences record.

## Context

PatchWork is an AI-first IDE. A person steers the AI less by typing into a chat than by **editing
what they look at**: a few lines of real code, pseudo-code in place of a function body, a renamed
block, a new System, subsystems moved under another parent, a new block type. If a save simply
writes the file, the person's intent is lost in the code around it, and a structural ACF edit
breaks the ACF's mapping onto the code at once. The owner's direction is that such edits are
**influences**: recorded as proposals the AI reads, answers and decides on, laid over the real
code, and applied to the real documents only when the person says so.

## Decisions

### What the person does

**D1. Save records; Apply writes (owner).** With influence editing on, Save in any editor of the
UI records the change as an **influence proposal** and leaves the real file untouched. **Apply**
(the owner's name) writes a proposal into the real documents. Apply is kept apart from `acf:push`
and version-control push.

**D2. Every kind of UI edit is an influence (owner)**: code (real or pseudo-code), ACF content,
renames, new blocks, structural changes (a new System, re-parented subsystems) and block-type
changes in a pack. Structural changes stay pending, so the real ACF's mapping onto the code holds
while the AI uses the intended structure.

**D12. Block types say what is edited directly (owner; shape revised by the D12 review).** A block
pack declares on a **type** `"edit": "direct" | "influence"` (default `influence`). *(ADR 0031: types no longer inherit it.)* A block of a direct type is written at once, even in influence mode:
context with no structural implication on the code, such as the Summary, Intent and Reason notes
(N1), which declare `direct`. Saving it applies it immediately with no separate human diff: the
block records who last edited it and when (N1's block-level `author` and `updated`), and the
change log records the save.
- **Type-level, not per field.** A block carries no per-field metadata (id, type, name, fields,
  links), so a direct field on another type would have nowhere to record its editor; and a subtype
  cannot redeclare an inherited field, so a per-field override could never be flipped below its
  declaring type. Per-field granularity waits until the format carries per-field metadata.
- **A tag with a role isn't context (2026-11-03).** A tag whose `lifecycle` role changes checks and
  islands is applied as an influence, and a change of its role too, so the split reads the target
  tag's role: a data question, not only a registry one. Descriptive tags stay direct.
- **A direct type's owning link is written directly too:** creating or deleting a note writes its
  owner's owned `notes` link, which is the note's lifecycle, not structure.
- **Direct reference links (owner):** a pack may declare `"edit": "direct"` on a **reference** link
  (`role: back`, not owned) that has no crossing role, so applying or removing a tag (T1's `tags`
  link) is written at once, like a note. Forward, owned, owner-slot and crossing links are
  structure and always influences; the pack rules refuse `direct` on them. A tag is context at a
  glance, so its change is logged (L1) like any direct edit.
- **Refused by the pack rules:** `direct` on a type with a code-role field (`code`, `symbol`,
  `packages`, `lifecycle`, `contracts`) and on a predicate type (ADR 0021). The attribute lands in
  the type struct, the block-pack schema (which rejects unknown keys) and the pack rules together.
- **Where it is decided:** UI edits of an ACF run as registered-function calls, and every ACF write
  from the UI, the CLI, MCP and scripts passes through the host's one edit function into the
  session table, so the direct-or-influence branch lives there, read from the registry per block.
  It keys on the **actor** (D1 scopes influences to people's saves): a person's save is classified;
  an AI's write with its considerations (D10) lands directly. Caller identity is therefore
  load-bearing for D12 as well as D10.
- **Mixed saves:** one action changing a direct note and a System's structure writes the direct
  part first; the proposal's base is the digest after it; the report names both.
- **An unregistered type** has no installed type to read the attribute from: it defaults to influence. A file with a
  locked type takes no change at all ([ADR 0034](0034-read-only-files.md)). The attribute is behaviour, not interpretation, so it
  is not in the effective descriptor (ADR 0019), as `concealInSimple` is not.

**D7. A global preference turns influence editing off (owner).** `influenceEdits` (default on) in
PatchWork's preferences, never in a Work Space. Off, Save writes directly like any IDE, and every
save is still logged (D13). Turning it off never saves the composed view: other people's pending
proposals are not written into the file (*Editor*).

**D4. Applying an ACF proposal warns about the code mapping (owner).** Before writing, Apply checks
the candidate ACF as `patchwork check` does and lists every mapping problem the change would
introduce (files no System owns, crossings no Stitch declares, Endpoints whose symbol stops
resolving, claims losing their binding with H3's candidates, Systems whose globs match nothing).
The person applies anyway, cancels, or hands the list to the AI. A confirmation is bound to the
exact report it approves: the candidate's digest, the registry identity, the fact generation the
mapping was computed against, the warning set and the unknowns; a confirmation of another report
is refused. An edit that makes the ACF **invalid** under the block model is refused outright.

### What the AI does

**D9. The AI decides, and the decision is recorded (owner).** The AI reads a proposal and decides:
apply as is, realize it (pseudo-code into code), answer with a comment or question, or decline it.
A declined proposal is never dropped; it carries the decision with a reason and can be tagged
(T1). How the AI realizes pseudo-code is described in the **ACF skill** (owner): the general guide
to how the IDE is used and how ACFs are created, queried and meant to be used.

**D10. The AI considers pending proposals before writing that code (owner).** Enforcement has
three layers, because no single one reaches every writer:
1. **Admission (enforced):** every canonical write through the host (ACF sessions, code saves,
   script Apply and script Undo, `influence:*`), whatever its actor, to a region a pending proposal
   anchors, must carry a **consideration** for each such proposal: its id, its immutable revision
   digest and the decision taken. A consideration of revision 1 never covers revision 2.
2. **Detection (after the fact):** a write from outside the host (another editor, version
   control) that breaks a pending proposal's write guard marks the proposal's assessment
   `diverged` and reports it.
3. **Cooperation:** for agents that edit with their own tools (Claude Code), a pre-tool hook on
   their edit, write and shell tools lists the pending proposals for the file and stops, and the
   ACF skill states the rule.
A consideration proves that a decision about that revision was supplied and checked, not that the
proposal was read; D9's decision record is the artefact.

### What PatchWork guarantees

**D3. Pending content is never substituted for canonical inputs.** PatchWork's analyses (the fact
catalogue, `check`, isolated builds it prepares) read canonical files only. **Built today:** the
catalogue admits only the files the pack declares it reads (`bedfe66`); everything else is not an
input. **Proposed:** discovery classifies every file as **canonical source and configuration** (the files a pack declares it reads; ADR
0021, built), **authored claims** (claims ACFs), **influence intent** (the edits ACF and its
siblings) or **execution records**, and only the first two are admitted as analysis inputs and
claims. The edits ACF is never mounted or referenced by a claims ACF (`check` refuses it). A
repository snapshot (a run's record) may include intent, but names it as intent. External build
scripts can read any file they can reach: making them blind to the edits ACF needs an isolated
input view, which PatchWork's isolated builds provide and arbitrary tools do not; that is a stated
limit, not a promise.

**D11. Formal model (owner): Lean covers it**, scoped to what a model can state
(`proofs/PatchWorkProofs/Influence.lean`):
- *intent noninterference:* Save in influence mode, Comment, Decline and Propose preserve canonical
  source and claims, so any analysis defined over the admitted input projection is unchanged;
- *guarded application:* Apply commits only the exact checked proposal revision, against the
  checked target base and pending-set revision;
- *authority:* Apply requires a person's approval or an explicit delegated capability (an author
  string attributes, a write permission permits; neither is an approval);
- *recovery:* prepared, committed and recovered Apply operations never produce a false completed
  receipt and never apply twice;
- *conflict preservation:* concurrent incompatible decisions stay conflicts;
- *host-mediated consideration:* admitted canonical writes carry considerations for every required
  overlapping proposal revision.
"Apply is the only writer" is scoped to influence operations (D7's direct mode and outside writes
also write). That real tools obey the input projection is a test obligation. Hash equality is
modelled as an assumption, not as byte equality.

## Mechanisms

### Storage (D5, owner)

One **edits ACF per Work Space**, `architecture/workspace.edits.acf` beside its dedicated ACF,
created with the Work Space (`pw_store::workspace::create`, which also creates the dedicated ACF
under the definition's lock) and carried by the Work Space's version control (JJ and Modfolio's
Source system first, Git where preferred; Modfolio pushes whole Work Spaces). A repository checked
out without PatchWork has none and needs none. Proposals about different repositories are told
apart by root-qualified anchors (`plugins:acf/…`). The tree hides influence blocks by default.

Missing or broken defaults on open are distinguished, never silently repaired: **missing** (on the
first open after creation it is initialised, since it is state; later, reported, since it is shared intent that may have been deleted, left on
another branch or unmerged), **conflicted**, **corrupt** and **unsupported** (reported and left as
they are). Corruption never changes the mode: Save keeps its meaning, the draft is kept, the
failure is reported, and recovery or an explicit direct save is offered; the global preference is
never changed silently.

### Proposals, revisions and events (D6, revised)

Types of the built-in block type pack (`core.influence`, `core.influence-revision`,
`core.influence-event`; owner, 2026-11-03, see *Implementation*):
- **`influence.proposal`**: one proposal, with immutable **revisions** (each a content digest of
  its `kind` — `code`, `pseudo`, `acf`, `pack` — its anchor and its change). A revision's change is
  a text diff with the exact base bytes (`code`, `pseudo`), block upserts and removals (`acf`) or a
  pack diff (`pack`). Links: `about` (the blocks it concerns), `realizes` (on the AI's `code`
  proposal: the `pseudo` one it implements), `depends` (a proposal that must be applied first, as
  an ACF using a new type depends on the pack proposal adding it).
- **`influence.event`**: immutable, typed, each with a unique id, its parent events and the exact
  proposal revision it is about. Merged by union. The state is derived, in three dimensions:
  - *lifecycle:* `pending`, `applied`, `rejected`, `superseded`;
  - *discussion:* `unanswered`, `answered`, `accepted`, `declined`;
  - *anchor assessment* (computed, not stored): `exact`, `changed`, `ambiguous`, `unavailable`,
    `diverged`.
  Concurrent incompatible events (one branch applied it, another declined it) are an explicit
  **conflict**, never resolved by timestamp; merging an `applied` event never applies again. A
  comment never reopens an applied proposal; a later source change never erases a historical
  application.
- The discussion itself is N1 notes owned by the proposal (`influence.note` until N1 is built).
- A person's continued edit of their own draft is a new revision of the same proposal; another
  author's edit of the same region is another proposal.

### Anchors (D8, owner: hashes; revised)

Three mechanisms, each for one purpose only:

| Mechanism | Purpose | Never establishes |
|---|---|---|
| exact base and before-span bytes and digests; and a span digest with whitespace normalised but comments kept | guards the write (Apply); the second tells a reformat from a change | identity after relocation |
| locator: root and file, package, item path, configuration | constrains where to look | that unchanged text means the same |
| versioned normalized fingerprint (the pack's, which ignores comments and the item's name) | finds possible reattachments | permission to apply |

- Reattachment is never silent: a unique candidate is "probable", as H3 says; when the write guard
  no longer holds, the person or the AI reattaches or rebases explicitly.
- Comments and documentation: the fingerprint ignores them, so the span digest keeps them (only
  whitespace is normalised): an edit of a doc comment never hashes to nothing.
- Insertions have an empty span: anchored by the lines around them and an explicit position.
- Copies and repeated snippets: an offset ranks candidates, never resolves identity.
- Partial tokens and files no pack understands: byte and context anchors.
- A changed enclosing item keeps several locating signals; a changed dependency (imports, types,
  callees) can change meaning with identical text, which no anchor detects: "changed around" and
  "changed under" describe observed text, never semantic equivalence.
- Every assessment names its source snapshot, the pack and normalization version, coverage and
  unknowns.

### Admission and Apply (D10, D4; revised)

- **Admission is a lock order** in the Workspace Store, not a new service (Fable): an influence
  Save on a region of file T takes T's save lock (P1's, which code saves now take too), then the
  edits ACF's; a canonical write to T takes T's lock, reads the pending set under it, checks the
  considerations against the overlapping revisions, and writes. Several targets lock in path
  order. Expensive checks (the mapping report, candidate builds) are prepared before the locks;
  under them, the pending-set revision and each target's base are revalidated.
- **Apply is an operation**, recorded the way ADR 0021's publisher records a publication: an id and a durable *prepared* record (the proposal revision, the
  targets with before and after digests, the approval basis) written before any target and a
  *completed* record after. Recovery and retries distinguish committed, not committed and
  externally diverged outcomes. Several targets are applied per file, reported per file, with the
  prior bytes kept for undo; a dependency plan orders dependent proposals (a pack edit before the
  ACF using its type). The change log's "saved, not logged" stays an observation, never this
  guarantee.
- **Pack proposals** allocate permanent numbers at Apply, through serialized ledger allocation
  and revalidation; a preview uses provisional identities in an isolated candidate registry.
- **Reference roots:** a proposal about one stays pending as a wish; Apply is refused by the
  read-only check.

### Editor

Canonical text, the selected proposal's projection and the current draft have distinct
identities. The overlay that shows pending text over the real file is a text-level overlay in the
shared text editor: new editor work (today's overlays are view marks). Overlapping pending
proposals are shown together, flagged at save time.

### The AI's surface

Registered functions, reachable from the CLI, scripts and MCP: `influence:list` (filters: status
dimensions, kind, file, block, author; **a durable event cursor with gap detection**, never the
change log's process-local revisions), `influence:get`, `influence:check` (a proposal's effect in
memory: the candidate, D4's report, its generation, coverage and unknowns), `influence:comment`,
`influence:decide`, `influence:propose`; the person's `influence:apply` (with the bound
confirmation) and `influence:reject` declare the `write` effect. Who is calling is a **declared
caller identity**: for people, a user name in the IDE's preferences, optionally defaulted from a
linked GitHub or Modfolio account (owner, deferred); for agents, a model id whose trust is open.

### Logs (D13, proposed)

Every save is logged, influence mode or not: operation id, path, before and after digests, actor
and channel, time, in one Work Space file, local and git-ignored (version control carries the
content). This observational log is distinct from the authoritative proposal events and Apply
records, and the change log (bounded values, rotation) is never relied on to reconstruct a
proposal: archiving keeps an addressable proposal revision and a compact application receipt.

### Bounds

Admitted before Save is acknowledged: a revision's change at most 256 KiB, and the edits ACF's
**total encoded and decoded bytes** inside a bound below the codec's 256 MiB file limit; there is
no separate proposal count (10 000 proposals of 256 KiB would not fit one file). A Work Space that
outgrows one edits ACF splits it by root. Anchor search, preview and event traversal are bounded
and report truncation.

## Consequences

- The person's intent is data the AI can be asked about, with author, time and decision.
- The real ACF and code stay consistent between Applies; mapping problems are seen before they
  happen.
- A second layer of shared state exists in every Work Space, with its merge (union of events,
  explicit conflicts), review and archiving costs.
- New work this needs, beyond the influence plugin: the coordinator and Apply records in the
  Workspace Store, the text-level overlay in the editor, caller identity, the save log, the
  pre-tool hook and the ACF skill, and the Lean model.

## Review history

- **First review, at `1cc1333`.** Found the code-save race (**fixed**, `7a37ca6`: code saves take
  P1's save lock and a per-process temporary name). Proposed: no mounting of the edits ACF; caller
  identity; anchors by fingerprint plus a token-normalised span hash; D10 in three layers; D11
  scoped; status as events; pack numbers at Apply; per-file Apply with undo.
- **Second review, Astra, at `843da63`; Fable's comments on it.** Found that every discovered file was an analysis input,
  so claim edits re-cut (**fixed**, `bedfe66`: analysis inputs are the files the pack declares),
  and a Work Space creation race (**fixed**, `bedfe66`: creation holds the definition's lock).
  Revised: input classes for D3; atomic admission through one coordinator and considerations bound
  to revisions; durable Apply operations and bound confirmations; events causal rather than
  timestamp-ordered, in three state dimensions; corruption and missing defaults reported, never
  silently repaired or turned into direct saves; a durable event cursor; anchors as three separate
  mechanisms; D11's guarantees rewritten; aggregate bounds; editor identities; one specification
  (this text). Fable agreed and narrowed: admission as a lock order in pw-store rather than a
  coordinator; Apply records shaped like ADR 0021's publications; the span digest keeps comments;
  a missing edits ACF is initialised on the first open after creation; bounds by bytes only.
  (Work Space creation, `bedfe66`, holds the definition's save lock around both writes, which
  gives the ownership Fable asks of a create-new definition written first.)
- **D12 review, at `995937c`.** D12 is the right narrowing of D2 and belongs in the host's edit
  function, keyed on the actor; revised to type-level (no per-field metadata exists, and inherited
  fields cannot be redeclared), owning links of direct types written directly, mixed saves
  ordered, frozen blocks influence by default, schema and rules together. Verified `bedfe66`, with
  two limits recorded in the Workspace Store contract: files a build script or `include_str!`
  reads are not inputs, and an input name matches anywhere in the root (a fixture manifest under
  `tests/` is an input: conservative). The four-class discovery of D3 is proposed, not built, and
  no Implementation section may claim it.

## Implementation (built, 2026-11-03)

- **Types and the edit attribute** (`pw-core`): `"edit": "direct" | "influence"` on block types and
  links (`Registry::edit_mode`, `link_edit_mode`; a frozen type is an influence); pack rules
  `type.edit-direct` (no code-role field, not a predicate) and `link.edit-direct` (only a reference
  link without a crossing role); core types `core.influence`, `core.influence-revision`,
  `core.influence-event` (numbers 9–11). They stay in the built-in block type pack, as format
  types (owner, 2026-11-03): the edits ACF must be readable with no plugin loaded, and the IDE's
  foundation and plugin system are still being built (rule 2's exception for the format's own
  types; revisit with H2, which moves the Work Space view types).
- **The edits ACF** (D5): the definition's `edits`, never `acf` nor in a root's `architecture`;
  created empty with a new Work Space under the definition's lock; PatchWork's own Work Space has
  one.
- **Proposals** (`pw_store::influence`): a proposal block written once; immutable revisions named
  by their digest (with their parent, recomputed and checked on read) and causal events (comment,
  accept, decline, apply, reject, supersede; each about one revision) as blocks of their own that
  link to it, so merges are line by line; state derived in lifecycle and discussion (about the
  current revision only), concurrent incompatible events and concurrent revisions reported as
  conflicts; checks made inside the edits ACF's session; anchors (write guard, exact
  span and context, whitespace-normalised digest with comments kept) assessed as exact, changed,
  reformatted, ambiguous or unavailable; another author's edit is another proposal, the same
  author's a new revision.
- **Admission** (D10, layer 1): code writes through `pw_store::files::write_file` (under the file's
  save lock, the edits ACF read after it), ACF writes through the host's one edit function
  (`acf:set`, `acf:push`, `acf:remove` take `considered`), script Apply and script Undo (Undo now
  under the save lock and a private temporary file). A write touching a pending proposal's region
  (or blocks) is refused unless it names its current revision with a recorded decision
  (`proposal@revision:accept|decline`); a configured edits ACF that is missing refuses
  (`influence.unavailable`, `influence:init`).
- **The person's Save** (D1, D12): the host's edit function checks a person's ACF edit's base, then
  splits it (by effective modes, both the old and the new type) into the direct part, written in
  one transaction, and one `acf` proposal with its roots (a direct part that landed when the
  proposal could not be recorded is reported as `partial`); the desktop's code Save, under the
  file's save lock, diffs against what the tab shows (the file with the person's own pending
  proposals laid over it): an edit of one of them is its new revision, returning it to the file's
  text withdraws it (supersede), an edit elsewhere is a new proposal, one spanning several is
  refused. The desktop's own feature actions (isolation sessions and their policies) are
  not editor saves and stay direct. Opening a file shows the person's own pending proposals as
  the tab's draft and counts every pending one.
- **Apply** (D4, D11 authority): a person established by the desktop, or an agent presenting a
  person's live grant (`influence:delegate`, `PW_DELEGATION_TOKEN`); the reviewed revision must be the current one and the target exactly
  its base (a moved span is rebased as a new revision). One protocol: an OS-locked reservation per
  exact revision (a retry returns the recorded outcome), a prepared record with a typed
  expectation, the write (code: under the target's save lock to completion; ACF: one session
  transaction with the base checked inside it, blocks, removals and roots together), the apply
  event about that revision once per operation, a completed record. ACF proposals are validated,
  and the code-mapping report (`pw_host::influence::mapping_report`: over the files either version
  claims, new unowned files, undeclared crossings, unresolved symbols, empty globs, lost
  bindings, with the facts' generation, coverage, notes, omitted counts and unknowns) is confirmed
  by its digest when it warns or has unknowns. `influence:recover` classifies an interrupted one
  as committed (by bytes, or by content for an ACF), not committed, diverged, in progress (its
  reservation is live) or unresolved (unreadable or undecodable: left prepared).
  `pack` proposals are recorded but not yet appliable.
- **Caller identity:** `pw_host::influence::caller()`, set by the desktop (the person in the
  preferences, `userName` or the system user) for itself and every job it starts, shell lines
  included (`PW_CALLER` with the desktop's session token `PW_CALLER_TOKEN`, whose digest is kept in
  the per-user data folder), or declared by `PW_CALLER`; undeclared is `unknown`, never a person.
  Each event records how its author was `established` (`desktop`, `delegated`, `declared`,
  `process`), and revisions and events carry `session` and `model` as metadata. Ownership is the
  stable identity alone, so an agent revises its own proposal after a restart or from another
  window; `patchwork mcp` refuses a declared `user:` caller. Preferences gain `influenceEdits` (default
  on) and `userName`.
- **Functions** (reserved `influence:` namespace): `list` (filters; a cursor over revisions and
  events, parents first, bounded, with `next`, `truncated` and `gap`), `get`, `check`, `propose`,
  `comment`, `decide` (names its revision), `reject`, `supersede`, `apply`, `recover`, `init`.
  `propose`, `comment` and `decide` have the `intent` effect: they write only the edits ACF, so
  `patchwork mcp` serves them in read mode; scripts count them as writes.
- **The save log** (D13, the reviewers' proposal): `.patchwork/influence/saves.jsonl`, local, for
  a person's direct code and ACF saves and Applies.
- **The hook** (D10 layer 3): `patchwork influence-hook`, a pre-tool hook that stops an agent's
  write to a file with undecided pending proposals and lists them; it fails closed when the
  influence state is unavailable, and refuses direct edits of ACF files, pointing at `acf:set`.
  Claude Code and Codex both run it (`.claude/settings.json`, `.codex/hooks.json`); Codex's edits
  arrive as `apply_patch`. It covers file-writing tools, not shell commands.
- **The ACF skill** (`.codex/skills/acf/SKILL.md`): how the IDE is used, ACFs, the facts, and the
  influence workflow for the AI.
- **Lean** (`Influence.lean`): intent noninterference, guarded application writing only its file
  and never twice, sound and idempotent recovery, conflicts kept by merge, host-mediated
  consideration with a recorded decision, and the Apply protocol's phases (exclusive
  reservations, prepare only over the base, the apply event once, recovery that respects live
  reservations, sound and idempotent).

- **Notes and tags** (D12): `core.note` (`core.summary`, `core.intent`, `core.reason`) and
  `core.tag` in the built-in block type pack, with `notes` (owned; a note's owning link lands
  directly with it) and `tags` (a direct reference link) on `core.abstract`. `acf:note` and
  `acf:tag`; `acf:find` and `acf:walk` by `tag`. The host stamps a note's `author`, `created` and
  `updated`, never the caller. Every `summary` field is retired and its data converted. Notes and
  tags are rows on their block, never graph nodes.
- **Others' proposals in the editor:** marked over the text shown, in the editor's own offsets,
  with who proposed what: a mark, never part of the text.
- **Outside writes** (D10 layer 2): an assessment of `diverged` when the target is not the
  revision's base and neither log records a write that left it so (every host code save is in
  the save log; ACF saves are in the change log).
- **`pack` proposals:** a span and its replacement in a plugin's block type pack. Apply checks the
  pack as it would be: it parses, its numbers and ledger hold, and every loaded block type pack
  still builds a registry with it; a running PatchWork reads it when its plugins next load.
  `depends`: a proposal waits for what it depends on to be applied.

N1 and T1 are built for what ADR 0022 needs (types, the `direct` lands, stamps, queries) but not
in full: scripts' `this.Notes`, `SetNote`, `this.Tagged`; `basis` and setting `stale`; rekeying
notes with their owner; a second note of a kind; deleting a note through `acf:note`; tag `lifecycle`
roles (`status: planned` stays); overlays by tag.

**Not built yet** (roadmap): four-class discovery (D3, proposed); MCP notifications; trust of an
agent's declared identity (it is recorded as `declared`); the hook does not see shell commands; ACF admission reads the edits ACF inside the target's session
rather than under the edits ACF's lock (a proposal recorded by another process between that read
and the save is not seen by that write).

## Owner's rulings (2026-11-03)

Confirmed as built:

1. **Overlapping pending proposals.** Independent proposals shown together; an explicit combined
   revision or batch plan allowed; never merged silently; only a continuation of the same draft
   coalesces.
2. **D10's reach.** Every host-mediated canonical write, whatever the actor; a person may
   acknowledge or override a proposal, but target conflicts and invalid candidates still refuse;
   hooks assist cooperating agents and cannot police arbitrary programs. Outside writes are
   detected, not prevented.
3. **The save log (D13).** Kept as above: local and observational.
4. **Defaults.** Created at first setup; later distinguished and reported, never silently
   recreated or rewritten.

## Open questions (the owner's)

1. **Caller identity for agents:** how the host trusts a declared model id. Now load-bearing for
   D10 and D12.

---
name: acf
description: Use when working in a PatchWork Work Space as its AI — creating, reading or querying ACF files, reading the code facts, or touching code or an ACF that a person may have pending influence proposals on. How the IDE is meant to be used, what ACFs are for, and how to read, answer and realize a person's influence edits (ADR 0022) before writing.
---

# ACFs and the AI-first IDE

## Navigate with PatchWork first

The Work Space ACF already says how the repository fits together. Query it before reading across
files, through the `patchwork` MCP server's tools or `patchwork call`; grep is the fallback.

| You need | Use |
|---|---|
| What Systems exist, and how they are placed | `acf:find`, `architecture:systems` |
| What a block is, what links to it | `acf:get`, `acf:links`, `acf:walk` |
| What may cross between two Systems | `architecture:crossings`, then `acf:get` on the Stitch |
| What a name is | `patchwork:entities` with `name`: identity, root and owner |
| What refers to it | `patchwork:references` with `name` or `to`: `rows` are proven, `possible` only spell it |
| What can reach it | `reach=<its owner>` on `patchwork:references` or `patchwork:search`: Stitch level |
| Where text is written | `patchwork:grep`, exact or `regex`, by `system` or `reach` when you can; `patchwork:search` for words and file names |
| What a place is part of | `patchwork:trail` with `at` from a hit: bottom block up to the root, with notes and tags |
| Where am I, what can I do here | `patchwork:context` |
| Everything about a System, file or symbol | `architecture:context` |
| What's left, and on which Systems | `acf:tags`, then `architecture:status` |
| What a person has pending on a file or block | `influence:list`, `influence:get` |
| What a change would break | `patchwork impact` |
| Whether a repeat task already exists as a script | `patchwork:scripts`, then `patchwork:script_preview` |
| Whether a System can be isolated, and how far | `island:plan`, then `island:run` and `island:status` |

You have questions, not commands: ask the database until you can walk it yourself
([ai-traversal-and-query](../../../docs/design/ai-traversal-and-query.md)). Start from the System, not
the text. Find the name, read its owner, bound the question with `reach`, and only then search. Each
answer gives identities and `ask`, the next questions as exact calls, and offers only what the database
can answer. `architecture:context` on a System is the map: claimed paths, Endpoints, Stitches,
specs and to-dos. With that, walk the ACF and read files directly.

If you know nothing yet, grep is fine: `patchwork:grep` needs no context. Then walk up from the hit with
`patchwork:trail` to learn which Systems it sits in and what's been noted there. Text answers "where is
this written?", not what calls it.

Read `answer` before the rows: `found`, `ambiguous` (several things have that name), `incomplete`
(something it couldn't see may belong in the answer) or `empty`. `resolution` says which reference
kinds were resolved at all. Empty results over incomplete coverage are not evidence of absence: every
fact page names its coverage and unknowns. A failure has a stable `code`, and `recovery` and `allowed`
say what to do instead.

Work in this order ([agent-workflow](../../../docs/contracts/agent-workflow.md)): **orient, locate,
understand, plan, execute, verify, hand off.**

PatchWork is an AI-first IDE: a semantic code database you query, with ACF files as its visual
and editable form ([vision](../../../docs/vision.md)). People steer you less by chat than by
**editing what they look at**; those edits reach you as **influence proposals**.

## Repeat tasks and isolation

**A task you'd repeat is a script.** Look first (`patchwork:scripts`: many exist). Otherwise write one
(`docs/contracts/patchscript.md`), `patchwork:script_validate` it, `patchwork:script_preview` it, and
only then `patchwork:script_run` with `apply`, on documents still at the bases the preview named.

**An island is a boundary check, not a sandbox.** `island:plan` first: E1 needs one owned crate in the
home root, and its `staysReal` says what the result can't show. `stub` panics when reached and
returns nothing; read `stubHits` and `stubFailures`, since a clean exit can mean tests stopped at a
stub. Report it as advisory.

## Specs, to-dos and tags

Docs are the source of truth. The ACF says where each System stands against them.

- **Tags are this repository's own.** Never assume one: read `acf:tags`, then query by key (a name can
  mean two tags in two roots). A tag with a `lifecycle` role changes checks, so a person's use of it
  is held as a proposal.
- **`architecture:status` keeps separate answers.** `document` says a section still reads
  as reviewed. `locator` says evidence still resolves. `conformance` is a cited assessment. None
  implies another: `unchanged` doesn't mean the code meets it.
- **When a change closes a to-do, close it in the same change:** `acf:note --arg block=<sys> --arg
  kind=architecture.todo --arg slug=<slug> --arg remove=true --arg resolution=fixed --arg
  evidence=<commit>`. That leaves a receipt; the block goes.
- **When you leave a gap, add one.** A `draft` is unverified, with `next` saying what would verify it;
  `current` is confirmed.
- **Hand off through these,** with assessments and the save log, and nothing else: no free-text file.

## ACF files

- An **ACF** is a binary document of typed blocks (`docs/contracts/block-model.md`,
  `docs/contracts/acf-encoding.md`). It is never a JSON file: JSON is import and export only
  (`acf:pull`, `acf:push`, `acf:convert`, block input to `acf:set`). It is one format for any abstraction: an architecture, a domain model, a deployment, a plan. Block
  types come from plugins' packs; never invent a type in code (hard rule 2).
- A Work Space has exactly **one dedicated ACF** (`acf` in `patchwork.workspace.json`, usually
  `architecture/workspace.acf`): its architecture, mapped onto its code (Systems claim files,
  Stitches declare crossings). Every other ACF is the user's, for whatever they model.
- It also has an **edits ACF** (`edits`, `architecture/workspace.edits.acf`): pending proposals.
  It is never a claims file; never mount it, link into it, or edit it with `acf:set` — use the
  `influence:*` functions.
- A new Work Space: `patchwork workspace --init [--name]` (or `patchwork:workspace_create`).

## Reading

- ACF: `acf:info`, `acf:get` (a block and what links to it), `acf:find`, `acf:walk`, `acf:links`,
  `acf:pull` — bounded, read-only (`patchwork call acf:get --arg file=… --arg key=…`).
- Code facts (ADR 0021): `patchwork:facts`, then `patchwork:entities`, `patchwork:references`,
  `patchwork:units` with filters (`path`, `file`, `lines`, `kind`, `crate`, `to`), following each
  page's `next` cursor. Every page names its generation, coverage and unknowns: an empty answer
  over incomplete coverage is not evidence of absence.
- All of these are MCP tools too (`patchwork mcp`: read tools, plus `influence:propose`,
  `influence:comment` and `influence:decide`, which write only intent, by default;
  `--capabilities` adds `edit` and `execute`).

## Influence proposals: check before you write

When the person saves with influence editing on, the file is **not** written: their change is a
**proposal** — code (real or pseudo-code), an ACF change (a new System, a re-parented block), a
block-type change. It is theirs to apply; your part is to read it, answer it and decide on it.

1. **Before touching a file or an ACF block, list what is pending there:**
   `patchwork call influence:list --arg file=<root:path>` (or `lifecycle=pending`), and
   `influence:get --arg id=<id>` for its revisions, events and anchor. `influence:check` shows
   what applying it would do (for an ACF, the code-mapping report and its `digest`). To follow
   new edits, keep the `changes.next` cursor of `influence:list --arg since=` and pass it back.
2. **Decide, and record it:** `influence:decide --arg id=… --arg revision=<current> --arg
   decision=accept|decline --arg text=<why>`, or `influence:comment` to answer or ask. A declined
   proposal is kept, never dropped. Decide on the proposal's **current revision** (the one you
   read); a new revision needs a new decision.
3. **Write naming what you considered:** a write over a region a pending proposal anchors is
   refused (`influence.unconsidered`) unless it names it with the decision you recorded:
   `acf:set … --arg considered=<id>@<revision>:accept|decline` (code saves through PatchWork take
   the same list). A write's result notes pending proposals that no longer locate: reattach or
   ask about them.
4. **If the edits ACF is missing** (`influence.unavailable`), stop and tell the person: nothing
   can be checked, so nothing is written; `influence:init` recreates an empty one only on their
   say.
5. **Pseudo-code is an instruction, never applied as is.** Realize it as a code proposal of
   your own: `influence:propose --arg file=… --arg lines=a-b --arg text=<code> --arg
   realizes=<pseudo id>`; the person applies yours.
6. **Never apply for the person.** `influence:apply` needs a person's approval (their caller
   identity); an agent applies only with a live grant a person issued (`influence:delegate`, `PW_DELEGATION_TOKEN`).

If you edit files with your own tools (not through PatchWork), the Work Space's pre-tool hook
(`patchwork influence-hook`, below) stops a write to a file with undecided proposals and lists
them: decide on them, then write. It fails closed when the edits ACF cannot be read. It sees
file-writing tools only, **not shell commands**: never write a file from the shell (`sed -i`,
redirection, scripts) without checking `influence:list` for it first.

```json
{ "hooks": { "PreToolUse": [ { "matcher": "Edit|Write|MultiEdit|NotebookEdit",
  "hooks": [ { "type": "command", "command": "patchwork influence-hook" } ] } ] } }
```

## Waiting for Ready

A person's Ready button sends their finished edits for review (ADR 0023 decision 9). It's a durable request, so nothing is
lost if no session is listening, and a session that starts later finds it. Nothing tells you unless you look, because
an MCP notification doesn't start a turn:

- **Now:** `patchwork call influence:wait --arg seconds=0` gives any request waiting. `influence:list` shows each one's
  `reviews` state.
- **While the person works:** in Claude Code, run a `Monitor` over a loop that prints only when something arrives, so
  their click starts your turn:

  ```bash
  while :; do
    r=$(patchwork call influence:wait --arg seconds=600) || { echo "influence:wait failed"; break; }
    case "$r" in *'"timedOut":false'*) echo "$r"; break ;; esac
  done
  ```

  Without `since`, each call finds what's waiting, and a request someone took is left out, so this is safe to restart.
  Scope it with `--arg file=<root:path>` or `--arg system=<id>`; `--arg kinds=proposal.saved,proposal.revised` watches
  saves instead.
- **When one arrives:**
  1. `influence:take --arg request=<id>`. If it's refused (`influence.request-taken`), another session has it: stop.
  2. Read its note and each proposal in `covers` (`proposal@revision`) with `influence:get`.
  3. Answer on the proposals, as in *Influence proposals*: `influence:comment`, or `influence:decide`. Only the person
     Applies.
  4. `influence:answer --arg request=<id> --arg text=<short summary>`, which they see on the button.
- A request with no `covers` is just their note: answer it the way they'd want, then `influence:answer`.
- You can't send a request (`influence.request-person`): only a person at the desktop does.

## Showing a person something

When you want someone to look at a System, a group or any block, show them instead of describing where it is:

```bash
patchwork call patchwork:show --arg file=architecture/workspace.acf --arg select=sys.index.rust --arg 'note=Review this: it moved' --arg 'marks=[{"id":"sys.index.rust","badge":"Review","tone":"note","halo":true}]'
```

It opens the ACF in their running window at the block's level, selects it, marks it, says your note in the status bar and
brings the window forward. It answers once the window took it. `window.none` means no window is open on this Work Space
(your marks are still written), so tell them in words as well. Use your own `layer` for marks, since writing one replaces
it. Don't pull someone's window around while they're working unless they asked, or you've something they need to see now.

## Who you are

`PW_CALLER` is your stable agent identity (the client files set it): it owns your proposals across
restarts and windows, and your comments and decisions are attributed to it. `PW_SESSION` and
`PW_MODEL` say which window and model, as metadata. A person is `user:<name>`; never declare
yourself a person, and `patchwork mcp` refuses to. Each event records how its author was established:
a declared name is `declared`, and only a person's live grant lets an agent Apply.

## What lands directly

Some edits are context, not structure: block types and reference links declared `"edit":
"direct"` in their block type pack are written at once even in influence mode. Notes (Summary,
Intent, Reason) are `acf:note --arg block=<key> --arg kind=summary --arg text=…`; the host stamps
their author and times. Tags are `core.tag` blocks applied with `acf:tag --arg block=… --arg
tag=<key>`, and `acf:find --arg tag=deprecated` finds what carries one. Everything else a person
does in the UI is a proposal for you to read.

## Reading what happened to a proposal

`influence:list` and `influence:get` give an anchor's assessment. `diverged` means something
outside PatchWork wrote the file: read it again before answering (`was` says where the anchor
stands now). A `pack` proposal changes a plugin's block type pack; an ACF proposal using its types
names it in `depends`, and Apply waits for it.

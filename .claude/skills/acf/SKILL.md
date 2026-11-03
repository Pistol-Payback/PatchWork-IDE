---
name: acf
description: Use when working in a PatchWork Work Space as its AI — creating, reading or querying ACF files, reading the code facts, or touching code or an ACF that a person may have pending influence proposals on. How the IDE is meant to be used, what ACFs are for, and how to read, answer and realize a person's influence edits (ADR 0022) before writing.
---

# ACFs and the AI-first IDE

PatchWork is an AI-first IDE: a semantic code database you query, with ACF files as its visual
and editable form ([vision](../../../docs/vision.md)). People steer you less by chat than by
**editing what they look at**; those edits reach you as **influence proposals**.

## ACF files

- An **ACF** is a document of typed blocks (`docs/contracts/block-model.md`). Like JSON, it is
  one format for any abstraction: an architecture, a domain model, a deployment, a plan. Block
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
- All of these are MCP tools too (`patchwork mcp`, read tools by default; `--writes` adds the
  rest).

## Influence proposals: check before you write

When the person saves with influence editing on, the file is **not** written: their change is a
**proposal** — code (real or pseudo-code), an ACF change (a new System, a re-parented block), a
block-type change. It is theirs to apply; your part is to read it, answer it and decide on it.

1. **Before touching a file or an ACF block, list what is pending there:**
   `patchwork call influence:list --arg file=<root:path>` (or `lifecycle=pending`), and
   `influence:get --arg id=<id>` for its revisions, events and anchor. `influence:check` shows
   what applying it would do (for an ACF, the code-mapping problems and the report's `digest`).
2. **Decide, and record it:** `influence:decide --arg id=… --arg decision=accept|decline --arg
   text=<why>`, or `influence:comment` to answer or ask. A declined proposal is kept, never
   dropped. Decide on the proposal's **current revision**; a new revision needs a new decision.
3. **Write naming what you considered:** a write over a region a pending proposal anchors is
   refused (`influence.unconsidered`) unless it names it: `acf:set … --arg
   considered=<id>@<revision>:<decision>` (code saves through PatchWork take the same list).
4. **Pseudo-code is an instruction, never applied as is.** Realize it as a code proposal of
   your own: `influence:propose --arg file=… --arg lines=a-b --arg text=<code> --arg
   realizes=<pseudo id>`; the person applies yours.
5. **Never apply for the person.** `influence:apply` needs a person's approval (their caller
   identity); an agent applies only when explicitly delegated (`PW_INFLUENCE_DELEGATE=1`).

If you edit files with your own tools (not through PatchWork), the Work Space's pre-tool hook
(`patchwork influence-hook`, below) stops a write to a file with undecided proposals and lists
them: decide on them, then write.

```json
{ "hooks": { "PreToolUse": [ { "matcher": "Edit|Write|MultiEdit|NotebookEdit",
  "hooks": [ { "type": "command", "command": "patchwork influence-hook" } ] } ] } }
```

## Who you are

Declare yourself: `PW_CALLER=<model id>` (for example `claude-opus-5-5`) in the environment of
every `patchwork` you run, so your comments and decisions are attributed. A person is
`user:<name>`; never declare yourself a person.

## What lands directly

Some edits are context, not structure: block types and reference links declared `"edit":
"direct"` in their pack (notes such as Summary, Intent and Reason; tags) are written at once
even in influence mode, with their author and time. Everything else a person does in the UI is a
proposal for you to read.

---
name: acf-authoring
description: Use when creating the first ACF for a project, or when a Work Space's ACF is empty or too thin to answer questions — choosing Systems, claiming code, declaring Stitches and adding intent until `patchwork check` passes and the ACF is useful.
---

# Creating a useful ACF

An ACF is a map you can query. It's useful when an agent or a person can ask "what owns this, what does it talk to, what's
left?" and get an answer without reading the repository.

**Author only what the code can't say.** PatchWork derives functions, types and calls from the code, so never add a block for
a file or a function. You write the intent:

| You author | What it says |
|---|---|
| **System** | A boundary people reason about: a crate, service or package, and the code it claims |
| **Stitch** | Two Systems are allowed to talk |
| **Endpoint** | The function or API a Stitch goes through |
| **Notes** | Why it exists, which spec governs it, what's left |

`patchwork check` compares this with the code and tells you what's wrong. Most of this skill is letting it.

Set up first: the Work Space exists and its plugins load (`patchwork-setup`). Run everything from the Work Space's folder, with
the PatchWork folder on `PATH`. The examples are bash, apart from the web starter. In PowerShell, quote `'@draft.json'`.

## What a language gets

```bash
patchwork packs
```

| Project | Route | You get |
|---|---|---|
| Rust | By hand, below | Claims, code facts, calls checked against Stitches, impact, islands |
| Web: TypeScript, Svelte, SQL, Postgres | The starter, next section | The same facts, and a draft map |
| Any other language | By hand, below | Claims and text search only: **no** code facts, so `check` can't see calls and Stitches aren't checked against the code |

With no pack, keep the ACF to Systems, their claims, notes and the Stitches you know of, and say so in your report. A green
`check` there means claims are valid, not that the architecture is right.

## A web stack: use the starter

Don't hand-write this one. In PowerShell:

```powershell
& C:\PatchWork\plugins\patchwork-web\starter\new-stack.ps1 -Folder C:\Work\Stack -Repos C:\Work\app,C:\Work\api -Patchwork C:\PatchWork\patchwork.exe
```

It makes a Work Space beside the repositories, guesses `stack.config.json` and maps it. Correct the tiers and connections in
that file, then map again:

```powershell
& C:\PatchWork\plugins\patchwork-web\starter\map-stack.ps1 -Folder C:\Work\Stack -Patchwork C:\PatchWork\patchwork.exe
```

**Mapping replaces the ACF,** so fix the config rather than the blocks, and add your notes once the map has settled. The
person must have run `patchwork plugins allow patchwork-web`. The config's format is in `plugins/patchwork-web/README.md`.
Then skip to *Add the intent*.

## By hand

### 1. Find the boundaries

Read what the build already knows, then read the manifests and top-level folders:

```bash
patchwork call patchwork:units
```

Choose Systems people would name in a conversation. A crate, service or deployable is usually one, and a folder usually isn't.
Start with 3 to 12 under one root. A few Systems that are right beat many that are guesses, and you can split one later. Ask the
person if the boundaries aren't clear from the code.

### 2. Write the draft

Blocks go in as JSON with `id`, `type`, `name`, `fields` and `links`. **Every link is a list,** even one that holds a single id.

```json
[
  { "id": "sys.demo", "type": "architecture.system", "name": "Demo",
    "fields": { "kind": "abstract" }, "links": { "subsystems": ["sys.core", "sys.app"] } },
  { "id": "sys.core", "type": "architecture.system", "name": "Core",
    "fields": { "kind": "crate", "paths": ["crates/core/**"] }, "links": { "owner": ["sys.demo"] } },
  { "id": "sys.app", "type": "architecture.system", "name": "App",
    "fields": { "kind": "crate", "paths": ["crates/app/**"] }, "links": { "owner": ["sys.demo"] } }
]
```

```bash
patchwork acf set --root sys.demo @draft.json
```

`--root` names the top block, the one nothing else places. Delete the draft file once it's in: the ACF holds it now.

- **`paths`** are globs of the code a System claims. It's the most useful field in the file.
- **`subsystems` places, `owner` owns.** Placement is where it shows in the tree. Ownership is what it belongs to, and it's what
  isolation follows. A child System needs both, and `check` reports `island.owner-missing` without an owner.
- **`kind`** is `crate`, `service`, `module`, `package`, or `abstract` for one that claims no code.
- **Ids:** `sys.core`, `ep.core.add` and `stitch.core.add.app`: the Stitch names the System that owns the Endpoint, what it does
  and the caller.

### 3. Let `check` lead

```bash
patchwork check
```

Exit 0 is valid, and exit 1 lists `data.violations`. Fix them and run it again. **Fix the ACF, never the rule.**

| Rule | Fix |
|---|---|
| `stitch.crossing-declared` | One System calls another with no Stitch. Add the Stitch and Endpoint below |
| `island.owner-missing` | Add `owner` to the child System |
| `external.mapped` | A package from outside the Work Space. Add it to an external System's `packages` |
| `external.crossing-declared` | A System uses that external System. Add a Stitch to it |

Also read `data.code`: `unowned` is source files no System claims, and `emptyGlobs` is claims that match nothing. Both should
come down to nothing. `unclaimedSystems` is fine for an `abstract` root.

### 4. Declare what crosses

One Stitch for each pair of Systems, with `systems` as `[caller, owner]`. A Stitch needs at least one Endpoint, and the Endpoint
belongs to the System whose code defines it. `symbol` comes from the `check` message or `patchwork:entities`. List the Stitch
under both Systems. **`acf set` replaces a block,** so send each System whole, with its fields and existing links.

```json
[
  { "id": "ep.core.add", "type": "architecture.endpoint", "name": "add", "fields": { "symbol": "demo_core::add" } },
  { "id": "stitch.core.add.app", "type": "architecture.stitch", "name": "App uses Core",
    "links": { "systems": ["sys.app", "sys.core"], "endpoints": ["ep.core.add"] } },
  { "id": "sys.core", "type": "architecture.system", "name": "Core",
    "fields": { "kind": "crate", "paths": ["crates/core/**"] },
    "links": { "owner": ["sys.demo"], "endpoints": ["ep.core.add"], "stitches": ["stitch.core.add.app"] } },
  { "id": "sys.app", "type": "architecture.system", "name": "App",
    "fields": { "kind": "crate", "paths": ["crates/app/**"] },
    "links": { "owner": ["sys.demo"], "stitches": ["stitch.core.add.app"] } }
]
```

Third-party packages go in one external System, and you split one out only when people need to reason about it. An external
System's Endpoint uses a claimed crate path as its `symbol`:

```json
[
  { "id": "sys.external", "type": "architecture.system", "name": "External",
    "fields": { "kind": "external", "packages": ["cargo:itoa"] },
    "links": { "owner": ["sys.demo"], "endpoints": ["ep.external.itoa"], "stitches": ["stitch.external.itoa.app"] } },
  { "id": "ep.external.itoa", "type": "architecture.endpoint", "name": "itoa", "fields": { "symbol": "itoa" } },
  { "id": "stitch.external.itoa.app", "type": "architecture.stitch", "name": "App uses External",
    "links": { "systems": ["sys.app", "sys.external"], "endpoints": ["ep.external.itoa"] } }
]
```

Add `sys.external` to the root's `subsystems`, and the Stitch to the caller's `stitches`.

## Add the intent

This is what makes the map worth reading, and it's what code can't tell anyone. Do it for every top-level System at least.

```bash
patchwork call acf:note --arg file=architecture/workspace.acf --arg block=sys.core --arg kind=summary --arg "text=Pricing rules: every total comes from here."
patchwork call acf:note --arg file=architecture/workspace.acf --arg block=sys.core --arg kind=architecture.todo --arg slug=overflow --arg "text=Decide what add does on overflow" --arg 'fields={"class":"missing"}'
```

`fields` is JSON in a string. In Windows PowerShell 5.1, escape its quotes: `--arg 'fields={\"class\":\"missing\"}'`.

- **Summary:** one or two sentences on why it exists, not a list of what's in it.
- **To-do:** `class` is required: `missing`, `partial`, `diverged`, `stale-doc` or `hardening`. Use `--arg status=draft`, with
  `next` in `fields`, for one you haven't verified.
- **Specs:** a project with design docs links them with an `architecture.spec` note, which needs `doc` in `fields`.
- **Tags** are the repository's own: read `acf:tags` before applying one.

## Check that it's useful

`check` passing means it's valid, not that it's useful. Ask it the questions it exists for:

```bash
patchwork call architecture:context --arg target=sys.core          # the map of one System
patchwork call architecture:crossings --arg file=architecture/workspace.acf
patchwork call patchwork:entities --arg name=add                   # a real name from the code
patchwork impact demo_core::add                                    # with a pack: what it can reach
```

It's done when:

- `patchwork check` exits 0, and `unowned` is 0 or each file left is explained.
- Each top-level System has a summary.
- `patchwork:entities` gives the right `owner` for names you try.
- Every gap you know of is a to-do, not a line in your report.

Have the person open it: `patchwork-desktop <folder>`, then the Concepts rail and `architecture/workspace.acf`. If a window is
open, `patchwork:show` takes them to a block. They'll steer by editing it, and those edits reach you as proposals (`acf`).

Commit `patchwork.workspace.json` and everything in `architecture/`. Leave out `.patchwork/`.

## Rules

- `acf set` and `acf:set` are the only ways in. Never write a `.acf` as text, or keep a JSON one.
- The edits ACF (`workspace.edits.acf`) isn't yours: use the `influence:*` functions.
- Check `influence:list` before changing a block a person may have edits on.
- Report what you couldn't verify. With no pack, or with `incomplete` answers, say so.

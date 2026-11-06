---
name: using-patchwork
description: Use when calling the `patchwork` CLI or its MCP tools — finding the right function, passing arguments, reading the JSON answer and its errors, or running a repeat task as a script. For what to ask in a project, use `acf`.
---

# Using the PatchWork CLI

Everything PatchWork can do is a registered function, from PatchWork or a plugin. The CLI and MCP are two doors to the same
functions, so learn one and you know both.

| | CLI | MCP |
|---|---|---|
| Name | `patchwork call acf:get` | `acf__get` |
| Arguments | `--arg file=x.acf --arg key=sys.app` | `{ "file": "x.acf", "key": "sys.app" }` |
| JSON arguments | `--args '{"max": 5}'` | The same object |
| A specific version | `acf:get@2` | The newest only |

## Find the function

Don't guess at names. Ask:

```bash
patchwork functions                    # every function: plugin, parameters, return value, effects
patchwork blocks                       # every block type
patchwork blocks architecture.system   # one type's fields and links
patchwork <command> --help             # a command's flags
```

Start a session with `patchwork:context`: the Work Space, its roots, packs, health and what to ask next.

A function's `effects` says what it can do, and MCP serves it only if the server has the capability:

| Effect | Means | Needs |
|---|---|---|
| `read`, `derive` | Reads, or writes only local derived data | Default |
| `intent` | Records what you want: proposals, comments, decisions | Default |
| `write` | Changes a canonical document | `edit` |
| `execute` | Runs programs, builds, tests or settings | `execute` |

## Read the answer

Every command prints one JSON envelope on stdout, and logs go to stderr. The exceptions are `patchwork mcp` and
`patchwork influence-hook`, which speak their own protocols.

```json
{ "status": "ok", "patchwork": "0.1.0", "data": { "function": "acf:info", "result": {} } }
```

| Exit | `status` | Means |
|---|---|---|
| 0 | `ok` | It worked, and found nothing wrong |
| 1 | `violations` | It ran and found problems: read `data.violations`, each with a `rule`, `subject` and `message` |
| 2 | `error` | It couldn't run: read `data.code`, `data.message`, and any `recovery` or `allowed` |

An error tells you what to do. `argument.unknown` lists the `allowed` names, so use them rather than guessing again.

Query answers have more to read, in this order:

1. **`answer`:** `found`, `ambiguous`, `incomplete` or `empty`.
2. **`unknowns`, `coverage`, `truncated`:** what it couldn't see. Empty over incomplete coverage isn't evidence of absence.
3. **`rows`:** proven results. `possible` only matches on spelling.
4. **`ask`:** the next questions, as exact calls. Follow them.
5. **`next`:** the cursor for the next page.

## Things that trip people up

- **`file` is relative to your current folder,** not the Work Space. Most `acf:*` and `architecture:*` functions need it, as in
  `--arg file=architecture/workspace.acf`. Run from the Work Space's folder.
- **ACF writes are refused when invalid,** so a failed `acf set` changed nothing.
- **Never edit an ACF as text.** It's binary, and JSON is import and export only: `acf:pull`, `acf:push`, `acf:convert`.
- **A list is `a,b`** with `--arg`. Use `--args` for JSON arguments, but check the parameter's type in `patchwork functions`:
  some take JSON inside a string.
- **Windows PowerShell 5.1 strips `"` from arguments,** so `--args '{"max": 5}'` fails there. Write `\"` for each quote.

## Repeat tasks are scripts

A task you'd run twice should be a PatchScript. Look first, then validate and preview before you apply:

```bash
patchwork call patchwork:scripts
patchwork call patchwork:script_validate --arg script=<id>
patchwork call patchwork:script_preview --arg script=<id> --arg files=architecture/workspace.acf
patchwork call patchwork:script_run --arg script=<id> --arg files=architecture/workspace.acf --arg apply=true
```

The language is in `docs/contracts/patchscript.md`. The CLI is for single calls.

## More

The full command table is `docs/contracts/cli.md`, in the PatchWork folder.

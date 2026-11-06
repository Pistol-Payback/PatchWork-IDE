# Agent sessions, the AI console and the bot manager (design, proposed 2026-11-04)

Status: **proposed**. Nothing here is built. It refines ADR 0028 decisions 21 to 24 (registered sessions and their
scopes) and the [console contract](../contracts/console.md).

The owner's intent: always know what each AI is doing and touching, and with what permission; see every command any AI
ran; measure how effective AI is with PatchWork's tools; and run those AIs from inside the IDE.

## What exists

| Need | Already there | Missing |
|---|---|---|
| Who's calling | `PW_CALLER`, `PW_CALLER_TOKEN` and trust levels (`established`, `delegated`, `declared`, `unknown`) in `pw_host::influence` | A context window's id, its model, a record of the session |
| What was called | Every function goes through `Host::call`, whether from the CLI, MCP or a script | A record of those calls: nothing keeps them |
| What processes ran | Console sessions in `.patchwork/console/<id>/` (K1), read by agents | Which AI started one |
| What an AI does outside PatchWork | `influence-hook`, a harness `PreToolUse` hook | It only checks proposals, and records nothing |
| Panels and drawing | The bottom panel, the panel API, the canvas protocol | An AI tab, a right-lane manager |
| Permission | ADR 0028's three scopes, designed | Everything: it's step 4 of its order |

## The workflow: everything goes through PatchWork

An agent does its work through PatchWork's registered functions (owner, 2026-11-04), by MCP or the CLI, which are the same
functions. It asks PatchWork for a document, edits it, and saves it back through PatchWork. It runs builds and tests through
the console manager. So what an agent reads, changes and runs is tracked at the source, and none of it has to be inferred.

| The agent wants to | Instead of | It calls | Exists? |
|---|---|---|---|
| Read a file | its own `Read` | `files:read` (`file`, `lines`, returns `base`) | New, over `pw_store::files::read_file` |
| Change part of a file | its own `Edit` | `files:edit` (`file`, `base`, `old`, `new`) | New |
| Write a whole file | its own `Write` | `files:write` (`file`, `base`, `text`) | New, over `write_file` |
| Search | `grep` | `patchwork:search`, `patchwork:grep` | Yes |
| Run a build or test | its own shell | `console:run` (`line`, `cwd`, `wait`), then `console:read` | `console:read` and `follow`, yes. `console:run` is new |
| Change an ACF | a text edit | `acf:set`, `acf:note` | Yes |

- **`files:*` keep the rule `write_file` has now:** a save names the `base` it read, and it's refused if the file changed since,
  under the same lock ACF saves use. Two agents can't silently overwrite each other.
- **`files:edit` and ranged reads aren't optional.** Reading and rewriting a whole file for each small change would cost an
  agent far more context than its own tools do, and agents would route around that.
- **A save records who, what and why:** the agent, the file, the before and after fingerprints, and the lines changed. It goes
  through scopes when they're enforced, and it respects pending proposals as `influence-hook` does today.
- **`console:run` output is bounded and readable later,** so a long build is started, then followed with the `console:*` reads.
- **A shell command can change files too.** `console:run` compares each root's `git status` before and after, and records what a
  command changed against the agent that ran it, so `sed -i` doesn't become a blind spot.
- **MCP is the normal route, and the CLI is its equal.** An MCP server stays running, while each CLI call loads the plugins again,
  so the CLI's cost per call should be measured before it's the recommended path for high-volume reads.
- **An MCP client needs `--capabilities`.** The default server reads only, so edit and execute are granted in its configuration.

### Three layers keep an agent on it

This workflow makes "always know what an AI is touching" true for an agent that follows it. Nothing in the workflow alone makes
an agent follow it, because a harness keeps its own tools. So there are three layers (owner, 2026-11-04), each catching what the
one before it missed. No layer is relied on alone.

| Layer | What it does | Strength | What gets past it |
|---|---|---|---|
| **1. Hooks** | A harness hook sees its own tools before and after they run. It reports them, and can turn one away with the PatchWork call to use instead | Soft | A harness with no hooks, a hook that's disabled, a child process |
| **2. CLI and MCP** | **Guidance:** skills and RAG make PatchWork the obvious route. **Enforcement:** `Host::call` refuses what a session's scopes don't allow | Guidance is advice. Scopes are firm on this route | Guidance can be ignored or lost to compaction. Scopes only cover calls that come through PatchWork |
| **3. Sandbox** | The agent and its child processes are confined to a tree, or get no shell and only scoped calls (ADR 0028 decision 24) | Hard | Nothing the sandbox allows it to reach. Not built |

**Layer 1, hooks.** A `PreToolUse` hook extends what `influence-hook` already does: it turns away a native `Read`, `Edit`, `Write`
or shell call and names the PatchWork call to use. A `PostToolUse` hook reports what ran anyway. This is soft, as ADR 0026's
whitelist is. Refusals are off by default until `files:*` and `console:run` have proven themselves, since an agent with no
working route would just stop.

**Layer 2, the CLI and MCP.** Two different things share this layer, and they aren't to be confused.

- **Skills and RAG guide.** Skills teach the workflow. RAG brings the right knowledge in at the moment it's needed, so an agent
  gets what it wanted from PatchWork faster than by searching itself: `patchwork:context` at the start, `ask` on each answer as
  the next exact call ([queries are questions](ai-traversal-and-query.md)), and the System, specs and to-dos for a file with
  `files:read`. A refusal from layer 1 is also a moment to teach, so it carries the skill to read. Guidance fails quietly, so
  it's measured, never assumed: the bypass rate is its score.
- **Scopes enforce.** `Host::call` is one chokepoint, so a call beyond a session's read, write or execute scope is refused there,
  whichever surface it came from. This needs ADR 0028 step 4, and an identity a session can't simply declare.

**Layer 3, the sandbox.** Only this makes the other two unnecessary to trust: what's out of reach can't be touched. It's the
only layer that can honestly be called isolation, and it's ADR 0028 step 5. An agent with no shell depends entirely on `files:*`
and `console:run`, so those have to be good before this can be turned on.

**What a row's source says.** Every surface shows how a row was seen, since it's only as good as the layer that saw it:
`called` (through `Host::call`), `reported` (by a hook) or `confined` (inside a sandbox, where the record is complete).

These records are observations, never proof of what an agent didn't do. Outside a sandbox, no surface may say "touched nothing".
It says "nothing reported".

## 1. Registering with the Work Space

**An agent session** is one context window working in a Work Space.

```json
{
  "id": "agent:claude-code:7f3a…",
  "harness": "claude-code",
  "harnessSession": "7f3a…",
  "name": "Pick Stitch tests from an impact report",
  "model": "claude-opus-5-5",
  "caller": "claude-code",
  "trust": "declared",
  "parent": null,
  "cwd": "PatchWork/.claude/worktrees/test-selection",
  "branch": "claude/test-selection",
  "startedAt": 1793839252569,
  "lastSeenAt": 1793839298120,
  "state": "active",
  "scopes": { "read": "all", "write": "all", "execute": "all", "enforced": false }
}
```

- **The id comes from the harness,** so it's the same window across restarts of a CLI or MCP server. `agents:register` makes
  or refreshes the record. A `SessionStart` hook calls it and sets `PW_AGENT` for the session.
- **`parent`** links a subagent or a started session to its owner, which is what makes a tree in the bot manager.
- **`trust` is the existing ladder.** A model name or a window id is what the agent declares, shown as declared. Only the
  desktop starting a harness makes one `established`.
- **`scopes` are shown before they're enforced.** Until ADR 0028 step 4, `enforced` is false and the panel says so.
- **Stored** in `.patchwork/agents/<id>.json` at the Work Space root, one small file per session, so this needs no
  resident service. The service takes it over when it exists, as ADR 0028 decision 19 says.

## 2. The call log and the AI console

`Host::call` appends one line per call to `.patchwork/agents/<id>/calls.jsonl`:

```json
{ "at": 1793839298120, "agent": "agent:claude-code:7f3a…", "surface": "mcp", "function": "patchwork:entities",
  "version": 1, "args": { "name": "plan" }, "status": "failed", "failure": "symbol.unknown", "ms": 41,
  "resultBytes": 212, "truncated": false, "cwd": "PatchWork", "tier": "called" }
```

- **One record, in one place.** The CLI, MCP and scripts all pass through `Host::call`, so they can't disagree.
- **Arguments are kept, redacted** with the console's redaction. **Results are not:** size and status are enough to measure
  with, and a result can hold anything.
- **Bounded,** as the console is: a cap per session and per Work Space, oldest ended sessions removed, and reads say when
  they were cut.
- **Local.** `.patchwork` is never tracked, so none of this leaves the machine.
- **Reported rows join the same log.** A `PostToolUse` hook adds any native tool use with `"tier": "reported"`, which is how
  an agent stepping off the path shows up.
- **Console sessions gain `agent`,** so a build an AI started links to the window that started it.

**The AI console** is a tab beside the console in the bottom panel: every call from every agent, newest first, following
live. Each row shows time, model, agent, surface, the command, its status and how long it took. Filters cover agent, model,
function and failures only. Selecting a row shows its arguments and failure, and its console session if it started a process.
It's read-only.

## 3. The insights plugin

A plugin, not core: nothing depends on it, so it passes the test ADR 0029 set. It reads through registered functions
(`agents:list`, `agents:calls`) and draws with the canvas protocol, as a render plugin with its own view of the call history.

The questions it answers:

| Question | Measure |
|---|---|
| What's failing? | Failure rate by function and failure code |
| What's used? | Calls by function, by agent and by model |
| Which commands are never used? | Registered functions with no calls: tools nobody finds |
| Do agents recover? | After a failure, does the next call to that function succeed, or does the agent give up? |
| Do the tools get bypassed? | A native read, edit or shell call, especially right after a failed or empty PatchWork call (needs the reported tier) |
| Are answers too big or cut off? | Result size, and how often a read was truncated |
| Is it wasted effort? | The same call repeated with the same arguments |

These are proxies: they show how an agent used a tool, not whether its work was right. The bypass measure is probably the
most useful of them, and it's only as complete as the hook is.

## 4. The bot manager

A panel in the right lane listing every registered context window as a tree, with its state, model, scopes and what it's
holding. Selecting one shows its calls and its consoles, then its chat.

It's built in two stages, because they carry very different risk.

**Stage one: observe.** The list, the consoles and the chat history, read-only. It needs only sections 1 and 2, plus a way
to read a harness's transcript.

**Stage two: drive.** Start a window, send it a message, approve a request and stop it, from the IDE. This is the full
wrapper, an AI front end over the user's existing harnesses.

- **A harness is a plugin.** A `harness` component adapts one tool (`harness-claude-code`, `harness-codex`), so PatchWork stays
  the host and names none of them.
- **It drives each harness through that harness's supported interface,** such as an SDK or app server, and never its private
  transcript files. A format nobody promised to keep is read only as a fallback, and it says so.
- **The harness keeps its own login.** PatchWork never holds a provider credential or a key, and it runs what the user is
  already signed in to.
- **Starting a harness from the desktop is what makes it `established`,** so stage two is also what makes permissions real.

## 5. Setup and skills

Getting an agent onto this workflow is a document and a command, so it's the same for a person and for an AI.

- **`docs/agents/setup.md`** is one page both can read: how to add PatchWork's MCP server to a harness, which capabilities to
  grant, how to install the hooks, and how to check it worked. It's built, ahead of AG1, and only describes what exists, so it
  changes as these steps do. It ships in the portable folder with `START-HERE.md` and the skills that work outside the
  repository ([agent-workflow](../contracts/agent-workflow.md#agent-setup)).
- **`patchwork setup <harness>`** does those steps for a harness: it writes the MCP entry and the hooks, and prints what it
  changed. A harness is known through its plugin once AG5 exists. Until then, Claude Code's is built in.
- **`patchwork doctor`** (or `patchwork:context`) reports whether this session is registered, what it can do and what's missing.

**Skills ship with what they describe.** PatchWork's own skills explain the workflow above, and a plugin can carry its own:

```json
{ "kind": "skills", "id": "skills", "title": "Using the Rust pack", "source": "skills/" }
```

- **A `skills` component is optional.** It's a folder of `SKILL.md` files in the plugin's repository, so a plugin's guidance is
  versioned with the plugin and goes away with it. `context` stays as the files to read to use a plugin.
- **`patchwork:skills` lists and reads them from every loaded plugin,** so any harness can reach them through MCP. Skills are
  plain documents, so they work for a harness that has no skill system.
- **`patchwork setup` can install them** where a harness looks, such as `.claude/skills`, marked as generated so they aren't
  edited by hand.
- **`PatchWork/.codex/skills` becomes the source for PatchWork's own skills.** `acf` and `patchwork-cli` get rewritten around
  this workflow, and `mcp::INSTRUCTIONS` says the same thing in short.

## Order

1. **AG1 Sessions and the call log:** `agents:register`, `agents:list`, `agents:calls`, the `Host::call` record and `PW_AGENT`.
   It needs no service, and it's useful on its own.
2. **AG2 The working surface:** `files:read`, `files:edit`, `files:write`, `console:run`, then `setup.md`, `patchwork setup` and
   the rewritten skills. This is where the workflow starts.
3. **AG3 Plugin skills:** the `skills` component and `patchwork:skills`.
4. **AG4 The AI console tab.**
5. **AG5 The insights plugin.**
6. **AG6 The steering hook,** once AG2 has been used for real and the bypass numbers say where it falls short.
7. **AG7 The bot manager, observing.**
8. **AG8 Harness plugins and the bot manager, driving.** After ADR 0028's service and session grants.

Scopes are ADR 0028 step 4 and the sandbox is step 5, so those parts of layers 2 and 3 arrive with that work. Nothing above
weakens them, and they need a place to show their work.

## To decide

1. **Must an agent register?** Proposed: no. An unregistered caller still works, and is logged as `unknown`, until scopes
   are enforced. Refusing it now would break every session that lacks the hook.
2. **Do agent saves apply directly, or as proposals?** Proposed: directly, with the `base` check, in a tree or a branch the agent
   holds. A person's Save stays an influence proposal (ADR 0022). An agent's edit going through review each time would stop it
   working, and `influence:propose` stays there for an edit that wants review.
3. **Which harnesses first?** Proposed: Claude Code for AG1, since its hooks are already in use here, then Codex.
4. **How long is the log kept?** Proposed: the last 200 sessions, as the console does.
5. **Should reported shell commands be logged in full?** Proposed: yes, redacted, since that's what the bypass measure needs.

## Not decided here

- The canvas view the insights plugin draws, and whether charts need anything the canvas protocol lacks.
- Whether a harness plugin may run with no window open, which waits on ADR 0028's service.
- Sharing any of this between machines: `.patchwork` is local, and Modfolio's Work Space hosting is where that would start.

# Contract: Console and process logs (planned)

Status: **K1 built** (`pw_store::console`, the built-in `console` plugin in `pw_host::console`,
the desktop's jobs recording their sessions); K2–K4 planned (owner, 2026-11-02). Today's console (`pw_ui::console`, the bottom panel)
runs shell lines and context-menu jobs and streams their output, but only the window that ran
them can see it, and only while it is open. This contract makes everything run through PatchWork
transparent to agents.

## Why

An IDE's terminal is usually a black box to the AI working beside the user (VS Code's cannot be
read or followed by an agent). PatchWork owns the processes it starts, so **every process run
through PatchWork — a build, a script, a long-running dev server (Modfolio's Vite server) — is
readable, followable and controllable through the CLI**, by the user's agents, with the same
bounds and envelopes as everything else (rules 6 and 7).

## Model

- A **console session** is one process PatchWork started: a line typed in the console, a
  context-menu job (Rebuild, Launch), a registered function that runs tools. It has an `id`
  (sortable, like run ids), the line or argv, the working folder, the Work Space, the window that
  started it, `pid`, `startedAt`, `state` (`running`, `exited` with code, `stopped`, `failed`),
  `endedAt`, and its output.
- **Output is a log, not a screen.** Each line is recorded with its stream (stdout / stderr), a
  timestamp, a level (`Level::of_output`: error, warning, output) and the session's context. Logs
  are written as they come to the Work Space's `.patchwork/console/<id>/` (`session.json` plus
  `output.log`, JSON lines), so they survive the window, can be read by another process and are
  kept after the process ends.
- **Bounded:** at most 16 MiB and 200,000 lines per session log (oldest dropped, counted), at
  most 200 sessions kept per Work Space (oldest ended ones removed), each line at most 16 KiB;
  every read is bounded and says when it was cut.
- **Secrets stay out.** Output lines are redacted before they are recorded or shown to an agent:
  values of credential-shaped assignments (`*_KEY=`, `*_TOKEN=`, `*_SECRET=`, `password=`,
  bearer tokens, private-key blocks) become `«redacted»`, as credential files are never read
  (`pw_store::search::is_secret`). A session may be marked private by the user: its output is
  shown in their window and not recorded.

## Functions (registered, so the CLI, PatchScript and plugins reach them)

| Function | Effects | Does |
|---|---|---|
| `console:list` | read | Sessions of this Work Space, newest first: id, line, state, pid, times, exit code, line counts by level; filter by state or text |
| `console:read` | read | A session's output: `tail` n lines, or `since` a line number / timestamp (to follow), filtered by stream, level or text; returns lines with numbers, the next `since`, and `truncated` |
| `console:follow` | read | Like `read`, but waits (bounded, at most 60 s) for new lines or the end: an agent follows a dev server without polling tightly |
| `console:run` | write | Run a line in the console of the Work Space's window (or headless, when none is open): returns the session id at once |
| `console:input` | write | Send a line to a running session's stdin (when it was started with input) |
| `console:stop` | write | Stop a running session (its process tree), recorded as `stopped` |

`patchwork call console:read --arg id=… --arg tail=200` is how an agent reads; the same data
backs the desktop console, so the user and the agent see one record.

## Phases

| Phase | Delivers |
|---|---|
| **K1 Logs on disk** ✅ | sessions and output written under `.patchwork/console/` with redaction and bounds; `console:list`, `console:read`, `console:follow` |
| **K2 Control** | `console:run`, `console:stop`, `console:input`; a running window takes requests through its inbox (as tab transfers do), else the CLI runs the session headless and records it the same way |
| **K3 Interactive terminal** | a pseudo-terminal per session (input, Ctrl+C, colours), a Terminal tab beside Console; the log stays the line record |
| **K4 Attribution** | log lines linked to the files and Systems they name (paths, `file:line`), and dev-server errors to the evidence of the Systems they hit |

K1 records the desktop's jobs (typed lines and context-menu actions), and every PatchScript run,
from the desktop or `patchwork:script_run`, with its messages' levels, their source lines and its
outcome (`pw_host::scripts::record_console`); a run's session exits 0 only when it passed. Any other
CLI invocation run outside the console is not recorded until K2. A session whose window died stays `running` until
K2 checks its process.

## Rules (when built)

| Rule | Statement |
|---|---|
| `console.recorded` | Every process PatchWork starts has a session record before it starts, and its end is recorded. |
| `console.redacted` | No recorded or returned line contains a value the redaction rules match. |
| `console.bounded` | Every log and every read stays within its limits and reports what it dropped. |

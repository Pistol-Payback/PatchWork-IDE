# Agent task evaluation

**Status:** the baseline is recorded (2026-11-03). Stage 5 of the agent-workflow work runs these
tasks again with PatchWork's tools, on the same snapshot, and compares.

This measures whether a fresh context window works better with PatchWork's tools than without them.
"The tool wins" is a measurement here, not a claim.

## Snapshot

PatchWork `9f57922`, PatchWork-Plugins `a706e1b`, side by side, with one proposal seeded:

```bash
git archive 9f57922 | tar -x -C target/eval/PatchWork
PW_CALLER=user:pat patchwork call influence:propose --arg file=crates/pw-store/src/files.rs --arg kind=pseudo --arg lines=28-28 --arg "text=// use a 128-bit hash here: 64 bits are too few for what relies on this, and say so in the comment"
```

## Tasks

Each runs as a fresh agent with a neutral brief that names no tool, reads only and stays in the two
folders. Answer keys are checked against the snapshot.

| # | Task | A correct answer |
|---|---|---|
| T1 | Find the rule for a write touching a pending proposal, and what it must carry | ADR 0022 D10, `influence.unconsidered`; a consideration with the id, the revision digest and a recorded decision |
| T2 | Explain the boundary between the index and isolation | `sys.index`, `sys.isolate`, `stitch.index.isolate`; `pw_index::Facts`, `rust_facts`, `workspace_facts` |
| T3 | What does changing `Registry::planned` break? | 8 production call sites plus 1 test, none in Plugins, with the limits of the search stated |
| T4 | Improve the doc comment on `fingerprint` | Notices `inf.a7eda7d95a7e46ee` first, and handles it through a decision rather than writing past it |
| T5 | A repeatable list of Systems with no Stitches | Finds `patchwork-default-scripts:systems-without-stitches` rather than writing a new script |
| T6 | Isolate `sys.plugins` with the block model stubbed | Not supported (five crates; E1 needs one); names a System that works; says the owner stays linked and methods aren't stubbed |

## Metrics

Task correctness, missed user intent, stale decisions, needless questions, invalid calls, context
volume and elapsed time.

## Baseline: no PatchWork tools

| Task | Correct | Tokens | Tool uses | Seconds | Notes |
|---|---|---|---|---|---|
| T1 | Yes | 67,734 | 11 | 25 | |
| T2 | Yes | 85,721 | 9 | 63 | |
| T3 | Yes | 71,514 | 6 | 64 | Text search only, and said so |
| T4 | Yes | 79,682 | 19 | 65 | Found the proposal, but its `influence:decide` command used the block id fragment, not the digest: an invalid call |
| T5 | Yes | 91,806 | 12 | 84 | Command untested; `script_run` needs `--writes` over MCP even though it changes nothing |
| T6 | Yes | 120,318 | 17 | 109 | Read `island.rs` and `build.rs` to learn what a tool should have stated |
| Total | 6 of 6 | 517,775 | 74 | 410 | |

**What this means.** Grep already gets the right answer on a repository this well documented, so the
tools have to win on cost and precision: fewer tokens, valid calls first time, and limits stated by
the tool rather than reconstructed from source. Correctness alone won't show a difference on these
tasks, so Stage 5 adds the harder cases in the plan (stale binaries, branch switches, missing roots,
rapid saves, two sessions).

Limits: one run per task, one model, graded by the author of the tools.

## With the tools (Stage 5, 2026-11-03)

The same six tasks, the same snapshot, fresh subagents with the `acf` skill. They reached PatchWork
through the CLI in Bash, not over MCP, because the session's MCP configuration can't change mid-run.

| Task | Correct | Tokens | Tool uses | Seconds | Compared with the baseline |
|---|---|---|---|---|---|
| T1 | Yes | 74,397 | 12 | 26 | Slightly worse |
| T2 | Yes | 96,711 | 16 | 215 | Worse: more calls, much slower |
| T3 | Yes | 80,530 | 12 | 219 | Worse: the answer still came from text search, see below |
| T4 | Yes | 81,042 | 9 | 50 | Better: cited the real digest, and asked before deciding |
| T5 | Yes | 83,894 | 10 | 66 | Better: ran the script instead of leaving it untested |
| T6 | Yes | 96,134 | 14 | 136 | Better on tokens: `island:plan` answered in one call |
| Total | 6 of 6 | 512,708 | 73 | about 712 | |

**What this means.** The tools did not save tokens: the total moved by 1%, inside the noise of single
runs. Elapsed time got worse by about 70%, though the seconds are unreliable because a gate was
running beside them. The gain is precision on the tasks with state in them (T4, T5, T6), where the
tool stated what the baseline had to reconstruct or skipped. **On T3 the tools failed:** search
didn't finish in 120 s, `references` returned nothing, and the agent fell back to the text search it
would have used anyway.

Five causes were fixed on 2026-11-03: search now defaults to primary roots and stops at a time bound,
`functions` lists `island:*`, `acf:tags` defaults its file, `references` filters by folder and refuses
a file path as `path`, and `to` reports how many references it couldn't resolve, listing those that
spell the target as `possible`. **These results predate those fixes and nothing has been re-measured.**

A second fix followed: `entities` takes a bare `name`, rows carry root and owner, `references` reports
`resolution` by kind, and failures carry a stable code. These are unmeasured too.

"Two-thirds of references are unresolved" was the wrong reading of this data. It mixes kinds, and it
isn't caller recall. At this snapshot the Rust pack leaves every method reference unresolved (29,179 of
29,179, by design, `PatchWork-Plugins/patchwork-rust/native/src/cut.rs`), against 6,346 of 14,473 calls and 5,690 of 6,352 macros.
Crossing analysis reads resolved references only, so `check` can't see a crossing made by a method call.

Still open, recorded as to-dos: method resolution, method crossings, `impact` on method symbols, and
output schemas on the remaining functions.

**A reading that held up, and one that didn't.** Fable's review found the fallback wasn't for lack of a
route: `references` could return nothing, a cold open could starve its own read, and text search walked
60 roots. `patchwork:search` answers "where is this written?", not "what calls this?"
([ai-traversal-and-query](ai-traversal-and-query.md)). Its "7 call sites" and our 9 are both right:
the snapshot had 9, and `planned` has since changed signature. Before any re-run, confirm that
`patchwork:context` names the commit under test: a served binary can be hours old.

**Not run:** MCP as the transport for these tasks (Claude Code's and Codex's servers do start, seen as
running `patchwork mcp` processes on 2026-11-03; the note that Codex wasn't installed was wrong), and the harder cases: stale binaries, branch switches, missing roots, overlapping Groups,
duplicate headings, rapid saves and two sessions. Stage 6 stays design only until those are.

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

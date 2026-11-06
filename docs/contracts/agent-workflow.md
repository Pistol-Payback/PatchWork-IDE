# Contract: Agent workflow

How AI agents (Claude Code, Codex, others) work in this repo. Normative.

## The workflow

A fresh context window can do this work, and each step is backed by tools:

| Step | Required result |
|---|---|
| Orient | Know the Work Space, roots, capabilities and input identities |
| Locate | Resolve a file, symbol or task to Systems; report multiple or missing ownership |
| Understand | Read requirements, boundaries, code facts, open work, pending user intent |
| Plan | Identify affected Systems, intended changes, appropriate verification |
| Execute | Edit normally or through validated PatchScript; keep revision preconditions |
| Verify | Run supported checks and islands; record actual scope and limits |
| Hand off | Open to-dos, assessments and the save log, and nothing else |

The hand-off artifact is exactly those three, so the next window has one place to read and no
free-text file to go stale.

## Supported clients

`patchwork mcp` serves the registered functions over stdio. Client files point at the built
binary (`scripts/check` builds it); they never build, so a missing binary fails at once rather than
stalling the client's `initialize`.

| | Claude Code | Codex |
|---|---|---|
| Configuration | `.mcp.json` | `.codex/config.toml` (`[mcp_servers.patchwork]`) |
| Executable | `${PW_BIN:-target/debug/patchwork}` | `target/debug/patchwork` |
| Work Space | The definition at the Work Space root, found by walking up from the server's cwd (ADR 0028) | The server's cwd; set `PW_WORKSPACE` in the environment |
| Trust | Approved per project on first use; `claude -p` loads without asking | Project config loads only in a trusted project |
| Reads `instructions` | Yes | Yes; the first 512 characters stand alone |
| Pre-tool hook | `PreToolUse` | `PreToolUse` (`Bash`, `apply_patch`, MCP tools); a guardrail, not a boundary |
| Tested | Protocol driven directly; `claude mcp` sees the project server, pending approval; no fresh session yet | Not yet: Codex is not installed here |

**Capabilities.** MCP carries no client-side grant, so a capability is a server-side profile named
in the client's configuration: `patchwork mcp --capabilities navigation,intent` is the default;
`edit` adds canonical documents, `execute` adds builds, launches and settings. **The boundary is the
MCP surface plus the hook, not the agent:** an agent with a shell can still run `patchwork call`.

**Health.** A degraded Work Space still serves, so an agent can read the problems and help repair
them; `initialize`'s instructions lead with what it lacks. A worktree has no sibling repository:
`--root-path <id>=<path>` or `PW_ROOTS` puts a root back.

**Identity.** `PW_CALLER` is the stable agent identity, and owns what it proposes across restarts and
windows. `PW_SESSION` and `PW_MODEL` tell windows apart, as metadata. Never declare a person.

**Hooks** stop a write to a file with undecided proposals and refuse direct edits of ACF files. They
need a built binary that has `influence-hook`. Without one, or with an older one, the hook passes and
says on stderr that nothing was checked: a stale binary must never stop every edit in the repository,
and a clap usage error exits 2, which clients read as a refusal.

**Resident cost.** One server peaks near 150 MB on PatchWork itself, with a cold start of about 3
seconds, 2 of them the first facts open (2026-11-03); its decoded-segment cache is capped at 128 MiB.
Each session runs its own, so budget that per open session.

Neither client documents how a relative `command` resolves: `PW_BIN` is the override for Claude
Code, and an absolute path in user configuration for Codex.

## Before changing code

0. Orient in the Work Space (ADR 0007): `patchwork workspace` lists the project's primary roots
   and the read-only reference roots; `patchwork search <text>` finds paths and lines across all
   of them (`--role primary` for the project only, `--role reference` for prior art).
1. Find the owning System: `patchwork children` → `patchwork children <id>` until the file's
   System is found (match its `paths` field), or read `architecture/workspace.acf`.
2. List its Endpoints and Stitches: `patchwork links <system>` (`endpoints` out; Stitches that
   join it in, through `systems`). A change to an **Endpoint**'s signature or behaviour affects
   every System on the other side of a Stitch that references it — treat it as an API change.
3. Read the contracts on that System/Stitch (`architecture/contracts/`).
4. Once `patchwork impact` exists, run it on the symbol and keep its `unknowns` in mind.

## While changing code

- Changing a boundary (new crate, moved module, new cross-System call) means updating
  `architecture/workspace.acf` in the same change, then `patchwork check`.
- Changing a rule in `docs/contracts/` means updating its Rust mirror and Lean model in the
  same change, or recording the gap in `docs/roadmap.md`.
- New invariants get a Lean statement first when feasible (`skills: lean-proofs`).
- **Reviews are pinned to a commit.** A review brief names the commit it reviews; the
  implementing session does not merge into that branch until the review lands, so the reviewer
  and the author read the same tree.
- **Research documents say what they are.** A research report in `docs/design/` opens with its
  status (research, not authority) and the ADR or contract that adopted or superseded it; the
  contracts and accepted ADRs stay the only authority.
- Greenfield until production (AGENTS rule 10): change formats, file layouts and APIs directly,
  with every caller and data file in the same change; add no compatibility shims, migrations or
  readers for retired forms. Existing ones may be removed when touched.

## Waiting for a person

A person's edits are how they tell you what they want, and the Ready button says when they've finished
(ADR 0023 decision 9). When they ask you to wait for it, follow the `acf` skill's *Waiting for Ready*. Answer a request,
don't race it: `influence:take` it first, comment on the proposals, then `influence:answer`.

## Before finishing

Test what changed and the Stitches it crosses (`patchwork call impact:tests`), with the far side
stubbed. It fails on anything short of a clean pass, and its `result` says which: a failed test, a
reached Endpoint not covered here, or a crossing the ACF doesn't declare, which is an error to fix there.
Once the owner says to commit, run the repository's own gate once, on the final head: `scripts/check.ps1` (Windows) or
`scripts/check.sh` here runs fmt, clippy, cargo tests, `patchwork check`, `lake build` and the Bend
kernels. A change that spans repositories also runs the Work Space gate. Report failures verbatim; do
not weaken a check to make it pass.

## Delegation

- Read-heavy surveys (many files, external repos) → subagent; keep the conclusion.
- Do not hand an agent your hypothesis to confirm; give it the code and the question.

## Agent setup

Skills are for every agent, not one harness, so nothing in a skill may depend on a particular model or tool. They live in
`.codex/skills/<name>/`: `SKILL.md` is the skill, and `agents/openai.yaml` holds its display metadata. A skill a project
outside this repository needs ships in the portable folder (below), so it names docs by path, such as `docs/vision.md`, never
by a relative link, which would break once it's copied.

Claude reads the same directory through an untracked `.claude/skills` junction, listed in `.git/info/exclude`. A fresh clone
must recreate it, or read `.codex/skills/` directly:

```powershell
New-Item -ItemType Junction -Path .claude\skills -Target .codex\skills
Add-Content .git\info\exclude ".claude/skills"
```

**The portable folder.** Rebuild carries everything a new project needs into the installed build, by outputs in the
`patchwork` repository's recipe (`patchwork.workspace.json`): `START-HERE.md` from `docs/agents/`, the whole of `docs/`, and in
`skills/` the skills that work outside this repository. [`docs/agents/setup.md`](../agents/setup.md) is the setup page for
people and AIs. To ship another skill, add an output. The others are about changing PatchWork itself, so they stay here.

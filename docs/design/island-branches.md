# Island branches

**Status: design for [ADR 0026](../decisions/0026-island-branches.md), accepted direction (owner, 2026-11-04). Not built.**
How a branch comes to hold one System and what it needs, with only that System's files open to change.

## The shape

```text
Select a System → plan → create the island → work inside it → land
                  closure    tree + whitelist    locked deps     gate over the Work Space, then merge
```

| | Ordinary branch or worktree | Island branch |
|---|---|---|
| Holds | The whole repository | The selected System and its closure |
| Can change | Anything | Its whitelist |
| Overlap with other work | Found at merge | Reported before work starts |
| Compiles and tests | Yes | Yes, inside the branch |
| Merged by | Merge | Merge, after a gate over the Work Space |

## What's in an island

The selection is one or more Systems. Its closure is everything they depend on to compile and test, from the language
plugin's `closure` (ADR 0020), and it's the **least** closure, with named relations:

- the selected Systems' files
- the Systems they call, and what those call
- test-only dependencies
- manifests, lock files and build inputs
- declared externals, by version, not copied

Inbound callers stay out: they're what landing checks (below).

**The closure crosses repositories.** A System in PatchWork-Plugins depends on PatchWork crates, so its island holds parts of
both, laid out as the Work Space defines them, exactly as a run's capture is. One island has one branch per repository it
writes to, landed together.

**Size is shown first.** A plan lists the files, Systems and repositories it would bring, and what it can't cut (macros,
build scripts, generated code) as unknowns. `sys.core` gives a small island, and `sys.ui` most of the repository.

**Cutting an island down.** Where a closure is too large, a Stitch can be stubbed or blocked with a `testing.stitch-policy`,
so its far side stays out. That's the plan's choice, and it's recorded, because tests then run against a stub.

## The tree and its history

The tree has the closure's files and nothing else. Git and JJ worktrees can't do this: they share the repository's whole
object store, so `git show main:<path>` reads anything, and a sparse checkout hides files only from the disk.

So an island is ADR 0018's Clone materialise step: a new folder and a new history, with `.patchwork/clone.json` giving every
file's origin path and exact identity. It's made through the same capture as a run ([cross-repo-testing](cross-repo-testing.md)),
so sibling paths resolve. It's a branch in how it's used: it names its base, and it merges back.

## The whitelist

`island.json` beside the clone record:

```json
{ "island": "sys.store", "base": { "patchwork": "3f2a…" },
  "writable": ["crates/pw-store/**", "docs/contracts/workspace-store.md"],
  "locked": "everything else in the island" }
```

- **Default:** the selected Systems' claimed paths. Their ACF blocks are writable too, so a boundary change can be recorded.
- **Derived, not hand-kept:** globs come from the Systems' `paths`, so a change to the claim changes the default.
- **New files** inside a writable glob are fine. Elsewhere they're locked.
- **Generated output** (build folders, lock file updates a build makes) isn't an edit.

### Three layers, each stated as what it is

| Layer | What it does | What it stops |
|---|---|---|
| **The edit hook** | The influence hook refuses a write to a locked path, and says how to ask | An agent's edit tools, immediately, with a reason |
| **Read-only files** | Locked files are marked read-only in the tree | Most tools and scripts, including a formatter sweeping too widely |
| **The landing check** | A change outside the whitelist is refused at merge | Anything that got past the first two, whatever wrote it |

The first two are soft: a shell can clear a read-only flag. They protect against mistakes, which is what they're for. The third
always holds, so a locked file can't land changed.

**Widening.** An agent asks with an influence proposal naming the path and why, and a person decides, as for any other
proposal (ADR 0022). The owner says when a whitelist is wrong for a job. An agent never widens its own.

**A bug in a dependency.** The agent can read it and can't change it, so it reports it. That means a widened whitelist, or an
island for that dependency, and either way the change is visible.

## Hard isolation is a separate layer

The tree holds nothing else, so PatchWork's own tools can't reach outside it. But an agent with a shell can read any folder its
user can, so "can't see" needs the session to be sandboxed to the island's folder: permission rules, or an OS sandbox. A
session states which it has, and the plan says so. Without one, the island is a strong convention, and it must not be
described as more than that.

## Overlap between islands

Each island declares its writes, so the Work Space knows them all:

| Two islands | Result |
|---|---|
| Share dependencies only | Fine: reads never conflict |
| Whitelists overlap | Reported before the second starts, and a person decides |
| One writes what another reads | Allowed. The reader is told it's built on an older base, and a landing shows what changed |

## Landing

1. **The whitelist holds:** nothing outside it changed.
2. **The merge preview** from ADR 0018: per-item conflicts, stale evidence, the architecture layer.
3. **Endpoint changes are flagged** for the Systems on the other side of each Stitch.
4. **The gate runs over the merged result**, callers included, in a capture of the whole Work Space. The island's own tests ran
   inside it; this is what they couldn't see.
5. **It merges**, never rebases, on every repository it wrote to, or none of them.

## Commands

Registered functions, so scripts and the CLI share them:

| Function | Does |
|---|---|
| `island:branch_plan` | The closure, size, unknowns, default whitelist, and overlaps with other islands |
| `island:branch` | Creates the island: tree, history, whitelist |
| `island:widen` | A person widens a whitelist |
| `island:land` | Runs the landing steps |

In the IDE, it's a right-click on a System: **Branch island**, with the plan as a preview.

## Until this is built

A rule for parallel sessions today. It's discipline, not a guarantee:

- Each session's brief names the Systems it may change.
- Each session gets a worktree.
- Searches use the `system` scope.
- Two running sessions don't get overlapping Systems.
- Sessions report their branches, and merges happen in a stated order.

## Order

1. **`closure`** in the language plugin, with its least-closure law (ADR 0020), and the plan.
2. **The tree and history**, on ADR 0025's capture and ADR 0018's C2.
3. **The whitelist:** `island.json`, read-only files, the hook.
4. **Overlap reporting** across islands.
5. **Landing,** which needs the one gate from ADR 0025 and ADR 0018's merge preview.
6. **Branch island in the IDE.**

## Contracts these change

[workspace-store](../contracts/workspace-store.md), [ui-workspace](../contracts/ui-workspace.md), [cli](../contracts/cli.md) and
[agent-workflow](../contracts/agent-workflow.md), each in the step that builds it. Rules to add then: `island.closure-complete`,
`island.write-whitelisted`, `island.overlap-reported` and `island.landed-whole`.

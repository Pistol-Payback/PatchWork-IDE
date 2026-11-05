# Island branches

**Status: design for [ADR 0026](../decisions/0026-island-branches.md), accepted direction (owner, 2026-11-04). Steps 1 and 2 of the [order](#order) are built; the grant and landing aren't.**
How a branch comes to hold one System and what it needs, with only what's been granted open to change.

## The shape

```text
Select a System → plan → create the island → work inside it → land
                  closure    tree + grant        locked deps     gate over the Work Space, then merge
```

| | Ordinary branch or worktree | Island branch |
|---|---|---|
| Holds | The whole repository | The selected System and its closure |
| Can change | Anything | Its grant |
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

**The closure crosses repositories.** A System in a plugin's repository depends on PatchWork crates, so its island holds parts of
both, laid out as the Work Space defines them, exactly as a run's capture is. An island operates at the Work Space level: it
can write to any of them, and it lands across all of them as one change (ADR 0026 decision 7).

For Rust the unit is the cargo package, because that's what cargo builds, so one selected file brings its whole package, and
a System sharing a crate brings the crate. A dependency's own test dependencies stay out, since cargo doesn't build them. Features
aren't resolved, so an optional dependency counts. A workspace held in part is rewritten for the tree, by the pack ([below](#the-tree-and-its-history)).

**Size is shown first.** A plan lists the files, Systems and repositories it would bring, and what it can't cut (macros,
build scripts, generated code) as unknowns. `sys.core` gives a small island, and `sys.ui` most of the repository.

**Cutting an island down.** Where a closure is too large, a Stitch can be stubbed or blocked with a `testing.stitch-policy`,
so its far side stays out. That's the plan's choice, and it's recorded, because tests then run against a stub.

## The context that travels

The closure is code, and an agent also needs what the Work Space knows. Each Work Space-level thing comes along, is cut down, or is
left out on purpose:

| In the Work Space | In the island |
|---|---|
| `patchwork.workspace.json` | **Merged down:** rewritten to the roots in the closure. With one repository, the island is simply a repo island |
| `workspace.acf` | **Cut down:** the selected Systems, their closure, the Stitches between them, and their notes, specs, to-dos and tags |
| Stitches leaving the island | **Boundary stubs:** the Endpoints and the System on the far side, with no code |
| Specs attached to the selection (`architecture.spec`) and their Lean models | **Carried, and in the default grant:** contracts move with code (rule 3) |
| Docs of closure Systems | Carried, read-only |
| `AGENTS.md`, contracts, skills, agent workflow | Carried, read-only: they're how an agent knows how to work |
| Pending influence proposals anchored inside the island | Carried, so a person's edits aren't ignored. **Not yet: it comes with the hook, step 3** |
| Code facts | Re-derived in the island, never copied |
| Plugins the closure needs | At the pinned build, by commit. Every plugin's block types come as data, so the tree can read its own ACF: `plugin.json` is cut to them and marked `island` where the closure doesn't hold it |
| Evidence and runs | Left out: they belong to the origin's revisions |
| Reference library, and primary roots holding nothing the tree needs | Left out, recorded by identity (`leftOut`) |
| Other Systems' notes and to-dos, unrelated ADRs | Left out |

**Boundary stubs are a deliberate leak.** They show that a caller exists past the edge, which "can't see outside" would otherwise
hide. Without them, an agent could change an Endpoint with no idea anything depends on it.

### Every file is marked

A file carried into an island must never come back as a new copy, at that depth or any other. So each entry in the clone record
says what it is, and landing acts on the mark, never on the path alone:

| Mark | Is | At landing |
|---|---|---|
| `own` | Inside the grant | Merges to its origin path |
| `carried` | Brought from the Work Space or a repository, with its `originPath` | Unchanged, nothing lands. Changed under a grant, it merges to `originPath`, the only place it can go |
| `cut` | A subset of an origin file, as `workspace.acf` is | Merges back block by block into the origin |
| `island` | Made for this island: the rewritten Work Space file, the grant's copy, boundary stubs | Never lands |

- **The path is the origin's.** A tree keeps Work Space layout, so a carried file sits where it always does, and a file can't pick
  up a second home by depth.
- **A new file** in the island is `own`, and only inside the grant. A new file whose name matches a carried Work Space-level
  file elsewhere is flagged: that's how a nested copy would start.
- **Depth doesn't change this.** An island made inside an island keeps the outermost `originPath`, so landing up through levels
  still ends at one place.
- **Nothing unmarked lands.** A file with no entry that isn't `own` refuses the landing.

## The tree and its history

The tree has the closure's files and nothing else. Git and JJ worktrees can't do this: they share the repository's whole
object store, so `git show main:<path>` reads anything, and a sparse checkout hides files only from the disk.

So an island is ADR 0018's Clone materialise step: a new folder and a new history, with `.patchwork/clone.json` giving every
file's origin path and exact identity. It's made through the same capture as a run ([cross-repo-testing](cross-repo-testing.md)),
so sibling paths resolve. It's a branch in how it's used: it names its base, and it merges back.

`island:branch` (built: `pw_run::tree`, over `pw_run::capture`) does this, in order, and a failure anywhere takes the folder
with it, so a tree that exists is a whole one:

1. **The folder** is empty and outside every root (cargo would take a root's manifest for its own), by default
   `islands/<id>` in the test root.
2. **Capture.** Every file the plan named, at its place: a root's folder comes from what the definition declares, below the
   deepest folder above every primary root, so `../PatchWork` resolves from any plugin. Roots that share no folder have no layout,
   and are refused.
3. **The base has to be in history.** Each root's commit is recorded, and a file in the island that a commit doesn't hold (an edit, or
   a new file) refuses the tree: a landing's three-way merge needs its base. A dirty file outside the island doesn't matter.
4. **What's made for the tree:** the merged-down definition at its top, so anything run inside finds it first, the cut ACF, and
   each plugin's cut manifest.
5. **The language pack stands it up** (`tree`, in [language-packs](language-packs.md)). For Rust: a workspace's members narrow to what's
   here; a dependency's dev dependencies that aren't here go, since cargo loads them for any member; `.cargo/config.toml`'s
   `PW_WORKSPACE` points at the tree's own definition rather than past its edge; and the lock file follows, offline, keeping
   its versions. These are the `workspace-members` unknown settled, so the answer no longer lists it, and each rewritten file is marked
   `island` with its origin's bytes still on record. What went is in `dropped`.
6. **The proof.** The pack resolves the tree under `--locked --offline`, and any failure, or any path package resolved outside it,
   refuses the tree (`island.closure-complete`). The host doesn't take the pack's word for what it rewrote: every tracked file has to
   have an entry.
7. **The history.** One git repository at the tree's top, whichever repositories the files came from, with one first commit naming
   the island and each origin commit. It's made with no template, hooks or line ending conversion. `.patchwork` and `target` are
   excluded in `.git/info/exclude`, so nothing marks the tree's files for it.
8. **The record,** `.patchwork/clone.json`, last, with `manifestDigest` in Modfolio's `snapshot-json-v1`.

Today an entry's `own` means the selection's files and the specs attached to it. Step 3 makes that the default grant.

```json
{ "path": "PatchWork/Cargo.toml", "mark": "island", "root": "patchwork", "originPath": "Cargo.toml",
  "sha256": "…origin…", "byteLength": 1838, "treeSha256": "…tree…", "treeByteLength": 802 }
```

`patchwork check` inside a tree loads its ACF and its block types, and reports what's past the edge: a stub's Endpoints resolve to no
code, and a caller outside the island isn't there to call one. That's what a tree can't see, and landing's gate checks it over the
whole Work Space, so it isn't a tree's failure.

## The grant

**System claims describe ownership. A grant says what this agent may modify.** They stay separate, or an agent could give
itself permission by editing a claim.

- **Derived once.** At creation, the selected Systems' claimed paths become the default grant, shown in the plan for a person
  to accept. After that, changing a claim changes nothing about the grant.
- **Held outside the island.** The authoritative record is in the origin Work Space, `.patchwork/islands/<id>.json`, written
  only through `island:branch` and `island:widen`. A copy sits in the tree for the hook to read. Landing reads the origin's,
  never the island's.
- **Changed only by a person** established by the desktop (`island.person-grants`), as Apply is.
- **It belongs to the branch, and never merges.** A grant is about one island, not about the code, so it's never a tracked file
  or part of the merged result. It ends with its branch: landing or abandoning an island retires it. Today that's the ignored
  `.patchwork` folder; where it lives is an implementation choice, and a version control system's own branch metadata would
  serve as well, as long as the agent in the island can't write it.

```json
{ "island": "sys.store", "base": { "patchwork": "3f2a…" },
  "paths": ["crates/pw-store/**", "docs/contracts/workspace-store.md"],
  "blocks": ["sys.store", "sys.store.*"],
  "approvedBy": "user:…" }
```

**Tracked files are always subject to it.** Disposable build output isn't an edit. A tracked lock file or generated source is,
so it's granted or it stays as it was: tests never pass against a lock file that won't land. A dependency change means
granting the lock file, or a person doing it.

**New files** inside a granted path are fine; elsewhere they're locked.

**The shared ACF is checked by block.** `architecture/workspace.acf` is one file holding every System, so the file isn't the
grant: `blocks` names what may change, and landing compares changed keys (`pw_store::influence::changed_keys` does this
for proposals). A change to the System's own `paths` is reported as a claim change, for a person to read, and grants nothing.

**Shared files.** Some Systems claim items, not files: Render Window and Code Editor own different methods of `session.rs`. File
permissions can't express that, and item-level grants aren't built. So selecting such a System is refused, unless a person
grants the whole file, which reports the overlap with the file's other owners.

### Three layers, each stated as what it is

| Layer | What it does | What it stops |
|---|---|---|
| **The edit hook** | The influence hook refuses a write outside the grant, and says how to ask | An agent's edit tools, immediately, with a reason |
| **Read-only files** | Locked files are marked read-only in the tree | Most tools and scripts, including a formatter sweeping too widely |
| **The landing check** | A change outside the origin's grant is refused at merge | Anything that got past the first two, whatever wrote it |

The first two are soft: a shell can clear a read-only flag, and edit the tree's copy of the grant. They protect against mistakes,
which is what they're for.

The third depends on the mode:

| Mode | Landing's check |
|---|---|
| **Sandboxed** | It holds against the agent: the session can't reach the origin's record |
| **Unsandboxed** | It's soft protection: an agent with the user's filesystem permissions could reach `.patchwork` in the origin. It catches every mistake, and it isn't a security boundary |

An island states its mode, and so does anything reporting on it. A separately protected authority, such as the host's, would give
the same guarantee as a sandbox.

**Widening.** An agent asks with an influence proposal naming the path and why, and a person decides, as for any other proposal
(ADR 0022). An agent never widens its own.

**A bug in a dependency.** The agent can read it and can't change it, so it reports it. That means a widened grant, or an island
for that dependency, and either way the change is visible.

## Hard isolation is a separate layer

The tree holds nothing else, so PatchWork's own tools can't reach outside it. But an agent with a shell can read any folder its
user can, so "can't see" needs the session to be sandboxed to the island's folder: permission rules, or an OS sandbox. A
session states which it has, and the plan says so. Without one, the island is a strong convention, and it must not be
described as more than that.

## Overlap between islands

Each active island's grant is registered in the origin Work Space, so all of them are known:

| Two islands | Result |
|---|---|
| Share dependencies only | Fine: reads never conflict |
| Grants overlap | Refused, unless a person accepts it |
| One writes what another reads | Allowed. The reader is told it's built on an older base, and a landing shows what changed |

**The plan is advisory; creating is the check.** Two sessions can both plan against an empty list, so `island:branch` and
`island:widen` check against the registry and register under one lock. Grants compare as path sets, so `crates/pw-store/**`
overlaps a future file in it. When two globs can't be proved apart, they overlap. A landed or abandoned island leaves the
registry.

## Landing

Landings take a Work Space lease, one at a time.

1. **The grant holds:** read from the origin, every changed path and ACF key is inside it, and every file lands by its mark.
2. **The merge preview** from ADR 0018: per-item conflicts, stale evidence, the architecture layer.
3. **Endpoint changes are flagged** for the Systems on the other side of each Stitch.
4. **The gate runs over the merged result**, callers included, in a capture of the whole Work Space. The island's own tests ran
   inside it; this is what they couldn't see. It records the exact revision of **every** repository it read.
5. **Publish, if those are still current.** The merge names the revisions it was tested against, including repositories it
   doesn't change. If one moved, nothing lands: it merges the new revision and goes back to step 4. For example, island A's gate
   tests against Plugins P0, B lands P1 meanwhile, and A's result says nothing about P1.
6. **It merges**, never rebases, on every repository it wrote to, as one change.

**One change across repositories.** Git can't commit to two repositories as one step, so a landing makes it one:

1. **Prepare every merge first**, without moving any `main`, and run steps 4 and 5 on that exact set. Prepared commits are held by
   refs until the landing is finished, so nothing can collect them.
2. **Write the landing record**, durable, in the origin Work Space: every repository the gate read and its revision, including
   ones receiving no commit; the gate receipt; and each intended ref transition, from and to.
3. **Move each `main`.** It's quick, and it's where a failure could fall.
4. **Publish the Work Space revision.** This is the publication boundary: the new combination is visible to PatchWork from here.

**Recovery.** After a failure or a crash, the next PatchWork to open the Work Space reads the record, and classifies each repository:

| State | Meaning |
|---|---|
| Still old | Not moved yet |
| Advanced by this landing | At the record's target |
| Unexpected | At anything else |

- All tested inputs unchanged: finish moving what's still old, and publish.
- A read-only dependency moved: the tested set is no longer the set, so it doesn't finish on the old result. It tests the prepared
  merges against the new revision, and finishes only on a pass.
- Anything unexpected, or a failed retest: it stops, and a person resolves it, with the record saying exactly what stands where.

It never rolls back a `main`.

**Who sees what.** PatchWork's readers resolve a committed Work Space revision, or refuse an incomplete landing, so they never act on
a mixed set. Direct Git readers don't consult any of this: between steps 3 and 4, `git log` in a repository can show it
ahead of its partner. Visibility across repositories is a guarantee for PatchWork's readers and revision-based pulls, and only
those.

**Writers across Work Spaces.** A Work Space's lease isn't enough, since one repository can be in two Work Spaces on a machine. Landing
locks by actual repository and ref identity, so two Work Spaces can't land into the same repository at once.

**History.** An island's commits aren't ancestors of `main`, so a landing is a three-way merge from the recorded base, not an
ordinary Git merge. It makes **one landing commit per repository**, naming the island and its grant, and the commits share a
landing id, so a change across repositories reads as one. The island's own log is kept as a record, in the same bounded
retention as a run's, so the steps behind a landing can still be read locally.

## Local, and on the host

Islanding is a local version control layer. Modfolio is a Git-like host: repositories stay separate on its backend. What's
different is how they're handled locally, and that its CLI can push a whole Work Space.

**Repositories stay plain Git.** Every repository can be cloned and built with no PatchWork, and nothing PatchWork needs is stored
in one. Grants, the island registry and landing records are local metadata.

**A Work Space revision** is what a push publishes: the exact revision of every repository in the set, a lock file for the Work
Space. It's the complete set, with the identity of the Work Space definition.

```json
{ "workspaceRevision": 1, "definition": "sha256:…",
  "repositories": { "patchwork": "3f2a…", "plugins": "9c1e…" },
  "validated": { "gate": "sha256:…", "configuration": "…" } }
```

Exact revisions make a set reproducible. They don't make it tested. **`validated`** is present only when a passing gate receipt binds
that exact set and configuration, and it's shown: an untested snapshot is a useful thing to publish, and never reads as a
validated one.

- **Pull** gets that set, or any part of it, and can always ask for the latest of each knowingly. Each repository's access is
  checked on its own: holding a Work Space doesn't grant its repositories.
- **Retention:** a published revision's commits stay available as long as the revision does.
- **Push** checks every repository first, updates them, and publishes the revision last, so a reader never sees a half-pushed
  set. One that's refused, or that the person can't write, stops the Work Space push and says which. Reference roots aren't pushed.
- **Hosted, roots are named by remote and revision.** `patchwork.workspace.json` holds relative paths today, and pulling lays them
  out.
- **Build recipes run code.** A pulled Work Space's recipes need consent before anything runs, by their exact bytes.

**What the host has to do that a machine can't.** A repository can be in several Work Spaces, and a local gate only sees its own
callers. Host-side checks across the Work Spaces it knows, or versioned APIs, cover what's left.

**Local means local.** An island isn't on the host and can't move between machines. Handing one over would need its grant and
record to sync, which nothing needs yet.

**Shared build artifacts.** An island per task multiplies builds, and parallel islands run a disk out. So islands share, with a
contract:

- **Mutable build state stays private** to each island: a common writable build folder lets one island affect another's output.
- **What's shared is verified and immutable:** artifacts keyed by every declared input, meaning source, features, toolchain and
  build environment. A stable layout alone doesn't make reuse safe.
- **With hard isolation,** a session reaches only admitted artifacts, and the cache is listed in its allowed external access.

## Qualifying landing

Landing isn't called qualified until these pass, each from outside what it exercises:

| Case | Required |
|---|---|
| A crash after every ref update, one at a time | Recovery classifies each repository and ends consistent, or stops and says why |
| A read-only dependency moves during recovery | It retests, and never finishes on the old result |
| Two Work Spaces land into one repository | One waits |
| A grant is tampered with, sandboxed and not | Sandboxed: not reachable. Unsandboxed: reported as soft, never as protected |
| A remote publish fails part way | No Work Space revision is published |
| Two islands reuse a cached artifact at once | Neither sees the other's mutable state, and a mismatched input misses the cache |
| A prepared commit during a long recovery | It's still there |
| A carried Work Space-level file, through nested islands | It lands at its one origin path, or not at all, and no copy appears |

## Qualifying the tree

Step 2 passes these, each observed from outside what it exercises. Cargo and git are the witnesses, not PatchWork's record.

| Case | Required | Test |
|---|---|---|
| A closure across two repositories | Builds and tests in the tree under `--locked --offline`, with nothing else there | `a_closure_builds_and_tests_in_its_tree_with_nothing_else_there` |
| A workspace held in part | Manifest, member manifests and lock file rewritten, marked `island`, with their origin bytes on record; they never land | `what_was_rewritten_is_marked_and_never_lands` |
| A valid wrong sibling beside the tree | The tree's own is built | `a_wrong_sibling_beside_the_tree_isnt_what_gets_built` |
| `PW_WORKSPACE` naming a file outside | It names the tree's definition | `the_definition_is_the_trees`, `an_environment_entry_points_back_into_the_tree` |
| A path package resolved outside | Named by the pack, and the tree refused | `a_path_package_outside_the_tree_is_named` |
| A needed dependency the tree lacks | A problem, never dropped | `a_needed_dependency_the_tree_lacks_is_a_problem_and_never_dropped` |
| A file outside the closure | Not on disk, not in any object | `a_tree_holds_the_selection_and_nothing_else_in_a_history_of_its_own` |
| The origin | Unchanged: commits, status, manifests | `making_a_tree_writes_nothing_to_the_origin`, `the_origin_keeps_its_manifests` |
| A dirty or new file in the island | Refused, and no folder left | `a_dirty_file_in_the_closure_is_refused_and_one_outside_it_isnt`, `a_new_file_with_no_commit_has_no_base_and_is_refused` |
| The pack refuses the tree | No folder left | `a_tree_that_doesnt_stand_on_its_own_leaves_nothing` |
| A file that can't be read | Fails the capture, and is never empty | `a_file_that_cant_be_read_fails_the_capture_and_is_never_empty` |
| The origin changes after branching | The tree isn't affected | `a_change_in_the_origin_after_branching_doesnt_reach_the_tree` |
| A carried file through nested islands | Keeps its one origin, and no copy appears | `a_carried_file_through_nested_islands_keeps_its_one_origin`; Lean `nested_lands_at_origin` |
| An `island` file through nested islands | Stays `island` | `an_island_file_stays_an_island_file_through_a_nested_island`; Lean `descend_keeps_island` |
| The digest | Modfolio's pinned vectors | `the_digest_matches_modfolios_pinned_vectors` |

On PatchWork itself (2026-11-04): `sys.index`, in 6 seconds from clean clones, holds 177 files, and `cargo test --locked --offline -p
pw-index` passes inside it. The trees of `sys.core` and `sys.index.rust` were made too. `sys.acf`'s tree crosses repositories, builds under
the same flags, and 28 of its package's 38 unit tests pass: the other 10 read `../PatchWork/examples` and the whole Work Space ACF at run
time, which no manifest declares, and 1 of `pw-core`'s 50 reads `tests/fixtures` the same way.

**Not covered, so a tree can't yet claim them:** ADR 0020's third gate (a build under a sandbox that reads nothing outside the clone)
needs the hard isolation layer. A build today reaches the package cache and whatever a build script reads, and `unknowns` says which
packages have one. A file a test reads at run time from outside its package is the pack's declared gap, and `sys.acf` shows it's a
real one: such a test fails in the tree, and says nothing about the change. ADR 0026 decision 1 promises what's needed to test, so
this needs either the test to declare its inputs, or a tree to say which tests it can't run.

## Commands

Registered functions, so scripts and the CLI share them:

| Function | Does |
|---|---|
| `island:branch_plan` | The closure, size, unknowns, default grant, and overlaps with other islands (advisory) |
| `island:branch` | Checks and registers the grant, then creates the tree and history. **Built: the tree, history and marks.** The grant is step 3 |
| `island:widen` | A person widens a grant, with the same check |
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

1. ✅ **`closure`** in the language plugin, with its least-closure law (ADR 0020), and the plan (`island:branch_plan`, without
   the default grant and overlaps, which come with step 3).
2. ✅ **The tree and history**, on ADR 0025's capture and ADR 0018's C2: `pw_run::capture`, `pw_run::tree`, the pack's `tree`,
   `island:branch`. Runs don't execute a capture yet, which is ADR 0025's step 3, and item cuts and `sys.vcs` aren't built, so a tree
   holds whole files and its history is plain git.
3. **The grant:** the origin's record and registry, atomic creation, read-only files, the hook, and the proposals a tree carries.
4. **Shared files:** refusing or granting them, and block-level checks on the shared ACF.
5. **Landing,** with its lease, input binding and landing record, which needs the one gate from ADR 0025 and ADR 0018's merge
   preview.
6. **Branch island in the IDE.**

## Contracts these change

[workspace-store](../contracts/workspace-store.md), [ui-workspace](../contracts/ui-workspace.md), [cli](../contracts/cli.md) and
[agent-workflow](../contracts/agent-workflow.md), each in the step that builds it. Rules still to add: `island.write-granted`, `island.person-grants`, `island.overlap-registered`, `island.tested-inputs-current`,
and `island.landed-whole`. `island.closure-complete`, `island.landed-by-mark`, `clone.provenance-exact` and
`clone.references-untouched` are in [workspace-store](../contracts/workspace-store.md#island-trees-adr-0026-built-pw_runtree).

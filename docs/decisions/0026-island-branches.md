# ADR 0026: Island branches

- **Status:** accepted direction (owner, 2026-11-04). Steps 1 and 2 of the design's order are built: `closure`, `island:branch_plan`, and `island:branch`'s tree, history and marks. Grants and landing aren't.
- **Refines:** ADR 0018 (clone and merge), ADR 0020 (closure, copy-in), ADR 0005 and 0009 (islands), ADR 0022 (influence
  edits). Uses ADR 0025's capture and gate.
- **Design:** [island-branches](../design/island-branches.md).
- **Refined by:** ADR 0028, accepted direction, not built (the grant held by a resident service, island records in `.patchwork`).

## Context

Several sessions work on one repository at once, each on an ordinary branch that can touch anything. Nothing says two of
them overlap until they conflict at merge. And an agent asked to change one System sees the whole repository, whatever
it's working on.

PatchWork already knows what a System is and what it depends on. So a branch can be scoped by that.

## Decision

1. **An island branch is a branch of a selected System.** A person or an AI selects a System and creates the branch, which
   holds that System and everything it depends on: all of the code needed to compile and test it inside the branch before
   merging. The pack's closure decides what's in it. Code outside the closure isn't there.

2. **It's a branch, not a fork.** It's merged like any other branch. It keeps its link to where it came from, and ADR 0018's
   provenance applies to every file.

3. **A grant says what may change, and claims don't.** System claims describe ownership; a separately approved grant says
   what this agent may modify. It's derived from the selected System once, when the island is created, and held outside
   the island, so editing a claim inside the island changes nothing. The dependencies brought along are readable and
   locked. Only a person established by the desktop can widen a grant, and an agent can ask them to. A grant belongs to
   its branch: it's never tracked, never merges, and ends with the branch.

4. **The whitelist is a soft layer, on purpose.** It protects against mistakes and keeps work where it belongs. Isolation
   that must hold against the agent itself comes from the branch containing nothing else, and a session sandbox. Without a
   sandbox, an agent can reach the grant too, so even landing's check is soft protection. Each is stated as what it is.

5. **Overlap is compared on writes, and checked when it's granted.** Two islands may share any dependency. Creating or
   widening an island checks its grant against every active one and registers it in one step, over what it permits, not
   only the files that exist today.

6. **The whole Work Space is checked at the door, and the check has to still be true.** An island can't see what depends on
   it, so a change can pass inside the branch and break a caller. Landing runs the gate over the result, and binds it to the
   exact revision of every repository it read, including ones the island didn't change. If any moved, it merges and tests
   again. Landings go one at a time.

7. **An island operates at the Work Space level.** It can read and write any repository of the Work Space, and it lands as
   one change across all of them. Modfolio's version control will carry that natively: a push sends a whole Work Space, its
   smaller repositories going to their own places on the platform. Until then, PatchWork holds it together with a durable
   landing record, so a failure part way through is resolved, never left half landed. That's consistency for PatchWork's
   readers, which resolve a committed Work Space revision or refuse an incomplete landing. Plain Git tools can see a
   repository that has advanced before its partner, and the design says so.

8. **Islanding is local; repositories stay plain Git.** This is a local version control layer, on top of Git and JJ, not storage
   of its own. Every repository can always be cloned and built with no PatchWork. Islands, grants and landing records are
   local metadata, so contributors, CI and existing tools are unaffected, and nobody is locked in.

9. **A Work Space can be pushed and pulled, as a Work Space revision.** Modfolio hosts repositories that stay separate on the
   backend, and hosts the Work Space alongside them. A push publishes a **Work Space revision**: the exact revision of every
   repository in the set. It's a reproducible snapshot, and it's **validated** only when a passing gate receipt binds that
   exact set and configuration. The two are told apart. The revision is published last, so a reader of revisions never sees
   a half-pushed set.

10. **One landing commit per repository.** An island has a history of its own, so its commits aren't ancestors of `main`: a
    landing is a three-way merge from the recorded base, and it makes one commit in each repository it wrote to, naming the
    island. The island's own log is kept as a record, local, so the steps can still be read. `main` reads as finished changes.

11. **An island carries its context, and every file in it is marked.** Work Space-level material comes along, is cut down, or is
    left out on purpose, so an agent isn't working blind. Each file's manifest entry says how it came. Landing goes by that
    mark, so a carried file is never created again at another depth, and nothing made for the island lands.

## Consequences

- A low-level System gets a small island, and one near the top gets most of the repository. That's correct, and the plan
  shows its size first.
- Parallel sessions stop colliding by default: their writes are declared up front and compared.
- A worktree can't deliver decision 1, since it shares the repository's whole object store. An island has a history of its
  own, tied back by provenance, as a Clone does.
- A dependency bug found in an island is a request to widen the grant, or work for that dependency's own island. It's
  visible either way.
- Decision 6 means a merge costs a gate, and a busy Work Space may run it twice.
- A System claiming items of a shared file can't be islanded by file permissions alone. The first version refuses, or needs
  a person to grant the whole file.
- A landing is one step across repositories, so a rename spanning PatchWork and its plugins needs no intermediate state
  that's safe alone.
- Git can't commit to two repositories as one step, so on Git the record is what makes it whole, and it's rolled forward.
- Islands are local to one machine: one can't be moved or handed to someone else unless grants and records come to sync.
- A repository can be in several Work Spaces, and a landing's gate only sees callers in its own. Someone else's Work Space can
  still break. This needs host-side checks or versioned APIs, and only Modfolio can see those dependents.
- Pulling a Work Space brings build recipes, which run code, so building a pulled one needs consent, as plugins do.
- If islands become the normal way to work, one build per island is the real limit: they need to share verified build
  artifacts from the start, keeping their mutable build state private. Five parallel sessions took J: to 0.3 GB free on
  2026-11-04.

## Not decided here

- Item-level grants, once a language plugin can cut items and a landing can check them.
- How a landing and a Work Space revision map onto Modfolio's push, once that's designed: it needs an all-or-nothing rule,
  checking every repository first, since one can be refused or unwritable.
- Whether an island can stay alive across several merges, taking upstream changes in.
- How this reaches Modfolio's Source system, which owns history in the end (ADR 0018).

# ADR 0026: Island branches

- **Status:** accepted direction (owner, 2026-11-04). Not built.
- **Refines:** ADR 0018 (clone and merge), ADR 0020 (closure, copy-in), ADR 0005 and 0009 (islands), ADR 0022 (influence
  edits). Uses ADR 0025's capture and gate.
- **Design:** [island-branches](../design/island-branches.md).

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

3. **A whitelist says what may change.** The selected System's files are writable. The dependencies brought along are
   readable and locked: an agent reads them, and doesn't modify them. A person can widen the whitelist, and an agent can
   ask them to.

4. **The whitelist is a soft layer, on purpose.** It protects against mistakes and keeps work where it belongs. Isolation
   that must hold against the agent itself comes from the branch containing nothing else, and a session sandbox. Each is
   stated as what it is.

5. **Overlap is compared on writes.** Two islands may share any dependency. Two islands whose whitelists overlap are
   reported before work starts.

6. **The whole Work Space is checked at the door.** An island can't see what depends on it, so a change can pass inside the
   branch and break a caller. Landing runs the gate over the result, with those callers, before it merges.

## Consequences

- A low-level System gets a small island, and one near the top gets most of the repository. That's correct, and the plan
  shows its size first.
- Parallel sessions stop colliding by default: their writes are declared up front and compared.
- A worktree can't deliver decision 1, since it shares the repository's whole object store. An island has a history of its
  own, tied back by provenance, as a Clone does.
- A dependency bug found in an island is a request to widen the whitelist, or work for that dependency's own island. It's
  visible either way.
- Decision 6 means a merge costs a gate.

## Not decided here

- Whether a whitelist can name items, not only files, once a language plugin can cut them.
- Whether an island can stay alive across several merges, taking upstream changes in.
- How this reaches Modfolio's Source system, which owns history in the end (ADR 0018).

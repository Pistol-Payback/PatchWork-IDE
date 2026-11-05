# ADR 0028: A Work Space root, its local version control and a resident service

- **Status:** accepted direction (owner, 2026-11-04). Step 1 of the order is built, with ADR 0029. The rest isn't.
- **Amends:** ADR 0027 (decision 2, the root folder isn't a repository; decision 9, no repository carries the Work Space's files).
- **Refines:** ADR 0018 (the Work Space definition), ADR 0021 (who publishes facts), ADR 0022 (influence edits), ADR 0026 (the
  grant, step 3 of its order).
- **Keeps:** ADR 0026 decision 8 and ADR 0018: repositories stay plain Git, and the VCS owns history.

## Context

Rearranging the root showed where the model is weak.

- **Work Space files have no proper home.** `architecture/workspace.acf` describes every repository and lives inside one of them. The
  definition has absolute paths, no history and no remote, in an app's data folder.
- **A root's place and its location are one value.** Plugins reach PatchWork by `../PatchWork/…`, so a tree or capture has to keep that
  layout, and `pw_run::capture::layout` derives it from local paths. It refuses roots on two drives.
- **A rearrangement is a set of hand edits.** Claims name a root by id, so moving a folder leaves them valid, and renaming a root changes
  what every qualified claim means. Nothing treats these as different operations, and nothing records one half done.
- **Each process has its own truth.** `pw_host::acf::sessions()` is process-local, so two windows, the CLI and an MCP server can each hold
  a different view of one document. The contract already says the store is the source of truth during a session
  (`workspace.single-authority`), with nothing behind it.
- **Permissions have nowhere to live.** ADR 0026's grant is a file and a hook, which is soft by design. A `search` or a build log spanning
  the Work Space would also return what a file permission denied.
- **Islands have no home.** An island is a Work Space-level branch, as a git branch is a repository-level one, and its records need a place
  as `.git` is for a repository. ADR 0026 says "the origin Work Space", and since ADR 0027 that names no folder.

The owner proposed an in-memory model, one running process, registered model sessions, and repositories packed into files an agent
can't read. This takes the first three, and refuses the fourth (decision 23).

## Decision

### The Work Space root

1. **A Work Space has a designated root, a git repository of its own.** It's the folder above the others, so a tool anywhere inside finds
   the definition by walking up. Here that's `J:\PatchWork-Root`, tracking only its own files (a `.gitignore` of `/*` with exceptions).
   A nested repository is never part of it.

   ```text
   J:\PatchWork-Root\            the Work Space root
     .patchwork\                 local, never tracked (decision 6)
     patchwork.workspace.json
     architecture\               workspace.acf, the edits ACF, change log, baseline, cross-repository contracts
     scripts\                    the one Work Space gate (ADR 0025 §7)
     PatchWork\
     Plugins\…
     references\
   ```

   The home is explicit: the definition is at it, and it's never worked out as the folder that repositories' paths share. The definition
   names a stable Work Space id, and `.patchwork` is bound to that id, so two Work Spaces sharing a repository never share a registry.

2. **It holds what crosses repositories, and nothing that belongs to one.** The Work Space ACF, cross-repository contracts and the Work
   Space gate move there. A repository keeps its own code, docs and contracts.

3. **The IDE still owns these files; only where they're kept changes.** Amending ADR 0027 decision 9: the definition and its ACF are the
   IDE's to edit, and they're tracked in the Work Space root. What belongs to one machine stays in the app's data folder.

4. **A root's place and location are separate.** The definition tracks each root's **place** in the Work Space, and that's what manifests,
   captures and trees are laid out from. A root's **location** is where its checkout is on this machine, and it's local data. With no
   local entry, a root is at its place.

   ```text
   patchwork.workspace.json (tracked)    "id": "acf", "place": "Plugins/acf"
   app data folder (this machine)        "acf" → D:\Somewhere\acf
   ```

5. **PatchWork stays the code home.** Unqualified claims keep meaning PatchWork's root, so they aren't rewritten. The Work Space root is a
   role of its own, not a place Systems claim code by default.

### Local version control

6. **`.patchwork` at the Work Space root is to a Work Space what `.git` is to a repository.** An island is a Work Space-level branch, and this
   is where a Work Space's branches, revisions and records live. It's one folder, local and never tracked.

   ```text
   .patchwork\
     islands\<id>.json     an island: its base revision, selection, grant revision, tree and state
     trees\<id>\           its working files, with a history of their own
     landings\<id>.json    durable landing records
     revisions\            Work Space revisions
     cache\                verified, immutable build artifacts
   ```

7. **It holds records and pointers, and it's never a second object store for the repositories.** Their objects stay in their own `.git`. This
   keeps ADR 0026 decision 8: a layer on top of Git and JJ, with every repository still cloned and built with no PatchWork. A tree's
   `.git` is that island's own history, and it's in `trees\` because the tree is.

8. **A Work Space revision and an island are different things.** A revision is a fixed set: one commit per repository, the portable object
   a push publishes, with no local path in it. An island is a mutable branch based on a revision, and several can start from the same
   one with different selections and grants. A landing produces the next revision, and records which repositories advanced.

9. **Trees default to `.patchwork\trees\<id>\`.** `pw_run::tree::check_into` keeps its rule, that a tree is empty and outside every root,
   with that one folder allowed: nothing above it has a build manifest, and the pack still proves a tree resolves inside itself. The IDE
   shows trees, so a hidden folder isn't a cost to a person.

10. **The folder's layout is the permission boundary.** An agent gets `trees\<id>\`. Only the service writes `islands\`, `landings\` and
    `revisions\`. For a confined agent the records are out of reach. With an unrestricted shell they're reachable, and that's stated
    (decision 24). Being untracked doesn't stop a grant landing: a landing accepts only approved changes with an origin, by ADR 0026's marks.

11. **What can be discarded differs, and it's visible.** `cache\` can be rebuilt. `trees\` can hold the only copy of unlanded work, and
    `landings\` the record needed to finish a partial one. Cleanup treats them differently, and never removes either of those as build
    output. The IDE shows which is which.

### Rearranging

12. **A move and a rename are different operations,** each with a preview, and neither is a hand edit. A **move** changes a location or a
   place, and leaves ids and claims alone. A **rename** changes a root id, so it rewrites every qualified claim, and the definition,
   bindings and manifests that use the id. A preview names the files and bindings affected, and what a move leaves broken: building in
   the real checkouts needs them at their places, while a tree or capture doesn't.

13. **An operation is recoverable.** It writes a durable record before its first change, and an interrupted one is finished or stopped with
   the record saying what stands where, as `acf:move` and a landing do.

14. **A rearrangement made outside is reported, never inferred.** A watcher can see a root vanish and another appear. It proposes a
   reconciliation for a person to accept. A deletion and an addition are never taken for a rename.

### Revisions

15. **ACFs and the Work Space's definition have accepted revisions.** Every mutation names the revision it read, and an older one is
   refused. An accepted revision is durable before it's acknowledged, then pushed to subscribed clients. This is for ACFs, the definition
   and root operations. Source files stay on disk, and this isn't the contract's blob store (*Not decided here*).

16. **Disk stays the durable copy.** Memory is a resident view that writes through, so a crash loses no accepted change.

17. **Accepted revisions sync, and drafts stay private.** A window's unsaved edit is its own. When an accepted revision touches what a
    draft is based on, the service keeps the draft and flags its base as stale. Save, Apply and Publish keep their meanings (ADR 0022).

18. **Derived facts name the revision they describe,** so a window can say indexing is catching up, and never shows old facts as current.

### One service

19. **A resident service is the authority for each open Work Space.** IDE windows, the CLI and MCP are clients. It runs headless, so an agent
    needs no window. One service can hold several Work Spaces, with one writer coordinating each. Since a repository can be in two Work
    Spaces, locks are by repository identity (ADR 0026), and one service is where that's held. Clients and service check a protocol
    version when they connect, and a mismatch refuses: a Rebuild replaces the CLI while a service runs.

20. **There's never a second writer.** With no service, a read may work directly, and a write starts the service or refuses. Tests use
    an in-process host, so a test suite starts no services.

### Sessions and permissions

21. **An agent's session is registered, with three scopes:** what it may read, a narrower grant of what it may write, and what it may execute.
    ADR 0026's grant becomes this write scope, held by the service, and island trees are its first client. Only a person established by
    the desktop changes one.

22. **The read scope covers everything that returns content:** file reads, search, fact queries, events, diagnostics and build logs. A
    file permission alone leaks through a Work Space-wide search.

23. **Repositories are never packed into a private format.** Compilers and tests need real files, so the bytes exist on disk regardless, and a
    pack doesn't stop a process running as the same user from reading it. It adds a format to maintain and loses every other tool. The
    question that matters is which bytes an agent's process can reach, and only its execution environment answers that.

24. **Hard isolation comes from the agent's execution environment.** An agent and its child processes are confined to an island tree, or
    get no shell and only scoped service calls, with builds and tests run by the service as `execute` calls. Without that, a session's
    token is readable by the agent, so its scopes are soft protection. A session states its mode, and nothing describes it as more than it is
    (ADR 0026 decision 4).

## Acceptance

Not qualified until this passes, observed from outside what it exercises: two IDE windows and one agent, during a root move.

| Case | Required |
|---|---|
| The move finishes | Both windows see the same accepted revision |
| A draft older than that revision | It survives, with its base flagged stale |
| The agent searches and queries | It sees only its permitted closure |
| The service restarts during the move | The move and the grant are recovered from their records |
| The process crashes between accepting and notifying | Nothing accepted is lost, and clients catch up |
| A root moves to another drive | A tree still builds, from its places |
| A rename, previewed and applied | Every qualified claim follows, and a tree of it builds |
| A root is deleted and another added outside | A proposal, never a rename |
| A CLI write with no service | It starts one or refuses: never a second writer |
| A client from an older build | Refused by version |
| Two islands from one Work Space revision | Each has its own record, grant and tree, and landing one leaves the other's base as it was |
| A landing | It produces the next revision, naming the repositories that advanced |
| Two Work Spaces sharing a repository | Each has its own `.patchwork`, and neither sees the other's islands |
| A confined agent reaches for `islands\` or `landings\` | It can't, and an unconfined one is reported as soft |
| A cleanup over `.patchwork` | `cache\` can go; a tree with unlanded work and an unfinished landing stay |

## Order

1. **The Work Space root, places and `.patchwork`,** with ADR 0027's amendment and the root's rearrangement, so the root moves once.
   `capture::layout` reads places, `island:branch` stops assuming the ACF is in a primary root, and trees move to `.patchwork\trees\`.
2. **Revision and root-operation contracts,** with `workspace:move_root` and `rename_root` and their preview.
3. **The resident service.**
4. **Session grants on the service,** which is ADR 0026's step 3, with island records in `.patchwork\islands\`.
5. **The sandboxed session mode.**

## Consequences

- Most `PW_WORKSPACE` settings go: `.cargo/config.toml`, `.mcp.json` and the gates. The definition has history, and relative paths.
- An island tree is a smaller copy of the Work Space's shape: a definition at its top, and roots at their places.
- A Modfolio Work Space push has one thing to read: `.patchwork\revisions\`.
- ADR 0026's `.patchwork/islands/<id>.json` is now this folder, not the home root, where `island:run` writes its results today.
- Deleting `.patchwork` loses islands, grants and unlanded work, which is what decision 11 is for. A repository's own `.patchwork` (facts,
  runs) stays derived data.
- PatchWork alone no longer holds its architecture. It still clones and builds with no PatchWork tooling, but `patchwork check` needs
  the Work Space root, as ADR 0025 says a gate needs its roots.
- A landing writes one more repository, the Work Space root, by the same record and marks.
- A resident service costs memory for as long as it runs, about 150 MB per Work Space on PatchWork today, and it replaces one server per open
  session.
- A crash of the service takes every client's live connection with it, and each client has to reconnect and catch up.
- A file edited outside PatchWork still arrives by reading the disk, and `workspace.single-authority`'s explicit import needs rewording.

## Contracts these change

[workspace-store](../contracts/workspace-store.md), [cli](../contracts/cli.md), [agent-workflow](../contracts/agent-workflow.md) and
[ui-workspace](../contracts/ui-workspace.md), with [island-branches](../design/island-branches.md), each in the step that builds it. Their Lean
models and rule ids come with those steps.

## Not decided here

- The revisioned source store the contract plans. This needs revisions only for ACFs, the definition and root operations.
- The service's transport, and how it starts and stops with no window open.
- The sandbox itself on Windows and Linux: what confines an agent and its child processes, and what shared build artifacts it admits.
- Whether a Work Space root ever becomes the code home, with PatchWork's claims qualified like any plugin's.

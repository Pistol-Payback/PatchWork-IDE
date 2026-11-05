# ADR 0018 — Work Space as ACF; clone, merge, build and launch on JJ semantics with exact-byte identity

- **Amended by:** ADR 0027 (one repository per plugin, one root each in the Plugins group).
- **Status:** accepted (direction); built in phases — [design](../design/clone-merge-build.md).
- **Date:** 2026-11-01
- **Amends:** ADR 0007 / 0016 (the Work Space definition becomes an ACF), the workspace-store
  contract (the revisioned store is a session store, not a history).
- **Model:** Jujutsu (`E:\Modfolio Backend References\jj`, pinned `69abfbedc`: change ids,
  first-class conflicts, workspaces, operation log); Modfolio's Source plan
  (`F:\Mods in Exile\Plugins Plus Page\docs\future-systems\modfolio-git-hosting.md`, owner
  decisions 2026-10-17: native Scion-style Source history, JJ-first clients, forks as
  independent histories, merge as the only landing, hidden/public commits and tags instead of
  rewriting); Modfolio's exact-byte identity `(rawSha256, rawByteLength)`
  (`docs/VERSIONING_HISTORY_PROVIDER_DESIGN_2026-09-30.md`, `snapshot-json-v1`).

## Context

PatchWork already knows a System's bytes (`paths` with item selectors), its boundary (islands,
Stitches, `patchwork island`) and what depends on it (blast radius). Moving block-graph and
knowledge-graph into PatchWork-Plugins (ADR 0017 phase 3b) was a System clone-and-extract done
by hand. The user wants that as one action — select a System, clone it to its own repository
in the Work Space, edit and prove it in isolation, merge it back — and wants to build several
repositories together and launch what they build, from the IDE.

Clone, provenance, three-way merge and conflicts are version control. Modfolio, which the user
also owns, already plans a native, JJ-first Source system and will be the host PatchWork pushes
to. Its CAS foundation is nearly done; Source hosting comes after it, behind a design gate.
PatchWork must not grow a second version control system, and must work today, before
Modfolio's Source system exists.

## Decisions

1. **PatchWork does not build version control.** Durable history belongs to a VCS: Jujutsu
   (git-backed, colocated with existing Git repositories) today, Modfolio's Source system
   (JJ through a Modfolio backend) when it exists. PatchWork drives it through one adapter
   (`sys.vcs`) and adds only what understands Systems. The planned revisioned workspace store
   stays a **session store** — live edits, optimistic concurrency, agent writes — and records
   into the VCS only at explicit points; it is never a second history.
2. **One exact-byte identity: `(sha256, byteLength)`.** Every identity that leaves PatchWork or
   is recorded as provenance — clone bases, merge bases, build inputs and outputs, plugin
   admission (already) — is the lowercase SHA-256 of the exact bytes plus their length,
   Modfolio's `(rawSha256, rawByteLength)`. Manifests of such identities use Modfolio's
   `snapshot-json-v1` canonical encoding. BLAKE3 remains an internal dedupe key of the session
   store and never appears in provenance.
3. **The Work Space is an ACF.** *(Superseded by Amendment 1 below: the definition is a config
   file, `patchwork.workspace.json`, and the Work Space ACF is a view built from it.)*
   `patchwork.workspace.acf` describes groups, roots (primary or
   reference), their repositories and the Stitches between roots (the plugins repository builds
   against PatchWork's crates: that is a cross-root Stitch). Its types belong to PatchWork's own
   built-in plugin (`patchwork`, ADR 0017), so the Work Space loads before any plugin is found;
   `patchwork.workspace.json` keeps loading as an older form. Each root's own architecture
   ACFs stay where they are; the Work Space ACF places and links them.
4. **Clone = a fork narrowed to a selection.** *(Default amended by ADR 0020, proposed: the
   click-to-clone default copies the closure in; a pack not qualified by ADR 0020's three gates
   offers this decision's clone as an **advisory** clone, unknowns listed at E0.)* Cloning
   selected Systems creates a new primary
   root with its **own, independent history** holding only the selection's bytes (whole files,
   and items cut by the language pack), plus a provenance record: origin root, origin change
   (JJ change id and commit), and the exact-byte identity of every file and item it took. Each
   outbound dependency is either copied in or referenced back across a cross-root Stitch, as
   the user chooses in the plan. Unknowns the pack cannot cut are listed, never hidden. The
   clone is done when its build and tests pass as a Run.
5. **Merge, never rebase.** Bringing a clone back is a three-way merge computed at run time
   from whole inputs: base (the provenance bytes), ours (the origin now), theirs (the clone).
   No operation rewrites a recorded change. A **merge preview** comes first and shows item
   conflicts, new crossings, stale evidence and the tests to re-run; a conflict refuses the
   merge and is returned for resolution in the clone (which merges the origin's new state in,
   again without rebasing). A clean merge lands as a new change in the origin naming the
   clone's change ids. Language packs provide item-level merge as **merge plugins**, the role
   Modfolio's merge plugin system gives its Source merge engine.
6. **Architecture and evidence gate every merge.** The merged ACF must pass `patchwork check`
   before anything is written: a clone cannot widen its System's boundary unnoticed. Evidence
   about the merged code is marked stale; the preview proposes the re-runs (blast radius on the
   merged diff).
7. **Build targets are language-pack data; builds are Runs.** A pack declares what a root or
   System builds (a package, a library copied into a plugin's `bin/`, an application) and
   returns a build plan, as the isolated Build job does today, but without facades. Selecting
   several Systems or roots orders their builds by the cross-root Stitches and runs them as one
   bounded Run (ADR 0008) that streams in the UI and attaches its result to each System. Builds
   write only to PatchWork-owned output folders, never to a folder a running program holds.
8. **Launch starts programs PatchWork owns.** A target may declare itself launchable; launching
   starts it as a process PatchWork owns and can stop (the `run.targets-owned` rule). A build
   of PatchWork itself goes to its own output folder and offers a restart. A rebuilt native
   plugin goes back to *pending* (ADR 0017): PatchWork may offer "allow the build you just
   made", but allowing is always the user's click.
9. **Modfolio is the remote.** When Modfolio's Source system exists, pushing a primary root
   goes there through the JJ client. Git remotes (GitHub) keep working through JJ's Git
   backend. PatchWork's ACFs travel as ordinary source files in the repository; whether and how
   evidence travels is decided at Modfolio's Source design gate, never by generalizing a
   Modfolio pipeline. Pushing is always the user's explicit action.

## Consequences

- New Systems: `sys.vcs` (the JJ/Git adapter and provenance), and the clone, merge, make and
  launch services under `sys.isolate` / `sys.run`; their Stitches go into
  `architecture/patchwork.acf` when they are built.
- New rule ids (contract when built): `vcs.no-rewrite`, `vcs.exact-bytes`,
  `clone.provenance-exact`, `clone.references-untouched`, `merge.previewed`,
  `merge.architecture-checked`, `merge.evidence-stale`, `make.owned-output`, `launch.owned`,
  `push.explicit`.
- Jujutsu becomes a runtime requirement for clone and merge (not for anything else); PatchWork
  reports clearly when `jj` is missing.
- Version control semantics that Modfolio decides at its Source design gate (projected
  identities for partial views, hidden/public commits, tags, landing queues) are adopted from
  there, not invented here. PatchWork's clone is the local case of a Modfolio fork.

## Amendment 1 (2026-11-01, accepted): the definition is a config file

Decision 3 is narrowed. The Work Space is **defined** by `patchwork.workspace.json`, a plain,
versioned, bounded config file (Nif Kit's profiles, the loader's existing grouped form plus
`description`, `tests` and `stitches`), not by an ACF. ACF files are for visuals and code
mapping, and ADR 0019 makes ACF binary with JSON only as import/export, so a definition kept as
ACF would stop being hand-editable. What stays an ACF:

- **The view.** The Work Space is still *shown and checked* as an ACF of the built-in `core.*`
  view types (`core.workspace`, `core.group`, `core.root`, `core.repo`, `core.acf`), built from
  the config in memory and read-only; node ids are unchanged.
- **The Stitches between repositories** live in an ordinary ACF the config names
  (`stitches`: `architecture/workspace.acf`), between ids qualified by root, so
  `workspace.crossing-declared` and the mount rule (Lean `Mount.lean`) are unchanged.

`patchwork.workspace.acf` becomes a retired form: still read when a folder has no
`patchwork.workspace.json` (reported as `workspace.definition`), converted by
`patchwork workspace --migrate` *(since removed: AGENTS rule 10)*, and removed one release later. Design:
[clone-merge-build §3](../design/clone-merge-build.md#3-the-work-space-definition-amended-2026-11-01-a-config-file-viewed-as-an-acf).

## Amendment 2 (2026-11-02, owner decision): one Work Space ACF across repositories

The Work Space's repositories are one program that calls itself across a repository line (the
plugins call PatchWork's crates through the plugin API), so separate architecture files hid the
calls that matter. The config names **one authored Work Space ACF** (`acf`:
`architecture/workspace.acf`) that holds every System, Group, Stitch and Endpoint of every
primary root; roots no longer list their own `architecture`, and there is no separate Stitches
ACF (`stitches`). A System claims files in another primary root with a **root-qualified path**
(`acf:**`; a bare path is the Work Space ACF's own root; a root id is never a language
pack's selector prefix such as `rust`). Any ACF maps the roots its claims name; the Work Space ACF
maps every primary root. The language pack indexes every
primary root in one pass, so a call from one repository into another is an ordinary crossing,
checked against Stitches and Endpoints like any other (`stitch.crossing-declared`,
`stitch.endpoint-missing`). A crate found in two roots has ambiguous item paths: its items are
left unbound and reported, never bound to one side. Reference roots stay out of the ACF. The view of the definition
(Amendment 1) still shows groups and repositories (where Rebuild and Launch are); the repository
holding the Work Space ACF links it as its ACF, and other repositories link none. Isolated builds
(E1) build only crates of that home repository for now. A definition without `acf` keeps the per-repository form of Amendment 1 (read, checked
and viewed as before), so other Work Spaces are unaffected. Design:
[patchscript-acf-runtime §14](../design/patchscript-acf-runtime.md#14-one-acf-for-the-whole-work-space-owner-direction-2026-11-02-shape-proposed).

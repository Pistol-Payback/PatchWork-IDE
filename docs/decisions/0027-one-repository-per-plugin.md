# ADR 0027: One repository per plugin

- **Status:** accepted (owner, 2026-11-04). Decision 9 amended the same day: the Work Space's files are the app's.
- **Amended by:** ADR 0029 (the `Plugins` folder replaces decision 2; three of these plugins are built in, three removed).
- **Replaces:** ADR 0016 decision 2 (the default plugins as one repository). **Amends:** ADR 0025 decision 7 (one gate).
- **Refines:** ADR 0017 (the master registry), ADR 0018 (the one Work Space ACF).
- **Amended by:** ADR 0028, accepted direction, not built (decisions 2 and 9: a Work Space root).

## Context

The default plugins shared one repository, `J:\PatchWork-Plugins`: nine plugin folders, one Cargo workspace and lock file,
shared build scripts and one gate. A plugin is the unit people extend, clone and version, so a repository of nine can't
give any of them a history, a release or a branch of its own. "Plugins" is how they're arranged, not what they are.

## Decisions

1. **Every default plugin is a git repository of its own**, with its `plugin.json` at the top and its history kept.
2. **One root folder holds them, flat.** PatchWork and each plugin are direct children of `J:\PatchWork-Root`, so
   `../PatchWork` is the same path from every plugin. The folder isn't a repository.

   ```text
   J:\PatchWork-Root\
     PatchWork\
     acf\  patchwork-architecture\  patchwork-code\  patchwork-default-scripts\
     patchwork-distributed\  patchwork-evidence\  patchwork-flow\  patchwork-rust\  patchwork-testing\
   ```

3. **Plugins is a Work Space group, and nothing else.** `patchwork.workspace.json` has one primary root per plugin under
   the **Plugins** group, its id the plugin's id, each with its own `build` recipe. A data plugin's recipe has no steps,
   and its output is itself.
4. **A root may be a plugin.** A folder with a `plugin.json` is that one plugin, for `pw_plugins::load`,
   `Workspace::plugin_dirs` and the Rebuild alike. A folder holding plugin folders still works as before.
5. **The Work Space ACF claims each root by its id:** `acf:**`, `patchwork-rust:native/qualification/**`. A root qualifier
   is a glob segment of its own. Each plugin's System claims its whole repository, so no shared tooling System remains.
6. **Each plugin tests itself** (owner, 2026-11-04). A plugin with code is a Cargo workspace with its own lock file and
   `build` scripts, and every plugin has a `check.ps1` / `check.sh`: a plugin's gate is its own fmt, clippy, tests and
   release build, then PatchWork's CLI loading it from a gate-only store. **PatchWork's gate never runs a plugin's own
   tests**: it builds the one plugin program it needs, the Rust pack.
7. **Testing across repositories is Work Space testing,** in scripts (ADR 0025). Until that script exists,
   `scripts/plugins-gate.ps1` / `.sh` in PatchWork holds the shared steps: given a plugin it's that plugin's gate, and
   with none it gates every root in the Plugins group, then runs the built libraries together. A plugin's `check` is one
   line calling it. A test that starts in one repository and loads another stays an ordinary test there (ADR 0025 decision
   11): `patchwork-architecture`'s tests name `../acf/native` and `../patchwork-rust/native` as development dependencies.
8. **Tests find the other plugins through the Work Space,** never by a path that assumes a shared folder.
9. **The IDE owns the Work Space's files** (owner, 2026-11-04). `patchwork.workspace.json` and the reference list are the
   app's configuration, kept in its portable data folder at `data/workspaces/<name>/`, with absolute paths to the roots.
   No repository carries them. The researched clones are kept once, in `J:\PatchWork-Root\references`, and the
   definition names that folder. A folder inside a primary root opens that Work Space through the app's preferences.
   A tool built from a repository has another data folder, so `PW_WORKSPACE` names the definition; `.cargo/config.toml`
   and the gates point it at the test copy's. A git worktree beneath a root stands in for that root.

## Consequences

- Building or testing a plugin needs its siblings beside it, as the Work Space places them. `--root-path` / `PW_ROOTS`
  still moves a root for one run, and a worktree sets `PW_WORKSPACE` to the absolute path.
- Each app copy has its own data folder. The test copy, `J:\PatchWork-Test\New`, holds the definition the repositories'
  tools read, and a Rebuild keeps it (`keep: ["data"]`). Deleting that folder loses it.
- The definition and the reference list have no git history and no remote. A clone of PatchWork alone, with no app
  naming it, is a Work Space of one root.
- `J:\PatchWork-Test` stays where it is, so the Work Space's `tests` path is `../../PatchWork-Test`.
- The history of the old repository's shared files (`Cargo.toml`, the scripts) isn't in any plugin's history. A commit
  that touched several plugins appears in each, holding that plugin's part.
- Each repository has a private GitHub remote (`Pistol-Payback/<name>`). The old repository's combined history is a
  mirror on the backup drive, `B:\PatchWork-Backups\PatchWork-Plugins-archive.git`.
- PatchWork reached the root as a fresh clone, not a move. `J:\PatchWork` and `J:\PatchWork-Plugins` stay as they were,
  with their worktrees and the pre-split `main`, until the owner says they can go. New work starts from
  `J:\PatchWork-Root`.

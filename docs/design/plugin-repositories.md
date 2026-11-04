# One repository per plugin

**Status: proposed (2026-11-04), for the owner's review. Nothing here is built.** It replaces ADR 0016 decision 2, and
the single `plugins` root of ADR 0018. An ADR follows once this is agreed.

Each default plugin becomes its own git repository. "Plugins" stays what the owner means by it: a group in the Work
Space, which keeps them together in the IDE.

## What's there today

`J:\PatchWork-Plugins` is one git repository with no remote. It holds nine plugin folders, one Cargo workspace and lock
file, shared build scripts and one gate. `patchwork.workspace.json` has one root for it, `plugins`, and the Work Space
ACF claims its files as `plugins:<plugin>/…`.

Three plugins have Rust code: `acf`, `patchwork-architecture` and `patchwork-rust`. The other six are data and scripts.

## The layout

```text
J:\PatchWork\                     a repository
J:\PatchWork-Plugins\             a plain folder: no .git, no files of its own
  acf\                            a repository; plugin.json at its top
  patchwork-architecture\         a repository
  patchwork-code\                 a repository
  patchwork-default-scripts\      a repository
  patchwork-distributed\          a repository
  patchwork-evidence\             a repository
  patchwork-flow\                 a repository
  patchwork-rust\                 a repository
  patchwork-testing\              a repository
```

The folder keeps the plugins in one place on disk, as the group does in the IDE, and nothing depends on it being there
except the paths in the Work Space definition.

## What changes

| Area | Today | Then |
|---|---|---|
| Work Space definition | One `plugins` root | A root per plugin in the Plugins group, its id the plugin's id, at `../PatchWork-Plugins/<plugin>` |
| Claims in the Work Space ACF | `plugins:acf/**` | `acf:**`, through `patchwork acf set` |
| Finding plugins | A root that holds plugin folders; `pw_plugins::load` reads a folder of plugin folders | Also a root that is a plugin: `load`, `Workspace::plugin_dirs` and `make.rs`'s `plugin_folders` accept a folder holding `plugin.json` itself |
| Rebuild | One recipe, `{"plugins": true}` copies every folder | A recipe per root. A data plugin has no steps, and its output is itself |
| Cargo | One workspace and lock file | Each of the three code plugins is a workspace of its own, with its own `Cargo.lock`. Paths to PatchWork become `../../PatchWork/crates/…` |
| Plugin to plugin in tests | `pw-plugin-acf` and `pw-pack-rust` are workspace members | `patchwork-architecture`'s tests name them by path: `../acf/native`, `../patchwork-rust/native` (ADR 0025 decision 11) |
| Pack identity | `build.rs` digests `../../Cargo.lock` | Unchanged: the path now means that plugin's own lock file |
| Tests' paths | `../PatchWork` from the repository's top | `../../PatchWork` |
| Build scripts | One `build.ps1` and `build.sh` | One pair per code plugin, placing its own output in `bin/` |
| CLI and desktop tests | Build `../PatchWork-Plugins/Cargo.toml` | Build `../PatchWork-Plugins/patchwork-rust/Cargo.toml` |
| Shared tooling System | `sys.plugins-tooling` claims the shared files | Removed: each plugin's System claims its whole repository |
| Each repository | Shares `.gitignore` and `.gitattributes` | Has its own: `* text=auto eol=lf`, and ignores `bin/`, `target/`, `.patchwork/` |

## The gate

**Testing is plugin by plugin (owner, 2026-11-04).** Each plugin tests itself, in its own repository. Testing across
repositories belongs to scripts and the Work Space's testing systems ([ADR 0025](../decisions/0025-patchscript-is-the-test-harness.md)),
not to any one plugin's gate.

The Plugins gate does two things today: it tests the code, and it loads the plugins through PatchWork's CLI.

- **A plugin's tests** go with it: each code plugin has a `check.ps1` and `check.sh` for fmt, clippy, tests and its
  release build. `patchwork-rust/native/qualification` stays in its repository, since it starts there.
- **Loading the plugins together** is Work Space testing. Until the gate is a script, PatchWork's gate holds it: it builds
  each root by its recipe, allows the programs and libraries in its own store, and runs the load, scene and function
  steps, with a check that every root's plugin loads cleanly, which covers the data plugins.
- **PatchWork's gate never runs a plugin's own tests.** That changes
  [step 2 of the order](cross-repo-testing.md#order) and ADR 0025 decision 7, which have one gate run every root's tests:
  the Work Space's gate script runs them instead, and they follow in the same change.

`patchwork-architecture/native/tests/host.rs` links `acf` and the Rust pack to test the plugins together. It's a test
across repositories, so it moves to Work Space testing. Until that exists, it stays as ADR 0025 decision 11 allows: an
ordinary test that loads the others by path.

## History

Each repository is cut from the old one with `git subtree split --prefix=<plugin>`, so it keeps its folder's commits. The
history of the shared files stays in the archive below.

The old `.git` is kept, not deleted: it's the only copy, since there's no remote. It moves to
`J:\PatchWork-Plugins-archive.git` once nothing has a worktree on it.

## What has to happen first

| Open work | In Plugins | In PatchWork | Why it matters |
|---|---|---|---|
| `acf-render-overhaul` | 3 commits, 5 plugins | 4 commits, edits the ACF | Its Plugins branch doesn't exist after the cut |
| `patchscript-engine` | 3 commits, 3 plugins and the lock file, 1 behind `main` | 20 commits, 4 behind, edits the ACF | The same |
| `claude/rust-language-plugin-4ba706` | none | 8 commits (ADR 0026), edits the ACF | Conflicts on the rewritten claims |

These land before the cut. Otherwise each commit has to be carried across by hand into split repositories, and every
Work Space ACF edit conflicts with the rewritten claims. Six other sessions' pair checkouts have worktrees on the old
repository, and they're removed with the cut.

The pair checkout changes too: `target/pair/PatchWork-Plugins` becomes a plain folder holding a worktree of each plugin.

## Order of the work

1. Land the open work above.
2. PatchWork accepts a root that is a plugin, while the old layout still works, and the Work Space definition is the
   only thing that names the new roots.
3. Cut the nine repositories in `target/pair`, with Cargo, scripts and paths changed in each. The gates pass there.
4. Land PatchWork's change: the definition, the claims, the gate, the docs and ADR.
5. In `J:\PatchWork-Plugins`, replace the folder's contents with the nine repositories and archive the old `.git`.

Step 5 is the one that's hard to undo, and it needs no other session working in that repository.

## Not decided here

- Remotes. There are none today, and this adds none.
- Whether a user's own plugin must be a repository. Nothing in PatchWork requires it.

# ADR 0025: PatchScript is the test harness

- **Status:** accepted direction (owner, 2026-11-04). Not built: until each step lands,
  [evidence](../contracts/evidence.md#runs-adr-0008) describes what runs today.
- **Refines:** ADR 0005 (isolated verification), ADR 0008 (Runs), ADR 0017 (the master registry), ADR 0018
  (Work Spaces). **Replaces** the rule that PatchWork "neither compiles nor tests" its default plugins (ADR 0016,
  [plugins](../contracts/plugins.md#default-plugins-the-patchwork-plugins-repository)).
- **Design:** [cross-repo-testing](../design/cross-repo-testing.md).

## Context

Code facts span the Work Space: a System claims `plugins:…` code, and a call from one repository into another
resolves. Execution doesn't. A Run has one root, its suites are a closed enum compiled into `pw-run`, the
gates are shell scripts in each repository, and PatchScript can't start anything. A new tool such as ZAP
means core code, and testing PatchWork with its plugins means two scripts agreeing by hand.

PatchWork's gate doesn't run plugin code at all: it loads the default plugins' data and stops there. So the plugins,
the API's main users, aren't what a change to the API is checked against. While the Rust pack became a plugin,
PatchWork's gate passed and PatchWork-Plugins' gate then failed three times on the same work.

The pieces that should do this already exist. A Work Space says which repositories belong together. Plugins
register functions. The registry exposes every function to both PatchScript and the CLI.

## Decision

1. **A testing capability is a registered function.** ZAP, fuzzing, a language's tests and Lean proofs are
   functions their plugins register, such as `zap:scan` and `rust:test`. The core names none of them.

2. **One function, two ways to reach it.** The registry exposes it to scripts and the CLI alike, so nothing is
   written twice. `patchwork call zap:scan` is a single use. **PatchScript is the repeat harness:** anything run
   more than once, across roots, in a matrix or as a gate is a script.

3. **Language plugins are no different.** A language pack's methods register as functions too (`rust:cut`,
   `rust:build`, `rust:test`), forwarded to its process over the pack protocol. The IDE calls them as it calls
   any plugin's, and `pw-run` loses its cargo knowledge. The Rust pack lives in PatchWork-Plugins, a plugin like the
   others: nothing about it needs to be in PatchWork.

4. **A Work Space is the unit of a run, and a run's home is where it starts.** A run spans the roots its selection
   reaches, under one snapshot of all of them. No repository is special: the "main" repository is whichever one the
   test starts from. The Work Space resolves those roots for the build as well as for reading, so sibling paths stop
   being a layout rule.

5. **Scripts gain execution through declared consent, not authority.** A `Scope Run` action declares
   `execute: true`, and the user grants it. It then calls admitted `execute` functions; it still has no
   process, file or network authority of its own. Preview runs nothing.

6. **`pw-run` keeps orchestration.** Selection, snapshots, sandboxing, attribution to Systems, statistics and
   stored evidence stay there. Evidence stays honest however a function was reached.

7. **The gate covers the whole Work Space.** There's one gate, and it's the same from any repository: it builds the
   default plugins, loads their real libraries and programs, and runs their tests with PatchWork's own. A change
   that breaks a plugin fails where the change is made. It becomes a script; `check` shrinks to building a CLI and
   running it. **PatchWork's production code still never links a plugin.** Its tests and gate run them.

8. **A selection comes from an ACF.** Scripts operate on ACF files, and an ACF can represent the Work Space, so
   what a script tests is a selection of blocks in one: a whole Work Space, or isolated Systems from any repository.

9. **A test goes where it starts.** An internal interaction between two repositories, which no user reaches, is an
   ordinary test in the repository that starts it, or in a Work Space root. It may load the other repository as a
   library and read the result: nothing registers. Registering is only for what a script drives across
   repositories.

10. **A test plugin holds the API to its contract.** It uses every surface a plugin can reach on purpose, so a broken
    API fails by name, not as a side effect in a default plugin.

11. **Development material never reaches production users.** A plugin may carry test scripts and test functions, but
    they're marked as development, left out of what's installed, and not loaded outside a test run.

## Consequences

- `Suite` and its per-tool modules go. Rule 10 allows the direct change.
- ZAP moving out with no core change is the proof that this works.
- A plugin needs a stable contract for suite functions: what it receives and what it returns.
- `execute` in a script is a new way to run code. It stays narrower than the CLI: an action declares it, the user
  grants it by the script's exact bytes, and it's never available in preview.
- Registered test functions are a new thing a plugin can carry by mistake, so shipping one has to fail a build,
  not rely on care.
- A gate needs the Work Space's roots. A root it can't reach fails the gate; it's never a smaller pass.
- The gate depends on PatchScript working, so the bootstrap step stays outside it: building the CLI that runs
  the script.
- The `tool` component (ADR 0005) stops being a second path into runs. It may stay as a data-only way to
  declare a function.

## Not decided here

- Whether an action's `execute` grant is by exact bytes per script, as the design proposes, or per plugin.
- Whether `Block` and `File` scopes may ever execute. The design allows only `Run`.
- Whether a Work Space may pin the commit of each root for a reproducible run, or only record it.

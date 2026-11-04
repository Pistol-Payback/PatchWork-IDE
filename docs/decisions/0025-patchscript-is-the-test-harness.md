# ADR 0025: PatchScript is the test harness

- **Status:** accepted direction (owner, 2026-11-04). Step 1 is built (decision 3's move), and so is the script's side
  (decisions 5, 8 and 14: [patchscript](../contracts/patchscript.md)); until each later step lands,
  [evidence](../contracts/evidence.md#runs-adr-0008) describes what runs today.
- **Refines:** ADR 0005 (isolated verification), ADR 0008 (Runs), ADR 0017 (the master registry), ADR 0018
  (Work Spaces). **Replaces** the rule that PatchWork "neither compiles nor tests" its default plugins (ADR 0016,
  [plugins](../contracts/plugins.md#default-plugins)).
- **Amended by:** ADR 0027 (decision 7: each plugin tests itself; PatchWork's gate never runs a plugin's own tests).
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
   any plugin's, and `pw-run` loses its cargo knowledge. The Rust pack lives in its own repository, a plugin like the
   others: nothing about it needs to be in PatchWork.

4. **A Work Space is the unit of a run, and a run's home is where it starts.** A run spans the roots its selection
   reaches. No repository is special: the "main" repository is whichever one the test starts from. **A run executes
   a captured copy of those roots, laid out as the Work Space defines them**, so what's tested is what's recorded, and
   sibling paths resolve to the selected checkouts wherever they really are.

5. **Scripts gain execution through declared consent, not authority.** An action declares `execute: true`, and the user grants it, by the exact bytes of the script and every function source it loads, and at
   block scope for the block types it may run on. It then calls admitted `execute` functions; it still has no
   process, file or network authority of its own. Preview runs nothing. Unattended runs use a committed approval
   record, and no environment variable ever grants execution.

6. **The script owns the policy; the runtime owns the facts.** A script decides what must run, checks coverage and
   results, reports errors and warnings on its console, and declares the verdict. `pw-run` owns capture, supervised
   execution, attribution, statistics and evidence. A script can decide what a result means, and can't change what
   was recorded. **One fact is outside the script:** an action declares the suites it requires, per root, and a
   required suite that was never started leaves the run `inconclusive`, whatever the script said.

7. **A Work Space gate covers the whole Work Space** (amended by ADR 0027). Each plugin tests itself in its own
   repository, and PatchWork's gate never runs a plugin's own tests. The Work Space's gate script builds the default
   plugins, loads their real libraries and programs, and runs every root's tests, so a change that breaks a plugin
   fails before it lands. Until it's a script, `scripts/plugins-gate` holds it. **PatchWork's production code still
   never links a plugin.** Its tests and gate may run one.

8. **A run has one outcome, and the exit status follows it.** Console messages are structured, and an error has an
   explicit relationship to the outcome. A run passes only if the script finished, reported no error it left
   unhandled, waited for everything it started, and declared a pass. Nothing searches log text, and a script that
   crashes after printing something positive hasn't passed.

9. **Execution is supervised.** An `execute` function that a run starts is a worker process with a deadline, so a
   hanging tool can be killed along with everything it started. It stays inside rule 8: process trees are
   handled through standard, safe means, and the design states their limits.

10. **A selection comes from an ACF.** Scripts operate on ACF files, and an ACF can represent the Work Space, so
   what a script tests is a selection of blocks in one: a whole Work Space, or isolated Systems from any repository.

11. **A test goes where it starts.** An internal interaction between two repositories, which no user reaches, is an
   ordinary test in the repository that starts it, or in a Work Space root. It may load the other repository as a
   library and read the result: nothing registers. Registering is only for what a script drives across
   repositories.

12. **A test plugin holds the API to its contract.** It uses every surface a plugin can reach on purpose, so a broken
    API fails by name, not as a side effect in a default plugin.

13. **Development material never reaches production users.** A plugin may carry test scripts and test functions, but
    they're marked as development, left out of what's installed, and not loaded outside a test run.

14. **Scopes are the unit of parallel work.** `Scope File` and `Scope Block` are parallel boundaries, as in Nif Kit: each
    captured file or block is its own job, with its own candidate and workers. So selecting every Endpoint in a repository
    and running a script at block scope fuzzes them all. `Scope Run` and `Scope Function` stay sequential. Scope gives
    the boundary, and isolation still has to hold: work that can't show it runs sequentially, in captured order.

15. **Scripts reach compiled code through one `CallHandle`.** A plugin or test crate registers precompiled wrappers in
    a handle catalogue of their own, apart from the function registry, so a script can drive code as a plugin, server
    or service would. The wrapper owns everything language-specific. The script gets language-neutral values and
    diagnostics, and decides what they mean.

## Consequences

- `Suite` and its per-tool modules go. Rule 10 allows the direct change.
- ZAP moving out with no core change is the proof that this works.
- A plugin needs a stable contract for suite functions: what it receives and what it returns.
- `execute` in a script is a new way to run code. It stays narrower than the CLI: an action declares it, the user
  grants it by the bytes of its whole source, and it's never available in preview.
- The verdict is the script's, within what the action declares it must run. A script can't pass by skipping a required
  suite. It can still pass by treating a poor result as good: that's policy, and it's reviewed with the script.
- A committed approval is only as strong as the repository's review, since anyone who can commit could change it.
- Capturing costs a copy of each root's sources per run. It's reused between runs, so a build stays incremental.
- Registered test functions are a new thing a plugin can carry by mistake, so shipping one has to fail a build,
  not rely on care.
- A gate needs the Work Space's roots. A root it can't reach fails the gate; it's never a smaller pass.
- Handles are development material, like the tests they serve, and go through the same admission and execution
  controls as any function: `CallHandle` is not a way around them.
- The gate depends on PatchScript working, so the bootstrap step stays outside it: building the CLI that runs
  the script.
- The `tool` component (ADR 0005) stops being a second path into runs. It may stay as a data-only way to
  declare a function.
- Review (Astra, 2026-11-04) found these in today's code, which this replaces: `patchwork:script_run` returns success
  when a script failed, and a Run computes its snapshot after its suites, reading an unreadable file as empty.

## Not decided here

- Whether an unattended approval needs a signature, once there's CI to run under.

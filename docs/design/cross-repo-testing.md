# Cross-repository testing

**Status: design for [ADR 0025](../decisions/0025-patchscript-is-the-test-harness.md), accepted direction (owner,
2026-11-04). Not built.** How PatchWork tests across repositories and plugins, with PatchScript as the repeat
harness and the CLI for single calls.

## The shape

Every capability is one registered function, reached two ways:

```text
                      ┌─ patchwork call zap:scan …      a single use
registered function ──┤
                      └─ script: zap:scan(…)            repeated, across roots, in a matrix, as a gate
```

| Layer | Owns | Example |
|---|---|---|
| Plugin | What a tool does: running it and reading its output | `zap:scan`, `rust:test`, `lean:proofs` |
| `pw-run` | What a run is: selection, snapshot, sandbox, attribution, statistics, evidence | `run:start` |
| PatchScript | What to run, in what order, how many times | `scripts/gate.pws` |
| Work Space | Which repositories belong together, and where they are | `patchwork.workspace.json` |

## Where a test lives

The "main" repository is wherever a test starts. There are two kinds of test across repositories, and only the
second touches the registry.

| | An internal interaction | Tests across repositories |
|---|---|---|
| **For** | Something between repositories no user reaches: repository A with B loaded as a library | Running many tests, or the same tests on several Systems |
| **Lives in** | The repository that starts it, or a Work Space root of tests | Each test stays in its repository; a script drives them |
| **Runs as** | An ordinary test of that repository: `rust:test` on its unit | Registered functions, called from a script |
| **Registers** | Nothing | A development function (§6) |
| **Needs from the Work Space** | Where B's build is (§2), and consent for B's library (§6) | The same, for every root |

A test of the first kind starts in A, loads B and sees the results, as PatchWork-Plugins' tests do with its plugin
libraries today. It stays a plain test, and it's reported on A's System and on the Stitch to B when one applies.

**What's under test comes from an ACF.** Scripts operate on ACF files, and an ACF can represent the Work Space: the
Work Space ACF maps every primary root, and `Workspace::view` builds a view of the roots themselves. So a selection is
blocks: every root, one repository's Systems, or isolated Systems with their Stitches stubbed by a `testing.session`.
A script reads the same ACF whichever repository started it.

## What runs today

| | Today | Where |
|---|---|---|
| Code facts | Span every primary root | `pw_index::workspace_facts` |
| Tests | One root: a crate's `plugins:…` folder is joined onto `Options.root`, which isn't a path | [tests.rs](../../crates/pw-run/src/tests.rs), `manifest` |
| Suites | A closed enum of five, with their tools' code in `pw-run` | `pw_run::Suite` |
| Snapshot | One root | `pw_run::snapshot` |
| Build layout | Plugins reach PatchWork by the path `../PatchWork/crates/…`, which `--root-path` can't move | `PatchWork-Plugins/Cargo.toml` |
| Scripts | Call `read` and `derive` functions only (`script.write-function`) | [patchscript](../contracts/patchscript.md#registered-functions) |
| Language packs | Fixed methods, one pack per process, reached through `pw_index::pack` | [language-packs](language-packs.md) |
| Long runs | `island:run` and `island:status`, registered from the CLI because `pw-run` is there | `apps/cli/src/islands.rs` |
| Gates | `check.ps1` and `check.sh` in each repository | |

## 1. A run spans roots

`Options.root` goes. A run takes the Work Space and a selection, and each unit of work carries its root.

- **A unit** is what a suite function runs: a qualified location (`plugins:acf/native`), resolved to its root by
  the Work Space, never joined onto one.
- **The snapshot** is one digest over every root the selection reaches, with each root's commit and dirty state.
  Evidence is stale when any input differs, as it is today per file.
- **Attribution** maps qualified locations to Systems. `Context::system_of_location` takes the qualified form.
- **A root missing from the Work Space** is a stated limit on the run, never a silently smaller run.

## 2. The Work Space resolves builds

A Work Space already says where its roots are, and `--root-path` moves them for reading. A build needs the same
answer. For each run, the language plugin writes a build overlay from the Work Space's resolved roots, so
PatchWork-Plugins builds against whichever PatchWork the Work Space names.

For Rust that's a generated cargo config with `[patch]` entries, in the run's own folder, leaving the repositories
untouched. The manifests can keep their sibling paths as the default for someone building by hand.

This makes any clone, branch or worktree testable without arranging folders.

## 3. A suite function

A suite is a registered function with `effects: execute` and a declared contract:

```text
input   { units, policies, budget, seed, out }
result  { results: List<Result>, limits, tool: { name, version } }
Result  { id, status, location?, stitch?, durationMs?, detail? }
```

- `status` is `passed`, `failed`, `skipped` or `unknown`. A tool that couldn't tell says `unknown`.
- `location` is qualified, so a cargo failure and a ZAP alert land on a System the same way.
- `out` is the run's folder. The function never chooses its own scope: `units` is what it was given.
- A function declares `suite: { kinds: ["security"], accepts: [...] }`, so the IDE can list suites from the registry
  and a run can say which applied.
- Called on its own, with no run, it answers the same way and stores nothing: that's `patchwork call`.

`pw-run` wraps it: `run:start` takes a selection and a suite function, sets up the sandbox and snapshot, calls it,
attributes the results and stores the evidence. A script's repeats are separate calls in one `run:session`, so
flakiness and statistics read across them as today's `repeat` does.

`Suite`, `tests.rs`, `fuzz.rs`, `zap.rs`, `faults.rs` and `proofs.rs` leave `pw-run`. Fault injection is a policy on
Stitches, so it stays in the core and takes a suite to drive it.

## 4. Language plugins register functions

`initialize` declares a pack's methods with typed parameters and effects. At load, the host registers each one, for
an admitted pack, as `<plugin>:<method>`, forwarded over the protocol:

| Function | Today | Effects |
|---|---|---|
| `rust:cut` | The pack's `cut` | `read` |
| `rust:symbols` | The pack's `symbols` | `execute`: runs build scripts |
| `rust:build` | The pack's `build` | `execute` |
| `rust:test` | `pw-run`'s `tests.rs`: `cargo test`, reading libtest output | `execute` |

A host call names the language or the root and is routed, replacing the one pack per process. `sys.index` still
speaks the protocol for facts, through the same dispatch.

The Rust pack is in PatchWork-Plugins by this point, so these register like any plugin's functions.

## 5. Scripts that execute

A `Scope Run` action declares it, in the manifest:

```json
{ "id": "gate", "title": "Gate", "source": "scripts/gate.pws", "scope": "run", "blockTypes": ["All"], "execute": true }
```

- **Consent:** the user allows the script's exact bytes, as for native code, and the store records it. A changed
  script is undecided again. An agent never decides. A test copy's Rebuild allows its own, as it does for libraries.
- **Calling:** only with `execute: true` may a script call `execute` functions. Others still get
  `script.write-function`. `Block` and `File` scopes never do.
- **Preview** calls no `execute` function, and reports which it would have called.
- **Waiting:** `run:start` returns a handle, and `run:wait` suspends the script without spending VM steps, as a
  tool's run isn't the script's work. Budgets cover steps, and a run's wall clock is its own bound.
- **Cancelling** stops the script between slices and cancels its running function.
- **Refused or failed:** a function that isn't admitted is a result the script can read, so a gate can say what it
  couldn't run. A script can't turn an `unknown` into a pass: the run stores what the function returned.

```text
Scope Run

let Roots = patchwork:roots()
foreach Root in Roots
    let Lint = run:start("rust:lint", Root)
    let Tests = run:start("rust:test", Root, repeat: 3)
    run:wait(Lint)
    run:wait(Tests)
end
run:start("lean:proofs", "patchwork")
run:require(run:session())
```

## 6. A run's plugins, and what ships

A test of PatchWork with its plugins needs exactly the plugins it built, not whatever the user has. A run can name
an **execution base**: a store of its own under the run's folder, holding the plugin builds it made, allowed by their
exact bytes. The user's store is never read. This is what both gates and the Rebuild's install step do by hand.

**Development material stays out of production.** A plugin can carry test scripts and test functions, as long as no
production user gets them. Three layers hold that, so no single mistake exposes one:

| Layer | Rule |
|---|---|
| **Marked** | A `scripts` component or a native function declares `"audience": "development"`. Native test functions sit behind a cargo feature the release build leaves off, so the shipped library has different bytes |
| **Not shipped** | Rebuild's plugin output leaves development components out, and builds without the feature. This covers `New` and `Base`, since a test copy should match what users get |
| **Not loaded** | The host registers development material only inside an execution base. Anywhere else it's absent: not listed by `patchwork functions`, the Scripts tab or MCP, and a call says it doesn't exist |

A test holds the output to it: `make.development-excluded` fails a build whose output contains a development
component or function.

## 7. The gate

There's one gate, the same from any repository. It covers the whole Work Space:

| It | So that |
|---|---|
| Builds every root's plugins, with their libraries and programs | A change that stops a plugin compiling fails where it's made |
| Loads the real builds into an execution base | Loading, admission and the ABI are exercised, not stood in for |
| Runs every root's tests, with the plugins loaded | A behaviour change a plugin depended on fails |
| Runs the API test plugin (§8) | A broken surface fails by name |
| Checks the Work Space's ACF with the pack's facts | Architecture is checked against all the code |

This replaces the rule that PatchWork "neither compiles nor tests" its default plugins. The line that stays:
**PatchWork's production code never links a plugin.** A test may run one, by loading it as a user's PatchWork would.
PatchWork's own tests of generic behaviour keep a stub pack, so they say what they're testing.

Each repository's `check.ps1` and `check.sh` shrink to:

1. Build the CLI, with the toolchain's own steps.
2. Run `patchwork call patchwork:script_run` on the Work Space's gate script, in a fresh execution base.

The script lives once, in the Work Space, and works from whichever repository it starts. Lean, Bend, the warm-open
budget and the reference index become functions or script steps. If the script can't run, step 1 has already said
why, so a broken harness can't pass a gate by running nothing: the script must report the run complete, with every
root covered, for the gate to pass. A root it can't reach fails the gate.

## 8. The API test plugin

The default plugins use the API for their own purposes, so a surface none of them touches isn't tested by them. A
test plugin uses each one on purpose, and says which broke:

| Surface | What it does |
|---|---|
| Registered functions | Registers one of each effect, with every parameter type, and is called from the CLI and from a script |
| Block type packs | Types, templates, roles, ledgers and a pack each rule rejects |
| Native ABI | Host API version, the C ABI's payloads and its bounds |
| Render plugins | A render plugin and canvas updates at their limits |
| Language pack protocol | A stub pack answering each method, malformed answers, and one that hangs past its time limit |
| Suite functions | A suite that passes, fails, reports `unknown` and is cancelled |
| Admission | Undecided, denied, changed bytes |

It grows out of `crates/pw-native-probe`, which proves a native plugin loads end to end. It lives in PatchWork, with the
API it tests. It's development material (§6), so it never ships. A third-party plugin can run the same checks
against its own build of PatchWork.

## Order

Each step leaves the system working.

1. **The Rust pack moves to PatchWork-Plugins** as `patchwork-rust`. Its tests of Rust on real code go with it, and
   PatchWork's generic tests take a stub pack.
2. **One gate.** PatchWork's gate builds the default plugins and runs their tests, still in its shell scripts, so
   their code is covered from here on. The API test plugin starts here (§8).
3. **Runs span roots** (§1, §2), with the existing `tests` suite. This proves `patchwork session run` on a System in
   PatchWork-Plugins.
4. **The suite contract** (§3), with `tests` moved onto it inside `pw-run`, and `run:*` registered in the host
   instead of the CLI.
5. **Language plugins register functions** (§4). `rust:test` leaves `pw-run`.
6. **Scripts execute** (§5), with execution bases and the development audience (§6). No test script ships before
   this step's checks exist.
7. **The gate is a script** (§7).
8. **ZAP moves out.** It's the check on all of this: a plugin of its own, with no core change.

## Contracts these change

[evidence](../contracts/evidence.md), [plugins](../contracts/plugins.md), [patchscript](../contracts/patchscript.md),
[cli](../contracts/cli.md), [workspace-store](../contracts/workspace-store.md) and
[language-packs](language-packs.md), each in the step that builds it. Rules to add then: `run.root-covered` (a
selection's roots are all covered, or a stated limit), `script.execute-declared`, `script.execute-allowed` and
`make.development-excluded`. Step 2 changes the default plugins' rule in [plugins](../contracts/plugins.md).

# Cross-repository testing

**Status: design for [ADR 0025](../decisions/0025-patchscript-is-the-test-harness.md), accepted direction (owner,
2026-11-04). Step 1 of the [order](#order) is built; the rest is not.** How PatchWork tests across repositories and plugins, with PatchScript as the repeat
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
| `pw-run` | The facts of a run: capture, supervised execution, attribution, statistics, evidence, its outcome | `run:start` |
| PatchScript | The policy: what must run, what counts, what's wrong, the verdict | `scripts/gate.pws` |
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

A test of the first kind starts in A, loads B and sees the results, as `acf-graph`'s tests do with the Rust pack
and the Rust pack today. It stays a plain test, and it's reported on A's System and on the Stitch to B when one applies.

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
| Snapshot | One root, computed after the suites ran, reading an unreadable file as empty | `pw_run::snapshot` |
| Capture | ✅ Built, for an island's tree (ADR 0026): layout from the definition, exact bytes, links, an unreadable file fails, an unchanged one isn't rewritten. Runs don't execute one yet, and it doesn't remove a file that's gone from a reused folder | `pw_run::capture` |
| Build layout | Plugins reach PatchWork by the path `../PatchWork/crates/…`, which `--root-path` can't move | Each plugin's `Cargo.toml` |
| Scripts | ✅ Call `read` and `derive` functions, and `execute` ones when an action declares it and the user allowed its bytes; workers and `run:*` wait for `pw-run` | [patchscript](../contracts/patchscript.md#registered-functions) |
| Language packs | Fixed methods, one pack per process, reached through `pw_index::pack` | [language-packs](language-packs.md) |
| Long runs | `island:run` and `island:status`, registered from the CLI because `pw-run` is there | `apps/cli/src/islands.rs` |
| Test selection | ✅ `impact:tests`, from a change in one repository to the tests of the Endpoints it reaches, with other repositories stubbed (see [below](#test-selection)) | `pw_impact::select`, `apps/cli/src/selection.rs` |
| Gates | `check.ps1` and `check.sh` in each repository | |
| Script failure | ✅ `patchwork:script_run` fails with `script.outcome` on anything but `passed` | `pw_host::builtin` |
| Script output | ✅ Structured messages with counts, and one outcome | `pw_script::console` |
| Native functions | Called synchronously in the host process, so a hang can't be interrupted | `pw_host::native` |

## Test selection

An AI session stays in one repository, and tests that repository and the Stitches it crosses, rather than running a
gate after every commit. `impact:tests` is what it calls before a commit. It's one function, so a script can call it too.

This is a first cut on incomplete facts. It's as complete as the language pack beneath it, so until the pack is finished
`incomplete` is its usual verdict ([where blast radius stands](blast-radius-precision.md#where-it-stands)). It runs before a
commit and doesn't replace a repository's gate.

**From a change to Endpoints.** The diff's lines give the items changed, and an untracked file is all change. Callers are
walked back from them, and every crossing touching what's reached is read from the membership's calls, not from the
paths of the walk, which keeps only one way to each item. A crossing is `inbound` when something calls into what changed,
and `outbound` when changed code calls out.

**A missing crossing is an error, never a gap.** Stitches are the whole map of what crosses, so a crossing of any kind
with no Stitch fails the run, and so does one `check` holds to an Endpoint (`needs_endpoint`) that has none. Both are
listed in `missing`. A `baselined` one still counts: the baseline says it's accepted for now, not that it's declared.

**Reach runs through callers.** A caller reached transitively may also call out across another Stitch, and that crossing
isn't reached: following it would take in most of what a large function does, whether the change touches it or not. Only
what changed code calls directly is `outbound`.

**From Endpoints to tests.** A test is a `code.test` item that calls its way to the Endpoint or, outbound, to the changed
caller. The syntax tier resolves neither a glob-imported name nor a method, and `use super::*` is how most test modules
reach the code above them, so a test in the item's crate with an unresolved reference spelling the item's name is
selected too, marked `byName`. It runs, and it's a likely cover, not a proved one: it never makes an Endpoint `exercised`.
This is a stopgap for the pack's syntax tier, and it goes when the pack resolves those calls.

**The far side is another repository.** The rest of this repository stays real. A test in another repository is listed
as `far-side` and not run: it's that repository's to run, and a Stitch whose only tests are there isn't covered here.
For a crate with a direction into another repository, E1 stubs those directions and runs the selected tests. Stubs panic,
so a test that reaches one stops there as `stub`: it shows that Endpoint is reached, not what comes after, so it says
nothing of the next one. A test that passes under a stub of that direction never reached it. Only a stand-in this run
installed counts as a stop: a failure quoting a stub's words is a failure.

**Each target runs on its own,** so a test's result is never taken for another's of the same name.

**What it reports it couldn't do:**

| Limit | Where it shows | Why |
|---|---|---|
| Methods and associated functions stay real | `limits`, per Endpoint | E1 substitutes free functions only |
| Tests outside a library run with the far side real | `limits`, and `isolation: real` per test | E1 builds unit tests |
| A crate that doesn't build isolated runs real | `limits`, with why | A facade limit, or a System of many crates |
| An ignored test never runs | `limits`, and status `not-run` | |
| Deleted files, changed files with no item, and changed lines outside any item, such as imports | `limits` | Nothing to walk from |
| Bounds cut a walk or the file list, or a root couldn't be indexed | `limits` | Hard rule 6, and what wasn't seen can hold a crossing |
| Calls through traits and receivers | `unknowns`, and `uncovered` says so | The syntax tier |

**Facts about a run stay facts.** `passed` means every reached Endpoint was `exercised` here, every test binary finished
and `limits` is empty. Anything else fails the call with the report in its `result`, so the exit status can be trusted (`impact.tests`).

**Runs in a repository beside the home root** use the same facts and the Rust pack's facades, built from that root.
They don't execute a capture yet (§2): a plugin's path dependencies resolve to the checkouts beside it.

## 1. A run spans roots

`Options.root` goes. A run takes the Work Space and a selection, and each unit of work carries its root.

- **A unit** is what a suite function runs: a qualified location (`acf:native`), resolved to its root by
  the Work Space, never joined onto one.
- **The snapshot** is the capture of §2: one digest over every root the run reaches, with each root's commit and
  dirty state. Evidence is stale when any input differs, as it is today per file. Nothing is pinned: a gate script
  gating a merge refuses dirty roots itself.
- **Attribution** maps qualified locations to Systems. `Context::system_of_location` takes the qualified form.
- **A root missing from the Work Space** is a stated limit on the run, never a silently smaller run.

## 2. A run executes a capture

A run doesn't execute the checkouts. It copies each root it reaches into the run's capture folder, and runs there.
This answers two questions with one mechanism: which checkout is under test, and whether the bytes recorded are the
bytes that ran.

- **Layout comes from the Work Space definition, not the disk.** A root the definition places at `../acf-graph`
  is captured at that relative place, whatever its real folder is called. So `../PatchWork/crates/…` resolves to the
  selected PatchWork from any clone, branch or worktree, with no manifest changed and no overlay. (Cargo's `[patch]`
  can't do this: it doesn't rewrite explicit path dependencies.)
- **What's captured:** each **primary** root's tracked files and untracked files that aren't ignored, dirty edits
  included, plus lock files. Reference roots are recorded by identity, never copied: the reference library alone
  runs to hundreds of thousands of files. Edits made while a run executes don't reach it, so a tool sees one state
  throughout.
- **Links:** a symlink or junction is kept as a link and never followed out of its root. One that dangles, or leaves
  the root, is a stated limit on the run, and refuses it when the build needs it.
- **The snapshot is computed from the capture.** A file that can't be read fails the capture; it's never empty bytes.
- **What can't be captured is recorded by identity:** the toolchain, the package cache, the generated build
  configuration, and every program and library the run executes.
- **Reuse:** the capture folder stays between runs and only changed files are rewritten, with their times kept, so a
  build stays incremental. A capture is development data under the build folder, never committed.
- **Proof, not assumption.** After capture, the language plugin reports the resolved package paths (`cargo metadata`
  for Rust), and any path outside the capture refuses the run. A fixture holds a valid but wrong sibling checkout
  beside the selected one: building it is a failure.

A single `patchwork call` runs in place. It stores no evidence (§3), so it doesn't need a capture.

## 3. A suite function

A suite is a registered function with `effects: execute` and a declared contract. Its result keeps four things apart,
because each can be fine while another isn't:

```text
input    { unit, policies, budget, seed, out, attempt }
result   {
  attempt, worker, inputs,                           which attempt, in which worker, over which inputs
  execution: { outcome, exitCode?, detail? },        did the tool run to the end?
  coverage:  { expected?, discovered, executed, omitted, truncated },   how much of the work?
  results:   List<{ id, status, location?, stitch?, durationMs?, detail? }>,   what did it find?
  tool:      { name, version }
}
```

- `execution.outcome` is `completed`, `failed-to-start`, `crashed`, `timed-out` or `cancelled`. Passing tests followed by
  a crash are a crash, and the passes stay visible.
- `status` is `passed`, `failed`, `skipped` or `unknown`. A tool that couldn't tell says `unknown`.
- `coverage` makes "ran and found no tests" different from "ran the tests". A function that can't count says so.
- `location` is qualified, so a cargo failure and a ZAP alert land on a System the same way.
- `out` is the run's folder, and `attempt` numbers repeats. The function never chooses its own scope: `unit` is what it
  was given.
- `inputs` is a digest of what the tool read, shaped like the catalogue's input token, so evidence goes stale per suite
  and not only per run. `worker` is its generation, so a restarted worker is never mistaken for a slow one.
- **The shape is checked at the boundary.** The registry serves its schema, and `run:start` validates every result. A
  malformed one fails the plugin (`suite.result-valid`), rather than leaving the script to discover it.
- A function declares `suite: { kinds: ["security"], accepts: [...] }`, so the IDE can list suites from the registry
  and a run can say which applied.
- Called on its own, with no run, it answers the same way and stores nothing: that's `patchwork call`.

`pw-run` wraps it. `run:start` takes a unit and a suite function, starts a supervised worker (below), attributes the
results and stores the evidence. A script's repeats are separate attempts in one `run:session`, so flakiness and
statistics read across them as today's `repeat` does.

**What passing means is the script's.** The contract states facts, and the gate's verdict reads them (§5). So a
negative test can run a suite that returns `unknown`, and pass because `unknown` was preserved.

**Workers.** A function a run starts executes in a child process, not in the host: a native function called in
process can't be interrupted. Past its deadline, or on cancel, the whole tree is killed and the attempt ends `timed-out`
or `cancelled`. Today the runner kills only the direct child, and `cargo test` spawns more.

- **Process trees stay in safe Rust.** On Linux a worker starts in its own process group (`CommandExt::process_group`),
  and `kill -KILL -<pgid>` runs as a command. On Windows, `taskkill /T /F /PID` does. **Its limit:** a descendant that
  outlived its parent has left the parent-child tree, so `taskkill` can miss it. The harness test leaves such a child and
  shows what happens. A job object closes that gap, through an audited safe crate if the test shows it's needed. Rule 8
  isn't amended.
- **The environment is an allowlist.** A worker starts with a cleared environment and only what the run passes, which
  evidence records. Caller identity, `PW_CALLER_TOKEN` and whatever secrets the shell holds never reach a suite.
- **Output:** each attempt is a console session ([console](../contracts/console.md)), so its output is bounded, kept and
  readable with `console:read`. K1 of that contract is built; anything a worker needs beyond it comes before step 4.
- **Budgets:** a session has limits of its own, concurrent attempts and total wall clock, since a limit per function
  doesn't bound a matrix. `execute` calls and wall clock come from the action's manifest, bounded by host maxima, apart
  from the VM's per-document `calls` limit, so a gate neither runs out of calls nor runs forever. When a bound stops a
  run, it reports what it never reached.

**Flakiness.** Attempts give statistics, and the gate needs a rule, or it goes red at random and gets ignored. A test that
fails any attempt fails the gate, unless it's on the Work Space's **quarantine list**: a committed entry naming the test,
an owner and an expiry. A quarantined test still runs and reports `flaky`, and an expired entry fails the gate.

**Replay.** `run:replay(attempt)` executes one attempt again from its stored input, worker build and seed, so a failure a
gate found is reproduced by one call.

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

The Rust pack is a plugin of its own by this point, so these register like any plugin's functions.

## 5. Scripts that execute

An action declares it, in the manifest, at any scope that has a job to do:

```json
{ "id": "gate", "title": "Gate", "source": "scripts/gate.pws", "scope": "run", "blockTypes": ["All"], "execute": true }
```

- **Consent:** the user allows the action's execution, bound to its declaration and the exact bytes of the script and
  every function source it loads, so changing a helper is undecided again. At block scope it also binds the block types
  it may run on: `blockTypes`, otherwise a discovery tag, is authority for an `execute` action, so a script approved for
  `architecture.endpoint` can't run on anything else. Native code and programs keep their own admission. An agent never
  decides. A test copy's Rebuild allows its own, as it does for libraries.
- **Unattended runs:** there's no user to ask, and today there's no CI. A committed approval record holds the action, its
  source digest and who approved it, and a headless host honours it. **No environment variable grants execution.** The
  record is a person's edit, held for review like any influence, and it's only as strong as that review.
- **Calling:** only with `execute: true` may a script call `execute` functions. Others still get
  `script.write-function`. A `Scope Function` runs in its caller's job, so it has what its caller has.
- **Preview** calls no `execute` function. It reports the calls it reached, and says those after one are conditional:
  it can't know what a script would do with a result it didn't get. At block scope it lists what the current selection
  would reach.
- **Waiting:** the VM is a step loop with no way to suspend, so `run:wait` blocks inside the host call and spends no VM
  steps. A session's limits (§3) cover the wall clock.
- **Cancelling** kills the job's workers, and the blocked call returns `cancelled`.
- **Refused or failed:** a function that isn't admitted is a result the script can read, so a gate can say what it
  couldn't run, and a negative test can check the refusal.

### Scopes are the parallel boundary

This is Nif Kit's law (`docs/specs/script-scope-scheduling.md` there), and PatchScript takes it
as it stands. PatchScript is a batch language: a run covers a whole selection. ✅ Built ([patchscript](../contracts/patchscript.md#scopes-are-jobs)).

| Scope | Scheduling |
|---|---|
| `Scope File` | Each captured file is a job, run concurrently within the session's limits |
| `Scope Block` | Each captured block is a job, run concurrently where isolation is shown. Unknown or overlapping work runs sequentially, in captured order |
| `Scope Run` | One invocation: no parallelism of its own |
| `Scope Function` | Runs inside its caller's job, and never schedules anything |

- **Selection is the work list.** The scope is captured once at the start, so selecting one Endpoint, a System's or a
  whole repository's decides what runs, and the script stays the same.
- **The job is the unit of attribution; the session's worker pool is the unit of execution.** A job's calls run on
  workers under the session's limits, and its results land on its block. Today a block-scope run is one candidate for
  the whole selection, so private jobs are new.
- **Results leave through evidence, not the candidate.** Findings are run evidence (ADR 0008), attributed to the block
  and rolled up to its Stitch's Systems. A candidate stays untouched, and an `execute` job has nothing to Apply.
- **Each job is private:** its own VM state, candidate and workers. Statements and loops stay sequential inside a job.
- **Isolation for `execute`:** a job's workers are its own and the capture is read-only, so what a call does in its
  worker is isolated. What it reaches outside is not known, so a function declares what it shares (a port, a database,
  a file). Undeclared work, or two jobs sharing a resource, runs sequentially.
- **Limits are aggregate.** A session's concurrency and wall clock cover all its jobs, reserved before they start.
- **Results merge into one outcome.** One job's failure doesn't stop the others. The run passes only if every job
  reaches `passed`, so an uncaptured job or one that never finished can't count. Each job declares its own `pass()`,
  and console messages name their job, in captured order.

### The console and the verdict

Scripts already have a console. What a gate needs is for its messages to mean something, so `print`, `report` and `fail`
gain a severity and structure, with their readable text unchanged underneath:

| Statement | Effect |
|---|---|
| `print`, `report` | Information |
| `warn(message)` | A warning. Doesn't affect the outcome |
| `error(message)` | An error, and the script carries on. The outcome can't be `passed` |
| `fail(message)` | An error, and the script stops |
| `run:expect(handle, outcome)` | A result the script wanted to go wrong: it's recorded as expected, and reports no error |
| `pass()` | The script's verdict: it declares that what it set out to establish holds |

**Required work is declared.** The script holds the policy, and one fact stays outside it, so a pass can't come from
skipping work. The action's manifest declares what it must run:

```json
{ "id": "gate", "scope": "run", "execute": true, "requires": [{ "suite": "rust:test", "roots": "primary" }] }
```

The runtime tracks only whether each required suite was started for each root, and a miss is `inconclusive`
(`run.required-covered`), whatever the script declared. What a result means stays the script's.

Each message carries its source line, and the root, unit and attempt in scope. **Counts aren't subject to the line
cap**: a dropped line never drops an error.

A run ends in one outcome, set by the runtime from facts, never from text:

| Outcome | When | Exit |
|---|---|---|
| `passed` | The script finished, declared `pass()`, reported no error, waited for every handle, and started all it requires | 0 |
| `failed` | It reported an error, or called `fail` | 1 |
| `inconclusive` | It finished with no verdict, left a handle unwaited, or skipped a required suite | 1 |
| `crashed` | The VM, a budget or the host stopped it | 1 |
| `cancelled` | It was cancelled | 1 |

So returning early can't pass, and a last line saying "all good" means nothing. `patchwork:script_run` reports the
outcome as the function's own failure, so the CLI exits nonzero, and `check` needs no parsing.

The script is the policy, so it does the coverage check itself: it asks the Work Space and ACF what units exist, compares
them with what ran across every `coverage`, and reports what's missing. A skipped or `unknown` required suite is an
`error` because the gate script says so. The evidence stays what the function returned whatever the script decides.

```text
Scope Run

foreach Root in patchwork:roots()
    foreach Unit in rust:units(Root)
        let Tests = run:start("rust:test", Unit)
        let Result = run:wait(Tests)
        if Result.execution.outcome != "completed"
            error(Unit + ": " + Result.execution.outcome)
        end
        if Result.coverage.executed == 0
            error(Unit + ": no tests ran")
        end
    end
end
pass()
```

Illustrative: the names are settled when this is built.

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

**Bases are fresh, and everything is bounded.** A gate gets a new execution base, so a lock file left by a killed worker
can't fail its next save. Captures are reused per Work Space, and bases, consoles and evidence keep a bounded number of
runs: a cleanup removes the oldest, with a failed run's kept longer, and a running gate's own are exempt.

A test holds the output to it: `make.development-excluded` reads the packaged artifact itself, since a normal host
hides development material by design, and fails a build that contains a development component or function.
Leaving out a test feature changes the binary, so the gate also runs ordinary load and surface checks on the production
build, not only on the development one.

## 7. The gate

Each plugin tests itself in its own repository, and PatchWork's gate never runs a plugin's own tests (ADR 0027). The
Work Space's gate is a script over them all, the same from any repository, and it covers the whole Work Space:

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

**Bootstrap.** The Work Space gate's entry point shrinks to:

1. Build the CLI, with the toolchain's own steps. Nothing else: it's the only thing built outside a run.
2. Run the Work Space's gate script in a fresh execution base, and return its outcome (§5).

The script's first step needs no plugin: `patchwork:rebuild` is built in, and runs each root's `build` recipe from the
capture into the base, which is how a Rust pack exists before `rust:test` can be called. The base then admits those
exact builds for this run, which is the consent a Rebuild click already gives. The **bootstrap CLI** and the **candidate
builds** are recorded separately. A clean checkout works, since nothing depends on an installed plugin or a previous
gate's leftovers.

The script lives once, in the Work Space, and works from whichever repository it starts. Lean, Bend, the warm-open
budget and the reference index become functions or script steps. A root it can't reach fails the gate.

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

Its findings name surfaces, and evidence needs Systems, so each surface names the System that owns it: the ABI and
functions land on `sys.plugins`, a render surface on `sys.render`, and the pack protocol on `sys.index`.

**Fixtures are data.** A run can declare fixture Work Spaces as inputs, captured and recorded like roots: a broken pack,
a hanging pack, a wrong sibling checkout, a dirty root. So the cases below are scripts over fixtures, the harness tested
by itself, not Rust tests that happen to spawn processes.

**The harness is tested the same way, with each case observed from outside what it exercises:**

| Case | Required |
|---|---|
| A script returns before starting anything | `inconclusive`, nonzero exit |
| A script prints success, then crashes | `crashed`, nonzero exit |
| A script reports an error past the line cap | `failed`: the count survives |
| A handle is never waited for | `inconclusive` |
| A suite returns no results, or omits a unit | The gate script reports it from `coverage` |
| Tests pass, then the process crashes | The crash stays visible with the passes |
| A required suite is denied, missing, skipped or `unknown` | The gate script fails it |
| A fixture suite returns `unknown` on purpose | `run:expect` records it, and the test passes |
| A source file changes during a run | The run isn't affected, and the evidence names the captured bytes |
| A wrong sibling checkout exists | Refused, or the selected root is proved |
| A native function hangs, or leaves a child running | The deadline kills the tree, and the attempt ends `timed-out` |
| A helper changes under an approved script | Undecided again |
| A script declares `pass()` having skipped a required suite | `inconclusive` |
| A suite returns a malformed result | `suite.result-valid` fails the plugin |
| A killed worker held a save lock | A fresh base isn't affected |
| A worker leaves a child that outlives its parent | The test shows whether it's killed; this decides the job object |
| A secret is in the host's environment | No suite sees it |
| One block's job fails in a parallel run | The others finish, and the run doesn't pass |
| Two block jobs share a declared resource | They run sequentially |
| A selected Endpoint has no handle | That job reports it isn't fuzzed |
| A function returns its expected `Err` through a handle | `ok: true`, and the script's assertion passes |
| A handle's wrapper hangs or aborts | The supervisor reports it, and that worker's object handles are invalid |
| A stale or released object handle is used | `invalid-call`, and it never reaches a new object |
| A batch's input crashes the worker | That result says so, its input is stored, and the rest of the batch runs |
| The development build passes | The production artifact still gets its own checks |
| The gate starts from either repository | The same work and inputs; only the run's home differs |

## 9. Code handles

PatchScript is a glue language: it has structs, arrays, strings and `json`, so it can drive code directly and stand in
for what would normally call it. One entry point keeps this from filling the function registry with language-specific
functions:

```text
json Result = CallHandle("rust:registry_label", Arg1, Arg2)
Dump(Result)
```

### The path of a call

A **wrapper** is ordinary compiled code with one fixed signature. It's written ahead of time, by whoever owns the
operation, so nothing is looked up by reflection:

```rust
fn registry_label(args: &HandleArgs) -> Result<ScriptValue, HandleError> {
    let block: Block = args.get(0)?;
    Ok(Registry::with_core().label(&block).into())
}
```

The function pointer stays inside its module. Across the boundary go an id and encoded values, as the SDK's function
calls already do (`fid` and JSON over the C ABI):

```text
CallHandle → admitted handle id + encoded arguments → worker → plugin's table → wrapper → the function
```

- **Registered apart:** `registrar.handle(id, wrapper)` fills a **handle catalogue**, shared across languages. `patchwork
  functions` and MCP don't list each handle; `handle:list` and `handle:describe` give a handle's parameters, result,
  object requirements, effects and limits, so script authors and agents can find them.
- **Who writes them:** the plugin or test crate that owns the operation. The language plugin's SDK converts common
  values, an owner adds custom ones, and it may offer generation for simple signatures. It needs no knowledge of a
  project's internal types.
- **Private code:** a wrapper is compiled where Rust's visibility allows the call, so one for a private function is a
  test adapter inside that crate, behind the development feature.
- **Controls:** `CallHandle` is an `execute` function. The admission, consent and development audience of §5 and §6
  apply to it and to every handle. Nothing here ships to production.

### Results

The wrapper owns the language: its conversions, and catching its own exceptions or panics. What comes back is neutral,
as `json`, which a script can read directly or as one of its structs:

```text
{ ok: true,  value: …, worker }
{ ok: false, error: { kind, message, … }, worker }
```

| What happened | Result | Reported by |
|---|---|---|
| The function ran and returned, including a domain `Err` | `ok: true`, with that value | The wrapper |
| Invalid arguments, or the wrong object type | `ok: false`, `kind: "invalid-call"` | The wrapper |
| A panic or exception it caught | `ok: false`, `kind: "exception"` | The wrapper |
| A crash, timeout or cancellation | `ok: false`, `kind: "crashed"`, `"timed-out"` or `"cancelled"` | The worker's supervisor, since the wrapper may never return |

A function that's meant to return `InvalidInput` and does is a completed call: the script reads the value and asserts on
it. A script's own assertion failing is a fourth thing, reported through its console (§5). `Dump` is presentation only.
It isn't the serialization contract, and it never runs arbitrary formatting code on an opaque object.

### Three kinds of handle

| Kind | Identifies | Lifetime |
|---|---|---|
| Callable | A registered wrapper, by id | The worker's build |
| Object | A live object in one worker: session, slot and generation | Until released, or the worker ends |
| Block | A block in the script's candidate ACF | The script run, as today |

They're distinct types, never interchangeable strings or integers. A stale object handle can't reach a new object that
reused its slot: the generation doesn't match, and the call is `invalid-call`. Releasing twice, using one after release,
and using one from a restarted worker are all refused. A session's end drops what it still holds, in the worker that
created it.

### Execution

Every handle runs in a worker (§3), with no in-process path, so there's one set of failure guarantees: a "quick" wrapper
can still hang or abort. A worker is reused across calls, so objects stay alive. Calls within a worker are serialized.
Wrappers take objects by explicit ownership and return owned results, and no borrowed reference crosses a call: that
keeps stateful tests possible without rebuilding Rust's lifetime rules in PatchScript.

On a timeout, the worker is killed and its object handles become invalid. A mutating call whose completion is unknown
is never retried automatically.

### Evidence

A wrapper's signature comes from the wrapper, so it doesn't inherit code-fact binding on its own. A handle may name the
`symbol` it covers, and then that relationship is validated like any other, reporting `lost` or `ambiguous` (ADR 0024).
Evidence names the wrapper build, the captured snapshot, its features, the provider, the arguments and the outcome. A
worker with test adapters compiled in is a development build, so its results aren't evidence about the production binary.

### Example: a plugin's payloads through a handle

A script is the only place that needs to know both sides. Here a function the ZAP plugin registers supplies fuzz
payloads, and a handle takes them straight into code that never faces a network in the test:

```text
Scope Run

json Payloads = zap:fuzz_payloads("http-request", 1000)
json Results = CallHandleEach("rust:parse_request", Payloads)
foreach Result in Results
    if !Result.ok && Result.error.kind != "invalid-call"
        error(Result.error.kind + " on input " + toString(Result.input))
    end
end
pass()
```

Illustrative: the names are settled when this is built.

- **Rejecting bad input is correct.** A parser returning `Err` on garbage is `ok: true`. The script flags panics, crashes
  and timeouts, and can tighten that as it likes.
- **A crash is a result.** The supervisor reports it, starts a new worker and the batch carries on.
- **Batches:** `CallHandleEach` takes an array of inputs and returns one result for each, in one script step, so a long
  list doesn't spend the step budget or a process crossing per call. Results that exceed a run's bounds are truncated and
  say so.
- **Restarts are visible:** every result, single or batched, carries its worker's generation, so a stateful script
  knows to set its objects up again.
- **Failures can be replayed:** a failing input and its seed are stored with the evidence, not only printed, so it can
  be replayed by `patchwork call` or a one-line script.

This is black-box fuzzing: nothing tells the generator which inputs reached new code. It complements coverage-guided
fuzzing, which stays in-process as a suite function of its own. ZAP's payloads can seed its corpus, and a script can
confirm what it finds.

### Example: fuzzing every Endpoint

Because a block scope runs once per block, selecting Endpoints is the whole target list, in any repository of the
Work Space:

```text
Scope Block where this.Is("architecture.endpoint")

string Target = this.Field("symbol")
json Inputs = fuzz:generate(this, 1000)
json Results = CallHandleEach(handle:for(Target), Inputs)
// reports anything that isn't a clean value or a clean Err
pass()
```

Illustrative: the names are settled when this is built.

- **Finding the handle:** an Endpoint names a function by `symbol`, and a handle may name the `symbol` it covers, so a
  script needs no list of its own.
- **An Endpoint with no handle isn't fuzzed, and says so.** That's most of them at first. The job reports it, so "every
  Endpoint" can't quietly mean a handful.
- **Structured data:** a `fuzz.template` ([verified-optimization](verified-optimization.md)), attached to the Endpoint's
  Stitch, gives the input's shape, with `pw-fuzz`'s `generate` and `mutate` behind `fuzz:generate`. Without a template,
  the signature in the entity fact directs it: the language plugin registers that generator, as `rust:generate`. The same
  script can pass a contract's example payloads instead of random ones. `pw-fuzz`'s `shrink` reduces a failing input
  before it's stored. It's still black-box fuzzing, and complements the coverage-guided suite.
- **Derived Endpoints:** ADR 0024 makes an Endpoint a label on a function fact, and `Scope Block` can't select facts,
  which aren't in a claims ACF. Before that step lands, the Work Space view has to offer derived Endpoints as selectable
  blocks, or this example stops working.

### Later: code calling the script

Faking a plugin, server or service is the opposite direction, and the hard one. A script waiting on `CallHandle` can't
resume while the worker waits for the script, so that deadlocks unless the runtime services callbacks during a suspended
call. It needs its own design for call correlation, permitted reentrancy, cancellation, deadlines and nesting limits, and
no object table may stay locked across a callback.

Synchronous calls and stateful objects come first. The first callback case should be a fake protocol server, whose
requests and responses already have explicit boundaries, followed by a `script` Stitch policy beside `pass`, `stub` and
`block`.

## Order

Each step leaves the system working. Two known false greens come first, because they're wrong today: `patchwork:script_run`
returning success on a failed script, and the snapshot computed after the suites ran and reading an unreadable file as
empty.

1. ✅ **The Rust pack moves out of PatchWork** as `patchwork-rust`. Its tests of Rust on real code go with it, into
   `native/qualification`, and PatchWork's generic tests take a stub pack (`tests/fixtures/pack-stub`).
2. ✅ **Plugin by plugin** (ADR 0027). Each plugin gates itself, and `scripts/plugins-gate` runs them all, then loads
   them together, still in shell scripts. PatchWork's gate never runs a plugin's own tests.
   The API test plugin starts here (§8), not yet built.
3. **Runs span roots and execute a capture** (§1, §2), with the existing `tests` suite. This proves `patchwork session
   run` on a System in a plugin, and ends the snapshot taken after the fact.
4. **The suite contract and workers** (§3), with `tests` moved onto them inside `pw-run`, and `run:*` registered in
   the host instead of the CLI.
5. **Language plugins register functions** (§4). `rust:test` leaves `pw-run`.
6. **Scripts execute** (§5), at every scope, with the structured console, outcomes and exit status, execution bases and
   the development audience (§6). File jobs run in parallel first and Block jobs follow, as in Nif Kit; correct results
   don't depend on it. `patchwork:script_run` stops exiting 0 on a failed script here at the latest. No test
   script ships before this step's checks exist.
7. **The gate is a script** (§7).
8. **ZAP moves out.** It's the check on all of this: a plugin of its own, with no core change.
9. **Code handles** (§9): the catalogue, synchronous calls and worker-owned objects. It needs step 6 and nothing after.
10. **Callbacks**, after their own design, starting with a fake protocol server.

## Contracts these change

[evidence](../contracts/evidence.md), [plugins](../contracts/plugins.md), [patchscript](../contracts/patchscript.md),
[cli](../contracts/cli.md), [workspace-store](../contracts/workspace-store.md) and
[language-packs](language-packs.md), each in the step that builds it. Rules to add then: `run.root-covered` (a
selection's roots are all covered, or a stated limit), `run.capture-resolved` (no resolved package outside the capture),
`run.required-covered`, `suite.result-valid`, `script.execute-declared`, `script.execute-allowed`, `script.outcome`,
`make.development-excluded` and `handle.generation`. Step 2 changes the default plugins' rule in [plugins](../contracts/plugins.md).

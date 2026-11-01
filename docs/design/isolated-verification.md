# Design (proposed): isolated verification — test, fuzz, scan and prove selected Systems

- **Status:** accepted — [ADR 0005](../decisions/0005-isolated-verification.md); V1–V3 done ([ADR 0010](../decisions/0010-sessions-and-proofs-as-evidence.md)), V4 next. First runs (tests, structured fuzzing, ZAP, fault injection at `serve`'s Stitches) landed early as [ADR 0008](../decisions/0008-runs-and-evidence.md), ahead of sessions-as-ACF.
- **Date:** 2026-10-31
- **Inputs:** owner direction (2026-10-31); the two design conversations summarised in
  [`references/design-conversations.md`](../references/design-conversations.md); Nif Kit's
  selection resolver, Nif Script scopes and plugin execution (`docs/specs/builtin-scripts.md`,
  `docs/contracts/batch-scripting.md`, `docs/contracts/plugin-execution.md`,
  `docs/contracts/loaded-files.md` in Nif Kit).

## 1. What PatchWork is for (made explicit)

PatchWork is an IDE for **evidence-driven development**: statistical analysis, control-flow
analysis, security testing, fuzzing and mathematical proof. The concept tree is not decoration —
it is the **unit of isolation**. A user or agent selects one or more Systems, decides what
happens at each Stitch that crosses the selection's boundary (let it through, block it, stub it,
fault it, observe it), and runs tests, fuzzers, scanners, scripts and proofs **against that
isolated island only**. Results come back as evidence attached to the same blocks.

PatchWork owns **isolation**. Third-party tools (cargo test, cargo-fuzz, proptest, Lean, TLC,
OWASP ZAP, coverage, OpenTelemetry, …) own **analysis**. **Plugins and PatchScript are the glue**
that tells each tool what the island is and turns its output into evidence.

## 2. Principles

1. **Selection is captured, never broadened** (Nif Kit selection resolver). A run's scope is
   fixed when it starts: selected blocks → else targeted ACFs → else the whole Work Space.
2. **The boundary is computed, not hand-maintained.** It derives from Stitches (owner/caller)
   and ownership (`owner`, ADR 0014); it is a pure function with a Lean model.
3. **Every Stitch crossing the boundary has an explicit policy** — defaulting to the safest
   (`block` for outbound, `observe` for inbound) — and every run reports **how** each policy was
   enforced (statically, in-process, at the network, by the OS) or that it was **advisory only**.
   Isolation that cannot be enforced is never presented as enforced.
4. **Tools are adapters, declared by plugins** (manifest + templates + result parser). No
   tool-specific code in the core, mirroring how render plugins and block types work.
5. **Scripts are the composition layer.** Nif Script's scopes map onto isolation layers:
   whole Work Space (`Scope Run`), per System (`Scope Block`), per Stitch (pinging).
6. **Evidence is honest** (`docs/contracts/evidence.md`): revision-stamped, tool- and
   seed-stamped, never upgraded (fuzzing never satisfies a proof obligation), stale when the
   island changes.
7. **Destructive work only in owned environments.** Fuzzers and active scanners only ever target
   processes and endpoints PatchWork launched for the session (`run.targets-owned`).

## 3. Concepts

| Concept | Meaning | Represented as |
|---|---|---|
| **Island** | The set of Systems under test, closed under ownership (each System's `owner`, ADR 0014; a Group brings what it includes) | Computed from a selection |
| **Isolation mode** | `together` (one island = union of selected Systems; Stitches between them stay live) or `separately` (one island per selected System) | Session field |
| **Boundary** | Stitches with exactly one end in the island: **inbound** (owner ∈ island, caller ∉) = entry points; **outbound** (caller ∈ island, owner ∉) = dependencies; **internal** (both in) | Computed |
| **Stitch policy** | What happens at a boundary Stitch during a run (§5) | `testing.stitch-policy` block |
| **Session** | Selection + mode + policies + budgets + seed + revision; the reproducible description of an isolated test campaign | `testing.session` block in an ACF |
| **Tool adapter** | How to detect, invoke and read a third-party tool for an island | Plugin component `tool` |
| **Run** | One adapter invocation for one island under one session | `testing.run` block |
| **Evidence** | What a run proved, found or observed | `evidence.record`, `evidence.observation` |

Because sessions, policies and runs are **ACF blocks**, they are visible in the Concept Tree,
diffable in git, authorable by agents through the CLI, and renderable by profiles (a session
profile can draw the island with blocked Stitches cut).

## 4. Selection and isolation UX (Nif Kit's selection system)

Nif Kit distinguishes **selected blocks** from the **target selection** (highlighted files) and
resolves a run's scope from them once. PatchWork mirrors that:

- **Multi-select Systems** in the graph and Concept Tree: click, Ctrl-click to toggle,
  Shift-click for ranges in the tree, drag a box in the graph. Selected Systems are the
  candidate island; the graph tints them and dims everything outside.
- **Boundary view:** with a selection, inbound Stitches draw as solid arrows into the island,
  outbound as arrows leaving it, each with its policy glyph (⊘ block, ◇ stub, ⚡ fault,
  ◉ observe, → pass). Internal Stitches draw normally (`together`) or are cut (`separately`).
- **Stitch policy from anywhere a Stitch is shown:** click a Stitch (edge, Connections row,
  tree row) → Block Details gains an **Isolation** tab with the policy picker and parameters;
  a keyboard shortcut cycles the common ones. Policies belong to the current session.
- **Session panel** (left rail, "Sessions"): the active session's selection, mode, boundary
  table (every boundary Stitch, its policy and **enforcement level**), budgets, seed, and the
  list of runs. Buttons: *Plan* (dry-run: show what each adapter will do), *Run*, *Cancel*.
- **Runs pane** (bottom lane, next to Information/Impact): live progress per island × tool,
  console output, results; clicking a failure selects the System/Stitch it implicates.
- **Overlays** on the graph after runs: pass/fail per System, observed call frequency per
  Stitch (heat), coverage per System, open findings. Overlays are render-profile data.

## 5. Stitch policies and how they are enforced

| Policy | Meaning during a run | Typical use |
|---|---|---|
| `pass` | Real call to the real owner | Integration inside a larger island |
| `block` | Call fails immediately with a defined error | Prove the island doesn't depend on it; safety |
| `stub` | Returns recorded or declared responses | Deterministic tests, fuzzing without the dependency |
| `fault` | Latency, errors, drops, reordering at a rate | Resilience, race exploration |
| `record` | Pass through and capture traffic | Build stubs; observed reach |
| `observe` | Pass through, count and time calls | Statistics; default for inbound |

Enforcement is **tiered**, and each run states the tier achieved per Stitch:

| Tier | Mechanism | Covers | Status |
|---|---|---|---|
| E0 advisory | Policy handed to the tool as configuration only | Anything | Always available; never claimed as enforced |
| E1 static | The harness simply does not link/compile the owner (Rust crate graph, feature gates) | Cross-crate Stitches | Phase 2 |
| E2 in-process | Stitch interposition: `#[pw_stitch]` on the owner's function routes calls through a session dispatcher (pass/block/stub/fault/record) when a session is active; zero-cost otherwise | Rust function Stitches | Phase 3 |
| E3 network | Per-session proxy (HTTP/gRPC/TCP) in front of each outbound endpoint; Toxiproxy-style faults, WireMock-style stubs | `distributed.endpoint`/channel Stitches | Phase 6 |
| E4 OS | Process sandbox: Windows Job Objects (limits, kill-on-close) + restricted network; Linux namespaces/bubblewrap; containers where present | Whole island processes | Phase 6+ |

Enforcement is checked, not assumed: a `record`/`observe` probe on every boundary Stitch lets
a run report "outbound Stitch X was called N times despite `block`" as a failed isolation.

## 6. Script layers (PatchScript = Nif Script scopes)

| Layer | Nif Script scope | PatchScript meaning |
|---|---|---|
| Whole Work Space | `Scope Run` | Once per run; `this.SelectedBlocks` is the captured selection; tool-like scripts that build sessions and invoke adapters |
| Per System | `Scope Block where this.Is("architecture.system")` | Once per selected System (one island each in `separately` mode); parallelisable later exactly as Nif Kit admits independent Block jobs |
| Per ACF | `Scope File` | Once per open concept file |
| Per Stitch | `Scope Block where this.Is("architecture.stitch")` | Pinging and per-entry-point fuzzing |
| Library | `Scope Function` | Shared helpers, sequential |

New built-ins (proposed; names to be settled with the `pw-script` port):

```pws
// Per-System: fuzz every entry point of each selected System in its own island.
Name "Fuzz entry points"
Input int Seconds = 60
Scope Block where this.Is("architecture.system")
    isolation Island = isolate(this, "separately")
    For (block S : Island.Inbound)
        run("cargo-fuzz", json { "target": S.Field("symbol"), "seconds": Seconds }, Island)
    loop
end
```

```pws
// Whole selection as one island: block one dependency, stub another, prove and scan.
Name "Isolated proof + security scan"
Scope Run
    isolation Island = isolate(this.SelectedBlocks, "together")
    Island.Policy(block("stitch.workspace.write-file.cli"), "block")
    Island.Policy(block("stitch.index.query.cli"), "stub")
    run("lean", json { "contracts": Island.Contracts }, Island)
    run("zap", json { "profile": "api-baseline", "endpoints": Island.InboundEndpoints }, Island)
    report(Island.Summary)
end
```

```pws
// Ping a Stitch point: call it with a sample input inside the island, record the observation.
Name "Ping stitch"
Input string Payload = "{}"
Scope Block where this.Is("architecture.stitch")
    json Reply = ping(this, Payload)
    report(this.Name + " -> " + toString(Reply))
end
```

Semantics carried over from Nif Kit: captured scope and revision; budgets (steps, commands,
wall-clock per adapter); cancellation between slices and for running tools; structured results
and receipts; scripts gain **no** filesystem, process or network authority of their own —
`run(...)` and `ping(...)` go through admitted adapters under the session's sandbox.

## 7. Tool adapters (plugins)

A new plugin component kind, `tool`, declares a third-party tool:

```json
{
  "id": "zap",
  "title": "OWASP ZAP",
  "capabilities": ["scan.security"],
  "detect": { "command": ["zap.bat", "-version"], "version": ">=2.15" },
  "accepts": { "targets": ["distributed.endpoint", "architecture.stitch"], "requires": ["inboundEndpoints"] },
  "invoke": {
    "command": ["zap.bat", "-cmd", "-autorun", "{plan}"],
    "templates": { "plan": "templates/automation-plan.yaml" },
    "timeoutSeconds": 1800
  },
  "results": { "parser": "sarif", "file": "{out}/report.sarif" },
  "isolation": { "network": "session-only", "destructive": true }
}
```

- **Templates** are filled by Rust from the island (entry points, endpoints, symbols, contracts,
  seed, output dir) — the adapter never discovers scope itself.
- **Result parsers** are built-in and generic: JUnit XML (cargo-nextest, many runners), SARIF
  (ZAP, CodeQL, Semgrep), libFuzzer/AFL crash directories, Lean/lake diagnostics, TLC traces,
  llvm-cov JSON, OTLP spans. Each maps to `evidence.record` / `evidence.observation` blocks on
  the island's Systems and Stitches. Custom parsers arrive later as sandboxed WASM.
- **Admission** follows Nif Kit plugin admission: declared capabilities, detected version,
  explicit enablement for anything `destructive`.
- **Execution** follows Nif Kit plugin execution: one invocation per (island, tool), captured
  revision, owner-arbitrated cancellation; a tool timeout does not release its sandbox until
  the process is gone.

Initial adapters (default plugin `patchwork-verify`): `cargo-test` (per-crate, nextest when
present), `cargo-fuzz` (entry-point targets; not supported on Windows — runs under WSL there),
`proptest` (generated property harness), `lean` (`lake build` of the modules named by the
island's contracts), `bend` (statistical kernels), `llvm-cov`. Second wave: `zap` (Automation
Framework plan generated from inbound endpoints), `tlc` (TLA+), `bombadil` (client fuzzing),
`otel` (collector for observations).

## 8. Proofs in an isolated world

Isolation maps directly onto **assume–guarantee** reasoning:

- Each boundary Stitch's contract (`architecture/contracts/*.json`) is an **assumption** for the
  caller and a **guarantee** for the owner.
- Proving the island correct *under* its outbound assumptions, and separately proving (or
  testing) that each stub or real owner satisfies those assumptions, composes into a result
  about the whole system — the formal reason isolated testing is meaningful.
- Stubs therefore carry **proof obligations**: "stub S conforms to contract C" (checked by
  property tests at least, proved where the contract has a Lean model).
- `run("lean", …)` builds exactly the Lean modules referenced by the island's contracts and
  records which theorems were checked at which revision; `sorry` is a failure.

New Lean work (`proofs/PatchWorkProofs/Isolation.lean`):

1. `boundary` classification: every Stitch is exactly one of inbound / outbound / internal /
   external for a given island (partition theorem).
2. `island` closure under ownership (`owner`) and idempotence of closing twice.
3. **Isolation soundness** on a call-graph model: if every outbound Stitch is `block`ed or
   `stub`bed, no execution path from an entry point reaches a block outside the island except
   through a stubbed Stitch.
4. Assume–guarantee composition for two islands sharing Stitches.

The Rust boundary computation gets a `check_iff`-style decidable mirror, exactly as
`SystemGraph.check` did.

## 9. Statistics and control flow per island

The research thread's model applies per island: **potential reach** (static: Stitches,
call sites, data flow), **observed reach** (dynamic: `observe`/`record` policies, coverage,
OTLP spans, each **per named workload** = the session), **criticality** (contracts), and
**confidence**. Isolation makes these sharper: observed frequencies are conditioned on a known,
bounded island and workload, and blocked Stitches give clean counterfactuals ("with X blocked,
these paths disappear"). Bend kernels aggregate observations; the Impact pane reads them;
nothing statistical ever upgrades a proof obligation.

## 10. Security testing

- Active scanning (ZAP), fuzzing and Bombadil run only against endpoints and processes the
  session launched (`run.targets-owned`), never against hosts read from ACFs, pages or files.
- Inbound endpoints of the island are the scan surface; outbound ones are blocked or stubbed so
  a scan cannot reach real dependencies (the research's "isolated environment with dedicated
  test accounts", made structural).
- Credentials for test accounts come from the session's own fixtures, never from the user's
  real stores.
- Findings map to the Stitch or endpoint they hit and to the System that owns it.

## 11. CLI parity (agents)

```bash
patchwork session new --select sys.workspace,sys.index --mode together --out sessions/store.acf
patchwork session policy sessions/store.acf stitch.index.query.cli stub
patchwork session plan sessions/store.acf        # boundary, policies, enforcement tiers, adapter plans
patchwork session run sessions/store.acf --tool cargo-test --tool lean
patchwork ping stitch.workspace.read-file.cli --input '{"path":"README.md"}' --session sessions/store.acf
patchwork evidence sys.workspace                  # what is known about a System, by strength
```

Same Rust functions as the UI; one JSON envelope per command.

## 12. New Systems, crates and block types

| System | Crate | Owns |
|---|---|---|
| `sys.isolate` | `pw-isolate` | Island closure, boundary classification, policy resolution, enforcement planning; Lean mirror |
| `sys.run` | `pw-run` | Session lifecycle (plan → prepare → execute → collect), adapter admission and invocation, sandboxing, result parsing |
| `sys.stitch-rt` | `pw-stitch` | In-process interposition runtime + `#[pw_stitch]` macro (E2) |
| `sys.script` | `pw-script` | PatchScript (Nif Script port) incl. `isolate`, `run`, `ping` |

Default plugin `patchwork-testing` (types): `testing.session`, `testing.stitch-policy`,
`testing.run`, plus a `session` render profile. Default plugin `patchwork-verify`: the tool
adapters of §7.

## 13. Contracts to add (rule ids)

| Rule | Statement |
|---|---|
| `isolate.selection-captured` | A run's island is fixed at start and never broadened. |
| `isolate.boundary-partition` | Every Stitch is exactly one of inbound / outbound / internal / external (Lean). |
| `isolate.policy-explicit` | Every boundary Stitch has a policy; defaults are `block` (outbound) and `observe` (inbound). |
| `isolate.enforcement-reported` | Each run reports the enforcement tier per boundary Stitch; E0 is never reported as enforced. |
| `isolate.leak-detected` | A call through a `block`ed Stitch observed during a run fails the run. |
| `run.targets-owned` | Destructive tools target only session-launched processes/endpoints. |
| `run.reproducible` | A run records revision, seed, tool version, adapter version and policies. |
| `run.cancellable` | Cancellation reaches running tools; the sandbox is released only when processes exit. |
| `evidence.no-upgrade` | (existing) Statistical/test/fuzz evidence never satisfies a proof obligation. |

## 14. Phased plan

| Phase | Delivers | Exit criteria |
|---|---|---|
| **V1 Selection & boundary** ✅ | Multi-select in graph/tree; `pw-isolate` island + boundary; boundary view in the graph; Lean `Isolation.lean` (partition, closure) | Selecting Systems shows inbound/outbound Stitches; Lean theorems build; CLI `session plan` prints the boundary. *Done 2026-10-31; box-select and Shift-range selection deferred to V2.* |
| **V2 Sessions as ACF** ✅ | `patchwork-testing` types; Sessions panel; policies via Isolation tab; save/load sessions | A session round-trips through ACF and git diff. *Done 2026-10-31 (ADR 0010): sessions live in the Isolation panel; `record`/`observe` policies wait for E2 (V5).* |
| **V3 First runs** ✅ | `pw-run` with `cargo-test` + `lean` adapters at E0/E1; Runs pane; evidence blocks | Running a session over `sys.core` executes its crate tests and the Lean modules its contracts name; evidence appears on the System. *Done 2026-10-31 (ADR 0010) on `session.isolation`; evidence is the stored run, not yet `evidence.record` blocks.* |
| **V4 PatchScript** | `pw-script` port with `isolate`/`run`/`report`; Scope Run / Block layers | The §6 scripts run headless and in the UI with Nif Kit's budgets and receipts |
| **V5 In-process stitches** | `pw-stitch` E2 (block/stub/fault/record/observe), `ping`, leak detection | Blocking a Rust Stitch makes calls fail inside the island; a leak is reported |
| **V6 Fuzzing** | `cargo-fuzz`/`proptest` adapters on entry points; crash triage into evidence | Fuzzing an island's inbound Stitches yields reproducible crashes linked to Stitches |
| **V7 Network & OS isolation** | Per-session proxy (E3), Job Object / namespace sandbox (E4); `zap`, `bombadil` adapters | ZAP scans only the island's endpoints with outbound blocked at the proxy |
| **V8 Statistics** | `observe`/OTLP observations, coverage per island, Bend kernels, graph heat overlays, Impact pane | Observed reach and frequencies per session shown on Systems and Stitches |
| **V9 Assume–guarantee** | Contract-backed stubs, conformance obligations, composition theorem | A two-island proof composes in Lean; stub conformance is checked |

V1–V3 depend only on what exists today plus the workspace store for revision stamping
(roadmap Phase 1); E2 onward needs the code indexer (symbols for Stitches).

## 15. Decisions (accepted 2026-10-31, ADR 0005)

1. **Isolation default for multi-select:** recommend `together` (one island), with
   `separately` one click away — matches "select multiple systems to do isolated tests all at
   once" while keeping Stitches between selected Systems live.
2. **Where sessions live:** recommend `sessions/*.acf` in the Work Space (reviewable, shareable),
   with run outputs under `.patchwork/runs/` (not committed).
3. **First language for E2 interposition:** recommend Rust only (PatchWork itself, Nif Kit),
   other languages via E3/E4 until indexers exist.
4. **Destructive-tool gate:** recommend explicit per-plugin enablement plus a per-session
   confirmation the first time a destructive adapter runs.
5. **Windows sandboxing depth for V7:** Job Objects + per-session proxy first; containers
   (Docker/WSL) optional where present.

## 16. Risks

- **E2 requires code changes** in the system under test (`#[pw_stitch]`); some teams won't want
  that — E3/E4 and E0 remain available and are reported honestly.
- **Tool fragility** (versions, platforms — cargo-fuzz on Windows, ZAP startup times): adapters
  must detect and report, not guess.
- **False confidence:** an island that passes under stubs proves little if stubs are wrong — hence
  stub conformance obligations (V9) and leak detection (V5) are part of the design, not extras.
- **Scale:** boundary computation is cheap; runs are not — budgets, cancellation and parallel
  per-island scheduling (Nif Kit's independent Block jobs) are required from V3.

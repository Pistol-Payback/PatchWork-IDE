# Verification references (proofs, models, statistics, testing, security, isolation)

Paths are relative to `references/<id>/`. Surveyed 2026-10-31; every path was checked to exist.

## Proofs and models

### lean4 — Lean 4 (PatchWork pins v4.35.0)
Lean + C++ kernel/runtime; Apache-2.0.
- `src/Init/SimpLemmas.lean`, `PropLemmas.lean`, `Core.lean` — core lemmas available without imports.
- `src/Init/Tactics.lean` (tactic syntax), `src/Lean/Elab/Tactic/` (elaborators).
- `src/lake/README.md`; `src/lake/Lake/CLI/{Main,Build,Help,Serve}.lean` — the `lake` CLI.
- `src/lake/schemas/lakefile-toml-schema.json` — schema for `lakefile.toml`. `tests/lake/` — fixtures.

### theorem-proving-in-lean4 — the book
Verso book; Apache-2.0.
- `book/TPiL/Tactics.lean`; `PropositionsAndProofs.lean`, `QuantifiersEquality.lean`, `InductionAndRecursion.lean`.
- `book/TPiL/InteractingWithLean.lean` — modules, `simp`/`instance` attributes. `book/lakefile.toml` — example project.

### tlaplus — TLC / SANY
Java (Maven/Ant); MIT.
- `USE.md` — CLI (`java tlc2.TLC`, `tla2sany.SANY`, REPL), library use.
- `tlatools/org.lamport.tlatools/src/tlc2/TLC.java` (entry, options); `.../src/tla2sany/` (parser).
- `docs/invariants-and-properties.md`, `docs/assumptions-and-invariants.md`.
- Gotchas: Java 11+; SANY not thread-safe, TLC has global static state → **always run as a subprocess** (a natural `tool` adapter).

### quint — typed specs over TLA+ semantics
TypeScript (npm package @informalsystems/quint 0.33.1) + Rust evaluator; Apache-2.0.
- `docs/content/docs/quint.md` (CLI; some commands unimplemented), `lang.md`, `builtin.md`.
- `docs/content/docs/{model-checkers,checking-properties,model-based-testing}.mdx`.
- `quint/src/{cli,cliCommands,tlc,apalache,itf}.ts` — CLI, backends, ITF trace format. `examples/`.

## Statistics

### bend1 — Bend 1 (installed `bend-lang` 0.2.38; used by `analysis/bend`)
Rust. See its `README.md`, `GUIDE.md` and `docs/` for the language PatchWork's kernels are written in.

### hvm2 — HVM2 (installed `hvm` 2.0.22)
The runtime under Bend 1 (`bend run-rs` / `run-c` / `run-cu`).

### bend2 — Bend 2 (successor; not used yet)
TypeScript on bun; compiles to C/CUDA/Metal/JS; Apache-2.0.
- `guide/GUIDE.md` (+ `EFFECTS.md`, `SHADERS.md`); `README.md` (limits ~lines 220–252); `WONTFIX.txt`.
- `bend2/docs/BendRT/main.typ`, `bend2/docs/BendTT/main.typ`; `bend2/bendtt.lean`.
- Gotchas: **no Windows (WSL only)**; Bend 1 programs and HVM do not carry over; clang 14+ or CUDA 12 for native.

### opentelemetry-specification — trace model
- `specification/trace/api.md` (Span, SpanContext, SpanKind, links, status), `specification/trace/sdk.md` (sampling, processors, exporters).
- `specification/overview.md`, `glossary.md`; `specification/protocol/otlp.md`, `file-exporter.md`; `specification/context/`.

### opentelemetry-semconv — mapping spans to Stitches
- `docs/rpc/rpc-spans.md` (Stable), `grpc.md`, `json-rpc.md`, `connect-rpc.md`.
- `docs/db/database-spans.md` (Stable); `docs/http/http-spans.md`; `docs/messaging/messaging-spans.md`.
- `model/rpc/spans.yaml`, `model/db/spans.yaml`, `registry.yaml` — machine-readable attributes.
- Gotcha: `OTEL_SEMCONV_STABILITY_OPT_IN` governs attribute-version migrations.

## Testing and fuzzing

### cargo-fuzz — libFuzzer for Rust (v0.13.2; MIT/Apache-2.0)
- `README.md`; `src/options/{run,build,cmin,tmin,coverage,list,init,add}.rs` (CLI flags); `src/project.rs` (layout, invocation); `src/templates.rs` (target template).
- Gotcha: **nightly; x86-64/AArch64 Unix-like only — not Windows** → the `cargo-fuzz` adapter runs under WSL on Windows (ADR 0005 §7).

### proptest — property testing (v1.12.0, MSRV 1.88; MIT/Apache-2.0)
- `book/src/proptest/`; `proptest/src/strategy/`, `proptest/src/test_runner/` (config, persistence, shrinking); `proptest/src/sugar.rs` (`proptest!`).
- `proptest-state-machine/src/` — state-machine testing (Stitch protocols); `proptest-derive/` — `#[derive(Arbitrary)]`.

### hegel — Hegel property testing (Rust frontend `frontends/rust`, crate `hegeltest`)
Replaces the archived `hegel-rust`. Start at `README.md`, `AGENTS.md`.

### bombadil — UI/terminal property testing (Antithesis; Rust + TS spec API; MIT)
- `docs/manual/src/03-specification-language.md`; `02-getting-started.md`, `04-workflows.md`; `docs/manual/src/partials/{cli-reference,typescript-reference}.md`.
- `lib/bombadil/src/specification/{index.ts,actions.ts,verifier.rs}`; `lib/bombadil-ltl/src/` (LTL evaluation).
- Gotcha: macOS/Linux only.

### openthesis — deterministic simulation testing (Go 1.25; **AGPL-3.0-only**)
- `README.md` — CLI (`campaign`, `find`, `replay`, `shrink`), SDK assertions (`Always`, `Sometimes`, `Reachable`, `Maximize`, `Explore`).
- `internal/fault/{schedule,adaptive,network,node,script}.go` — fault scheduling (model for `fault` policies).
- `internal/clock/clock.go`, `internal/prng/prng.go`, `internal/snapshot/` — determinism.
- `examples/etcd/openthesis.json`; `sdk/rust/`.
- Gotchas: Linux + KVM only; full determinism needs patched KVM; AGPL — read, don't vendor.

## Security

### zaproxy — ZAP core (Java/Gradle; Apache-2.0)
- `zap/src/main/java/org/parosproxy/paros/CommandLine.java` — `-daemon` / `-cmd` (mutually exclusive).
- `zap/src/main/java/org/zaproxy/zap/{DaemonBootstrap,HeadlessBootstrap}.java` — headless startup.
- `docker/{zap-baseline,zap-api-scan,zap-full-scan}.py`; `docker/Dockerfile-stable`.

### zap-extensions — Automation Framework (what the `zap` adapter generates)
- `addOns/automation/src/main/javahelp/org/zaproxy/addon/automation/resources/help/contents/` — `automation.html`, `environment.html`, `tests.html`, `job-*.html`, `test-*.html`.
- `addOns/automation/src/main/resources/org/zaproxy/addon/automation/resources/*-{min,max}.yaml` — per-job plan templates.
- `addOns/automation/src/main/java/org/zaproxy/addon/automation/{AutomationPlan,AutomationJob}.java`, `addOns/automation/src/main/java/org/zaproxy/addon/automation/jobs/` — core jobs: activeScan(-config/-policy), addOns, delay, exitStatus, requestor.
- Jobs from other add-ons: spider, spiderAjax, client, openapi, graphql, soap, postman, pscan, reports/outputSummary, replacer, alertFilters, scripts, sequence, exim, params, wappalyzer, insights, authhelper, mcp, llm.

## Isolation mechanisms

### toxiproxy — TCP fault injection (Go; MIT) — model for E3 `fault`/`block`
- `README.md` — toxics (latency, down, bandwidth, slow_close, timeout, reset_peer, slicer, limit_data, packet_loss); HTTP API on port 8474, including the populate endpoint.
- `toxics/` (`toxic.go` + one file per toxic); `CREATING_TOXICS.md`; `client/`, `api.go` (routes); `METRICS.md`.
- Windows amd64 binaries are published.

### winfsp — Windows user-mode file systems (C; **GPLv3 + FLOSS linking exception**)
- `doc/WinFsp-API-winfsp.h.md`, `WinFsp-API-launch.h.md`; `inc/winfsp/winfsp.h`; `inc/fuse/`, `inc/fuse3/`.
- `doc/WinFsp-Tutorial.asciidoc`, `Native-API-vs-FUSE.asciidoc`, `WinFsp-Design.asciidoc`, `WinFsp-Service-Architecture.asciidoc`.
- Gotcha: check the exceptions in `License.txt` before shipping anything that links it.

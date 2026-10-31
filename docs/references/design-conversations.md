# Reference: design conversations (non-normative)

Summary of two ChatGPT design conversations shared by the project owner on 2026-10-31.
Reference only; contracts in `docs/contracts/` are authoritative.

## Formalize Architecture Properties

- Use one **contract format** shared by all verifiers (Lean, TLA+, ZAP, simulated clients,
  performance tests) with categories safety / liveness / security / performance /
  optimization. → adopted as `schemas/architecture-contract.schema.json`.
- **Statistical control-flow mapper** for blast radius: combine a static graph (potential
  reach), a dynamic graph (observed reach under named workloads) and a statistical impact
  model (frequency, criticality, confidence, regression history, unknowns). Frequency is not
  risk; correlated paths are not combined by multiplying edge probabilities; statistics never
  replace proofs. → `docs/verification.md`, `schemas/impact-report.schema.json`.
- First milestone: *given a git diff, list affected functions, routes, DB operations, tests
  and invariants, with an explanation of each connection.*
- Prior art to evaluate before building: GitNexus, Codebase-Memory-MCP, Joern (CPG),
  CodeQL, SCIP, OpenTelemetry, Vihren Atlas, Antithesis/Bombadil, CodeScene, Code System Graph.

## Code indexing IDEs

- Native Rust CLI with an embedded graph store and pluggable language frontends; agents call
  the CLI and get JSON; optional resident process for warm indexes.
- Three separable parts: language intelligence, graph storage/incremental indexing, query.
- SQLite (WAL) favoured for multi-process CLI access; LadybugDB (ex-Kùzu) and Joern
  Flatgraph are benchmark candidates if traversal becomes the bottleneck. Size budget up to
  ~10 GB is acceptable — optimise for speed, not footprint.
- Owner's pipeline: `build` imports a root folder; for the session **the database is the
  source of truth**; opening a file queries it; saving writes to it. Recommended: source
  bytes canonical, semantics derived; revisioned transactions with snapshot isolation;
  separate "source committed" from "analysis synchronised"; explicit publish back to a git
  worktree; study rust-analyzer/Salsa for incremental recomputation; VS Code
  FileSystemProvider or WinFsp/FUSE as later projection options.

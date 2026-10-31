# Research: persistent System mapping and isolated execution

Date: 2026-10-31. Status: research and recommendations; not an accepted contract or implementation approval.

## Finding

Established approaches cover the capabilities PatchWork needs. The strongest combination is architecture conformance mapping, compiler-backed semantic indexing, and build-system dependency planning. Language plugins are the right place to combine these into executable isolation for their supported languages and constructs.

The owner's scope is explicitly per language plugin. PatchWork does not need one extractor that supports every language. Reliability should be evaluated against each plugin's declared support: which source constructs it understands, which dependencies it captures, which selections it can compile, and which boundary policies it can actually enforce.

The architecture layer can remain generic. Its job is to preserve System identity and intent, request a language-specific plan, and retain the evidence and limitations returned with that plan. A plugin can support fine-grained analysis before it supports equally fine-grained executable extraction.

## Established precedents

| Approach | Established capability | Application to PatchWork | Limit to preserve |
|---|---|---|---|
| Software Reflexion Models | Maps an extracted source model onto a declared high-level architecture and compares their relationships. | Direct precedent for ACF Systems, source membership, and declared versus discovered Stitches. | The mapping and dependency extraction are separate inputs; the technique does not itself compile extracted code. |
| Sonargraph | Architecture DSL groups physical or logical code components with filters, exceptions and priorities; named interfaces/connectors constrain dependencies. | Richer membership selectors and explicit mapping coverage. | A conforming architecture diagram is not an execution boundary. |
| Bazel | Configured target queries and action queries expose dependencies, build commands, inputs and outputs. | Model for the plugin's build closure and build receipt. Integrate it where a project already uses it. | Graph fidelity depends on build rules and declared/discovered inputs; configuration matters. |
| Pants | Addressable targets, dependency inference, explicit dependency additions and transitive dependency collection. | Model for selecting fine-grained work and preparing its inputs. | Imports cannot infer every resource dependency; supported backends determine granularity. |
| SCIP + compiler/language tooling | Interchange for semantic symbols, occurrences and relationships. | Portable index input; language plugins classify calls and other dependencies. | References alone are not an exhaustive executable call graph or durable rename identity. |
| Glean + Salsa | Persistent fact provenance/invalidation (Glean); incremental computation over tracked inputs (Salsa). | Keep membership, dependencies and evidence synchronized with source/configuration changes. | These mechanisms do not extract executable programs. |
| Frama-C Slicing | Produces compilable C slices preserving an explicitly selected observation/property under its analysis assumptions. | Concrete precedent for a C plugin's executable extraction capability. | The preservation criterion must be specified; the official plugin page reports limited support and no active development. |

Sources: [Reflexion Models worked example](https://www.cs.ubc.ca/~murphy/software/rmtool/rms.html), [Sonargraph components](https://eclipse.hello2morrow.com/doc/standalone/content/architecture_components_artifacts.html), [Sonargraph interfaces](https://eclipse.hello2morrow.com/doc/standalone/content/architecture_interface_connectors.html), [Bazel cquery](https://bazel.build/query/cquery), [Bazel aquery](https://bazel.build/query/aquery), [Pants targets](https://www.pantsbuild.org/stable/docs/using-pants/key-concepts/targets-and-build-files), [SCIP schema](https://github.com/scip-code/scip/blob/main/scip.proto), [Glean incrementality](https://glean.software/docs/implementation/incrementality/), [Salsa](https://salsa-rs.github.io/salsa/how_salsa_works.html), [Frama-C Slicing](https://www.frama-c.com/fc-plugins/slicing.html).

Reflexion Models are an especially close match: the author's GCC example maps functions in a file to an abstract Optimization component and investigates the actual calls behind architectural edges. The method distinguishes expected relationships found, unexpected relationships found, and expected relationships not found. PatchWork should retain those underlying source facts so an edge can explain itself.

Sonargraph demonstrates that logical ownership need not follow directories: logical components can be types or, for C/C++, functions. Its documented treatment of unassigned components also exposes a useful distinction: dependencies involving an unassigned component are not architecture violations. PatchWork should report coverage independently and require adequate coverage for a requested isolation claim. A clean conformance result with incomplete mapping is insufficient.

For Windows execution, [BuildXL's sandbox design](https://github.com/microsoft/BuildXL/blob/main/Documentation/Specs/Sandboxing.md) is a useful additional reference: it monitors file accesses, probes and directory enumeration, and can reject undeclared accesses. This informs build-input accounting, not proof that arbitrary function calls were intercepted. [Bazel supports Windows](https://bazel.build/configure/windows); [Pants documents WSL 2](https://www.pantsbuild.org/stable/docs/getting-started/prerequisites). Neither should become a mandatory replacement for Cargo merely to obtain their architectural patterns.

## Current PatchWork evidence

The accepted language-pack design already separates Cut, Build and Flow. That separation is supported by the research. The following observations are from the current source, not inferred from the screenshot or the pasted conversation:

| Source | Current behavior | Consequence |
|---|---|---|
| `crates/pw-isolate/src/code.rs:261`, `membership` | Whole-file ownership through most-specific path globs; overlap diagnostics. | Useful explicit architecture mapping, not function-level ownership. |
| `crates/pw-isolate/src/code.rs:203`, `cargo_manifest` | Line-based runtime dependency-name extraction. | Not Cargo's resolved build/test graph; aliases, configuration and build/dev dependencies need a different provider. |
| `crates/pw-isolate/src/code.rs:429`, symbol resolution | Reduces a qualified symbol to its final name and searches Rust item definitions. | Qualified homonyms are not distinguished semantically. |
| `crates/pw-isolate/src/code.rs:475`, `references` | Finds identifier text mentions. | Mentions are not necessarily calls. |
| `crates/pw-isolate/src/lib.rs:96,138,173` | Computes selection containment and partitions declared Stitches. | Correctness of the declared graph does not establish completeness of source crossings. |
| `crates/pw-run/src/lib.rs:304`, `Context::crates`; `crates/pw-run/src/tests.rs:90` | Selects owned crates and invokes Cargo test commands by manifest. | Limits which crates' test suites run; does not remove or substitute their real dependencies. |
| `crates/pw-run/src/lib.rs:348`, `revision` | Uses HEAD or HEAD+dirty, excluding untracked files. | Different dirty source contents can share the same label. It is not an immutable evidence snapshot. |

`crates/pw-index` is not present. The revisioned store, stable symbol ownership and language-pack island-build integration remain planned. This is consistent with substantial parts of the contracts, but the pasted explanation sometimes describes planned capabilities too strongly.

## Recommended persistent mapping

Persist architectural intent separately from the revision-specific facts that resolve it. The following record shapes are recommendations, not a new schema:

| Record | Essential information |
|---|---|
| System | Existing stable ACF block ID, declared membership selectors/exceptions, hierarchy and policy. |
| Source entity binding | PatchWork entity ID, root ID, source snapshot, language/plugin, qualified symbol, file/range, content digest, binding status and lineage evidence. |
| Membership | System ID, entity/build target, selector that matched, mapping revision, ambiguity/unresolved status. |
| Dependency fact | Source and destination, relation kind, configuration, producing tool/version, evidence location, completeness/unknowns. |
| Execution plan | Captured selection, actual compilation units, dependency closure, real versus substituted dependencies, harness, commands, limits and achieved enforcement. |
| Evidence | Exact plan/input identity, tool versions, environment, outputs, assumptions and property being tested/proved. |

Relations should include more than calls: type use, trait/implementation requirements, macro expansion, build-time input, generated source, resource reads, shared state and external effects can matter. Their definitions and extraction belong to language/tool plugins. Plugin data can expose these relations without hard-coding language concepts into Rust core.

Within the ownership model, a helper remains owned by its declaring System even when another System needs it. A dependency becoming part of a build closure does not transfer ownership. Parent Systems aggregate their descendants. Multiple conceptual views can reference code without creating multiple executable owners; any such extension would need its own contract decision.

The selected System set and the material required to build it are distinct. Adding necessary libraries to a build plan must not silently add their Systems to the test selection. If a fine-grained selection requires compiling its containing crate, report that fact and whether nonselected implementation remains linked or reachable. Strict isolation requests should fail when required policies cannot be enforced; a weaker mode can be explicitly chosen and labelled.

## Rust plugin: credible implementation path

1. **Resolve build units using Cargo.** Use `cargo metadata --format-version 1` with recorded feature/target settings for package and target facts. Keep dependency kinds. Include build scripts, proc macros, generated inputs and relevant test dependencies in planning. Metadata is a starting point, not a complete list of action inputs: execute through Cargo and capture build artifacts/inputs at the strength the plugin promises. Cargo feature resolution can unify features, so the effective invocation matters. Sources: [Cargo metadata](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html), [resolver](https://doc.rust-lang.org/cargo/reference/resolver.html), [build scripts](https://doc.rust-lang.org/cargo/reference/build-scripts.html).
2. **Resolve code membership semantically.** Retain tree-sitter for syntax spans; use rust-analyzer/SCIP for definitions and references. Add language-aware AST/HIR/MIR classification for calls and dependencies that references do not characterize. Explicitly represent unresolved dispatch or unsupported expansion.
3. **Support target-level execution first.** For the selected Workspace Store System, resolve `sys.workspace` to `pw-store`. Its current manifest declares `serde`, `serde_json` and `schemars`; Cargo supplies the configured transitive graph. Run the selected test targets with the required dependencies and report the scope. This delivers useful selected-System testing without testing the whole repository.
4. **Add strict substitution at supported seams.** Traits/injected implementations, feature-selected modules, or deliberately replaceable dependency crates offer concrete seams. Cargo `[patch]` changes dependency sources/packages and applies transitively; it is not a per-call switch. Replacing workspace path dependencies may require explicit manifest rewriting in a disposable projection. Compile and inspect the resulting plan to establish which implementation was selected. Source: [Cargo overrides](https://doc.rust-lang.org/cargo/reference/overriding-dependencies.html).
5. **Qualify function-level extraction separately.** Function membership can work before extraction. To compile an arbitrary selected set, the Rust plugin must account for types, impls, generic instantiations, macros, visibility, constants, initialization, drops and other compiler dependencies. It can support a defined subset and reject unsupported selections, or request a larger explicit execution boundary. This is a plugin capability, not a reason to restrict every ACF System to a crate.
6. **Attach proof evidence to the actual translated code.** Charon/Aeneas is a relevant Rust-to-Lean path. Record supported constructs, extraction version, source/configuration identity, assumptions and stub contracts. A theorem about the architecture graph is distinct from a theorem about a Rust implementation. The local Charon limitations document lists unsupported features and known unsoundnesses; qualification must check those. Source: [Aeneas](https://github.com/AeneasVerif/aeneas), local `references/charon/docs/limitations.md`.

This extends the accepted Cut/Build/Flow design; it does not require adopting a new build system. Other language plugins can make different choices. For example, a C plugin can evaluate Frama-C's slicing API, while a TypeScript plugin needs runtime/bundler substitution as well as compiler resolution. TypeScript `paths` alone does not rewrite emitted imports. Source: [TypeScript paths](https://www.typescriptlang.org/tsconfig/paths.html).

## Identity, chunking and change detection

The pasted discussion's distinction between identity and version is useful. Three corrections matter:

- A SCIP symbol is not inherently stable through renames or module moves. Its encoding includes named descriptors and package identity/version. Tree-sitter node IDs are tree-local, with limited reuse during incremental parsing. Persist PatchWork identity separately from current symbol bindings.
- Equal content hashes establish equal hashed content, not common lineage. Copying a function produces identical content in two places. Edits change hashes. Syntax fingerprints, quote anchors and structural differencing are candidate-matching evidence; splits, merges, duplicates and ambiguous moves must remain explicit. [GumTree](https://github.com/GumTreeDiff/gumtree) is established prior art for detecting structural moves/renames, not a proof of authorial identity.
- Diff mapping can track coordinates across known edits, but cannot by itself decide the semantic identity of a replaced or split region. Tree-sitter changed ranges describe syntactic structure, so they also cannot substitute for source-byte change detection.

Use authoritative edit/refactor transactions when available, re-resolve semantic bindings in the new snapshot, and preserve uncertain lineage as uncertain. A deterministic matching algorithm can still make an incorrect semantic match; determinism alone is insufficient to upgrade it to fact.

Keep physical storage chunks and logical source entities separate. A function can span storage chunks; one storage chunk can contain several functions. Syntax regions are useful index entities, and content addressing is useful for revisions, but neither establishes build closure. The workspace store can begin with whole-file blobs as already planned; chunk-level deduplication need not block reliable mapping.

Evidence invalidation must include relevant dependency and configuration changes. An unchanged function can behave differently after a type, constant, macro, generated file, resource, compiler flag or stub changes. Cache identity should incorporate the source snapshot, build configuration, mapping and boundary policies, tool/plugin versions, and the relevant dependency inputs. Glean's fact provenance and Salsa's tracked input model are useful references for computing this efficiently. Unknown dependencies require conservative invalidation.

## How to qualify reliability per plugin

Use a small adversarial fixture suite before claiming a capability. Establish expected membership, edges and execution results independently of the plugin's output.

| Fixture | Required observation |
|---|---|
| Rename/move with body edit; identical copied functions; split/merge | Preserve identity only with adequate evidence; surface ambiguity. |
| Same-named functions in different modules | Distinguish resolved symbols and actual call sites. |
| Feature-gated, target-specific and renamed dependencies | Match the actual build configuration and package identity. |
| Proc macro, build script, included generated file/resource | Include their relevant inputs and dependencies or explicitly reject the capability. |
| Trait object, function pointer, callback, FFI | Produce adequate conservative facts or report unresolved behavior. |
| Shared mutable state and initialization/drop effects | Capture required execution dependencies or refuse strict isolation. |
| Stubbed outbound boundary with an attempted bypass | Demonstrate the actual enforcement mechanism, not just a successful compilation. |
| Dependency/stub/toolchain changes without selected-source edits | Invalidate the appropriate evidence and cached plans. |
| Two dirty working trees and an untracked source input | Give distinct snapshot identities when effective inputs differ. |
| Bounded traversal or timeout | Mark the result incomplete and prevent a complete-closure claim. |

Report separate capability outcomes for mapping, semantic coverage, buildability, runtime enforcement and proof applicability. Passing one does not automatically pass the others. Statistical test prioritization can use partial/observed graphs, but a claim that omitted tests cannot be affected requires stronger dependency coverage.

## Local reference evidence consulted

Read-only references; no reference code was executed or modified:

- `references/scip/scip.proto:157,465,522,692`: symbol grammar, relationships, roles and occurrences. Locked commit `bbec5345bfae602b31286a9ec74e2c2042713f50`.
- `references/rust-analyzer/crates/rust-analyzer/src/cli/scip.rs:147,189,308,329,476`: moniker filtering, definition roles, empty relationships and symbol generation. Locked commit `9e0d1ec24eb81de12160ecfa7f31c89735bda951`.
- `references/tree-sitter/lib/binding_rust/lib.rs:1554,1641`: structural changed ranges and node-ID scope.
- `references/glean/glean/website/docs/implementation/incrementality.md`: fact ownership, visibility and derived provenance. Locked commit `502c31472bfbb17501976f87eaabc1abfeb0e971`. This ownership is index provenance, distinct from a System owning source code.
- `references/salsa/book/src/overview.md`: tracked inputs and deterministic incremental computations.
- `references/atlas/docs/trace-contract.md`: capability and partial-result reporting.
- `references/charon/docs/limitations.md`, `references/aeneas/documentation/aeneas-overview.md`: proof extraction path and limitations.

Research established suitability of these patterns, not measured performance or end-to-end isolation of a new plugin. The proposed qualification fixtures have not been implemented or run. No production code, accepted contracts, reference manifests or dependencies were changed for this research.

Repository validation: `scripts/check.ps1` completed successfully (Rust formatting, clippy and tests; architecture/plugin/example checks; editor snapshot; reference index; Lean; Bend). The architecture check reported syntax-tier analysis, 72 source files, 14 crates, zero violations and no truncation. This validates the existing repository, not the proposed isolation capabilities. Full gate output: `J:/CodexData/attachments/d480d5fd-ed2c-494c-b5ae-e6a284092bed/patchwork-research-gate.log`.

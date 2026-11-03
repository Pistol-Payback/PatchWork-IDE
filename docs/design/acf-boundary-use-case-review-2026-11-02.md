# Review of ACF boundaries against AI-authored code abstractions

Date 2026-11-02. Status is review evidence and recommendations, with no contract amendments implied. Read this with the [earlier adversarial brief](acf-ai-generated-use-case-review.md).

## Owner intent

ACFs express abstractions over code bases, workspaces and repositories using plugin-defined block primitives. AI models construct the graph and bind real Systems to exact code chunks. Scripts traverse and edit that same graph. Language/resource packs deepen the bindings and dependency analysis for their supported inputs, eventually qualifying extraction, repository cloning and isolated execution. PatchWork supplies first-class IDE support for these files through its plugin architecture.

The owner explicitly worries that the primitive format, ACF plugin and IDE services have acquired each other's responsibilities. The current request, in Codex chat `01a199b1-0d37-7412-a317-2f55a3a9b41b` titled “Review ACF design”, is the controlling clarification. The earlier brief links the supplied conversation with another model and records its local attachment provenance. That model's feature claims require independent verification.

## Scope and evidence

This review inspected the worktree at `J:/PatchWork/.claude/worktrees/eloquent-hawking-480b23`, committed HEAD `d1f369c`, including concurrent, uncommitted W1 edits. The separate visualizer checkout `J:/PatchWork-Plugins` was clean at `c9ce1e829aace421d584a9f1f24547723e26bb41` when inspected. Primary `J:/PatchWork` remains on a different baseline. These distinctions matter when another context builds or reviews the project.

W1 now adds one authored workspace ACF, root-qualified file discovery and combined facts. The earlier finding that every ACF can see only one root is superseded for the configured workspace ACF in the current edits. During the audit, the workspace view implementation changed again. At final inspection, `Workspace::view` retains the generated repository/configuration view and links the authored workspace ACF under its home repository. That separation can preserve workspace build/navigation actions, but opening the authored graph must independently deliver the integrated System map. The review concerns below describe what W1 still leaves open.

Evidence labels distinguish source inspection from design inference and proposed qualification. No desktop usability, extracted repository, or isolation guarantee was demonstrated by this audit. Source links identify the inspected worktree and can move as concurrent edits continue.

## Overall assessment

The direction supports the use case, but the whole path is not yet implemented or qualified. The codec/model and script handles are largely generic. Concrete boundary leaks remain in language routing, testing-session interpretation and foundation APIs. Important identity and evidence contracts are still specified only in future phases. Reliable mapping to a code span is a separate capability from extracting a buildable repository and enforcing its boundary.

The corrective action is to make all consumers honor the same primitive/adapter boundaries. Moving serialization into the visualizer or turning every limitation of today's Rust projection into a format rule would work against the owner intent.

## Recommended responsibility contract

| Layer | Owns | Inputs from adjacent layers |
|---|---|---|
| ACF core and codec | Block/member identities, primitive values, links, descriptors, generic structural validation, bounded graph access, frozen-record preservation | Declarative schemas; no filesystem root inference or language interpretation |
| Block packs | Domain vocabulary and declared field/link/role semantics | Registry protocol and permanent allocation rules |
| Language/resource packs | Selector interpretation, exact entity/region bindings, dependency/effect observations, supported extraction/build operations and explicit unknowns | Immutable source/provider snapshots and configuration |
| Workspace/store | Resource roots, permissions, document sessions, revisions and persistence | Explicit graph document and code/resource scope |
| Host services | Pack negotiation, admitted mutations, operation planning, manifests, executor orchestration and evidence receipts | Typed pack results, coverage and user-authorized operations |
| PatchScript and CLI | Bounded queries/edits through those services and the same candidate views | Host-issued handles and read/write authority |
| ACF visualizer/plugin | Scene/layout, tree and details, view overlays, navigation requests | Canonical graph identities and host data services |
| AI | Proposed abstractions, groupings and bindings; repair and maintenance through public APIs | Discoverable schemas, code observations and diagnostics |

Host ownership of sessions, script execution, primitive loading and admission is consistent with the accepted owner direction. Domain interpretation inside those services needs a declared adapter or registry contract. Native plugin admission and renderer choice remain host concerns. ACF bytes describe a graph; executing a build requires separately authorized host operations.

## Findings

### F1. Foundation ACF APIs still belong to the native visualizer in implementation

Priority high. Verified in source; the runtime design already specifies the intended correction.

The [host built-ins](../../crates/pw-host/src/builtin.rs#L15) register Patchwork and Console. The visualizer registers `acf:info`, `get`, `find`, `walk`, `links`, `pull`, mutations and conversion in [its native library](J:/PatchWork-Plugins/acf/native/src/lib.rs#L160). The [Registrar](../../crates/pw-host/src/lib.rs#L331) enforces plugin namespaces without implementing the proposed reserved foundation IDs.

Consequently the registered foundation route depends on loading native visualizer code. Existing hand-written CLI operations are useful, but they do not establish the promised uniform registered API for scripts and agents.

Recommendation is host-owned foundation registration over core/store, individual reserved function IDs, and thin CLI/script adapters. Keep rendering and view functions plugin-owned. Acceptance is to disable the native visualizer, discover a foreign block pack, create/read/traverse/edit its ACF through foundation functions, then enable rendering without changing graph meaning.

### F2. Script and native foundation reads can see different documents

Priority high. Verified boundary mismatch.

[Context::acf](../../crates/pw-host/src/lib.rs#L188) consults the active candidate view. The native visualizer's [view helper](J:/PatchWork-Plugins/acf/native/src/lib.rs#L68) opens the saved file. Its native call context has no candidate-view callback ([native adapter](../../crates/pw-host/src/native.rs#L195)). Direct script handles can therefore see an edit while `acf:get` sees saved state.

The runtime S0 row acknowledges this exception while marking S0 done. The exception is material to the owner's AI/script workflow. Mark the complete cross-service acceptance criterion pending until it passes.

Recommendation is to complete F1 or introduce a host-issued, candidate-aware data service across the native boundary. Preserve document identity, invocation lifetime and edit generation. Test edit → registered read → second edit → registered read, including calls through the real native bridge and expired-view refusal.

### F3. W1 qualifies files but does not establish globally unique code identity

Priority high. Verified implementation assumption with a concrete counterexample.

[Facts::qualify](../../crates/pw-index/src/lib.rs#L295) qualifies file paths while explicitly treating crate symbol paths as unique across roots. [Facts::entity](../../crates/pw-index/src/lib.rs#L123) returns the first matching path. Membership reports duplicates, then still [keys ownership by entity path](../../crates/pw-isolate/src/code.rs#L1156).

Two independent roots can each define `common::util::run`. The first entity match and overwritten ownership can disagree. Duplicate-path reporting does not give that join a valid identity. This directly threatens exact chunk mapping, Endpoint checks and later extraction.

Recommendation is scoped entity identity produced or disambiguated through the pack protocol. Include resource/root, package/provider, configuration and snapshot context; keep readable paths separate. Ambiguity must withhold authoritative ownership/extraction. Test colliding crate and symbol names in two roots, including incremental recuts, persisted bindings and baseline diagnostics.

### F4. Generic language consumers still interpret Rust and Cargo

Priority high for the extensible target architecture. Explicit Rust-first implementation shortcuts are not evidence of multi-pack support.

[workspace_facts](../../crates/pw-index/src/lib.rs#L401) invokes Rust indexing directly. [Rust-specific build dispatch](../../crates/pw-index/src/lib.rs#L682) is exposed by the generic index host. [ItemSelector](../../crates/pw-isolate/src/code.rs#L615) interprets Rust selectors and path semantics. Membership also interprets Cargo dependency/package conventions.

The design's intended pack-owned mapping is sound, but S7 remains necessary to realize it. W1's combined Rust facts do not complete that architecture.

Recommendation is operation routing by resource/region and declared capability, with Rust implementing the common adapter interface. Host services consume bindings and relationships instead of parsing language syntax. Prove this boundary with a second deliberately different pack and a mixed-language System, including explicit refusal when extraction is unsupported.

### F5. Testing-session representation is embedded in generic isolation code

Priority medium/high. Verified concept/schema ownership leak.

[session.rs](../../crates/pw-isolate/src/session.rs#L19) names `testing.session` and `testing.stitch-policy`. Session discovery reads literal `selects`, `policies`, `stitch`, `from`, `endpoint`, `policy` and `fault` members ([discovery](../../crates/pw-isolate/src/session.rs#L120)). Exact-type construction/update also limits valid subtypes.

A database plugin using `selects` for its own query model can be misinterpreted as a testing session. Renaming a testing member breaks generic host parsing even if its semantic role is preserved.

Recommendation is plugin-owned interpretation/construction via a nominated adapter, or validated semantic descriptors consumed by generic host machinery. The host retains execution authority. Test an unrelated `selects` link and a derived testing-session type.

### F6. Extensible storage currently exceeds extensible binding semantics

Priority medium/high. Verified current limitation; namespaced roles and structured claims are already proposed.

[FieldRole](../../crates/pw-core/src/registry.rs#L93) is a closed five-variant enum with string/string-list shapes. [BlockPack](../../crates/pw-core/src/registry.rs#L29) has no `accepts` declaration and denies unknown fields. Arbitrary plugin blocks can be stored, but the proposed database/provider claim and interaction semantics are not yet registered end to end.

Recommendation is an explicitly versioned role/provider and interaction protocol, with semantic identity distinct from display metadata. Define relationship acceptance and capability consumption independently from write authority. Trace a database schema/catalog claim through the registry, scripts, resolver, renderer, boundary analysis and evidence. Unrecognized semantic metadata must yield a diagnostic rather than an authoritative fallback.

### F7. Observation and read receipts do not carry the promised complete input contract

Priority high before absence-based mutation or qualified extraction.

[Facts](../../crates/pw-index/src/lib.rs#L90) has no explicit immutable revision/configuration/provider envelope; combined facts keep the first pack label. [Binding](../../crates/pw-index/src/lib.rs#L141) stores path, file, line, kind and fingerprint. Byte spans exist on Entity, but these structures alone cannot establish which exact source snapshot an exported chunk belongs to. Run snapshots elsewhere provide useful evidence and should be integrated, rather than treated as absent.

The [VM read record](../../crates/pw-script/src/vm.rs#L478) infers completeness from optional top-level `truncated` and `complete` JSON flags. It records the run document's edit generation, rather than a complete external read set. A missing flag is insufficient evidence that no outside caller exists.

Recommendation is host-owned observation/read receipts naming source snapshots, configuration, producers, semantic identities and the searched frontier, including failed lookups. Keep printable function values separate from that metadata. Until coverage is established, withhold dependent Apply and qualification conclusions. Test unavailable Reporting while proposing deletion of Billing.close, and a source/provider change between preview and Apply.

### F8. Mapping, E1 projection and repository extraction have different delivered status

Priority high for product claims. Verified qualification and execution limits.

[Rust qualification](../../packs/rust/QUALIFICATION.md#L13) supports whole library-package builds and explicitly excludes function-level extraction. Methods on re-exported types can remain reachable. [E1 execution](../../crates/pw-run/src/island.rs#L109) requires exactly one owned crate and refuses a crate in another primary root. [Clone/merge phases](clone-merge-build.md#L361) remain proposed.

The graph may describe a precise function or a multi-root System while that input remains ineligible for executable isolation. W1 improves graph mapping without removing these limits.

Recommendation is per-input map, resolve, extract, reproduce and isolate capability results. Keep authored ownership, selection, copied build closure, declared externals, origin consumers and enforced effects distinct. Qualify independent repository extraction and reintegration separately from a temporary build projection. Preserve the per-pack evidence strategy, including compiler use where the pack chooses it.

### F9. A configured workspace ACF still has special semantic privilege

Priority medium. Verified W1 consumer restriction, requiring an explicit design decision.

[code_files_for](../../crates/pw-store/src/search.rs#L270) searches all primary roots only when `is_workspace_acf` recognizes the configured file. Another ACF in the same workspace defaults to one root even if its blocks contain root-qualified claims. This supports the immediate default workspace graph, but not arbitrary AI-authored subsystem maps, alternative views or exported graphs with the same explicit resource bindings.

Recommendation is to separate the workspace's default-open document from the scope a claim may describe. Resolve explicit root/resource claims under the same workspace permissions for any admitted ACF, or document and enforce a clear supported restriction. ACF relocation should not silently change an explicit code binding. Test two authored ACFs describing overlapping chunks across roots and retain independent graph/binding namespaces.

## Documentation and build-process concerns

Several documents mix a normative target, a Rust-first exception, an accepted amendment and a completed phase. Update status at the specific operation boundary. In particular, S0's native-read exception, language-pack L1's missing schema, future roles, existing E1 projection and future clone/merge must not collectively read as a completed end-to-end workflow.

W1 also creates another phase named W1 alongside the older completed workspace W1a–W1d. Give the new milestone an unambiguous identity and reconcile the single-file path with composition fallback, CLI defaults, renderer entry points and build recipes. The generated-view path and the authored graph path need distinct lifecycle contracts even where the latter is the default view.

Native visualizer builds and rebuild recipes should consume the same generic host data APIs as other plugins. PatchWork building itself is dogfooding evidence; it does not prove arbitrary pack graphs work. Run one qualification with a foreign plugin vocabulary, a different source layout and no native visualizer, then run the same graph in the IDE with rendering enabled.

## Recommended implementation order

1. Record and enforce the responsibility table. Align statuses and phase dependencies with the actual service boundaries.
2. Finish foundation registration and candidate reads across CLI, scripts and native calls. Pin the no-visualizer and edit/read tests.
3. Establish resource/entity/observation identity and ambiguity handling before broadening W1 joins. Scope persisted bindings by graph and configuration.
4. Route mapping and extraction through pack capabilities. Complete structured claims and session interpretation without teaching generic services plugin member names.
5. Qualify the AI authoring loop on one multi-root ACF and an independent second graph. Include discovery, incremental construction, rejection/repair, save/reopen, navigation and stale updates.
6. Qualify a narrow Rust extraction profile into an independent repository, then reintegration. Require explicit outcomes for unsupported selections and mixed-pack seams.

The acceptance target is one consistent graph through authoring, traversal, mapping, rendering and execution planning. File serialization is one layer of that target. Source-specific extraction and enforcement remain pack-qualified operations.

## Verification limits

This was a read-only source audit apart from adding this report. No implementation, existing document or concurrent W1 edit was changed. The required `pwsh -NoProfile -File scripts/check.ps1` was attempted. It failed at `cargo fmt` on concurrent source changes in the desktop session, index, isolation and workspace implementation. Later compilation and test steps did not run. A passing repository gate would not by itself prove the workflows proposed here. Runtime candidate/native consistency, desktop navigation and independent clone/isolation remain unverified in this review.

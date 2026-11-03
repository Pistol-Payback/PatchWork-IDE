# ACF as primitives for AI-generated code maps

Review brief for an adversarial architecture and implementation review. Written 2026-11-02.

This document records concerns, recommendations and acceptance scenarios. It does not amend the owning contracts or establish that a capability has passed qualification.

## Intended outcome and evidence

ACF provides extensible block primitives through which an AI model constructs useful visual graphs and binds them to real code. Systems and Stitches are one vocabulary supplied by plugins. The graph may span repositories, languages and non-file resources. AI chooses the abstraction and grouping, while resolvers and validators establish specific facts about its bindings and relationships.

The immediate owner request is one authored workspace ACF describing PatchWork and PatchWork-Plugins, opened in PatchWork as a navigable graph. Selecting a block should reach its code in the correct root. Connections between repositories should receive the same appropriate analysis as connections within a repository. Composition remains useful when chosen for another graph.

Owner intent is evidenced by these conversation sources, in descending order of specificity.

- In the current conversation the owner states, verbatim, “ACFs are supposed to be a set of block primitive that allows AI models to generate these visual graphs map to code.” The preceding correction requests a review of “the documented architecture, design, and implementation.” The chat is titled “Review ACF design”, with Codex chat ID `01a199b1-0d37-7412-a317-2f55a3a9b41b` and workspace `J:\PatchWork`. This ID was verified through the desktop chat inventory. It is a locator for a reviewer with access to that desktop, rather than a public URL.
- The owner supplied an exchange with another model as [pasted conversation evidence](J:/CodexData/attachments/0d6f82f9-cc12-48f7-a664-a96ff5b54336/Pasted%20text.txt). In it the owner asks for a visual read of interacting Systems and explicitly rejects multiple ACF files for these two repositories. The model's implementation claims and proposed migration in that exchange are assertions to verify. They are not independent evidence that the features work. The attachment is local and must accompany the brief if the reviewer has no filesystem access. Its originating chat URL was not identified.
- [Project vision](../vision.md) describes AI agents mapping concepts into blocks and a semantic graph synchronized with source. [ACF runtime design](patchscript-acf-runtime.md), particularly sections 2, 11 and 14, supplies the proposed machinery. Read its current amendments alongside this brief.

## Review baseline and concurrent work

The reviewed design worktree is `J:\PatchWork\.claude\worktrees\eloquent-hawking-480b23`, branch `claude/eloquent-hawking-480b23`, committed baseline `d1f369c`. Source observations below were made at that baseline. The renderer source is in the separate `J:\PatchWork-Plugins` checkout and must be versioned separately when reproducing the review.

At document creation, uncommitted amendments already add W1 to the runtime design, ADR 0018 Amendment 2, and ADR 0019 decision 9. They propose a workspace `acf` configuration entry, root-qualified claims, one authored file, and indexing primary roots together. These changes address the earlier plan's per-repository authorship restriction. They are proposed worktree text, and the implementation paths below still need replacement. An untracked `crates/pw-index/examples/` directory also exists. This review leaves that concurrent work intact.

## Findings and recommendations

### 1. A graph's storage location currently chooses its code universe

**Verified in source.** `Workspace::code_root` chooses the primary root containing the ACF, with the first primary root as fallback. The CLI membership entry point enumerates that root's files and requests Rust facts there. This constrains a general block graph through its consumer, even if its structure can represent Systems from several repositories.

Evidence is [root selection](../../crates/pw-store/src/workspace.rs#L503) and [CLI membership](../../apps/cli/src/main.rs#L70).

**Recommendation.** Bind a claim to an explicit workspace root or resource identity, independently of the ACF's home. Define the base for unqualified paths, handling of unknown roots, exclusions, overlapping roots and reference roots. Keep the writable home of the graph distinct from the roots its blocks describe. Specify move and rename behavior for both code and ACF files.

### 2. Cross-repository dependencies currently lose function-level meaning

**Verified in source.** The workspace check constructs per-root membership without pack facts in that path. `repo_crossings` joins Cargo package dependencies to provider Systems. It cannot establish exact caller-to-target function relationships from that input. Endpoint-aware checks within one repository do not establish equivalent coverage across repositories.

Evidence is [workspace checking](../../apps/cli/src/main.rs#L842) and [repository crossings](../../crates/pw-isolate/src/code.rs#L1701).

**Recommendation.** Preserve resource root, package/provider identity, configuration, entity identity and snapshot through discovery, resolution, bindings, diagnostics and evidence. Two packages or symbols with the same name must remain distinguishable. W1's “index together” needs a protocol that supports separately configured toolchains and packs joining their observations. Compiler use stays a language-pack decision. An unavailable pack or unresolved join produces a scoped unknown.

### 3. The existing workspace scene is a navigation view

**Verified in source.** `Workspace::view` builds workspace/root/reference blocks and incorporates the Stitches ACF. The renderer lifts a mounted block absent from the current scene to its repository node. It does not thereby render every System from the referenced architecture files in one scene.

Evidence is [view construction](../../crates/pw-store/src/workspace.rs#L652) and the separate checkout's [mounted-target rendering](J:/PatchWork-Plugins/acf/native/src/graph/scene.rs#L314).

**Recommendation.** For a single authored graph, render its blocks directly with bounded expansion and source navigation. For composed graphs, define canonical block identity, shared-file deduplication, lazy expansion and incomplete coverage. Rendering choices must not change ownership, analysis coverage or island membership. Establish that different renderers and the CLI consume the same graph generation.

### 4. The AI authoring path needs qualification as a complete workflow

**Design inference and review question.** A schema and a mutation command do not alone establish that an AI can discover available primitives, inspect a graph, construct it incrementally, recover from a rejected edit and maintain it after code changes. Review the whole public path, including the foundation-function migration from the visualizer to the IDE.

**Recommendation.** Qualify registry/type/member discovery, bounded find and traversal, inspection of binding and coverage, admitted edits, typed diagnostics, save/reload, diff and stale-candidate rejection through the CLI. JSON conversion is an optional inspection edge. Test authoring with a plugin-defined type that core code does not name. An AI should receive enough error context to repair a rejected link without loading the entire graph.

### 5. An accepted drawing can still contain incomplete or wrong claims

**Design inference.** A passing structural check, resolved symbol or baseline entry establishes a narrower result than complete architecture discovery. AI can omit an entire System, select the wrong but resolvable function, invent an ownership boundary, or overlook a runtime connection.

**Recommendation.** Keep authored claims, derived observations and executor evidence distinguishable, with identities, generations and coverage. Present resolved, ambiguous, lost, unsupported and stale bindings explicitly. Preserve a searchable input inventory independent of successfully mapped claims. Existing baselined calls remain visible. Avoid adding Endpoints automatically just to silence diagnostics. Separate local call Stitches from runtime Threads while retaining an explicit relationship between a client implementation and the remote operation it performs.

### 6. Extensibility must extend through every consumer

**Design inference.** The format can support arbitrary plugin types while ownership closure, binding, rendering or tests still assume files, Cargo crates, or specific concept names. Typed claims, roles and resources are useful only if these consumers preserve them.

**Recommendation.** Trace one foreign plugin type end to end through registry, accepts policy, storage, script/CLI access, renderer, code/resource mapping, island planning and evidence. Include an embedded SQL region and a catalog object. A renderer's unfamiliarity with a type should affect its presentation fallback, while declared relationship and coverage semantics remain available to generic traversal. Do not infer executable isolation from mapping support.

### 7. W1 needs an explicit migration and scale contract

**Current proposal, not implementation evidence.** W1 now accommodates the owner's one-file request. Reconcile its authoritative authored ACF with the legacy generated view, composition fallback, config schema, CLI defaults, desktop entry point, scripts and code navigation. Clarify how multi-repository merge provenance is retained when one graph file lives in one repository.

**Recommendation.** Preserve stable block identities, bindings and baseline meaning when migrating existing architecture files. Define failure and retry behavior before retiring them. Benchmark the authored multi-root graph as well as composed graphs. Include first bounded CLI answer, reverse query, one-block edit, native scene expansion and retained memory. Binary encoding alone cannot establish those properties.

## Required adversarial scenarios

| Scenario | Observable result |
|---|---|
| AI creates one ACF with a caller in root A and provider in root B | Both bindings resolve to the correct roots; opening the file shows both Systems and their connection; each navigates to its source |
| Remove the provider Endpoint while retaining the call | The cross-root call receives the same missing-Endpoint classification as an equivalent intra-root call |
| Give two roots identical relative paths, crate names or symbol names | Binding uses explicit provenance or reports ambiguity; it never silently chooses the first root |
| Move the authored ACF without moving code | Explicit root/resource bindings retain their meanings; any changed relative-base interpretation is diagnosed |
| A code edit replaces an entity under its former name | Entity-following binding reports lost/ambiguous according to its policy; name-following binding reports the new resolution with provenance |
| Reporting is unavailable while AI proposes deleting Billing.close | Reverse-query coverage names the unsearched frontier; merge analysis withholds the safe-removal conclusion |
| A local client calls a remote API | Local symbol dependencies and the runtime Thread retain separate declaration and enforcement results |
| AI uses a new plugin block type for a schema and an embedded SQL region | Storage, traversal and CLI operate generically; pack resolution joins observations or reports an attributed unknown |
| A plugin is missing or an interaction is unaccepted | Frozen records survive; affected conclusions remain qualified; opening does not authorize native execution |
| AI submits a bad link, retries, then encounters a concurrent source edit | Rejection is repairable, no partial graph is published, and stale evidence cannot authorize Apply |
| The same graph is viewed collapsed, expanded and through another renderer | Presentation changes preserve canonical identities and analysis coverage |
| The graph grows to hundreds of thousands of blocks | Bounded authoring and inspection remain within published budgets and report truncation |

## Instructions for the adversarial reviewer

Review the whole ACF path against the owner intent above, including representation, registry and plugins, encoding and frozen records, scripts and CLI, code/resource mapping, workspace scope, renderer, evidence, islands and persistence. Read the current contracts and source rather than relying on this brief's conclusions. The listed findings are hypotheses to challenge.

For each requirement, classify it as implemented, partially implemented, specified only, contradicted, or unspecified. Name the owning function and contract, give a concrete counterexample, and propose the smallest coherent correction. Distinguish storage limitations from consumer assumptions, and published generations from complete query coverage. Evaluate the current uncommitted W1 amendments separately from the committed implementation. Identify any claim in this brief that the code disproves.

Return blocking findings first, followed by a dependency-ordered implementation recommendation and the acceptance evidence needed to call the intended AI-generated workflow supported. A test declaration or green unit test is evidence only for the behavior it actually exercises. Runtime usability and scale require their own observations.

## Evidence limits

This brief is based on source/document inspection and the supplied conversations. The author did not run the desktop workflow or measure graph performance. Source line anchors are baseline locators and can shift as concurrent work continues. Recheck checkout identities and working-tree changes before using the findings as current implementation facts.

The required `pwsh -NoProfile -File scripts/check.ps1` was attempted after writing this document. It stopped at `cargo fmt` with formatting differences in concurrent W1 source edits and `crates/pw-index/examples/peek.rs`; later checks did not run. Source edits appeared during preparation of the brief, including workspace root parsing and `code_files_for`. Evaluate that new implementation directly before treating findings 1 and 2 as descriptions of the latest worktree. This document does not report a passing gate.

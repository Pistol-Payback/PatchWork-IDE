# ADR 0029: The IDE owns its own concepts

- **Status:** accepted (owner, 2026-11-04).
- **Amends:** ADR 0027 (decision 2, one root folder, flat; the list of default plugins). ADR 0016 (default plugins).
- **Refines:** ADR 0017 (first-party plugins), ADR 0025 (production code never links a plugin).
- **Goes with:** ADR 0028 step 1, so the root moves once.

## Context

Splitting the plugins into repositories showed what each one is. Six of the nine held no code or almost none, and the
names didn't say what they did. Three were block types nothing used. Three more were concepts the IDE can't work
without: `pw-index` names `code.*`, `pw-isolate` names `testing.session`, and islands, impact and `check` have nothing to
act on without Systems. A plugin is something a Work Space can go without. These couldn't.

## Decisions

1. **`code`, `architecture` and `testing` are built-in block type packs,** in `crates/pw-plugins/packs`, with their
   published ledgers and permanent numbers. They load with no plugin. Their type names don't change, so no ACF is
   rewritten. Each stands for itself in a binary ACF's plugin table, as `core` does.
2. **The `architecture:*` functions are the IDE's,** in `pw_host::architecture`, reserved like the ACF foundation
   functions. `patchwork-architecture:systems` is now `architecture:systems`.
3. **`patchwork-architecture`, `patchwork-code` and `patchwork-testing` are retired.** `patchwork-flow`,
   `patchwork-evidence` and `patchwork-distributed` are removed: nothing produced their blocks. Contracts are JSON in
   `architecture/contracts`, runs are `run.json`, and control flow returns as a focused implementation when Phase 6 reaches
   it. `examples/plugins/aws-shop` carries the shapes it extends.
4. **`acf` is now `acf-graph`, "ACF graph".** It's the graph view of ACF files, and `acf:` belongs to the IDE's foundation
   functions. It holds the knowledge-graph profile, so core never names a plugin's renderer. `acf-graph:highlight`,
   `mark`, `unmark` and `layers` are its functions.
5. **Plugin repositories live in a `Plugins` folder,** `Plugins\<plugin>` under the Work Space root (ADR 0028), so PatchWork is
   `../../PatchWork` from every plugin and the Rust pack is `../patchwork-rust` from a sibling. This replaces ADR 0027 decision
   2's flat root.

6. **`testing.*` isn't an island.** An island branch is generated: a tree in `.patchwork\trees\<id>\` (ADR 0028) with a history of
   its own. `testing.*` is the types that describe a session, so it's in PatchWork beside the isolation code.

## Consequences

- ADR 0025's rule stands: production code links no plugin. PatchWork's tests of its own Work Space use fixture plugins,
  whose `fx.*` types now extend the built-in shapes.
- The test that runs the IDE's architecture functions with the Rust pack and the graph plugin together is in `acf-graph`,
  so PatchWork has no dependency on a plugin.
- Drawing a knowledge graph needs `acf-graph`; without it an ACF opens as its text outline.
- `architecture/contracts` moved to the Work Space root with the ACF, since `check` reads contracts beside the ACF that
  names them and every one is named there.
- Retired repositories stay on GitHub. History isn't rewritten: their block numbers are in the ledgers beside the packs.

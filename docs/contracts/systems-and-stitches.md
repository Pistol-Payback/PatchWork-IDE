# Contract: Systems and Stitches

Normative. Types: `crates/pw-plugins/packs/architecture.json`. Lean model:
`proofs/PatchWorkProofs/SystemGraph.lean`. PatchWork's own System tree:
`architecture/workspace.acf`, checked by `patchwork check`.

Systems, Endpoints and Stitches are the built-in `architecture` pack's block types
(`architecture.system`, `architecture.endpoint`, `architecture.stitch`; ADR 0013). Their generic rules come from
[block-model](block-model.md); the rules below are the plugin's extra invariants.

## Definitions

- **System** — an abstract block with a declared boundary. It may correspond to a crate, a
  package, a microservice, a module, or be purely conceptual (`kind: "abstract"`). Users and
  agents declare Systems so that any context window can understand where code belongs.
- **Sub-System** — a System whose `owner` is another System. Ownership forms a forest (ADR
  0014): a System three levels down, placed inside Groups, is still its owner's sub-System.
- **Placement vs ownership** (ADR 0014) — `subsystems` and a Group's `includes` only *place*
  blocks in the tree, for people; each System's and Group's `owner` slot says whose it is, for
  agents and tools. A System sits under PatchWork's `subsystems` only when no Group there
  includes it.
- **Group** (ADR 0011) — an abstract container for readers ("Plugins", "Rendering"). A System
  places it (`subsystems`) and owns it (`owner`); it `includes` Systems or groups without owning
  them, so a System can be in several groups while keeping one owner. A group owns no code and no Stitch names it.
  Its code, crossings, island and evidence are derived from the distinct Systems it contains,
  and at its owner's level it stands in for them in the render window.
- **Endpoint** — a function or API in a System's code (`symbol`) that another System reaches.
  Today it's an authored block; [ADR 0024](../decisions/0024-code-structure-is-derived.md) makes it a
  derived label on the function, with the Stitch as the authored rule. Not built yet.
  It belongs to the System whose code defines it (`endpoints` on the System). It is named after
  its function (`plan`, `Workspace::discover`; an external one after its crate), so the tree,
  Block Details and every function row agree. Endpoints are what
  exists in the code.
- **Stitch** — the connection between two Systems (`systems`: exactly two): the Endpoints of
  either one that the other uses (`endpoints`, references). There is **one Stitch per pair**. It
  is what a reader sees between two Systems; the Endpoints are what it is made of. Both of its
  Systems list it (`stitches`, forward, not owned), so it sits inside both — a block with two
  parents, as in NifSkope. The Concept Tree's Simple mode abstracts it away
  (`concealInSimple`); Full mode shows it under each System.
- **Direction** is derived per Endpoint: an Endpoint owned by A means B calls A through it. A
  Stitch with Endpoints of both sides goes **both ways** (callbacks, mutual calls). Each side
  whose Endpoints are referenced is one **crossing** (direction): isolating B makes B → A an
  outbound dependency and A → B, if present, an inbound entry point, each with its own policy.

```
   ┌──────────┐      Stitch       ┌──────────┐
   │ System B │ ────────────────► │ System A │     B uses Endpoints A owns:
   └──────────┘                   └──────────┘     arrow points B → A
```

Rendering: the plugin's `knowledge-graph` profile ([renderer](renderer.md)); interaction in
[ui-workspace](ui-workspace.md).

## Rules

Rule ids appear verbatim in `patchwork check` output (`violations[].rule`).

Every invariant is plain pack data enforced by the generic ACF rules
([block-model](block-model.md)); nothing in Rust knows the words System or Stitch.

| Invariant | Pack data | Rule id(s) | Also proved |
|---|---|---|---|
| Ids are unique | — | `block.unique-id` | |
| A sub-System's owner exists; ownership is a forest and each block is placed under its owner | System / Group `owner`: owner slot (`back`, `one`); `subsystems`, `includes`: forward, not owned | `block.link-target-exists`, `block.single-owner`, `block.owner-acyclic`, `block.owner-placed`, `block.tree-acyclic` | Lean `SystemGraph.parent` is the owner slot (single owner by construction) |
| A Stitch joins exactly two different declared Systems | `systems`: `required`, `crossing: sides`, target `architecture.system` | `block.required-link`, `block.link-target-type`, `block.crossing-two-sides` | Lean `SystemGraph.check_iff` |
| Each Endpoint a Stitch references is owned by one of its two Systems | `endpoints`: `crossing: via`; System `endpoints`: forward, owned | `block.crossing-via-owned` | Lean `SystemGraph.check_iff` |
| One Stitch per pair of Systems | — (crossing types) | `block.crossing-unique` | Lean `SystemGraph.check_iff` |
| Contract ids on a Stitch or Endpoint resolve | `contracts` field | `block.contract-exists` (`patchwork check`) | |
| Removing a System is safe only when no Stitch joins it | — (operation rule) | — | Lean `removeSystem_wellFormed` |
| Adding a well-formed Stitch for a new pair keeps the graph valid | — (operation rule) | — | Lean `addStitch_wellFormed` |
| Adding an Endpoint never breaks a Stitch | — (operation rule) | — | Lean `addEndpoint_wellFormed` |
| Each direction runs between a Stitch's two Systems | — (derived) | — | Lean `Stitch.crossing_joins` |
| Mounting repositories keeps each one's graph valid, and their union is valid | — (composition, ADR 0018) | `acf.mount-known`, the rules above on the composition | Lean `rename_wellFormed`, `union_wellFormed` |
| A dependency of one repository on another's crate is declared | the Work Space's Stitches ACF: a crossing block between qualified Systems | `workspace.crossing-declared` (`patchwork check`) | |

## Code membership

Systems encapsulate real code; isolation is only as honest as that mapping. `patchwork check`
(when the ACF declares any `paths`) and every island plan (`patchwork session plan`, the desktop
Isolation panel) map the ACF onto the **primary root that holds it** (ADR 0007, ADR 0018: a
repository's own ACF describes that repository; an ACF outside every primary root maps onto the
first one — `Workspace::code_root`, `pw_store::search::code_files_in`). Implementation:
`pw_isolate::code` — generic over types and field names (phase C6): a block owns code through the
field its type gives the `code` role (the architecture pack's `paths`), an item a crossing goes
through (an Endpoint) names its implementation in its `symbol`-role field, a block stands for
outside packages through its `packages`-role field, and any of them may be planned (its
tag's `lifecycle` role says `planned`). Block type packs declare the roles
([block model](block-model.md)); below, `paths`, `symbol`, `packages` and `status` name the
architecture pack's fields with those roles.

In a Work Space ACF (ADR 0018 amendment 2) `paths` may be **root-qualified**: `acf:**`
claims files of the primary root `plugins`, a bare glob claims the file's own root, and the files
and facts it is checked against carry the same qualifier, so every rule below holds across
repositories.

| Rule id | Statement |
|---|---|
| `system.code-owned` | Every source file (`rs lean bend hvm js ts html css py ps1 sh`) in the mapped root is owned by a System. |
| `system.paths-partition` | A file belongs to exactly one System: the **most specific** matching glob wins (most literal characters); a tie between Systems is a violation. A file owned by a sub-System is part of its parent's code. |
| `endpoint.symbol-resolves` | An Endpoint's `symbol` is defined in its owning System's code, unless `status: "planned"`. Defined elsewhere or nowhere is a violation; an owner with no readable code is `unknown`, not a violation. |
| `endpoint.symbol-called` | With a language pack, each resolved Endpoint a Stitch references is used — called, or named in a type or path, not merely imported — by a function the Stitch's other System (or a sub-System) owns. A method seen only by name (receivers are not resolved at the syntax tier) is `unverified`: an unknown, never a use, so it does not satisfy the rule (and is not reported as a violation either); otherwise unused is a violation, reported on the Stitch. A planned Stitch is not checked. `check` reports `endpointUse` (`called`, `unverified`, `uncalled`). |
| `system.selector-bound` | Every item selector in `paths` (`file-glob#Item`, `item:qualified::path`, `rust:qualified::path`) binds to at least one item; a lost one is reported with its last binding and candidates of equal fingerprint (*probable rename or move*, *ambiguous*, *no candidate*), never rebound silently. |
| `stitch.crossing-declared` | A runtime dependency from code owned by System B on code owned by System A (B and A not nested) needs a Stitch between A (or a sub-System) and B (or a sub-System) referencing Endpoints A owns. |
| `external.mapped` | A runtime dependency on a package outside the Work Space is claimed by a System's `packages` (an **external System**, `kind: "external"`). One violation per unclaimed package, naming its users. A crate another primary root of the Work Space provides is not outside it: that dependency is a crossing between repositories (`workspace.crossing-declared`). |
| `workspace.crossing-declared` | Each dependency of a repository's crate on a crate another repository of the Work Space provides is declared by a Stitch in the Work Space's Stitches ACF (the one `patchwork.workspace.json` names) whose two sides are the depending System and the providing System (or Systems that own them), ids qualified by repository (`plugins/sys.block-graph` ↔ `patchwork/sys.plugins`). One violation per pair. `check` reports them as `workspace.repoCrossings`. |
| `external.crossing-declared` | A System using a package an external System claims needs a Stitch between the System (or a part of it) and that external System (or a part of it) referencing an Endpoint the external System owns. One violation per System and external System, naming the packages. |

- **External Endpoints:** an Endpoint owned by an external System names a claimed package's
  crate path as its `symbol` (`tauri` for `cargo:tauri`; another crate is an
  `endpoint.symbol-resolves` violation). With a language pack it is *used* when code on the
  Stitch's other side refers into any package its owner claims — calls, types, paths and imports alike, since a derive needs only its
  `use`. External Systems are roots (one, or several under an `External` group — the ACF's
  choice); E1 builds keep them real (E0).

- **Calls outside a Stitch's Endpoints** (with a language pack): a Stitch between two Systems
  declares the dependency, but a call is checked against the Stitch's **Endpoints** on a
  correctly directed Stitch. Every reference between a caller and a target keeps all the kinds
  seen (`kinds`) and the strongest (`kind`: call over macro over path over type over use), so a
  function that both names and calls an item is a call. These must go through an Endpoint
  (`stitch.endpoint-missing`): a **call**; a **function or method used as a value** (a `path` to a
  `fn` / `method`, called later, so a function pointer cannot escape the rule); another System's
  **macro** (E1 facades do not re-export macros, so an isolated build fails on it). References to
  types, constants and statics are reported (`endpointMissing`) but are not violations: E1
  facades re-export public types (methods of re-exported types stay reachable, so they stay
  visible).
- **The baseline.** Today's accepted findings live beside the ACF (`<name>.endpoint-baseline.json`,
  written by `patchwork check --write-baseline`, reviewed like any diff). A finding's identity is
  consumer System, caller, provider System, target and kind: no file or line, so moving code
  keeps it, and a new caller of the same item is a new finding. A finding not in the baseline is
  a violation; an entry no longer found is `baseline.stale` (remove it: the baseline only
  shrinks, so fixing one finding never buys room for another); an unreadable baseline is
  `baseline.invalid`. Without a baseline file every finding is a violation, and the first one
  says how to record a baseline. **The baseline only compares what the pack saw:** without a
  pack's facts it is not compared at all (`baseline.skipped` in the report: no calls are known),
  and while the pack reports problems or inventory-wide limits, entries it no longer finds are
  suppressed (`staleSuppressed`), not stale; an entry whose consumer or provider a scoped limit
  touches is suppressed too. **Writing it** (`check --write-baseline`) is refused without facts or
  under pack problems or inventory-wide limits (it would drop what the pack merely missed),
  **carries forward** entries a scoped limit suppresses, and is refused when it would add findings
  to an existing baseline unless `--allow-new`; it reports what it added and removed. With
  `--require-pack` (the gate uses it) a skipped baseline is a violation (`baseline.skipped`), so
  Endpoint enforcement cannot silently stop on a machine without the pack. PatchWork's
  own baseline holds 232 calls across 34 System pairs (from 241: Endpoints were declared for
  new calls and some existing ones instead of baselining them); each is reviewed by
  target (some deserve an Endpoint, others should call through an existing one). A baselined call
  still appears in island planning and evidence.
- **On islands** an architecture finding is not a build prediction: `undeclaredOutbound` lists
  references from the island's code to items no declared Stitch's Endpoint names (any kind),
  `outsideCallers` the references from outside into the island's items (origin impact and merge
  review). Whether an isolated build withholds a function depends on its E1 plan and is said by
  the run's crate results, never by the plan.
- **Pack limits** (with a language pack): what the pack reports it could not do (`unsupported`:
  syntax errors, unreadable files, the walk cap, constructs it does not model) or failed at
  (`problems`: e.g. `cargo metadata`) reaches `check` (`packLimits`) with a **scope**: the file or
  crate it is about, or the whole **inventory** when it is about neither. The pack says which in
  the protocol (`limits`: `problem`, `file`, `krate`, `text`; `pw_index::FactLimit`), so the host
  never parses the text; only for an older pack without `limits` is the scope read from the
  text's leading file or crate name. A scoped limit reaches
  the islands holding that file or crate; an inventory-wide one reaches every island, whose
  coverage is then incomplete, so a selector that binds to nothing because the pack failed is not
  blamed on the ACF, and a shrinking baseline cannot mean the mapper simply saw less.
- **Nearby Stitches.** When no Stitch declares a crossing, `stitch.crossing-declared` names any
  Stitch near it (`near`): one in the **other direction** (it lets the provider use the
  consumer), or one at the **parent level** (it joins Systems that contain these two; a crossing
  between sub-Systems needs its own Stitch), so "no Stitch" is said only when there is none.
- **Unverifiable Stitches.** At the syntax tier, a Stitch whose referenced Endpoints are all
  methods is listed as `unverifiableStitches` (rule id `stitch.unverifiable`, reported, not a
  violation): the pack does not resolve receivers, so whether the other side uses them cannot be
  established there.
- **Orphans and unclaimed Systems.** A crossing end (a System) placed under another by a forward
  link but owned by nothing is an orphan: `island.owner-missing` (a violation), and placement
  alone never brings it into an island (island closure follows ownership; it takes forward
  targets nobody owns only when they are not crossing ends themselves, such as a System's
  Stitches, or when the placing block is a group). Lean: `Isolation.orphan_not_in_island`. A
  crossing end that claims no code at all (not external, not planned) is listed as
  `unclaimedSystems` (not a violation: a conceptual System may own nothing). An ACF with no
  block type declaring a `code` role gets `code: null` and `codeMapping` saying why, never a
  silently missing report.
- **Bindings** (the last observed resolution of each claim) are remembered by `check`, the
  desktop and **Runs** alike, only with the pack's facts, so a rename a Run sees first is reported
  lost with candidates next time. **Each ACF has its own history** (H3), keyed by its identity
  (`Workspace::acf_identity`: `<root id>:<path>`) at `.patchwork/index/bindings/<identity>-<hash>.json`
  under its home root: two ACFs over one repository never share or erase each other's. The
  history's header records the ACF's identity, the pack that observed it and a digest of the
  claims; each binding records the claim it was observed for, and a lost name uses its history
  only while that claim is unchanged. History from another pack is not used; a file holding
  another identity is never read or overwritten; an unreadable one is set aside as `.corrupt`. Saves are
  fail-closed (an in-process mutex, a lock file never stolen) and generation-checked: an analysis
  publishes only over the generation it read, so an older one never overwrites a newer one's
  observations. What reading or saving said is reported (`check`: `code.bindingHistory`, with
  `identity`, `file`, `notes`), never silent. Moving an ACF starts a new history until `acf:move`
  carries it.
- **Ambiguous identities** (with a language pack): an item selector that binds to several items
  (`glob#helper` matching every `helper` in its files) carves all of them but remembers only the
  first as its binding, so it is reported (`multiBound`: System, selector, count, first items) to
  be narrowed when one item is meant; a qualified path the pack gives to several items (two
  `impl` blocks of one type defining the same method) is reported (`duplicatePaths`), since
  references, bindings and baseline targets cannot tell them apart. A re-export whose target the
  pack could not resolve names nothing (`pw_index::Facts::entity` returns none), never its own
  `use` line, so a path through it is unresolved or dangling, not a crossing to the `use`.
- **Dangling references** (with a language pack): a reference whose path resolves into a crate
  of the Work Space but names no item there (`code.dangling` when **broken**). Paths into `std`,
  `core`, `alloc` or a dependency are externals, never dangling; a path naming a crate or a module
  (`use a_crate;`, `use m::{self}`) is not dangling; a path whose parent is a type (an enum
  variant, a trait item, an associated constant: members the pack does not index) is counted as a
  member reference (`memberRefs`), not dangling. **Broken** only when the target crate was indexed
  completely: no pack limit touches it (and none is inventory-wide), none of its `use` imports
  went unresolved, and it defines no `macro_rules!`; otherwise **unknown**, with the reason. A
  path through a module the pack did not index is unknown too. Islands and session runs carry the
  dangling references starting in them.
- **References outside functions and from unowned files** (with a language pack): a resolved
  reference outside any function (`use b::x;`, `impl b::Trait for T`, module scope) is a crossing
  from its **file**, owned by the file's System; a resolved reference whose caller or target lies
  in a file no System owns is counted as **unattributed** (per System it starts in, or the
  inventory), never dropped.
- **Unresolved references** (with a language pack): a reference the pack cannot resolve (a
  method call whose receiver is unknown, a glob import, a macro-generated item) is kept as an
  **unknown at the System it starts in** (the System owning the calling function, or the file
  for references outside functions; inventory scope when no System owns it), never dropped for
  want of a crossing: its destination may be another System. `check` reports `unresolved`
  (`count`, and per System `count`, `kinds`, the first `sites`); every island holding the System
  carries them (`session plan`'s `code.unresolved`, a session run's `islands[].unresolved`), so no
  island is reported closed while any remain. Unknowns are not violations (hard rule 5: listed,
  never hidden).

- **Item selectors** (with a language pack, ADR 0009): `crates/x/src/lib.rs#helper` (items named
  `helper`, or a `Type::method` suffix, in matching files) or `rust:pw_isolate::code::glob_match`
  (a qualified item). They beat file patterns; methods follow their type and module contents
  their module. A file keeps one owner; a selector *carves* an item out of it. Not built:
  `item:sql::public::users`, a qualified item in any language, the pack's path naming no file (ADR 0037).
- **One owner for every item** (ADR 0037, not built; `check` already works this way, fact reads don't): an item's owner is
  the System of the most specific item selector covering it, else its file's owner, and a part has its parent's.
  `pw_isolate::code::Claims` is the only implementation, and `membership` and fact reads both ask it. A file's owner comes
  from globs alone. A place rather than an item (a text search hit, an influence's file, an evidence locator) keeps its
  file's owner. Cost doesn't grow with the number of claims: no code path tries each claim on each item.
- **Exact symbols and call crossings** (with a pack): an Endpoint `symbol` resolves to the exact
  item, re-exports followed. Every resolved reference from one System's function to another
  System's item is a call crossing; `stitch.crossing-declared` applies to it as to crate
  dependencies, and the crossing records the Endpoint it reaches (and the Stitch that references
  it), when there is one.
- Globs: `*` and `?` within a segment, `**` across segments; relative to the primary root.
  Globs matching nothing are reported as `emptyGlobs`, not violations. A System marked
  `status: "planned"` (code not written yet) is listed in `plannedSystems` and its globs are not
  checked.
- **Analysis tier `syntax`:** dependencies come from Cargo manifests (`[dependencies]` and
  `[target.*.dependencies]`; dev and build dependencies are not runtime crossings) and symbols
  from Rust item definitions at the start of a line. The Rust language pack (ADR 0006) replaces
  both with `semantic` facts; call-site Stitches then follow *Derivation* below.
- An island plan reports, per island, its file count, crates, **undeclared crossings on its
  boundary** (coupling an isolated run cannot cut — unknowns, never hidden), members with
  no code mapped, and its **external crossings** (package, consumer, claiming System, evidence
  tier). External crossings are always outbound from the code that depends on them.
- External crossings are found at evidence tiers `manifest` → `ffi` → `dynamic` → `memory` →
  `unknown`; only `manifest` (Cargo) is built. Design:
  [code identity and externals](../design/code-identity-and-externals.md).

## Visibility across levels

When viewing System *P*, a Stitch direction whose owner is inside sub-tree *A* and whose caller
is inside sibling sub-tree *B* is drawn as an edge between the children of *P* that contain
them. Stitches between two Systems inside the same child are hidden at that level and
appear when the child is entered. (Lean lemma: planned, `liftStitch`.)

## Derivation

Stitches can be **declared** (written in an ACF such as `architecture/workspace.acf`) or **derived** by
the indexer: any resolved call site whose callee's file maps to a different System than the
caller's file. Derived Stitches that are not declared are reported as `stitch.undeclared`
(the call-site refinement of `stitch.crossing-declared`)
(warning), and declared Stitches with no supporting call site as `stitch.unused` (warning),
once `sys.index` exists.

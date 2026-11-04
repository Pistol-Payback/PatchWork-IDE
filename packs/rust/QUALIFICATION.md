# Rust language pack — qualification (L1)

The adversarial fixtures proposed in
[system-code-mapping research](../../docs/references/system-code-mapping-research.md#how-to-qualify-reliability-per-plugin),
mapped to the tests that exercise them. Expected results are fixed in the tests themselves, not
read back from the pack. Every row runs in the gate (`scripts/check.ps1`).

Capabilities are reported separately; passing one does not imply another:

| Capability | Status | Tier |
|---|---|---|
| **Mapping** — every declaration to a template, module paths, ownership by file and by item selector | Qualified for the fixtures below, and on PatchWork: nothing unclassified, no limit | syntax |
| **Semantic coverage** — references resolved to items | Partial: `use` paths (including `use` inside a function body), aliases, `crate`/`self`/`super`, re-exports, dependency names, bare type names that resolve, and calls written inside macro arguments (`json!(a::b(x))`, read off the token tree). Method calls, glob imports, trait dispatch and macro-generated items are reported unresolved | syntax |
| **Incremental cut** — `cut` with `changed` (and the host's `units`, skipping `cargo metadata`) | Re-cuts only the units owning the changed files and names them in `cutUnits`; the host's merge equals a full cut on the fixture (`pw-index` test) | syntax |
| **Buildability** — compiling a selection | A whole library package with its unit tests (E1). Function-level extraction: not supported | E1 |
| **Runtime enforcement** — outbound Stitches substituted, bypasses refused | Free functions: pass, stub (a panicking stub), block (a stand-in that fails at once; the real code is not compiled in, and the host sets aside tests that reach it); undeclared functions withheld and refused at build time. Methods of re-exported types stay reachable | E1 |
| **Semantic resolution** — functions and methods resolved by `rust-analyzer scip` | Report only (`symbols:report`). On `Registry::planned` (2026-11-04): every 7 known call sites, nothing extra, in 99 s at 3.4 GB. Not yet a fact tier | semantic |
| **Proof applicability** | Not supported (Charon/Aeneas track, ADR 0006) | — |

## Primitives

Every declaration of tree-sitter-rust has an outcome: `every_declaration_is_classified` holds
`cut::DECLARATIONS` to the grammar's own node types, and `every_declaration_of_patchwork_has_an_entity` walks
PatchWork's sources apart from the mapper and accounts for each one. Expected templates are fixed in
`src/primitives.rs`, not read from the pack, and `every_template_is_declared_and_the_fixture_reaches_it` keeps
every template reached.

| Construct | Template (`rust.`) | Base | Fixture | Unsupported or unknown |
|---|---|---|---|---|
| Crate root, `mod` (inline, file, `#[path]`) | `crate`, `mod` | `code.entity` | `every_construct_maps_to_its_template` | A `mod` with no file is a limit. `#![cfg]` on a scope is a limit |
| `fn`, nested `fn` | `fn` | `code.callable` | same; `a_nested_item_is_walked_and_its_calls_are_its_own` | Calling a nested item is unresolved |
| Inherent method, associated function | `method`, `assoc-fn` | `code.callable` | same; `shapes_carry_what_only_they_have` | Callers at the syntax tier |
| Trait item: required, provided; trait impl method | `required-method`, `provided-method`, `impl-method` | `code.callable` | same | Dispatch |
| `#[test]`, `#[proc_macro…]` | `test`, `proc-macro` | `code.callable` | same | Any attribute ending in `test` counts; what a proc macro generates is unknown |
| Closure | `closure` | `code.callable` | same | One written in a macro's arguments isn't seen |
| `struct`, `enum`, `union`, type alias | `struct`, `enum`, `union`, `type-alias` | `code.entity` | same | |
| Field (named, tuple), variant | `field`, `variant` | `code.entity` | same | |
| `trait`, associated const and type | `trait`, `assoc-const`, `assoc-type` | `code.entity` | same | |
| `const`, `static` | `const`, `static` | `code.entity` | same | |
| Generic, lifetime and const parameter | `type-param`, `lifetime-param`, `const-param` | `code.entity` | same | `for<'a>` binders are in the signature only |
| `impl`, `impl Trait for`, `impl !Trait for` | `impl`, `trait-impl`, `negative-impl` | `code.impl` | same | `forType` and `implements` are as written when syntax can't qualify them |
| `pub use`, `pub use m::*` | `reexport`, `glob-reexport` | `code.reexport` | same | What a glob brings is unknown |
| Private `use`, `use m::*` | A `use` reference | `code.reference` | `a_glob_is_a_reference_that_says_it_is_unresolved` | A glob's reference is unresolved. `use` in a body is read for resolution only |
| `extern crate` | `extern-crate` | `code.entity` | same | |
| `extern` block, its fn, static, type | `foreign-mod`, `foreign-fn`, `foreign-static`, `foreign-type` | `code.entity`, `code.callable` | same | |
| `macro_rules!` | `macro` | `code.entity` | same | What it generates is unknown |
| Macro in item position | `macro-call` | `code.entity` | `what_a_macro_generates_is_unknown_and_its_call_is_mapped` | Generated items are unknown, tagged `rust.unknown-expansion`. `include!` is a limit |
| `#[derive]`, `#[cfg]`, other attributes | In `attrs` | | `shapes_carry_what_only_they_have` | What a derive generates is unknown; every `cfg` branch is read |
| `let`, comments, empty statements, shebang | Trivia | | `every_declaration_is_classified` | Nothing to map |
| Parse errors, a kind the table doesn't know | A limit | `code.limit` | `a_declaration_the_table_does_not_know_is_reported`, `what_is_not_modelled_is_a_limit_never_dropped` | |

The packages of a workspace are `code.unit` facts, and uses of a path are `code.reference` facts.

## Fixtures

| Fixture (research) | Required observation | Test | Status |
|---|---|---|---|
| Rename/move with body edit | Preserve identity only with evidence; surface ambiguity | `pw-isolate` `code::tests::a_renamed_symbol_is_lost_with_a_candidate_and_a_copy_is_ambiguous` (rename → *probable rename*, body edit keeps the binding) | ✅ |
| Identical copied functions | Equal hashes are not lineage | same test: two copies → *ambiguous*, never auto-rebound | ✅ |
| Split / merge | Explicit uncertainty | — | ❌ not yet |
| Same-named functions in different modules | Distinguish resolved symbols and call sites | `pw-pack-rust` `cut::tests::same_named_items_in_different_modules_stay_distinct`; `pw-isolate` exact Stitch symbols on PatchWork (`patchwork_with_the_rust_pack_resolves_every_symbol_and_call`) | ✅ |
| Feature-gated, target-specific, renamed dependencies | Match the build configuration and package identity | `cargo::tests::patchwork_units_include_standalone_workspaces_and_dep_kinds` (dev kind, `cfg(windows)`), `cut::tests::a_renamed_dependency_resolves_through_the_name_the_code_uses` | ⚠️ partial: declared dependencies only; feature unification not resolved |
| Proc macro, build script, generated file | Include their inputs or reject | Build scripts run unchanged in a projection and are reported as a limit; proc macros and `include!` not modelled | ⚠️ reported, not modelled |
| Trait object, function pointer, callback, FFI | Conservative facts or report unresolved | Method calls recorded as unresolved (`cut::tests::module_tree_items_and_resolved_references`); declared in `initialize` | ⚠️ reported unresolved |
| Shared mutable state, init/drop | Capture or refuse strict isolation | Statics are withheld from facades (refused); `static` use across a boundary fails the build | ⚠️ refused, not modelled |
| Stubbed outbound boundary with an attempted bypass | Demonstrate the enforcement mechanism | `pw-run` `island::qualification::a_bypass_of_the_declared_stitches_is_blocked_at_build_time`, `pass_delegates_and_stub_is_reached_and_observed` (stub marker observed in the failing test) | ✅ |
| Dependency / stub / toolchain change without source edits | Invalidate evidence and cached plans | Run snapshots digest every effective input and record the toolchain (`pw-run` `snapshots_differ_when_any_effective_input_differs`); projections are rebuilt per run | ⚠️ runs only; no cached plans to invalidate yet |
| Two dirty working trees, an untracked input | Distinct snapshot identities | `snapshots_differ_when_any_effective_input_differs` | ✅ |
| Bounded traversal or timeout | Mark incomplete; no complete-closure claim | `cut::tests::a_bounded_walk_says_it_is_incomplete` | ✅ |

## On PatchWork itself (2026-11-04)

`patchwork call patchwork:templates`: 13,286 entities in 27 of the 37 templates, `unresolved` and `unclassified`
both empty, and the pack reports no limit. The largest are closures (4,915), fields (2,962), functions (1,470),
methods (796), tests (527), structs (516) and variants (495). The ten templates PatchWork doesn't use are reached
by the fixtures above.

## On PatchWork itself (2026-10-31)

- `patchwork check`: 1,051 entities, 175 call crossings between Systems, all declared; every
  Stitch symbol resolves exactly.
- `patchwork island` (E1), every outbound Stitch `pass`: Block Model 12/12, Plugin Host 4/4,
  Workspace Store 9/9, Isolation 17/17, Render Core 13/13, HTTP API 5/5, Runs 10/10, Fault
  Points 1/1 tests. The first attempt refused six real undeclared function uses (now declared
  Stitches). Stubbing `stitch.index.rust-facts.isolate` made exactly the 4 tests that use it
  fail at the stub marker. The CLI and desktop are binaries without library targets: not
  supported at E1.

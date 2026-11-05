# Design (proposed): a more representative blast radius

- **Status:** proposed — findings and a plan; most of it isn't built. [Where it stands](#where-it-stands)
  says what is, and what it depends on.
- **Date:** 2026-11-01
- **Builds on:** [ADR 0012](../decisions/0012-impact-engine.md) (impact engine),
  [language packs](language-packs.md) (ADR 0006, ADR 0009), ADR 0013 (Stitches and Endpoints),
  ADR 0014 (owner slots), contract `impact.unknowns-surfaced`.
- **Skill:** `blast-radius`.

## Where it stands

**Blast radius is incomplete, and it can't be reliable yet.** It depends on a finished language pack plugin that fully
defines the primitives of each language a repository uses in the ACF. Only that lets it cover the repositories
completely: reach can only follow what the facts resolve. So a gap in reach is a gap in the pack, closed there, not worked
around in the impact engine.

| Depends on | Today | What that costs blast radius |
|---|---|---|
| A language pack for every language in use | Rust only | Other languages' files are listed as unknowns and not walked |
| Primitives fully defined in the ACF ([ADR 0024](../decisions/0024-code-structure-is-derived.md)) | Rust's are registered as templates | Facts can name what they don't yet resolve |
| Calls resolved | Syntax tier: `use` paths, `super::` and `crate::` | Glob-imported names, methods, trait dispatch and macro output aren't followed. A `use super::*` test usually can't be traced to what it calls |
| The semantic tier as facts | `symbols:report` runs on request and changes no fact ([language packs](language-packs.md), L2) | Nothing it finds reaches blast radius |
| Stitches declare every crossing | 159 accepted findings in the Work Space's baseline | A change that reaches one gets it reported as `missing`, which fails `impact:tests` until it's declared |

What works on those facts today:

| Part | State |
|---|---|
| `patchwork impact`, potential reach through resolved calls and Stitches | ✅ Bounded, and lists its unknowns. `recommendedTests` came back empty on the real Work Space (327 items reached, 2026-11-04): not yet explained |
| `impact --diff` | Home root only |
| `impact:tests`, tests of the Endpoints a change reaches, far side stubbed | First cut ([cross-repo-testing](cross-repo-testing.md#test-selection)) |
| Stubbing another repository | Free functions in a library's unit tests. `acf-graph` falls back to real: the Rust pack's facades drop crate features |
| Observed reach, bindings, data readers, flow | Not built |

**What to expect until the pack is finished:**

- `incomplete` is the usual verdict from `impact:tests`, and it reads as a limit of the facts, not of the change. Only
  `failed` says something is wrong with the change or the ACF.
- A clean report means nothing was seen, not that nothing is there. `unknowns` says what wasn't looked at.
- `byName` matching is a stopgap for the calls the syntax tier can't resolve. It stays marked as unproved, and it goes when
  the pack resolves them.
- Tests stay targeted: each pins a confirmed bug or a behaviour being changed. There's no full suite for this feature while
  its shape is moving.

## 1. Why: dogfooding `patchwork impact` on a real change

On 2026-11-01 an agent reviewed its own work with `patchwork impact --diff 9911f02~1` (run at
`f79e487`): owner slots (ADR 0014), the Warnings dropdown and overlay mode (ADR 0015) — 33 files
across Rust, JavaScript, HTML, CSS, JSON pack data, the architecture ACF, Lean and docs. The
report took 6 s and returned 144 potential items, 5 contracts, 6 proof obligations and 4
unknowns.

**What it got right.** It put `pw_isolate::crossings` (35 items reached) and
`pw_isolate::island` (15) at the top — the riskiest semantic change, which the review then
focused on. Its proof obligations (`SystemGraph.check_iff`, `Isolation.island_mono_sel`, the
`Lift` theorems) were exactly the ones that change could break. Unknowns were listed, never
hidden.

**What it missed.** Only 16 changed items seeded the walk. Whole changes never appeared:

| Changed and absent from the report | Why |
|---|---|
| `pw_render::gpu::Gpu::draw`, the render loop (`render::run`, `render::push`) | called through methods: unresolved at the syntax tier, and a changed item with no resolved caller is dropped |
| `pw_ui::panels::warnings`, `Session::poll_runs`, `pw_core::acf::ownerships` / `owners`, `Registry::owner_slot` | new or method-reached items: same cause |
| `glue.js`, `index.html`, `style.css` | no JavaScript / markup pack; only a generic "5 source files in other languages… e.g. `reach.bend`" |
| `tauri.conf.json` (`transparent: true`) | configuration: not modelled |
| `crates/pw-plugins/packs/architecture.json` (owner slot) | pack data that changed what ownership means for every ACF: not modelled |
| `architecture/patchwork.acf` (owners, placement) | architecture data: not modelled |
| `invoke('render_input')` ↔ `#[tauri::command] fn render_input`; `data-cmd="dismiss_warnings"` ↔ the command table | calls that cross languages by name: no edge |

And one result was noise: removing one field from `patchwork_desktop::App` marked 42 functions as
potentially affected because they *mention* the type, though none used that field.

## 2. The gaps, and which layer closes each

| # | Gap | Closed by | Layer |
|---|---|---|---|
| G1 | A changed item with no resolved caller vanishes from the report | List every changed item (`changed`), each with its resolution status | `pw-impact` core |
| G2 | Method calls and trait dispatch are unresolved | Rust `symbols` tier (rust-analyzer / SCIP), then `flow` (Charon) | Rust language pack |
| G3 | Changed files in languages without a pack are silent | Default handling for unknown languages (§3); later, a pack per language | core default, then packs |
| G4 | Calls that cross languages by a name string have no edge | **Bindings** (§4) | binding providers |
| G5 | Changes to data (block type packs, render profiles, ACFs, schemas, configs) reach nothing | **Data readers** (§5) | core + plugin manifests |
| G6 | Mentioning a type counts as depending on all of it | Edge kinds and field-level change detection (§6) | `symbols` tier + core |
| G7 | No observed reach, no criticality | Coverage ingest, criticality in contracts (already on the roadmap, ADR 0012) | runs, contracts |
| G8 | A changed Lean theorem or Bend kernel reaches nothing | Reverse proof obligations (§7) | core |

More language packs close G3 for the languages they cover. G1, G4, G5, G6 and G8 are
improvements to the impact engine itself and stay needed however many packs exist.

## 3. Default for unknown languages (G3)

Every changed file the report cannot analyse is still reported, never summarised away:

- one `unindexedLanguage` unknown **per changed file**, naming the file and its owning System
  (from the Systems' `paths`, the same mapping code membership uses);
- a coarse reach at tier `ownership`: the owning System and, through its inbound Stitches, its
  callers (marked as coarse, never mixed with resolved reach);
- `recommendedTests` for that System's crates or suites.

A pack for the language replaces this with resolved reach; the default remains for any file kind
no pack claims.

## 4. Bindings: calls by name across languages (G4)

Much of PatchWork is reached by a string: a Tauri command named in JS (`invoke('x')`) or in
Rust-generated HTML (`data-cmd="x"`), a `pw-serve` route, a CLI subcommand, an environment
variable (`PW_FAULTS`, `PW_DESKTOP_SELFTEST`), a render plugin id in a profile. A pack for one
language cannot see the other side.

A **binding provider** declares how a name in one place maps to an item in another, and is
plugin data where it can be (types are plugin data):

| Binding | Declared at | Used at |
|---|---|---|
| Tauri command | `#[tauri::command] fn x` registered in `generate_handler![…]` | `invoke('x', …)` (JS), `cmd("x", …)` / `data-cmd="x"` (Rust strings) |
| HTTP route | `pw_serve::ROUTES` | ZAP and HTTP clients, `patchwork serve` docs |
| CLI subcommand | `clap` `Command` enum | scripts, skills, docs |
| Render plugin | `pw_render::builtin` ids | `plugin` in render profiles |
| Environment variable | `std::env::var("X")` | scripts, CI, docs |

Each binding becomes an edge of kind `binding` between the use site and the declaration; a name
used but never declared (or declared but never used) is reported as an unknown or a finding, the
way `stitch.undeclared` / `stitch.unused` work for Stitches.

## 5. Data readers: changes to data reach the code that reads it (G5)

Block type packs, render profiles, ACFs, contracts, schemas and app configuration change behaviour
without changing code. Each data kind declares its **readers** — the items that load and
interpret it (`pw_plugins::load` for packs, `ConceptFile` and `validate` for ACFs,
`tauri.conf.json` for the desktop shell) — so a changed data file reaches its readers.

Better still, a **semantic diff** of the data says *what* changed and therefore which rules and
code paths: a new link attribute (`owner: true`) reaches the registry checks and every reader of
ownership (`acf::ownerships`); an edit to one block in `patchwork.acf` reaches the Systems and
Stitches it names. Data files already belong to Systems through `paths`, so attribution is in
place.

## 6. Precision: edge kinds and field-level changes (G6)

Edges carry a kind — `call`, `typeUse`, `fieldAccess`, `binding`, `data`, `ownership` — and the
report keeps them apart, so a reader can tell "calls the changed function" from "mentions the
changed type". With the `symbols` tier, a changed struct is compared field by field: removing
`App::child` reaches only the readers of `child`. Until then, type-mention reach is reported as
its own, coarser kind.

## 7. Proofs and kernels in the walk (G8)

A changed Lean file reaches the contracts whose `proofs` name its theorems, and through them the
Stitches and Systems those contracts constrain — the reverse of today's `proofObligations`. A
changed Bend kernel reaches the Rust code that generates or runs it (`pw_run::stats`). A proof can
also *bound* reach: where a change is proven to preserve a contract, its callers that depend only
on that contract need not be re-checked — but only with a proof; statistics never stand in for
one (`evidence.md`).

## 8. The tool belt, tier by tier

Each analysis PatchWork gains should make blast radius more representative, and each result
says which tier produced it:

| Tier | Adds to blast radius | Source |
|---|---|---|
| `syntax` (today, Rust) | items, use-resolved references, call crossings vs Stitches | tree-sitter |
| `ownership` (default) | changed files → owning System → its callers | Systems' `paths` |
| `symbols` | method and trait calls, field-level reach, cross-crate references | rust-analyzer / SCIP; scip-typescript, … |
| `bindings` | calls by name across languages | binding providers (§4) |
| `data` | data changes reaching their readers, by semantic diff | data readers (§5) |
| `flow` | path-sensitive reach inside functions: a change on a branch only reaches what that branch reaches | Charon (Rust), tree-sitter CFG (TS), Joern (fallback) |
| `observed` | what reach actually happens per workload | coverage and traces from runs (ADR 0008) |
| `proofs` | which reach is ruled out, and which obligations must be rechecked | Lean contracts, Aeneas (research) |

Frequency is never risk: observed reach chooses where to look first; contracts and proofs decide
what is true.

## 9. Report changes

- `changed`: every changed item and changed file, each with `resolution` (`resolved`,
  `noCallers`, `unresolved`, `unanalysed`) and its owning System.
- `potential[].edge`: the edge kind (§6) and the tier that produced it.
- `unknowns`: per file and per item where they apply, not one summary per class.
- The schema (`schemas/impact-report.schema.json`), the evidence contract and the desktop's
  blast-radius rings move together (contracts move together).

## 10. Measuring progress

The dogfood diff above is the benchmark: `patchwork impact --diff 9911f02~1` evaluated at commit
`f79e487`. Each improvement is judged against it:

| Measure | 2026-11-01 | Target |
|---|---|---|
| Changed Rust items listed / changed | 16 seeds of many more | all (`changed`) |
| Changed non-Rust files named (docs aside: JS, HTML, CSS, configuration, 2 ACFs, a block type pack, a schema, Lean) | 0 of 9 | all (G3) |
| Cross-language edges for `render_input`, `dismiss_warnings` | none | both (G4) |
| `blocks.json` owner slot reaches `acf::ownerships` readers | no | yes (G5) |
| Items reached via `App` by type mention only | 42 | reported as `typeUse`, not `call` (G6) |

## 11. Phases

1. **Core honesty** (G1, G3 default, G8): `changed` list, per-file unknowns with owners, reverse
   proof obligations. Small, in `pw-impact`.
2. **Bindings and data** (G4, G5): the Tauri command table and `data-cmd` strings first (the
   desktop's main dispatch), then routes, env vars, render plugin ids; data readers for packs and
   ACFs with a semantic diff.
3. **Rust `symbols` tier** (G2, G6): rust-analyzer / SCIP in the Rust pack (language packs L2).
4. **Flow and observed** (G7): Charon-backed flow (L4), coverage ingest per workload.
5. **More languages**: the TypeScript/JS pack (L5) for the desktop glue; markup and CSS as data
   kinds with bindings rather than full languages.

# ADR 0009 — The Rust language pack (syntax tier) and E1 isolated builds

- **Status:** accepted
- **Date:** 2026-10-31
- **Refines:** ADR 0006 (language packs: phases L1, L2 at the syntax tier, L3), ADR 0005 §5
  (enforcement tier E1), ADR 0008 (runs).
- **Research:** [system-code-mapping](../references/system-code-mapping-research.md);
  qualification record: `PatchWork-Plugins/patchwork-rust/QUALIFICATION.md`.

## Context

Systems mapped to code by whole files, Stitch symbols matched by name, crossings were crate
dependencies read line by line from `Cargo.toml`, and "isolation" ran a crate's tests with all
its real dependencies. The research established that persistent mapping, configured dependency
collection and enforced substitution must come from a language plugin, qualified per capability
against adversarial fixtures, with ownership, build requirements and the execution boundary
kept distinct.

## Decisions

1. **Pack protocol v1** (`PatchWork-Plugins/patchwork-rust/native/src/rpc.rs`): JSON-RPC-shaped lines on stdio; `initialize`
   declares capabilities *and their limits*; `cut` returns build units, entities, references,
   files and unsupported constructs; `build` plans a projection and returns the commands for the
   host. The host is `pw-index` (`sys.index`). A pack is a plugin's program, run as a child process
   (ADR 0024 order step 2 ended the built-in form, and `PW_LANGUAGE_PACK` replaced `PW_PACK_RUST`).
2. **Rust cut, syntax tier:** tree-sitter items with qualified paths (module tree followed like
   rustc), spans, signatures, exact-`pub` visibility and fingerprints that ignore names,
   comments and layout; references attributed to their enclosing function and resolved through
   `use` declarations, `crate`/`self`/`super`, local items, dependency names and `pub use`
   re-exports. Method calls, glob imports, trait dispatch and macro output stay unresolved and
   are declared as such. Build units come from `cargo metadata --no-deps` (kinds, renames,
   target conditions, version requirements, features; no feature unification).
3. **Function-level ownership:** a System's `paths` may hold **item selectors** —
   `file-glob#Item` or `rust:qualified::path` — which beat file patterns; children follow their
   parent. Each file still has one owner; an item selector *carves* an item out of it. Stitch
   symbols resolve to exact items (re-exports followed) owned within the provider's subtree.
   References between Systems' items are **call crossings**, checked against declared Stitches
   (`stitch.crossing-declared`), Reflexion-style.
4. **Persistent identity vs binding:** selectors and Stitch symbols are PatchWork's persistent
   names; each snapshot re-binds them. The last bindings are kept in
   `.patchwork/index/bindings.json`. A name that no longer binds is **lost**, with candidates of
   equal fingerprint: one → *probable rename or move*, several → *ambiguous*, none → *no
   candidate*. Nothing is rebound automatically.
5. **E1 isolated builds** (`patchwork island`): one System's package is rebuilt in a projection
   against **facades** of the crates its outbound Stitches reach. A facade re-exports public
   types, traits and constants, and only the declared Stitches' functions under their policy:
   `pass` (delegate), `stub` (panic with a `PatchWork stub:` marker), `block` (since 2026-10-31: a
   stand-in that fails at once with a `PatchWork blocked:` marker — the real code is not compiled
   into the island, the rest of the package still builds, and tests that reach it are set aside,
   not failed; it was "absent", which stopped the whole package from building). Every other
   function is withheld, so a bypass **fails to compile** and is reported at its call site. The
   projection sits at the package's depth below the root (`.patchwork/<package>`) so
   `CARGO_MANIFEST_DIR`-relative tests keep working, and reuses the original `Cargo.lock`.
6. **Qualification before claims:** each capability (mapping, semantic coverage, buildability,
   runtime enforcement, proof applicability) is reported separately against the fixture suite in
   `PatchWork-Plugins/patchwork-rust/QUALIFICATION.md`; `patchwork packs` prints the declared capabilities.

## Consequences

- New Systems: `sys.index` is built; `sys.index.rust` (Rust Language Pack, `patchwork-rust` in PatchWork-Plugins);
  `sys.ext.treesitter` (external). Membership, `check`, island plans, runs and the desktop's
  Calls tab use pack facts; without a pack they fall back to the syntax tier and say so.
- Runs record a snapshot digest of effective inputs and the toolchain (`runs.revision-stamped`).
- The first E1 pass on PatchWork refused six real undeclared function uses, now declared as
  Stitches. E1 limits: methods of re-exported types stay reachable; Stitches on methods cannot be
  substituted; binaries without a library target are not supported; build scripts run unchanged.
- Remaining: semantic resolution (rust-analyzer/SCIP, L2 proper), feature unification,
  function-level extraction, split/merge lineage, `flow` (L4), a second language (L5).

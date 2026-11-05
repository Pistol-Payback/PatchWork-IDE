# ADR 0016 — Work Space groups, a plugins repository, and saying plainly what is missing

- **Status:** accepted
- **Date:** 2026-11-01
- **Refines:** ADR 0007 (Work Spaces), ADR 0003 (ACF and render profiles), ADR 0004 (render
  plugins as a closed registry).
- **Amended by:** ADR 0027 — decision 2 is replaced: each default plugin is a repository of its
  own, and Plugins is only a Work Space group. ADR 0019 — ACF is binary, so an ACF no profile admits opens as a
  bounded text outline PatchWork's core produces, not as its raw bytes.

## Context

The default renderer is a plugin like any other: a render *profile* (data) naming a render
*plugin* (Rust code in the registry). Yet its profile was built into PatchWork, and PatchWork's
default plugins lived inside the PatchWork repository. Plugins are what users and agents extend;
they belong beside the product, not inside it. The Work Space, meanwhile, could only show
primary roots and a fixed **References** group, so there was no place to put a plugins
repository — or external dependencies — the way a person would arrange them.

## Decisions

1. **Groups with any name.** `patchwork.workspace.json` arranges roots in `groups`, each with
   any name and its roots (or a reference manifest) under it. The Explorer shows one
   dropdown per group, in definition order; a group of one root lists that root's contents
   directly. A group is placement only — a root's `role` (primary or reference) is what it is.
   The older ungrouped form still loads.
2. **The default plugins move to their own repository**, `J:\PatchWork-Plugins` (local, no
   remote yet), mounted under PatchWork's **Plugins** group: `core` (the generic
   `core:block-graph` profile) and the six `patchwork-*` plugins. A primary root that directly
   holds plugin folders is itself a plugin folder.
3. **Plugins are found only through the Work Space.** Tests, fuzz targets, `pw-serve` and the
   CLI use `pw_store::workspace::plugin_dirs_near`; the CLI's `--plugins` adds folders to the
   Work Space's, and a folder named twice loads once. The render plugin *code* stays in
   PatchWork's registry (ADR 0004); only data moved.
4. **Nothing is hidden.** No profile is compiled in. Profiles that admit any ACF sort after
   those naming their types. With no admitting profile, an ACF opens as its **text outline** (ADR 0019) in a
   code tab, with a notice naming why.
5. **Missing data is shown where it is.** Data the open ACF names that the Work Space cannot
   place — a built System's code (`system.code-present`, new), a type no loaded plugin defines,
   a link target, an Endpoint's function — marks the node that holds it (a dotted ring and a
   note, carried up to the Group or parent System drawn at the current level) and is listed in
   that block's Errors tab under **In this Work Space**.

## Consequences

- Building and testing PatchWork needs the plugins repository beside it (`../PatchWork-Plugins`)
  — the Work Space says so, and CI must check out both.
- Without the Plugins group, PatchWork still opens every ACF (as its text outline) and says what it cannot
  place, rather than drawing a guess.
- Next: render plugins for any file type, with the text viewer as the default and render
  plugins owning the right rail — [design](../design/render-plugins-for-files.md).

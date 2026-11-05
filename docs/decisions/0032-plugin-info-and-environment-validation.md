# ADR 0032 — Plugins describe themselves, and one validation checks the environment

- **Status:** accepted (owner, 2026-11-05). Not implemented; see
  [known gaps](../roadmap.md#known-gaps).
- **Date:** 2026-11-05
- **Spec:** [plugins](../contracts/plugins.md#plugin-info),
  [environment validation](../contracts/plugins.md#environment-validation).

## Context

Plugins couldn't say what they need. A missing plugin only showed up as a type or function that didn't
resolve, order was whatever the user set, and scripts, plugins and files were each checked at a
different time.

Plugins Plus solved the first two with `KitInfo` (`KitInfoProcessor.hpp`): each kit has a version,
masters with a minimum version, conflicts, and load-after and load-before lists. A pass checks conflicts,
then masters, then positions, and writes the corrected load order back.

## Decisions

1. **A `PluginInfo` struct carries it.** The fields are `KitInfo`'s: id, version, host API, `masters`,
   `conflicts`, `loadAfter`, `loadBefore`. A plugin with a library or built-in code passes the struct at
   query, so there's no separate text file. Any other plugin has no query, so its lists go in its
   manifest's `info`.
2. **Versions are numbers.** `PluginVersion` is `major.minor.patch`, compared field by field.
3. **Query everything, validate, then load.** The host queries every plugin first, because the order
   depends on all of them, and only then loads in the resulting order, as a two-stage NVSE load does.
4. **The pass runs as Plugins Plus's does:** conflicts, masters, positions. A plugin that fails stays
   out, and the plugins that needed it are checked again. A corrected order is saved and reported.
5. **Cycles are errors.** Masters in a cycle stay out, and load hints in a cycle are ignored. Plugins Plus
   has no such rule and its swap can loop forever, so this one is new.
6. **One validation, at every session change.** Every plugin change, native consent included, applies on
   restart (owner), so a session starts only at boot and nothing changes under a running one. Plugin info is its first step, then the Work Space's
   ACF types, then scripts. A finding disables only what it names.

## Left out

`forceToTop` and `forceToBottom` move a kit one place, which `loadBefore` and `loadAfter` say better.
`SafeToRemove`, `UpdateWarning`, `Updater` and `Uninstaller` are documented for `KitInfo` but not built
there, so they aren't taken here. Conflicts name a plugin, not a version: Plugins Plus parses a version
and never compares it.

## Consequences

- `Host::load` queries and loads one plugin at a time today, and packs are read from manifests first, so
  both have to move behind the pass.
- A native plugin waiting for consent has no info yet. It isn't loaded, so a master naming it reports
  that it's waiting rather than that it's missing.
- Passing lists across the C ABI needs an ABI version.

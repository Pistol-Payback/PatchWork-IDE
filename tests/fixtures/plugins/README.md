# Fixture plugins

Test data for PatchWork's own tests. PatchWork never links or reads its default plugins in a test
of generic behaviour: those plugins live in their own repositories and test themselves
there, against PatchWork, like any third-party plugin. Tests that exercise PatchWork's own Work
Space (its `architecture/workspace.acf`, its examples) use the plugins that Work Space has, as the
app does.

A language pack for tests is beside these, in [`../pack-stub`](../pack-stub/README.md).

- `fixture-graph` — block types under the namespace `fx`, extending the built-in `architecture.*`
  shapes, a profile admitting `fx.system`, and a profile admitting any ACF. Its render plugins are
  names only.

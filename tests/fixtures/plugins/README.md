# Fixture plugins

Test data for PatchWork's own tests. PatchWork never links or reads its default plugins in a test
of generic behaviour: those plugins live in the PatchWork-Plugins repository and test themselves
there, against PatchWork, like any third-party plugin. Tests that exercise PatchWork's own Work
Space (its `architecture/workspace.acf`, its examples) use the plugins that Work Space has, as the
app does.

A language pack for tests is beside these, in [`../pack-stub`](../pack-stub/README.md).

- `fixture-graph` — block types under the namespace `fx` (the shape of an architecture pack:
  Systems, Groups, Stitches, Endpoints), a profile admitting `fx.system`, and a profile admitting
  any ACF. Its render plugins are names only.
- `fixture-testing` — the testing plugin's `testing.session` and `testing.stitch-policy` types
  over the `fx` types, so session runs are tested without the default plugins (the session code
  still reads these types by name; giving them roles is S7).

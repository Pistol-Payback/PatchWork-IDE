# Stub language pack

Test data for PatchWork's own tests. A plugin in the shape of a language plugin: a block type pack,
`blocks.json`, holding the `stub.*` templates, and the crate `pw-pack-stub`, which speaks the pack protocol
([language-packs](../../../docs/design/language-packs.md)) in process (`pw_pack_stub::handle`) or as a program.

It knows no language. A test of what the host does with facts writes the facts it wants, and these tests
never depend on what a real language's pack can see. Real languages are tested with their own plugins: Rust's
in its own repository, `patchwork-rust`.

It lives here rather than among `tests/fixtures/plugins` because its templates extend the code plugin's shapes,
which those fixtures don't have.

## What a fixture writes

A unit is a folder holding `stub.unit`:

```text
package a
dep b
```

A `stub.unit` with no `package` line, as at a root, is no unit. Its source starts at `src/lib.stub`, one fact
per line, so a fact's line is its line in the file:

```text
fn run call:b::write ?method:s.go    a template, its name under the crate, and what it refers to
method S::go body=2                  a method's parent is what its name says: `a::S`
ref use:b::write                     a reference from the file, outside any item
reach src/extra.stub                 another file of this unit, as a module walk would find it
limit syntax errors                  a limit on this file
```

- `kind:path` is a resolved reference and `?kind:text` an unresolved one.
- Everything after the name is the item's fingerprint, so two lines with the same words are the same body, and
  a word such as `body=x+1` only tells bodies apart.
- A file named in a unit's manifest that can't be read is a problem, as a build tool failing would be.

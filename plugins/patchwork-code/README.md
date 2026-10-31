# patchwork-code

Language-neutral code structure. Indexers (tree-sitter, SCIP) produce these blocks; humans and
agents can also create them by hand to sketch code that does not exist yet.

`code.package → code.module → code.source-file → code.symbol` (`function`, `type`,
`interface`, `impl`, `field`, `constant`, `test`). `code.call-site.target` may point at a
function *or* an `architecture.stitch`, which is how a call becomes a cross-System edge.

Language-specific packs should extend these types (e.g. `rust.trait extends code.interface`)
rather than redefine them, so walks and impact analysis keep working across languages.

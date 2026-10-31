# Contract: Plugins

Normative for `sys.plugins` (`crates/pw-plugins`). Follows Nif Kit's plugin model: a folder
with `plugin.json`, typed components, per-plugin diagnostics. Schema:
`schemas/plugin-manifest.schema.json`. CLI: `patchwork plugins [--plugins <dir>]...`.

PatchWork's concepts live in plugins, exactly as Nif Kit's actions do. PatchWork ships
**default plugins** for the concepts we expect most users need; users and agents extend the
concept tree with their own.

## Manifest

```json
{
  "manifestVersion": 1,
  "id": "patchwork-architecture",
  "title": "Architecture: Systems and Stitches",
  "version": "0.1.0",
  "context": ["README.md"],
  "components": [
    { "kind": "blocks",  "id": "types", "title": "Systems and Stitches", "source": "blocks.json" },
    { "kind": "scripts", "id": "core",  "title": "Architecture scripts",
      "functions": ["scripts/lib.pws"],
      "actions": [{ "id": "undeclared-stitches", "title": "Undeclared stitches",
                    "source": "scripts/undeclared-stitches.pws", "scope": "architecture.system" }] }
  ]
}
```

| Component | Contents | Status |
|---|---|---|
| `blocks` | A block pack (see [block-model](block-model.md)) | ✅ loaded and validated |
| `renderer` | A render profile for ACF files (see [renderer](renderer.md)) | ✅ validated; admission via `patchwork render-profiles` |
| `scripts` | PatchScript functions and actions; `scope` is a block type | parsed; runs once `pw-script` exists |

Rules: `id` equals the folder name; component paths are relative and stay inside the plugin
(`plugin.paths-contained`); files ≤ 64 KiB; ≤ 512 plugins per folder; `context` files are what
people and agents read to use the plugin. A broken plugin yields diagnostics for itself only.
Script and block plugins run no host code, so they need no enable step.

## Default plugins (`plugins/`)

| Plugin | Namespace | Concepts |
|---|---|---|
| `patchwork-architecture` | `architecture` | `system`, `stitch` — boundaries and cross-boundary calls; `knowledge-graph` render profile |
| `patchwork-code` | `code` | `package`, `module`, `source-file`, `symbol` → `function`, `type`, `interface`, `impl`, `field`, `constant`, `test`; `call-site` |
| `patchwork-flow` | `flow` | `cfg`, `basic-block`, `value` — control and data flow |
| `patchwork-evidence` | `evidence` | `contract`, `record`, `workload`, `observation`, `criticality` — verification and statistics |
| `patchwork-distributed` | `distributed` | `zone`, `component`, `service`, `function`, `endpoint`, `channel`, `datastore`, `schedule` |

`examples/plugins/aws-shop` shows a user plugin extending `patchwork-distributed` with AWS
types, and `examples/aws-shop.acf` maps a small backend with it.

## Native packages (explicit enable, later)

`plugins/<id>/<version>/manifest.json` with `protocolVersion`, `adapter`, `entrypoint`,
`platform`, `architecture`, `files[{path, sha256, byteLength}]`; admission checks exact bytes;
enablement is stored apart (Nif Kit protocol 1). Adapters:

- `languagePack` — per-language *cut*, *build* and *flow* over JSON-RPC (ADR 0006,
  [language-packs](../design/language-packs.md)), wrapping tree-sitter, SCIP, Charon, Clang, Joern.
- `evidenceSource` — imports tests, coverage, traces, scans as `evidence.*` blocks.
- `renderPlugin` — new render plugin code joining the closed registry (profiles alone are a
  `renderer` component and need no native package).

## Extension points (VS Code analogues)

| PatchWork | VS Code analogue |
|---|---|
| Block packs | Language contributions / custom editors' data model |
| Script actions scoped to a block type | Commands + context menus |
| Language analyzers | Language servers / SCIP indexers |
| Evidence sources | Test controllers, coverage providers |
| Render profiles and plugins | Custom editors / webview views |

# PatchWork docs

| Folder / file | Authority | Contents |
|---|---|---|
| [`vision.md`](vision.md) | — | What PatchWork is and why. |
| [`architecture.md`](architecture.md) | descriptive | Systems, layers, data flow. `architecture/patchwork.acf` wins on conflict. |
| [`contracts/`](contracts/) | **normative** | Rules the code must obey; rule ids appear in tool output. |
| [`verification.md`](verification.md) | normative | Evidence ladder, Lean and Bend usage. |
| [`decisions/`](decisions/) | normative | ADRs. Change an ADR by superseding it. |
| [`roadmap.md`](roadmap.md) | tracking | Phases, known gaps. |
| [`design/`](design/) | none (proposals) | Open designs that need planning before an ADR. |
| [`references/`](references/) | none | Research notes and prior art. Source of the researched projects: `../references/` (see `manifest.json`, skill `reference-library`). |

## Contracts

| Contract | Owning System |
|---|---|
| [systems-and-stitches](contracts/systems-and-stitches.md) | `sys.core` |
| [block-model](contracts/block-model.md) | `sys.core` |
| [workspace-store](contracts/workspace-store.md) | `sys.workspace` |
| [cli](contracts/cli.md) | `sys.cli` |
| [patchscript](contracts/patchscript.md) | `sys.script` |
| [plugins](contracts/plugins.md) | `sys.plugins` |
| [ui-workspace](contracts/ui-workspace.md) | `sys.ui` |
| [renderer](contracts/renderer.md) | `sys.render`, `sys.plugins` |
| [evidence](contracts/evidence.md) | `sys.verify`, `sys.impact` |
| [agent-workflow](contracts/agent-workflow.md) | everyone |

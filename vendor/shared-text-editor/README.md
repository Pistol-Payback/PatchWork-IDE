# Shared Text Editor

Private, framework-independent source and rich-text editor entrypoints for Nif Kit and Modfolio. Source editing uses CodeMirror; rich text uses Tiptap with host-owned extensions. No persistence, account, network, script execution or NIF authority belongs here.

Applications consume committed, hash-checked source snapshots. Edit this repository, commit a reviewed change, then run `node scripts/snapshot.mjs --target <absolute-app-root>` and install dependencies in that application. No cross-drive imports or registry publication is required. Consumer snapshots are immutable inputs, not independent forks.

Run `npm run typecheck` and `npm test` before committing a snapshot. Source and rich-text entrypoints load independently.

Snapshots export committed source and a consumer manifest with development-only dependencies and scripts removed. The receipt hashes these deterministic exported bytes. Rich-text consumers supply one compatible Tiptap peer; source-only consumers do not load Tiptap.

The source host receives revisioned changes, line/column status and main selection
in UTF-16 offsets into serialized source. `bindTextEditorToolbar` shares Find,
Undo and Redo dispatch for host-owned buttons; persistence actions remain host-owned.
An open ShadowRoot and constructed CodeMirror stylesheets support strict style CSP.
Override public `--editor-*` CSS tokens on the host. Text and existing line endings
are preserved; highlighting (`html`, `nks`, `json`, `plain`) is never a language validator.

After synchronization, run `npm install @mods-in-exile/text-editor@file:vendor/shared-text-editor`
in each consumer. Packed local dependencies require this explicit refresh. The
integrity gate detects both modified snapshots and stale installed copies.

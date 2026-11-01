# Design (proposed): render plugins for any file, owning the right rail

- **Status:** proposed — direction agreed 2026-11-01; nothing here is built yet. Folded into
  the [master registry](master-registry.md) (ADR 0017): render plugins are code that owns the
  render window and the right rail, registered like every other capability.
- **Builds on:** ADR 0016 (plain text when nothing renders an ACF), ADR 0003 (ACF and render
  profiles), ADR 0004 (render plugins in Rust), [renderer](../contracts/renderer.md),
  [ui-workspace](../contracts/ui-workspace.md).

## 1. The idea

Every file opens in a **view**. The default view is the **text viewer** (today's code tab).
A render plugin is just another view, chosen by what a file *is*:

- an ACF whose blocks a profile admits → the knowledge graph or the block graph (today);
- a JSON file → a JSON tree view, if a plugin provides one;
- anything a plugin declares it can draw — a schema, a run report, an image — by file type.

When no view admits a file, it is text. That is the rule ADR 0016 already applies to ACFs,
generalised to every file.

## 2. What a view owns

A render plugin owns the **centre lane** (what it draws) **and the right rail** (what it says
about the selection). Today the right rail is fixed for ACFs — Concept Tree over Block Details.
That is the ACF views' rail, not the app's: a JSON view would show a path breadcrumb and the
selected value's details; a run-report view its findings; the text viewer an outline or nothing.

## 3. Shape

- **Admission by file type.** A render profile (data) gains `files`: globs or extensions it
  admits (`*.acf`, `*.json`, `schemas/*.schema.json`), alongside today's `admits` (block types,
  for ACFs). The default for a file is the first admitting profile, else the text viewer.
- **One registry of view code.** Render plugin code stays a closed Rust registry
  (now the master registry, ADR 0017); each plugin declares which kinds of input it reads (an ACF
  scene, a JSON value, text) and provides its rail fragments through the same Rust-generated
  HTML as today (`pw-ui`).
- **The rail as part of the view.** The session asks the active view for its rail (`tree`,
  `details` today); the text viewer's rail can be empty or an outline. The page keeps one rail
  host; what fills it follows the active tab.
- **Switching views.** A file's tab offers the views that admit it (as the profile select does
  for ACFs today), including "Text" always.

## 4. Questions to settle

- Rail layout per view: fixed two panes (tree + details) or a view-defined set.
- Whether non-ACF views draw through wgpu (overlay mode, ADR 0015) or as HTML in the lane.
- How a view's selection feeds Block Details-like panels and the Back history (ADR on Back).
- Plugin data for views of non-ACF files: where their schemas and settings live.

## 5. First steps

1. Make the text viewer an explicit view; route "open file" through view admission.
2. Move the Concept Tree + Block Details rail behind the ACF views.
3. A small JSON tree view as the first non-ACF render plugin, proving the shape.

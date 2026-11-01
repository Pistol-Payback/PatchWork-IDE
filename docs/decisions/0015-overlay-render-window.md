# ADR 0015 — The render window draws under a transparent page (overlay mode)

- **Status:** accepted
- **Date:** 2026-11-01
- **Amends:** ADR 0004 (the render window's composition: child window → overlay).

## Context

ADR 0004's spike tried two ways to put a wgpu render window next to Tauri's web view on
Windows, and both worked at the same steady frame time:

- **child** — a Rust-owned child `HWND` over the centre lane, with its own window procedure;
- **overlay** — wgpu draws on the Tauri main window itself; the web view above it is
  transparent over the centre lane, and the page forwards input.

Child mode was chosen for direct native input. Its cost, that nothing HTML can draw over the
canvas (the *airspace* problem), was accepted while nothing needed to. That changed: Nif Kit's
context menus and Warnings dropdown are HTML and must show over the graph. Cutting holes in
the child window for each overlay (`render_holes`) worked but clips shadows and rounded corners
and makes every new overlay register itself — a workaround, not an architecture.

Replacing Tauri with our own host (WebView2 in composition mode over a wgpu visual on Windows,
WebKitGTK over a Wayland subsurface on Linux) would fix it too, at much greater cost.

## Decisions

1. **Overlay mode.** The desktop render window is drawn by wgpu on the main window's own
   surface (the whole client area), under a transparent web view (`"transparent": true`). The
   page is opaque everywhere except the render lane, so its menus, dropdowns, tooltips, shadows
   and rounded corners draw over the graph with no special handling.
2. **One surface, one viewport.** `pw_render::gpu::Gpu::draw` clears the whole surface to the
   graph background and draws the scene into the render lane's viewport (`Viewport`, surface
   pixels, clipped); the scene keeps lane-local coordinates. With no graph on screen (another
   tab, a code tab in the centre) the surface is only cleared.
3. **Input comes from the page.** The render host forwards pointer down/up/move (moves
   coalesced to one per animation frame), double-click, right-click, wheel and the graph's keys
   (when the lane has focus) through `render_input`, in lane pixels (physical). They join the
   same queue the render thread always drained (`render::Input`, bounded); Rust hit-tests and
   decides everything, as before. The self-test feeds the same queue.
4. **Removed:** the child window and its window procedure, `render_holes`, and the glue's hole
   bookkeeping.
5. **Replacing Tauri stays the fallback** if overlay mode fails where child mode would not:
   transparency on Linux (WebKitGTK over the window's wgpu surface, X11 and Wayland), or input
   that is not smooth enough through the page (drag, pan, wheel-zoom).

## Consequences

- HTML overlays over the graph need nothing; the Warnings panel and context menus are
  ordinary positioned elements.
- Input takes one IPC hop (page → Rust); the spike measured click round trips at vsync, and
  moves are coalesced per frame. Drag and wheel smoothness are checked in the app.
- The window is transparent until wgpu's first frame clears it.
- Not yet verified: Linux (X11/Wayland) and macOS, DPI ≠ 1, input-to-photon latency.

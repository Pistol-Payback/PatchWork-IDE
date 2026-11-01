# ADR 0004 — Native Rust first; TypeScript only as DOM glue

- **Status:** accepted; the render window's composition amended by ADR 0015 (overlay mode)
- **Date:** 2026-10-31
- **Amends:** ADR 0001 decision 1, ADR 0003 (render plugins move from TypeScript to Rust).

## Context

PatchWork's priority is performance. TypeScript is only needed to touch the DOM inside the
Tauri webview (and, later, a browser). Nif Kit keeps semantics in Rust but implements its
render core, render plugins and HTML fragment renderers in TypeScript. A web/WASM build of
PatchWork will exist eventually, but like Nif Kit's it is not first class.

## Decisions

1. **Rust owns everything that computes.** Block engine, ACF validation, scene projection,
   graph layout, render plugins, hit-testing, HTML fragment generation, search/filtering,
   scripts, impact analysis. If it can run without a DOM, it is Rust.
2. **Rendering is native.** The render window is drawn by Rust render plugins through
   **wgpu** onto a native surface in the Tauri window. The same code targets WebGPU/WebGL2
   when compiled to WASM for the web build. Render plugins are a closed registry of Rust
   types implementing `pw_render::RenderPlugin`; profiles stay data-only.
3. **TypeScript is a thin shell.** Allowed: the Tauri bridge (invoke/events), swapping
   Rust-generated HTML fragments into the DOM (htmx-style), forwarding DOM input events, and
   hosting DOM-only libraries — chiefly Nif Kit's shared text editor (CodeMirror). Not allowed:
   layout algorithms, document state, filtering, validation, or anything else Rust can do.
4. **Web is second class.** The WASM build reuses the Rust crates; it may lack native-only
   features (filesystem Work Spaces, native plugins) and must say so instead of emulating them in TS.

## Consequences

- New crate `pw-render`: scene projection (ACF + profile + focus → nodes, lifted edges)
  now, wgpu drawing next. The CLI can print the exact scene the window will draw.
- Nif Kit's TS render core is ported to Rust rather than copied; its contracts (admission,
  fallback, core-owned picking, Rust-owned selection) carry over unchanged.
- **Risk:** compositing a wgpu surface with the Tauri webview differs per platform (child
  window vs transparent webview over the surface). A spike on Windows and Linux comes before
  UI work; fallback is a native child window owned by Rust hosting the render surface.

## Spike result (Windows, 2026-10-31)

A throwaway spike app (`spikes/wgpu-tauri`, removed once the desktop superseded it; its code,
screenshots and raw reports are in git history up to commit `9645a86`): both a transparent-webview overlay
and a Rust-owned child window work, at a steady vsync frame time (p95 ≈ 10.1 ms on a 100 Hz
display), with resize and click → Rust selection → Block Details round trips. **Decision:**
the desktop render window is a **Rust-owned child window** (native input, no JS hop); overlays
on the canvas (tooltips, menus) are drawn by wgpu; lists about the selection live in Block Details. The transparent-overlay model is kept
for the WASM build. Linux and macOS remain untested. *Superseded by ADR 0015:* the desktop
moved to the overlay model so HTML menus and panels can draw over the graph.

Run on Windows 10 Pro 19045, NVIDIA GTX 1070 Ti, WebView2 156, Tauri 2.11, wgpu 30.0.1, 100 Hz
display, scale factor 1.0, drawing the real `pw-render` knowledge-graph scene (40 Systems,
80 Stitches):

| | **overlay** | **child** |
|---|---|---|
| How | wgpu surface on the Tauri window; webview `transparent: true`, centre lane transparent | Rust creates a child `HWND` over the centre lane; wgpu surface on it |
| Backend wgpu picked | Vulkan | DX12 |
| wgpu visible under/next to HTML | ✅ through transparent WebView2 | ✅ child sits above the webview |
| Click → Rust hit-test → selection | ✅ via JS `pointerdown` → `invoke` | ✅ via the child's own `WndProc`, no JS |
| Rust → Block Details (HTML) | ✅ command return value | ✅ `emit` (needs the `core:default` capability) |
| Resize | ✅ one `Outdated` frame, recovered | ✅ no errors |
| Frame time after resize (Fifo) | p50 10.00 ms, p95 10.10, max 10.19 | p50 10.00 ms, p95 10.12, max 10.27 |
| HTML can overlay the canvas | ✅ (menus, tooltips) | ❌ airspace: popups must be native or separate windows |

Scene pipeline cost (release): `scene::project` 0.10 / 0.69 / 4.0 ms and a 200-iteration
layout 0.4 / 21.7 / 551 ms for 40/80, 300/600 and 1500/3000 Systems/Stitches — projection
scales; layout is O(n²) per iteration and needs Barnes–Hut and to run off the UI path for
thousands of nodes.

Other findings: the backend differs by mode (not investigated); Tauri 2's JS `listen()` needs a
capability granting `core:default`; Tauri emits no mouse events for native regions, so the child
must own its `WndProc`; colours authored in sRGB need a non-sRGB surface format.

Not covered: Linux (X11/Wayland) and macOS, DPI ≠ 1 and per-monitor moves, input-to-photon
latency, keyboard focus between webview and child, occlusion, GPU-less fallback. These are now
tried in the desktop app itself (`apps/desktop`: `win.rs`, `render.rs`; `pw-render`'s `gpu`),
which implements the child-window decision.

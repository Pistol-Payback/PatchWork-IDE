# Spike: native wgpu render window inside Tauri 2 (Windows)

Answers the risk in [ADR 0004](../../docs/decisions/0004-native-rust-first.md): can PatchWork's
render window be native Rust + wgpu while the rails stay HTML in Tauri's webview?

**Result: yes, both ways, on Windows.** Run 2026-10-31 on Windows 10 Pro 19045, NVIDIA GTX
1070 Ti (driver 32.0.15.8266), WebView2 156, Tauri 2.11, wgpu 30.0.1, 100 Hz display,
scale factor 1.0. It draws the real `pw-render` knowledge-graph scene (40 Systems, 80 Stitches).

| | **overlay** | **child** |
|---|---|---|
| How | wgpu surface on the Tauri window; webview `transparent: true`, center lane transparent | Rust creates a child `HWND` over the center lane; wgpu surface on it |
| Backend wgpu picked | Vulkan | DX12 |
| wgpu visible under/next to HTML | ✅ through transparent WebView2 | ✅ child sits above the webview |
| Click → Rust hit-test → selection | ✅ via JS `pointerdown` → `invoke` | ✅ via the child's own `WndProc`, no JS |
| Rust → Block Details (HTML) | ✅ command return value | ✅ `emit("selected")` (needs `core:default` capability) |
| Resize | ✅ one `Outdated` frame, recovered | ✅ no errors |
| Frame time after resize (Fifo) | p50 10.00 ms, p95 10.10, max 10.19 | p50 10.00 ms, p95 10.12, max 10.27 |
| HTML can overlay the canvas | ✅ (menus, tooltips) | ❌ airspace: popups must be native or separate windows |

![overlay](results/overlay-selected.png)
![child, resized](results/child-resized.png)

Raw reports: `results/*-report.json`.

## Scene pipeline cost (release, same machine)

| Systems / Stitches | `scene::project` | `KnowledgeGraph::layout` (200 iter.) |
|---|---|---|
| 40 / 80 | 0.10 ms | 0.4 ms |
| 300 / 600 | 0.69 ms | 21.7 ms |
| 1500 / 3000 | 4.0 ms | 551 ms |

Projection scales fine. Layout is O(n²) per iteration: fine up to a few hundred nodes per level,
too slow for thousands — needs Barnes–Hut (or similar) and to run off the UI path, incrementally.

## Findings

1. **Both compositions work.** Recommendation: **child mode** for the render window. It matches
   ADR 0004: input goes straight from Win32 into Rust, there's no JS hop, and it doesn't depend
   on WebView2 transparency behaviour. Its cost — HTML can't draw over the canvas — fits
   "native first": cards, tooltips and context menus over the graph are drawn by wgpu; dialogs
   use Nif Kit's popout windows.
2. **Overlay mode stays the fallback / web model.** It is also exactly how the WASM build
   will work (canvas under DOM).
3. **Backend differs by mode** (Vulkan vs DX12); wgpu chose automatically. Not investigated.
4. **Tauri 2 ACL:** JS `listen()` needs a capability granting `core:default` (or
   `core:event:allow-listen`); app `#[tauri::command]`s work without one.
5. **Tauri emits no mouse events for native regions;** child mode must own its `WndProc`
   (done here) — mouse move, wheel and keyboard focus hand-off are not yet tested.
6. Two of my own bugs found and fixed on the way: sRGB colour handling (use a non-sRGB surface
   format for sRGB-authored colours) and a synthetic graph that was 19 disconnected pairs.

## Not covered (next)

Linux (X11/Wayland) and macOS · DPI scale ≠ 1 and per-monitor DPI moves · hover/wheel/drag
input rates and input-to-photon latency · keyboard focus between webview and child ·
minimise/occlusion (`Occluded` handling) · text rendering in wgpu (labels) · GPU-less fallback.

## Run

```bash
cargo build --release
```

```powershell
$env:PW_SPIKE_MODE='child'; $env:PW_SPIKE_SELFTEST="$PWD\out"; .\target\release\pw-spike-wgpu-tauri.exe
```

Without `PW_SPIKE_SELFTEST` the window stays open for manual use (click nodes in the center lane).

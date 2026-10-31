//! Spike (ADR 0004): can a native wgpu render window live inside a Tauri 2 window on Windows?
//!
//! `PW_SPIKE_MODE=overlay` — wgpu draws on the main window; the webview is transparent over the
//!   render region and forwards pointer events to Rust.
//! `PW_SPIKE_MODE=child`   — wgpu draws into a Rust-owned child HWND placed over the render
//!   region; input arrives at its own window procedure, no JavaScript involved.
//! `PW_SPIKE_SELFTEST=<dir>` — capture, click a node, resize, capture, write `report.json`, exit.

mod gpu;
#[cfg(windows)]
mod win;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpu::{Camera, Gpu, Prim};
use pw_core::acf::ConceptFile;
use pw_render::RenderPlugin;
use serde_json::json;
use tauri::{Emitter, Manager};

#[derive(Clone, Copy, PartialEq, Debug)]
enum RenderMode {
    Overlay,
    Child,
}

struct SceneData {
    ids: Vec<String>,
    labels: Vec<String>,
    pos: Vec<[f32; 2]>,
    edges: Vec<(usize, usize, Vec<String>)>,
}

struct Shared {
    mode: RenderMode,
    scale_factor: f64,
    /// Render region inside the surface, surface pixels: x, y, w, h.
    region: [f32; 4],
    /// Size the surface should have, physical pixels.
    surface_size: (u32, u32),
    child: isize,
    selected: Option<usize>,
    clicks: u32,
    frames: Vec<f32>,
    errors: Vec<String>,
    scene: SceneData,
}

type State = Arc<Mutex<Shared>>;
static STOP: AtomicBool = AtomicBool::new(false);

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A synthetic architecture ACF: one root System with `n` sub-Systems and `m` Stitches.
fn synthetic_acf(n: usize, m: usize) -> ConceptFile {
    let mut blocks = vec![json!({
        "id": "sys.root", "type": "architecture.system", "name": "Root",
        "links": { "subsystems": (0..n).map(|i| format!("s{i}")).collect::<Vec<_>>() }
    })];
    let mut owned: Vec<Vec<String>> = vec![vec![]; n];
    let mut stitches = vec![];
    for j in 0..m {
        // Connected pseudo-random graph: a ring plus hashed chords.
        let a = j % n;
        let b = (a + 1 + (j * j * 31 + j * 17) % (n - 1)) % n;
        owned[a].push(format!("st{j}"));
        stitches.push(json!({
            "id": format!("st{j}"), "type": "architecture.stitch", "name": format!("Stitch_{j}"),
            "links": { "owner": [format!("s{a}")], "caller": [format!("s{b}")] }
        }));
    }
    for (i, o) in owned.into_iter().enumerate() {
        blocks.push(json!({
            "id": format!("s{i}"), "type": "architecture.system", "name": format!("System {i}"),
            "links": { "ownedStitches": o }
        }));
    }
    blocks.extend(stitches);
    serde_json::from_value(json!({ "schemaVersion": 1, "roots": ["sys.root"], "blocks": blocks })).unwrap()
}

/// Project and lay out with the real pw-render pipeline; returns the scene and timings (ms).
fn build_scene(n: usize, m: usize) -> (SceneData, f64, f64) {
    let loaded = pw_plugins::load(&[repo().join("plugins")]);
    let profile = loaded
        .profiles
        .iter()
        .find(|p| p.id == "patchwork-architecture:knowledge-graph")
        .expect("knowledge-graph profile");
    let acf = synthetic_acf(n, m);
    let t0 = Instant::now();
    let scene = pw_render::scene::project(&pw_render::scene::SceneInput {
        acf: &acf,
        registry: &loaded.registry,
        profile_id: &profile.id,
        profile: &profile.profile,
        focus: Some("sys.root"),
        selected: None,
    })
    .expect("scene");
    let project_ms = t0.elapsed().as_secs_f64() * 1e3;
    let t1 = Instant::now();
    let pos = pw_render::KnowledgeGraph::default().layout(&scene);
    let layout_ms = t1.elapsed().as_secs_f64() * 1e3;
    let index = |id: &str| scene.nodes.iter().position(|x| x.id == id).unwrap();
    let data = SceneData {
        ids: scene.nodes.iter().map(|x| x.id.clone()).collect(),
        labels: scene.nodes.iter().map(|x| x.label.clone()).collect(),
        pos: pos.iter().map(|p| [p.x, p.y]).collect(),
        edges: scene.edges.iter().map(|e| (index(&e.from), index(&e.to), e.blocks.clone())).collect(),
    };
    (data, project_ms, layout_ms)
}

fn camera(region: [f32; 4], pos: &[[f32; 2]]) -> Camera {
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in pos {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let pad = 60.0;
    let bw = (hi[0] - lo[0]).max(1.0);
    let bh = (hi[1] - lo[1]).max(1.0);
    let scale = ((region[2] - 2.0 * pad) / bw).min((region[3] - 2.0 * pad) / bh).max(0.01);
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    Camera {
        scale,
        offset: [region[0] + region[2] / 2.0 - c[0] * scale, region[1] + region[3] / 2.0 - c[1] * scale],
    }
}

/// Node radius in px: 28 scene units, clamped so nodes stay clickable and never swamp the view.
fn node_radius(cam: Camera) -> f32 {
    (28.0 * cam.scale).clamp(5.0, 18.0)
}

fn prims(s: &Shared) -> Vec<Prim> {
    let sc = &s.scene;
    let r = node_radius(camera(s.region, &sc.pos));
    let mut out = Vec::with_capacity(sc.edges.len() * 2 + sc.pos.len());
    for &(a, b, _) in &sc.edges {
        let (p, q) = (sc.pos[a], sc.pos[b]);
        out.push(Prim { a: p, b: q, color: [0.62, 0.68, 0.78, 0.85], size: 2.0, kind: 1, _pad: [0; 2] });
        let t = 0.78;
        let m = [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
        out.push(Prim { a: m, b: m, color: [0.75, 0.8, 0.88, 0.9], size: 3.5, kind: 0, _pad: [0; 2] });
    }
    for (i, p) in sc.pos.iter().enumerate() {
        let color = if s.selected == Some(i) { [1.0, 0.62, 0.2, 1.0] } else { [0.3, 0.55, 0.95, 1.0] };
        out.push(Prim { a: *p, b: *p, color, size: r, kind: 0, _pad: [0; 2] });
    }
    out
}

/// Nearest node within its radius, at surface pixel `px`.
fn hit(s: &Shared, px: [f32; 2]) -> Option<usize> {
    let cam = camera(s.region, &s.scene.pos);
    s.scene
        .pos
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let (x, y) = (p[0] * cam.scale + cam.offset[0], p[1] * cam.scale + cam.offset[1]);
            (i, (x - px[0]).powi(2) + (y - px[1]).powi(2))
        })
        .filter(|&(_, d2)| d2 <= (node_radius(cam) + 2.0).powi(2))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

fn details(s: &Shared, i: usize) -> String {
    let sc = &s.scene;
    let out: Vec<_> = sc.edges.iter().filter(|e| e.0 == i).flat_map(|e| e.2.clone()).collect();
    let inc: Vec<_> = sc.edges.iter().filter(|e| e.1 == i).flat_map(|e| e.2.clone()).collect();
    format!(
        "id: {}\ntype: architecture.system\nname: {}\ncalls: {}\ncalled by: {}",
        sc.ids[i],
        sc.labels[i],
        out.join(", "),
        inc.join(", ")
    )
}

#[tauri::command]
fn spike_mode(state: tauri::State<State>) -> String {
    format!("{:?}", state.lock().unwrap().mode).to_lowercase()
}

#[tauri::command]
fn region(state: tauri::State<State>, x: f64, y: f64, w: f64, h: f64) {
    let mut s = state.lock().unwrap();
    let f = s.scale_factor;
    let (px, py, pw, ph) = ((x * f) as i32, (y * f) as i32, (w * f) as i32, (h * f) as i32);
    match s.mode {
        RenderMode::Overlay => s.region = [px as f32, py as f32, pw as f32, ph as f32],
        RenderMode::Child => {
            #[cfg(windows)]
            win::place(s.child, px, py, pw, ph);
            s.region = [0.0, 0.0, pw as f32, ph as f32];
            s.surface_size = (pw.max(1) as u32, ph.max(1) as u32);
        }
    }
}

/// Overlay mode input: the webview forwards pointer-down in CSS pixels.
#[tauri::command]
fn pointer(state: tauri::State<State>, x: f64, y: f64) -> Option<String> {
    let mut s = state.lock().unwrap();
    let f = s.scale_factor;
    s.clicks += 1;
    s.selected = hit(&s, [(x * f) as f32, (y * f) as f32]);
    s.selected.map(|i| details(&s, i))
}

fn render_loop(state: State, mut gpu: Gpu, app: tauri::AppHandle) {
    let mut last = Instant::now();
    while !STOP.load(Ordering::Relaxed) {
        // Child mode: native input arrives through the child's window procedure.
        #[cfg(windows)]
        {
            let clicks: Vec<_> = win::CLICKS.lock().unwrap().drain(..).collect();
            for (x, y) in clicks {
                let mut s = state.lock().unwrap();
                s.clicks += 1;
                s.selected = hit(&s, [x as f32, y as f32]);
                let text = s.selected.map(|i| details(&s, i));
                drop(s);
                let _ = app.emit("selected", text);
            }
        }
        let (size, list, cam) = {
            let s = state.lock().unwrap();
            (s.surface_size, prims(&s), camera(s.region, &s.scene.pos))
        };
        gpu.resize(size.0, size.1);
        if let Err(e) = gpu.draw(&list, cam, [0.08, 0.09, 0.11]) {
            state.lock().unwrap().errors.push(e);
            std::thread::sleep(Duration::from_millis(16));
        }
        let now = Instant::now();
        let dt = (now - last).as_secs_f32() * 1e3;
        last = now;
        let mut s = state.lock().unwrap();
        if s.frames.len() < 100_000 {
            s.frames.push(dt);
        }
    }
}

fn stats(frames: &[f32]) -> serde_json::Value {
    let mut f: Vec<f32> = frames.iter().skip(30).copied().collect();
    if f.is_empty() {
        return json!({ "count": 0 });
    }
    f.sort_by(f32::total_cmp);
    let pct = |p: f32| f[((f.len() - 1) as f32 * p) as usize];
    let mean = f.iter().sum::<f32>() / f.len() as f32;
    json!({ "count": f.len(), "meanMs": mean, "p50Ms": pct(0.5), "p95Ms": pct(0.95), "p99Ms": pct(0.99), "maxMs": pct(1.0) })
}

#[cfg(windows)]
fn selftest(app: tauri::AppHandle, state: State, out: PathBuf, info: String) {
    let window = app.get_webview_window("main").unwrap();
    let hwnd = window.hwnd().unwrap().0 as isize;
    let _ = std::fs::create_dir_all(&out);
    let mut report = serde_json::Map::new();
    let step = |d: u64| std::thread::sleep(Duration::from_millis(d));
    step(3000);
    let _ = window.set_always_on_top(true);
    let _ = window.set_focus();
    step(600);
    report.insert("capture1".into(), json!(win::capture(hwnd, &out.join("01-initial.bmp"))));

    // Click node 0 through the mode's real input path.
    let (mode, target, f, child) = {
        let s = state.lock().unwrap();
        let cam = camera(s.region, &s.scene.pos);
        let p = s.scene.pos[0];
        (s.mode, [p[0] * cam.scale + cam.offset[0], p[1] * cam.scale + cam.offset[1]], s.scale_factor, s.child)
    };
    match mode {
        RenderMode::Overlay => {
            let js = format!("window.__spikeClick({}, {})", target[0] as f64 / f, target[1] as f64 / f);
            let _ = window.eval(&js);
        }
        RenderMode::Child => win::post_click(child, target[0] as i32, target[1] as i32),
    }
    step(800);
    report.insert("capture2".into(), json!(win::capture(hwnd, &out.join("02-selected.bmp"))));
    {
        let s = state.lock().unwrap();
        report.insert("clicksReceived".into(), json!(s.clicks));
        report.insert("selectedAfterClick".into(), json!(s.selected.map(|i| s.scene.ids[i].clone())));
    }

    state.lock().unwrap().frames.clear();
    let _ = window.set_size(tauri::LogicalSize::new(980.0, 660.0));
    step(1500);
    report.insert("capture3".into(), json!(win::capture(hwnd, &out.join("03-resized.bmp"))));
    step(3000);

    let s = state.lock().unwrap();
    report.insert("mode".into(), json!(format!("{:?}", s.mode)));
    report.insert("adapter".into(), json!(info));
    report.insert("scaleFactor".into(), json!(s.scale_factor));
    report.insert("surfaceSize".into(), json!(s.surface_size));
    report.insert("region".into(), json!(s.region));
    report.insert("framesAfterResize".into(), stats(&s.frames));
    report.insert("errors".into(), json!(s.errors.iter().take(20).collect::<Vec<_>>()));
    drop(s);

    let mut perf = vec![];
    for (n, m) in [(40, 80), (300, 600), (1500, 3000)] {
        let (_, project_ms, layout_ms) = build_scene(n, m);
        perf.push(json!({ "systems": n, "stitches": m, "projectMs": project_ms, "layoutMs": layout_ms }));
    }
    report.insert("scenePerf".into(), json!(perf));
    let _ = std::fs::write(out.join("report.json"), serde_json::to_string_pretty(&report).unwrap());
    STOP.store(true, Ordering::Relaxed);
    step(100);
    app.exit(0);
}

fn main() {
    let mode = match std::env::var("PW_SPIKE_MODE").as_deref() {
        Ok("child") => RenderMode::Child,
        _ => RenderMode::Overlay,
    };
    let (scene, _, _) = build_scene(40, 80);
    let state: State = Arc::new(Mutex::new(Shared {
        mode,
        scale_factor: 1.0,
        region: [0.0, 0.0, 1.0, 1.0],
        surface_size: (1, 1),
        child: 0,
        selected: None,
        clicks: 0,
        frames: vec![],
        errors: vec![],
        scene,
    }));

    tauri::Builder::default()
        .manage(state.clone())
        .invoke_handler(tauri::generate_handler![spike_mode, region, pointer])
        .on_window_event({
            let state = state.clone();
            move |window, event| {
                let mut s = state.lock().unwrap();
                match event {
                    tauri::WindowEvent::Resized(size) if s.mode == RenderMode::Overlay => {
                        s.surface_size = (size.width.max(1), size.height.max(1));
                    }
                    tauri::WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                        s.scale_factor = *scale_factor;
                    }
                    tauri::WindowEvent::CloseRequested { .. } => STOP.store(true, Ordering::Relaxed),
                    _ => {}
                }
                let _ = window;
            }
        })
        .setup(move |app| {
            let window = app.get_webview_window("main").unwrap();
            let size = window.inner_size()?;
            {
                let mut s = state.lock().unwrap();
                s.scale_factor = window.scale_factor()?;
                s.surface_size = (size.width, size.height);
            }
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let surface = match mode {
                RenderMode::Overlay => instance
                    .create_surface(window.as_ref().window())
                    .map_err(|e| e.to_string())?,
                RenderMode::Child => {
                    #[cfg(windows)]
                    {
                        let parent = window.hwnd()?.0 as isize;
                        let child = win::create_child(parent)?;
                        state.lock().unwrap().child = child;
                        child_surface(&instance, child)?
                    }
                }
            };
            let gpu = Gpu::new(&instance, surface, size.width, size.height)?;
            let info = gpu.info.clone();
            eprintln!("[spike] mode={mode:?} adapter={info}");
            let handle = app.handle().clone();
            let st = state.clone();
            std::thread::spawn(move || render_loop(st, gpu, handle));
            #[cfg(windows)]
            if let Ok(dir) = std::env::var("PW_SPIKE_SELFTEST") {
                let handle = app.handle().clone();
                let st = state.clone();
                std::thread::spawn(move || selftest(handle, st, PathBuf::from(dir), info));
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("tauri app");
}

#[cfg(windows)]
fn child_surface(instance: &wgpu::Instance, child: isize) -> Result<wgpu::Surface<'static>, String> {
    use raw_window_handle::{RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle};
    let mut handle = Win32WindowHandle::new(std::num::NonZeroIsize::new(child).ok_or("null child HWND")?);
    handle.hinstance = None;
    // SAFETY: the child HWND outlives the surface: both live until the process exits.
    unsafe {
        instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(RawDisplayHandle::Windows(WindowsDisplayHandle::new())),
            raw_window_handle: RawWindowHandle::Win32(handle),
        })
    }
    .map_err(|e| e.to_string())
}

//! Render thread (overlay mode, ADR 0015): the IDE's canvas slot. wgpu draws on the main
//! window's surface, under the transparent page, into the render lane's viewport. The page
//! forwards pointer, wheel and key input over the lane (`render_input`); this thread drains it:
//! the canvas picks, tells clicks from drags, pans and zooms itself (no round trip to the
//! renderer), and forwards input in world coordinates with the picked id to the renderer, which
//! answers with display-list updates (the canvas protocol, design `ide-canvas-and-acf-plugin.md`
//! §2). Each frame it ticks the renderer only while it is live, then realizes the retained list
//! through the camera and draws it through `pw_render::gpu` at vsync.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pw_render::canvas::Camera;
use pw_render::gpu::Gpu;
use pw_ui::Patch;
use tauri::{AppHandle, Emitter};

use crate::session::{MainTab, Session};

pub static STOP: AtomicBool = AtomicBool::new(false);

const VK_BACK: u32 = 0x08;
const VK_ESCAPE: u32 = 0x1B;
const VK_HOME: u32 = 0x24;
const VK_F: u32 = 0x46;
const DRAG_THRESHOLD: f32 = 4.0;
/// Input waiting for the render thread; a burst past this is dropped (the page coalesces moves).
const MAX_QUEUED: usize = 1024;
/// The canvas background (the app's black).
const BACKGROUND: [f64; 3] = [0.0, 0.0, 0.0];

/// Input over the render lane (`pw_render::LaneInput`, lane pixels): the canvas converts it to
/// world coordinates and pushes it to the renderer first, then handles what it did not take.
pub use pw_render::LaneInput as Input;

/// Input queued by the page (and the self-test), drained by the render thread.
pub static INPUT: Mutex<Vec<Input>> = Mutex::new(Vec::new());

pub fn push(i: Input) {
    let mut q = INPUT.lock().unwrap();
    if q.len() < MAX_QUEUED {
        q.push(i);
    }
}

#[derive(Default)]
struct Pointer {
    press: Option<[f32; 2]>,
    last: [f32; 2],
    dragging: bool,
    /// The renderer took the press (it drags what it pressed on): moves go to it, not to the
    /// pan.
    taken: bool,
    /// What was picked under the press.
    picked: Option<String>,
}

const STILL: Camera = Camera {
    scale: 1.0,
    offset: [0.0, 0.0],
};

/// Push canvas input to the graph's renderer: lane pixels become world coordinates.
fn forward(s: &mut Session, input: Input, picked: Option<&str>) -> (bool, Patch) {
    let cam = s.camera().unwrap_or(STILL);
    let w = |x: f32, y: f32| cam.to_world([x, y]);
    let world = match input {
        Input::Down { x, y, ctrl } => {
            let [x, y] = w(x, y);
            Input::Down { x, y, ctrl }
        }
        Input::Up { x, y, ctrl } => {
            let [x, y] = w(x, y);
            Input::Up { x, y, ctrl }
        }
        Input::Move { x, y } => {
            let [x, y] = w(x, y);
            Input::Move { x, y }
        }
        Input::DoubleClick { x, y } => {
            let [x, y] = w(x, y);
            Input::DoubleClick { x, y }
        }
        Input::Context { x, y } => {
            let [x, y] = w(x, y);
            Input::Context { x, y }
        }
        Input::Wheel { x, y, notches } => {
            let [x, y] = w(x, y);
            Input::Wheel { x, y, notches }
        }
        other => other,
    };
    s.push_view(
        crate::session::ViewSlot::Graph,
        pw_render::Push::Pointer {
            input: world,
            picked,
        },
    )
}

/// Lane input: the renderer hears it first (in world coordinates, with the picked id); the
/// canvas pans, zooms, fits and clicks with what it does not take.
fn apply(s: &mut Session, input: Input, ptr: &mut Pointer) -> Patch {
    match input {
        Input::Down { x, y, .. } => {
            let picked = s.pick([x, y]);
            let (taken, p) = forward(s, input, picked.as_deref());
            *ptr = Pointer {
                press: Some([x, y]),
                last: [x, y],
                dragging: false,
                taken,
                picked,
            };
            p
        }
        Input::Move { x, y } => {
            let Some(at) = ptr.press else {
                // Hover: the renderer restyles what is under the pointer.
                let picked = s.pick([x, y]);
                return forward(s, input, picked.as_deref()).1;
            };
            if !ptr.dragging && ((x - at[0]).powi(2) + (y - at[1]).powi(2)).sqrt() > DRAG_THRESHOLD
            {
                ptr.dragging = true;
            }
            let mut p = Patch::new();
            if ptr.dragging {
                if ptr.taken {
                    let picked = ptr.picked.clone();
                    p = forward(s, input, picked.as_deref()).1;
                } else if let Some(d) = s.doc.as_mut() {
                    d.canvas.pan([x - ptr.last[0], y - ptr.last[1]]);
                }
            }
            ptr.last = [x, y];
            p
        }
        Input::Up { x, y, ctrl } => {
            let picked = s.pick([x, y]);
            let click = ptr.press.is_some() && !ptr.dragging;
            let (taken, mut p) = forward(s, input, picked.as_deref());
            *ptr = Pointer::default();
            if click && !taken {
                p.extend(s.click_with(picked.as_deref(), ctrl));
            }
            p
        }
        Input::DoubleClick { x, y } => {
            let picked = s.pick([x, y]);
            let (taken, mut p) = forward(s, input, picked.as_deref());
            if !taken {
                p.extend(s.double_click(picked.as_deref()));
            }
            p
        }
        Input::Context { x, y } => {
            // A node or edge's context menu, shown by the page at this point of the window.
            let picked = s.pick([x, y]);
            let (taken, mut p) = forward(s, input, picked.as_deref());
            if !taken {
                let html = picked
                    .map(|id| s.context_menu(&crate::session::MenuTarget::Pick(id)))
                    .unwrap_or_default();
                p.extend(Session::menu_patch(&html, x, y, "render"));
            }
            p
        }
        Input::Wheel { x, y, notches } => {
            // Zoom is the canvas's own: no round trip.
            let region = s.region;
            if let Some(d) = s.doc.as_mut() {
                d.canvas.zoom_at(region, [x, y], 1.15f32.powf(notches));
            }
            Patch::new()
        }
        Input::Key { code } => {
            let (taken, mut p) = forward(s, input, None);
            if !taken {
                match code {
                    VK_BACK => p.extend(s.back()),
                    VK_HOME | VK_F => s.fit(),
                    VK_ESCAPE => p.extend(s.click(None)),
                    _ => {}
                }
            }
            p
        }
        Input::Cancel => {
            let p = forward(s, input, None).1;
            *ptr = Pointer::default();
            p
        }
        Input::Leave => {
            if ptr.press.is_some() {
                return Patch::new();
            }
            forward(s, input, None).1
        }
    }
}

pub fn run(session: Arc<Mutex<Session>>, mut gpu: Gpu, app: AppHandle) {
    let mut ptr = Pointer::default();
    let mut last = Instant::now();
    let mut frame_ms = 16.0f32;
    // A frame's CPU cost on this thread: realizing the retained list through the camera (no
    // renderer call), as an exponential mean.
    let mut realize_us = 0.0f32;
    let mut prims = 0usize;
    let mut last_stats = Instant::now();
    while !STOP.load(Ordering::Relaxed) {
        let inputs: Vec<Input> = INPUT.lock().unwrap().drain(..).collect();
        for i in inputs {
            let patch = apply(&mut session.lock().unwrap(), i, &mut ptr);
            if !patch.is_empty() {
                let _ = app.emit("patch", patch);
            }
        }
        let built = {
            let mut s = session.lock().unwrap();
            // The renderer is called per frame only while it animates positions (a live
            // simulation, a drag); overlays only when they change.
            s.push_overlays();
            if s.doc.as_ref().is_some_and(|d| d.canvas.live) {
                let dt = (Instant::now() - last).as_secs_f32().min(0.1);
                s.pull_canvas(Some(dt));
            }
            let surface = s.surface;
            if s.tab != MainTab::Workspace || s.region[2] < 2.0 {
                // No graph on screen: the surface is only cleared, under the opaque page.
                (surface, None)
            } else {
                let viewport = [
                    s.region_at[0].max(0.0) as u32,
                    s.region_at[1].max(0.0) as u32,
                    s.region[2] as u32,
                    s.region[3] as u32,
                ];
                let time = s.clock.elapsed().as_secs_f32();
                let t0 = Instant::now();
                let (frame, cam) = match (&s.doc, s.camera()) {
                    (Some(d), Some(cam)) => (d.canvas.realize(s.region, time), cam),
                    _ => (Default::default(), STILL),
                };
                realize_us = realize_us * 0.9 + t0.elapsed().as_secs_f32() * 1e6 * 0.1;
                prims = frame.prims.len();
                (surface, Some((viewport, frame, cam)))
            }
        };
        gpu.resize(built.0 .0, built.0 .1);
        let Some((viewport, frame, cam)) = built.1 else {
            let _ = gpu.draw(&[], &[], STILL, BACKGROUND, Some([0, 0, 0, 0]));
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        if gpu
            .draw(&frame.prims, &frame.labels, cam, BACKGROUND, Some(viewport))
            .is_err()
        {
            std::thread::sleep(Duration::from_millis(16));
        }
        let now = Instant::now();
        frame_ms = frame_ms * 0.9 + (now - last).as_secs_f32() * 1e3 * 0.1;
        last = now;
        if now - last_stats > Duration::from_millis(500) {
            last_stats = now;
            let mut p = Patch::new();
            p.insert(
                "stats",
                format!(
                    r#"FPS <b>{:.0}</b><span class="stat-sep"></span>FRAME <b>{:.1} ms</b><span class="stat-sep"></span>CANVAS <b>{:.0} µs</b> · {prims} prims"#,
                    1000.0 / frame_ms,
                    frame_ms,
                    realize_us
                ),
            );
            let _ = app.emit("patch", p);
        }
    }
}

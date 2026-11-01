//! Render thread: drains native input from the child window, applies it to the session (emitting
//! HTML patches for the rails), then draws the frame through `pw_render::gpu` at vsync.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pw_render::gpu::Gpu;
use pw_render::view::{self, palette, Highlight};
use pw_ui::Patch;
use tauri::{AppHandle, Emitter};

use crate::session::{MainTab, Session};
use crate::win::{self, Input};

pub static STOP: AtomicBool = AtomicBool::new(false);

const VK_BACK: u32 = 0x08;
const VK_ESCAPE: u32 = 0x1B;
const VK_HOME: u32 = 0x24;
const VK_F: u32 = 0x46;
const VK_R: u32 = 0x52;
const DRAG_THRESHOLD: f32 = 4.0;

#[derive(Default)]
struct Pointer {
    press: Option<[f32; 2]>,
    last: [f32; 2],
    dragging: bool,
    /// The node pressed on: moving drags it (Neo4j) instead of panning.
    node: Option<usize>,
}

fn apply(s: &mut Session, input: Input, ptr: &mut Pointer) -> Patch {
    match input {
        Input::Down(x, y, _) => {
            let node = match s.hit([x, y]) {
                Some(view::Hit::Node(i)) => Some(i),
                _ => None,
            };
            *ptr = Pointer {
                press: Some([x, y]),
                last: [x, y],
                dragging: false,
                node,
            };
            // A press in the native window closes any open menu (the page never sees it).
            Session::menu_patch("", x, y, "render")
        }
        Input::Move(x, y) => {
            if let Some(p) = ptr.press {
                let start = !ptr.dragging
                    && ((x - p[0]).powi(2) + (y - p[1]).powi(2)).sqrt() > DRAG_THRESHOLD;
                if start {
                    ptr.dragging = true;
                }
                if ptr.dragging {
                    match ptr.node {
                        Some(i) => s.drag_node(i, [x, y], start),
                        None => {
                            if let Some(d) = s.doc.as_mut() {
                                d.view.pan[0] += x - ptr.last[0];
                                d.view.pan[1] += y - ptr.last[1];
                            }
                        }
                    }
                }
                ptr.last = [x, y];
            } else {
                s.hovered = s.hit([x, y]);
            }
            Patch::new()
        }
        Input::Up(x, y, ctrl) => {
            let click = ptr.press.is_some() && !ptr.dragging;
            if let (true, Some(i)) = (ptr.dragging, ptr.node) {
                s.drop_node(i);
            }
            *ptr = Pointer::default();
            if click {
                let hit = s.hit([x, y]);
                s.click_with(hit, ctrl)
            } else {
                Patch::new()
            }
        }
        Input::DoubleClick(x, y) => {
            let hit = s.hit([x, y]);
            s.double_click(hit)
        }
        Input::Context(x, y) => {
            // A node or edge's context menu, shown by the page at this point of the window.
            let html = s
                .hit([x, y])
                .map(|h| s.context_menu(&crate::session::MenuTarget::Hit(h)))
                .unwrap_or_default();
            Session::menu_patch(&html, x, y, "render")
        }
        Input::Wheel(x, y, notches) => {
            let region = s.region;
            if let Some(d) = s.doc.as_mut() {
                let positions = d.frame.clone();
                d.view
                    .zoom_at(region, &positions, [x, y], 1.15f32.powf(notches));
            }
            Patch::new()
        }
        Input::Key(VK_BACK) => s.up(),
        Input::Key(VK_HOME) | Input::Key(VK_F) => {
            s.fit();
            Patch::new()
        }
        Input::Key(VK_ESCAPE) => s.click(None),
        Input::Key(VK_R) => {
            s.relayout();
            Patch::new()
        }
        Input::Key(_) => Patch::new(),
    }
}

pub fn run(session: Arc<Mutex<Session>>, mut gpu: Gpu, app: AppHandle) {
    let mut ptr = Pointer::default();
    let mut last = Instant::now();
    let mut frame_ms = 16.0f32;
    let mut last_stats = Instant::now();
    let started = Instant::now();
    while !STOP.load(Ordering::Relaxed) {
        let inputs: Vec<Input> = win::INPUT.lock().unwrap().drain(..).collect();
        for i in inputs {
            let patch = apply(&mut session.lock().unwrap(), i, &mut ptr);
            if !patch.is_empty() {
                let _ = app.emit("patch", patch);
            }
        }
        session.lock().unwrap().step_layout();
        let built = {
            let s = session.lock().unwrap();
            if s.tab != MainTab::Workspace || s.region[2] < 2.0 {
                None
            } else {
                let size = (s.region[2] as u32, s.region[3] as u32);
                let (prims, labels, cam) = match (&s.doc, s.camera()) {
                    (Some(d), Some(cam)) => {
                        let activity = s.activity_view(Instant::now());
                        let stale = s.stale_nodes();
                        let blocked = s.blocked_keys();
                        let hl = Highlight {
                            selected: d.selected.as_deref(),
                            multi: &d.selection,
                            island: s.island_view.as_ref(),
                            status: Some(&s.status_view),
                            hovered: s.hovered.as_ref(),
                            time: started.elapsed().as_secs_f32(),
                            activity: Some(&activity),
                            stale: Some(&stale),
                            blocked: Some(&blocked),
                        };
                        let (p, l) = view::frame(&d.scene, &d.positions, cam, &hl);
                        (p, l, cam)
                    }
                    _ => (
                        vec![],
                        vec![],
                        view::Camera {
                            scale: 1.0,
                            offset: [0.0, 0.0],
                        },
                    ),
                };
                Some((size, prims, labels, cam))
            }
        };
        let Some((size, prims, labels, cam)) = built else {
            std::thread::sleep(Duration::from_millis(30));
            continue;
        };
        gpu.resize(size.0, size.1);
        if gpu.draw(&prims, &labels, cam, palette::BACKGROUND).is_err() {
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
                    r#"FPS <b>{:.0}</b><span class="stat-sep"></span>FRAME <b>{:.1} ms</b>"#,
                    1000.0 / frame_ms,
                    frame_ms
                ),
            );
            let _ = app.emit("patch", p);
        }
    }
}

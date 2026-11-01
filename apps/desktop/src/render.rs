//! Render thread (overlay mode, ADR 0015): wgpu draws on the main window's surface, under the
//! transparent page, into the render lane's viewport. The page forwards pointer, wheel and key
//! input over the lane (`render_input`); this thread drains it, applies it to the session
//! (emitting HTML patches for the rails), then draws the frame through `pw_render::gpu` at vsync.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pw_render::gpu::Gpu;
use pw_render::view::{self, palette, Highlight};
use pw_ui::Patch;
use serde::Deserialize;
use tauri::{AppHandle, Emitter};

use crate::session::{MainTab, Session};

pub static STOP: AtomicBool = AtomicBool::new(false);

const VK_BACK: u32 = 0x08;
const VK_ESCAPE: u32 = 0x1B;
const VK_HOME: u32 = 0x24;
const VK_F: u32 = 0x46;
const VK_R: u32 = 0x52;
const DRAG_THRESHOLD: f32 = 4.0;
/// Input waiting for the render thread; a burst past this is dropped (the page coalesces moves).
const MAX_QUEUED: usize = 1024;

/// Input over the render lane, in lane pixels (physical), as the page forwards it.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Input {
    /// Primary button pressed; `ctrl`: Ctrl/Cmd held (additive selection).
    Down {
        x: f32,
        y: f32,
        ctrl: bool,
    },
    Up {
        x: f32,
        y: f32,
        ctrl: bool,
    },
    Move {
        x: f32,
        y: f32,
    },
    DoubleClick {
        x: f32,
        y: f32,
    },
    /// `notches`: positive = away from the user (zoom in).
    Wheel {
        x: f32,
        y: f32,
        notches: f32,
    },
    /// Right-click: the context menu.
    Context {
        x: f32,
        y: f32,
    },
    /// The pointer left the lane: nothing is hovered.
    Leave,
    /// The press ended without a release (the pointer was cancelled or lost its capture): any
    /// drag stops where it is, and nothing is clicked.
    Cancel,
    /// A key while the lane has focus, as a Windows virtual-key code.
    Key {
        code: u32,
    },
}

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
    /// The node pressed on: moving drags it (Neo4j) instead of panning.
    node: Option<usize>,
}

fn apply(s: &mut Session, input: Input, ptr: &mut Pointer) -> Patch {
    match input {
        Input::Down { x, y, .. } => {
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
            Patch::new()
        }
        Input::Move { x, y } => {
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
        Input::Up { x, y, ctrl } => {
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
        Input::DoubleClick { x, y } => {
            let hit = s.hit([x, y]);
            s.double_click(hit)
        }
        Input::Context { x, y } => {
            // A node or edge's context menu, shown by the page at this point of the window.
            let html = s
                .hit([x, y])
                .map(|h| s.context_menu(&crate::session::MenuTarget::Hit(h)))
                .unwrap_or_default();
            Session::menu_patch(&html, x, y, "render")
        }
        Input::Wheel { x, y, notches } => {
            let region = s.region;
            if let Some(d) = s.doc.as_mut() {
                let positions = d.frame.clone();
                d.view
                    .zoom_at(region, &positions, [x, y], 1.15f32.powf(notches));
            }
            Patch::new()
        }
        Input::Key { code: VK_BACK } => s.back(),
        Input::Key {
            code: VK_HOME | VK_F,
        } => {
            s.fit();
            Patch::new()
        }
        Input::Key { code: VK_ESCAPE } => s.click(None),
        Input::Key { code: VK_R } => {
            s.relayout();
            Patch::new()
        }
        Input::Key { .. } => Patch::new(),
        Input::Cancel => {
            if let (true, Some(i)) = (ptr.dragging, ptr.node) {
                s.drop_node(i);
            }
            *ptr = Pointer::default();
            Patch::new()
        }
        Input::Leave => {
            if ptr.press.is_none() {
                s.hovered = None;
            }
            Patch::new()
        }
    }
}

pub fn run(session: Arc<Mutex<Session>>, mut gpu: Gpu, app: AppHandle) {
    let mut ptr = Pointer::default();
    let mut last = Instant::now();
    let mut frame_ms = 16.0f32;
    let mut last_stats = Instant::now();
    let started = Instant::now();
    while !STOP.load(Ordering::Relaxed) {
        let inputs: Vec<Input> = INPUT.lock().unwrap().drain(..).collect();
        for i in inputs {
            let patch = apply(&mut session.lock().unwrap(), i, &mut ptr);
            if !patch.is_empty() {
                let _ = app.emit("patch", patch);
            }
        }
        session.lock().unwrap().step_layout();
        let built = {
            let s = session.lock().unwrap();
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
                            missing: Some(&s.missing_view),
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
                (surface, Some((viewport, prims, labels, cam)))
            }
        };
        gpu.resize(built.0 .0, built.0 .1);
        let Some((viewport, prims, labels, cam)) = built.1 else {
            let still = view::Camera {
                scale: 1.0,
                offset: [0.0, 0.0],
            };
            let _ = gpu.draw(&[], &[], still, palette::BACKGROUND, Some([0, 0, 0, 0]));
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        if gpu
            .draw(&prims, &labels, cam, palette::BACKGROUND, Some(viewport))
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
                    r#"FPS <b>{:.0}</b><span class="stat-sep"></span>FRAME <b>{:.1} ms</b>"#,
                    1000.0 / frame_ms,
                    frame_ms
                ),
            );
            let _ = app.emit("patch", p);
        }
    }
}

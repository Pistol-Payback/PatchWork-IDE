//! `PW_DESKTOP_SELFTEST=<dir>`: a scripted walkthrough of the real app. Input is posted to the
//! render surface's window procedure (the same path a mouse uses); each step records the session
//! state and a screenshot of the composited window, then the app exits.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::session::Session;
use crate::win;

fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Surface px of a node in the current scene.
fn node_px(s: &Session, id: &str) -> Option<(i32, i32)> {
    let d = s.doc.as_ref()?;
    let i = d.scene.nodes.iter().position(|n| n.id == id)?;
    let p = s.camera()?.to_screen(d.positions[i]);
    Some((p[0] as i32, p[1] as i32))
}

fn state(s: &Session) -> Value {
    let d = s.doc.as_ref();
    json!({
        "open": d.map(|d| d.path.clone()),
        "profile": d.map(|d| d.profile.clone()),
        "focus": d.and_then(|d| d.focus.clone()),
        "selected": d.and_then(|d| d.selected.clone()),
        "cardNode": d.and_then(|d| d.card_node.clone()),
        "nodes": d.map_or(0, |d| d.scene.nodes.len()),
        "edges": d.map_or(0, |d| d.scene.edges.len()),
        "problems": d.map_or(0, |d| d.problems.len()),
        "region": s.region,
        "error": s.last_error,
    })
}

pub fn run(app: AppHandle, session: Arc<Mutex<Session>>, child: isize, out: PathBuf) {
    let window = app.get_webview_window("main").expect("main window");
    let hwnd = window.hwnd().expect("hwnd").0 as isize;
    let _ = std::fs::create_dir_all(&out);
    let mut steps = Vec::new();
    let step = |name: &str, steps: &mut Vec<Value>| {
        let shot = out.join(format!("{name}.bmp"));
        let captured = win::capture(hwnd, &shot).is_ok();
        steps.push(
            json!({ "step": name, "captured": captured, "state": state(&session.lock().unwrap()) }),
        );
    };
    let click = |x: i32, y: i32| {
        win::post(child, win::MSG_DOWN, 1, x, y);
        win::post(child, win::MSG_UP, 0, x, y);
    };

    wait(2500);
    let _ = window.set_always_on_top(true);
    let _ = window.set_focus();
    wait(400);
    step("00-empty", &mut steps);

    // 1. Open PatchWork's own architecture from the explorer's Work Space.
    let path = session.lock().unwrap().roots[0].join("architecture/patchwork.acf");
    let patch = session.lock().unwrap().open(&path);
    if let Ok(p) = patch {
        let _ = app.emit("patch", p);
    }
    wait(1200);
    step("01-open", &mut steps);

    // 2. Double-click the top System to enter it.
    if let Some((x, y)) = node_px(&session.lock().unwrap(), "sys.patchwork") {
        click(x, y);
        win::post(child, win::MSG_DBLCLK, 1, x, y);
        win::post(child, win::MSG_UP, 0, x, y);
    }
    wait(1000);
    step("02-entered", &mut steps);

    // 3. Click the CLI System: selection card opens, tree and details follow.
    if let Some((x, y)) = node_px(&session.lock().unwrap(), "sys.cli") {
        click(x, y);
    }
    wait(900);
    step("03-card", &mut steps);

    // 4. Click the first Stitch on the card.
    let row = session
        .lock()
        .unwrap()
        .card()
        .and_then(|c| c.rows.into_iter().find(|r| r.block.is_some()));
    if let Some(r) = row {
        click(
            (r.rect[0] + 30.0) as i32,
            (r.rect[1] + r.rect[3] / 2.0) as i32,
        );
    }
    wait(900);
    step("04-stitch", &mut steps);

    // 5. Backspace: up to the top level.
    win::post(child, win::MSG_KEY, 0x08, 0, 0);
    wait(900);
    step("05-up", &mut steps);

    let _ = std::fs::write(
        out.join("report.json"),
        serde_json::to_string_pretty(&json!({ "steps": steps })).unwrap(),
    );
    crate::render::STOP.store(true, std::sync::atomic::Ordering::Relaxed);
    wait(100);
    app.exit(0);
}

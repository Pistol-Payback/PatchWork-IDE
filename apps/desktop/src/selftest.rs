//! `PW_DESKTOP_SELFTEST=<dir>`: a scripted walkthrough of the real app. Input goes into the
//! render thread's queue as the page's `render_input` delivers it (overlay mode, ADR 0015); each
//! step records the session state and a screenshot of the composited window, then the app exits.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::render::{self, Input};
use crate::session::Session;
use crate::win;

fn wait(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Surface px of a node the canvas shows.
fn node_px(s: &Session, id: &str) -> Option<(i32, i32)> {
    let d = s.doc.as_ref()?;
    let i = d
        .canvas
        .info
        .as_ref()?
        .nodes
        .iter()
        .position(|n| n.id == id)?;
    let p = s.camera()?.to_screen(*d.canvas.positions().get(i)?);
    Some((p[0] as i32, p[1] as i32))
}

fn state(s: &Session) -> Value {
    let d = s.doc.as_ref();
    json!({
        "open": d.map(|d| d.path.clone()),
        "profile": d.map(|d| d.profile.clone()),
        "focus": d.and_then(|d| d.focus.clone()),
        "selected": d.and_then(|d| d.selected.clone()),
        "detailsTab": format!("{:?}", s.details_tab),
        "selection": d.map(|d| d.selection.clone()),
        "islands": s.island_plan.as_ref().map(|p| p.islands.iter().map(|i| json!({ "roots": i.roots, "inbound": i.inbound.len(), "outbound": i.outbound.len(), "internal": i.internal.len() })).collect::<Vec<_>>()),
        "nodes": d.and_then(|d| d.canvas.info.as_ref()).map_or(0, |i| i.nodes.len()),
        "edges": d.and_then(|d| d.canvas.info.as_ref()).map_or(0, |i| i.links.len()),
        "canvas": d.map(|d| d.canvas.counts()),
        "problems": d.map_or(0, |d| d.problems.len()),
        "region": s.region,
        "error": s.last_error,
    })
}

pub fn run(app: AppHandle, session: Arc<Mutex<Session>>, out: PathBuf) {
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
        let (x, y) = (x as f32, y as f32);
        render::push(Input::Down { x, y, ctrl: false });
        render::push(Input::Up { x, y, ctrl: false });
    };

    wait(2500);
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_always_on_top(true);
    let _ = window.set_focus();
    wait(400);
    step("00-empty", &mut steps);

    // 0b. The Work Space: expand the References group (read-only roots), then search across
    //     the project and its references with the shared pw-store search.
    {
        let p = session
            .lock()
            .unwrap()
            .toggle_dir(&pw_ui::explorer::group_key(pw_store::workspace::REFERENCES));
        let _ = app.emit("patch", p);
    }
    wait(600);
    step("00b-references", &mut steps);
    {
        let p = session.lock().unwrap().explorer_search("scip.proto");
        let _ = app.emit("patch", p);
    }
    wait(1500);
    step("00c-search", &mut steps);
    // 0d. A non-ACF file opens in a code tab (Nif Kit's shared text editor); the render window
    //     hides behind its own tab.
    {
        let mut s = session.lock().unwrap();
        let path = s.roots[0].join("crates/pw-core/src/lib.rs");
        let p = s.open_path(&path);
        let _ = app.emit("patch", p);
    }
    wait(1500);
    step("00d-code-tab", &mut steps);
    {
        let mut s = session.lock().unwrap();
        s.toggle_dir(&pw_ui::explorer::group_key(pw_store::workspace::REFERENCES));
        let p = s.explorer_search("");
        let _ = app.emit("patch", p);
    }

    // 1. Open PatchWork's own architecture from the explorer's Work Space.
    let path = pw_store::workspace::Workspace::discover(&session.lock().unwrap().roots[0])
        .acf
        .unwrap();
    let patch = session.lock().unwrap().open(&path);
    if let Ok(p) = patch {
        let _ = app.emit("patch", p);
    }
    wait(1200);
    step("01-open", &mut steps);

    // 2. Double-click the top System to enter it.
    if let Some((x, y)) = node_px(&session.lock().unwrap(), "sys.patchwork") {
        click(x, y);
        click(x, y);
        render::push(Input::DoubleClick {
            x: x as f32,
            y: y as f32,
        });
    }
    wait(1000);
    step("02-entered", &mut steps);

    // 3. Click the Surfaces group (PatchWork's level shows its Groups in place of the
    //    Systems they include, ADR 0014); show its Connections in Block Details.
    if let Some((x, y)) = node_px(&session.lock().unwrap(), "grp.surfaces") {
        click(x, y);
    }
    wait(600);
    let p = session
        .lock()
        .unwrap()
        .set_details_tab(pw_ui::details::Tab::Connections);
    let _ = app.emit("patch", p);
    wait(600);
    step("03-connections-tab", &mut steps);

    // 3b. Ctrl-click a second node (as the page forwards it, Ctrl held): one island with
    //     its boundary drawn in the graph; show the Isolation panel.
    if let Some((x, y)) = node_px(&session.lock().unwrap(), "grp.surfaces") {
        let (x, y) = (x as f32, y as f32);
        render::push(Input::Down { x, y, ctrl: true });
        render::push(Input::Up { x, y, ctrl: true });
    }
    wait(700);
    {
        let p = session
            .lock()
            .unwrap()
            .set_left(crate::session::LeftPanel::Isolation);
        let _ = app.emit("patch", p);
    }
    wait(700);
    step("03b-island", &mut steps);

    // 3c. Page overlays over the graph (overlay mode, ADR 0015): a node's context menu from a
    //     right-click and the Warnings dropdown, both drawn by the page above the render lane.
    if let Some((x, y)) = node_px(&session.lock().unwrap(), "grp.model") {
        render::push(Input::Context {
            x: x as f32,
            y: y as f32,
        });
    }
    let _ = window.eval("document.querySelector('[data-toggle=\"problems\"]').click()");
    wait(700);
    step("03c-overlays", &mut steps);
    let _ = window.eval("closeMenu(); closeWarnings();");
    // 3d. The same objects from the lists: a block in the Concept Tree, then a file in the ACF
    //     panel, right-clicked through the page like any row.
    let right_click = |selector: &str| {
        let _ = window.eval(format!(
            "(() => {{ const r = document.querySelector('{selector}').getBoundingClientRect();              document.querySelector('{selector}').dispatchEvent(new MouseEvent('contextmenu',              {{ bubbles: true, cancelable: true, clientX: r.left + 40, clientY: r.top + 8 }})); }})()"
        ));
    };
    right_click(".tree-row");
    wait(700);
    step("03d-tree-menu", &mut steps);
    let _ = window.eval("closeMenu();");
    // Enter from a row, then Back.
    right_click(".tree-row[data-id=\"grp.model\"]");
    wait(700);
    step("03d2-tree-enter-menu", &mut steps);
    let _ = window.eval(
        "[...document.querySelectorAll('.menu-item')].find((m) => m.textContent.trim() === 'Enter').click()",
    );
    wait(900);
    step("03d3-tree-entered", &mut steps);
    {
        let p = session.lock().unwrap().back();
        let _ = app.emit("patch", p);
    }
    wait(700);
    {
        let p = session
            .lock()
            .unwrap()
            .set_left(crate::session::LeftPanel::Concepts);
        let _ = app.emit("patch", p);
    }
    wait(500);
    right_click(".file-row");
    wait(700);
    step("03e-acf-panel-menu", &mut steps);
    let _ = window.eval("closeMenu();");
    {
        let p = session
            .lock()
            .unwrap()
            .set_left(crate::session::LeftPanel::Explorer);
        let _ = app.emit("patch", p);
    }

    // 4. Click on an edge of Desktop & Agents (a point the hit test resolves to the edge, not a node
    //    lying on it): selects a Stitch on that edge.
    let on_edge = {
        let s = session.lock().unwrap();
        s.doc.as_ref().zip(s.camera()).and_then(|(d, cam)| {
            let info = d.canvas.info.as_ref()?;
            let at = |id: &str| info.nodes.iter().position(|n| n.id == id);
            info.links
                .iter()
                .filter(|l| l.from == "grp.surfaces" || l.to == "grp.surfaces")
                .find_map(|l| {
                    let (a, b) = (
                        cam.to_screen(d.canvas.positions()[at(&l.from)?]),
                        cam.to_screen(d.canvas.positions()[at(&l.to)?]),
                    );
                    [0.5f32, 0.4, 0.6, 0.3, 0.7].iter().find_map(|t| {
                        let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                        (s.pick(p).as_deref() == Some(l.pick.as_str()))
                            .then_some((p[0] as i32, p[1] as i32))
                    })
                })
        })
    };
    if let Some((x, y)) = on_edge {
        click(x, y);
    }
    wait(900);
    step("04-stitch", &mut steps);

    // 5. Search the Concept Tree, Full mode.
    {
        let mut s = session.lock().unwrap();
        let mut p = s.set_tree_full(true);
        p.extend(s.tree_search("type:stitch cli"));
        let _ = app.emit("patch", p);
    }
    wait(700);
    step("05-search", &mut steps);
    {
        let mut s = session.lock().unwrap();
        let mut p = s.set_tree_full(false);
        p.extend(s.tree_search(""));
        let _ = app.emit("patch", p);
    }

    // 6. Backspace: Back to the place before the last jump (the selection before the Stitch).
    render::push(Input::Key { code: 0x08 });
    wait(900);
    step("06-back", &mut steps);

    // 7. Runs (ADR 0008): inside PatchWork, the latest run's halos on its Systems, the Errors
    //    tab of the System with the most errors, and the Runs panel.
    {
        let mut s = session.lock().unwrap();
        let mut p = s.enter("sys.patchwork");
        let worst = s.doc.as_ref().zip(s.run.as_ref()).and_then(|(d, r)| {
            d.canvas
                .info
                .iter()
                .flat_map(|i| &i.nodes)
                .filter_map(|n| r.rollup_of(&n.id))
                .filter(|x| x.errors + x.warnings > 0)
                .max_by_key(|x| (x.errors, x.warnings))
                .map(|x| x.system.clone())
        });
        if let Some(id) = worst {
            p.extend(s.select_with(&id, false));
        }
        p.extend(s.set_details_tab(pw_ui::details::Tab::Errors));
        p.extend(s.set_left(crate::session::LeftPanel::Runs));
        let _ = app.emit("patch", p);
    }
    wait(1500);
    step("07-runs", &mut steps);

    // 8. Reviewing a System: what's said about it, its to-dos and specs in Block Details, its tags
    //    and open work on the node; a tag filters the graph and the tree; far out they're dots.
    {
        let mut s = session.lock().unwrap();
        let mut p = s.select_with("sys.ui", false);
        p.extend(s.set_details_tab(pw_ui::details::Tab::Details));
        p.extend(s.set_left(crate::session::LeftPanel::Explorer));
        let _ = app.emit("patch", p);
    }
    wait(1000);
    step("08-review", &mut steps);
    let _ = window.eval(
        "document.getElementById('details').scrollTop = 420; document.getElementById('tree').scrollTop = 0;",
    );
    wait(300);
    step("08a-todos", &mut steps);
    let tag = {
        let s = session.lock().unwrap();
        s.doc.as_ref().and_then(|d| {
            let reg = &s.loaded.registry;
            pw_core::present::Presenter::new(reg, &d.acf)
                .tags()
                .into_iter()
                .find(|(t, n)| t.role.is_some() && *n > 0)
                .map(|(t, _)| t.id)
        })
    };
    if let Some(tag) = &tag {
        let p = session.lock().unwrap().tag_filter(tag);
        let _ = app.emit("patch", p);
    }
    wait(800);
    step("08b-tag-filter", &mut steps);
    if let Some(tag) = &tag {
        let p = session.lock().unwrap().tag_filter(tag);
        let _ = app.emit("patch", p);
    }
    let r = session.lock().unwrap().region;
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    render::push(Input::Wheel {
        x,
        y,
        notches: -5.0,
    });
    wait(800);
    step("08c-near", &mut steps);
    render::push(Input::Wheel {
        x,
        y,
        notches: -7.0,
    });
    wait(800);
    step("08c-far", &mut steps);

    let _ = std::fs::write(
        out.join("report.json"),
        serde_json::to_string_pretty(&json!({ "steps": steps })).unwrap(),
    );
    crate::render::STOP.store(true, std::sync::atomic::Ordering::Relaxed);
    wait(100);
    app.exit(0);
}

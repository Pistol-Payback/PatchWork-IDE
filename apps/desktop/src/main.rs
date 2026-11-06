//! PatchWork desktop: Nif Kit's Block Tree workspace with an ACF where Nif Kit has a NIF.
//!
//! Native Rust first (ADR 0004): the session (`session.rs`) owns all state and produces every
//! HTML fragment through `pw-ui`; the render window is drawn with wgpu on the main window under
//! the transparent page (overlay mode, ADR 0015: `render.rs`). `dist/glue.js` only swaps
//! fragments and forwards clicks and render-lane input.
//!
//! Usage: `patchwork-desktop [folder | patchwork.workspace.json | file.acf]` — opens the Work
//! Space (ADR 0007) defined at or above the folder (default: the current directory; without a
//! definition the folder is one primary root); an `.acf` argument also opens that file. `PW_DESKTOP_SELFTEST=<dir>` runs a scripted
//! walkthrough with screenshots and a `report.json`, then exits.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod render;
mod scripts;
mod session;
mod settings;
mod transfer;
mod watch;
#[cfg(windows)]
mod win;

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use pw_store::workspace::Workspace;
use pw_ui::details::Tab;
use pw_ui::Patch;
use session::{LeftPanel, MainTab, Session};
use tauri::{Emitter, Manager, State};

struct App {
    session: Arc<Mutex<Session>>,
    scale: Mutex<f64>,
    /// This window's top-level handle and its tab strip in CSS px (published so other windows
    /// can drop tabs on it).
    main_hwnd: Mutex<isize>,
    rail: Arc<Mutex<[f64; 4]>>,
}

type Cmd<'a> = State<'a, App>;
type Out = Result<Patch, String>;

fn with<R>(app: &App, f: impl FnOnce(&mut Session) -> R) -> R {
    f(&mut app.session.lock().unwrap())
}

#[tauri::command]
fn ui_init(app: Cmd) -> Out {
    // A (re)loaded page has no editors: code tabs start closed. A window started by a tab
    // tear-out adopts its ticket now that the page can show it.
    Ok(with(&app, |s| {
        s.code_tabs.clear();
        s.active_code = None;
        let mut p = s.patch_all();
        p.extend(s.patch_console_all());
        if let Some(t) = s.incoming.take() {
            p.extend(s.adopt_transfer(&t));
        }
        p
    }))
}

/// A document tab was dropped outside the window: open it in a new PatchWork window at the
/// drop point (`x`, `y`: screen px). `path`: a code tab, or `None` for the render window's ACF;
/// `draft`: the tab's unsaved text.
#[tauri::command]
fn tear_out(app: Cmd, path: Option<PathBuf>, draft: Option<String>, x: i32, y: i32) -> Out {
    // Where it was dropped: another PatchWork window's tab strip, that window or this one
    // (nothing happens), or anywhere else (a new window there).
    #[cfg(windows)]
    let (at, route) = {
        let (cursor, under) = win::cursor_root();
        let own = *app.main_hwnd.lock().unwrap();
        let root = with(&app, |s| s.roots.first().map(|r| pw_run::plain(r)));
        let live: Vec<transfer::WindowRecord> = root
            .map(|r| transfer::records(&r))
            .unwrap_or_default()
            .into_iter()
            .filter(|w| w.pid != std::process::id() && win::alive(w.hwnd as isize))
            .collect();
        (
            cursor,
            transfer::route_at(cursor, under as i64, own as i64, &live),
        )
    };
    #[cfg(not(windows))]
    let (at, route) = ((x, y), transfer::Route::NewWindow);
    let _ = (x, y);
    let to = match route {
        transfer::Route::Cancel => return Ok(Patch::new()),
        transfer::Route::Window(pid) => Some(pid),
        transfer::Route::NewWindow => None,
    };
    let (ticket, ws) = with(&app, |s| {
        s.tear_out(path.as_deref(), draft, to)
            .map(|t| (t, s.ws.clone()))
    })?;
    if to.is_some() {
        // The other window adopts it from its inbox; this one closes the tab on acknowledgement.
        return Ok(with(&app, |s| {
            let mut p = Patch::new();
            p.insert("status", s.status_html());
            p
        }));
    }
    match transfer::spawn(&ws, Some(&ticket), Some(at)) {
        Ok(()) => Ok(with(&app, |s| {
            let mut p = Patch::new();
            p.insert("status", s.status_html());
            p
        })),
        Err(e) => Ok(with(&app, |s| s.cancel_transfer(&ticket, e))),
    }
}

/// The tab strip's rectangle in CSS px (published for drops from other windows).
#[tauri::command]
fn rail_region(app: Cmd, x: f64, y: f64, w: f64, h: f64) {
    *app.rail.lock().unwrap() = [x, y, w, h];
}

#[tauri::command]
fn reorder_tab(app: Cmd, from: PathBuf, to: Option<PathBuf>) -> Out {
    Ok(with(&app, |s| s.reorder_tab(&from, to.as_deref())))
}

/// Another PatchWork window on the same Work Space (Nif Kit's File > New Window).
#[tauri::command]
fn new_window(app: Cmd) -> Out {
    let ws = with(&app, |s| s.ws.clone());
    transfer::spawn(&ws, None, None)?;
    Ok(Patch::new())
}

/// Open the Work Space at `path` (a definition, or a folder): a fresh window on it replaces
/// this one, as an IDE opens another solution. Refused while a code tab has unsaved changes.
#[tauri::command]
fn set_default_view(app: Cmd, pattern: String, view: Option<String>) -> Out {
    Ok(with(&app, |s| {
        s.set_default_view(&pattern, view.as_deref())
    }))
}

#[tauri::command]
fn plugin_move(app: Cmd, id: String, delta: i32) -> Out {
    Ok(with(&app, |s| s.move_plugin(&id, delta)))
}

#[tauri::command]
fn console_run(app: Cmd, line: String) -> Out {
    Ok(with(&app, |s| s.console_run(&line)))
}

#[tauri::command]
fn bottom_tab(app: Cmd, tab: String) -> Out {
    Ok(with(&app, |s| s.set_bottom(&tab)))
}

#[tauri::command]
fn switch_workspace(app: Cmd, handle: tauri::AppHandle, path: PathBuf) -> Out {
    if let Some(f) = with(&app, |s| s.unsaved().map(Path::to_path_buf)) {
        return Err(format!(
            "{} has unsaved changes: save or close it first",
            f.display()
        ));
    }
    if !opens(&path) {
        return Err(format!("{} does not exist", path.display()));
    }
    transfer::spawn(&open_workspace(&path), None, None)?;
    handle.exit(0);
    Ok(Patch::new())
}

/// Choose a Work Space definition with the system's file dialog, then open it.
#[tauri::command]
fn open_workspace_dialog(app: Cmd, handle: tauri::AppHandle) -> Out {
    let start = with(&app, |s| s.ws.file.clone()).and_then(|f| f.parent().map(Path::to_path_buf));
    let mut dialog = rfd::FileDialog::new()
        .set_title("Open Work Space")
        .add_filter("PatchWork Work Space", &["json"])
        .add_filter("Retired Work Space ACF", &["acf"]);
    if let Some(dir) = start {
        dialog = dialog.set_directory(dir);
    }
    match dialog.pick_file() {
        Some(path) => switch_workspace(app, handle, path),
        None => Ok(Patch::new()),
    }
}

/// Restart on the same Work Space (plugin folders changed).
#[tauri::command]
fn restart(app: Cmd, handle: tauri::AppHandle) -> Out {
    let target = with(&app, |s| {
        s.ws.file
            .clone()
            .or_else(|| s.ws.primary().next().map(|r| r.path.clone()))
    })
    .ok_or("the Work Space has no folder")?;
    switch_workspace(app, handle, target)
}

#[tauri::command]
fn plugin_dir_add(app: Cmd) -> Out {
    let Some(dir) = rfd::FileDialog::new()
        .set_title("Add a plugin folder")
        .pick_folder()
    else {
        return Ok(Patch::new());
    };
    Ok(with(&app, |s| {
        s.set_plugin_dirs(|d| {
            if !d.contains(&dir) {
                d.push(dir);
            }
        })
    }))
}

#[tauri::command]
fn plugin_dir_remove(app: Cmd, index: usize) -> Out {
    Ok(with(&app, |s| {
        s.set_plugin_dirs(|d| {
            if index < d.len() {
                d.remove(index);
            }
        })
    }))
}

#[tauri::command]
fn plugin_dirs_discover(app: Cmd) -> Out {
    Ok(with(&app, |s| s.set_plugin_dirs(Vec::clear)))
}

#[tauri::command]
fn refresh(app: Cmd) -> Out {
    Ok(with(&app, |s| s.refresh()))
}

/// `ctrl`: Ctrl/Cmd-click toggles the block in the multi-selection (Nif Kit selection).
#[tauri::command]
fn select_block(app: Cmd, id: String, ctrl: Option<bool>) -> Out {
    Ok(with(&app, |s| s.select_with(&id, ctrl.unwrap_or(false))))
}

#[tauri::command]
fn iso_mode(app: Cmd, mode: String) -> Out {
    let mode = pw_isolate::Mode::parse(&mode).ok_or("unknown isolation mode")?;
    Ok(with(&app, |s| s.set_iso_mode(mode)))
}

#[tauri::command]
fn iso_policy(app: Cmd, stitch: String, policy: String) -> Out {
    with(&app, |s| s.set_policy(&stitch, &policy))
}

#[tauri::command]
fn scene_explode(app: Cmd, id: String) -> Out {
    Ok(with(&app, |s| s.explode(&id)))
}

#[tauri::command]
fn scene_collapse(app: Cmd, id: String) -> Out {
    Ok(with(&app, |s| s.collapse(&id)))
}

#[tauri::command]
fn load_session(app: Cmd, id: Option<String>) -> Out {
    Ok(with(&app, |s| s.load_session(id.as_deref())))
}

#[tauri::command]
fn save_session(app: Cmd) -> Out {
    Ok(with(&app, |s| s.save_session_patch()))
}

#[tauri::command]
fn toggle_row(app: Cmd, key: String) -> Out {
    Ok(with(&app, |s| s.toggle_row(&key)))
}

#[tauri::command]
fn tree_search(app: Cmd, query: String) -> Out {
    Ok(with(&app, |s| s.tree_search(&query)))
}

/// Right-click on the page: `target` names what (`{"function": id, "key": …}`); the menu comes
/// back as an `@menu` patch at the pointer.
#[tauri::command]
fn context_menu(app: Cmd, target: serde_json::Value, x: f32, y: f32) -> Out {
    if ["script", "category", "scripts"]
        .iter()
        .any(|k| target.get(k).is_some())
    {
        return Ok(with(&app, |s| {
            session::Session::menu_patch(&s.script_menu(&target), x, y, "page")
        }));
    }
    let Some(t) = session::MenuTarget::parse(&target) else {
        return Ok(Patch::new());
    };
    Ok(with(&app, |s| {
        let menu = s.context_menu(&t, session::MenuPlace::Panel);
        session::Session::menu_patch(&menu, x, y, "page")
    }))
}

/// Dismiss a Warnings group (`@all`, `@reports`, or a group key) until its content changes.
#[tauri::command]
fn ready_note(app: Cmd, query: String) -> Out {
    Ok(with(&app, |s| s.set_ready_note(query)))
}

#[tauri::command]
fn ready_send(app: Cmd) -> Out {
    Ok(with(&app, |s| s.ready_send()))
}

#[tauri::command]
fn dismiss_warnings(app: Cmd, group: String) -> Out {
    Ok(with(&app, |s| s.dismiss_warnings(&group)))
}

#[tauri::command]
fn show_block(app: Cmd, id: String, tab: String) -> Out {
    let tab = Tab::parse(&tab).ok_or("unknown tab")?;
    Ok(with(&app, |s| s.show_block(&id, tab)))
}

#[tauri::command]
fn run_action(app: Cmd, function: String, args: serde_json::Value) -> Out {
    Ok(with(&app, |s| s.run_action(&function, args)))
}

#[tauri::command]
fn block_callers(app: Cmd, id: String, block: bool) -> Out {
    Ok(with(&app, |s| s.block_callers(&id, block)))
}

/// Input over the render lane, forwarded by the page (overlay mode, ADR 0015): queued for the
/// render thread, which applies it and draws.
#[tauri::command]
fn render_input(input: render::Input) {
    render::push(input);
}

#[tauri::command]
fn details_toggle(app: Cmd, key: String) -> Out {
    Ok(with(&app, |s| s.toggle_link(&key)))
}

#[tauri::command]
fn details_filter(app: Cmd, key: String, query: String) -> Out {
    Ok(with(&app, |s| s.filter_links(&key, &query)))
}

#[tauri::command]
fn tag_filter(app: Cmd, id: String) -> Out {
    Ok(with(&app, |s| s.tag_filter(&id)))
}

#[tauri::command]
fn open_ref(app: Cmd, selector: String) -> Out {
    Ok(with(&app, |s| s.open_ref(&selector)))
}

#[tauri::command]
fn tree_mode(app: Cmd, full: bool) -> Out {
    Ok(with(&app, |s| s.set_tree_full(full)))
}

#[tauri::command]
fn details_tab(app: Cmd, tab: String) -> Out {
    let tab = Tab::parse(&tab).ok_or("unknown tab")?;
    Ok(with(&app, |s| s.set_details_tab(tab)))
}

#[tauri::command]
fn set_focus(app: Cmd, id: Option<String>) -> Out {
    Ok(with(&app, |s| s.set_focus(id)))
}

/// Enter a block, as double-clicking its node does (a file reference opens its file).
#[tauri::command]
fn enter_block(app: Cmd, id: String) -> Out {
    Ok(with(&app, |s| s.enter(&id)))
}

/// Back: the place (level and selection) before the last jump.
#[tauri::command]
fn go_back(app: Cmd) -> Out {
    Ok(with(&app, |s| s.back()))
}

#[tauri::command]
fn view_tool(app: Cmd, id: String) -> Out {
    Ok(with(&app, |s| s.view_tool(&id)))
}

#[tauri::command]
fn jump_to(app: Cmd, id: String) -> Out {
    Ok(with(&app, |s| s.jump_to(&id)))
}

#[tauri::command]
fn drawer_row(app: Cmd, id: String) -> Out {
    Ok(with(&app, |s| s.drawer_row(&id)))
}

#[tauri::command]
fn drawer_search(app: Cmd, query: String) -> Out {
    Ok(with(&app, |s| s.drawer_search(&query)))
}

#[tauri::command]
fn drawer_close(app: Cmd) -> Out {
    Ok(with(&app, |s| s.drawer_close()))
}

#[tauri::command]
fn fit_view(app: Cmd) -> Out {
    with(&app, |s| s.fit());
    Ok(Patch::new())
}

#[tauri::command]
fn set_profile(app: Cmd, id: String) -> Out {
    Ok(with(&app, |s| s.set_profile(&id)))
}

#[tauri::command]
fn explorer_search(app: Cmd, query: String) -> Out {
    Ok(with(&app, |s| s.explorer_search(&query)))
}

#[tauri::command]
fn toggle_dir(app: Cmd, path: PathBuf) -> Out {
    Ok(with(&app, |s| s.toggle_dir(&path)))
}

#[tauri::command]
fn open_path(app: Cmd, path: PathBuf) -> Out {
    Ok(with(&app, |s| s.open_path(&path)))
}

#[tauri::command]
fn search_files(app: Cmd, query: String) -> Out {
    Ok(with(&app, |s| s.search(&query)))
}

#[tauri::command]
fn left_panel(app: Cmd, panel: String) -> Out {
    let p = match panel.as_str() {
        "explorer" => LeftPanel::Explorer,
        "concepts" => LeftPanel::Concepts,
        "types" => LeftPanel::Types,
        "profiles" => LeftPanel::Profiles,
        "isolation" => LeftPanel::Isolation,
        "runs" => LeftPanel::Runs,
        _ => return Err("unknown panel".into()),
    };
    Ok(with(&app, |s| s.set_left(p)))
}

#[tauri::command]
fn main_tab(app: Cmd, tab: String) -> Out {
    let t = match tab.as_str() {
        "workspace" => MainTab::Workspace,
        "scripts" => MainTab::Scripts,
        "plugins" => MainTab::Plugins,
        "settings" => MainTab::Settings,
        _ => return Err("unknown tab".into()),
    };
    Ok(with(&app, |s| s.set_tab(t)))
}

#[tauri::command]
fn run_toggle_suite(app: Cmd, suite: String) -> Out {
    let s = pw_run::Suite::parse(&suite).ok_or("unknown suite")?;
    Ok(with(&app, |x| x.toggle_suite(s)))
}

/// Start a run in the background; progress and the result arrive as `patch` events.
#[tauri::command]
fn start_run(app: Cmd, handle: tauri::AppHandle) -> Out {
    spawn_run(&app, handle, None)
}

/// Save the Isolation panel's session (selection, mode, suites, policies), then run it in the
/// background: its suites inside its islands (ADR 0010).
#[tauri::command]
fn run_session(app: Cmd, handle: tauri::AppHandle) -> Out {
    let id = with(&app, |s| {
        if s.running {
            return Ok(None);
        }
        s.save_session().map(Some)
    });
    match id {
        Ok(Some(id)) => spawn_run(&app, handle, Some(id)),
        Ok(None) => Ok(Patch::new()),
        Err(e) => Ok(with(&app, |s| {
            s.last_error = Some(e);
            s.patch_all()
        })),
    }
}

/// A run (`session`: `None`) or a session run, on a background thread.
fn spawn_run(app: &App, handle: tauri::AppHandle, session_id: Option<String>) -> Out {
    let session = app.session.clone();
    let (opts, ws) = {
        let mut s = session.lock().unwrap();
        if s.running {
            return Ok(Patch::new());
        }
        let Some(opts) = s.run_options() else {
            return Err("no primary root to run in".into());
        };
        s.running = true;
        s.work.insert("run".into(), "Running suites".into());
        s.run_log = vec![match &session_id {
            Some(id) => format!("starting session {id}"),
            None => format!(
                "starting: {}",
                opts.suites
                    .iter()
                    .map(|x| x.name())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }];
        (opts, s.ws.clone())
    };
    std::thread::spawn(move || {
        let mut progress = |line: &str| {
            let p = {
                let mut s = session.lock().unwrap();
                s.run_log.push(line.to_owned());
                s.patch_run_progress()
            };
            let _ = handle.emit("patch", p);
        };
        let result = match &session_id {
            Some(id) => pw_run::run_session(&opts, &ws, id, &mut progress),
            None => pw_run::run(&opts, &ws, &mut progress),
        };
        let p = {
            let mut s = session.lock().unwrap();
            s.running = false;
            s.work.remove("run");
            match result {
                Ok(run) => {
                    s.notice = Some(format!(
                        "Run {} finished: {} findings",
                        run.id,
                        run.findings.len()
                    ));
                    s.set_run(Some(run));
                }
                Err(e) => s.last_error = Some(format!("run failed: {e}")),
            }
            s.patch_all()
        };
        let _ = handle.emit("patch", p);
    });
    Ok(with(app, |s| {
        let mut p = s.patch_run_progress();
        p.insert("left", s.left_body());
        p.extend(s.patch_activity());
        p
    }))
}

#[tauri::command]
fn open_location(app: Cmd, path: PathBuf, line: Option<u32>) -> Out {
    Ok(with(&app, |s| s.open_location(&path, line)))
}

#[tauri::command]
fn activate_tab(app: Cmd, path: Option<PathBuf>) -> Out {
    Ok(with(&app, |s| s.activate_tab(path.as_deref())))
}

#[tauri::command]
fn close_tab(app: Cmd, path: PathBuf) -> Out {
    Ok(with(&app, |s| s.close_tab(&path)))
}

#[tauri::command]
fn editor_dirty(app: Cmd, path: PathBuf, dirty: bool) -> Out {
    Ok(with(&app, |s| s.editor_dirty(&path, dirty)))
}

#[tauri::command]
fn save_file(app: Cmd, path: PathBuf, source: String) -> Out {
    Ok(with(&app, |s| s.save_file(&path, &source)))
}

/// The render lane's rectangle in CSS px (zero size when it is not shown): the graph is drawn
/// there on the window surface, under the transparent page. `dpr`: the page's device pixel
/// ratio, the same factor its forwarded input uses (it includes page zoom; the window's scale
/// factor does not).
#[tauri::command]
fn region(app: Cmd, x: f64, y: f64, w: f64, h: f64, dpr: Option<f64>) {
    let f = dpr.unwrap_or_else(|| *app.scale.lock().unwrap());
    let (px, py, pw, ph) = (
        (x * f).round() as i32,
        (y * f).round() as i32,
        (w * f).round() as i32,
        (h * f).round() as i32,
    );
    with(&app, |s| {
        s.region = [0.0, 0.0, pw.max(0) as f32, ph.max(0) as f32];
        s.region_at = [px.max(0) as f32, py.max(0) as f32];
        let lane = [s.region_at[0], s.region_at[1], s.region[2], s.region[3]];
        s.push_view(session::ViewSlot::Graph, pw_render::Push::Resize { lane });
    });
}

/// The user's Allow / Deny on a plugin's native code, from the Warnings dropdown or Settings →
/// Plugins (ADR 0017).
#[tauri::command]
fn admit_plugin(app: Cmd, plugin: String, allow: bool) -> Out {
    Ok(with(&app, |s| s.decide_plugin(&plugin, allow)))
}

// Settings, Plugins and Scripts pages (`settings.rs`). Inputs arrive as `query` (the glue's
// `data-input-cmd`).

#[tauri::command]
fn settings_section(app: Cmd, section: String) -> Out {
    Ok(with(&app, |s| s.set_settings_section(&section)))
}

#[tauri::command]
fn pref_set(app: Cmd, key: String, value: serde_json::Value) -> Out {
    Ok(with(&app, |s| s.pref_set(&key, &value)))
}

#[tauri::command]
fn pref_input(app: Cmd, key: String, query: String) -> Out {
    Ok(with(&app, |s| {
        s.pref_set(&key, &serde_json::Value::String(query))
    }))
}

#[tauri::command]
fn recent_forget(app: Cmd, path: PathBuf) -> Out {
    Ok(with(&app, |s| s.forget_recent(&path)))
}

#[tauri::command]
fn plugin_place(app: Cmd, id: String, to: usize) -> Out {
    Ok(with(&app, |s| s.place_plugin(&id, to)))
}

#[tauri::command]
fn default_view_choose(app: Cmd, pattern: String, query: String) -> Out {
    Ok(with(&app, |s| {
        s.set_default_view(&pattern, Some(query.as_str()).filter(|v| !v.is_empty()))
    }))
}

#[tauri::command]
fn consent_review(app: Cmd, plugin: Option<String>) -> Out {
    Ok(with(&app, |s| s.consent_review(plugin.as_deref())))
}

// The Scripts tab (`scripts.rs`): PatchScript scripts, their configuration, runs and saved
// copies. Inputs arrive as `query` (the glue's `data-input-cmd`).

#[tauri::command]
fn script_select(app: Cmd, reference: String) -> Out {
    Ok(with(&app, |s| s.script_select(&reference)))
}

#[tauri::command]
fn script_view(app: Cmd, reference: String) -> Out {
    Ok(with(&app, |s| s.script_view(&reference)))
}

#[tauri::command]
fn script_pane(app: Cmd, pane: String) -> Out {
    Ok(with(&app, |s| s.script_pane(&pane)))
}

#[tauri::command]
fn script_part(app: Cmd, part: String) -> Out {
    Ok(with(&app, |s| s.script_part(&part)))
}

#[tauri::command]
fn script_close(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_close()))
}

#[tauri::command]
fn script_query(app: Cmd, query: String) -> Out {
    Ok(with(&app, |s| s.script_query(&query)))
}

#[tauri::command]
fn script_filters_toggle(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_filters_toggle()))
}

/// Toggle a plugin (`plugin`) or block-type (`type`) filter; neither clears them.
#[tauri::command]
fn script_filter(app: Cmd, plugin: Option<String>, r#type: Option<String>) -> Out {
    Ok(with(&app, |s| {
        s.script_filter(plugin.as_deref(), r#type.as_deref())
    }))
}

#[tauri::command]
fn script_arg(
    app: Cmd,
    name: String,
    query: String,
    index: Option<usize>,
    field: Option<String>,
) -> Out {
    Ok(with(&app, |s| {
        s.script_arg(&name, &query, index, field.as_deref())
    }))
}

#[tauri::command]
fn script_arg_toggle(app: Cmd, name: String, index: Option<usize>, field: Option<String>) -> Out {
    Ok(with(&app, |s| {
        s.script_arg_toggle(&name, index, field.as_deref())
    }))
}

#[tauri::command]
fn script_arg_bit(app: Cmd, name: String, bit: u32) -> Out {
    Ok(with(&app, |s| s.script_arg_bit(&name, bit)))
}

#[tauri::command]
fn script_list(app: Cmd, name: String, op: String, index: Option<usize>) -> Out {
    Ok(with(&app, |s| s.script_list(&name, &op, index)))
}

#[tauri::command]
fn script_reset(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_reset()))
}

#[tauri::command]
fn script_validate(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_validate()))
}

/// Starts a run the session captured, off the UI thread: progress at most four times a second,
/// and its result through the session when it ends.
fn start_script(app: &App, handle: tauri::AppHandle, job: Option<scripts::ScriptJob>) {
    let Some(job) = job else { return };
    let session = app.session.clone();
    std::thread::spawn(move || {
        let last = Mutex::new(std::time::Instant::now());
        let done = job.run(&|progress| {
            let mut at = last.lock().unwrap_or_else(|e| e.into_inner());
            if at.elapsed() < std::time::Duration::from_millis(250) {
                return;
            }
            *at = std::time::Instant::now();
            let p = session.lock().unwrap().script_progress(progress);
            let _ = handle.emit("patch", p);
        });
        let p = session.lock().unwrap().script_finished(done);
        let _ = handle.emit("patch", p);
    });
}

#[tauri::command]
fn script_run(app: Cmd, handle: tauri::AppHandle) -> Out {
    let (p, job) = with(&app, |s| (s.script_run(), s.script_request.take()));
    start_script(&app, handle, job);
    Ok(p)
}

#[tauri::command]
fn script_run_block(app: Cmd, handle: tauri::AppHandle, reference: String, block: String) -> Out {
    let (p, job) = with(&app, |s| {
        (
            s.script_run_block(&reference, &block),
            s.script_request.take(),
        )
    });
    start_script(&app, handle, job);
    Ok(p)
}

#[tauri::command]
fn script_transfer(app: Cmd, reference: String, from: Option<String>, category: String) -> Out {
    Ok(with(&app, |s| {
        s.script_transfer(&reference, from.as_deref(), &category)
    }))
}

#[tauri::command]
fn script_clip(app: Cmd, reference: String, from: Option<String>) -> Out {
    Ok(with(&app, |s| s.script_clip(&reference, from.as_deref())))
}

#[tauri::command]
fn script_paste(app: Cmd, category: String) -> Out {
    Ok(with(&app, |s| s.script_paste(&category)))
}

#[tauri::command]
fn script_cancel(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_cancel()))
}

#[tauri::command]
fn script_allow(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_allow()))
}

#[tauri::command]
fn script_open(app: Cmd, reference: String) -> Out {
    Ok(with(&app, |s| s.script_open(&reference)))
}

#[tauri::command]
fn script_apply(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_apply()))
}

#[tauri::command]
fn script_discard(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_discard()))
}

#[tauri::command]
fn script_undo(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_undo()))
}

#[tauri::command]
fn script_new(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_new()))
}

#[tauri::command]
fn script_edit_copy(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_edit_copy()))
}

/// Import a `.pws` or `.form.html` into the chosen saved copy's editor.
#[tauri::command]
fn script_import(app: Cmd) -> Out {
    let Some(file) = rfd::FileDialog::new()
        .set_title("Import a script or its form")
        .add_filter("PatchScript", &["pws", "html"])
        .pick_file()
    else {
        return Ok(Patch::new());
    };
    Ok(with(&app, |s| s.script_import(&file)))
}

/// Export the chosen script (and its form beside it).
#[tauri::command]
fn script_export(app: Cmd) -> Out {
    let Some(file) = rfd::FileDialog::new()
        .set_title("Export the script")
        .add_filter("PatchScript", &["pws"])
        .save_file()
    else {
        return Ok(Patch::new());
    };
    Ok(with(&app, |s| s.script_export(&file)))
}

#[tauri::command]
fn script_name_start(app: Cmd, rename: Option<String>) -> Out {
    Ok(with(&app, |s| s.script_name_start(rename.as_deref())))
}

#[tauri::command]
fn script_draft(app: Cmd, query: String) -> Out {
    Ok(with(&app, |s| s.script_draft(&query)))
}

#[tauri::command]
fn script_name_apply(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_name_apply()))
}

#[tauri::command]
fn script_name_cancel(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_name_cancel()))
}

#[tauri::command]
fn script_category_delete(app: Cmd, id: String) -> Out {
    Ok(with(&app, |s| s.script_category_delete(&id)))
}

#[tauri::command]
fn script_category_move(app: Cmd, id: String, delta: i64) -> Out {
    Ok(with(&app, |s| s.script_category_move(&id, delta)))
}

#[tauri::command]
fn script_category_toggle(app: Cmd, id: String) -> Out {
    Ok(with(&app, |s| s.script_category_toggle(&id)))
}

#[tauri::command]
fn script_membership(app: Cmd, reference: String, category: String, member: bool) -> Out {
    Ok(with(&app, |s| {
        s.script_membership(&reference, &category, member)
    }))
}

#[tauri::command]
fn script_seed(app: Cmd) -> Out {
    Ok(with(&app, |s| s.script_seed()))
}

/// The autosave interval passed: the dirty code tabs, whose drafts the glue sends back.
#[tauri::command]
fn autosave_due(app: Cmd) -> Out {
    Ok(with(&app, |s| s.autosave_due()))
}

#[tauri::command]
fn autosave_write(app: Cmd, path: PathBuf, source: String) -> Out {
    Ok(with(&app, |s| s.autosave_write(&path, &source)))
}

/// Open a file in one of the views registered for its type (the rail's "Open with").
#[tauri::command]
fn open_with(app: Cmd, path: PathBuf, view: String) -> Out {
    Ok(with(&app, |s| s.open_with(&path, &view)))
}

/// The nearest folder at or above `dir` holding a Work Space definition, else `dir`.
fn workspace_dir(dir: &Path) -> PathBuf {
    dir.ancestors()
        .find(|d| pw_store::workspace::definition_in(d).is_some())
        .unwrap_or(dir)
        .to_path_buf()
}

/// Window arguments besides the Work Space and file: `--transfer <ticket>` (adopt a torn-out
/// tab) and `--at x,y` (open at a screen position).
#[derive(Default)]
struct WindowArgs {
    transfer: Option<PathBuf>,
    at: Option<(i32, i32)>,
}

/// Whether `p` opens a Work Space: it exists, or it names a definition (say a retired
/// `patchwork.workspace.acf` that was migrated) in a folder that still has one.
fn opens(p: &Path) -> bool {
    p.exists()
        || pw_store::workspace::is_definition(p)
            && p.parent()
                .is_some_and(|d| pw_store::workspace::definition_in(d).is_some())
}

/// The Work Space a definition file names, or the one at or above a folder. A file with a
/// definition's name opens that folder's definition: the config file wins over the retired ACF
/// (ADR 0018 amendment 1), so preferences and recent lists naming the ACF keep working.
fn open_workspace(p: &Path) -> Workspace {
    if p.is_dir() {
        return Workspace::discover(&workspace_dir(p));
    }
    if pw_store::workspace::is_definition(p) {
        if let Some(dir) = p.parent().filter(|d| d.is_dir()) {
            return Workspace::discover(dir);
        }
    }
    Workspace::load(p).unwrap_or_else(|e| {
        let mut w = Workspace::implicit(p.parent().unwrap_or(Path::new(".")));
        w.problems.push(e);
        w
    })
}

fn parse_args() -> (Workspace, Option<PathBuf>, WindowArgs) {
    let mut ws = None;
    let mut open = None;
    let mut win = WindowArgs::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--transfer" => {
                win.transfer = args.next().map(PathBuf::from);
                continue;
            }
            "--at" => {
                win.at = args.next().as_deref().and_then(transfer::parse_at);
                continue;
            }
            _ => {}
        }
        let p = PathBuf::from(&a);
        let p = p.canonicalize().unwrap_or(p);
        if p.is_dir() || pw_store::workspace::is_definition(&p) {
            ws.get_or_insert_with(|| open_workspace(&p));
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("acf")) {
            if let Some(parent) = p.parent() {
                ws.get_or_insert_with(|| Workspace::discover(&workspace_dir(parent)));
            }
            open.get_or_insert(p);
        }
    }
    // Without one named, the Work Space the preferences remember (like an IDE's last
    // solution), else the folder it was started in.
    let ws = ws.unwrap_or_else(
        || match pw_store::prefs::load().workspace.filter(|p| opens(p)) {
            Some(p) => open_workspace(&p),
            None => {
                let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                Workspace::discover(&workspace_dir(&cwd))
            }
        },
    );
    (ws, open, win)
}

fn main() {
    let (ws, open, win) = parse_args();
    // Remember it (the copy's own preferences): the next start opens it again.
    if let Some(target) = ws
        .file
        .clone()
        .or_else(|| ws.primary().next().map(|r| r.path.clone()))
    {
        let mut prefs = pw_store::prefs::load();
        prefs.opened(&target);
        if let Err(e) = pw_store::prefs::save(&prefs) {
            eprintln!("preferences: {e}");
        }
    }
    // The desktop acts for the person (ADR 0022): their saves are influences, theirs to apply.
    pw_host::influence::set_caller(&pw_store::prefs::load().person());
    // Jobs this desktop starts present its token: their caller is established, not declared.
    if let Err(e) = pw_host::influence::issue_token() {
        eprintln!("[influence] no caller token for jobs (they run as declared): {e}");
    }
    let mut session = Session::new(ws);
    session.validate_environment();
    // F1: an opened ACF is drawn at once and its code mapped by the watcher.
    session.map_in_background = true;
    session.incoming = win.transfer;
    if let Some(p) = &open {
        if let Err(e) = session.open(p) {
            session.last_error = Some(e);
        }
    }
    let session = Arc::new(Mutex::new(session));
    let rail = Arc::new(Mutex::new([0.0f64; 4]));

    tauri::Builder::default()
        .manage(App {
            session: session.clone(),
            scale: Mutex::new(1.0),
            main_hwnd: Mutex::new(0),
            rail: rail.clone(),
        })
        .invoke_handler(tauri::generate_handler![
            ui_init,
            set_default_view,
            plugin_move,
            console_run,
            bottom_tab,
            switch_workspace,
            open_workspace_dialog,
            restart,
            plugin_dir_add,
            plugin_dir_remove,
            plugin_dirs_discover,
            run_action,
            refresh,
            select_block,
            iso_mode,
            tear_out,
            rail_region,
            reorder_tab,
            new_window,
            iso_policy,
            scene_explode,
            scene_collapse,
            load_session,
            save_session,
            run_session,
            toggle_row,
            tree_search,
            view_tool,
            jump_to,
            drawer_row,
            drawer_search,
            drawer_close,
            tag_filter,
            open_ref,
            details_toggle,
            details_filter,
            context_menu,
            enter_block,
            dismiss_warnings,
            ready_note,
            ready_send,
            show_block,
            block_callers,
            render_input,
            tree_mode,
            details_tab,
            set_focus,
            go_back,
            open_with,
            admit_plugin,
            settings_section,
            pref_set,
            pref_input,
            recent_forget,
            plugin_place,
            default_view_choose,
            consent_review,
            script_select,
            script_view,
            script_pane,
            script_part,
            script_close,
            script_query,
            script_filters_toggle,
            script_filter,
            script_arg,
            script_arg_toggle,
            script_arg_bit,
            script_list,
            script_reset,
            script_validate,
            script_run,
            script_run_block,
            script_transfer,
            script_clip,
            script_paste,
            script_cancel,
            script_allow,
            script_open,
            script_apply,
            script_discard,
            script_undo,
            script_new,
            script_edit_copy,
            script_import,
            script_export,
            script_name_start,
            script_draft,
            script_name_apply,
            script_name_cancel,
            script_category_delete,
            script_category_move,
            script_category_toggle,
            script_membership,
            script_seed,
            autosave_due,
            autosave_write,
            fit_view,
            set_profile,
            search_files,
            explorer_search,
            toggle_dir,
            open_path,
            left_panel,
            main_tab,
            run_toggle_suite,
            start_run,
            open_location,
            activate_tab,
            close_tab,
            editor_dirty,
            save_file,
            region
        ])
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                *window.state::<App>().scale.lock().unwrap() = *scale_factor;
            }
            // The wgpu surface covers the whole window (overlay mode).
            tauri::WindowEvent::Resized(size) => {
                window.state::<App>().session.lock().unwrap().surface =
                    (size.width.max(1), size.height.max(1));
            }
            tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed => {
                render::STOP.store(true, Ordering::Relaxed);
                let root = window
                    .state::<App>()
                    .session
                    .lock()
                    .ok()
                    .and_then(|s| s.roots.first().map(|r| pw_run::plain(r)));
                if let Some(root) = root {
                    transfer::retire(&root, std::process::id());
                }
            }
            _ => {}
        })
        .setup(move |app| {
            // Live activity: code changes pulse their Systems and Stitches.
            {
                let handle = app.handle().clone();
                let s = session.clone();
                std::thread::spawn(move || watch::run(s, handle));
            }
            // Hot reload: poll the open ACF; an edit made elsewhere (an editor, an agent, git)
            // is adopted in place once the file settles. Runs started elsewhere (the CLI) are
            // followed the same way (`poll_runs`).
            {
                let handle = app.handle().clone();
                let s = session.clone();
                let rail = rail.clone();
                std::thread::spawn(move || {
                    let mut published: Option<(transfer::WindowRecord, std::time::Instant)> = None;
                    while !render::STOP.load(Ordering::Relaxed) {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        let (acf, moved, arrived, runs, jobs, ready, root) = {
                            let mut s = s.lock().unwrap();
                            (
                                s.poll_acf(),
                                s.finish_transfers(),
                                s.poll_inbox(),
                                s.poll_runs(),
                                s.poll_jobs(),
                                s.poll_ready(),
                                s.roots.first().map(|r| pw_run::plain(r)),
                            )
                        };
                        let came = arrived.is_some();
                        for p in [acf, moved, arrived, runs, jobs, ready]
                            .into_iter()
                            .flatten()
                        {
                            let _ = handle.emit("patch", p);
                        }
                        let Some(window) = handle.get_webview_window("main") else {
                            continue;
                        };
                        if came {
                            let _ = window.set_focus();
                        }
                        // Keep this window's tab strip published for drops from other windows.
                        let (Some(root), Ok(pos), Ok(scale)) =
                            (root, window.inner_position(), window.scale_factor())
                        else {
                            continue;
                        };
                        let [x, y, w, h] = *rail.lock().unwrap();
                        let hwnd = handle.state::<App>().main_hwnd.lock().map_or(0, |h| *h);
                        let record = transfer::WindowRecord {
                            pid: std::process::id(),
                            hwnd: hwnd as i64,
                            rail: [
                                pos.x + (x * scale).round() as i32,
                                pos.y + (y * scale).round() as i32,
                                (w * scale).round() as i32,
                                (h * scale).round() as i32,
                            ],
                        };
                        // Republished as a heartbeat: `patchwork:show` tells a live window by it.
                        let due = published.as_ref().is_none_or(|(r, at)| {
                            *r != record || at.elapsed() >= transfer::HEARTBEAT
                        });
                        if due && transfer::publish(&root, &record).is_ok() {
                            published = Some((record, std::time::Instant::now()));
                        }
                    }
                });
            }
            let window = app
                .get_webview_window("main")
                .ok_or("main window missing")?;
            // A torn-out tab's window opens under the pointer where the tab was dropped.
            if let Some((x, y)) = win.at {
                let _ = window.set_position(tauri::PhysicalPosition::new(x - 80, y - 16));
            }
            *app.state::<App>().scale.lock().unwrap() = window.scale_factor()?;
            #[cfg(windows)]
            {
                *app.state::<App>().main_hwnd.lock().unwrap() = window.hwnd()?.0 as isize;
            }
            // Overlay mode (ADR 0015): wgpu draws on the main window itself; the web view above
            // it is transparent over the render lane, so the page's menus and panels draw over
            // the graph, and the page forwards input over the lane (`render_input`).
            {
                let size = window.inner_size()?;
                let size = (size.width.max(1), size.height.max(1));
                app.state::<App>().session.lock().unwrap().surface = size;
                let instance =
                    wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
                let surface = instance
                    .create_surface(window.clone())
                    .map_err(|e| format!("render surface: {e}"))?;
                let gpu = pw_render::gpu::Gpu::new(
                    &instance,
                    surface,
                    size.0,
                    size.1,
                    pw_render::gpu::system_font(),
                )?;
                eprintln!(
                    "[patchwork] render: {} | labels: {}",
                    gpu.info,
                    gpu.has_text()
                );
                let handle = app.handle().clone();
                let s = session.clone();
                std::thread::spawn(move || render::run(s, gpu, handle));
                #[cfg(windows)]
                if let Ok(dir) = std::env::var("PW_DESKTOP_SELFTEST") {
                    let handle = app.handle().clone();
                    let s = session.clone();
                    std::thread::spawn(move || selftest::run(handle, s, PathBuf::from(dir)));
                }
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("PatchWork desktop failed to start");
}

#[cfg(windows)]
mod selftest;

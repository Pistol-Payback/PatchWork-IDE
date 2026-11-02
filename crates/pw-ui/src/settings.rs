//! The Settings tab and its management pages, as HTML (ADR 0004): Nif Kit's Settings
//! (`settingsWorkspace.ts` navigation, `workspaceChrome.ts` Preferences, `pluginManager.ts`,
//! `loadOrderView.ts`, `scriptBrowser.ts` + `scriptConfiguration.ts`) without NIF specifics.
//!
//! Each page takes a plain view of what it shows, built by the desktop from its session, the
//! preferences (`pw_store::prefs`) and the plugin host; nothing here reads files or state.
//! Every control is a `data-cmd` click or a `data-input-cmd` input the glue forwards.

use serde_json::json;

use crate::{cmd, esc};

/// Rows a list shows before saying how many it left out (bounded everything).
pub const MAX_ROWS: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    General,
    #[default]
    Workspace,
    Plugins,
    Scripts,
}

/// Settings' sections, in navigation order.
pub const SECTIONS: [(Section, &str, &str); 4] = [
    (Section::General, "general", "General"),
    (Section::Workspace, "workspace", "Work Space"),
    (Section::Plugins, "plugins", "Plugins"),
    (Section::Scripts, "scripts", "Scripts"),
];

impl Section {
    pub fn key(self) -> &'static str {
        SECTIONS.iter().find(|s| s.0 == self).map_or("", |s| s.1)
    }

    pub fn parse(key: &str) -> Option<Section> {
        SECTIONS.iter().find(|s| s.1 == key).map(|s| s.0)
    }
}

/// The Settings tab: the section navigation (Nif Kit's left-edge settings choices) beside the
/// active section's editor.
pub fn page(active: Section, body: &str) -> String {
    let nav: String = SECTIONS
        .iter()
        .map(|(s, key, label)| {
            format!(
                r#"<button type="button" class="settings-choice" data-settings="{key}"{} {}>{label}</button>"#,
                if *s == active {
                    r#" aria-current="page""#
                } else {
                    ""
                },
                cmd("settings_section", json!({ "section": key })),
            )
        })
        .collect();
    format!(
        r#"<div class="settings"><nav class="settings-nav" aria-label="Settings"><h2>Settings</h2>{nav}</nav><section class="settings-pane" data-settings-pane="{}">{body}</section></div>"#,
        active.key()
    )
}

/// A page of its own (the Plugins and Scripts tabs show their section without the navigation).
pub fn standalone(title: &str, body: &str) -> String {
    format!(
        r#"<div class="page settings-page"><h2>{}</h2>{body}</div>"#,
        esc(title)
    )
}

fn code(s: &str) -> String {
    format!("<code>{}</code>", esc(s))
}

fn pill(tone: &str, text: &str) -> String {
    format!(
        r#"<span class="pill" data-tone="{tone}">{}</span>"#,
        esc(text)
    )
}

fn notice(html: &str) -> String {
    format!(r#"<div class="panel-notice">{html}</div>"#)
}

fn error(text: &str) -> String {
    format!(
        r#"<p class="settings-error" role="alert">{}</p>"#,
        esc(text)
    )
}

fn more(left_out: usize) -> String {
    if left_out == 0 {
        String::new()
    } else {
        format!(r#"<p class="dim">… and {left_out} more not shown.</p>"#)
    }
}

// ---- General ---------------------------------------------------------------------------------

/// Nif Kit's Preferences, the ones that apply to PatchWork.
#[derive(Debug, Clone, Default)]
pub struct General {
    /// `compact` or `comfortable`.
    pub density: String,
    pub show_diagnostics: bool,
    pub autosave_minutes: u32,
    pub data_dir: String,
    pub prefs_file: String,
    pub backups_dir: String,
    /// The data folder was named by `PW_DATA_DIR`.
    pub data_from_env: bool,
    /// Why the saved preferences could not be used (defaults are shown).
    pub error: Option<String>,
}

/// The autosave choices offered (minutes; 0 is off).
pub const AUTOSAVE_CHOICES: [u32; 9] = [0, 1, 5, 10, 20, 30, 60, 120, 1440];

pub fn general(g: &General) -> String {
    let density: String = [("compact", "Compact"), ("comfortable", "Comfortable")]
        .iter()
        .map(|(v, l)| {
            format!(
                r#"<button type="button" class="seg" aria-pressed="{}" {}>{l}</button>"#,
                g.density == *v,
                cmd("pref_set", json!({ "key": "density", "value": v }))
            )
        })
        .collect();
    let mut choices: Vec<u32> = AUTOSAVE_CHOICES.to_vec();
    if !choices.contains(&g.autosave_minutes) {
        choices.push(g.autosave_minutes);
        choices.sort_unstable();
    }
    let autosave: String = choices
        .iter()
        .map(|m| {
            let label = match m {
                0 => "Off".to_owned(),
                1 => "Every minute".to_owned(),
                m => format!("Every {m} minutes"),
            };
            format!(
                r#"<option value="{m}"{}>{label}</option>"#,
                if *m == g.autosave_minutes {
                    " selected"
                } else {
                    ""
                }
            )
        })
        .collect();
    format!(
        r#"<h3>General</h3>{err}<p class="dim">Stored by this copy of PatchWork in its data folder. Preferences never change a Work Space or its files.</p>
<div class="field"><span class="field-label">Density</span><div class="seg-group" role="group" aria-label="Density">{density}</div><p class="hint">Row and control spacing across the window.</p></div>
<div class="field"><span class="field-label">Warnings summary</span><button type="button" class="switch" role="switch" aria-checked="{diag}" {diag_cmd}>{diag_label}</button><p class="hint">The header's warning count. Validation still runs when it is hidden.</p></div>
<div class="field"><label class="field-label" for="pref-autosave">Autosave backups</label><select class="input" id="pref-autosave" data-input-cmd="pref_input" data-args="{autosave_args}">{autosave}</select><p class="hint">Every interval, PatchWork writes a versioned backup copy of each code tab with unsaved changes into {backups}. Backups never overwrite the file and do not mark it saved; each file keeps its newest 10.</p></div>
<h4>Data folder</h4><p>{data}{env}</p><p class="dim">Preferences: {file}</p>"#,
        err = g.error.as_deref().map(error).unwrap_or_default(),
        diag = g.show_diagnostics,
        diag_cmd = cmd(
            "pref_set",
            json!({ "key": "showDiagnostics", "value": !g.show_diagnostics })
        ),
        diag_label = if g.show_diagnostics {
            "Shown"
        } else {
            "Hidden"
        },
        autosave_args = esc(&json!({ "key": "autosaveMinutes" }).to_string()),
        backups = code(&g.backups_dir),
        data = code(&g.data_dir),
        env = if g.data_from_env {
            " · named by <code>PW_DATA_DIR</code>"
        } else {
            " · beside the executable (portable)"
        },
        file = code(&g.prefs_file),
    )
}

// ---- Work Space ------------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct Recent {
    pub path: String,
    pub exists: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RootView {
    pub id: String,
    pub name: String,
    pub path: String,
    /// `primary` or `reference`.
    pub role: String,
    pub read_only: bool,
    pub exists: bool,
    pub vcs: Option<String>,
    pub remote: Option<String>,
    /// It has a `build` recipe (Rebuild can build it).
    pub build: bool,
    /// Its own ACFs.
    pub acfs: usize,
}

#[derive(Debug, Clone, Default)]
pub struct GroupView {
    pub name: String,
    pub description: String,
    pub roots: Vec<RootView>,
}

#[derive(Debug, Clone, Default)]
pub struct WorkspaceView {
    pub name: String,
    /// The definition file; `None` for one folder as an implicit primary root.
    pub definition: Option<String>,
    /// Recent Work Spaces other than this one.
    pub recent: Vec<Recent>,
    pub groups: Vec<GroupView>,
    /// The output root (`tests`): versioned builds, New and Base.
    pub tests: Option<String>,
    pub problems: Vec<String>,
}

pub fn workspace(w: &WorkspaceView) -> String {
    let definition = w.definition.as_deref().map_or_else(
        || "none: one folder as an implicit primary root".to_owned(),
        |d| {
            format!(
                r#"{} <button type="button" class="btn" title="Open the definition in a code tab" {}>Edit in the Work Space ACF</button>"#,
                code(d),
                cmd("open_path", json!({ "path": d }))
            )
        },
    );
    let recent: String = w
        .recent
        .iter()
        .take(MAX_ROWS)
        .map(|r| {
            format!(
                r#"<li class="row"><span class="row-main">{}</span>{}<button type="button" class="btn" {}{}>Open</button><button type="button" class="btn" title="Remove from this list" {}>Forget</button></li>"#,
                code(&r.path),
                if r.exists {
                    String::new()
                } else {
                    pill("warn", "missing")
                },
                cmd("switch_workspace", json!({ "path": r.path })),
                if r.exists { "" } else { " disabled" },
                cmd("recent_forget", json!({ "path": r.path })),
            )
        })
        .collect();
    let root_row = |r: &RootView| {
        let mut facts = vec![pill(
            if r.role == "primary" { "ok" } else { "info" },
            &r.role,
        )];
        if r.read_only {
            facts.push(pill("info", "read-only"));
        }
        if !r.exists {
            facts.push(pill("warn", "missing"));
        }
        if r.build {
            facts.push(pill("ok", "build recipe"));
        }
        if r.acfs > 0 {
            facts.push(pill("info", &format!("{} ACF", r.acfs)));
        }
        format!(
            r#"<tr><td><b>{}</b><div class="dim">{}</div></td><td>{}</td><td>{}</td></tr>"#,
            esc(&r.name),
            esc(&r.id),
            facts.join(" "),
            code(&r.path)
        )
    };
    let groups: String = w
        .groups
        .iter()
        .map(|g| {
            let rows: String = g.roots.iter().take(MAX_ROWS).map(root_row).collect();
            format!(
                r#"<h4>{}{}</h4><table class="settings-table"><thead><tr><th>Root</th><th>Role</th><th>Path</th></tr></thead><tbody>{rows}</tbody></table>{}"#,
                esc(&g.name),
                if g.description.is_empty() {
                    String::new()
                } else {
                    format!(r#" <span class="dim">· {}</span>"#, esc(&g.description))
                },
                more(g.roots.len().saturating_sub(MAX_ROWS)),
            )
        })
        .collect();
    let repos: Vec<&RootView> = w
        .groups
        .iter()
        .flat_map(|g| &g.roots)
        .filter(|r| r.vcs.is_some())
        .collect();
    let repos_html = if repos.is_empty() {
        r#"<p class="dim">No repositories: no root names its version control.</p>"#.to_owned()
    } else {
        let rows: String = repos
            .iter()
            .take(MAX_ROWS)
            .map(|r| {
                format!(
                    r#"<tr><td><b>{}</b></td><td>{}</td><td>{}</td><td>{}</td></tr>"#,
                    esc(&r.id),
                    esc(r.vcs.as_deref().unwrap_or("")),
                    r.remote.as_deref().map(code).unwrap_or_else(|| "—".into()),
                    if r.build { "Rebuild, Launch" } else { "—" }
                )
            })
            .collect();
        format!(
            r#"<table class="settings-table"><thead><tr><th>Repository</th><th>Version control</th><th>Remote</th><th>Build</th></tr></thead><tbody>{rows}</tbody></table>"#
        )
    };
    let problems: String = w.problems.iter().take(MAX_ROWS).map(|p| error(p)).collect();
    format!(
        r#"<h3>Work Space · {name}</h3>{problems}<p>Definition: {definition}</p>
<div class="settings-actions"><button type="button" class="btn primary" {open}>Open Work Space…</button><button type="button" class="btn" {new_window}>New Window</button></div>
<p class="hint">Opens a <code>patchwork.workspace.acf</code> in a fresh window, like a solution in an IDE; refused while a code tab has unsaved changes.</p>
<h4>Recent</h4>{recent}
<h4>Output root</h4><p>{tests} <span class="dim">Rebuild puts versioned builds and the <code>New</code> and <code>Base</code> copies here.</span></p>
<h3>Roots by group</h3>{groups}
<h3>Repositories</h3>{repos_html}
{note}"#,
        name = esc(&w.name),
        open = cmd("open_workspace_dialog", json!({})),
        new_window = cmd("new_window", json!({})),
        recent = if recent.is_empty() {
            r#"<p class="dim">No other Work Space opened yet.</p>"#.to_owned()
        } else {
            format!(r#"<ul class="rows">{recent}</ul>"#)
        },
        tests = w
            .tests
            .as_deref()
            .map_or_else(|| "none set (<code>tests</code>)".to_owned(), code),
        note = notice(
            "Roots, groups, repositories, build recipes and the output root are read-only here: edit them in the Work Space ACF, which is the one source of truth."
        ),
    )
}

// ---- Plugins ---------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FolderSource {
    /// `PW_PLUGIN_DIRS` overrides the preferences.
    Env,
    /// The preferences name folders instead of discovery.
    Chosen,
    #[default]
    Discovery,
}

#[derive(Debug, Clone, Default)]
pub struct Folders {
    pub source: FolderSource,
    /// The folders plugins were loaded from.
    pub loaded: Vec<String>,
    /// The folders the preferences name.
    pub chosen: Vec<String>,
    /// The chosen folders differ from the loaded ones: they apply on restart.
    pub pending: bool,
}

#[derive(Debug, Clone, Default)]
pub struct OrderRow {
    pub id: String,
    pub title: Option<String>,
    /// The id is a plugin found now.
    pub found: bool,
}

#[derive(Debug, Clone, Default)]
pub struct NativeRow {
    pub component: String,
    pub library: String,
    /// `loaded`, `pending`, `denied`, `missing`, `failed`.
    pub state: String,
    pub sha256: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct PluginRow {
    pub id: String,
    pub title: String,
    pub version: String,
    pub description: String,
    pub path: String,
    pub block_types: Vec<String>,
    pub profiles: Vec<String>,
    /// Registered function names.
    pub functions: Vec<String>,
    /// Render plugins (views) it registers.
    pub views: Vec<String>,
    pub natives: Vec<NativeRow>,
}

/// PatchWork's own plugins (Nif Kit's built-in renderers): listed, never decided on.
#[derive(Debug, Clone, Default)]
pub struct BuiltinRow {
    pub id: String,
    pub version: String,
    pub functions: usize,
    pub views: Vec<String>,
}

/// A file pattern's default view.
#[derive(Debug, Clone, Default)]
pub struct ViewRow {
    pub pattern: String,
    /// The view set for it, if any.
    pub chosen: Option<String>,
    /// Views that open it: (id, label).
    pub options: Vec<(String, String)>,
    /// The view the load order picks when none is set.
    pub winner: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct PluginsView {
    pub folders: Folders,
    pub order: Vec<OrderRow>,
    /// The saved order differs from the order plugins loaded in.
    pub order_pending: bool,
    pub builtins: Vec<BuiltinRow>,
    pub plugins: Vec<PluginRow>,
    pub views: Vec<ViewRow>,
    /// (rule, subject, message) from loading plugins.
    pub diagnostics: Vec<(String, String, String)>,
    /// The plugin whose native code is being reviewed before Allow (Nif Kit's second modal).
    pub review: Option<String>,
}

/// The consent state of a plugin's native code, from its components': a tone and a label.
pub fn consent(natives: &[NativeRow]) -> Option<(&'static str, &'static str)> {
    let has = |s: &str| natives.iter().any(|n| n.state == s);
    if natives.is_empty() {
        None
    } else if has("pending") {
        Some(("warn", "Waiting for your decision"))
    } else if has("denied") {
        Some(("error", "Native code refused"))
    } else if has("failed") {
        Some(("error", "Native code failed"))
    } else if has("missing") {
        Some(("warn", "Native code not built"))
    } else {
        Some(("ok", "Native code allowed"))
    }
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(12)]
}

fn list_or_dash(items: &[String]) -> String {
    if items.is_empty() {
        "—".into()
    } else {
        let shown: Vec<String> = items.iter().take(64).map(|i| code(i)).collect();
        let extra = items.len().saturating_sub(64);
        if extra > 0 {
            format!("{} … +{extra}", shown.join(" "))
        } else {
            shown.join(" ")
        }
    }
}

fn plugin_row(p: &PluginRow, review: bool) -> String {
    let state = consent(&p.natives);
    let mut actions = Vec::new();
    let decided = |s: &str| p.natives.iter().any(|n| n.state == s);
    if decided("pending") || decided("denied") {
        actions.push(format!(
            r#"<button type="button" class="btn" {}>Allow…</button>"#,
            cmd("consent_review", json!({ "plugin": p.id }))
        ));
    }
    if decided("pending") || decided("loaded") {
        actions.push(format!(
            r#"<button type="button" class="btn danger" {}>Deny</button>"#,
            cmd("admit_plugin", json!({ "plugin": p.id, "allow": false }))
        ));
    }
    if !p.functions.is_empty() {
        actions.push(format!(
            r#"<button type="button" class="btn" title="A script category holding this plugin's functions" {}>Create script category</button>"#,
            cmd("script_seed", json!({ "plugin": p.id }))
        ));
    }
    let natives: String = p
        .natives
        .iter()
        .map(|n| {
            format!(
                r#"<li>{} {} {}{}{}</li>"#,
                esc(&n.component),
                pill(
                    match n.state.as_str() {
                        "loaded" => "ok",
                        "pending" | "missing" => "warn",
                        _ => "error",
                    },
                    &n.state
                ),
                code(&n.library),
                n.sha256
                    .as_deref()
                    .map(|s| format!(
                        r#" <span class="dim" title="{}">sha256 {}</span>"#,
                        esc(s),
                        esc(short(s))
                    ))
                    .unwrap_or_default(),
                n.message
                    .as_deref()
                    .map(|m| format!(r#" <span class="settings-error">{}</span>"#, esc(m)))
                    .unwrap_or_default(),
            )
        })
        .collect();
    let review_html = if review {
        format!(
            r#"<div class="consent-review" role="dialog" aria-label="Allow native code"><h4>Allow native code from <code>{id}</code>?</h4><ul class="rows">{natives}</ul><p class="settings-warning">PatchWork cannot verify this code: it runs with your permissions. Allowing records your decision for these exact bytes only; a rebuilt or changed library needs a new decision.</p><div class="settings-actions"><button type="button" class="btn" {cancel}>Cancel</button><button type="button" class="btn primary" {allow}>Allow native code</button></div></div>"#,
            id = esc(&p.id),
            cancel = cmd("consent_review", json!({ "plugin": null })),
            allow = cmd("admit_plugin", json!({ "plugin": p.id, "allow": true })),
        )
    } else {
        String::new()
    };
    format!(
        r#"<li class="plugin-row" data-plugin="{id}"><div class="plugin-identity"><b>{title}</b> <span class="dim">{id} · v{version}</span> {state}</div>{desc}<dl class="facts"><dt>Folder</dt><dd>{path}</dd><dt>Block types</dt><dd>{types}</dd><dt>Render profiles</dt><dd>{profiles}</dd><dt>Views</dt><dd>{views}</dd><dt>Functions</dt><dd>{functions}</dd>{native_facts}</dl>{actions}{review_html}</li>"#,
        id = esc(&p.id),
        title = esc(&p.title),
        version = esc(&p.version),
        state = state.map(|(t, l)| pill(t, l)).unwrap_or_default(),
        desc = if p.description.is_empty() {
            String::new()
        } else {
            format!(r#"<p class="dim">{}</p>"#, esc(&p.description))
        },
        path = code(&p.path),
        types = list_or_dash(&p.block_types),
        profiles = list_or_dash(&p.profiles),
        views = list_or_dash(&p.views),
        functions = list_or_dash(&p.functions),
        native_facts = if p.natives.is_empty() {
            "<dt>Native code</dt><dd>None: data only</dd>".to_owned()
        } else {
            format!(r#"<dt>Native code</dt><dd><ul class="rows">{natives}</ul></dd>"#)
        },
        actions = if actions.is_empty() {
            String::new()
        } else {
            format!(
                r#"<div class="settings-actions">{}</div>"#,
                actions.join("")
            )
        },
    )
}

/// The load order (Nif Kit's Load Order panel): rows drag to a new place or move with ↑ / ↓;
/// later plugins win. Saved at once, applied on restart.
pub fn load_order(order: &[OrderRow], pending: bool) -> String {
    let last = order.len().saturating_sub(1);
    let rows: String = order
        .iter()
        .take(MAX_ROWS)
        .enumerate()
        .map(|(i, r)| {
            format!(
                r#"<li class="load-row" data-reorder="plugin_place" data-id="{id}" data-index="{i}"><span class="grip" aria-hidden="true">⠿</span><span class="load-n">{n}</span><b>{id}</b>{title}{missing}<button type="button" class="btn" title="Earlier: loses to more plugins" aria-label="Move {id} earlier"{up_off} {up}>↑</button><button type="button" class="btn" title="Later: wins over more plugins" aria-label="Move {id} later"{down_off} {down}>↓</button></li>"#,
                id = esc(&r.id),
                n = i + 1,
                title = r
                    .title
                    .as_deref()
                    .map(|t| format!(r#" <span class="dim">{}</span>"#, esc(t)))
                    .unwrap_or_default(),
                missing = if r.found {
                    String::new()
                } else {
                    format!(" {}", pill("warn", "not found"))
                },
                up_off = if i == 0 { " disabled" } else { "" },
                down_off = if i == last { " disabled" } else { "" },
                up = cmd("plugin_move", json!({ "id": r.id, "delta": -1 })),
                down = cmd("plugin_move", json!({ "id": r.id, "delta": 1 })),
            )
        })
        .collect();
    let restart = if pending {
        notice(&format!(
            r#"The load order changed: it applies when PatchWork restarts. <button type="button" class="btn" {}>Restart</button>"#,
            cmd("restart", json!({}))
        ))
    } else {
        String::new()
    };
    format!(
        r#"<h3>Load order</h3><p class="hint">Later plugins win where several offer the same thing (the view a file opens in, a render profile). Drag a row or use ↑ / ↓.</p><ol class="load-order">{rows}</ol>{}{restart}"#,
        more(order.len().saturating_sub(MAX_ROWS))
    )
}

fn folders(f: &Folders) -> String {
    let source = match f.source {
        FolderSource::Env => "from <code>PW_PLUGIN_DIRS</code>, which overrides these settings",
        FolderSource::Chosen => "the folders below, instead of discovery",
        FolderSource::Discovery => "discovered in the Work Space's primary roots",
    };
    let loaded: String = f
        .loaded
        .iter()
        .take(MAX_ROWS)
        .map(|p| format!(r#"<li class="row">{}</li>"#, code(p)))
        .collect();
    let chosen: String = f
        .chosen
        .iter()
        .enumerate()
        .map(|(i, p)| {
            format!(
                r#"<li class="row"><span class="row-main">{}</span><button type="button" class="btn" {}>Remove</button></li>"#,
                code(p),
                cmd("plugin_dir_remove", json!({ "index": i }))
            )
        })
        .collect();
    let pending = if f.pending {
        notice(&format!(
            r#"Plugin folders changed: they load when PatchWork restarts. <button type="button" class="btn" {}>Restart</button>"#,
            cmd("restart", json!({}))
        ))
    } else {
        String::new()
    };
    format!(
        r#"<h3>Plugin folders</h3><p>Loaded: {source}.</p><ul class="rows">{loaded}</ul><h4>Load these instead of discovering</h4>{chosen}<div class="settings-actions"><button type="button" class="btn" {add}>Add folder…</button><button type="button" class="btn" {discover}>Use discovery</button></div>{pending}"#,
        chosen = if chosen.is_empty() {
            r#"<p class="dim">None: plugins are discovered.</p>"#.to_owned()
        } else {
            format!(r#"<ul class="rows">{chosen}</ul>"#)
        },
        add = cmd("plugin_dir_add", json!({})),
        discover = cmd("plugin_dirs_discover", json!({})),
    )
}

/// Default viewers per file type: each pattern a view declares, and any saved one, with the
/// view chosen or the load order's winner.
pub fn default_views(rows: &[ViewRow]) -> String {
    let body: String = rows
        .iter()
        .take(MAX_ROWS)
        .map(|r| {
            let winner = r.winner.as_deref().unwrap_or("none");
            let mut options = format!(
                r#"<option value=""{}>Load order: {}</option>"#,
                if r.chosen.is_none() { " selected" } else { "" },
                esc(winner)
            );
            for (id, label) in &r.options {
                options.push_str(&format!(
                    r#"<option value="{}"{}>{} ({})</option>"#,
                    esc(id),
                    if r.chosen.as_deref() == Some(id) {
                        " selected"
                    } else {
                        ""
                    },
                    esc(label),
                    esc(id)
                ));
            }
            let unknown = r
                .chosen
                .as_deref()
                .filter(|c| !r.options.iter().any(|(id, _)| id == c));
            if let Some(c) = unknown {
                options.push_str(&format!(
                    r#"<option value="{}" selected>{} (not loaded)</option>"#,
                    esc(c),
                    esc(c)
                ));
            }
            format!(
                r#"<tr><td>{pattern}</td><td><select class="input" aria-label="View for {p}" data-input-cmd="default_view_choose" data-args="{args}">{options}</select></td><td>{clear}</td></tr>"#,
                pattern = code(&r.pattern),
                p = esc(&r.pattern),
                args = esc(&json!({ "pattern": r.pattern }).to_string()),
                clear = if r.chosen.is_some() {
                    format!(
                        r#"<button type="button" class="btn" {}>Clear</button>"#,
                        cmd("set_default_view", json!({ "pattern": r.pattern, "view": null }))
                    )
                } else {
                    String::new()
                },
            )
        })
        .collect();
    format!(
        r#"<h3>Default views</h3><p class="hint">The view each file type opens in. Unset types open in the load order's winner; right-click a file in the Explorer for <b>Open with</b>.</p>{}"#,
        if body.is_empty() {
            r#"<p class="dim">No view declares a file type.</p>"#.to_owned()
        } else {
            format!(
                r#"<table class="settings-table"><thead><tr><th>Files</th><th>Open in</th><th></th></tr></thead><tbody>{body}</tbody></table>"#
            )
        }
    )
}

/// Settings → Plugins (Nif Kit's Plugin Manager with its Load Order).
pub fn plugins(v: &PluginsView) -> String {
    let builtins: String = v
        .builtins
        .iter()
        .map(|b| {
            format!(
                r#"<li class="plugin-row"><div class="plugin-identity"><b>{id}</b> <span class="dim">v{version}</span> {pill}</div><p class="dim">{n} functions · views {views}</p></li>"#,
                id = esc(&b.id),
                version = esc(&b.version),
                pill = pill("info", "Built-in"),
                n = b.functions,
                views = list_or_dash(&b.views),
            )
        })
        .collect();
    let installed: String = v
        .plugins
        .iter()
        .take(MAX_ROWS)
        .map(|p| plugin_row(p, v.review.as_deref() == Some(p.id.as_str())))
        .collect();
    let waiting = v
        .plugins
        .iter()
        .filter(|p| p.natives.iter().any(|n| n.state == "pending"))
        .count();
    let diagnostics: String = v
        .diagnostics
        .iter()
        .take(MAX_ROWS)
        .map(|(rule, subject, message)| {
            format!(
                r#"<div class="diag"><code>{}</code> {} — {}</div>"#,
                esc(rule),
                esc(subject),
                esc(message)
            )
        })
        .collect();
    format!(
        r#"<p class="hint">Plugins add block types, render profiles, views and functions. Data loads at once; native code loads only after you allow its exact bytes, recorded in this copy's consent store.</p>{waiting}
<div class="settings-actions"><button type="button" class="btn" {reload}>Reload plugins</button></div>
<h3>Installed</h3>{installed}
<h3>Built-in</h3><ul class="plugin-list">{builtins}</ul>
{order}{folders}{views}{diag_block}"#,
        waiting = if waiting > 0 {
            notice(&format!(
                "{waiting} plugin{} waiting for a decision on native code.",
                if waiting == 1 { " is" } else { "s are" }
            ))
        } else {
            String::new()
        },
        reload = cmd("refresh", json!({})),
        installed = if installed.is_empty() {
            r#"<p class="dim">No plugins found.</p>"#.to_owned()
        } else {
            format!(
                r#"<ul class="plugin-list">{installed}</ul>{}"#,
                more(v.plugins.len().saturating_sub(MAX_ROWS))
            )
        },
        order = load_order(&v.order, v.order_pending),
        folders = folders(&v.folders),
        views = default_views(&v.views),
        diag_block = if diagnostics.is_empty() {
            String::new()
        } else {
            format!("<h3>Problems</h3>{diagnostics}")
        },
    )
}

// ---- Scripts ---------------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct ScriptRow {
    /// The function name (`patchwork:rebuild`).
    pub reference: String,
    pub plugin: String,
    pub description: String,
    /// A loaded plugin registers it.
    pub available: bool,
    /// Categories holding it.
    pub memberships: usize,
    pub selected: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CategoryView {
    pub id: String,
    pub title: String,
    pub open: bool,
    /// Its scripts that pass the filters.
    pub rows: Vec<ScriptRow>,
    /// Its scripts in all.
    pub total: usize,
}

#[derive(Debug, Clone, Default)]
pub struct ParamView {
    pub name: String,
    pub ty: String,
    pub required: bool,
    pub description: String,
    /// The value typed so far.
    pub value: String,
}

#[derive(Debug, Clone, Default)]
pub struct ScriptConfig {
    pub reference: String,
    pub plugin: String,
    pub description: String,
    /// `read` or `write`.
    pub effects: String,
    pub returns: String,
    pub params: Vec<ParamView>,
    /// Right-click actions: (label, the block types it applies to).
    pub actions: Vec<(String, Vec<String>)>,
    /// Every category: (id, title, holds this script).
    pub membership: Vec<(String, String, bool)>,
    pub available: bool,
    /// It is running now.
    pub running: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ScriptsView {
    pub categories: Vec<CategoryView>,
    pub uncategorized: Vec<ScriptRow>,
    /// Plugin sources to filter by: (plugin, checked). None checked means all.
    pub sources: Vec<(String, bool)>,
    pub query: String,
    /// The category name typed so far (New category, Rename).
    pub draft: String,
    pub selected: Option<ScriptConfig>,
    /// Why the categories could not be read or saved.
    pub error: Option<String>,
    pub store_file: String,
    /// Registered functions in all, and how many pass the filters.
    pub total: usize,
    pub shown: usize,
}

fn script_row(r: &ScriptRow, category: Option<&str>) -> String {
    let remove = category
        .map(|c| {
            format!(
                r#"<button type="button" class="btn icon" title="Remove from this category" aria-label="Remove {} from this category" {}>×</button>"#,
                esc(&r.reference),
                cmd(
                    "script_membership",
                    json!({ "reference": r.reference, "category": c, "member": false })
                )
            )
        })
        .unwrap_or_default();
    format!(
        r#"<li class="script-row{sel}{off}" title="{desc}"><button type="button" class="script-name" {select}>{name}</button>{shared}{missing}{remove}</li>"#,
        sel = if r.selected { " selected" } else { "" },
        off = if r.available { "" } else { " unavailable" },
        desc = esc(&format!("{} · {}", r.plugin, r.description)),
        select = cmd("script_select", json!({ "reference": r.reference })),
        name = esc(&r.reference),
        shared = if r.memberships > 1 {
            format!(
                r#"<span class="dim" title="In {0} categories">×{0}</span>"#,
                r.memberships
            )
        } else {
            String::new()
        },
        missing = if r.available {
            String::new()
        } else {
            pill("warn", "unavailable")
        },
    )
}

/// The script list (Nif Kit's script browser): user categories, then Uncategorized. Its own
/// element (`script-list`) so typing in the filter never replaces the filter.
pub fn script_list(v: &ScriptsView) -> String {
    let n = v.categories.len();
    let cats: String = v
        .categories
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let rows: String = c
                .rows
                .iter()
                .take(MAX_ROWS)
                .map(|r| script_row(r, Some(&c.id)))
                .collect();
            format!(
                r#"<li class="script-category" data-script-category="{id}"><div class="script-category-head"><button type="button" class="disclosure" aria-expanded="{open}" {toggle}>{arrow}</button><b>{title}</b><span class="dim">{count}</span><span class="spacer"></span><button type="button" class="btn icon" title="Earlier" aria-label="Move {title} earlier"{up_off} {up}>↑</button><button type="button" class="btn icon" title="Later" aria-label="Move {title} later"{down_off} {down}>↓</button><button type="button" class="btn" title="Rename to the name typed above" {rename}>Rename</button><button type="button" class="btn danger" {delete}>Delete</button></div>{body}</li>"#,
                id = esc(&c.id),
                open = c.open,
                toggle = cmd("script_category_toggle", json!({ "id": c.id })),
                arrow = if c.open { "▾" } else { "▸" },
                title = esc(&c.title),
                count = if c.rows.len() == c.total {
                    c.total.to_string()
                } else {
                    format!("{} of {}", c.rows.len(), c.total)
                },
                up_off = if i == 0 { " disabled" } else { "" },
                down_off = if i + 1 == n { " disabled" } else { "" },
                up = cmd("script_category_move", json!({ "id": c.id, "delta": -1 })),
                down = cmd("script_category_move", json!({ "id": c.id, "delta": 1 })),
                rename = cmd("script_category_rename", json!({ "id": c.id })),
                delete = cmd("script_category_delete", json!({ "id": c.id })),
                body = if c.open {
                    format!(
                        r#"<ul class="script-rows">{}</ul>{}"#,
                        if rows.is_empty() {
                            r#"<li class="dim">Empty</li>"#.to_owned()
                        } else {
                            rows
                        },
                        more(c.rows.len().saturating_sub(MAX_ROWS))
                    )
                } else {
                    String::new()
                },
            )
        })
        .collect();
    let uncategorized: String = v
        .uncategorized
        .iter()
        .take(MAX_ROWS)
        .map(|r| script_row(r, None))
        .collect();
    format!(
        r#"<p class="dim">{shown} of {total} scripts</p><ul class="script-categories">{cats}<li class="script-category"><div class="script-category-head"><b>Uncategorized</b><span class="dim">{un}</span></div><ul class="script-rows">{uncategorized}</ul>{more}</li></ul>"#,
        shown = v.shown,
        total = v.total,
        un = v.uncategorized.len(),
        more = more(v.uncategorized.len().saturating_sub(MAX_ROWS)),
    )
}

/// The selected script's configuration (Nif Kit's Script configuration companion): only its
/// real arguments, its effects and actions, and its category memberships.
pub fn script_config(c: Option<&ScriptConfig>) -> String {
    let Some(c) = c else {
        return r#"<div class="import-zone"><div class="import-title">Choose a script</div><div class="import-text">Its arguments, effects and categories show here.</div></div>"#.into();
    };
    let params: String = c
        .params
        .iter()
        .map(|p| {
            format!(
                r#"<div class="field"><label class="field-label" for="arg-{name}">{name}{req} <span class="dim">{ty}</span></label><input class="input" id="arg-{name}" value="{value}" spellcheck="false" autocomplete="off" data-input-cmd="script_arg" data-args="{args}"><p class="hint">{desc}</p></div>"#,
                name = esc(&p.name),
                req = if p.required { " *" } else { "" },
                ty = esc(&p.ty),
                value = esc(&p.value),
                args = esc(&json!({ "name": p.name }).to_string()),
                desc = esc(&p.description),
            )
        })
        .collect();
    let actions: String = c
        .actions
        .iter()
        .map(|(label, on)| format!("<li><b>{}</b> on {}</li>", esc(label), list_or_dash(on)))
        .collect();
    let membership: String = c
        .membership
        .iter()
        .map(|(id, title, member)| {
            format!(
                r#"<button type="button" class="chip" role="checkbox" aria-checked="{member}" {}>{}</button>"#,
                cmd(
                    "script_membership",
                    json!({ "reference": c.reference, "category": id, "member": !member })
                ),
                esc(title)
            )
        })
        .collect();
    let write = c.effects == "write";
    format!(
        r#"<h3>{name}</h3><p>{desc}</p><dl class="facts"><dt>Plugin</dt><dd>{plugin}</dd><dt>Effects</dt><dd>{effects}</dd><dt>Returns</dt><dd>{returns}</dd></dl>{unavailable}
<h4>Arguments</h4>{params}
<div class="settings-actions"><button type="button" class="btn primary"{run_off} {run}>{run_label}</button></div><p class="hint">Runs like <code>patchwork call {name}</code>; output goes to the console.{write_note}</p>
{actions_block}<h4>Categories</h4>{membership}"#,
        name = esc(&c.reference),
        desc = esc(&c.description),
        plugin = code(&c.plugin),
        effects = if write {
            pill("warn", "Writes")
        } else {
            pill("ok", "Reads only")
        },
        returns = code(&c.returns),
        unavailable = if c.available {
            String::new()
        } else {
            error("No loaded plugin registers this function: it is kept in its categories until you remove it.")
        },
        params = if params.is_empty() {
            r#"<p class="dim">No arguments.</p>"#.to_owned()
        } else {
            params
        },
        run_off = if c.available && !c.running {
            ""
        } else {
            " disabled"
        },
        run = cmd("script_run", json!({ "reference": c.reference })),
        run_label = if c.running { "Running…" } else { "Run" },
        write_note = if write {
            " It changes files or settings."
        } else {
            ""
        },
        actions_block = if actions.is_empty() {
            String::new()
        } else {
            format!(r#"<h4>Right-click actions</h4><ul class="rows">{actions}</ul>"#)
        },
        membership = if membership.is_empty() {
            r#"<p class="dim">No categories yet: create one on the left.</p>"#.to_owned()
        } else {
            format!(r#"<div class="chips">{membership}</div>"#)
        },
    )
}

/// The Scripts page: the browser (filters, categories) beside the configuration.
pub fn scripts(v: &ScriptsView) -> String {
    let sources: String = v
        .sources
        .iter()
        .map(|(p, on)| {
            format!(
                r#"<button type="button" class="chip" role="checkbox" aria-checked="{on}" {}>{}</button>"#,
                cmd("script_filter", json!({ "plugin": p })),
                esc(p)
            )
        })
        .collect();
    format!(
        r#"<p class="hint">Scripts are the functions plugins register (ADR 0017), the same ones the CLI and agents call. PatchScript actions join them here once <code>pw-script</code> lands. Categories are yours: they never change what a script does.</p>{err}
<div class="scripts"><div class="script-browser">
<input class="input" type="search" placeholder="Filter scripts" aria-label="Filter scripts" value="{query}" spellcheck="false" autocomplete="off" data-input-cmd="script_query" data-args="{{}}">
<div class="chips" role="group" aria-label="Plugins">{sources}</div>
<div class="script-new"><input class="input" placeholder="Category name" aria-label="Category name" value="{draft}" spellcheck="false" autocomplete="off" data-input-cmd="script_draft" data-args="{{}}"><button type="button" class="btn" {create}>New category</button><button type="button" class="btn" title="One category per plugin, once" {seed}>Categories from plugins</button></div>
<div id="script-list">{list}</div></div>
<div class="script-config" id="script-config">{config}</div></div>
<p class="dim">Categories: {file}</p>"#,
        err = v.error.as_deref().map(error).unwrap_or_default(),
        query = esc(&v.query),
        draft = esc(&v.draft),
        create = cmd("script_category_new", json!({})),
        seed = cmd("script_seed", json!({ "plugin": null })),
        list = script_list(v),
        config = script_config(v.selected.as_ref()),
        file = code(&v.store_file),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_navigation_marks_the_active_section() {
        let html = page(Section::Plugins, "<p>body</p>");
        assert!(
            html.contains(r#"data-settings="plugins" aria-current="page""#),
            "{html}"
        );
        assert!(!html.contains(r#"data-settings="general" aria-current"#));
        for (s, key, _) in SECTIONS {
            assert_eq!(Section::parse(key), Some(s));
            assert_eq!(s.key(), key);
        }
        assert_eq!(Section::parse("nope"), None);
        assert!(html.contains("<p>body</p>"));
    }

    #[test]
    fn general_shows_the_choices_and_escapes_paths() {
        let g = General {
            density: "comfortable".into(),
            show_diagnostics: false,
            autosave_minutes: 7,
            data_dir: "C:/a<b>".into(),
            error: Some("bad file".into()),
            ..Default::default()
        };
        let html = general(&g);
        assert!(html.contains(r#"aria-pressed="true" data-cmd="pref_set""#));
        assert!(
            html.contains(r#"<option value="7" selected>Every 7 minutes</option>"#),
            "a custom value is offered"
        );
        assert!(html.contains(r#"aria-checked="false""#));
        assert!(html.contains("C:/a&lt;b&gt;"));
        assert!(html.contains("bad file"));
        assert!(html.contains("pref_input"));
    }

    #[test]
    fn workspace_lists_recent_roots_repositories_read_only() {
        let w = WorkspaceView {
            name: "PatchWork".into(),
            definition: Some("J:/PatchWork/patchwork.workspace.acf".into()),
            recent: vec![
                Recent {
                    path: "a.acf".into(),
                    exists: true,
                },
                Recent {
                    path: "gone.acf".into(),
                    exists: false,
                },
            ],
            groups: vec![GroupView {
                name: "Plugins".into(),
                description: String::new(),
                roots: vec![RootView {
                    id: "plugins".into(),
                    name: "PatchWork-Plugins".into(),
                    path: "J:/PatchWork-Plugins".into(),
                    role: "primary".into(),
                    exists: true,
                    vcs: Some("jj".into()),
                    build: true,
                    ..Default::default()
                }],
            }],
            tests: Some("J:/PatchWork-Tests".into()),
            problems: vec![],
        };
        let html = workspace(&w);
        for want in [
            "open_workspace_dialog",
            "switch_workspace",
            "recent_forget",
            "Edit in the Work Space ACF",
            "J:/PatchWork-Tests",
            "build recipe",
            "<b>plugins</b></td><td>jj",
            "edit them in the Work Space ACF",
        ] {
            assert!(html.contains(want), "{want}: {html}");
        }
        // A missing recent Work Space cannot be opened, only forgotten.
        assert!(
            html.contains(r#"{&quot;path&quot;:&quot;gone.acf&quot;}" disabled>Open"#),
            "{html}"
        );
    }

    fn native(state: &str) -> NativeRow {
        NativeRow {
            component: "lib".into(),
            library: "p/lib.dll".into(),
            state: state.into(),
            sha256: Some("0123456789abcdef0123".into()),
            message: None,
        }
    }

    #[test]
    fn consent_follows_the_components_and_allow_is_reviewed_first() {
        assert_eq!(consent(&[]), None);
        assert_eq!(consent(&[native("loaded")]).unwrap().0, "ok");
        assert_eq!(
            consent(&[native("loaded"), native("pending")]).unwrap().1,
            "Waiting for your decision"
        );
        assert_eq!(consent(&[native("denied")]).unwrap().0, "error");
        let p = PluginRow {
            id: "acf".into(),
            title: "ACF".into(),
            version: "1".into(),
            natives: vec![native("pending")],
            functions: vec!["acf:set".into()],
            ..Default::default()
        };
        let mut v = PluginsView {
            plugins: vec![p],
            ..Default::default()
        };
        let html = plugins(&v);
        assert!(html.contains("consent_review"), "Allow… asks first");
        assert!(!html.contains("Allow native code</button>"), "{html}");
        assert!(html.contains("1 plugin is waiting"));
        assert!(html.contains("sha256 0123456789ab"));
        assert!(html.contains("script_seed"));
        v.review = Some("acf".into());
        let html = plugins(&v);
        assert!(html.contains("Allow native code</button>"));
        assert!(
            html.contains(&esc(r#"{"allow":true,"plugin":"acf"}"#)),
            "{html}"
        );
    }

    #[test]
    fn the_load_order_moves_rows_and_offers_a_restart() {
        let order = vec![
            OrderRow {
                id: "a".into(),
                title: None,
                found: true,
            },
            OrderRow {
                id: "b".into(),
                title: Some("B".into()),
                found: false,
            },
        ];
        let html = load_order(&order, true);
        assert!(html.contains(r#"data-reorder="plugin_place" data-id="a" data-index="0""#));
        assert!(html.contains("not found"));
        assert!(html.contains("restart"));
        // The first cannot move earlier, the last cannot move later.
        assert!(
            html.contains(r#"aria-label="Move a earlier" disabled"#),
            "{html}"
        );
        assert!(
            html.contains(r#"aria-label="Move b later" disabled"#),
            "{html}"
        );
    }

    #[test]
    fn default_views_offer_each_view_and_clear() {
        let rows = vec![
            ViewRow {
                pattern: "*.acf".into(),
                chosen: Some("acf:block-graph".into()),
                options: vec![
                    ("acf:block-graph".into(), "Block graph".into()),
                    ("text@1".into(), "Text".into()),
                ],
                winner: Some("acf:workspace".into()),
            },
            ViewRow {
                pattern: "*.md".into(),
                chosen: Some("gone@1".into()),
                options: vec![],
                winner: None,
            },
        ];
        let html = default_views(&rows);
        assert!(
            html.contains(r#"<option value="acf:block-graph" selected>"#),
            "{html}"
        );
        assert!(html.contains("Load order: acf:workspace"));
        assert!(html.contains("gone@1 (not loaded)"));
        assert_eq!(html.matches(">Clear<").count(), 2);
        assert!(html.contains("default_view_choose"));
    }

    #[test]
    fn scripts_show_categories_uncategorized_and_configuration() {
        let row = |r: &str, sel: bool| ScriptRow {
            reference: r.into(),
            plugin: "patchwork".into(),
            available: r != "gone:x",
            memberships: if r == "patchwork:rebuild" { 2 } else { 1 },
            selected: sel,
            ..Default::default()
        };
        let v = ScriptsView {
            categories: vec![
                CategoryView {
                    id: "cat-1".into(),
                    title: "Build".into(),
                    open: true,
                    rows: vec![row("patchwork:rebuild", true), row("gone:x", false)],
                    total: 2,
                },
                CategoryView {
                    id: "cat-2".into(),
                    title: "Closed".into(),
                    open: false,
                    rows: vec![row("patchwork:rebuild", false)],
                    total: 1,
                },
            ],
            uncategorized: vec![row("patchwork:search", false)],
            sources: vec![("patchwork".into(), true)],
            selected: Some(ScriptConfig {
                reference: "patchwork:rebuild".into(),
                effects: "write".into(),
                params: vec![ParamView {
                    name: "repos".into(),
                    ty: "list".into(),
                    value: "a<b".into(),
                    ..Default::default()
                }],
                membership: vec![("cat-1".into(), "Build".into(), true)],
                available: true,
                ..Default::default()
            }),
            total: 3,
            shown: 3,
            ..Default::default()
        };
        let html = scripts(&v);
        for want in [
            r#"id="script-list""#,
            "Uncategorized",
            "×2",
            "unavailable",
            r#"aria-expanded="false""#,
            "Writes",
            r#"value="a&lt;b""#,
            "script_run",
            "script_category_new",
            r#"aria-label="Move Build earlier" disabled"#,
        ] {
            assert!(html.contains(want), "{want}: {html}");
        }
        // A closed category lists no rows; the open one has a remove per row.
        assert_eq!(
            html.matches("Remove from this category\" aria-label")
                .count(),
            2,
            "{html}"
        );
        assert!(script_config(None).contains("Choose a script"));
    }
}

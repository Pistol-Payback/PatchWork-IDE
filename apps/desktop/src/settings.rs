//! The Settings tab and its management pages (Nif Kit's Settings: Preferences, Manage Work
//! Spaces, Plugin Manager with the Load Order); the Scripts tab is `scripts.rs`. This builds
//! each page's view from the session, the preferences (`pw_store::prefs`) and the plugin host; `pw_ui::settings`
//! turns the views into HTML. Every change is saved at once in this copy's data folder.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use pw_store::prefs::{self, Density, Preferences};
use pw_ui::settings::{self as ui, Section};
use pw_ui::Patch;
use serde_json::{json, Value};

use crate::session::{MainTab, Session};

/// What the Settings, Plugins and Scripts pages remember while the window is open.
#[derive(Default)]
pub struct SettingsUi {
    pub section: Section,
    /// The plugin whose native code is being reviewed before Allow.
    pub review: Option<String>,
    /// The Scripts tab (`scripts.rs`).
    pub scripts: crate::scripts::ScriptsUi,
}

impl Session {
    /// The Settings tab: its navigation and the active section.
    pub fn settings_page(&self) -> String {
        let body = match self.settings.section {
            Section::General => ui::general(&self.general_view()),
            Section::Workspace => ui::workspace(&self.workspace_view()),
            Section::Plugins => ui::plugins(&self.plugins_view()),
            Section::Scripts => self.scripts_organization(),
        };
        ui::page(self.settings.section, &body)
    }

    /// The Plugins tab: Settings → Plugins on a page of its own.
    pub fn plugins_page(&self) -> String {
        ui::standalone("Plugins", &ui::plugins(&self.plugins_view()))
    }

    fn general_view(&self) -> ui::General {
        let dir = prefs::data_dir();
        let p = prefs::load();
        ui::General {
            density: p.density.as_str().to_owned(),
            show_diagnostics: p.show_diagnostics,
            hide_invalid_scripts: p.hide_invalid_scripts,
            autosave_minutes: p.autosave_minutes,
            data_dir: dir.display().to_string(),
            prefs_file: dir.join(prefs::FILE).display().to_string(),
            backups_dir: dir.join(pw_store::backups::DIR).display().to_string(),
            data_from_env: std::env::var_os("PW_DATA_DIR").is_some_and(|d| !d.is_empty()),
            error: prefs::read_from(&dir)
                .err()
                .map(|e| format!("{e}: the defaults are used, and saving replaces the file.")),
        }
    }

    fn workspace_view(&self) -> ui::WorkspaceView {
        let p = prefs::load();
        let root = |r: &pw_store::workspace::Root| ui::RootView {
            id: r.id.clone(),
            name: r.name.clone(),
            path: r.path.display().to_string(),
            role: match r.role {
                pw_store::workspace::Role::Primary => "primary".into(),
                pw_store::workspace::Role::Reference => "reference".into(),
            },
            read_only: r.read_only,
            exists: r.exists,
            vcs: r.vcs.clone(),
            remote: r.remote.clone(),
            build: r.build.is_some(),
            acfs: r.architecture.len(),
        };
        let mut groups: Vec<ui::GroupView> = self
            .ws
            .groups
            .iter()
            .map(|g| ui::GroupView {
                name: g.name.clone(),
                description: g.description.clone(),
                roots: self
                    .ws
                    .roots
                    .iter()
                    .filter(|r| r.group == g.name)
                    .map(root)
                    .collect(),
            })
            .collect();
        let ungrouped: Vec<ui::RootView> = self
            .ws
            .roots
            .iter()
            .filter(|r| !self.ws.groups.iter().any(|g| g.name == r.group))
            .map(root)
            .collect();
        if !ungrouped.is_empty() {
            groups.push(ui::GroupView {
                name: "Ungrouped".into(),
                description: String::new(),
                roots: ungrouped,
            });
        }
        ui::WorkspaceView {
            name: self.ws.name.clone(),
            definition: self.ws.file.as_ref().map(|f| f.display().to_string()),
            recent: p
                .recent
                .iter()
                .filter(|r| Some(r.as_path()) != self.ws.file.as_deref())
                .map(|r| ui::Recent {
                    path: r.display().to_string(),
                    exists: r.exists(),
                })
                .collect(),
            groups,
            tests: self.ws.tests.as_ref().map(|t| t.display().to_string()),
            problems: self.ws.problems.clone(),
        }
    }

    fn loaded_ids(&self) -> Vec<&str> {
        self.loaded
            .plugins
            .iter()
            .map(|p| p.manifest.id.as_str())
            .collect()
    }

    fn plugins_view(&self) -> ui::PluginsView {
        let p = prefs::load();
        let loaded = self.loaded_ids();
        let order = p.full_order(loaded.iter().copied());
        // Registered functions, one per name (the newest version).
        let mut seen = BTreeSet::new();
        let functions: Vec<_> = self
            .host
            .functions()
            .into_iter()
            .filter(|f| seen.insert(f.decl.name.clone()))
            .collect();
        let renderers = self.host.render_plugins();
        let of = |plugin: &str| -> (Vec<String>, Vec<String>) {
            (
                functions
                    .iter()
                    .filter(|f| f.plugin == plugin)
                    .map(|f| f.decl.name.clone())
                    .collect(),
                renderers
                    .iter()
                    .filter(|r| r.plugin == plugin)
                    .map(|r| r.id.clone())
                    .collect(),
            )
        };
        let plugins = self
            .loaded
            .plugins
            .iter()
            .map(|lp| {
                let id = &lp.manifest.id;
                let (functions, views) = of(id);
                ui::PluginRow {
                    id: id.clone(),
                    title: lp.manifest.title.clone(),
                    version: lp.manifest.version.clone(),
                    description: lp.manifest.description.clone(),
                    path: lp.path.display().to_string(),
                    block_types: self
                        .loaded
                        .registry
                        .types()
                        .filter(|t| t.plugin == *id)
                        .map(|t| t.id.clone())
                        .collect(),
                    profiles: self
                        .loaded
                        .profiles
                        .iter()
                        .filter(|r| r.plugin == *id)
                        .map(|r| r.id.clone())
                        .collect(),
                    functions,
                    views,
                    natives: self
                        .host
                        .natives()
                        .iter()
                        .filter(|n| n.plugin == *id)
                        .map(|n| ui::NativeRow {
                            component: n.component.clone(),
                            library: n.library.display().to_string(),
                            state: n.state.to_owned(),
                            sha256: n.sha256.clone(),
                            message: n.message.clone(),
                        })
                        .collect(),
                }
            })
            .collect();
        let builtins = self
            .host
            .plugins()
            .iter()
            .filter(|i| !loaded.contains(&i.id.as_str()))
            .map(|i| {
                let (functions, views) = of(&i.id);
                ui::BuiltinRow {
                    id: i.id.clone(),
                    version: i.version.to_string(),
                    functions: functions.len(),
                    views,
                }
            })
            .collect();
        // Every file pattern a view declares (not the catch-all), and every saved one.
        let mut patterns: BTreeSet<String> = renderers
            .iter()
            .flat_map(|r| r.files.iter())
            .map(|f| f.to_lowercase())
            .filter(|f| prefs::valid_pattern(f))
            .collect();
        patterns.extend(p.default_views.keys().cloned());
        let views = patterns
            .into_iter()
            .map(|pattern| {
                let sample = PathBuf::from(format!("file{}", &pattern[1..]));
                let options = self.host.views_for(&sample);
                ui::ViewRow {
                    chosen: p.default_views.get(&pattern).cloned(),
                    winner: options.first().map(|v| v.id.clone()),
                    options: options.into_iter().map(|v| (v.id, v.label)).collect(),
                    pattern,
                }
            })
            .collect();
        let env = std::env::var_os("PW_PLUGIN_DIRS").is_some_and(|d| !d.is_empty());
        let pending_order: Vec<&str> = order
            .iter()
            .map(String::as_str)
            .filter(|id| loaded.contains(id))
            .collect();
        ui::PluginsView {
            folders: ui::Folders {
                source: if env {
                    ui::FolderSource::Env
                } else if p.plugin_dirs.is_empty() {
                    ui::FolderSource::Discovery
                } else {
                    ui::FolderSource::Chosen
                },
                loaded: self
                    .plugin_dirs
                    .iter()
                    .map(|d| d.display().to_string())
                    .collect(),
                chosen: p
                    .plugin_dirs
                    .iter()
                    .map(|d| d.display().to_string())
                    .collect(),
                pending: !p.plugin_dirs.is_empty() && p.plugin_dirs != self.plugin_dirs,
            },
            order_pending: pending_order != loaded,
            order: order
                .iter()
                .map(|id| ui::OrderRow {
                    title: self
                        .loaded
                        .plugins
                        .iter()
                        .find(|lp| lp.manifest.id == *id)
                        .map(|lp| lp.manifest.title.clone()),
                    found: loaded.contains(&id.as_str()),
                    id: id.clone(),
                })
                .collect(),
            builtins,
            plugins,
            views,
            diagnostics: self
                .loaded
                .diagnostics
                .iter()
                .chain(self.host.diagnostics.iter())
                .map(|d| (d.rule.to_owned(), d.subject.clone(), d.message.clone()))
                .collect(),
            review: self.settings.review.clone(),
        }
    }

    /// The page as it stands and the status line, after a change.
    pub fn repage(&self) -> Patch {
        let mut p = Patch::new();
        p.insert("tab-page", self.tab_page());
        p.insert("status", self.status_html());
        p
    }

    /// The General settings the page applies at once (glue sets them on `body`): density, the
    /// Warnings summary, and the autosave interval in minutes (0: off).
    pub fn patch_prefs(&self) -> Patch {
        let p = prefs::load();
        let mut out = Patch::new();
        out.insert(
            "@prefs",
            json!({
                "density": p.density.as_str(),
                "diagnostics": p.show_diagnostics,
                "autosaveMinutes": p.autosave_minutes,
            })
            .to_string(),
        );
        out
    }

    /// Save a preferences change; its error, if any, goes to the status line.
    fn save_prefs(
        &mut self,
        f: impl FnOnce(&mut Preferences) -> Result<(), String>,
    ) -> Result<Preferences, String> {
        let r = prefs::update(f);
        if let Err(e) = &r {
            self.last_error = Some(e.clone());
        }
        r
    }

    pub fn set_settings_section(&mut self, key: &str) -> Patch {
        if let Some(s) = Section::parse(key) {
            self.settings.section = s;
            self.settings.review = None;
        }
        self.repage()
    }

    /// A General setting (`density`, `showDiagnostics`, `autosaveMinutes`), saved and applied.
    pub fn pref_set(&mut self, key: &str, value: &Value) -> Patch {
        let r = self.save_prefs(|p| {
            match key {
                "density" => {
                    p.density = value
                        .as_str()
                        .and_then(Density::parse)
                        .ok_or("density is `compact` or `comfortable`")?;
                }
                "showDiagnostics" => {
                    p.show_diagnostics =
                        value.as_bool().ok_or("showDiagnostics is true or false")?;
                }
                "hideInvalidScripts" => {
                    p.hide_invalid_scripts = value
                        .as_bool()
                        .ok_or("hideInvalidScripts is true or false")?;
                }
                "autosaveMinutes" => {
                    let m = value
                        .as_u64()
                        .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
                        .ok_or("autosaveMinutes is a number of minutes")?;
                    p.autosave_minutes = u32::try_from(m).map_err(|_| "too many minutes")?;
                }
                _ => return Err(format!("no General setting `{key}`")),
            }
            Ok(())
        });
        if r.is_ok() {
            self.notice = Some("Preferences saved".into());
        }
        let mut p = self.repage();
        p.extend(self.patch_prefs());
        p
    }

    /// Remove a Work Space from the recent ones.
    pub fn forget_recent(&mut self, path: &Path) -> Patch {
        let _ = self.save_prefs(|p| {
            p.forget(path);
            Ok(())
        });
        self.repage()
    }

    /// Move plugin `id` by `delta` in the load order (saved; it applies on restart).
    pub fn move_plugin(&mut self, id: &str, delta: i32) -> Patch {
        let loaded: Vec<String> = self.loaded_ids().into_iter().map(str::to_owned).collect();
        let _ = self.save_prefs(|p| {
            p.move_plugin(loaded.iter().map(String::as_str), id, i64::from(delta));
            Ok(())
        });
        self.repage()
    }

    /// Place plugin `id` at index `to` of the load order (a dragged row).
    pub fn place_plugin(&mut self, id: &str, to: usize) -> Patch {
        let loaded: Vec<String> = self.loaded_ids().into_iter().map(str::to_owned).collect();
        let _ = self.save_prefs(|p| {
            p.place_plugin(loaded.iter().map(String::as_str), id, to);
            Ok(())
        });
        self.repage()
    }

    /// Change the plugin folders the preferences name (cleared: discovery).
    pub fn set_plugin_dirs(&mut self, f: impl FnOnce(&mut Vec<PathBuf>)) -> Patch {
        let _ = self.save_prefs(|p| {
            f(&mut p.plugin_dirs);
            Ok(())
        });
        self.repage()
    }

    /// Set (or clear, `None`) the view files like `pattern` (`*.acf`) open in.
    pub fn set_default_view(&mut self, pattern: &str, view: Option<&str>) -> Patch {
        let pattern = pattern.to_lowercase();
        if self
            .save_prefs(|p| p.set_default_view(&pattern, view))
            .is_ok()
        {
            self.notice = Some(match view {
                Some(v) => format!("{pattern} files open in {v}"),
                None => format!("{pattern} files open in the load order's view"),
            });
        }
        if matches!(self.tab, MainTab::Plugins | MainTab::Settings) {
            return self.repage();
        }
        let mut p = Patch::new();
        p.insert("status", self.status_html());
        p
    }

    /// Show (or close, `None`) the review of a plugin's native code before Allow.
    pub fn consent_review(&mut self, plugin: Option<&str>) -> Patch {
        self.settings.review = plugin.map(str::to_owned);
        self.repage()
    }

    /// The user's Allow or Deny on a plugin's native code; the review closes.
    pub fn decide_plugin(&mut self, plugin: &str, allow: bool) -> Patch {
        self.settings.review = None;
        let mut p = self.admit_plugin(plugin, allow);
        p.extend(self.repage());
        p
    }

    // ---- Autosave ----------------------------------------------------------------------------

    /// The code tabs with unsaved changes, for the glue to send their drafts (`@backup`).
    pub fn autosave_due(&self) -> Patch {
        let dirty: Vec<&Path> = self
            .code_tabs
            .iter()
            .filter(|t| t.dirty)
            .map(|t| t.path.as_path())
            .collect();
        let mut p = Patch::new();
        if !dirty.is_empty() && prefs::load().autosave_minutes > 0 {
            p.insert("@backup", json!(dirty).to_string());
        }
        p
    }

    /// Back up one draft (never over the file, never marking it saved).
    pub fn autosave_write(&mut self, path: &Path, source: &str) -> Patch {
        let open = self.code_tabs.iter().any(|t| t.dirty && t.path == path);
        if open {
            let at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            match pw_store::backups::write(&prefs::data_dir(), path, source, at) {
                Ok(_) => {
                    self.notice = Some(format!(
                        "Backed up {}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ))
                }
                Err(e) => self.last_error = Some(e),
            }
        }
        let mut p = Patch::new();
        p.insert("status", self.status_html());
        p
    }
}

//! The Settings tab and its management pages (Nif Kit's Settings: Preferences, Manage Work
//! Spaces, Plugin Manager with the Load Order, and the script browser with its configuration).
//! This builds each page's view from the session, the preferences (`pw_store::prefs`), the
//! script categories (`pw_store::script_categories`) and the plugin host; `pw_ui::settings`
//! turns the views into HTML. Every change is saved at once in this copy's data folder.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use pw_store::prefs::{self, Density, Preferences};
use pw_store::script_categories::{self as cats, Categories};
use pw_ui::settings::{self as ui, Section};
use pw_ui::Patch;
use serde_json::{json, Value};

use crate::session::{MainTab, Session};

/// What the Settings, Plugins and Scripts pages remember while the window is open.
#[derive(Debug, Default)]
pub struct SettingsUi {
    pub section: Section,
    /// The plugin whose native code is being reviewed before Allow.
    pub review: Option<String>,
    /// The selected script (a function name) and the arguments typed for it.
    pub script: Option<String>,
    pub args: BTreeMap<String, String>,
    /// The script filter text and the plugins it is narrowed to (none: all).
    pub query: String,
    pub sources: BTreeSet<String>,
    /// Collapsed categories, by id.
    pub closed: HashSet<String>,
    /// The category name typed so far.
    pub draft: String,
}

/// The value typed for a parameter, as its type wants it; `None` when it does not parse.
fn arg_value(ty: pw_host::ParamType, text: &str) -> Option<Value> {
    use pw_host::ParamType as T;
    Some(match ty {
        T::Int => Value::from(text.trim().parse::<i64>().ok()?),
        T::Bool => match text.trim() {
            "true" | "yes" | "1" => Value::Bool(true),
            "false" | "no" | "0" => Value::Bool(false),
            _ => return None,
        },
        T::List => Value::Array(
            text.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| Value::String(s.to_owned()))
                .collect(),
        ),
        T::Text | T::Path | T::Block => Value::String(text.to_owned()),
    })
}

fn type_name(ty: pw_host::ParamType) -> &'static str {
    use pw_host::ParamType as T;
    match ty {
        T::Text => "text",
        T::Path => "path",
        T::Block => "block",
        T::Int => "integer",
        T::Bool => "true / false",
        T::List => "list, comma-separated",
    }
}

/// The scripts a filter shows: a function passes when its plugin is among `sources` (or none
/// are checked) and its name or description holds every word of `query` (case-insensitive).
pub fn passes(query: &str, sources: &BTreeSet<String>, f: &pw_host::FunctionInfo) -> bool {
    if !sources.is_empty() && !sources.contains(&f.plugin) {
        return false;
    }
    let hay = format!("{} {}", f.decl.name, f.decl.description).to_lowercase();
    query
        .split_whitespace()
        .all(|w| hay.contains(&w.to_lowercase()))
}

impl Session {
    /// The registered functions, one per name (the newest version), in name order.
    fn scripts(&self) -> Vec<pw_host::FunctionInfo> {
        let mut seen = BTreeSet::new();
        let mut out: Vec<_> = self
            .host
            .functions()
            .into_iter()
            .filter(|f| seen.insert(f.decl.name.clone()))
            .collect();
        out.sort_by(|a, b| a.decl.name.cmp(&b.decl.name));
        out
    }

    /// The Settings tab: its navigation and the active section.
    pub fn settings_page(&self) -> String {
        let body = match self.settings.section {
            Section::General => ui::general(&self.general_view()),
            Section::Workspace => ui::workspace(&self.workspace_view()),
            Section::Plugins => ui::plugins(&self.plugins_view()),
            Section::Scripts => ui::scripts(&self.scripts_view()),
        };
        ui::page(self.settings.section, &body)
    }

    /// The Plugins tab: Settings → Plugins on a page of its own.
    pub fn plugins_page(&self) -> String {
        ui::standalone("Plugins", &ui::plugins(&self.plugins_view()))
    }

    /// The Scripts tab: Settings → Scripts on a page of its own.
    pub fn scripts_page(&self) -> String {
        ui::standalone("Scripts", &ui::scripts(&self.scripts_view()))
    }

    fn general_view(&self) -> ui::General {
        let dir = prefs::data_dir();
        let p = prefs::load();
        ui::General {
            density: p.density.as_str().to_owned(),
            show_diagnostics: p.show_diagnostics,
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
        let functions = self.scripts();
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
                    version: i.version.clone(),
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

    fn scripts_view(&self) -> ui::ScriptsView {
        let (record, error) = match cats::load() {
            Ok(c) => (c, None),
            Err(e) => (Categories::default(), Some(e)),
        };
        let scripts = self.scripts();
        let st = &self.settings;
        let find = |r: &str| scripts.iter().find(|f| f.decl.name == r);
        let row = |r: &str| {
            let f = find(r);
            ui::ScriptRow {
                reference: r.to_owned(),
                plugin: f.map_or_else(
                    || r.split(':').next().unwrap_or("").to_owned(),
                    |f| f.plugin.clone(),
                ),
                description: f.map(|f| f.decl.description.clone()).unwrap_or_default(),
                available: f.is_some(),
                memberships: record.memberships(r),
                selected: st.script.as_deref() == Some(r),
            }
        };
        // An unavailable reference passes the filters on its name and plugin alone.
        let shows = |r: &str| match find(r) {
            Some(f) => passes(&st.query, &st.sources, f),
            None => {
                let plugin = r.split(':').next().unwrap_or("");
                (st.sources.is_empty() || st.sources.contains(plugin))
                    && st
                        .query
                        .split_whitespace()
                        .all(|w| r.to_lowercase().contains(&w.to_lowercase()))
            }
        };
        let categories = record
            .categories
            .iter()
            .map(|c| ui::CategoryView {
                id: c.id.clone(),
                title: c.title.clone(),
                open: !st.closed.contains(&c.id),
                rows: c
                    .scripts
                    .iter()
                    .filter(|r| shows(r))
                    .map(|r| row(r))
                    .collect(),
                total: c.scripts.len(),
            })
            .collect();
        let uncategorized: Vec<ui::ScriptRow> = record
            .uncategorized(scripts.iter().map(|f| f.decl.name.as_str()))
            .into_iter()
            .filter(|r| shows(r))
            .map(row)
            .collect();
        let sources: BTreeSet<&str> = scripts.iter().map(|f| f.plugin.as_str()).collect();
        let selected = st.script.as_deref().map(|r| {
            let f = find(r);
            ui::ScriptConfig {
                reference: r.to_owned(),
                plugin: f.map(|f| f.plugin.clone()).unwrap_or_default(),
                description: f.map(|f| f.decl.description.clone()).unwrap_or_default(),
                effects: match f.map(|f| f.decl.effects) {
                    Some(pw_host::Effects::Write) => "write".into(),
                    _ => "read".into(),
                },
                returns: f.map(|f| f.decl.returns.clone()).unwrap_or_default(),
                params: f
                    .map(|f| {
                        f.decl
                            .params
                            .iter()
                            .map(|p| ui::ParamView {
                                name: p.name.clone(),
                                ty: type_name(p.ty).into(),
                                required: p.required,
                                description: p.description.clone(),
                                value: st.args.get(&p.name).cloned().unwrap_or_default(),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                actions: f
                    .map(|f| {
                        f.decl
                            .actions
                            .iter()
                            .map(|a| (a.label.clone(), a.applies_to.clone()))
                            .collect()
                    })
                    .unwrap_or_default(),
                membership: record
                    .categories
                    .iter()
                    .map(|c| {
                        (
                            c.id.clone(),
                            c.title.clone(),
                            c.scripts.iter().any(|s| s == r),
                        )
                    })
                    .collect(),
                available: f.is_some(),
                running: self.jobs.iter().any(|j| j.label == r),
            }
        });
        ui::ScriptsView {
            shown: scripts
                .iter()
                .filter(|f| passes(&st.query, &st.sources, f))
                .count(),
            total: scripts.len(),
            categories,
            uncategorized,
            sources: sources
                .into_iter()
                .map(|p| (p.to_owned(), st.sources.contains(p)))
                .collect(),
            query: st.query.clone(),
            draft: st.draft.clone(),
            selected,
            error,
            store_file: prefs::data_dir().join(cats::FILE).display().to_string(),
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

    // ---- Scripts -----------------------------------------------------------------------------

    /// Commit a change to the script categories (refused when another window changed them).
    fn edit_categories(
        &mut self,
        f: impl FnOnce(&Categories) -> Result<Categories, String>,
    ) -> Patch {
        let r = cats::load()
            .and_then(|c| f(&c))
            .and_then(|n| cats::commit(&n));
        if let Err(e) = r {
            self.last_error = Some(e);
        }
        self.repage()
    }

    pub fn script_select(&mut self, reference: &str) -> Patch {
        if self.settings.script.as_deref() != Some(reference) {
            self.settings.args.clear();
        }
        self.settings.script = Some(reference.to_owned());
        self.repage()
    }

    /// The filter text: only the list is replaced, so the filter keeps focus.
    pub fn script_query(&mut self, query: &str) -> Patch {
        self.settings.query = query.chars().take(256).collect();
        let mut p = Patch::new();
        p.insert(
            "@fragment",
            json!({ "id": "script-list", "html": ui::script_list(&self.scripts_view()) })
                .to_string(),
        );
        p
    }

    pub fn script_filter(&mut self, plugin: &str) -> Patch {
        if !self.settings.sources.remove(plugin) {
            self.settings.sources.insert(plugin.to_owned());
        }
        self.repage()
    }

    /// Text typed into a field the page keeps (nothing is replaced while typing).
    pub fn script_draft(&mut self, name: &str) -> Patch {
        self.settings.draft = name.chars().take(cats::MAX_TITLE).collect();
        Patch::new()
    }

    pub fn script_arg(&mut self, name: &str, value: &str) -> Patch {
        if self.settings.args.len() < 64 || self.settings.args.contains_key(name) {
            self.settings
                .args
                .insert(name.to_owned(), value.chars().take(4096).collect());
        }
        Patch::new()
    }

    pub fn script_category_new(&mut self) -> Patch {
        let title = std::mem::take(&mut self.settings.draft);
        self.edit_categories(|c| c.create(&title).map(|(n, _)| n))
    }

    pub fn script_category_rename(&mut self, id: &str) -> Patch {
        let title = self.settings.draft.clone();
        if title.trim().is_empty() {
            self.last_error = Some("type the new name in the category name field first".into());
            return self.repage();
        }
        self.settings.draft.clear();
        self.edit_categories(|c| c.rename(id, &title))
    }

    pub fn script_category_delete(&mut self, id: &str) -> Patch {
        self.edit_categories(|c| Ok(c.delete(&[id])))
    }

    pub fn script_category_move(&mut self, id: &str, delta: i64) -> Patch {
        self.edit_categories(|c| Ok(c.shift(id, delta)))
    }

    pub fn script_category_toggle(&mut self, id: &str) -> Patch {
        if !self.settings.closed.remove(id) {
            self.settings.closed.insert(id.to_owned());
        }
        self.repage()
    }

    /// Add `reference` to category `category`, or take it out.
    pub fn script_membership(&mut self, reference: &str, category: &str, member: bool) -> Patch {
        self.edit_categories(|c| {
            if member {
                c.transfer(&[reference], None, category, false)
            } else {
                Ok(c.remove(category, &[reference]))
            }
        })
    }

    /// A category per plugin holding its functions (`plugin`: one; `None`: every plugin).
    pub fn script_seed(&mut self, plugin: Option<&str>) -> Patch {
        let scripts = self.scripts();
        let mut plugins: Vec<String> = scripts.iter().map(|f| f.plugin.clone()).collect();
        plugins.dedup();
        let groups: Vec<(String, Vec<String>)> = plugins
            .into_iter()
            .filter(|p| plugin.is_none_or(|x| x == p))
            .map(|p| {
                let title = self
                    .loaded
                    .plugins
                    .iter()
                    .find(|lp| lp.manifest.id == p)
                    .map_or_else(|| p.clone(), |lp| lp.manifest.title.clone());
                let refs = scripts
                    .iter()
                    .filter(|f| f.plugin == p)
                    .map(|f| f.decl.name.clone())
                    .collect();
                (title, refs)
            })
            .collect();
        self.edit_categories(|c| c.seed(&groups, false))
    }

    /// Run the selected script with the arguments typed, like `patchwork call` (a job whose
    /// output goes to the console).
    pub fn script_run(&mut self, reference: &str) -> Patch {
        let Some(f) = self
            .scripts()
            .into_iter()
            .find(|f| f.decl.name == reference)
        else {
            self.last_error = Some(format!("no loaded plugin registers `{reference}`"));
            return self.repage();
        };
        let mut args = serde_json::Map::new();
        for p in &f.decl.params {
            let text = self.settings.args.get(&p.name).map_or("", String::as_str);
            if text.trim().is_empty() {
                if p.required {
                    self.last_error = Some(format!("`{}` needs a value", p.name));
                    return self.repage();
                }
                continue;
            }
            match arg_value(p.ty, text) {
                Some(v) => {
                    args.insert(p.name.clone(), v);
                }
                None => {
                    self.last_error = Some(format!(
                        "`{}` takes {}, not `{text}`",
                        p.name,
                        type_name(p.ty)
                    ));
                    return self.repage();
                }
            }
        }
        let mut p = self.run_action(reference, Value::Object(args));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn function(plugin: &str, name: &str, description: &str) -> pw_host::FunctionInfo {
        pw_host::FunctionInfo {
            plugin: plugin.into(),
            decl: pw_host::FunctionDecl {
                name: name.into(),
                version: 1,
                description: description.into(),
                params: vec![],
                returns: String::new(),
                effects: pw_host::Effects::Read,
                actions: vec![],
            },
        }
    }

    // Nif Kit script organization: checked sources match by union (none checked: all); text
    // narrows by intersection.
    #[test]
    fn filters_combine_sources_and_text() {
        let f = function("acf", "acf:set", "Set a block field");
        let none = BTreeSet::new();
        let acf: BTreeSet<String> = ["acf".to_owned()].into();
        let other: BTreeSet<String> = ["patchwork".to_owned()].into();
        assert!(passes("", &none, &f));
        assert!(passes("BLOCK set", &acf, &f));
        assert!(!passes("block", &other, &f));
        assert!(!passes("block missing", &none, &f));
    }

    #[test]
    fn arguments_parse_by_their_type() {
        use pw_host::ParamType as T;
        assert_eq!(arg_value(T::Int, " 42 "), Some(json!(42)));
        assert_eq!(arg_value(T::Int, "x"), None);
        assert_eq!(arg_value(T::Bool, "yes"), Some(json!(true)));
        assert_eq!(arg_value(T::Bool, "maybe"), None);
        assert_eq!(arg_value(T::List, "a, b,,c"), Some(json!(["a", "b", "c"])));
        assert_eq!(arg_value(T::Path, "a b"), Some(json!("a b")));
    }
}

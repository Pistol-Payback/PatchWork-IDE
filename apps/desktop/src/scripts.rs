//! The Scripts tab (Nif Kit's Batch workspace; `docs/contracts/patchscript.md`,
//! `docs/contracts/ui-workspace.md`): PatchScript scripts from the plugins' `scripts`
//! components and the user's saved copies, browsed by category, configured in Batch
//! Configuration and read or edited in the shared editor. Runs go through the host
//! (`pw_host::scripts`): each document on a private candidate, applied only on Apply, through
//! its mount. `pw_ui::scripts` turns the views into HTML.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use pw_host::scripts::{self as host, DocumentRun, HostFunctions, RunOn, Scripts};
use pw_plugins::Loaded;
use pw_script::catalogue::{self, Action, ActionScope};
use pw_store::script_categories::{self as cats, Categories};
use pw_store::workspace::Workspace;
use pw_ui::console::Level;
use pw_ui::scripts::{self as ui, InputKind, Pane, Part};
use pw_ui::Patch;
use serde_json::{json, Map, Value};

use crate::session::{MainTab, Session};

/// A category being named in the browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Naming {
    New,
    Rename(String),
}

/// What the Scripts tab remembers while the window is open.
#[derive(Default)]
pub struct ScriptsUi {
    /// The catalogue, loaded when the tab is first shown and after plugins reload.
    pub scripts: Option<Scripts>,
    pub pane: Pane,
    pub part: Part,
    /// The chosen script (an action id).
    pub selected: Option<String>,
    /// Input values for the chosen script (the argument wire: strings, booleans, arrays,
    /// records), the ones the user changed, and the Configure handler's choices and reports.
    pub values: Map<String, Value>,
    pub edited: BTreeSet<String>,
    pub choices: Vec<(String, Vec<(String, String)>)>,
    pub configure_reports: Vec<String>,
    /// The last Validate's diagnostics, as lines.
    pub diagnostics: Vec<String>,
    pub query: String,
    pub plugins: BTreeSet<String>,
    pub types: BTreeSet<String>,
    pub filters_open: bool,
    pub closed: HashSet<String>,
    pub naming: Option<Naming>,
    pub draft: String,
    /// A run's changed documents, waiting for Apply, and the documents that failed.
    pub pending: Vec<DocumentRun>,
    pub failed: Vec<(String, String)>,
    /// The last applied run: (file, bytes before, bytes written), for Undo.
    pub undo: Vec<(PathBuf, Vec<u8>, Vec<u8>)>,
    /// The run in progress, off the UI thread; one at a time.
    pub running: Option<Running>,
    /// The reference clipboard: a script, and the category a cut takes it out of.
    pub clip: Option<(String, Option<String>)>,
    /// Editor documents this tab opened, and the ones with unsaved edits.
    pub open_docs: BTreeSet<String>,
    pub dirty: BTreeSet<String>,
}

/// A run in progress: its Cancel flag and how far it got.
#[derive(Debug, Clone)]
pub struct Running {
    pub cancel: Arc<AtomicBool>,
    pub finished: usize,
    pub total: usize,
}

/// Everything a run needs off the UI thread. Taken from the session by the command that starts
/// it; [`ScriptJob::run`] gives back a [`ScriptDone`] for [`Session::script_finished`].
pub struct ScriptJob {
    host: Arc<pw_host::Host>,
    loaded: Arc<Loaded>,
    ws: Workspace,
    plugin_dirs: Vec<PathBuf>,
    root: PathBuf,
    namespace: pw_script::Namespace,
    source: String,
    arguments: pw_script::Arguments,
    scope: ActionScope,
    structural: bool,
    execute: bool,
    label: String,
    limits: pw_script::Limits,
    requires: Vec<(String, String)>,
    block_types: Option<Vec<String>>,
    /// `(document, selected blocks)`, as Run captured them; `None` is the scratch document.
    targets: Vec<(Option<PathBuf>, Vec<String>)>,
    pub cancel: Arc<AtomicBool>,
}

/// A run's result on its way back to the session.
pub struct ScriptDone {
    batch: pw_host::scripts::BatchRun,
    targets: Vec<Option<PathBuf>>,
    label: String,
}

impl ScriptJob {
    /// The run, on the calling thread. Nothing is written.
    pub fn run(self, progress: &(dyn Fn(&pw_script::Progress) + Sync)) -> ScriptDone {
        let ctx = pw_host::Context {
            workspace: &self.ws,
            plugins: &self.loaded,
            plugin_dirs: &self.plugin_dirs,
            cwd: &self.root,
            invocation: pw_host::Invocation::top().with_cancel(self.cancel.clone()),
        };
        let functions = HostFunctions {
            host: &self.host,
            ctx: Some(&ctx),
        };
        let env = pw_script::Env {
            registry: &self.loaded.registry,
            functions: &functions,
            namespace: &self.namespace,
            execute: self.execute,
        };
        let mut options = pw_script::Options::new(&self.limits, &self.cancel);
        options.progress = Some(progress);
        options.requires = &self.requires;
        options.block_types = self.block_types.as_deref();
        let targets: Vec<RunOn> = self
            .targets
            .iter()
            .map(|(path, selected)| match (path, self.scope) {
                (None, _) => RunOn::Scratch,
                (Some(p), ActionScope::Block) if selected.is_empty() => {
                    RunOn::AllBlocks { path: p }
                }
                (Some(p), ActionScope::Block) => RunOn::Blocks { path: p, selected },
                (Some(p), _) => RunOn::File { path: p, selected },
            })
            .collect();
        let batch = host::run_documents(
            &self.source,
            &self.arguments,
            targets,
            &env,
            &self.loaded,
            &self.ws,
            options,
            self.structural,
        );
        host::record_console(&self.ws, &self.label, &batch, &self.root);
        ScriptDone {
            batch,
            targets: self.targets.iter().map(|(p, _)| p.clone()).collect(),
            label: self.label.clone(),
        }
    }
}

/// The data folder's saved scripts.
pub fn saved_dir() -> PathBuf {
    pw_store::prefs::data_dir().join("scripts")
}

/// The editor document id for a script's source or form.
fn doc_id(reference: &str, part: Part) -> String {
    match part {
        Part::Script => format!("script:{reference}"),
        Part::Form => format!("script-form:{reference}"),
    }
}

/// Whether an editor document id is one of the Scripts tab's (not a code tab's file).
pub fn is_script_doc(id: &Path) -> bool {
    let s = id.to_string_lossy();
    s.starts_with("script:") || s.starts_with("script-form:")
}

/// How an input of declared type `ty` is edited.
fn kind_of(ty: &str, structs: &[pw_script::inputs::StructMetadata]) -> InputKind {
    let scalar = |t: &str| match t {
        "int" => InputKind::Int,
        "float" => InputKind::Float,
        "bool" => InputKind::Bool,
        _ => InputKind::Text,
    };
    match ty.strip_prefix("array<") {
        Some(rest) => {
            let entry = rest.split([',', '>']).next().unwrap_or("").trim();
            match structs.iter().find(|s| s.name == entry) {
                Some(s) => InputKind::Records(
                    s.fields
                        .iter()
                        .map(|f| (f.name.clone(), scalar(&f.kind)))
                        .collect(),
                ),
                None => InputKind::List(Box::new(scalar(entry))),
            }
        }
        None => scalar(ty),
    }
}

/// An empty entry for a list input: `""`, `false`, or a record of its fields.
fn empty_entry(kind: &InputKind) -> Value {
    match kind {
        InputKind::Records(fields) => Value::Object(
            fields
                .iter()
                .map(|(f, k)| {
                    (
                        f.clone(),
                        if *k == InputKind::Bool {
                            json!(false)
                        } else {
                            json!("")
                        },
                    )
                })
                .collect(),
        ),
        InputKind::List(e) if **e == InputKind::Bool => json!(false),
        _ => json!(""),
    }
}

/// The values a run sends: what is set, leaving out empty text for non-text scalars so their
/// defaults apply (the wire never carries a raw number).
fn wire(values: &Map<String, Value>, meta: &pw_script::ScriptMetadata) -> Value {
    let mut out = Map::new();
    for i in &meta.inputs {
        match values.get(&i.name) {
            Some(Value::String(s)) if s.is_empty() && i.kind != "string" => {}
            Some(v) => {
                out.insert(i.name.clone(), v.clone());
            }
            None => {}
        }
    }
    Value::Object(out)
}

impl Session {
    /// The catalogue, loading it (and seeding the plugins' pack categories once) on first use.
    pub fn ensure_scripts(&mut self) {
        if self.settings.scripts.scripts.is_some() {
            return;
        }
        let s = host::load(&self.loaded, &self.host, Some(&saved_dir()));
        // Nif Kit: seed pack groups once; later scripts start Uncategorized.
        if let Ok(c) = cats::load() {
            if !c.initialized {
                let groups = pack_groups(&s.catalogue.actions);
                if let Ok(next) = c.seed(&groups, true) {
                    let _ = cats::commit(&next);
                }
            }
        }
        self.settings.scripts.scripts = Some(s);
    }

    /// Forget the catalogue (plugins reloaded, a copy saved): it loads again when needed.
    pub fn reload_scripts(&mut self) {
        self.settings.scripts.scripts = None;
        self.ensure_scripts();
    }

    /// Whether the catalogue holds script `id` (loading it first).
    #[cfg(test)]
    pub fn ensure_scripts_has(&mut self, id: &str) -> bool {
        self.ensure_scripts();
        self.action(id).is_some()
    }

    fn action(&self, id: &str) -> Option<&Action> {
        self.settings.scripts.scripts.as_ref()?.catalogue.get(id)
    }

    fn meta(&self, id: &str) -> Option<&pw_script::ScriptMetadata> {
        self.settings.scripts.scripts.as_ref()?.metadata.get(id)
    }

    /// The block types of the open ACF's selection.
    fn selection_types(&self) -> Vec<String> {
        let Some(d) = self.doc.as_ref() else {
            return vec![];
        };
        let mut out: Vec<String> = d
            .selection
            .iter()
            .filter_map(|id| d.acf.blocks().find(|b| b.id == id))
            .map(|b| b.ty.to_owned())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// The scope Run captures, in words, and what it runs on.
    fn script_scope(&self, scope: ActionScope) -> (String, String) {
        if scope == ActionScope::Run {
            return ("runs once, whatever is selected".into(), "Run".into());
        }
        match self.doc.as_ref() {
            Some(d) => {
                let name = d
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                match d.selection.len() {
                    0 => (format!("every block of {name}"), format!("Run on {name}")),
                    1 => (
                        format!("1 selected block in {name}"),
                        "Run on 1 selected block".into(),
                    ),
                    n => (
                        format!("{n} selected blocks in {name}"),
                        format!("Run on {n} selected blocks"),
                    ),
                }
            }
            None => {
                let n = self.files.len();
                (
                    format!("every ACF of the Work Space ({n})"),
                    format!("Run on {n} ACF files"),
                )
            }
        }
    }

    fn row(&self, a: &Action, records: &Categories) -> ui::ScriptRow {
        ui::ScriptRow {
            reference: a.id.to_owned(),
            title: a.title.clone(),
            pack: a.pack.clone(),
            description: a.description.clone(),
            scope: a.scope.keyword().into(),
            available: true,
            memberships: records.memberships(&a.id),
            selected: self.settings.scripts.selected.as_deref() == Some(&a.id),
        }
    }

    /// Whether an action passes the filters: checked plugins (union), checked types (union, with
    /// `All`), and every word of the search.
    fn passes(&self, a: &Action) -> bool {
        let st = &self.settings.scripts;
        let plugin_ok = st.plugins.is_empty() || st.plugins.contains(&a.plugin);
        let type_ok = st.types.is_empty()
            || a.block_types
                .iter()
                .any(|t| t == catalogue::ALL || st.types.contains(t));
        let hay = format!("{} {} {}", a.title, a.description, a.id).to_lowercase();
        plugin_ok
            && type_ok
            && st
                .query
                .split_whitespace()
                .all(|w| hay.contains(&w.to_lowercase()))
    }

    fn browser_view(&self) -> ui::ScriptsView {
        let st = &self.settings.scripts;
        let (records, error) = match cats::load() {
            Ok(c) => (c, None),
            Err(e) => (Categories::default(), Some(e)),
        };
        let Some(s) = st.scripts.as_ref() else {
            return ui::ScriptsView::default();
        };
        let actions = &s.catalogue.actions;
        let types = self.selection_types();
        let reg = &self.loaded.registry;
        let recommended: Vec<&Action> = actions
            .iter()
            .filter(|a| self.passes(a))
            .filter(|a| {
                if types.is_empty() {
                    a.block_types.iter().any(|t| t == catalogue::ALL)
                } else {
                    a.matches(&types, |t, anc| reg.matches(t, anc))
                }
            })
            .collect();
        let rec_ids: BTreeSet<&str> = recommended.iter().map(|a| a.id.as_str()).collect();
        let categories = records
            .categories
            .iter()
            .map(|c| ui::CategoryView {
                id: c.id.to_owned(),
                title: c.title.clone(),
                open: !st.closed.contains(&c.id),
                rows: c
                    .scripts
                    .iter()
                    .filter(|r| !rec_ids.contains(r.as_str()))
                    .filter_map(|r| match s.catalogue.get(r) {
                        Some(a) if self.passes(a) => Some(self.row(a, &records)),
                        Some(_) => None,
                        // A reference that went away stays, marked (shown unless filtered).
                        None if st.plugins.is_empty() && st.types.is_empty() => {
                            Some(ui::ScriptRow {
                                reference: r.clone(),
                                title: r.clone(),
                                available: false,
                                memberships: records.memberships(r),
                                ..Default::default()
                            })
                        }
                        None => None,
                    })
                    .collect(),
                total: c.scripts.len(),
            })
            .collect();
        let uncategorized = actions
            .iter()
            .filter(|a| records.memberships(&a.id) == 0 && !rec_ids.contains(a.id.as_str()))
            .filter(|a| self.passes(a))
            .map(|a| self.row(a, &records))
            .collect();
        let mut plugin_keys: Vec<(String, String)> = vec![];
        for a in actions {
            if !plugin_keys.iter().any(|(k, _)| *k == a.plugin) {
                let label = if a.plugin == "saved" {
                    "Saved copies".to_owned()
                } else {
                    a.plugin.clone()
                };
                plugin_keys.push((a.plugin.clone(), label));
            }
        }
        let mut all_types: BTreeSet<&str> = BTreeSet::new();
        for a in actions {
            all_types.extend(
                a.block_types
                    .iter()
                    .map(String::as_str)
                    .filter(|t| *t != catalogue::ALL),
            );
        }
        ui::ScriptsView {
            recommended_for: match (self.doc.as_ref(), types.len()) {
                (Some(d), n) if n > 0 => format!(
                    "{} selected block{}",
                    d.selection.len(),
                    if d.selection.len() == 1 { "" } else { "s" }
                ),
                _ => "nothing selected: scripts tagged All".into(),
            },
            recommended: recommended.iter().map(|a| self.row(a, &records)).collect(),
            categories,
            uncategorized,
            closed: st.closed.iter().cloned().collect(),
            filters: ui::Filters {
                plugins: plugin_keys
                    .into_iter()
                    .map(|(k, l)| {
                        let on = st.plugins.contains(&k);
                        (k, l, on)
                    })
                    .collect(),
                types: all_types
                    .into_iter()
                    .map(|t| (t.to_owned(), st.types.contains(t)))
                    .collect(),
            },
            filters_open: st.filters_open,
            naming: st.naming.as_ref().map(|n| {
                (
                    match n {
                        Naming::New => "New category".to_owned(),
                        Naming::Rename(id) => format!(
                            "Rename {}",
                            records
                                .categories
                                .iter()
                                .find(|c| &c.id == id)
                                .map_or(id.as_str(), |c| c.title.as_str())
                        ),
                    },
                    st.draft.clone(),
                )
            }),
            query: st.query.clone(),
            problems: if pw_store::prefs::load().hide_invalid_scripts {
                vec![]
            } else {
                (s.catalogue.problems.iter())
                    .map(|p| (p.plugin.clone(), p.message.clone()))
                    .collect()
            },
            error,
            total: actions.len(),
            shown: actions.iter().filter(|a| self.passes(a)).count(),
        }
    }

    fn input_views(&self, meta: &pw_script::ScriptMetadata) -> Vec<ui::InputView> {
        let st = &self.settings.scripts;
        meta.inputs
            .iter()
            .map(|i| ui::InputView {
                name: i.name.clone(),
                ty: i.kind.clone(),
                kind: kind_of(&i.kind, &meta.structs),
                required: i.required,
                value: st.values.get(&i.name).cloned().unwrap_or(Value::Null),
                choices: st
                    .choices
                    .iter()
                    .find(|(n, _)| *n == i.name)
                    .map(|(_, c)| c.clone())
                    .unwrap_or_default(),
                edited: st.edited.contains(&i.name),
            })
            .collect()
    }

    fn config_view(&self) -> Option<ui::ConfigView> {
        let st = &self.settings.scripts;
        let id = st.selected.as_deref()?;
        let a = self.action(id)?;
        let meta = self.meta(id);
        let (target, run_label) = self.script_scope(a.scope);
        let inputs = meta.map(|m| self.input_views(m)).unwrap_or_default();
        let (form_html, other) = match (&a.form, meta) {
            (Some(form), Some(m)) => self.bound_form(a, m, form, &inputs),
            _ => (None, vec![]),
        };
        let mut diagnostics = st.diagnostics.clone();
        if meta.is_none() && diagnostics.is_empty() {
            diagnostics.push(
                "This script does not validate: open Scripts and Validate to see why.".into(),
            );
        }
        Some(ui::ConfigView {
            reference: a.id.to_owned(),
            title: a.title.clone(),
            pack: a.pack.clone(),
            description: a.description.clone(),
            scope: a.scope.keyword().into(),
            saved: !a.read_only,
            diagnostics,
            inputs,
            form_html,
            other,
            target,
            run_label,
            can_run: meta.is_some() && st.pending.is_empty(),
            running: st.running.as_ref().map(|r| (r.finished, r.total)),
            undecided: self.script_undecided(a),
            pending: (!st.pending.is_empty() || !st.failed.is_empty()).then(|| ui::PendingView {
                documents: st
                    .pending
                    .iter()
                    .map(|r| (self.display_path(&r.path), r.summary()))
                    .collect(),
                failed: st.failed.clone(),
            }),
            undo: st
                .undo
                .iter()
                .map(|(p, _, _)| self.display_path(p))
                .collect(),
            configure_reports: st.configure_reports.clone(),
        })
    }

    /// The script's HTML form, sanitized and bound to the current values, and the inputs it
    /// does not bind; `None` (generated controls) when the form does not check.
    fn bound_form(
        &self,
        a: &Action,
        meta: &pw_script::ScriptMetadata,
        form: &str,
        inputs: &[ui::InputView],
    ) -> (Option<String>, Vec<String>) {
        let functions = HostFunctions {
            host: &self.host,
            ctx: None,
        };
        let Some(s) = self.settings.scripts.scripts.as_ref() else {
            return (None, vec![]);
        };
        let env = pw_script::Env {
            registry: &self.loaded.registry,
            functions: &functions,
            namespace: &s.namespace,
            execute: false,
        };
        let args = wire(&self.settings.scripts.values, meta).to_string();
        let checked = pw_script::check_inputs_html(&a.source, &args, form, &env);
        let Some(html) = checked.form_html.as_deref() else {
            return (None, vec![]);
        };
        let lists: BTreeMap<String, String> = inputs
            .iter()
            .filter(|i| matches!(i.kind, InputKind::List(_) | InputKind::Records(_)))
            .map(|i| (i.name.clone(), ui::input_control(i)))
            .collect();
        let rendered = pw_script::form_html::render(
            html,
            &self.settings.scripts.values,
            &self.settings.scripts.choices,
            &|name: &str| lists.get(name).cloned().unwrap_or_default(),
        );
        (Some(rendered), checked.other_inputs.clone())
    }

    fn display_path(&self, p: &Path) -> String {
        self.ws
            .roots
            .iter()
            .find_map(|r| {
                p.strip_prefix(&r.path)
                    .ok()
                    .map(|x| format!("{}/{}", r.id, x.to_string_lossy().replace('\\', "/")))
            })
            .unwrap_or_else(|| p.display().to_string())
    }

    fn source_bar_view(&self) -> Option<ui::SourceBar> {
        let st = &self.settings.scripts;
        let a = self.action(st.selected.as_deref()?)?;
        let path = match st.part {
            Part::Script => Some(&a.source_path),
            Part::Form => a.form_path.as_ref(),
        };
        Some(ui::SourceBar {
            reference: a.id.to_owned(),
            title: a.title.clone(),
            part: st.part,
            read_only: a.read_only,
            dirty: st.dirty.contains(&doc_id(&a.id, st.part)),
            has_form: a.form.is_some(),
            path: path
                .map(|p: &PathBuf| p.display().to_string())
                .unwrap_or_default(),
        })
    }

    /// Settings → Scripts.
    pub fn scripts_organization(&self) -> String {
        let s = self.settings.scripts.scripts.as_ref();
        let (n, saved) = s.map_or((0, 0), |s| {
            (
                s.catalogue.actions.len(),
                s.catalogue.actions.iter().filter(|a| !a.read_only).count(),
            )
        });
        let (count, err) = match cats::load() {
            Ok(c) => (c.categories.len(), None),
            Err(e) => (0, Some(e)),
        };
        ui::organization(
            n,
            saved,
            count,
            &saved_dir().display().to_string(),
            &pw_store::prefs::data_dir()
                .join(cats::FILE)
                .display()
                .to_string(),
            err.as_deref(),
        )
    }

    /// The Scripts tab's lanes, and its editor bar while it is shown.
    pub fn patch_scripts(&self) -> Patch {
        let st = &self.settings.scripts;
        let mut p = Patch::new();
        p.insert("script-browser", ui::browser(&self.browser_view()));
        p.insert("script-tabs", ui::tabs(st.pane));
        p.insert(
            "script-form",
            ui::form(
                self.config_view().as_ref(),
                &self.script_scope(ActionScope::File).0,
            ),
        );
        p.insert("@script-pane", st.pane.key().into());
        if self.tab == MainTab::Scripts {
            p.insert(
                "editor-bar",
                ui::source_bar(self.source_bar_view().as_ref()),
            );
        }
        p.insert("status", self.status_html());
        p
    }

    /// The editor messages that show the chosen script's part (opening it read-only for a
    /// packaged script), or hide the editor when there is none.
    fn editor_show(&mut self) -> Vec<Value> {
        let st = &self.settings.scripts;
        let Some(a) = st.selected.as_deref().and_then(|id| self.action(id)) else {
            return vec![json!({ "action": "hide" })];
        };
        let id = doc_id(&a.id, st.part);
        let (text, language) = match st.part {
            Part::Script => (a.source.clone(), "nks"),
            Part::Form => (a.form.clone().unwrap_or_default(), "html"),
        };
        let read_only = a.read_only;
        let mut msgs = vec![];
        if !self.settings.scripts.open_docs.contains(&id) {
            msgs.push(json!({ "action": "open", "id": id, "source": text, "language": language, "readOnly": read_only }));
            self.settings.scripts.open_docs.insert(id.clone());
        }
        msgs.push(json!({ "action": "show", "id": id }));
        msgs
    }

    /// Patch after a change in the tab, with editor messages when the tab shows the editor.
    fn repatch(&mut self, editor: bool) -> Patch {
        let mut p = self.patch_scripts();
        if editor && self.tab == MainTab::Scripts {
            let msgs = self.editor_show();
            p.insert("@editor", Value::Array(msgs).to_string());
        }
        p
    }

    /// The tab was shown: load the catalogue and show the chosen script's part.
    pub fn scripts_enter(&mut self) -> Patch {
        self.ensure_scripts();
        self.repatch(true)
    }

    /// Choose a script: Batch Configuration and Scripts follow it; its inputs start from their
    /// defaults (kept when the same script is chosen again) and its Configure handler runs.
    pub fn script_select(&mut self, reference: &str) -> Patch {
        self.ensure_scripts();
        if self.action(reference).is_none() {
            self.last_error = Some(format!("no script `{reference}`"));
            return self.patch_scripts();
        }
        if self.settings.scripts.selected.as_deref() != Some(reference) {
            self.settings.scripts.selected = Some(reference.to_owned());
            self.settings.scripts.diagnostics.clear();
            self.reset_values();
        }
        self.repatch(true)
    }

    /// Block Details' Configure: the action in the Scripts tab, with nothing run.
    pub fn script_open(&mut self, reference: &str) -> Patch {
        let mut p = self.set_tab(MainTab::Scripts);
        p.extend(self.script_select(reference));
        p
    }

    /// Inputs from their defaults; then the Configure handler, if the script has one.
    fn reset_values(&mut self) {
        let st = &mut self.settings.scripts;
        st.values.clear();
        st.edited.clear();
        st.choices.clear();
        st.configure_reports.clear();
        let Some(id) = st.selected.clone() else {
            return;
        };
        let Some(meta) = self.meta(&id).cloned() else {
            return;
        };
        for i in &meta.inputs {
            let v = i
                .default
                .as_ref()
                .and_then(|d| serde_json::to_value(d).ok())
                .unwrap_or_else(|| match kind_of(&i.kind, &meta.structs) {
                    InputKind::Bool => json!(false),
                    InputKind::List(_) | InputKind::Records(_) => json!([]),
                    _ => json!(""),
                });
            self.settings.scripts.values.insert(i.name.clone(), v);
        }
        if meta.configure {
            self.run_configure();
        }
    }

    /// Run the chosen script's `Scope Configure` handler on the open ACF: it fills the inputs the
    /// user has not changed and the choices of select inputs.
    fn run_configure(&mut self) {
        let Some(id) = self.settings.scripts.selected.clone() else {
            return;
        };
        let Some(a) = self.action(&id).cloned() else {
            return;
        };
        let Some(meta) = self.meta(&id).cloned() else {
            return;
        };
        let files: Vec<pw_script::FileInfo> = self
            .doc
            .as_ref()
            .map(|d| {
                vec![pw_script::FileInfo {
                    name: d
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    reference: format!("sel:{}", self.display_path(&d.path)),
                    kind: "acf".into(),
                    blocks: d.acf.len() as i64,
                    selected: true,
                }]
            })
            .unwrap_or_default();
        let functions = HostFunctions {
            host: &self.host,
            ctx: None,
        };
        let Some(s) = self.settings.scripts.scripts.as_ref() else {
            return;
        };
        let env = pw_script::Env {
            registry: &self.loaded.registry,
            functions: &functions,
            namespace: &s.namespace,
            execute: false,
        };
        let args = wire(&self.settings.scripts.values, &meta).to_string();
        let c = pw_script::configure(&a.source, &args, &files, &env);
        let st = &mut self.settings.scripts;
        for (k, v) in c.values {
            if !st.edited.contains(&k) {
                st.values.insert(k, v);
            }
        }
        st.choices = c
            .choices
            .into_iter()
            .map(|ch| {
                (
                    ch.input,
                    ch.options.into_iter().map(|o| (o.value, o.label)).collect(),
                )
            })
            .collect();
        st.configure_reports = c.reports;
        st.diagnostics = c.diagnostics.iter().map(host::describe).collect();
    }

    pub fn script_pane(&mut self, pane: &str) -> Patch {
        if let Some(p) = Pane::parse(pane) {
            self.settings.scripts.pane = p;
        }
        self.repatch(true)
    }

    pub fn script_part(&mut self, part: &str) -> Patch {
        self.settings.scripts.part = if part == "form" {
            Part::Form
        } else {
            Part::Script
        };
        self.settings.scripts.pane = Pane::Source;
        self.repatch(true)
    }

    /// Close the chosen script: Batch Configuration and Scripts empty out (Nif Kit's Close keeps
    /// unsaved edits behind a guard: a saved copy with unsaved edits is refused here).
    pub fn script_close(&mut self) -> Patch {
        let st = &mut self.settings.scripts;
        if let Some(id) = st.selected.clone() {
            if st.dirty.iter().any(|d| d.ends_with(&format!(":{id}"))) {
                self.last_error = Some("save or undo the script's changes first".into());
                return self.patch_scripts();
            }
            let mut msgs = vec![];
            for part in [Part::Script, Part::Form] {
                let doc = doc_id(&id, part);
                if st.open_docs.remove(&doc) {
                    msgs.push(json!({ "action": "close", "id": doc }));
                }
            }
            msgs.push(json!({ "action": "hide" }));
            st.selected = None;
            st.values.clear();
            let mut p = self.patch_scripts();
            p.insert("@editor", Value::Array(msgs).to_string());
            return p;
        }
        self.patch_scripts()
    }

    /// The search text: only the list is replaced, so the search box keeps focus.
    pub fn script_query(&mut self, query: &str) -> Patch {
        self.settings.scripts.query = query.chars().take(256).collect();
        let mut p = Patch::new();
        p.insert(
            "@fragment",
            json!({ "id": "script-list", "html": ui::list(&self.browser_view()) }).to_string(),
        );
        p
    }

    pub fn script_filters_toggle(&mut self) -> Patch {
        self.settings.scripts.filters_open = !self.settings.scripts.filters_open;
        self.patch_scripts()
    }

    /// Toggle a plugin or type filter; neither: clear them all.
    pub fn script_filter(&mut self, plugin: Option<&str>, ty: Option<&str>) -> Patch {
        let st = &mut self.settings.scripts;
        match (plugin, ty) {
            (Some(p), _) => {
                if !st.plugins.remove(p) {
                    st.plugins.insert(p.to_owned());
                }
            }
            (None, Some(t)) => {
                if !st.types.remove(t) {
                    st.types.insert(t.to_owned());
                }
            }
            (None, None) => {
                st.plugins.clear();
                st.types.clear();
            }
        }
        self.patch_scripts()
    }

    /// An input's value (text, a select's choice, or one list entry or field).
    pub fn script_arg(
        &mut self,
        name: &str,
        value: &str,
        index: Option<usize>,
        field: Option<&str>,
    ) -> Patch {
        let value: String = value.chars().take(64 * 1024).collect();
        let st = &mut self.settings.scripts;
        st.edited.insert(name.to_owned());
        let slot = st.values.entry(name.to_owned()).or_insert(Value::Null);
        match (index, field) {
            (None, _) => *slot = Value::String(value),
            (Some(i), f) => {
                if let Some(entry) = slot.as_array_mut().and_then(|a| a.get_mut(i)) {
                    match f {
                        Some(f) => {
                            if let Some(o) = entry.as_object_mut() {
                                o.insert(f.to_owned(), Value::String(value));
                            }
                        }
                        None => *entry = Value::String(value),
                    }
                }
            }
        }
        // Typing replaces nothing; a select or checkbox re-renders on its own command.
        Patch::new()
    }

    /// Flip a bool input (or a bool list entry or field).
    pub fn script_arg_toggle(
        &mut self,
        name: &str,
        index: Option<usize>,
        field: Option<&str>,
    ) -> Patch {
        let st = &mut self.settings.scripts;
        st.edited.insert(name.to_owned());
        let flip = |v: &mut Value| {
            let on = v.as_bool().unwrap_or(false) || v.as_str() == Some("true");
            *v = Value::Bool(!on);
        };
        if let Some(slot) = st.values.get_mut(name) {
            match (index, field) {
                (None, _) => flip(slot),
                (Some(i), f) => {
                    if let Some(entry) = slot.as_array_mut().and_then(|a| a.get_mut(i)) {
                        match f.and_then(|f| entry.get_mut(f)) {
                            Some(v) => flip(v),
                            None if f.is_none() => flip(entry),
                            None => {}
                        }
                    }
                }
            }
        }
        self.patch_scripts()
    }

    /// Flip bit `bit` of an int input (a form's flag checkbox).
    pub fn script_arg_bit(&mut self, name: &str, bit: u32) -> Patch {
        let st = &mut self.settings.scripts;
        st.edited.insert(name.to_owned());
        let now = st
            .values
            .get(name)
            .and_then(|v| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
            .unwrap_or(0);
        if bit < 63 {
            st.values
                .insert(name.to_owned(), json!((now ^ (1i64 << bit)).to_string()));
        }
        self.patch_scripts()
    }

    /// Add, remove or move a list input's entry.
    pub fn script_list(&mut self, name: &str, op: &str, index: Option<usize>) -> Patch {
        let kind = self
            .settings
            .scripts
            .selected
            .as_deref()
            .and_then(|id| self.meta(id))
            .and_then(|m| {
                m.inputs
                    .iter()
                    .find(|i| i.name == name)
                    .map(|i| kind_of(&i.kind, &m.structs))
            });
        let st = &mut self.settings.scripts;
        st.edited.insert(name.to_owned());
        let list = st
            .values
            .entry(name.to_owned())
            .or_insert_with(|| json!([]));
        if !list.is_array() {
            *list = json!([]);
        }
        let a = list.as_array_mut().expect("an array");
        match (op, index) {
            ("add", _) if a.len() < pw_script::inputs::MAX_INPUT_ENTRIES => a.push(empty_entry(
                &kind.unwrap_or(InputKind::List(Box::new(InputKind::Text))),
            )),
            ("remove", Some(i)) if i < a.len() => {
                a.remove(i);
            }
            ("up", Some(i)) if i > 0 && i < a.len() => a.swap(i, i - 1),
            ("down", Some(i)) if i + 1 < a.len() => a.swap(i, i + 1),
            _ => {}
        }
        self.patch_scripts()
    }

    /// Inputs back to their defaults (and the Configure handler again).
    pub fn script_reset(&mut self) -> Patch {
        self.reset_values();
        self.patch_scripts()
    }

    /// Validate the chosen script and its values without running it; diagnostics go to Batch
    /// Configuration and the console.
    pub fn script_validate(&mut self) -> Patch {
        let Some(id) = self.settings.scripts.selected.clone() else {
            return self.patch_scripts();
        };
        let Some(a) = self.action(&id).cloned() else {
            return self.patch_scripts();
        };
        let functions = HostFunctions {
            host: &self.host,
            ctx: None,
        };
        let Some(s) = self.settings.scripts.scripts.as_ref() else {
            return self.patch_scripts();
        };
        let env = pw_script::Env {
            registry: &self.loaded.registry,
            functions: &functions,
            namespace: &s.namespace,
            execute: false,
        };
        let args = self
            .meta(&id)
            .map(|m| wire(&self.settings.scripts.values, m).to_string())
            .unwrap_or_else(|| "{}".into());
        let (valid, diags) = match &a.form {
            Some(f) => {
                let v = pw_script::check_inputs_html(&a.source, &args, f, &env);
                (v.report.valid, v.report.diagnostics)
            }
            None => {
                let v = pw_script::check_inputs(&a.source, &args, None, &env);
                (v.valid, v.diagnostics)
            }
        };
        let lines: Vec<String> = diags.iter().map(host::describe).collect();
        self.console.push(
            if valid { Level::Success } else { Level::Error },
            "script",
            &format!(
                "Validate {}: {}",
                a.title,
                if valid {
                    "valid".to_owned()
                } else {
                    format!("{} problem(s)", lines.len())
                }
            ),
        );
        for l in &lines {
            self.console.push(Level::Error, "script", l);
        }
        self.settings.scripts.diagnostics = lines;
        let mut p = self.patch_scripts();
        p.extend(self.patch_console());
        p
    }

    /// Why this action can't run yet: it runs programs, and the user hasn't allowed it as it is.
    fn script_undecided(&self, a: &Action) -> Option<String> {
        if !a.execute {
            return None;
        }
        let functions = HostFunctions {
            host: &self.host,
            ctx: None,
        };
        let s = self.settings.scripts.scripts.as_ref()?;
        let env = pw_script::Env {
            registry: &self.loaded.registry,
            functions: &functions,
            namespace: &s.namespace,
            execute: true,
        };
        host::execution_allowed(a, &env, None)
            .err()
            .map(|f| f.message)
    }

    /// The chosen action's execution allowed, as it is now: the user's button, never an agent's.
    pub fn script_allow(&mut self) -> Patch {
        let Some(a) = self
            .settings
            .scripts
            .selected
            .clone()
            .and_then(|id| self.action(&id).cloned())
        else {
            return self.patch_scripts();
        };
        let functions = HostFunctions {
            host: &self.host,
            ctx: None,
        };
        let Some(s) = self.settings.scripts.scripts.as_ref() else {
            return self.patch_scripts();
        };
        let env = pw_script::Env {
            registry: &self.loaded.registry,
            functions: &functions,
            namespace: &s.namespace,
            execute: true,
        };
        let saved = host::execution_digest(&a, &env).and_then(|digest| {
            let mut store = pw_host::admission::Store::load();
            store.decide_script(&a.id, &digest, pw_host::admission::Decision::Allow);
            store.save()
        });
        if let Err(e) = saved {
            self.last_error = Some(e);
        }
        self.patch_scripts()
    }

    /// Run the chosen script over the scope captured now. The run happens off the UI thread:
    /// this captures it and leaves a [`ScriptJob`] for the command to start, so progress, the
    /// console and Cancel stay reachable. Nothing is written: changed documents wait for Apply.
    pub fn script_run(&mut self) -> Patch {
        let Some(id) = self.settings.scripts.selected.clone() else {
            return self.patch_scripts();
        };
        // The scope, captured once.
        let selection: Vec<String> = self
            .doc
            .as_ref()
            .map(|d| d.selection.clone())
            .unwrap_or_default();
        let targets: Option<Vec<(Option<PathBuf>, Vec<String>)>> =
            self.action(&id)
                .map(|a| match (a.scope, self.doc.as_ref()) {
                    (ActionScope::Run, _) => vec![(None, vec![])],
                    (_, Some(d)) => vec![(Some(d.path.clone()), selection)],
                    (_, None) => self
                        .files
                        .iter()
                        .map(|f| (Some(f.abs.clone()), vec![]))
                        .collect(),
                });
        // A bound must not silently narrow what the run covers.
        if self.doc.is_none() && (self.files_truncated || self.files.len() > 1000) {
            self.last_error = Some(
                "this Work Space has too many files for one run: open a document or select blocks"
                    .into(),
            );
            return self.patch_scripts();
        }
        let Some(targets) = targets else {
            self.last_error = Some("this script does not validate".into());
            return self.patch_scripts();
        };
        self.script_start(&id, targets)
    }

    /// Run an action on exactly one block: Block Details' Run. A stale target refuses; it never
    /// falls back to another selection (Nif Kit, "Scripts within Block Details").
    pub fn script_run_block(&mut self, id: &str, block: &str) -> Patch {
        let Some(d) = self.doc.as_ref() else {
            return self.patch_scripts();
        };
        if !d.acf.blocks().any(|b| b.id == block) {
            self.last_error = Some(format!("{block} is not in this document any more"));
            return self.patch_scripts();
        }
        let targets = vec![(Some(d.path.clone()), vec![block.to_owned()])];
        self.script_start(id, targets)
    }

    fn script_start(&mut self, id: &str, targets: Vec<(Option<PathBuf>, Vec<String>)>) -> Patch {
        let (Some(a), Some(meta)) = (self.action(id).cloned(), self.meta(id).cloned()) else {
            self.last_error = Some("this script does not validate".into());
            return self.patch_scripts();
        };
        if self.settings.scripts.running.is_some() {
            self.last_error = Some("a script is running: wait for it, or cancel it".into());
            return self.patch_scripts();
        }
        if !self.settings.scripts.pending.is_empty() {
            self.last_error = Some("apply or discard the last run's changes first".into());
            return self.patch_scripts();
        }
        if let Some(why) = self.script_undecided(&a) {
            self.last_error = Some(why);
            return self.patch_scripts();
        }
        let root = self.roots.first().cloned().unwrap_or_default();
        let functions = HostFunctions {
            host: &self.host,
            ctx: None,
        };
        let Some(s) = self.settings.scripts.scripts.as_ref() else {
            return self.patch_scripts();
        };
        let env = pw_script::Env {
            registry: &self.loaded.registry,
            functions: &functions,
            namespace: &s.namespace,
            execute: a.execute,
        };
        let args_json = wire(&self.settings.scripts.values, &meta).to_string();
        let arguments = match pw_script::bind_arguments(&a.source, &args_json, &env) {
            Ok(x) => x,
            Err(d) => {
                let lines: Vec<String> = d.iter().map(host::describe).collect();
                self.settings.scripts.diagnostics = lines.clone();
                for l in lines {
                    self.console.push(Level::Error, "script", &l);
                }
                let mut p = self.patch_scripts();
                p.extend(self.patch_console());
                return p;
            }
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.console.push(
            Level::Command,
            "script",
            &format!(
                "Run {} ({} document{})",
                a.title,
                targets.len(),
                if targets.len() == 1 { "" } else { "s" }
            ),
        );
        self.script_request = Some(ScriptJob {
            host: self.host.clone(),
            loaded: self.loaded.clone(),
            ws: self.ws.clone(),
            plugin_dirs: self.plugin_dirs.clone(),
            root,
            namespace: s.namespace.clone(),
            source: a.source.clone(),
            arguments,
            scope: a.scope,
            structural: a.structural,
            execute: a.execute,
            label: a.id.to_owned(),
            limits: host::action_limits(&a),
            requires: host::required(&a, &self.ws),
            block_types: a.execute.then(|| a.block_types.clone()),
            targets,
            cancel: cancel.clone(),
        });
        self.settings.scripts.running = Some(Running {
            cancel,
            finished: 0,
            total: 0,
        });
        let mut p = self.patch_scripts();
        p.extend(self.patch_console());
        p
    }

    /// Cancel stops dispatch and the running jobs at their next step; nothing unfinished is
    /// offered for Apply.
    pub fn script_cancel(&mut self) -> Patch {
        if let Some(r) = &self.settings.scripts.running {
            r.cancel.store(true, Ordering::Relaxed);
            self.console
                .push(Level::Info, "script", "Cancelling the run");
        }
        let mut p = self.patch_scripts();
        p.extend(self.patch_console());
        p
    }

    /// How far the run got.
    pub fn script_progress(&mut self, progress: &pw_script::Progress) -> Patch {
        if let Some(r) = &mut self.settings.scripts.running {
            r.finished = progress.finished;
            r.total = progress.total;
        }
        self.patch_scripts()
    }

    /// A run came back: each document in captured order, messages by severity, its outcome last.
    /// Changed documents wait for Apply.
    pub fn script_finished(&mut self, done: ScriptDone) -> Patch {
        self.settings.scripts.running = None;
        let ScriptDone {
            batch,
            targets,
            label,
        } = done;
        let mut pending = vec![];
        let mut failed = vec![];
        let mut lines: Vec<(Level, String)> = vec![];
        let mut outcome = batch.outcome;
        for (path, run) in targets.iter().zip(batch.documents) {
            if let Ok(r) = &run {
                if !r.result.outcome.stops_publication() && !r.result.outputs.is_empty() {
                    let dir = pw_store::prefs::data_dir().join("outputs");
                    let (kept, failed) = host::keep_outputs(&r.result.outputs, &dir);
                    lines.extend(
                        kept.iter()
                            .map(|p| (Level::Success, format!("Kept {}", p.display()))),
                    );
                    if let Some(e) = failed {
                        lines.push((Level::Error, e));
                        outcome = outcome.worst(pw_script::Outcome::Crashed);
                    }
                }
            }
            let name = path
                .as_ref()
                .map(|p| self.display_path(p))
                .unwrap_or_else(|| "scratch".into());
            let run = match run {
                Ok(run) => run,
                Err(e) => {
                    lines.push((Level::Error, format!("{name}: {e}")));
                    failed.push((name, e));
                    continue;
                }
            };
            for m in &run.result.messages {
                let level = match m.severity {
                    pw_script::Severity::Info => Level::Output,
                    pw_script::Severity::Warning => Level::Warning,
                    pw_script::Severity::Error => Level::Error,
                };
                lines.push((level, format!("{name}: {}", m.text)));
            }
            if run.result.reports_dropped > 0 {
                lines.push((
                    Level::Warning,
                    format!(
                        "{name}: {} more lines not shown ({} errors, {} warnings in all)",
                        run.result.reports_dropped,
                        run.result.counts.errors,
                        run.result.counts.warnings
                    ),
                ));
            }
            match &run.result.error {
                Some(e) => {
                    let e = host::describe(e);
                    lines.push((Level::Error, format!("{name}: {e} (left unchanged)")));
                    failed.push((name, e));
                }
                None if run.result.outcome.stops_publication() && run.refused.is_empty() => {
                    let e = format!(
                        "{} error(s) reported (left unchanged)",
                        run.result.counts.errors
                    );
                    lines.push((Level::Error, format!("{name}: {e}")));
                    failed.push((name, e));
                }
                None if run.result.changed && !run.refused.is_empty() => {
                    let why = run
                        .refused
                        .iter()
                        .take(3)
                        .map(|x| x.message.clone())
                        .collect::<Vec<_>>()
                        .join("; ");
                    lines.push((Level::Error, format!("{name}: refused: {why}")));
                    failed.push((name, why));
                }
                None if run.result.changed && run.mount.is_some() => {
                    lines.push((
                        Level::Info,
                        format!("{name}: {} (not applied yet)", run.summary()),
                    ));
                    let mut run = run;
                    run.label.clone_from(&label);
                    pending.push(run);
                }
                None => lines.push((Level::Success, format!("{name}: unchanged"))),
            }
        }
        let mut event = Map::new();
        event.insert("script".into(), json!(label));
        event.insert("outcome".into(), json!(outcome.word()));
        self.dispatch_event("core:script.finished", event);
        lines.push((
            if outcome == pw_script::Outcome::Passed {
                Level::Success
            } else {
                Level::Info
            },
            format!(
                "{label}: {} ({} job{}, {} at once)",
                outcome.word(),
                batch.schedule.jobs,
                if batch.schedule.jobs == 1 { "" } else { "s" },
                batch.schedule.workers,
            ),
        ));
        if let Some(why) = &batch.schedule.sequential_because {
            lines.push((Level::Info, format!("{label}: in sequence: {why}")));
        }
        for (level, l) in lines {
            self.console.push(level, "script", &l);
        }
        self.settings.scripts.pending = pending;
        self.settings.scripts.failed = failed;
        let mut p = self.refresh_shown();
        p.extend(self.patch_scripts());
        p.extend(self.patch_console());
        p
    }

    /// Dispatches an event on the UI thread (master-registry §4b), when something listens: a
    /// handler that fails says so on the console and the others still run.
    pub fn dispatch_event(&mut self, event: &str, args: Map<String, Value>) {
        // Nothing declares a handler: a selection needs no catalogue.
        let listening = self.loaded.plugins.iter().any(|p| {
            p.manifest.components.iter().any(
                |c| matches!(c, pw_plugins::Component::Scripts { handlers, .. } if !handlers.is_empty()),
            )
        });
        if !listening {
            return;
        }
        self.ensure_scripts();
        let Some(s) = self.settings.scripts.scripts.as_ref() else {
            return;
        };
        if !s.catalogue.handlers.iter().any(|h| h.event == event) {
            return;
        }
        let root = self.roots.first().cloned().unwrap_or_default();
        let ctx = pw_host::Context {
            workspace: &self.ws,
            plugins: &self.loaded,
            plugin_dirs: &self.plugin_dirs,
            cwd: &root,
            invocation: pw_host::Invocation::top(),
        };
        let mut lines: Vec<(Level, String)> = Vec::new();
        match pw_host::events::dispatch(&self.host, s, event, &args, &ctx) {
            Ok(d) => {
                for h in &d.handlers {
                    for m in &h.messages {
                        let level = match m.severity {
                            pw_script::Severity::Info => Level::Output,
                            pw_script::Severity::Warning => Level::Warning,
                            pw_script::Severity::Error => Level::Error,
                        };
                        lines.push((level, format!("{}: {}", h.function, m.text)));
                    }
                    if let Some(e) = &h.error {
                        lines.push((Level::Error, format!("{} ({event}): {e}", h.function)));
                    }
                }
            }
            Err(e) => lines.push((Level::Warning, e)),
        }
        for (level, line) in lines {
            self.console.push(level, "event", &line);
        }
    }

    /// Block Details' Scripts subtab for the selected block: the actions tagged for its type
    /// (`All` alone never lists one here), read from the catalogue.
    pub fn block_scripts_html(&self) -> String {
        let Some(d) = self.doc.as_ref() else {
            return String::new();
        };
        let Some(block) = d
            .selected
            .as_deref()
            .and_then(|id| d.acf.blocks().find(|b| b.id == id))
        else {
            return String::new();
        };
        let scripts = self.settings.scripts.scripts.as_ref();
        let actions: Vec<ui::BlockAction> = scripts
            .map(|s| s.catalogue.actions.as_slice())
            .unwrap_or_default()
            .iter()
            .filter(|a| a.scope == ActionScope::Block)
            .filter(|a| {
                a.block_types.iter().any(|t| {
                    t != catalogue::ALL
                        && (block.ty == *t || self.loaded.registry.matches(block.ty, t))
                })
            })
            .map(|a| ui::BlockAction {
                id: a.id.to_owned(),
                title: a.title.clone(),
                pack: a.pack.clone(),
                description: a.description.clone(),
                inputs: self
                    .meta(&a.id)
                    .is_some_and(|m| m.inputs.iter().any(|i| i.required)),
            })
            .collect();
        ui::block_actions(block.id, &actions, self.settings.scripts.running.is_some())
    }

    /// Apply the last run: each changed document admitted through its mount and saved, all or
    /// nothing per document, in captured order. Applied documents can be undone while unchanged
    /// since.
    pub fn script_apply(&mut self) -> Patch {
        let mut runs = std::mem::take(&mut self.settings.scripts.pending);
        self.settings.scripts.failed.clear();
        let mut undo = vec![];
        let cancel = AtomicBool::new(false);
        let applied = host::apply_all(&mut runs, &self.ws, &self.loaded, &cancel);
        for (run, result) in runs.iter().zip(applied) {
            let name = self.display_path(&run.path);
            match result {
                Ok(receipt) => {
                    self.console
                        .push(Level::Success, "script", &format!("{name}: applied"));
                    undo.push((receipt.path, receipt.prior, receipt.written));
                }
                Err(e) => {
                    self.console
                        .push(Level::Error, "script", &format!("{name}: not applied: {e}"));
                    self.settings.scripts.failed.push((name, e));
                }
            }
        }
        if !undo.is_empty() {
            self.settings.scripts.undo = undo;
        }
        self.after_files_changed()
    }

    pub fn script_discard(&mut self) -> Patch {
        let n = self.settings.scripts.pending.len();
        self.settings.scripts.pending.clear();
        self.settings.scripts.failed.clear();
        self.console.push(
            Level::Info,
            "script",
            &format!("Discarded the run's changes to {n} document(s)"),
        );
        let mut p = self.refresh_shown();
        p.extend(self.patch_scripts());
        p.extend(self.patch_console());
        p
    }

    /// Undo the last applied run, document by document, where the file is unchanged since.
    pub fn script_undo(&mut self) -> Patch {
        for (path, prior, written) in std::mem::take(&mut self.settings.scripts.undo) {
            let name = self.display_path(&path);
            match host::undo(&self.ws, &path, &prior, &written) {
                Ok(()) => self
                    .console
                    .push(Level::Success, "script", &format!("{name}: undone")),
                Err(e) => self.console.push(Level::Error, "script", &e),
            }
        }
        self.after_files_changed()
    }

    /// After a run was applied or undone: the open ACF reloads from disk.
    fn after_files_changed(&mut self) -> Patch {
        if let Some(path) = self.doc.as_ref().map(|d| d.path.clone()) {
            let _ = self.open(&path);
        }
        let mut p = self.patch_all();
        p.extend(self.patch_scripts());
        p.extend(self.patch_console());
        p
    }

    // ---- Saved copies -------------------------------------------------------------------------

    /// Edit copy: a saved copy of the chosen script (and its form), opened for editing.
    pub fn script_edit_copy(&mut self) -> Patch {
        let Some(a) = self
            .settings
            .scripts
            .selected
            .as_deref()
            .and_then(|id| self.action(id))
            .cloned()
        else {
            return self.patch_scripts();
        };
        let dir = saved_dir();
        let id = catalogue::new_saved_id(&dir);
        let title: String = format!("{} (copy)", a.title).chars().take(120).collect();
        self.create_copy(&id, &title, Some(&a.id), &a.source, a.form.as_deref())
    }

    /// New script: a saved copy from a small template.
    pub fn script_new(&mut self) -> Patch {
        let id = catalogue::new_saved_id(&saved_dir());
        let source = "// A new script. Scope File runs once per ACF; `this` is the file.\nName \"New script\"\nScope File\n    report(this.Path + \": \" + toString(length(this.Blocks)) + \" blocks\")\nend\n";
        self.create_copy(&id, "New script", None, source, None)
    }

    fn create_copy(
        &mut self,
        id: &str,
        title: &str,
        origin: Option<&str>,
        source: &str,
        form: Option<&str>,
    ) -> Patch {
        match catalogue::save_copy(&saved_dir(), id, title, origin, source, form, None) {
            Ok(_) => {
                self.notice = Some(format!("Saved {title}"));
                self.reload_scripts();
                let reference = format!("saved:{id}");
                self.settings.scripts.pane = Pane::Source;
                self.settings.scripts.part = Part::Script;
                self.script_select(&reference)
            }
            Err(e) => {
                self.last_error = Some(e);
                self.patch_scripts()
            }
        }
    }

    /// The editor's dirty state for a script document.
    pub fn script_doc_dirty(&mut self, id: &Path, dirty: bool) -> Patch {
        let id = id.to_string_lossy().into_owned();
        let st = &mut self.settings.scripts;
        let changed = if dirty {
            st.dirty.insert(id)
        } else {
            st.dirty.remove(&id)
        };
        if changed && self.tab == MainTab::Scripts {
            let mut p = Patch::new();
            p.insert(
                "editor-bar",
                ui::source_bar(self.source_bar_view().as_ref()),
            );
            return p;
        }
        Patch::new()
    }

    /// Save a saved copy's source or form from the editor: replaced only if it is still what
    /// was read (its hash); then the catalogue reloads and the copy validates again.
    pub fn script_doc_save(&mut self, id: &Path, text: &str) -> Patch {
        let id = id.to_string_lossy().into_owned();
        let (part, reference) = match id.split_once(':') {
            Some(("script", r)) => (Part::Script, r.to_owned()),
            Some(("script-form", r)) => (Part::Form, r.to_owned()),
            _ => return Patch::new(),
        };
        let Some(a) = self.action(&reference).cloned() else {
            self.last_error = Some(format!("no script `{reference}`"));
            return self.patch_scripts();
        };
        let Some(saved_id) = reference.strip_prefix("saved:").filter(|_| !a.read_only) else {
            self.last_error = Some("a plugin's script is read-only: use Edit copy".into());
            return self.patch_scripts();
        };
        let expected = catalogue::content_hash(&a.source, a.form.as_deref());
        let (source, form) = match part {
            Part::Script => (text.to_owned(), a.form.clone()),
            Part::Form => (a.source.clone(), Some(text.to_owned())),
        };
        match catalogue::save_copy(
            &saved_dir(),
            saved_id,
            &a.title,
            a.origin.as_deref(),
            &source,
            form.as_deref(),
            Some(&expected),
        ) {
            Ok(_) => {
                self.notice = Some(format!("Saved {}", a.title));
                self.settings.scripts.dirty.remove(&id);
                self.reload_scripts();
                self.reset_values();
                let mut p = self.patch_scripts();
                p.insert(
                    "@editor",
                    json!([{ "action": "saved", "id": id }]).to_string(),
                );
                p
            }
            Err(e) => {
                self.last_error = Some(e);
                self.patch_scripts()
            }
        }
    }

    /// Import a `.pws` or `.form.html` file into the chosen saved copy's editor (unsaved until
    /// Save).
    pub fn script_import(&mut self, file: &Path) -> Patch {
        let Some(reference) = self.settings.scripts.selected.clone() else {
            return self.patch_scripts();
        };
        if self.action(&reference).is_none_or(|a| a.read_only) {
            self.last_error = Some("Import works on a saved copy: use Edit copy first".into());
            return self.patch_scripts();
        }
        let text = match std::fs::metadata(file) {
            Ok(m) if m.len() > catalogue::MAX_FILE_BYTES => Err(format!(
                "{}: larger than {} bytes",
                file.display(),
                catalogue::MAX_FILE_BYTES
            )),
            _ => std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display())),
        };
        let text = match text {
            Ok(t) => t,
            Err(e) => {
                self.last_error = Some(e);
                return self.patch_scripts();
            }
        };
        let part = if file
            .to_string_lossy()
            .to_lowercase()
            .ends_with(".form.html")
        {
            Part::Form
        } else {
            Part::Script
        };
        let id = doc_id(&reference, part);
        self.settings.scripts.part = part;
        self.settings.scripts.pane = Pane::Source;
        self.settings.scripts.open_docs.insert(id.clone());
        let a = self.action(&reference).cloned().expect("checked above");
        let saved = match part {
            Part::Script => a.source.clone(),
            Part::Form => a.form.clone().unwrap_or_default(),
        };
        let language = if part == Part::Form { "html" } else { "nks" };
        let mut p = self.patch_scripts();
        p.insert(
            "@editor",
            json!([
                { "action": "close", "id": id },
                { "action": "open", "id": id, "source": saved, "language": language, "readOnly": false, "draft": text },
                { "action": "show", "id": id }
            ])
            .to_string(),
        );
        p
    }

    /// Export the chosen script (and its form beside it) to `file`.
    pub fn script_export(&mut self, file: &Path) -> Patch {
        let Some(a) = self
            .settings
            .scripts
            .selected
            .as_deref()
            .and_then(|id| self.action(id))
            .cloned()
        else {
            return self.patch_scripts();
        };
        let mut result = std::fs::write(file, &a.source).map_err(|e| e.to_string());
        if let (Ok(()), Some(form)) = (&result, &a.form) {
            let stem = file.with_extension("");
            result =
                std::fs::write(stem.with_extension("form.html"), form).map_err(|e| e.to_string());
        }
        match result {
            Ok(()) => self.notice = Some(format!("Exported {} to {}", a.title, file.display())),
            Err(e) => self.last_error = Some(format!("{}: {e}", file.display())),
        }
        self.patch_scripts()
    }

    // ---- Categories ---------------------------------------------------------------------------

    /// Commit a change to the categories (refused when another window changed them first).
    fn edit_categories(
        &mut self,
        f: impl FnOnce(&Categories) -> Result<Categories, String>,
    ) -> Patch {
        if let Err(e) = cats::load()
            .and_then(|c| f(&c))
            .and_then(|n| cats::commit(&n))
        {
            self.last_error = Some(e);
        }
        self.patch_scripts()
    }

    pub fn script_category_toggle(&mut self, id: &str) -> Patch {
        let st = &mut self.settings.scripts;
        if !st.closed.remove(id) {
            st.closed.insert(id.to_owned());
        }
        self.patch_scripts()
    }

    pub fn script_name_start(&mut self, rename: Option<&str>) -> Patch {
        let st = &mut self.settings.scripts;
        st.naming = Some(match rename {
            Some(id) => Naming::Rename(id.to_owned()),
            None => Naming::New,
        });
        st.draft = match rename {
            Some(id) => cats::load()
                .ok()
                .and_then(|c| c.categories.into_iter().find(|c| c.id == id))
                .map(|c| c.title)
                .unwrap_or_default(),
            None => String::new(),
        };
        self.patch_scripts()
    }

    pub fn script_draft(&mut self, name: &str) -> Patch {
        self.settings.scripts.draft = name.chars().take(cats::MAX_TITLE).collect();
        Patch::new()
    }

    pub fn script_name_apply(&mut self) -> Patch {
        let st = &mut self.settings.scripts;
        let title = std::mem::take(&mut st.draft);
        match st.naming.take() {
            Some(Naming::New) => self.edit_categories(|c| c.create(&title).map(|(n, _)| n)),
            Some(Naming::Rename(id)) => self.edit_categories(|c| c.rename(&id, &title)),
            None => self.patch_scripts(),
        }
    }

    pub fn script_name_cancel(&mut self) -> Patch {
        self.settings.scripts.naming = None;
        self.settings.scripts.draft.clear();
        self.patch_scripts()
    }

    pub fn script_category_delete(&mut self, id: &str) -> Patch {
        self.edit_categories(|c| Ok(c.delete(&[id])))
    }

    pub fn script_category_move(&mut self, id: &str, delta: i64) -> Patch {
        self.edit_categories(|c| Ok(c.shift(id, delta)))
    }

    /// Add a script to a category, or take it out.
    pub fn script_membership(&mut self, reference: &str, category: &str, member: bool) -> Patch {
        self.edit_categories(|c| {
            if member {
                c.transfer(&[reference], None, category, false)
            } else {
                Ok(c.remove(category, &[reference]))
            }
        })
    }

    /// Moves a script's occurrence to another category: every other membership survives (Nif
    /// Kit `transferReferences`). No `from` adds it.
    pub fn script_transfer(
        &mut self,
        reference: &str,
        from: Option<&str>,
        category: &str,
    ) -> Patch {
        self.edit_categories(|c| c.transfer(&[reference], from, category, from.is_some()))
    }

    /// The reference clipboard: a script cut or copied from a category's row.
    pub fn script_clip(&mut self, reference: &str, from: Option<&str>) -> Patch {
        self.settings.scripts.clip = Some((reference.to_owned(), from.map(str::to_owned)));
        self.patch_scripts()
    }

    /// Pastes the clipboard's script into `category`: a cut moves it, a copy adds it.
    pub fn script_paste(&mut self, category: &str) -> Patch {
        match self.settings.scripts.clip.take() {
            Some((reference, from)) => self.script_transfer(&reference, from.as_deref(), category),
            None => self.patch_scripts(),
        }
    }

    /// One category per plugin script pack, unless one already holds its scripts.
    pub fn script_seed(&mut self) -> Patch {
        self.ensure_scripts();
        let groups = self
            .settings
            .scripts
            .scripts
            .as_ref()
            .map(|s| pack_groups(&s.catalogue.actions))
            .unwrap_or_default();
        self.edit_categories(|c| c.seed(&groups, false))
    }

    /// The right-click menu on a script row, a category or a section heading.
    pub fn script_menu(&self, target: &Value) -> String {
        use pw_ui::icons::Icon;
        use pw_ui::{cmd, MenuItem};
        let records = cats::load().unwrap_or_default();
        let mut items = vec![];
        if let Some(r) = target.get("script").and_then(|v| v.as_str()) {
            let category = target.get("category").and_then(|v| v.as_str());
            items.push(MenuItem::new(
                "Configure",
                Icon::Play,
                cmd("script_select", json!({ "reference": r })),
            ));
            items.push(MenuItem::new(
                "View script",
                Icon::Code,
                cmd("script_view", json!({ "reference": r })),
            ));
            items.push(MenuItem::separator());
            for c in records
                .categories
                .iter()
                .filter(|c| !c.scripts.iter().any(|s| s == r))
                .take(20)
            {
                items.push(MenuItem::new(
                    format!("Add to {}", c.title),
                    Icon::Link,
                    cmd(
                        "script_membership",
                        json!({ "reference": r, "category": c.id, "member": true }),
                    ),
                ));
            }
            items.push(MenuItem::new(
                "Copy reference",
                Icon::Copy,
                cmd("script_clip", json!({ "reference": r })),
            ));
            if let Some(c) = category {
                items.push(MenuItem::new(
                    "Cut reference",
                    Icon::Copy,
                    cmd("script_clip", json!({ "reference": r, "from": c })),
                ));
                items.push(
                    MenuItem::new(
                        "Remove from this category",
                        Icon::Error,
                        cmd(
                            "script_membership",
                            json!({ "reference": r, "category": c, "member": false }),
                        ),
                    )
                    .danger(),
                );
            }
            items.push(MenuItem::separator());
            items.push(MenuItem {
                label: "Copy id".into(),
                icon: Some(Icon::Copy),
                action: format!(r#"data-copy="{}""#, pw_ui::esc(r)),
                danger: false,
            });
        } else if let Some(c) = target.get("category").and_then(|v| v.as_str()) {
            items.push(MenuItem::new(
                "Rename…",
                Icon::Code,
                cmd("script_name_start", json!({ "rename": c })),
            ));
            if self.settings.scripts.clip.is_some() {
                items.push(MenuItem::new(
                    "Paste reference",
                    Icon::Copy,
                    cmd("script_paste", json!({ "category": c })),
                ));
            }
            items.push(MenuItem::new(
                "Move up",
                Icon::Back,
                cmd("script_category_move", json!({ "id": c, "delta": -1 })),
            ));
            items.push(MenuItem::new(
                "Move down",
                Icon::Call,
                cmd("script_category_move", json!({ "id": c, "delta": 1 })),
            ));
            items.push(MenuItem::separator());
            items.push(MenuItem::new(
                "New category…",
                Icon::Folder,
                cmd("script_name_start", json!({})),
            ));
            items.push(
                MenuItem::new(
                    "Delete category",
                    Icon::Error,
                    cmd("script_category_delete", json!({ "id": c })),
                )
                .danger(),
            );
        } else if target.get("scripts").is_some() {
            items.push(MenuItem::new(
                "New category…",
                Icon::Folder,
                cmd("script_name_start", json!({})),
            ));
            items.push(MenuItem::new(
                "Categories from plugins",
                Icon::Blocks,
                cmd("script_seed", json!({})),
            ));
            items.push(MenuItem::new(
                "New script",
                Icon::Code,
                cmd("script_new", json!({})),
            ));
        }
        pw_ui::context_menu("Script", &items)
    }

    /// View a script's source (a menu's View script).
    pub fn script_view(&mut self, reference: &str) -> Patch {
        self.settings.scripts.pane = Pane::Source;
        self.settings.scripts.part = Part::Script;
        self.script_select(reference)
    }

    /// Leaving the Scripts tab: the editor shows the Workspace's active code tab again.
    pub fn scripts_leave(&mut self) -> Vec<Value> {
        match self.active_code.as_ref() {
            Some(p) => vec![json!({ "action": "show", "id": p })],
            None => vec![json!({ "action": "hide" })],
        }
    }
}

/// A category per plugin script pack: (pack title, its action ids). Saved copies are left out.
fn pack_groups(actions: &[Action]) -> Vec<(String, Vec<String>)> {
    let mut groups: Vec<(String, Vec<String>)> = vec![];
    for a in actions.iter().filter(|a| a.read_only) {
        match groups.iter_mut().find(|(t, _)| *t == a.pack) {
            Some((_, ids)) => ids.push(a.id.to_owned()),
            None => groups.push((a.pack.clone(), vec![a.id.to_owned()])),
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inputs_are_edited_by_their_declared_type() {
        let structs = vec![pw_script::inputs::StructMetadata {
            name: "Rename".into(),
            fields: vec![pw_script::inputs::FieldMetadata {
                name: "From".into(),
                kind: "string".into(),
                default: None,
                min_items: None,
                max_items: None,
            }],
        }];
        assert_eq!(kind_of("int", &[]), InputKind::Int);
        assert_eq!(
            kind_of("array<float, 1..3>", &[]),
            InputKind::List(Box::new(InputKind::Float))
        );
        assert_eq!(
            kind_of("array<Rename>", &structs),
            InputKind::Records(vec![("From".into(), InputKind::Text)])
        );
        assert_eq!(
            empty_entry(&InputKind::List(Box::new(InputKind::Bool))),
            json!(false)
        );
        assert_eq!(
            empty_entry(&InputKind::Records(vec![("From".into(), InputKind::Text)])),
            json!({ "From": "" })
        );
        assert!(
            is_script_doc(Path::new("script:p:a"))
                && is_script_doc(Path::new("script-form:saved:x"))
        );
        assert!(!is_script_doc(Path::new("J:/a/script.rs")));
        assert_eq!(doc_id("p:a", Part::Form), "script-form:p:a");
    }

    #[test]
    fn packs_group_plugin_scripts_and_leave_saved_copies_out() {
        let a = |id: &str, pack: &str, read_only: bool| Action {
            execute: false,
            requires: Vec::new(),
            limits: Default::default(),
            id: id.into(),
            plugin: id.split(':').next().unwrap().into(),
            pack: pack.into(),
            title: id.into(),
            description: String::new(),
            scope: ActionScope::File,
            block_types: vec![],
            structural: false,
            source_path: PathBuf::new(),
            source: String::new(),
            form_path: None,
            form: None,
            read_only,
            origin: None,
        };
        let g = pack_groups(&[
            a("p:a", "Core", true),
            a("p:b", "Core", true),
            a("saved:x", "Saved copies", false),
        ]);
        assert_eq!(
            g,
            vec![("Core".to_owned(), vec!["p:a".to_owned(), "p:b".to_owned()])]
        );
    }
}

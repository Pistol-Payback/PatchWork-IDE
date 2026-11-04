//! The Scripts tab, as HTML (ADR 0004): Nif Kit's Batch workspace (`batchWorkspace.ts`,
//! `scriptBrowser.ts`, `scriptConfiguration.ts`, `sourceScriptWorkspace.ts`,
//! `scriptConsole.ts`) without NIF specifics.
//!
//! Scripts are PatchScript (`.pws`) actions that plugins ship in `scripts` components, and the
//! user's saved copies (`docs/contracts/patchscript.md`). The tab has its own lanes, kept in the
//! page (`#scripts-main`) so the shared text editor and the console can sit in them without
//! being rebuilt: on the left the script browser (Search, Filters, Recommended Scripts, All
//! Scripts by category, Uncategorized) over the Program console; on the right **Batch
//! Configuration** (scope, inputs, Validate, Reset inputs, Run, the run's changes) and
//! **Scripts** (the source and its form in the shared editor).

use serde_json::json;

use crate::settings::{error, more, notice, pill, MAX_ROWS};
use crate::{cmd, esc};

/// The right lane's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pane {
    /// Batch Configuration.
    #[default]
    Form,
    /// Scripts: the source in the shared editor.
    Source,
}

impl Pane {
    pub fn key(self) -> &'static str {
        match self {
            Pane::Form => "form",
            Pane::Source => "source",
        }
    }

    pub fn parse(s: &str) -> Option<Pane> {
        match s {
            "form" => Some(Pane::Form),
            "source" => Some(Pane::Source),
            _ => None,
        }
    }
}

/// Which part of a script the editor shows (Nif Kit's Script / Form toggle).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Part {
    #[default]
    Script,
    Form,
}

#[derive(Debug, Clone, Default)]
pub struct ScriptRow {
    /// `<plugin>:<action>` or `saved:<id>`.
    pub reference: String,
    pub title: String,
    /// The plugin's script pack, or `Saved copies`.
    pub pack: String,
    pub description: String,
    /// `block`, `file` or `run`.
    pub scope: String,
    /// A plugin or saved copy provides it now; categories keep references that went away.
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
    /// Its scripts that pass the filters and are not recommended.
    pub rows: Vec<ScriptRow>,
    /// Its scripts in all.
    pub total: usize,
}

/// The Filters panel: plugins (and Saved copies) and affected block types. Checked plugins
/// match by union, types by union, and the two with the search by intersection.
#[derive(Debug, Clone, Default)]
pub struct Filters {
    /// (key, label, checked).
    pub plugins: Vec<(String, String, bool)>,
    pub types: Vec<(String, bool)>,
}

impl Filters {
    fn checked(&self) -> usize {
        self.plugins.iter().filter(|p| p.2).count() + self.types.iter().filter(|t| t.1).count()
    }
}

#[derive(Debug, Clone, Default)]
pub struct ScriptsView {
    /// Scripts tagged for the selection's block types, or `All`.
    pub recommended: Vec<ScriptRow>,
    /// What Recommended is for (`2 selected blocks`, `nothing selected`).
    pub recommended_for: String,
    pub categories: Vec<CategoryView>,
    pub uncategorized: Vec<ScriptRow>,
    /// Collapsed sections: `@recommended`, `@all`, `@uncategorized`, or a category id.
    pub closed: Vec<String>,
    pub filters: Filters,
    pub filters_open: bool,
    /// A category being named: the row's label and the name typed so far.
    pub naming: Option<(String, String)>,
    pub query: String,
    /// (plugin, message) for plugin scripts that could not be used.
    pub problems: Vec<(String, String)>,
    /// Why the categories could not be read or saved.
    pub error: Option<String>,
    /// Scripts in all, and how many pass the filters.
    pub total: usize,
    pub shown: usize,
}

impl ScriptsView {
    fn open(&self, key: &str) -> bool {
        !self.closed.iter().any(|c| c == key)
    }
}

/// How an input is edited.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum InputKind {
    #[default]
    Text,
    Int,
    Float,
    Bool,
    /// A list of scalars: one entry per row.
    List(Box<InputKind>),
    /// A list of struct entries: one row per entry, one control per field.
    Records(Vec<(String, InputKind)>),
}

/// One input, as Batch Configuration edits it.
#[derive(Debug, Clone, Default)]
pub struct InputView {
    pub name: String,
    /// As declared (`int`, `array<string>`, `array<Rename, 1..200>`).
    pub ty: String,
    pub kind: InputKind,
    pub required: bool,
    /// The value: a string or bool for scalars, an array for lists.
    pub value: serde_json::Value,
    /// `choices(...)` from the Configure handler: (value, label).
    pub choices: Vec<(String, String)>,
    /// The user changed it (a Configure handler leaves it alone).
    pub edited: bool,
}

/// What a run changed, waiting for Apply or Discard.
#[derive(Debug, Clone, Default)]
pub struct PendingView {
    /// (document path, what changed: `3 blocks changed, 1 added`).
    pub documents: Vec<(String, String)>,
    /// (document path, error) for documents that failed and were left unchanged.
    pub failed: Vec<(String, String)>,
}

/// Batch Configuration for the chosen script.
#[derive(Debug, Clone, Default)]
pub struct ConfigView {
    pub reference: String,
    pub title: String,
    pub pack: String,
    pub description: String,
    /// `block`, `file` or `run`.
    pub scope: String,
    pub saved: bool,
    /// Validation and argument diagnostics (empty: valid).
    pub diagnostics: Vec<String>,
    pub inputs: Vec<InputView>,
    /// The script's HTML form, sanitized and bound to the inputs' values; inputs it does not
    /// bind are `other` (shown under "Other inputs").
    pub form_html: Option<String>,
    pub other: Vec<String>,
    /// The scope Run will capture, in words (`2 selected blocks in patchwork.acf`).
    pub target: String,
    /// The Run button's label (`Run on 2 selected blocks`, `Run`).
    pub run_label: String,
    pub can_run: bool,
    /// A run in progress: jobs finished and in all.
    pub running: Option<(usize, usize)>,
    /// This action runs programs and the user hasn't allowed it as it is now: why, in words.
    pub undecided: Option<String>,
    pub pending: Option<PendingView>,
    /// Documents whose last applied run can be undone.
    pub undo: Vec<String>,
    /// `report` lines from the Configure handler.
    pub configure_reports: Vec<String>,
}

/// The editor bar of the Scripts tab (Nif Kit's source toolbar).
#[derive(Debug, Clone, Default)]
pub struct SourceBar {
    pub reference: String,
    pub title: String,
    pub part: Part,
    pub read_only: bool,
    pub dirty: bool,
    pub has_form: bool,
    /// The file shown.
    pub path: String,
}

/// A `data-menu` attribute: right-click on a row or heading (`context_menu`).
fn menu(target: serde_json::Value) -> String {
    format!(r#"data-menu="{}""#, esc(&target.to_string()))
}

fn row(r: &ScriptRow, category: Option<&str>) -> String {
    format!(
        r#"<li class="script-row{sel}{off}" title="{tip}" draggable="true" data-script-ref="{reference}"{from} {menu}><button type="button" class="script-name" {select}>{title}</button>{shared}{missing}</li>"#,
        reference = esc(&r.reference),
        from = category
            .map(|c| format!(r#" data-script-from="{}""#, esc(c)))
            .unwrap_or_default(),
        sel = if r.selected { " selected" } else { "" },
        off = if r.available { "" } else { " unavailable" },
        tip = esc(&format!(
            "{} · {} · Scope {}{}",
            r.pack,
            r.reference,
            r.scope,
            if r.description.is_empty() {
                String::new()
            } else {
                format!("\n{}", r.description)
            }
        )),
        menu = menu(json!({ "script": r.reference, "category": category })),
        select = cmd("script_select", json!({ "reference": r.reference })),
        title = esc(&r.title),
        shared = if r.memberships > 1 {
            format!(
                r#"<span class="script-shared" title="In {0} categories">×{0}</span>"#,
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

/// A collapsible section heading (`▾ Recommended Scripts`).
fn heading(key: &str, title: &str, open: bool, extra: &str, target: serde_json::Value) -> String {
    let drop = target["category"]
        .as_str()
        .map(|c| format!(r#" data-script-drop="{}""#, esc(c)))
        .unwrap_or_default();
    format!(
        r#"<button type="button" class="script-section" aria-expanded="{open}"{drop} {toggle} {menu}><span class="caret" aria-hidden="true">{arrow}</span>{title}{extra}</button>"#,
        toggle = cmd("script_category_toggle", json!({ "id": key })),
        menu = menu(target),
        arrow = if open { "▾" } else { "▸" },
        title = esc(title),
    )
}

fn rows(list: &[ScriptRow], category: Option<&str>, empty: &str) -> String {
    if list.is_empty() {
        return format!(r#"<p class="script-empty">{}</p>"#, esc(empty));
    }
    let body: String = list
        .iter()
        .take(MAX_ROWS)
        .map(|r| row(r, category))
        .collect();
    format!(
        r#"<ul class="script-rows">{body}</ul>{}"#,
        more(list.len().saturating_sub(MAX_ROWS))
    )
}

/// The script list (Nif Kit's grouped browser): Recommended Scripts, All Scripts with the
/// user's categories, Uncategorized. Its own element (`script-list`), so typing in the search
/// never replaces the search box.
pub fn list(v: &ScriptsView) -> String {
    let rec_open = v.open("@recommended");
    let all_open = v.open("@all");
    let un_open = v.open("@uncategorized");
    let recommended = format!(
        r#"<section class="script-group">{}{}</section>"#,
        heading(
            "@recommended",
            "Recommended Scripts",
            rec_open,
            "",
            json!({ "scripts": "recommended" })
        ),
        if rec_open {
            format!(
                r#"<p class="script-for">For {}</p>{}"#,
                esc(&v.recommended_for),
                rows(&v.recommended, None, "No script is tagged for it.")
            )
        } else {
            String::new()
        }
    );
    let categories: String = v
        .categories
        .iter()
        .map(|c| {
            let count = if c.rows.len() == c.total {
                c.total.to_string()
            } else {
                format!("{} of {}", c.rows.len(), c.total)
            };
            format!(
                r#"<section class="script-category" data-script-category="{id}">{head}{body}</section>"#,
                id = esc(&c.id),
                head = heading(
                    &c.id,
                    &c.title,
                    c.open,
                    &format!(r#"<span class="script-count">{count}</span>"#),
                    json!({ "category": c.id })
                ),
                body = if c.open {
                    rows(&c.rows, Some(&c.id), "Empty")
                } else {
                    String::new()
                },
            )
        })
        .collect();
    let all = format!(
        r#"<section class="script-group">{}{}</section>"#,
        heading(
            "@all",
            "All Scripts",
            all_open,
            "",
            json!({ "scripts": "all" })
        ),
        if !all_open {
            String::new()
        } else if categories.is_empty() {
            r#"<p class="script-empty">No categories yet: right-click All Scripts for New category, or Categories from plugins.</p>"#.to_owned()
        } else {
            format!(r#"<div class="script-categories">{categories}</div>"#)
        }
    );
    let uncategorized = format!(
        r#"<section class="script-group">{}{}</section>"#,
        heading(
            "@uncategorized",
            "Uncategorized",
            un_open,
            "",
            json!({ "scripts": "uncategorized" })
        ),
        if un_open {
            rows(&v.uncategorized, None, "Every script is in a category.")
        } else {
            String::new()
        }
    );
    let filtered = if v.shown < v.total {
        format!(
            r#"<p class="script-for">{} of {} scripts match.</p>"#,
            v.shown, v.total
        )
    } else if v.total == 0 {
        r#"<p class="script-empty">No scripts yet: plugins ship them in <code>scripts</code> components, and New script saves your own.</p>"#.to_owned()
    } else {
        String::new()
    };
    format!("{filtered}{recommended}{all}{uncategorized}")
}

fn filters_panel(f: &Filters) -> String {
    let check = |checked: bool, cmd_attr: String, label: &str| {
        format!(
            r#"<label class="filter-option"><input type="checkbox"{} {cmd_attr}> {}</label>"#,
            if checked { " checked" } else { "" },
            esc(label)
        )
    };
    let plugins: String = f
        .plugins
        .iter()
        .map(|(key, label, on)| check(*on, cmd("script_filter", json!({ "plugin": key })), label))
        .collect();
    let types: String = f
        .types
        .iter()
        .take(MAX_ROWS)
        .map(|(t, on)| check(*on, cmd("script_filter", json!({ "type": t })), t))
        .collect();
    format!(
        r#"<div class="script-filters" role="group" aria-label="Script filters"><p class="hint">Filters narrow the list; they never change what a script runs on.</p><fieldset><legend>Plugins</legend>{plugins}</fieldset>{types_block}<div class="settings-actions"><button type="button" class="btn" {clear}>Clear filters</button><button type="button" class="btn" {done}>Done</button></div></div>"#,
        types_block = if types.is_empty() {
            String::new()
        } else {
            format!("<fieldset><legend>Affected block types</legend>{types}</fieldset>")
        },
        clear = cmd("script_filter", json!({})),
        done = cmd("script_filters_toggle", json!({})),
    )
}

/// The left lane's top: Search scripts, Filters, the naming row, problems, the list.
pub fn browser(v: &ScriptsView) -> String {
    let checked = v.filters.checked();
    let naming = v
        .naming
        .as_ref()
        .map(|(label, draft)| {
            format!(
                r#"<div class="script-naming"><label class="field-label" for="script-name">{}</label><div class="script-toolbar"><input class="input" id="script-name" maxlength="256" value="{}" spellcheck="false" autocomplete="off" data-input-cmd="script_draft" data-args="{{}}"><button type="button" class="btn primary" {}>Save</button><button type="button" class="btn" {}>Cancel</button></div></div>"#,
                esc(label),
                esc(draft),
                cmd("script_name_apply", json!({})),
                cmd("script_name_cancel", json!({})),
            )
        })
        .unwrap_or_default();
    let problems: String = v
        .problems
        .iter()
        .take(64)
        .map(|(p, m)| {
            format!(
                r#"<p class="settings-error"><code>{}</code> {}</p>"#,
                esc(p),
                esc(m)
            )
        })
        .collect();
    format!(
        r#"<div class="script-toolbar"><input class="input" type="search" placeholder="Search scripts" aria-label="Search scripts" aria-controls="script-list" maxlength="256" value="{query}" spellcheck="false" autocomplete="off" data-input-cmd="script_query" data-args="{{}}"><button type="button" class="btn" aria-expanded="{open}" {toggle}>Filters{count}</button><button type="button" class="btn" title="A new script of your own" {new}>New</button></div>{filters}{naming}{err}{problems}<div class="script-list" id="script-list">{list}</div>"#,
        query = esc(&v.query),
        open = v.filters_open,
        toggle = cmd("script_filters_toggle", json!({})),
        count = if checked > 0 {
            format!(" ({checked})")
        } else {
            String::new()
        },
        new = cmd("script_new", json!({})),
        filters = if v.filters_open {
            filters_panel(&v.filters)
        } else {
            String::new()
        },
        err = v.error.as_deref().map(error).unwrap_or_default(),
        list = list(v),
    )
}

/// The right lane's tabs: Batch Configuration, Scripts.
pub fn tabs(pane: Pane) -> String {
    [(Pane::Form, "Batch Configuration"), (Pane::Source, "Scripts")]
        .iter()
        .map(|(p, label)| {
            format!(
                r#"<button type="button" class="script-tab{}" role="tab" aria-selected="{}" {}>{label}</button>"#,
                if *p == pane { " active" } else { "" },
                *p == pane,
                cmd("script_pane", json!({ "pane": p.key() })),
            )
        })
        .collect()
}

fn scalar_control(
    id: &str,
    kind: &InputKind,
    value: &serde_json::Value,
    args: serde_json::Value,
    choices: &[(String, String)],
) -> String {
    let text = match value {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    };
    if !choices.is_empty() {
        let mut options: String = choices
            .iter()
            .map(|(v, l)| {
                format!(
                    r#"<option value="{}"{}>{}</option>"#,
                    esc(v),
                    if *v == text { " selected" } else { "" },
                    esc(l)
                )
            })
            .collect();
        if !text.is_empty() && !choices.iter().any(|(v, _)| *v == text) {
            options.push_str(&format!(
                r#"<option value="{0}" selected>{0}</option>"#,
                esc(&text)
            ));
        }
        return format!(
            r#"<select class="input" id="{id}" data-input-cmd="script_arg" data-args="{}">{options}</select>"#,
            esc(&args.to_string())
        );
    }
    match kind {
        InputKind::Bool => format!(
            r#"<input type="checkbox" id="{id}"{} {}>"#,
            if value.as_bool().unwrap_or(false) || text == "true" {
                " checked"
            } else {
                ""
            },
            cmd("script_arg_toggle", args)
        ),
        _ => format!(
            r#"<input class="input{}" id="{id}" value="{}" inputmode="{}" spellcheck="false" autocomplete="off" data-input-cmd="script_arg" data-args="{}">"#,
            if matches!(kind, InputKind::Int | InputKind::Float) {
                " mono"
            } else {
                ""
            },
            esc(&text),
            match kind {
                InputKind::Int => "numeric",
                InputKind::Float => "decimal",
                _ => "text",
            },
            esc(&args.to_string())
        ),
    }
}

/// The control for one input, generated from its declared type (Nif Kit's generated form).
/// Lists edit one entry per row with Add, Remove and ↑ / ↓.
pub fn input_control(i: &InputView) -> String {
    let id = format!("arg-{}", i.name);
    let label = format!(
        r#"<label class="field-label" for="{id}">{name}{req} <span class="dim">{ty}</span></label>"#,
        id = esc(&id),
        name = esc(&i.name),
        req = if i.required { " *" } else { "" },
        ty = esc(&i.ty),
    );
    let control = match &i.kind {
        InputKind::List(_) | InputKind::Records(_) => {
            let entry = match &i.kind {
                InputKind::List(e) => e.as_ref(),
                _ => &InputKind::Text,
            };
            let items = i.value.as_array().cloned().unwrap_or_default();
            let n = items.len();
            let rows: String = items
                .iter()
                .enumerate()
                .take(1000)
                .map(|(k, item)| {
                    let cells = match &i.kind {
                        InputKind::Records(fields) => fields
                            .iter()
                            .map(|(f, fk)| {
                                format!(
                                    r#"<label class="list-cell"><span class="dim">{}</span>{}</label>"#,
                                    esc(f),
                                    scalar_control(
                                        &format!("{id}-{k}-{f}"),
                                        fk,
                                        item.get(f).unwrap_or(&serde_json::Value::Null),
                                        json!({ "name": i.name, "index": k, "field": f }),
                                        &[]
                                    )
                                )
                            })
                            .collect::<String>(),
                        _ => scalar_control(
                            &format!("{id}-{k}"),
                            entry,
                            item,
                            json!({ "name": i.name, "index": k }),
                            &i.choices,
                        ),
                    };
                    format!(
                        r#"<li class="list-row">{cells}<button type="button" class="btn icon" aria-label="Move entry {p} up"{up_off} {up}>↑</button><button type="button" class="btn icon" aria-label="Move entry {p} down"{down_off} {down}>↓</button><button type="button" class="btn icon" aria-label="Remove entry {p}" {remove}>×</button></li>"#,
                        p = k + 1,
                        up_off = if k == 0 { " disabled" } else { "" },
                        down_off = if k + 1 == n { " disabled" } else { "" },
                        up = cmd("script_list", json!({ "name": i.name, "op": "up", "index": k })),
                        down = cmd("script_list", json!({ "name": i.name, "op": "down", "index": k })),
                        remove = cmd("script_list", json!({ "name": i.name, "op": "remove", "index": k })),
                    )
                })
                .collect();
            format!(
                r#"<ul class="list-field" id="{id}">{rows}</ul><button type="button" class="btn" {add}>Add</button>"#,
                id = esc(&id),
                add = cmd("script_list", json!({ "name": i.name, "op": "add" })),
            )
        }
        kind => scalar_control(
            &esc(&id),
            kind,
            &i.value,
            json!({ "name": i.name }),
            &i.choices,
        ),
    };
    format!(
        r#"<div class="field" data-input="{}">{label}{control}</div>"#,
        esc(&i.name)
    )
}

/// Batch Configuration (Nif Kit's configuration companion): the scope Run captures, the
/// script's form (its HTML form, else generated controls), Validate, Reset inputs and Run, and
/// what a run changed (Apply / Discard), with Undo.
pub fn form(c: Option<&ConfigView>, target: &str) -> String {
    let scope_html = |t: &str| {
        format!(
            r#"<h4>Scope</h4><p>Scope: {}</p><div class="settings-actions"><button type="button" class="btn" {}>Show selection</button></div>"#,
            esc(t),
            cmd("main_tab", json!({ "tab": "workspace" }))
        )
    };
    let Some(c) = c else {
        return format!(
            r#"<header class="script-head"><h2>Batch Configuration</h2><p class="dim">No script chosen</p></header><div class="script-body">{}<p class="dim">Choose a script in the list to configure it.</p></div>"#,
            scope_html(target)
        );
    };
    let diagnostics: String = c.diagnostics.iter().take(64).map(|d| error(d)).collect();
    let controls = match &c.form_html {
        Some(html) => {
            let other: String = c
                .inputs
                .iter()
                .filter(|i| c.other.contains(&i.name))
                .map(input_control)
                .collect();
            format!(
                r#"<div class="script-form-html">{html}</div>{}"#,
                if other.is_empty() {
                    String::new()
                } else {
                    format!("<h4>Other inputs</h4>{other}")
                }
            )
        }
        None if c.inputs.is_empty() => r#"<p class="dim">No inputs.</p>"#.to_owned(),
        None => c.inputs.iter().map(input_control).collect(),
    };
    let pending = c
        .pending
        .as_ref()
        .map(|p| {
            let docs: String = p
                .documents
                .iter()
                .map(|(path, what)| format!("<li><code>{}</code> {}</li>", esc(path), esc(what)))
                .collect();
            let failed: String = p
                .failed
                .iter()
                .map(|(path, e)| {
                    format!(
                        r#"<li><code>{}</code> <span class="settings-error">{}</span></li>"#,
                        esc(path),
                        esc(e)
                    )
                })
                .collect();
            notice(&format!(
                r#"<b>The run changed {n} document{s}.</b> Nothing is written until you apply it; the files must be unchanged since the run read them.<ul class="rows">{docs}</ul>{failed_block}<div class="settings-actions"><button type="button" class="btn primary"{apply_off} {apply}>Apply</button><button type="button" class="btn" {discard}>Discard</button></div>"#,
                n = p.documents.len(),
                s = if p.documents.len() == 1 { "" } else { "s" },
                failed_block = if failed.is_empty() {
                    String::new()
                } else {
                    format!(r#"<p>Left unchanged:</p><ul class="rows">{failed}</ul>"#)
                },
                apply_off = if p.documents.is_empty() { " disabled" } else { "" },
                apply = cmd("script_apply", json!({})),
                discard = cmd("script_discard", json!({})),
            ))
        })
        .unwrap_or_default();
    let undo = if c.undo.is_empty() {
        String::new()
    } else {
        format!(
            r#"<p class="hint">The last applied run changed {}. <button type="button" class="btn" {}>Undo run</button></p>"#,
            esc(&c.undo.join(", ")),
            cmd("script_undo", json!({}))
        )
    };
    let reports: String = c
        .configure_reports
        .iter()
        .take(200)
        .map(|r| format!("<li>{}</li>", esc(r)))
        .collect();
    format!(
        r#"<header class="script-head"><h2>{title}</h2><p class="dim">{pack} · Scope {scope}{saved}</p></header><div class="script-body">{desc}{diagnostics}
{scope_html}
<h4>Inputs</h4>{controls}{reports_block}
{consent}<div class="settings-actions"><button type="button" class="btn primary"{run_off} {run}>{run_label}</button>{cancel}<button type="button" class="btn" {validate}>Validate</button><button type="button" class="btn" {reset}>Reset inputs</button><button type="button" class="btn" {source}>View script</button></div>
{pending}{undo}</div>"#,
        title = esc(&c.title),
        pack = esc(&c.pack),
        scope = esc(&c.scope),
        saved = if c.saved { " · saved copy" } else { "" },
        desc = if c.description.is_empty() {
            String::new()
        } else {
            format!("<p>{}</p>", esc(&c.description))
        },
        scope_html = scope_html(&c.target),
        reports_block = if reports.is_empty() {
            String::new()
        } else {
            format!(r#"<ul class="rows dim">{reports}</ul>"#)
        },
        run_off = if c.can_run && c.running.is_none() && c.undecided.is_none() {
            ""
        } else {
            " disabled"
        },
        consent = c
            .undecided
            .as_deref()
            .map(|why| notice(&format!(
                r#"<p>{}</p><div class="settings-actions"><button type="button" class="btn" {}>Allow to run programs</button></div>"#,
                esc(why),
                cmd("script_allow", json!({}))
            )))
            .unwrap_or_default(),
        cancel = c
            .running
            .map(|(done, all)| format!(
                r#"<button type="button" class="btn" {}>Cancel</button><span class="dim">{done} of {all} jobs</span>"#,
                cmd("script_cancel", json!({}))
            ))
            .unwrap_or_default(),
        run = cmd("script_run", json!({})),
        run_label = esc(&c.run_label),
        validate = cmd("script_validate", json!({})),
        reset = cmd("script_reset", json!({})),
        source = cmd("script_pane", json!({ "pane": "source" })),
    )
}

/// The Scripts tab's editor bar: the script's title, Script / Form, Edit copy (packaged) or
/// Save (a saved copy), Validate, Find, Undo, Redo, Import, Export, Close. Find, Undo and Redo
/// go to the shared editor; the rest are Rust commands.
pub fn source_bar(b: Option<&SourceBar>) -> String {
    let Some(b) = b else {
        return r#"<span class="editor-path dim">No script chosen: choose one in the list.</span>"#
            .into();
    };
    let toggle = |part: Part, label: &str| {
        format!(
            r#"<button class="btn{}" aria-pressed="{}" {}>{label}</button>"#,
            if b.part == part { " pressed" } else { "" },
            b.part == part,
            cmd(
                "script_part",
                json!({ "part": if part == Part::Script { "script" } else { "form" } })
            )
        )
    };
    let edit = if b.read_only {
        format!(
            r#"<button class="btn" title="A copy of your own you can change" {}>Edit copy</button>"#,
            cmd("script_edit_copy", json!({}))
        )
    } else {
        format!(
            r#"<button class="btn{}" data-editor-save title="Save (Ctrl+S)"{}>Save</button>"#,
            if b.dirty { " primary" } else { "" },
            if b.dirty { "" } else { " disabled" }
        )
    };
    format!(
        r#"<span class="editor-path" title="{path}"><b>{title}</b>{ro}</span><span class="editor-actions">{script}{form}{edit}<button class="btn" {validate}>Validate</button><button class="btn" data-text-editor-command="find" title="Find (Ctrl+F)">Find</button><button class="btn" data-text-editor-command="undo" title="Undo (Ctrl+Z)">Undo</button><button class="btn" data-text-editor-command="redo" title="Redo (Ctrl+Y)">Redo</button>{import}<button class="btn" {export}>Export</button><button class="btn" {close}>Close</button></span><span class="editor-pos" id="editor-pos"></span>"#,
        path = esc(&b.path),
        title = esc(&b.title),
        ro = if b.read_only { " (read-only)" } else { "" },
        script = toggle(Part::Script, "Script"),
        form = toggle(Part::Form, if b.has_form { "Form" } else { "Form (none)" }),
        validate = cmd("script_validate", json!({})),
        import = if b.read_only {
            String::new()
        } else {
            format!(
                r#"<button class="btn" title="Replace the script or its form with a .pws or .form.html file" {}>Import</button>"#,
                cmd("script_import", json!({}))
            )
        },
        export = cmd("script_export", json!({})),
        close = cmd("script_close", json!({})),
    )
}

/// Settings → Scripts: where scripts and the organization are kept.
pub fn organization(
    scripts: usize,
    saved: usize,
    categories: usize,
    folder: &str,
    categories_file: &str,
    err: Option<&str>,
) -> String {
    format!(
        r#"<h3>Scripts</h3>{err}<p class="hint">Scripts are PatchScript (<code>.pws</code>): plugins ship them in <code>scripts</code> components, and your own copies are saved in the data folder. They call the functions plugins register, the same ones the CLI and agents call. Your categories never change what a script does.</p>
<p>{scripts} scripts · {saved} saved copies · {categories} categories</p>
<div class="settings-actions"><button type="button" class="btn primary" {open}>Open the Scripts tab</button><button type="button" class="btn" title="One category per plugin script pack, unless one already holds its scripts" {seed}>Categories from plugins</button></div>
<p class="dim">Saved copies: <code>{folder}</code><br>Categories: <code>{categories_file}</code></p>"#,
        err = err.map(error).unwrap_or_default(),
        open = cmd("main_tab", json!({ "tab": "scripts" })),
        seed = cmd("script_seed", json!({})),
        folder = esc(folder),
        categories_file = esc(categories_file),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(reference: &str, selected: bool) -> ScriptRow {
        ScriptRow {
            reference: reference.into(),
            title: reference.split(':').nth(1).unwrap_or("").into(),
            pack: "Core scripts".into(),
            scope: "block".into(),
            available: reference != "gone:x",
            memberships: if reference == "core:undeclared" { 2 } else { 1 },
            selected,
            ..Default::default()
        }
    }

    // Nif Kit's browser: Recommended, All Scripts with categories, Uncategorized; collapsed
    // sections list nothing; rows carry a right-click target.
    #[test]
    fn the_browser_lists_recommended_categories_and_uncategorized() {
        let mut v = ScriptsView {
            recommended: vec![r("core:claim", false)],
            recommended_for: "2 selected blocks".into(),
            categories: vec![
                CategoryView {
                    id: "cat-1".into(),
                    title: "Build".into(),
                    open: true,
                    rows: vec![r("core:undeclared", true), r("gone:x", false)],
                    total: 2,
                },
                CategoryView {
                    id: "cat-2".into(),
                    title: "Closed".into(),
                    open: false,
                    rows: vec![r("core:hidden", false)],
                    total: 1,
                },
            ],
            uncategorized: vec![r("core:other", false)],
            filters: Filters {
                plugins: vec![("core".into(), "Core".into(), true)],
                types: vec![("architecture.system".into(), false)],
            },
            problems: vec![("bad".into(), "scripts `x`: broken".into())],
            total: 4,
            shown: 4,
            ..Default::default()
        };
        let html = browser(&v);
        for want in [
            "Recommended Scripts",
            "For 2 selected blocks",
            "All Scripts",
            "Uncategorized",
            r#"id="script-list""#,
            "Search scripts",
            "Filters (1)",
            "script_new",
            "×2",
            "unavailable",
            "script-row selected",
            "scripts `x`: broken",
            &esc(r#"{"category":"cat-1","script":"core:undeclared"}"#),
        ] {
            assert!(html.contains(want), "{want}: {html}");
        }
        assert!(
            !html.contains(">hidden<"),
            "a closed category lists nothing"
        );
        assert!(!html.contains("Clear filters"), "filters are closed");
        v.filters_open = true;
        v.closed = vec!["@all".into(), "@recommended".into()];
        v.naming = Some(("New category".into(), "Mine".into()));
        let html = browser(&v);
        assert!(html.contains("Clear filters") && html.contains("Affected block types"));
        assert!(!html.contains(">Build<"), "All Scripts is collapsed");
        assert!(html.contains(r#"value="Mine""#) && html.contains("script_name_apply"));
        let empty = list(&ScriptsView::default());
        assert!(empty.contains("No scripts yet"));
    }

    #[test]
    fn the_form_shows_scope_inputs_run_and_pending_changes() {
        assert!(form(None, "no ACF open").contains("No script chosen"));
        let mut c = ConfigView {
            reference: "core:claim".into(),
            title: "Claim modules".into(),
            pack: "Core scripts".into(),
            scope: "block".into(),
            inputs: vec![
                InputView {
                    name: "Prefix".into(),
                    ty: "string".into(),
                    kind: InputKind::Text,
                    value: json!("a<b"),
                    ..Default::default()
                },
                InputView {
                    name: "Dry".into(),
                    ty: "bool".into(),
                    kind: InputKind::Bool,
                    value: json!(true),
                    ..Default::default()
                },
                InputView {
                    name: "Tags".into(),
                    ty: "array<string>".into(),
                    kind: InputKind::List(Box::new(InputKind::Text)),
                    value: json!(["x", "y"]),
                    ..Default::default()
                },
                InputView {
                    name: "Pick".into(),
                    ty: "string".into(),
                    kind: InputKind::Text,
                    value: json!("b"),
                    choices: vec![("a".into(), "A".into())],
                    ..Default::default()
                },
            ],
            target: "2 selected blocks in patchwork.acf".into(),
            run_label: "Run on 2 selected blocks".into(),
            can_run: true,
            running: None,
            undecided: None,
            ..Default::default()
        };
        let html = form(Some(&c), "");
        for want in [
            "<h2>Claim modules</h2>",
            "Scope: 2 selected blocks in patchwork.acf",
            r#"value="a&lt;b""#,
            r#"type="checkbox" id="arg-Dry" checked"#,
            "Move entry 2 down\" disabled",
            "script_list",
            r#"<option value="b" selected>b</option>"#,
            "Run on 2 selected blocks",
            "script_validate",
            "Reset inputs",
        ] {
            assert!(html.contains(want), "{want}: {html}");
        }
        c.form_html = Some(r#"<p class="pw-sf-note">Bound</p>"#.into());
        c.other = vec!["Dry".into()];
        c.pending = Some(PendingView {
            documents: vec![("a.acf".into(), "1 block changed".into())],
            failed: vec![("b.acf".into(), "boom".into())],
        });
        c.undo = vec!["c.acf".into()];
        let html = form(Some(&c), "");
        assert!(html.contains("Other inputs") && html.contains("pw-sf-note"));
        assert!(!html.contains("arg-Prefix"), "the form binds it");
        assert!(
            html.contains("script_apply") && html.contains("boom") && html.contains("Undo run")
        );
        assert!(
            tabs(Pane::Source).contains(r#"script-tab active" role="tab" aria-selected="true""#)
        );
    }

    #[test]
    fn the_source_bar_offers_edit_copy_or_save() {
        assert!(source_bar(None).contains("No script chosen"));
        let mut b = SourceBar {
            reference: "core:claim".into(),
            title: "Claim modules".into(),
            read_only: true,
            has_form: true,
            path: "plugins/core/scripts/claim.pws".into(),
            ..Default::default()
        };
        let html = source_bar(Some(&b));
        assert!(html.contains("(read-only)") && html.contains("script_edit_copy"));
        assert!(!html.contains("data-editor-save") && !html.contains("script_import"));
        assert!(html.contains(r#"btn pressed" aria-pressed="true""#));
        b.read_only = false;
        b.dirty = true;
        b.part = Part::Form;
        let html = source_bar(Some(&b));
        assert!(
            html.contains(r#"btn primary" data-editor-save"#) && html.contains("script_import")
        );
        assert!(
            organization(3, 1, 2, "data/scripts", "c.json", None).contains("Open the Scripts tab")
        );
    }
}

/// One action in Block Details' Scripts subtab.
#[derive(Debug, Clone)]
pub struct BlockAction {
    pub id: String,
    pub title: String,
    pub pack: String,
    pub description: String,
    /// Inputs to fill first, so it opens in the Scripts tab instead of running.
    pub inputs: bool,
}

/// Block Details' Scripts subtab: the actions explicitly tagged for this block's type (`All`
/// alone never lists one). Choosing a tab or an action runs nothing; Run is captured on exactly
/// this block.
pub fn block_actions(block: &str, actions: &[BlockAction], running: bool) -> String {
    if actions.is_empty() {
        return r#"<p class="dim">No script is tagged for this block's type.</p>"#.to_owned();
    }
    let rows: String = actions
        .iter()
        .map(|a| {
            let button = if a.inputs {
                format!(
                    r#"<button type="button" class="btn" {}>Configure</button>"#,
                    cmd("script_open", json!({ "reference": a.id }))
                )
            } else {
                format!(
                    r#"<button type="button" class="btn"{} {}>Run</button>"#,
                    if running { " disabled" } else { "" },
                    cmd(
                        "script_run_block",
                        json!({ "reference": a.id, "block": block })
                    )
                )
            };
            format!(
                r#"<li><b>{}</b> <span class="dim">{}</span><p class="hint">{}</p>{button}</li>"#,
                esc(&a.title),
                esc(&a.pack),
                esc(&a.description),
            )
        })
        .collect();
    format!(r#"<ul class="rows">{rows}</ul>"#)
}

//! The Scripts tab, as HTML (ADR 0004): Nif Kit's Batch workspace (`batchWorkspace.ts`,
//! `scriptBrowser.ts`, `scriptConfiguration.ts`, `sourceScriptWorkspace.ts`,
//! `scriptConsole.ts`) without NIF specifics.
//!
//! Its own lanes, kept in the page (`#scripts-main`), so the shared text editor and the console
//! can sit in them without being rebuilt: on the left the script browser (search, Filters,
//! Recommended Scripts, All Scripts by category, Uncategorized) over the Program console; on the
//! right two tabs, **Batch Configuration** (the chosen script's scope and arguments, Run) and
//! **Scripts** (its source, read-only, in the shared editor). Scripts are the functions plugins
//! register (ADR 0017); PatchScript sources join them once `pw-script` lands.

use serde_json::json;

use crate::settings::{code, error, list_or_dash, more, pill, MAX_ROWS};
use crate::{cmd, esc};

/// The right lane's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pane {
    /// Batch Configuration: scope, arguments, Run.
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

#[derive(Debug, Clone, Default)]
pub struct ScriptRow {
    /// The function name (`patchwork:rebuild`).
    pub reference: String,
    /// What the list shows (`Rebuild`), with the plugin when two would read alike.
    pub title: String,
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
    pub title: String,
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

/// Where a script's source was found.
#[derive(Debug, Clone, Default)]
pub struct SourceView {
    /// Root-relative path and line of its registration, when found in the Work Space.
    pub location: Option<(String, usize)>,
    /// The file, for Open in code tab.
    pub file: Option<String>,
    /// The text shown, for Copy (left out when too large).
    pub copy: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ScriptsView {
    /// Scripts for what is selected in the Workspace (or offered on blocks when nothing is).
    pub recommended: Vec<ScriptRow>,
    /// What Recommended is for (`2 selected blocks`, `right-click actions`).
    pub recommended_for: String,
    pub categories: Vec<CategoryView>,
    pub uncategorized: Vec<ScriptRow>,
    /// Collapsed sections: `@recommended`, `@all`, `@uncategorized`.
    pub closed: Vec<String>,
    /// Plugin sources to filter by: (plugin, checked). None checked means all.
    pub sources: Vec<(String, bool)>,
    pub filters_open: bool,
    /// A category being named: what the row says (`New category`, `Rename Build`) and the name
    /// typed so far.
    pub naming: Option<(String, String)>,
    pub query: String,
    pub pane: Pane,
    pub selected: Option<ScriptConfig>,
    /// The scope the chosen script runs on: the open ACF and its selection.
    pub scope: String,
    /// Why the categories could not be read or saved.
    pub error: Option<String>,
    /// Registered functions in all, and how many pass the filters.
    pub total: usize,
    pub shown: usize,
}

impl ScriptsView {
    fn open(&self, key: &str) -> bool {
        !self.closed.iter().any(|c| c == key)
    }
}

/// A `data-menu` attribute: right-click on a row or heading (`script_menu`).
fn menu(target: serde_json::Value) -> String {
    format!(r#"data-menu="{}""#, esc(&target.to_string()))
}

fn row(r: &ScriptRow, category: Option<&str>) -> String {
    format!(
        r#"<li class="script-row{sel}{off}" title="{tip}" {menu}><button type="button" class="script-name" {select}>{title}</button>{shared}{missing}</li>"#,
        sel = if r.selected { " selected" } else { "" },
        off = if r.available { "" } else { " unavailable" },
        tip = esc(&format!("{} · {}", r.reference, r.description)),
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
    format!(
        r#"<button type="button" class="script-section" aria-expanded="{open}" {toggle} {menu}><span class="caret" aria-hidden="true">{arrow}</span>{title}{extra}</button>"#,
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

/// The script list (Nif Kit's script browser tree): Recommended Scripts, All Scripts with the
/// user's categories, Uncategorized. Its own element (`script-list`) so typing in the search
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
                rows(&v.recommended, None, "No script applies to it.")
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
        if all_open {
            if categories.is_empty() {
                r#"<p class="script-empty">No categories yet: right-click here for New category.</p>"#.to_owned()
            } else {
                format!(r#"<div class="script-categories">{categories}</div>"#)
            }
        } else {
            String::new()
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
    } else {
        String::new()
    };
    format!("{filtered}{recommended}{all}{uncategorized}")
}

/// The left lane's top: Search scripts, Filters, the list.
pub fn browser(v: &ScriptsView) -> String {
    let checked = v.sources.iter().filter(|(_, on)| *on).count();
    let filters = if v.filters_open {
        let chips: String = v
            .sources
            .iter()
            .map(|(p, on)| {
                format!(
                    r#"<label class="filter-option"><input type="checkbox"{} {}> {}</label>"#,
                    if *on { " checked" } else { "" },
                    cmd("script_filter", json!({ "plugin": p })),
                    esc(p)
                )
            })
            .collect();
        format!(
            r#"<div class="script-filters" role="group" aria-label="Script filters"><p class="hint">Show scripts from these plugins (none checked: all). Filters never change what a script runs on.</p>{chips}<div class="settings-actions"><button type="button" class="btn" {clear}>Clear filters</button><button type="button" class="btn" {done}>Done</button></div></div>"#,
            clear = cmd("script_filter", json!({ "plugin": null })),
            done = cmd("script_filters_toggle", json!({})),
        )
    } else {
        String::new()
    };
    format!(
        r#"<div class="script-toolbar"><input class="input" type="search" placeholder="Search scripts" aria-label="Search scripts" aria-controls="script-list" maxlength="256" value="{query}" spellcheck="false" autocomplete="off" data-input-cmd="script_query" data-args="{{}}"><button type="button" class="btn" aria-expanded="{open}" {toggle}>Filters{count}</button></div>{filters}{naming}{err}<div class="script-list" id="script-list">{list}</div>"#,
        query = esc(&v.query),
        open = v.filters_open,
        toggle = cmd("script_filters_toggle", json!({})),
        count = if checked > 0 {
            format!(" ({checked})")
        } else {
            String::new()
        },
        naming = v.naming.as_ref().map(|(label, draft)| format!(
            r#"<div class="script-naming"><label class="field-label" for="script-name">{}</label><div class="script-toolbar"><input class="input" id="script-name" maxlength="256" value="{}" spellcheck="false" autocomplete="off" data-input-cmd="script_draft" data-args="{{}}"><button type="button" class="btn primary" {}>Save</button><button type="button" class="btn" {}>Cancel</button></div></div>"#,
            esc(label),
            esc(draft),
            cmd("script_name_apply", json!({})),
            cmd("script_name_cancel", json!({})),
        )).unwrap_or_default(),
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

/// Batch Configuration (Nif Kit's configuration companion): the chosen script's scope and only
/// its real arguments, Run, its right-click actions and categories.
pub fn form(c: Option<&ScriptConfig>, scope: &str) -> String {
    let scope_html = format!(
        r#"<h4>Scope</h4><p>Scope: {}</p><div class="settings-actions"><button type="button" class="btn" {}>Show selection</button></div>"#,
        esc(scope),
        cmd("main_tab", json!({ "tab": "workspace" }))
    );
    let Some(c) = c else {
        return format!(
            r#"<header class="script-head"><h2>Batch Configuration</h2><p class="dim">No script chosen</p></header><div class="script-body">{scope_html}<p class="dim">Choose a script in the list to configure it.</p></div>"#
        );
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
        r#"<header class="script-head"><h2>{title}</h2><p class="dim">{name} · {plugin}</p></header><div class="script-body"><p>{desc}</p>{unavailable}
{scope_html}
<h4>Arguments</h4>{params}
<div class="settings-actions"><button type="button" class="btn primary"{run_off} {run}>{run_label}</button><button type="button" class="btn" {source}>View script</button></div><p class="hint">{effects} Runs like <code>patchwork call {name}</code>; output goes to the Program console. Returns {returns}.</p>
{actions_block}<h4>Categories</h4>{membership}</div>"#,
        title = esc(&c.title),
        name = esc(&c.reference),
        plugin = esc(&c.plugin),
        desc = esc(&c.description),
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
        source = cmd("script_pane", json!({ "pane": "source" })),
        effects = if write {
            pill("warn", "Writes")
        } else {
            pill("ok", "Reads only")
        },
        returns = code(&c.returns),
        actions_block = if actions.is_empty() {
            String::new()
        } else {
            format!(r#"<h4>Right-click actions</h4><ul class="rows">{actions}</ul>"#)
        },
        membership = if membership.is_empty() {
            r#"<p class="dim">No categories yet: right-click All Scripts for New category.</p>"#
                .to_owned()
        } else {
            format!(r#"<div class="chips">{membership}</div>"#)
        },
    )
}

/// The Scripts tab's editor bar (Nif Kit's source toolbar, the commands that work here): the
/// script read-only, Form, Find, Copy, Open in code tab, Close. Find goes to the shared editor.
pub fn source_bar(c: Option<&ScriptConfig>, s: &SourceView) -> String {
    let Some(c) = c else {
        return r#"<span class="editor-path dim">No script chosen: choose one in the list.</span>"#
            .into();
    };
    let location = s.location.as_ref().map_or_else(
        || "declaration (no source in the Work Space)".to_owned(),
        |(p, l)| format!("{p}:{l}"),
    );
    let copy = s
        .copy
        .as_deref()
        .map(|t| {
            format!(
                r#"<button class="btn" data-copy="{}" title="Copy the text shown">Copy</button>"#,
                esc(t)
            )
        })
        .unwrap_or_default();
    let open = s
        .file
        .as_deref()
        .map(|f| {
            format!(
                r#"<button class="btn" title="Open the file in a code tab in the Workspace" {}>Open in code tab</button>"#,
                cmd(
                    "script_open_source",
                    json!({ "path": f, "line": s.location.as_ref().map(|l| l.1) })
                )
            )
        })
        .unwrap_or_default();
    format!(
        r#"<span class="editor-path" title="{name}"><b>{title}</b> (read-only)</span><span class="editor-actions"><span class="dim script-where">{plugin} · {loc}</span><button class="btn pressed" aria-pressed="true">Script</button><button class="btn" {form}>Form</button><button class="btn" data-text-editor-command="find" title="Find (Ctrl+F)">Find</button>{copy}{open}<button class="btn" {close}>Close</button></span><span class="editor-pos" id="editor-pos"></span>"#,
        name = esc(&c.reference),
        title = esc(&c.title),
        plugin = esc(&c.plugin),
        loc = esc(&location),
        form = cmd("script_pane", json!({ "pane": "form" })),
        close = cmd("script_close", json!({})),
    )
}

/// What the Scripts tab shows when no source file holds a script: its declaration, in the
/// shape of a script header (Nif Kit's `Name` / `Input` lines).
pub fn declaration(c: &ScriptConfig) -> String {
    let mut out = format!("Name \"{}\"\n", c.reference);
    for line in c.description.lines() {
        out.push_str(&format!("// {line}\n"));
    }
    for p in &c.params {
        out.push_str(&format!(
            "Input {} {}{}  // {}\n",
            p.ty,
            p.name,
            if p.required { "" } else { " (optional)" },
            p.description
        ));
    }
    out.push_str(&format!(
        "Effects {}\nReturns {}\n",
        if c.effects == "write" { "Write" } else { "Read" },
        c.returns
    ));
    for (label, on) in &c.actions {
        out.push_str(&format!("Action \"{label}\" on {}\n", on.join(", ")));
    }
    out.push_str(&format!(
        "\n// Registered by the `{}` plugin. Its implementation is native code outside this Work Space.\n",
        c.plugin
    ));
    out
}

/// Settings → Scripts: where the organization is kept and how to manage it.
pub fn organization(categories: usize, memberships: usize, file: &str, err: Option<&str>) -> String {
    format!(
        r#"<h3>Scripts</h3>{err}<p class="hint">Scripts are the functions plugins register (ADR 0017), the same ones the CLI and agents call. The Scripts tab browses, configures and runs them; your categories never change what a script does.</p>
<p>{categories} categories · {memberships} memberships</p>
<div class="settings-actions"><button type="button" class="btn primary" {open}>Open the Scripts tab</button><button type="button" class="btn" title="One category per plugin, unless one already holds its functions" {seed}>Categories from plugins</button></div>
<p class="dim">Categories: {file}</p>"#,
        err = err.map(error).unwrap_or_default(),
        open = cmd("main_tab", json!({ "tab": "scripts" })),
        seed = cmd("script_seed", json!({ "plugin": null })),
        file = code(file),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(reference: &str, selected: bool) -> ScriptRow {
        ScriptRow {
            reference: reference.into(),
            title: reference.split(':').nth(1).unwrap_or("").into(),
            plugin: "patchwork".into(),
            available: reference != "gone:x",
            memberships: if reference == "patchwork:rebuild" { 2 } else { 1 },
            selected,
            ..Default::default()
        }
    }

    fn config() -> ScriptConfig {
        ScriptConfig {
            reference: "patchwork:rebuild".into(),
            title: "Rebuild".into(),
            plugin: "patchwork".into(),
            effects: "write".into(),
            params: vec![ParamView {
                name: "repos".into(),
                ty: "list".into(),
                value: "a<b".into(),
                ..Default::default()
            }],
            actions: vec![("Rebuild".into(), vec!["core.repo".into()])],
            membership: vec![("cat-1".into(), "Build".into(), true)],
            available: true,
            ..Default::default()
        }
    }

    // Nif Kit's browser: Recommended, All Scripts with categories, Uncategorized; collapsed
    // sections list nothing; rows carry a right-click target.
    #[test]
    fn the_browser_lists_recommended_categories_and_uncategorized() {
        let mut v = ScriptsView {
            recommended: vec![r("patchwork:rebuild", false)],
            recommended_for: "right-click actions".into(),
            categories: vec![
                CategoryView {
                    id: "cat-1".into(),
                    title: "Build".into(),
                    open: true,
                    rows: vec![r("patchwork:rebuild", true), r("gone:x", false)],
                    total: 2,
                },
                CategoryView {
                    id: "cat-2".into(),
                    title: "Closed".into(),
                    open: false,
                    rows: vec![r("patchwork:search", false)],
                    total: 1,
                },
            ],
            uncategorized: vec![r("patchwork:search", false)],
            sources: vec![("patchwork".into(), true)],
            total: 3,
            shown: 3,
            ..Default::default()
        };
        let html = browser(&v);
        for want in [
            "Recommended Scripts",
            "All Scripts",
            "Uncategorized",
            r#"id="script-list""#,
            "Search scripts",
            "Filters (1)",
            "×2",
            "unavailable",
            r#"script-row selected"#,
            &esc(r#"{"category":"cat-1","script":"patchwork:rebuild"}"#),
        ] {
            assert!(html.contains(want), "{want}: {html}");
        }
        assert!(!html.contains(">search<") || html.matches(">search<").count() == 1, "the closed category lists nothing");
        assert!(!html.contains("Clear filters"), "filters are closed");
        v.filters_open = true;
        v.closed = vec!["@all".into(), "@recommended".into()];
        let html = browser(&v);
        assert!(html.contains("Clear filters") && html.contains(" checked"));
        assert!(!html.contains("Build"), "All Scripts is collapsed: {html}");
        assert!(!html.contains("For right-click actions"));
    }

    #[test]
    fn the_form_shows_scope_arguments_and_run() {
        let html = form(None, "no ACF open");
        assert!(html.contains("No script chosen") && html.contains("Scope: no ACF open"));
        let c = config();
        let html = form(Some(&c), "2 selected blocks in patchwork.acf");
        for want in [
            "<h2>Rebuild</h2>",
            "Writes",
            r#"value="a&lt;b""#,
            "script_run",
            "View script",
            "core.repo",
            r#"aria-checked="true""#,
            "Show selection",
        ] {
            assert!(html.contains(want), "{want}: {html}");
        }
        assert!(tabs(Pane::Source).contains(r#"script-tab active" role="tab" aria-selected="true" data-cmd="script_pane" data-args="{&quot;pane&quot;:&quot;source&quot;}""#));
    }

    #[test]
    fn the_source_bar_and_declaration() {
        assert!(source_bar(None, &SourceView::default()).contains("No script chosen"));
        let c = config();
        let found = SourceView {
            location: Some(("crates/pw-host/src/builtin.rs".into(), 170)),
            file: Some("J:/PatchWork/crates/pw-host/src/builtin.rs".into()),
            copy: Some("fn x() {}".into()),
        };
        let bar = source_bar(Some(&c), &found);
        for want in [
            "(read-only)",
            "builtin.rs:170",
            r#"data-text-editor-command="find""#,
            r#"data-copy="fn x() {}""#,
            "script_open_source",
            "script_close",
        ] {
            assert!(bar.contains(want), "{want}: {bar}");
        }
        let bar = source_bar(Some(&c), &SourceView::default());
        assert!(bar.contains("declaration") && !bar.contains("Open in code tab"));
        let d = declaration(&c);
        assert!(d.starts_with("Name \"patchwork:rebuild\"\n"));
        assert!(d.contains("Input list repos (optional)"));
        assert!(d.contains("Effects Write") && d.contains("Action \"Rebuild\" on core.repo"));
        assert!(organization(2, 5, "f.json", None).contains("Open the Scripts tab"));
    }
}

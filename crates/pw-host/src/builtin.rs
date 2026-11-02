//! PatchWork's own plugin, `patchwork`, registering through the same [`Registrar`] calls as any
//! plugin (ADR 0017): the text viewer every file has, and functions over any ACF. Every other
//! capability — block-graph, knowledge-graph, the architecture functions — is plugins' own
//! code in their plugin folders (the PatchWork-Plugins repository), loaded with the user's
//! consent.

use serde_json::{json, Value};

use crate::{
    text, Accepts, Args, Context, Effects, FunctionDecl, Param, ParamType, Plugin, PluginInfo,
    Registrar, RenderPluginDecl, HOST_API,
};

/// The built-in plugins, in load order.
pub fn plugins() -> Vec<Box<dyn Plugin>> {
    vec![Box::new(Patchwork)]
}

fn info(id: &str) -> PluginInfo {
    PluginInfo {
        id: id.to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        api: HOST_API,
    }
}

fn decl(name: &str, description: &str, params: Vec<Param>, returns: &str) -> FunctionDecl {
    FunctionDecl {
        name: name.to_owned(),
        version: 1,
        description: description.to_owned(),
        params,
        returns: returns.to_owned(),
        effects: Effects::Read,
        actions: vec![],
    }
}

fn file_param() -> Param {
    Param::required(
        "file",
        ParamType::Path,
        "The ACF, relative to the caller's folder.",
    )
}

pub struct Patchwork;

impl Plugin for Patchwork {
    fn info(&self) -> PluginInfo {
        info("patchwork")
    }

    fn load(&self, r: &mut Registrar) -> Result<(), String> {
        // The text viewer: every file has it, at the lowest priority (ADR 0016/0017).
        r.render_plugin(RenderPluginDecl::new(
            "text@1",
            "Text",
            &["*"],
            Accepts::Any,
            i32::MIN,
            || Box::new(pw_render::TextView::default()),
        ))?;
        r.function(
            decl(
                "patchwork:validate",
                "Validate an ACF against the loaded block types: every block-model rule.",
                vec![file_param()],
                "{ valid, diagnostics: List<Diagnostic> }",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let acf = ctx.acf(text(a, "file").unwrap_or_default())?;
                let d = acf.validate(&ctx.plugins.registry);
                Ok(json!({ "valid": d.is_empty(), "diagnostics": d }))
            }),
        )?;
        r.function(
            decl(
                "patchwork:block",
                "One block: its fields and links, the blocks that link to it, and its owner.",
                vec![
                    file_param(),
                    Param::required("id", ParamType::Block, "The block's id."),
                ],
                "{ block, incoming: List<{ label, from }>, owner }",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let acf = ctx.acf(text(a, "file").unwrap_or_default())?;
                let id = text(a, "id").unwrap_or_default();
                let b = acf
                    .blocks
                    .iter()
                    .find(|b| b.id == id)
                    .ok_or_else(|| format!("no block `{id}`"))?;
                let incoming: Vec<Value> = acf
                    .blocks
                    .iter()
                    .flat_map(|x| {
                        x.links
                            .iter()
                            .filter(|(_, ts)| ts.iter().any(|t| t == id))
                            .map(move |(label, _)| json!({ "label": label, "from": x.id }))
                    })
                    .take(1000)
                    .collect();
                let owner = pw_core::acf::owners(&ctx.plugins.registry, &acf)
                    .get(id)
                    .map(|o| (*o).to_owned());
                Ok(json!({ "block": b, "incoming": incoming, "owner": owner }))
            }),
        )?;
        r.function(
            decl(
                "patchwork:block_types",
                "Every registered block type: id, title, the plugin that declared it, its parent.",
                vec![],
                "List<{ id, title, plugin, extends }>",
            ),
            Box::new(|ctx: &Context, _: &Args| {
                Ok(ctx
                    .plugins
                    .registry
                    .types()
                    .map(|t| {
                        json!({ "id": t.id, "title": t.decl.title, "plugin": t.plugin,
                                "extends": ctx.plugins.registry.ancestry(&t.id).get(1) })
                    })
                    .collect())
            }),
        )?;
        r.function(
            decl(
                "patchwork:search",
                "Search file paths and contents across the Work Space (bounded; says when cut).",
                vec![
                    Param::required("query", ParamType::Text, "Words to find."),
                    Param::optional("max", ParamType::Int, "Most hits (default 200)."),
                ],
                "{ hits: List<{ root, path, line?, text? }>, truncated, … }",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let mut q = pw_store::search::Query::new(text(a, "query").unwrap_or_default());
                if let Some(m) = a.get("max").and_then(Value::as_i64) {
                    q.max_hits = m.clamp(1, 5000) as usize;
                }
                serde_json::to_value(pw_store::search::search(ctx.workspace, &q))
                    .map_err(|e| e.to_string())
            }),
        )?;
        r.function(
            decl(
                "patchwork:render_profiles",
                "The render profiles that admit an ACF, and the default one (none: plain text).",
                vec![file_param()],
                "{ default, profiles: List<Admission> }",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let acf = ctx.acf(text(a, "file").unwrap_or_default())?;
                let (profiles, default) = ctx.plugins.admissions(&acf);
                Ok(json!({ "default": default, "profiles": profiles }))
            }),
        )?;
        // Rebuild and launch the Work Space's repositories (ADR 0018 B1/L1) by their `build`
        // recipes: built in, so they work while every plugin library waits for consent.
        let write =
            |name: &str, description: &str, params: Vec<Param>, returns: &str| FunctionDecl {
                effects: Effects::Write,
                ..decl(name, description, params, returns)
            };
        // Offered on repositories in the Work Space view (right-click).
        let on_repos = |label: &str, args: Value, selection: Option<&str>| crate::Action {
            label: label.to_owned(),
            applies_to: vec!["core.repo".to_owned()],
            args: args.as_object().cloned().unwrap_or_default(),
            selection: selection.map(str::to_owned),
        };
        r.function(
            write(
                "patchwork:rebuild",
                "Rebuild repositories of the Work Space by their `build` recipes into a new versioned build under its output root, install it as New (keeping what the recipes' `keep` names, then running their `install` steps) and, with `launch`, start it. A failed build leaves New unchanged; a running New is never replaced.",
                vec![
                    Param::optional("repos", ParamType::List, "Repository ids (default: every one with a `build` recipe)."),
                    Param::optional("launch", ParamType::Bool, "Start New when the build succeeds."),
                ],
                "{ version, build, installed, repos, installSteps, launched }",
            )
            .with_actions(vec![
                on_repos("Rebuild", json!({}), Some("repos")),
                on_repos("Rebuild and Launch", json!({ "launch": true }), Some("repos")),
            ]),
            Box::new(|ctx: &Context, a: &Args| {
                let launch = a.get("launch").and_then(Value::as_bool).unwrap_or(false);
                crate::make::rebuild(ctx.workspace, &crate::list(a, "repos"), launch)
            }),
        )?;
        r.function(
            write(
                "patchwork:launch",
                "Start the installed build (New): each repository whose recipe says how (`run`).",
                vec![Param::optional(
                    "repos",
                    ParamType::List,
                    "Repository ids (default: every one).",
                )],
                "{ started }",
            )
            .with_actions(vec![on_repos("Launch", json!({}), Some("repos"))]),
            Box::new(|ctx: &Context, a: &Args| {
                crate::make::launch(ctx.workspace, &crate::list(a, "repos"))
            }),
        )?;
        r.function(
            write(
                "patchwork:preferences",
                "This PatchWork's preferences (its data folder, `pw_store::prefs`; the desktop's Settings tab), changed when arguments are given and checked before saving: the Work Space it opens, the plugin folders it loads instead of discovering them (an empty list: discovery), the load order, default views, and the General settings.",
                vec![
                    Param::optional("workspace", ParamType::Text, "A Work Space definition or folder to open next time."),
                    Param::optional("forget", ParamType::Text, "A Work Space to remove from the recent ones."),
                    Param::optional("pluginDirs", ParamType::List, "Plugin folders to load."),
                    Param::optional("pluginOrder", ParamType::List, "The plugin load order, by id (later wins)."),
                    Param::optional("defaultViews", ParamType::List, "`*.ext=view` entries to set; `*.ext=` clears one."),
                    Param::optional("density", ParamType::Text, "`compact` or `comfortable`."),
                    Param::optional("showDiagnostics", ParamType::Bool, "Show the header's Warnings summary."),
                    Param::optional("autosaveMinutes", ParamType::Int, "Back up unsaved code tabs every 1 to 1440 minutes; 0 turns it off."),
                ],
                "{ file, version, workspace, recent, pluginDirs, pluginOrder, defaultViews, density, showDiagnostics, autosaveMinutes }",
            ),
            Box::new(|_: &Context, a: &Args| preferences(a)),
        )?;
        r.function(
            write(
                "patchwork:script_categories",
                "The user's script categories (the Scripts tab's organization, `pw_store::script_categories`): presentation only, never what a script does. With `create`, adds a category holding `scripts`; with `delete`, removes one by id.",
                vec![
                    Param::optional("create", ParamType::Text, "The title of a new category."),
                    Param::optional("scripts", ParamType::List, "Function names for the new category."),
                    Param::optional("delete", ParamType::Text, "The id of a category to delete."),
                ],
                "{ file, revision, categories: List<{ id, title, scripts }> }",
            ),
            Box::new(|_: &Context, a: &Args| script_categories(a)),
        )?;
        Ok(())
    }
}

/// `patchwork:preferences`: read, or change and save (all checked first; nothing is written
/// when any change is refused).
fn preferences(a: &Args) -> Result<Value, String> {
    use pw_store::prefs;
    let changes = [
        "workspace",
        "forget",
        "pluginDirs",
        "pluginOrder",
        "defaultViews",
        "density",
        "showDiagnostics",
        "autosaveMinutes",
    ];
    let p = if changes.iter().any(|k| a.contains_key(*k)) {
        prefs::update(|p| {
            if let Some(w) = text(a, "workspace") {
                p.opened(std::path::Path::new(w));
            }
            if let Some(w) = text(a, "forget") {
                p.forget(std::path::Path::new(w));
            }
            if a.contains_key("pluginDirs") {
                p.plugin_dirs = crate::list(a, "pluginDirs")
                    .into_iter()
                    .map(Into::into)
                    .collect();
            }
            if a.contains_key("pluginOrder") {
                p.plugin_order = crate::list(a, "pluginOrder");
            }
            for entry in crate::list(a, "defaultViews") {
                let (pattern, view) = entry
                    .split_once('=')
                    .ok_or_else(|| format!("`{entry}` is not `*.ext=view`"))?;
                p.set_default_view(pattern.trim(), Some(view.trim()).filter(|v| !v.is_empty()))?;
            }
            if let Some(d) = text(a, "density") {
                p.density =
                    prefs::Density::parse(d).ok_or("density is `compact` or `comfortable`")?;
            }
            if let Some(b) = a.get("showDiagnostics").and_then(Value::as_bool) {
                p.show_diagnostics = b;
            }
            if let Some(m) = a.get("autosaveMinutes").and_then(Value::as_i64) {
                p.autosave_minutes =
                    u32::try_from(m).map_err(|_| "autosaveMinutes is 0 to 1440")?;
            }
            Ok(())
        })?
    } else {
        prefs::load()
    };
    let mut v = serde_json::to_value(&p).map_err(|e| e.to_string())?;
    v["file"] = json!(prefs::data_dir().join(prefs::FILE));
    Ok(v)
}

/// `patchwork:script_categories`: read, create or delete (revision-checked commits).
fn script_categories(a: &Args) -> Result<Value, String> {
    use pw_store::script_categories as cats;
    let mut c = cats::load()?;
    if let Some(title) = text(a, "create") {
        let (next, id) = c.create(title)?;
        let scripts = crate::list(a, "scripts");
        let refs: Vec<&str> = scripts.iter().map(String::as_str).collect();
        let next = if refs.is_empty() {
            next
        } else {
            next.transfer(&refs, None, &id, false)?
        };
        c = cats::commit(&next)?;
    }
    if let Some(id) = text(a, "delete") {
        if !c.categories.iter().any(|x| x.id == id) {
            return Err(format!("no category `{id}`"));
        }
        c = cats::commit(&c.delete(&[id]))?;
    }
    Ok(json!({
        "file": pw_store::prefs::data_dir().join(cats::FILE),
        "revision": c.revision,
        "categories": c.categories,
    }))
}

#[cfg(test)]
mod settings_tests {
    // The preference functions refuse a bad change before writing anything: no data folder is
    // touched by these (both fail in `update`'s change step, before `save`).
    #[test]
    fn preferences_refuse_bad_changes_before_saving() {
        let args = |v: serde_json::Value| v.as_object().cloned().unwrap();
        assert!(super::preferences(&args(serde_json::json!({ "density": "huge" }))).is_err());
        assert!(super::preferences(&args(serde_json::json!({ "defaultViews": ["acf"] }))).is_err());
        assert!(super::preferences(&args(serde_json::json!({ "autosaveMinutes": -1 }))).is_err());
    }
}

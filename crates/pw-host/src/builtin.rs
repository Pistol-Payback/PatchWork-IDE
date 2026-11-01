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
        Ok(())
    }
}

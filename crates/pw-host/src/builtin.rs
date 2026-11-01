//! PatchWork's first-party plugins, registering through the same [`Registrar`] calls as any
//! plugin (ADR 0017). Their code is still compiled into PatchWork; phase 3 moves it into their
//! plugin folders in the PatchWork-Plugins repository, as libraries loaded with admission.
//!
//! - `core`: the generic `block-graph@1` render plugin and functions over any ACF.
//! - `patchwork-architecture`: the `knowledge-graph@1` render plugin and functions over
//!   Systems, Endpoints and Stitches.

use pw_core::acf::Block;
use serde_json::{json, Value};

use crate::{
    list, text, Accepts, Args, Context, Effects, FunctionDecl, Param, ParamType, Plugin,
    PluginInfo, Registrar, RenderPluginDecl, HOST_API,
};

/// The built-in plugins, in load order.
pub fn plugins() -> Vec<Box<dyn Plugin>> {
    vec![Box::new(Core), Box::new(Architecture)]
}

fn info(id: &str) -> PluginInfo {
    PluginInfo {
        id: id.to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        api: HOST_API,
    }
}

fn decl(
    name: &str,
    description: &'static str,
    params: Vec<Param>,
    returns: &'static str,
) -> FunctionDecl {
    FunctionDecl {
        name: name.to_owned(),
        version: 1,
        description,
        params,
        returns,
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

fn block_summary(b: &Block) -> Value {
    json!({ "id": b.id, "type": b.ty, "name": b.name })
}

pub struct Core;

impl Plugin for Core {
    fn info(&self) -> PluginInfo {
        info("core")
    }

    fn load(&self, r: &mut Registrar) -> Result<(), String> {
        // The text viewer: every file has it, at the lowest priority (ADR 0016/0017).
        r.render_plugin(RenderPluginDecl {
            id: "text@1",
            label: "Text",
            files: vec!["*"],
            accepts: Accepts::Any,
            priority: i32::MIN,
            make: || Box::new(pw_render::TextView::default()),
        })?;
        r.render_plugin(RenderPluginDecl {
            id: "block-graph@1",
            label: "Block graph",
            files: vec!["*.acf"],
            accepts: Accepts::Profiles,
            priority: 0,
            make: || Box::new(pw_render::BlockGraph),
        })?;
        r.function(
            decl(
                "core:validate",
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
                "core:block",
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
                "core:block_types",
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
                "core:search",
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
                "core:render_profiles",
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

pub struct Architecture;

impl Plugin for Architecture {
    fn info(&self) -> PluginInfo {
        info("patchwork-architecture")
    }

    fn load(&self, r: &mut Registrar) -> Result<(), String> {
        r.render_plugin(RenderPluginDecl {
            id: "knowledge-graph@1",
            label: "Knowledge graph",
            files: vec!["*.acf"],
            accepts: Accepts::Profiles,
            priority: 10,
            make: || Box::new(pw_render::KnowledgeGraph::default()),
        })?;
        r.function(
            decl(
                "patchwork-architecture:crossings",
                "Every direction of every Stitch: the caller, the System whose Endpoints it calls, and those Endpoints.",
                vec![file_param()],
                "List<{ stitch, provider, consumer, via }>",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let acf = ctx.acf(text(a, "file").unwrap_or_default())?;
                Ok(pw_isolate::crossings(&acf, &ctx.plugins.registry)
                    .into_iter()
                    .map(|(stitch, provider, consumer, via)| {
                        json!({ "stitch": stitch, "provider": provider, "consumer": consumer, "via": via })
                    })
                    .collect())
            }),
        )?;
        r.function(
            decl(
                "patchwork-architecture:island",
                "The isolation island of some Systems together: its members and the Stitches crossing its boundary (inbound, outbound, internal).",
                vec![
                    file_param(),
                    Param::required("systems", ParamType::List, "System ids (`a,b`)."),
                ],
                "Plan { islands: List<IslandPlan>, ignored }",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let acf = ctx.acf(text(a, "file").unwrap_or_default())?;
                let plan = pw_isolate::plan(
                    &acf,
                    &ctx.plugins.registry,
                    &list(a, "systems"),
                    pw_isolate::Mode::Together,
                );
                serde_json::to_value(plan).map_err(|e| e.to_string())
            }),
        )?;
        r.function(
            decl(
                "patchwork-architecture:systems",
                "Every System with its owner and the Group(s) that place it.",
                vec![file_param()],
                "List<{ id, name, owner, groups }>",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let acf = ctx.acf(text(a, "file").unwrap_or_default())?;
                let reg = &ctx.plugins.registry;
                let owners = pw_core::acf::owners(reg, &acf);
                Ok(acf
                    .blocks
                    .iter()
                    .filter(|b| reg.is_a(&b.ty, "architecture.system"))
                    .map(|b| {
                        let groups: Vec<&str> = acf
                            .blocks
                            .iter()
                            .filter(|g| reg.is_a(&g.ty, "architecture.group"))
                            .filter(|g| {
                                g.links.get("includes").is_some_and(|ts| ts.contains(&b.id))
                            })
                            .map(|g| g.id.as_str())
                            .collect();
                        let mut v = block_summary(b);
                        v["owner"] = json!(owners.get(b.id.as_str()));
                        v["groups"] = json!(groups);
                        v
                    })
                    .collect())
            }),
        )?;
        Ok(())
    }
}

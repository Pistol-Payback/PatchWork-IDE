//! Functions over Systems, Endpoints, Stitches and Groups (`architecture:crossings`, `island`,
//! `systems`, `status`, `context`), registered by the IDE itself like the ACF foundation functions:
//! islands, impact and `check` all work on these concepts, so they're here with no plugin loaded
//! (ADR 0029). The knowledge graph that draws them is the `acf-graph` plugin's.

mod status;

use pw_core::acf::Block;
use serde_json::{json, Value};

use crate::{list, text, Args, Context, Effects, FunctionDecl, Param, ParamType, Registrar};

fn decl(name: &str, description: &str, params: Vec<Param>, returns: &str) -> FunctionDecl {
    FunctionDecl {
        name: name.to_owned(),
        version: 1,
        description: description.to_owned(),
        params,
        returns: returns.to_owned(),
        effects: Effects::Read,
        actions: vec![],
        shares: None,
        handle: None,
        highlights: vec![],
        output: None,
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

pub fn register(r: &mut Registrar) -> Result<(), String> {
    r.function(
        decl(
            "architecture:crossings",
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
            "architecture:island",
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
            "architecture:systems",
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
                        .filter(|g| g.links.get("includes").is_some_and(|ts| ts.contains(&b.id)))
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
    status::register(r)
}

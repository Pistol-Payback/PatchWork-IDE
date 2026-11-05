//! `symbols:report`: what the code really calls, set against what the ACF declares. Runs the
//! language pack's semantic tier over each primary root and changes nothing: no fact, no ACF and no
//! check depends on it yet (language-packs phase L2).
//!
//! It lives here beside `code_facts`. It's `Execute`, not a read: the tool compiles the Work Space's
//! build scripts and proc macros.

use pw_host::{
    Args, Context, Effects, Failure, FunctionDecl, Param, ParamType, Plugin, PluginInfo, Registrar,
    HOST_API,
};
use pw_isolate::code::{derived_report, DerivedReference};
use serde_json::{json, Value};

fn report(ctx: &Context, a: &Args) -> Result<Value, String> {
    let ws = ctx.workspace;
    let acf_path = ws.acf.clone().ok_or_else(|| {
        Failure::new("workspace.no-acf", "this Work Space names no ACF")
            .recovery("there's nothing to compare the code with")
            .text()
    })?;
    let acf = ctx.acf(&acf_path.to_string_lossy())?;
    let reg = &ctx.plugins.registry;
    let (m, facts, _, _) = crate::code_facts(&acf, &acf_path, reg, &ws.file.clone(), false)?;
    let facts = facts.ok_or("no code facts: the Rust pack produced none")?;
    let home = ws.primary().next().map(|r| r.id.clone());
    let mut references = Vec::new();
    let mut roots = Vec::new();
    let mut unknowns: Vec<String> = Vec::new();
    let mut indexed = std::collections::BTreeSet::new();
    for root in ws.primary().filter(|r| r.exists) {
        if !root.path.join("Cargo.toml").is_file() {
            unknowns.push(format!(
                "`{}` isn't a Cargo workspace: not resolved",
                root.id
            ));
            continue;
        }
        let target = root.path.join(".patchwork/symbols");
        let answer = pw_index::pack_symbols(&root.path, &target).map_err(|e| {
            let f = Failure::new("tool.failed", format!("{}: {e}", root.id));
            if e.contains("rustup component add") {
                Failure::new("tool.unavailable", e.clone())
                    .recovery("rustup component add rust-analyzer")
                    .text()
            } else {
                f.text()
            }
        })?;
        let prefix = if Some(&root.id) == home.as_ref() {
            String::new()
        } else {
            format!("{}:", root.id)
        };
        let qualified = |f: &str| format!("{prefix}{f}");
        for f in answer["files"].as_array().into_iter().flatten() {
            indexed.insert(qualified(f.as_str().unwrap_or_default()));
        }
        for r in answer["references"].as_array().into_iter().flatten() {
            references.push(DerivedReference {
                file: qualified(r["file"].as_str().unwrap_or_default()),
                line: r["line"].as_u64().unwrap_or(0) as u32,
                path: r["path"].as_str().unwrap_or_default().to_owned(),
                defined_in: r["definedIn"].as_str().map(&qualified),
                defined_at: r["definedAt"].as_u64().map(|l| l as u32),
            });
        }
        if answer["truncated"] == true {
            unknowns.push(format!(
                "`{}`: more references than the pack reports",
                root.id
            ));
        }
        unknowns.extend(
            answer["unknowns"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned),
        );
        roots.push(json!({
            "root": root.id, "tool": answer["tool"], "seconds": answer["seconds"],
            "documents": answer["documents"], "references": answer["references"].as_array().map(Vec::len),
            "language": answer["language"], "otherSymbols": answer["otherSymbols"],
            "duplicateSymbols": answer["duplicateSymbols"],
        }));
    }
    // A file the tool skipped would read as "nothing calls this", so it's checked, not assumed.
    let skipped: std::collections::BTreeSet<&str> = facts
        .entities
        .iter()
        .map(|e| e.file.as_str())
        .filter(|f| !indexed.contains(*f))
        .collect();
    if !skipped.is_empty() {
        let first: Vec<&str> = skipped.iter().take(6).copied().collect();
        unknowns.push(format!(
            "{} files with items were not indexed, so their calls are missing here: {}",
            skipped.len(),
            first.join(", ")
        ));
    }
    unknowns.sort();
    unknowns.dedup();
    let max = a
        .get("max")
        .and_then(Value::as_i64)
        .unwrap_or(400)
        .clamp(1, 5000) as usize;
    let mut v = serde_json::to_value(derived_report(&m, &facts, &acf, reg, &references, max))
        .map_err(|e| e.to_string())?;
    v["tier"] = json!("semantic");
    v["roots"] = json!(roots);
    v["filesNotIndexed"] = json!(skipped.len());
    v["unknowns"] = json!(unknowns);
    Ok(v)
}

pub struct SymbolsPlugin;

impl Plugin for SymbolsPlugin {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            id: "symbols".into(),
            version: pw_plugins::info::PluginVersion::new(1, 0, 0),
            links: Default::default(),
            api: HOST_API,
        }
    }

    fn load(&self, r: &mut Registrar) -> Result<(), String> {
        r.function(
            FunctionDecl {
                name: "symbols:report".to_owned(),
                version: 1,
                description: "What the code really calls, set against what the ACF declares: crossings no Stitch declares, Stitches nothing uses, and functions crossing a boundary with no Endpoint or Endpoints nothing calls. Runs rust-analyzer over each primary root, which compiles build scripts and proc macros and takes minutes. Changes nothing.".to_owned(),
                params: vec![Param::optional(
                    "max",
                    ParamType::Int,
                    "Most rows in each list (default 400): every list says its total.",
                )],
                returns: "{ tier, roots, filesNotIndexed, counts, stitches: { declared, used, undeclared, unused }, endpoints: { declared, used, unused, missing, missingTotal }, unknowns }".to_owned(),
                output: Some(json!({
                    "type": "object",
                    "required": ["tier", "roots", "counts", "stitches", "endpoints", "unknowns"],
                    "properties": {
                        "tier": { "type": "string" },
                        "roots": { "type": "array", "items": { "type": "object" } },
                        "counts": { "type": "object" },
                        "stitches": { "type": "object" },
                        "endpoints": { "type": "object" },
                        "unknowns": { "type": "array", "items": { "type": "string" } },
                    },
                })),
                effects: Effects::Execute,
                actions: vec![],
                shares: None,
                handle: None,
                highlights: vec![],
            },
            Box::new(report),
        )
    }
}

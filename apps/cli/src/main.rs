//! `patchwork` — the agent-first CLI.
//!
//! Contract: `docs/contracts/cli.md`. Every command writes exactly one JSON envelope
//! (`schemas/cli-envelope.schema.json`) to stdout; human-oriented logs go to stderr.
//! Exit codes: 0 ok, 1 command ran and found violations, 2 usage or I/O error.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use pw_core::acf::ConceptFile;
use pw_core::registry::BlockPack;
use pw_core::{SystemGraph, Violation};
use pw_plugins::render::RenderProfile;
use pw_plugins::Manifest;
use serde_json::{json, Value};

const DEFAULT_ARCHITECTURE: &str = "architecture/systems.json";
const SCHEMAS: &str = "`architecture`, `block-pack`, `acf`, `render-profile` or `plugin-manifest`";

#[derive(Parser)]
#[command(
    name = "patchwork",
    version,
    about = "PatchWork CLI (agent-first, JSON on stdout)"
)]
struct Cli {
    /// Folders of plugin folders to load block types from. Repeatable.
    #[arg(long = "plugins", global = true, default_value = "plugins")]
    plugin_dirs: Vec<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Validate an architecture document (System tree + Stitches).
    Check {
        #[arg(default_value = DEFAULT_ARCHITECTURE)]
        path: PathBuf,
    },
    /// Print a JSON Schema: architecture, block-pack, acf, render-profile or plugin-manifest.
    Schema { name: String },
    /// Load plugins and report each one with its block types and any diagnostics.
    Plugins,
    /// List registered block types, or describe one with inherited fields and links.
    Blocks { r#type: Option<String> },
    /// Validate an ACF file against the registered block types.
    Validate { path: PathBuf },
    /// List render profiles; with an ACF, each profile's admission and the default profile.
    RenderProfiles { acf: Option<PathBuf> },
    /// Project an ACF into the scene the render window draws: nodes with layout positions,
    /// lifted edges, breadcrumb and the selection card.
    Scene {
        acf: PathBuf,
        /// Qualified render profile id; defaults to the admission default.
        #[arg(long)]
        profile: Option<String>,
        /// Block whose `enter` targets are shown (top level when omitted).
        #[arg(long)]
        focus: Option<String>,
        /// Selected node, for its card.
        #[arg(long)]
        select: Option<String>,
    },
    /// List Systems under a parent (roots when `--parent` is omitted).
    Systems {
        #[arg(long)]
        parent: Option<String>,
        #[arg(long, default_value = DEFAULT_ARCHITECTURE)]
        file: PathBuf,
    },
    /// List the Stitches a System owns and the ones it calls.
    Stitches {
        system: String,
        #[arg(long, default_value = DEFAULT_ARCHITECTURE)]
        file: PathBuf,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli.command, &cli.plugin_dirs) {
        Ok((true, data)) => {
            emit("ok", data);
            ExitCode::SUCCESS
        }
        Ok((false, data)) => {
            emit("violations", data);
            ExitCode::from(1)
        }
        Err(message) => {
            emit("error", json!({ "message": message }));
            ExitCode::from(2)
        }
    }
}

fn emit(status: &str, data: Value) {
    let envelope =
        json!({ "patchwork": env!("CARGO_PKG_VERSION"), "status": status, "data": data });
    println!("{envelope}");
}

fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Ids of the architecture contracts in `dir` (`docs/contracts/evidence.md`). A missing
/// directory means no contracts; an unreadable contract file is an error.
fn contract_ids(dir: &Path) -> Result<HashSet<String>, String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(HashSet::new());
    };
    let mut ids = HashSet::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().is_some_and(|e| e == "json") {
            let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            let v: Value =
                serde_json::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))?;
            let id = v["id"]
                .as_str()
                .ok_or_else(|| format!("{}: missing string `id`", p.display()))?;
            ids.insert(id.to_owned());
        }
    }
    Ok(ids)
}

fn run(cmd: Command, plugin_dirs: &[PathBuf]) -> Result<(bool, Value), String> {
    match cmd {
        Command::Check { path } => {
            let g: SystemGraph = load(&path)?;
            let mut violations = g.check();
            let contracts_dir = path.parent().unwrap_or(Path::new(".")).join("contracts");
            let known = contract_ids(&contracts_dir)?;
            for st in &g.stitches {
                for c in st.contracts.iter().filter(|c| !known.contains(*c)) {
                    violations.push(Violation {
                        rule: "stitch.contract-exists",
                        subject: st.id.clone(),
                        message: format!(
                            "contract `{c}` has no file in {}",
                            contracts_dir.display()
                        ),
                    });
                }
            }
            let data = json!({
                "systems": g.systems.len(),
                "stitches": g.stitches.len(),
                "contracts": known.len(),
                "violations": violations,
            });
            Ok((violations.is_empty(), data))
        }
        Command::Schema { name } => match name.as_str() {
            "architecture" => Ok((true, json!(schemars::schema_for!(SystemGraph)))),
            "block-pack" => Ok((true, json!(schemars::schema_for!(BlockPack)))),
            "acf" => Ok((true, json!(schemars::schema_for!(ConceptFile)))),
            "plugin-manifest" => Ok((true, json!(schemars::schema_for!(Manifest)))),
            "render-profile" => Ok((true, json!(schemars::schema_for!(RenderProfile)))),
            other => Err(format!("unknown schema `{other}` (expected {SCHEMAS})")),
        },
        Command::Plugins => {
            let loaded = pw_plugins::load(plugin_dirs);
            let plugins: Vec<_> = loaded
                .plugins
                .iter()
                .map(|p| {
                    let types: Vec<_> = loaded
                        .registry
                        .types()
                        .filter(|t| t.plugin == p.manifest.id)
                        .map(|t| &t.id)
                        .collect();
                    let renderers: Vec<_> = loaded
                        .profiles
                        .iter()
                        .filter(|r| r.plugin == p.manifest.id)
                        .map(|r| &r.id)
                        .collect();
                    json!({ "id": p.manifest.id, "title": p.manifest.title, "version": p.manifest.version,
                            "path": p.path, "context": p.manifest.context, "blockTypes": types,
                            "renderProfiles": renderers })
                })
                .collect();
            let data = json!({ "plugins": plugins, "violations": loaded.diagnostics });
            Ok((loaded.diagnostics.is_empty(), data))
        }
        Command::Blocks { r#type } => {
            let reg = pw_plugins::load(plugin_dirs).registry;
            let Some(id) = r#type else {
                let types: Vec<_> = reg
                    .types()
                    .map(|t| {
                        json!({ "id": t.id, "title": t.decl.title, "plugin": t.plugin,
                                     "extends": reg.ancestry(&t.id).get(1) })
                    })
                    .collect();
                return Ok((true, json!({ "types": types })));
            };
            let t = reg
                .get(&id)
                .ok_or_else(|| format!("unknown block type `{id}`"))?;
            Ok((
                true,
                json!({ "id": t.id, "title": t.decl.title, "description": t.decl.description,
                        "plugin": t.plugin, "ancestry": reg.ancestry(&id), "openFields": t.decl.open_fields,
                        "fields": reg.fields(&id), "links": reg.links(&id) }),
            ))
        }
        Command::Validate { path } => {
            let doc: ConceptFile = load(&path)?;
            let loaded = pw_plugins::load(plugin_dirs);
            let violations = doc.validate(&loaded.registry);
            let data = json!({ "blocks": doc.blocks.len(), "pluginDiagnostics": loaded.diagnostics,
                               "violations": violations });
            Ok((violations.is_empty(), data))
        }
        Command::RenderProfiles { acf } => {
            let loaded = pw_plugins::load(plugin_dirs);
            let Some(path) = acf else {
                return Ok((true, json!({ "profiles": loaded.profiles })));
            };
            let file: ConceptFile = load(&path)?;
            let (admissions, default) = loaded.admissions(&file);
            Ok((
                true,
                json!({ "acf": path, "default": default, "profiles": admissions }),
            ))
        }
        Command::Scene {
            acf,
            profile,
            focus,
            select,
        } => {
            let loaded = pw_plugins::load(plugin_dirs);
            let file: ConceptFile = load(&acf)?;
            let id = match profile {
                Some(id) => id,
                None => loaded.admissions(&file).1,
            };
            let reg = loaded
                .profiles
                .iter()
                .find(|p| p.id == id)
                .ok_or_else(|| format!("unknown render profile `{id}`"))?;
            let scene = pw_render::scene::project(&pw_render::scene::SceneInput {
                acf: &file,
                registry: &loaded.registry,
                profile_id: &reg.id,
                profile: &reg.profile,
                focus: focus.as_deref(),
                selected: select.as_deref(),
            })
            .map_err(|e| e.to_string())?;
            let plugin = pw_render::builtin(&reg.profile.plugin)
                .ok_or_else(|| format!("render plugin `{}` is not built in", reg.profile.plugin))?;
            let positions = plugin.layout(&scene);
            Ok((true, json!({ "scene": scene, "positions": positions })))
        }
        Command::Systems { parent, file } => {
            let g: SystemGraph = load(&file)?;
            let systems: Vec<_> = g.systems.iter().filter(|s| s.parent == parent).collect();
            Ok((true, json!({ "parent": parent, "systems": systems })))
        }
        Command::Stitches { system, file } => {
            let g: SystemGraph = load(&file)?;
            if g.system(&system).is_none() {
                return Err(format!("unknown System `{system}`"));
            }
            let owned: Vec<_> = g.stitches.iter().filter(|s| s.owner == system).collect();
            let called: Vec<_> = g.stitches.iter().filter(|s| s.caller == system).collect();
            Ok((
                true,
                json!({ "system": system, "owned": owned, "called": called }),
            ))
        }
    }
}

//! Islands as registered functions: `island:plan` says what would be isolated and what wouldn't,
//! `island:run` starts it, `island:status` reads the outcome. They live here because `pw-run` does.
//! `island:branch_plan` says what a branch island would hold (ADR 0026): it's the language pack's
//! closure, with its files placed back on Systems.
//!
//! An island's build can outlast a tool call, so `run` starts `patchwork island` in the background
//! and `status` reads what it wrote. E1 links the owner behind its facade and can't substitute
//! methods, so every answer says enforcement is advisory and what stays real: an agent must not
//! read "isolated" at the tool level.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use pw_host::{
    text, Args, Context, Effects, FunctionDecl, Param, ParamType, Plugin, PluginInfo, Registrar,
    HOST_API,
};
use serde_json::{json, Value};

/// How long a run with no result is `running` before it's reported as unknown.
const MAX_RUN_MS: u64 = 60 * 60 * 1000;

/// Files a branch plan reads across the Work Space, and lists in its answer.
const MAX_PLAN_FILES: usize = 200_000;
const LISTED_FILES: usize = 200;

const ADVISORY: &str = "advisory: E1 is enforced at build time, per input, and the System's own tests decide what it reaches";

fn decl(
    name: &str,
    description: &str,
    params: Vec<Param>,
    returns: &str,
    effects: Effects,
) -> FunctionDecl {
    FunctionDecl {
        name: name.to_owned(),
        version: 1,
        description: description.to_owned(),
        params,
        returns: returns.to_owned(),
        effects,
        actions: vec![],
        shares: None,
        handle: None,
        highlights: vec![],
        output: None,
    }
}

fn home(ctx: &Context) -> Result<PathBuf, String> {
    ctx.workspace
        .primary()
        .next()
        .map(|r| r.path.clone())
        .ok_or_else(|| "the Work Space has no primary root".to_owned())
}

fn acf_of(ctx: &Context) -> Result<PathBuf, String> {
    ctx.workspace
        .acf
        .clone()
        .ok_or_else(|| "this Work Space names no ACF".to_owned())
}

fn runs_dir(ctx: &Context) -> Result<PathBuf, String> {
    Ok(home(ctx)?.join(".patchwork/islands"))
}

/// What stays real whatever the policies, as far as E1 goes today.
fn stays_real() -> Value {
    json!([
        "the owner crates: facades re-export them, so they are compiled and linked into the island",
        "methods and everything on re-exported types: only free functions are substituted",
        "external packages",
    ])
}

/// Which System claims each crate, from claim globs over manifests: cheap, with no code cut, so a
/// plan answers in a call. (`(system, crate folder, root)`.)
fn crates(ctx: &Context) -> Vec<(String, String, String)> {
    let claims = pw_host::builtin::claims(ctx);
    let home = ctx.workspace.primary().next().map(|r| r.id.clone());
    let mut q = pw_store::search::Query::new("Cargo.toml");
    q.paths = true;
    q.content = false;
    q.role = Some(pw_store::workspace::Role::Primary);
    pw_store::search::search(ctx.workspace, &q)
        .hits
        .into_iter()
        .filter(|h| h.path.ends_with("Cargo.toml") && h.path.contains('/'))
        .filter_map(|h| {
            let at = if Some(&h.root) == home.as_ref() {
                h.path.clone()
            } else {
                format!("{}:{}", h.root, h.path)
            };
            let [owner] = pw_host::builtin::owners_of(&claims, &at).try_into().ok()?;
            let dir = h.path.trim_end_matches("/Cargo.toml").to_owned();
            Some((owner, dir, h.root))
        })
        .collect()
}

fn plan(ctx: &Context, a: &Args) -> Result<Value, String> {
    let system = text(a, "system").unwrap_or_default();
    let reg = &ctx.plugins.registry;
    let acf = ctx.acf(&acf_of(ctx)?.to_string_lossy())?;
    let home_root = ctx.workspace.primary().next().map(|r| r.id.clone());
    let all = crates(ctx);
    let mine: Vec<&(String, String, String)> = all.iter().filter(|c| c.0 == system).collect();
    let unsupported = match mine.as_slice() {
        [] => Some(format!("{system} owns no crate: E1 isolates a crate")),
        [c] if Some(&c.2) != home_root.as_ref() => Some(format!(
            "{system}'s crate {} is in the `{}` root: E1 builds only the home root's crates",
            c.1, c.2
        )),
        [_] => None,
        many => Some(format!(
            "{system} owns {} crates; E1 isolates a System that owns exactly one",
            many.len()
        )),
    };
    let topology = pw_isolate::plan(&acf, reg, &[system.to_owned()], pw_isolate::Mode::Together);
    let single: Vec<&String> = all
        .iter()
        .filter(|c| Some(&c.2) == home_root.as_ref())
        .filter(|c| all.iter().filter(|x| x.0 == c.0).count() == 1)
        .map(|c| &c.0)
        .take(32)
        .collect();
    let crates: Vec<&String> = mine.iter().map(|c| &c.1).collect();
    Ok(json!({
        "system": system,
        "supported": unsupported.is_none(),
        "reason": unsupported,
        "crates": crates,
        "boundary": topology,
        "enforcement": ADVISORY,
        "staysReal": stays_real(),
        "scope": "the crate's --lib unit tests",
        "supportedSystems": single,
        "basis": "crate ownership from claim globs over manifests, with no code cut",
        "policies": "per Stitch side or Endpoint: <stitch>@<caller>[#<endpoint>]=pass|stub|block; a stub panics when reached, it returns no data",
    }))
}

/// What a branch island over `systems` would hold, across every primary root: nothing is created.
fn branch_plan(ctx: &Context, a: &Args) -> Result<Value, String> {
    let systems = pw_host::list(a, "systems");
    let reg = &ctx.plugins.registry;
    let acf = ctx.acf(&acf_of(ctx)?.to_string_lossy())?;
    if systems.is_empty() {
        return Err("name at least one System".to_owned());
    }
    if let Some(s) = systems.iter().find(|s| !pw_isolate::can_root(&acf, reg, s)) {
        return Err(format!("`{s}` can't root an island"));
    }
    let roots: Vec<&str> = systems.iter().map(String::as_str).collect();
    let members = pw_isolate::island(&acf, reg, &roots);

    let claims = pw_host::builtin::claims(ctx);
    let home = ctx.workspace.primary().next().map(|r| r.id.clone());
    let at = |root: &str, rel: &str| {
        if Some(root) == home.as_deref() {
            rel.to_owned()
        } else {
            format!("{root}:{rel}")
        }
    };
    let (listed, cut_short) = pw_store::search::list_files(
        ctx.workspace,
        Some(pw_store::workspace::Role::Primary),
        MAX_PLAN_FILES,
    );
    let mut by_root: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut select = Vec::new();
    for f in &listed {
        by_root.entry(&f.root).or_default().push(&f.rel);
        let owners = pw_host::builtin::owners_of(&claims, &at(&f.root, &f.rel));
        if owners.iter().any(|o| members.contains(o)) {
            select.push(json!({ "root": f.root, "file": f.rel }));
        }
    }
    if select.is_empty() {
        return Err(format!("{} claim no file", systems.join(", ")));
    }
    let roots: Vec<Value> = by_root
        .iter()
        .map(|(id, files)| {
            let path = ctx.workspace.root(id).map(|r| r.path.clone());
            json!({ "id": id, "path": path, "files": files })
        })
        .collect();
    let closure = pw_index::pack_closure(json!(roots), json!(select))?;

    let files = closure["files"].as_array().cloned().unwrap_or_default();
    let units = closure["units"].as_array().cloned().unwrap_or_default();
    let mut reach: BTreeMap<String, usize> = BTreeMap::new();
    let mut repositories: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut unowned = 0;
    for f in &files {
        let root = f["root"].as_str().unwrap_or_default();
        repositories.entry(root).or_default().0 += 1;
        let owners =
            pw_host::builtin::owners_of(&claims, &at(root, f["path"].as_str().unwrap_or_default()));
        unowned += usize::from(owners.is_empty());
        for o in owners {
            *reach.entry(o).or_default() += 1;
        }
    }
    for u in &units {
        repositories
            .entry(u["root"].as_str().unwrap_or_default())
            .or_default()
            .1 += 1;
    }
    let mut reach: Vec<(String, usize)> = reach.into_iter().collect();
    reach.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let selected: BTreeSet<&String> = members.iter().collect();
    Ok(json!({
        "systems": members,
        "size": { "files": files.len(), "units": units.len(), "repositories": repositories.len() },
        "repositories": repositories
            .iter()
            .map(|(root, (files, units))| json!({ "root": root, "files": files, "units": units }))
            .collect::<Vec<_>>(),
        "reach": reach
            .iter()
            .map(|(id, files)| json!({ "system": id, "files": files, "selected": selected.contains(id) }))
            .collect::<Vec<_>>(),
        "unowned": unowned,
        "relations": closure["relations"],
        "units": units,
        "externals": closure["externals"],
        "unknowns": closure["unknowns"],
        "files": files.iter().take(LISTED_FILES).collect::<Vec<_>>(),
        "truncated": {
            "scan": cut_short,
            "files": files.len() > LISTED_FILES,
            "unknowns": closure["truncated"],
        },
        "pending": "the default grant and overlaps with other islands: ADR 0026's order, step 3",
    }))
}

fn run(ctx: &Context, a: &Args) -> Result<Value, String> {
    let system = text(a, "system").unwrap_or_default();
    let dir = runs_dir(ctx)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let at = pw_store::changes::now_ms();
    let id = format!("island-{at}");
    let out = dir.join(format!("{id}.json"));
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut c = Command::new(exe);
    c.args(["--workspace"])
        .arg(ctx.workspace.file.as_deref().unwrap_or(Path::new(".")))
        .args(["island", "--select", system])
        .current_dir(home(ctx)?)
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&out).map_err(|e| e.to_string())?)
        .stderr(Stdio::null());
    if let Some(d) = text(a, "default") {
        c.args(["--default", d]);
    }
    for p in pw_host::list(a, "policies") {
        c.args(["--policy", &p]);
    }
    c.spawn().map_err(|e| format!("starting the island: {e}"))?;
    Ok(json!({ "id": id, "status": "running", "enforcement": ADVISORY, "next": "island:status" }))
}

fn status(ctx: &Context, a: &Args) -> Result<Value, String> {
    let id = text(a, "id").unwrap_or_default();
    if id.is_empty() || id.contains(['/', '\\', '.']) {
        return Err(pw_host::Failure::new(
            "argument.invalid",
            format!("`{id}` is not an island run"),
        )
        .recovery("pass the `id` island:run returned")
        .text());
    }
    let path = runs_dir(ctx)?.join(format!("{id}.json"));
    let bytes = std::fs::read(&path).map_err(|e| format!("no run `{id}`: {e}"))?;
    if bytes.is_empty() {
        let started: u64 = id
            .strip_prefix("island-")
            .and_then(|t| t.parse().ok())
            .unwrap_or(0);
        let late = pw_store::changes::now_ms().saturating_sub(started) > MAX_RUN_MS;
        return Ok(json!({
            "id": id,
            "status": if late { "unknown" } else { "running" },
            "reason": late.then_some("no result after an hour: the process may have died"),
        }));
    }
    let v: Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let result = v["data"].clone();
    Ok(json!({
        "id": id,
        "status": v["status"],
        "result": result,
        "enforcement": ADVISORY,
        "staysReal": stays_real(),
        "read": "`passed` over tests that didn't reach a stub; check stubHits and stubFailures, since exit 0 can mean many tests stopped at a stub",
    }))
}

pub struct IslandPlugin;

impl Plugin for IslandPlugin {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            id: "island".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            api: HOST_API,
        }
    }

    fn load(&self, r: &mut Registrar) -> Result<(), String> {
        r.function(
            decl(
                "island:plan",
                "What isolating a System would do, before building anything: whether E1 supports it (and if not, why, and which Systems it does), the crates, the boundary, and what stays real. Enforcement is advisory: read `staysReal`.",
                vec![Param::required("system", ParamType::Text, "The System.")],
                "{ system, supported, reason, crates, boundary, enforcement, staysReal, scope, supportedSystems, policies }",
                Effects::Read,
            )
            .with_output(json!({
                "type": "object",
                "required": ["system", "supported", "enforcement", "staysReal"],
                "properties": {
                    "system": { "type": "string" },
                    "supported": { "type": "boolean" },
                    "reason": { "type": ["string", "null"] },
                    "crates": { "type": "array", "items": { "type": "string" } },
                    "enforcement": { "type": "string" },
                    "staysReal": { "type": "array", "items": { "type": "string" } },
                    "supportedSystems": { "type": "array", "items": { "type": "string" } },
                },
            })),
            Box::new(plan),
        )?;
        r.function(
            decl(
                "island:branch_plan",
                "What a branch island over these Systems would hold, before anything is created (ADR 0026): the language pack's least closure across the Work Space, its size, which Systems and repositories it reaches, declared externals, and what it can't know. Read `unknowns` and `truncated`.",
                vec![Param::required(
                    "systems",
                    ParamType::List,
                    "The Systems to select.",
                )],
                "{ systems, size, repositories, reach, unowned, relations, units, externals, unknowns, files, truncated, pending }",
                Effects::Read,
            )
            .with_output(json!({
                "type": "object",
                "required": ["systems", "size", "reach", "units", "externals", "unknowns", "truncated"],
                "properties": {
                    "systems": { "type": "array", "items": { "type": "string" } },
                    "size": { "type": "object" },
                    "reach": { "type": "array" },
                    "units": { "type": "array" },
                    "externals": { "type": "array" },
                    "unknowns": { "type": "array" },
                    "truncated": { "type": "object" },
                },
            })),
            Box::new(branch_plan),
        )?;
        r.function(
            decl(
                "island:run",
                "Build and test a System in isolation, in the background: a build can outlast a tool call. Follow it with island:status.",
                vec![
                    Param::required("system", ParamType::Text, "The System."),
                    Param::optional("policies", ParamType::List, "`<stitch>@<caller>[#<endpoint>]=pass|stub|block`."),
                    Param::optional("default", ParamType::Text, "The policy elsewhere: pass, stub or block."),
                ],
                "{ id, status, enforcement, next }",
                Effects::Execute,
            ),
            Box::new(run),
        )?;
        r.function(
            decl(
                "island:status",
                "How an island run stands: running, or its result with what stays real.",
                vec![Param::required(
                    "id",
                    ParamType::Text,
                    "The run, from island:run.",
                )],
                "{ id, status, result?, enforcement?, staysReal?, read? }",
                Effects::Read,
            )
            .with_output(json!({
                "type": "object",
                "required": ["id", "status"],
                "properties": {
                    "id": { "type": "string" },
                    "status": { "type": "string" },
                    "enforcement": { "type": "string" },
                    "staysReal": { "type": "array", "items": { "type": "string" } },
                },
            })),
            Box::new(status),
        )
    }
}

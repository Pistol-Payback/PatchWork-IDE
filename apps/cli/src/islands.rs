//! Islands as registered functions: `island:plan` says what would be isolated and what wouldn't,
//! `island:run` starts it, `island:status` reads the outcome. They live here because `pw-run` does.
//! `island:branch_plan` says what a branch island would hold (ADR 0026): it's the language pack's
//! closure, with its files placed back on Systems, and `island:branch` makes one (`pw_run::tree`).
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

/// Files a branch plan lists in its answer.
const LISTED_FILES: usize = 200;

/// How an agent knows how to work: carried read-only from the home root (ADR 0026).
const CONTEXT: [&str; 5] = [
    "AGENTS.md",
    "CLAUDE.md",
    "architecture/contracts/**",
    "docs/contracts/**",
    ".claude/skills/**",
];

const NOT_GUARDED: &str = "no grant yet (ADR 0026's order, step 3) and no sandbox: this is a tree and a history, and nothing stops a write in it";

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
        .home()
        .ok_or_else(|| "the Work Space has no root".to_owned())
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

/// What the language pack says `systems` need, over what each primary root holds: the files a
/// capture would take, so a plan shows exactly what a tree gets.
struct Held {
    members: BTreeSet<String>,
    claims: Vec<(String, Vec<String>)>,
    closure: Value,
}

fn held(ctx: &Context, systems: &[String]) -> Result<Held, String> {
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
    let mut select = Vec::new();
    let mut listing = Vec::new();
    for root in ctx.workspace.primary().filter(|r| r.exists) {
        let files = pw_run::capture::listed(ctx.workspace, &root.id)?;
        for f in &files {
            let owners = pw_host::builtin::owners_of(&claims, &located(ctx, &root.id, f));
            if owners.iter().any(|o| members.contains(o)) {
                select.push(json!({ "root": root.id, "file": f }));
            }
        }
        listing.push(json!({ "id": root.id, "path": root.path, "files": files }));
    }
    if select.is_empty() {
        return Err(format!("{} claim no file", systems.join(", ")));
    }
    let closure = pw_index::pack_closure(json!(listing), json!(select))?;
    Ok(Held {
        members,
        claims,
        closure,
    })
}

/// A file as a claim names it: qualified, outside the home root.
fn located(ctx: &Context, root: &str, rel: &str) -> String {
    if ctx.workspace.primary().next().is_some_and(|r| r.id == root) {
        rel.to_owned()
    } else {
        format!("{root}:{rel}")
    }
}

/// What a branch island over `systems` would hold, across every primary root: nothing is created.
fn branch_plan(ctx: &Context, a: &Args) -> Result<Value, String> {
    let systems = pw_host::list(a, "systems");
    let Held {
        members,
        claims,
        closure,
    } = held(ctx, &systems)?;

    let files = closure["files"].as_array().cloned().unwrap_or_default();
    let units = closure["units"].as_array().cloned().unwrap_or_default();
    let mut reach: BTreeMap<String, usize> = BTreeMap::new();
    let mut repositories: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut unowned = 0;
    for f in &files {
        let root = f["root"].as_str().unwrap_or_default();
        repositories.entry(root).or_default().0 += 1;
        let path = f["path"].as_str().unwrap_or_default();
        let owners = pw_host::builtin::owners_of(&claims, &located(ctx, root, path));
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
            "files": files.len() > LISTED_FILES,
            "unknowns": closure["truncated"],
        },
        "pending": "the default grant and overlaps with other islands: ADR 0026's order, step 3",
    }))
}

/// Every plugin's block types, so the tree can read its own ACF: a pack can stand on another's
/// types, so all of them come, as data. `(root, source files, its manifest cut to them)`. A
/// plugin's code stays out unless the closure reaches it.
fn block_packs(ctx: &Context) -> Vec<(String, Vec<String>, Value)> {
    let mut out = Vec::new();
    for root in ctx.workspace.primary() {
        let text = std::fs::read_to_string(root.path.join("plugin.json")).unwrap_or_default();
        let Ok(mut manifest) = serde_json::from_str::<pw_plugins::Manifest>(&text) else {
            continue;
        };
        manifest
            .components
            .retain(|c| matches!(c, pw_plugins::Component::Blocks { .. }));
        manifest.context.clear();
        let files: Vec<String> = manifest
            .components
            .iter()
            .flat_map(|c| match c {
                pw_plugins::Component::Blocks { source, ledger, .. } => {
                    std::iter::once(source.clone()).chain(ledger.clone())
                }
                _ => unreachable!("the others were just taken out"),
            })
            .collect();
        if !files.is_empty() {
            out.push((root.id.clone(), files, json!(manifest)));
        }
    }
    out
}

/// Create a branch island: the tree and its history, with every file marked. The grant comes with
/// step 3 of ADR 0026's order, so `own` here is the selection's files, and nothing is enforced.
fn branch(ctx: &Context, a: &Args) -> Result<Value, String> {
    use pw_run::tree::{CutFile, Mark, Planned, Request};

    let systems = pw_host::list(a, "systems");
    let Held {
        members,
        claims,
        closure,
    } = held(ctx, &systems)?;
    if closure["truncated"] == json!(true) {
        return Err(
            "the closure's unknowns were cut short, so it can't be proved whole".to_owned(),
        );
    }
    let files = closure["files"].as_array().cloned().unwrap_or_default();
    let reg = &ctx.plugins.registry;
    let acf_path = acf_of(ctx)?;
    let acf = ctx.acf(&acf_path.to_string_lossy())?;

    let mut planned: BTreeMap<(String, String), Mark> = BTreeMap::new();
    let mut reach = members.clone();
    for f in &files {
        let (root, path) = (
            f["root"].as_str().unwrap_or_default(),
            f["path"].as_str().unwrap_or_default(),
        );
        reach.extend(pw_host::builtin::owners_of(
            &claims,
            &located(ctx, root, path),
        ));
        let mark = if f["as"] == "selected" {
            Mark::Own
        } else {
            Mark::Carried
        };
        planned.insert((root.to_owned(), path.to_owned()), mark);
    }

    let home = ctx
        .workspace
        .primary()
        .next()
        .ok_or("the Work Space has no primary root")?
        .id
        .clone();
    let documents =
        |list: &[String], mark: Mark, planned: &mut BTreeMap<(String, String), Mark>| {
            for doc in list {
                let (root, path) = pw_store::workspace::split_qualified(doc);
                let path = path.split('#').next().unwrap_or(path);
                planned
                    .entry((root.unwrap_or(&home).to_owned(), path.to_owned()))
                    .or_insert(mark);
            }
        };
    let selected: Vec<String> = members.iter().cloned().collect();
    let specs = pw_isolate::cut(&acf, reg, &selected);
    documents(&specs.documents, Mark::Own, &mut planned);
    let reached: Vec<String> = reach.iter().cloned().collect();
    let cut = pw_isolate::cut(&acf, reg, &reached);
    documents(&cut.documents, Mark::Carried, &mut planned);
    for f in pw_run::capture::listed(ctx.workspace, &home)? {
        if CONTEXT.iter().any(|g| pw_isolate::code::glob_match(g, &f)) {
            planned.entry((home.clone(), f)).or_insert(Mark::Carried);
        }
    }
    let mut made = Vec::new();
    for (root, files, manifest) in block_packs(ctx) {
        for f in files {
            planned.entry((root.clone(), f)).or_insert(Mark::Carried);
        }
        let key = (root.clone(), "plugin.json".to_owned());
        if let std::collections::btree_map::Entry::Vacant(e) = planned.entry(key) {
            e.insert(Mark::Carried);
            let text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
            made.push(CutFile {
                root,
                path: "plugin.json".to_owned(),
                bytes: (text + "\n").into_bytes(),
            });
        }
    }

    // The Work Space ACF always comes, cut: it's what the tree says about itself.
    let held_by = ctx
        .workspace
        .primary()
        .filter(|r| acf_path.starts_with(&r.path))
        .max_by_key(|r| r.path.components().count());
    let (acf_root, acf_top) = match held_by {
        Some(r) => (r.id.clone(), r.path.clone()),
        None => (pw_run::capture::WORKSPACE_ROOT.to_owned(), self::home(ctx)?),
    };
    let acf_rel = acf_path
        .strip_prefix(&acf_top)
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .replace('\\', "/");
    planned
        .entry((acf_root.clone(), acf_rel.clone()))
        .or_insert(Mark::Carried);
    // Contracts sit beside the Work Space ACF, so they come from where it is.
    if held_by.is_none() {
        for f in pw_run::capture::listed(ctx.workspace, &acf_root)? {
            if CONTEXT.iter().any(|g| pw_isolate::code::glob_match(g, &f)) {
                planned
                    .entry((acf_root.clone(), f))
                    .or_insert(Mark::Carried);
            }
        }
    }

    // A document a block names may not exist: that's reported, and never a capture failure.
    let held_roots: BTreeSet<String> = planned.keys().map(|(root, _)| root.clone()).collect();
    let mut present = BTreeSet::new();
    for root in held_roots {
        for f in pw_run::capture::listed(ctx.workspace, &root)? {
            present.insert((root.clone(), f));
        }
    }
    let missing: Vec<String> = planned
        .keys()
        .filter(|k| !present.contains(*k))
        .map(|(root, path)| format!("{root}:{path}"))
        .collect();
    planned.retain(|k, _| present.contains(k));

    let id = format!(
        "{}-{}",
        systems[0].replace(|c: char| !c.is_ascii_alphanumeric(), "-"),
        pw_store::changes::now_ms()
    );
    let into = match text(a, "into") {
        Some(into) => ctx.path(into),
        None => self::home(ctx)?.join(pw_run::tree::TREES).join(&id),
    };
    let record = pw_run::tree::create(&Request {
        ws: ctx.workspace,
        id: id.clone(),
        into: into.clone(),
        selection: systems,
        files: planned
            .into_iter()
            .map(|((root, path), mark)| Planned { root, path, mark })
            .collect(),
        cut: Some(CutFile {
            root: acf_root.clone(),
            path: acf_rel,
            bytes: pw_core::encoding::encode(&cut.file, reg, &ctx.plugins.pack_identities(), None)
                .map_err(|d| format!("the cut ACF: {d:?}"))?,
        }),
        made,
        stubs: cut.stubs,
        units: closure["units"].clone(),
        // The tree settles `workspace-members`: its entries and `dropped` say how.
        unknowns: closure["unknowns"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|u| u["kind"] != "workspace-members")
            .cloned()
            .collect(),
    })?;
    let count = |mark: Mark| record.entries.iter().filter(|e| e.mark == mark).count();
    Ok(json!({
        "id": id,
        "tree": into,
        "size": {
            "files": record.entries.len(),
            "own": count(Mark::Own),
            "carried": count(Mark::Carried),
            "cut": count(Mark::Cut),
            "island": count(Mark::Island),
        },
        "base": record.base,
        "manifestDigest": record.manifest_digest,
        "stubs": record.stubs.len(),
        "dropped": record.dropped,
        "unknowns": record.unknowns,
        "limits": record.limits,
        "missing": missing,
        "record": pw_run::tree::RECORD,
        "guarded": NOT_GUARDED,
        "pending": "the grant, the origin's registry, pending proposals and landing: ADR 0026's order, steps 3 to 5",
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
            version: pw_plugins::info::PluginVersion::new(1, 0, 0),
            links: Default::default(),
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
                "island:branch",
                "Create a branch island (ADR 0026): a new folder with a history of its own, holding these Systems, their closure and the context an agent needs, laid out as the Work Space places its roots, with every file's origin and mark in its record. Refuses dirty files in the closure and a tree that doesn't resolve on its own. No grant yet: nothing in the tree is locked.",
                vec![
                    Param::required("systems", ParamType::List, "The Systems to select."),
                    Param::optional("into", ParamType::Path, "An empty folder outside every root. Default: `islands/<id>` in the test root."),
                ],
                "{ id, tree, size, base, manifestDigest, stubs, dropped, unknowns, limits, missing, record, guarded, pending }",
                Effects::Execute,
            ),
            Box::new(branch),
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

//! PatchWork's own plugin, `patchwork`, registering through the same [`Registrar`] calls as any
//! plugin (ADR 0017): the text viewer every file has, and functions over any ACF. Every other
//! capability — block-graph, knowledge-graph, the architecture functions — is plugins' own
//! code in their plugin folders (each plugin's own repository), loaded with the user's
//! consent.

use serde_json::{json, Value};

use crate::{
    text, Accepts, Args, Context, Effects, FunctionDecl, Param, ParamType, Plugin, PluginInfo,
    Registrar, RenderPluginDecl, HOST_API,
};

/// The built-in plugins, in load order.
pub fn plugins() -> Vec<Box<dyn Plugin>> {
    vec![Box::new(Patchwork), Box::new(crate::console::Console)]
}

fn info(id: &str) -> PluginInfo {
    PluginInfo {
        id: id.to_owned(),
        version: crate::host_version(),
        api: HOST_API,
        links: Default::default(),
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
        shares: None,
        handle: None,
        highlights: vec![],
        output: None,
    }
}

/// A function that runs something or changes this PatchWork: a `write` needing `execute`.
fn execute(name: &str, description: &str, params: Vec<Param>, returns: &str) -> FunctionDecl {
    FunctionDecl {
        effects: Effects::Execute,
        ..decl(name, description, params, returns)
    }
}

/// Each block claiming code in the Work Space's ACF, with its globs (claims' `#item` part dropped:
/// a search hit is a file).
pub fn claims(ctx: &Context) -> Vec<(String, Vec<String>)> {
    let reg = &ctx.plugins.registry;
    let Some(acf) = ctx
        .workspace
        .acf
        .as_ref()
        .and_then(|a| pw_store::mount::View::open(a, reg).ok())
    else {
        return Vec::new();
    };
    acf.acf
        .blocks()
        .filter_map(|b| {
            let globs: Vec<String> = reg
                .role_strings(b, pw_core::registry::FieldRole::Code)
                .iter()
                .map(|g| g.split('#').next().unwrap_or(g).to_owned())
                .collect();
            (!globs.is_empty()).then(|| (b.id.to_owned(), globs))
        })
        .collect()
}

/// A text search, by `role`, `root`, `path`, `system`, `reach` and `max`, each hit with its owner.
fn find_text(ctx: &Context, a: &Args, mut q: pw_store::search::Query) -> Result<Value, String> {
    if let Some(m) = a.get("max").and_then(|v| v.as_i64()) {
        q.max_hits = m.clamp(1, 5000) as usize;
    }
    q.roots = crate::list(a, "root");
    q.path = text(a, "path").map(str::to_owned);
    use pw_store::workspace::Role;
    q.role = match (text(a, "role"), q.roots.is_empty()) {
        (Some("reference"), _) => Some(Role::Reference),
        (Some("primary"), _) | (None, true) => Some(Role::Primary),
        _ => None,
    };
    let scope = Scope::of(ctx, a)?;
    let label = scope.as_ref().map(|s| s.label.clone());
    let home = ctx.workspace.primary().next().map(|r| r.id.to_owned());
    if let Some(s) = scope {
        let home = home.clone();
        q.keep = Some(pw_store::search::Keep(std::sync::Arc::new(
            move |root, rel| {
                if Some(root) == home.as_deref() {
                    s.holds(rel)
                } else {
                    s.holds(&format!("{root}:{rel}"))
                }
            },
        )));
    }
    let r = pw_store::search::search(ctx.workspace, &q);
    let claims = claims(ctx);
    let mut v = serde_json::to_value(&r).map_err(|e| e.to_string())?;
    v["answer"] = json!(match (r.hits.is_empty(), r.truncated) {
        (false, false) => "found",
        (true, false) => "empty",
        (_, true) => "incomplete",
    });
    v["scope"] = json!(label.unwrap_or_else(|| match q.role {
        Some(Role::Primary) =>
            "primary roots: pass role=reference, role=all or `root` for the rest",
        Some(Role::Reference) => "reference roots",
        None => "the roots asked for",
    }
    .to_owned()));
    if let Some(hits) = v["hits"].as_array_mut() {
        for h in hits {
            let (root, path) = (
                h["root"].as_str().unwrap_or_default().to_owned(),
                h["path"].as_str().unwrap_or_default().to_owned(),
            );
            let at = if Some(&root) == home.as_ref() {
                path
            } else {
                format!("{root}:{path}")
            };
            match owners_of(&claims, &at).as_slice() {
                [] => {}
                [one] => h["owner"] = json!(one),
                many => h["owners"] = json!(many),
            }
            h["at"] = match h["line"].as_u64() {
                Some(l) => json!(format!("{at}:{l}")),
                None => json!(at),
            };
        }
    }
    if let Some(at) = v["hits"][0]["at"].as_str().map(str::to_owned) {
        v["ask"] = json!([crate::facts::question(
            format!("What is `{at}` part of?"),
            "patchwork:trail",
            json!({ "at": at }),
        )]);
    }
    Ok(v)
}

/// Blocks a block's crossing-side links join it to: the Systems its Stitches reach, by the
/// registry's roles, never by type.
fn stitched(ctx: &Context, acf: &pw_core::document::PwDocument, id: &str) -> Vec<String> {
    use pw_core::registry::CrossingRole;
    let reg = &ctx.plugins.registry;
    let mut out = Vec::new();
    for b in acf.blocks() {
        for l in reg.links(b.ty) {
            if l.crossing != Some(CrossingRole::Sides) {
                continue;
            }
            let sides = b
                .links
                .get(&l.label)
                .map(|t| t.to_vec())
                .unwrap_or_default();
            if sides.iter().any(|s| s == id) {
                out.extend(sides.iter().filter(|s| *s != id).cloned());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The Systems a read or search is limited to.
pub struct Scope {
    pub label: String,
    systems: std::collections::HashSet<String>,
    claims: Vec<(String, Vec<String>)>,
}

impl Scope {
    /// From a call's `system` and `reach`: none when it has neither. A System stands for what it
    /// owns, since a file claimed by a child is the child's. `reach` adds what its Stitches join
    /// it to: System level only, as Endpoints don't match the code.
    pub fn of(ctx: &Context, a: &Args) -> Result<Option<Scope>, String> {
        let (system, reach) = (text(a, "system"), text(a, "reach"));
        let Some(id) = system.or(reach) else {
            return Ok(None);
        };
        let unknown = || {
            crate::Failure::new("system.unknown", format!("no System `{id}`"))
                .recovery("`acf:find` or `architecture:systems` lists them")
                .text()
        };
        let acf = ctx
            .workspace
            .acf
            .as_ref()
            .and_then(|a| pw_store::mount::View::open(a, &ctx.plugins.registry).ok())
            .ok_or_else(unknown)?
            .acf;
        if !acf.blocks().any(|b| b.id == id) {
            return Err(unknown());
        }
        let mut roots = vec![id.to_owned()];
        if reach.is_some() {
            roots.extend(stitched(ctx, &acf, id));
        }
        let owners = pw_core::acf::owners(&ctx.plugins.registry, &acf);
        let within = |b: &str| {
            let mut at = Some(b);
            for _ in 0..acf.len().min(64) {
                let Some(x) = at else { break };
                if roots.iter().any(|r| r == x) {
                    return true;
                }
                at = owners.get(x).copied();
            }
            false
        };
        let systems = acf
            .blocks()
            .map(|b| b.id)
            .filter(|b| within(b))
            .map(str::to_owned)
            .collect();
        let word = if reach.is_some() { "reach" } else { "system" };
        Ok(Some(Scope {
            label: format!("{word}={id}"),
            systems,
            claims: claims(ctx),
        }))
    }

    /// Whether the scope holds `at`: a home-root path, or `root:path`.
    pub fn holds(&self, at: &str) -> bool {
        owners_of(&self.claims, at)
            .iter()
            .any(|o| self.systems.contains(o))
    }
}

/// `system` and `reach`, for a read or a search.
pub fn scope_params() -> Vec<Param> {
    vec![
        Param::optional("system", ParamType::Block, "Only files this System and its children claim."),
        Param::optional("reach", ParamType::Block, "Only this System and the Systems its Stitches join it to: what can reach it, at System level. Its own callers are included."),
    ]
}

/// The blocks claiming `at`, the most specific glob winning; several on a tie. Globs only, never
/// the pack: per-hit membership would be the slow open again, so this says who claims a file, not
/// who owns each item in it.
pub fn owners_of(claims: &[(String, Vec<String>)], at: &str) -> Vec<String> {
    let mut best = 0;
    let mut out = Vec::new();
    for (id, globs) in claims {
        let score = globs
            .iter()
            .filter(|g| pw_isolate::code::glob_match(g, at))
            .map(String::len)
            .max()
            .unwrap_or(0);
        if score > best {
            best = score;
            out.clear();
        }
        if score == best && score > 0 {
            out.push(id.clone());
        }
    }
    out
}

fn file_param() -> Param {
    Param::required(
        "file",
        ParamType::Path,
        "The ACF, relative to the caller's folder.",
    )
}

pub struct Patchwork;

/// The built-in plugin's id: the IDE's own functions (`patchwork:*`, and the reserved `acf:*`).
pub const PLUGIN: &str = "patchwork";

impl Plugin for Patchwork {
    fn info(&self) -> PluginInfo {
        info(PLUGIN)
    }

    fn load(&self, r: &mut Registrar) -> Result<(), String> {
        // ACF files' foundation functions (`acf:*`, H1): the IDE's own, no native code needed.
        crate::acf::register(r)?;
        crate::architecture::register(r)?;
        // Bounded reads of the code facts over the Work Space's fact catalogue (A1, ADR 0021).
        crate::facts::register(r)?;
        crate::trail::register(r)?;
        // Influence proposals: a person's edits held for the AI (ADR 0022).
        crate::influence::register(r)?;
        crate::context::register(r)?;
        r.function(
            decl(
                "patchwork:environment",
                "Whether this environment holds together (ADR 0032): plugins, the Work Space's ACF types and scripts. With `file`, only that file's types.",
                vec![Param::optional("file", ParamType::Path, "One ACF, relative to the caller's folder.")],
                "{ findings: List<{ rule, subject, message }>, locked: { file: List<type> } }",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let report = match text(a, "file") {
                    Some(f) => {
                        let path = ctx.path(f);
                        let mut r = crate::environment::Report::default();
                        r.check_file(&path, &ctx.plugins.registry);
                        r
                    }
                    None => {
                        let host = crate::Host::with_plugins(ctx.plugin_dirs);
                        crate::environment::validate(&host, ctx.plugins, ctx.workspace)
                    }
                };
                Ok(serde_json::to_value(report).unwrap_or_default())
            }),
        )?;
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
            FunctionDecl {
                effects: Effects::Write,
                ..decl(
                    "patchwork:workspace_create",
                    "Create a Work Space in a folder: its definition (patchwork.workspace.json, the folder its one primary root) and its one dedicated ACF (architecture/workspace.acf, adopted if it exists). Other ACFs in it are the user's, for any abstraction. Refused where a definition already is.",
                    vec![
                        Param::required("dir", ParamType::Path, "The folder, relative to the caller's."),
                        Param::optional("name", ParamType::Text, "Its name (default: the folder's)."),
                    ],
                    "{ definition, acf, adopted, name, problems }",
                )
            },
            Box::new(|ctx: &Context, a: &Args| {
                let dir = ctx.path(text(a, "dir").unwrap_or_default());
                let c = pw_store::workspace::create(&dir, text(a, "name"))?;
                Ok(json!({
                    "definition": c.definition, "acf": c.acf, "adopted": c.adopted,
                    "name": c.workspace.name, "problems": c.workspace.problems,
                }))
            }),
        )?;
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
                "{ block, label, classification, incoming: List<{ label, from }>, owner }",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let acf = ctx.acf(text(a, "file").unwrap_or_default())?;
                let id = text(a, "id").unwrap_or_default();
                let b = acf
                    .blocks()
                    .find(|b| b.id == id)
                    .ok_or_else(|| format!("no block `{id}`"))?;
                let incoming: Vec<Value> = acf
                    .blocks()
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
                Ok(json!({
                    "block": b,
                    "label": ctx.plugins.registry.label(b),
                    "classification": classification(&ctx.plugins.registry, b),
                    "incoming": incoming,
                    "owner": owner
                }))
            }),
        )?;
        r.function(
            FunctionDecl {
                effects: Effects::Intent,
                ..decl(
                    "patchwork:show",
                    "Point the person at something: open an ACF in their running PatchWork window, go to a block's level, select blocks and mark them, and bring the window forward. Writes no canonical file. Fails with `window.none` when no window is open on this Work Space, and says whether the window took it.",
                    vec![
                        Param::required("file", ParamType::Path, "The ACF, relative to the caller's folder."),
                        Param::optional("focus", ParamType::Text, "The block to enter: its level is shown. Default: the first selected block's owner."),
                        Param::optional("select", ParamType::List, "Blocks to select."),
                        Param::optional("marks", ParamType::Text, "JSON array of `{ id, badge?, tone?, halo? }`, as `acf-graph:mark` takes."),
                        Param::optional("layer", ParamType::Text, "The overlay layer the marks go in, replacing it (default `agent`)."),
                        Param::optional("note", ParamType::Text, "What to say in the status bar: why you're showing it."),
                    ],
                    "{ window, focus, marks }",
                )
            },
            Box::new(|ctx: &Context, a: &Args| show(ctx, a)),
        )?;
        r.function(
            decl(
                "patchwork:block_types",
                "Every registered block type: id, title, the plugin that declared it, its parent.",
                vec![],
                "List<{ id, title, plugin, tags }>",
            ),
            Box::new(|ctx: &Context, _: &Args| {
                Ok(ctx
                    .plugins
                    .registry
                    .types()
                    .map(|t| {
                        json!({ "id": t.id, "title": t.decl.title, "plugin": t.plugin,
                                "tags": t.decl.tags })
                    })
                    .collect())
            }),
        )?;
        r.function(
            decl(
                "patchwork:search",
                "Search file paths and contents (bounded by hits and time; says when cut). The primary roots unless `role` or `root` says otherwise, because reference roots can be very large: `scope` says what was read.",
                vec![
                    Param::required("query", ParamType::Text, "Words to find."),
                    Param::optional("system", ParamType::Block, "Only files this System and its children claim."),
                    Param::optional("reach", ParamType::Block, "Only this System and the Systems its Stitches join it to."),
                    Param::optional("role", ParamType::Text, "Which roots: primary (the default), reference or all.").one_of(&["primary", "reference", "all"]),
                    Param::optional("root", ParamType::List, "Only these root ids, whatever their role."),
                    Param::optional("path", ParamType::Text, "Only files whose path contains this."),
                    Param::optional("max", ParamType::Int, "Most hits (default 200)."),
                ],
                "{ hits: List<{ root, path, line?, text?, owner?, owners? }>, truncated, … }: `owner` is the System claiming the file by its globs (no code analysis); `owners` when several claim it equally",
            )
            .with_output(json!({
                "type": "object",
                "required": ["hits", "truncated", "answer", "scope"],
                "properties": {
                    "hits": { "type": "array", "items": {
                        "type": "object",
                        "required": ["root", "path"],
                        "properties": {
                            "root": { "type": "string" },
                            "path": { "type": "string" },
                            "line": { "type": "integer" },
                            "text": { "type": "string" },
                            "owner": { "type": "string" },
                            "owners": { "type": "array", "items": { "type": "string" } },
                        },
                    }},
                    "truncated": { "type": "boolean" },
                    "timedOut": { "type": "boolean" },
                    "answer": { "enum": ["found", "incomplete", "empty"] },
                    "scope": { "type": "string" },
                    "rootsSearched": { "type": "array", "items": { "type": "string" } },
                    "rootsMissing": { "type": "array", "items": { "type": "string" } },
                },
            })),
            Box::new(|ctx: &Context, a: &Args| {
                let q = pw_store::search::Query::new(text(a, "query").unwrap_or_default());
                find_text(ctx, a, q)
            }),
        )?;
        r.function(
            decl(
                "patchwork:grep",
                "Find text in files as grep does, exact or by pattern, with no other context needed: the primary roots unless `role` or `root` says otherwise. Every hit names its owning System, and patchwork:trail walks from a hit up to the root for the Systems and notes around it.",
                vec![
                    Param::required("pattern", ParamType::Text, "The text to find, exactly."),
                    Param::optional("regex", ParamType::Bool, "Read `pattern` as a regular expression."),
                    Param::optional("ignore_case", ParamType::Bool, "Ignore case."),
                    Param::optional("system", ParamType::Block, "Only files this System and its children claim."),
                    Param::optional("reach", ParamType::Block, "Only this System and the Systems its Stitches join it to."),
                    Param::optional("role", ParamType::Text, "Which roots: primary (the default), reference or all.").one_of(&["primary", "reference", "all"]),
                    Param::optional("root", ParamType::List, "Only these root ids, whatever their role."),
                    Param::optional("path", ParamType::Text, "Only files whose path contains this."),
                    Param::optional("max", ParamType::Int, "Most hits (default 200)."),
                ],
                "{ hits: List<{ root, path, line, at, text, owner?, owners? }>, truncated, timedOut, answer, scope, ask?, … }: `at` is what patchwork:trail takes",
            )
            .with_output(json!({
                "type": "object",
                "required": ["hits", "truncated", "answer", "scope"],
                "properties": {
                    "hits": { "type": "array", "items": { "type": "object" } },
                    "truncated": { "type": "boolean" },
                    "timedOut": { "type": "boolean" },
                    "answer": { "enum": ["found", "incomplete", "empty"] },
                    "scope": { "type": "string" },
                    "ask": { "type": "array", "items": { "type": "object" } },
                },
            })),
            Box::new(|ctx: &Context, a: &Args| {
                let pattern = text(a, "pattern").unwrap_or_default();
                let on = |k: &str| a.get(k).and_then(|v| v.as_bool()) == Some(true);
                let grep = if on("regex") {
                    pw_store::search::Grep::pattern(pattern, on("ignore_case")).map_err(|e| {
                        crate::Failure::new("argument.invalid", format!("`pattern`: {e}"))
                            .recovery("without `regex`, it's matched as exact text")
                            .text()
                    })?
                } else {
                    pw_store::search::Grep::Literal {
                        text: pattern.to_owned(),
                        ignore_case: on("ignore_case"),
                    }
                };
                let mut q = pw_store::search::Query::new("");
                q.paths = false;
                q.grep = Some(grep);
                q.per_file = q.max_hits;
                find_text(ctx, a, q)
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
            execute(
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
                let launch = a.get("launch").and_then(|v| v.as_bool()).unwrap_or(false);
                crate::make::rebuild(ctx.workspace, &crate::list(a, "repos"), launch)
            }),
        )?;
        r.function(
            execute(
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
            execute(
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
                    Param::optional("hideInvalidScripts", ParamType::Bool, "Hide scripts that don't compile, rather than list them with why."),
                    Param::optional("autosaveMinutes", ParamType::Int, "Back up unsaved code tabs every 1 to 1440 minutes; 0 turns it off."),
                    Param::optional("influenceEdits", ParamType::Bool, "Influence editing (ADR 0022): Save records a pending proposal; false writes directly."),
                    Param::optional("userName", ParamType::Text, "Your name as edits and decisions record it (`user:<name>`); empty clears it."),
                ],
                "{ file, version, workspace, recent, pluginDirs, pluginOrder, defaultViews, density, showDiagnostics, autosaveMinutes, influenceEdits, userName }",
            ),
            Box::new(|_: &Context, a: &Args| preferences(a)),
        )?;
        r.function(
            write(
                "patchwork:script_categories",
                "The user's script categories (the Scripts tab's organization, `pw_store::script_categories`): presentation only, never what a script does. With `create`, adds a category holding `scripts`; with `delete`, removes one by id.",
                vec![
                    Param::optional("create", ParamType::Text, "The title of a new category."),
                    Param::optional("scripts", ParamType::List, "Script ids (`<plugin>:<action>`, `saved:<id>`) for the new category."),
                    Param::optional("delete", ParamType::Text, "The id of a category to delete."),
                ],
                "{ file, revision, categories: List<{ id, title, scripts }> }",
            ),
            Box::new(|_: &Context, a: &Args| script_categories(a)),
        )?;
        // Events (ADR 0017, master-registry §4b): the core's first, and what's listening.
        r.event(crate::events::EventDecl {
            name: "core:selection.changed".into(),
            description: "The open ACF's selection changed.".into(),
            params: vec![
                Param::required("file", ParamType::Path, "The open ACF."),
                Param::required("blocks", ParamType::List, "The selected blocks."),
                Param::required("types", ParamType::List, "Their block types."),
            ],
            allow_script_dispatch: false,
            flush_on_reload: true,
        })?;
        r.event(crate::events::EventDecl {
            name: "core:script.finished".into(),
            description: "A script run ended.".into(),
            params: vec![
                Param::required("script", ParamType::Text, "What ran."),
                Param::required("outcome", ParamType::Text, "Its outcome."),
            ],
            allow_script_dispatch: false,
            flush_on_reload: true,
        })?;
        r.function(
            decl(
                "patchwork:events",
                "Every declared event and the handlers listening to it, with their priorities and filters.",
                vec![],
                "{ events: List<{ name, description, params, allowScriptDispatch, flushOnReload }>, handlers: List<{ event, function, priority, filters, plugin }> }",
            ),
            Box::new(|ctx: &Context, _: &Args| {
                let host = crate::Host::with_plugins(ctx.plugin_dirs);
                let s = crate::scripts::load(ctx.plugins, &host, Some(&saved_dir()));
                Ok(crate::events::list(&host, &s))
            }),
        )?;
        r.function(
            decl(
                "patchwork:event_dispatch",
                "Raise an event that allows it (`allowScriptDispatch`), calling its handlers in priority order. Handlers read and change nothing.",
                vec![
                    Param::required("event", ParamType::Text, "The event."),
                    Param::optional("args", ParamType::Text, "Its parameters, as a JSON object."),
                ],
                "{ handlers: List<{ function, plugin, result, error }>, stopped }",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let event = text(a, "event").unwrap_or_default();
                let host = crate::Host::with_plugins(ctx.plugin_dirs);
                let allowed = host.event(event).is_some_and(|e| e.allow_script_dispatch);
                if !allowed {
                    return Err(format!("`{event}` can't be raised from here"));
                }
                let s = crate::scripts::load(ctx.plugins, &host, Some(&saved_dir()));
                let args: Args = serde_json::from_str(text(a, "args").unwrap_or("{}"))
                    .map_err(|e| format!("args: {e}"))?;
                let d = crate::events::dispatch(&host, &s, event, &args, ctx)?;
                Ok(json!(d))
            }),
        )?;
        // PatchScript (docs/contracts/patchscript.md): the scripts plugins ship and the user's
        // saved copies, validated and run like the desktop's Scripts tab does.
        r.function(
            decl(
                "patchwork:scripts",
                "Every PatchScript script: the plugins' `scripts` actions and the user's saved copies, with scope, block-type tags, inputs and the problems of scripts that could not be used.",
                vec![],
                "{ scripts: List<{ id, title, pack, scope, blockTypes, readOnly, inputs }>, problems }",
            ),
            Box::new(|ctx: &Context, _: &Args| {
                let host = crate::Host::with_plugins(ctx.plugin_dirs);
                let s = crate::scripts::load(ctx.plugins, &host, Some(&saved_dir()));
                let scripts: Vec<Value> = s
                    .catalogue
                    .actions
                    .iter()
                    .map(|a| {
                        json!({
                            "id": a.id, "title": a.title, "pack": a.pack, "description": a.description,
                            "scope": a.scope, "blockTypes": a.block_types, "readOnly": a.read_only,
                            "source": a.source_path, "form": a.form_path,
                            "inputs": s.metadata.get(&a.id).map(|m| &m.inputs),
                        })
                    })
                    .collect();
                Ok(json!({ "scripts": scripts, "problems": s.catalogue.problems }))
            }),
        )?;
        r.function(
            decl(
                "patchwork:script_preview",
                "Run a script without writing anything, and name what the result depends on: the script's digest, its arguments, the documents' bases and the packs. Nothing is saved, so it needs no `edit` capability. Review this before patchwork:script_run with `apply`.",
                vec![
                    Param::required("script", ParamType::Text, "An action id or a .pws file."),
                    Param::optional("files", ParamType::List, "ACF files to run on."),
                    Param::optional("select", ParamType::List, "Block ids to run on (with one file)."),
                    Param::optional("args", ParamType::Text, "Input values as a JSON object."),
                    Param::optional("structural", ParamType::Bool, "For a .pws file: let it add, remove or rekey blocks."),
                ],
                "{ documents, preview: { script, arguments, documents, packs, limits, next } }",
            ),
            Box::new(script_preview),
        )?;
        r.function(
            decl(
                "patchwork:script_validate",
                "Validate a PatchScript script (an action id or a `.pws` file) without running it: parse, type-check against the loaded block types and registered functions, and, with `args`, bind its inputs.",
                vec![
                    Param::required("script", ParamType::Text, "An action id (`<plugin>:<action>`, `saved:<id>`) or a .pws file."),
                    Param::optional("args", ParamType::Text, "Input values as a JSON object (strings or booleans)."),
                ],
                "{ valid, diagnostics, metadata }",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let host = crate::Host::with_plugins(ctx.plugin_dirs);
                let s = crate::scripts::load(ctx.plugins, &host, Some(&saved_dir()));
                let (source, action) = crate::scripts::source_of(&s, text(a, "script").unwrap_or_default(), ctx.cwd)?;
                let functions = crate::scripts::HostFunctions { host: &host, ctx: None };
                let env = pw_script::Env { registry: &ctx.plugins.registry, functions: &functions, namespace: &s.namespace, execute: action.is_some_and(|x| x.execute) };
                let v = match text(a, "args") {
                    Some(args) => pw_script::check_inputs(&source, args, None, &env),
                    None => pw_script::validate(&source, &env),
                };
                Ok(json!({ "valid": v.valid, "diagnostics": v.diagnostics, "metadata": v.metadata }))
            }),
        )?;
        r.function(
            write(
                "patchwork:script_run",
                "Run a PatchScript script on ACF files: a `Scope Block` script on each file's `select`ed blocks (all when none), a `Scope File` script once per file, a `Scope Run` script once on a scratch document. Each file runs on its own candidate; nothing is written unless `apply` is true, and then only through the file's mount (revision-checked, validated, saved only if the file is unchanged on disk).",
                vec![
                    Param::required("script", ParamType::Text, "An action id or a .pws file."),
                    Param::optional("files", ParamType::List, "ACF files to run on."),
                    Param::optional("select", ParamType::List, "Block ids to run on (with one file)."),
                    Param::optional("args", ParamType::Text, "Input values as a JSON object (strings or booleans)."),
                    Param::optional("apply", ParamType::Bool, "Admit and save each changed file."),
                    Param::optional("structural", ParamType::Bool, "For a .pws file: let it add, remove or rekey blocks and change links and roots (an action's own `structural` is used otherwise)."),
                    Param::optional("jobs", ParamType::Int, "Jobs at once, within the run's limit; the default is min(cores, 4). The result doesn't depend on it."),
                ],
                "{ script, scope, outcome, schedule, outputs, documents: List<{ path, changed, summary, messages, reports, reportsDropped, counts, outcome, error, refused, applied, calls }> }; anything but `passed` fails with `script.outcome`, its `result` holding the same",
            ),
            Box::new(|ctx: &Context, a: &Args| script_run(ctx, a)),
        )?;
        Ok(())
    }
}

/// Files one run takes. More is refused before anything runs: a bound must not silently narrow
/// what `passed` covers.
const MAX_RUN_FILES: usize = 10_000;

/// The data folder's saved scripts (Edit copy).
pub(crate) fn saved_dir() -> std::path::PathBuf {
    pw_store::prefs::data_dir().join("scripts")
}

/// A run with nothing written and no `execute` function called, naming what it depends on, so a
/// reviewed preview can be told from the Apply that follows it.
fn script_preview(ctx: &Context, a: &Args) -> Result<Value, String> {
    let mut args = a.clone();
    args.remove("apply");
    let mut v = script_batch(ctx, &args, true)?;
    let host = crate::Host::with_plugins(ctx.plugin_dirs);
    let s = crate::scripts::load(ctx.plugins, &host, Some(&saved_dir()));
    let (source, _) =
        crate::scripts::source_of(&s, text(a, "script").unwrap_or_default(), ctx.cwd)?;
    let documents: Vec<Value> = crate::list(a, "files")
        .iter()
        .map(|f| {
            let bytes = std::fs::read(ctx.path(f)).unwrap_or_default();
            json!({ "file": f, "base": pw_store::influence::digest(&bytes) })
        })
        .collect();
    let packs: Vec<String> = ctx
        .plugins
        .pack_identities()
        .iter()
        .map(|(k, p)| format!("{k}={}", p.version))
        .collect();
    v["preview"] = json!({
        "script": pw_store::influence::digest(source.as_bytes()),
        "arguments": text(a, "args"),
        "documents": documents,
        "packs": packs,
        "limits": "PatchScript's defaults: steps and output are bounded, and `reportsDropped` says when reports were cut",
        "next": "patchwork:script_run with apply, only if these documents are unchanged",
    });
    Ok(v)
}

/// `patchwork:script_run`: anything but `passed` is the function's own failure, with the run's
/// result beside it, so the CLI exits nonzero and nothing needs to read the text.
fn script_run(ctx: &Context, a: &Args) -> Result<Value, String> {
    let v = script_batch(ctx, a, false)?;
    let outcome = v["outcome"].as_str().unwrap_or("crashed").to_owned();
    if outcome == "passed" {
        return Ok(v);
    }
    let script = text(a, "script").unwrap_or_default();
    let applied = v["applied"].as_u64().unwrap_or(0);
    let message = format!("`{script}` ended {outcome}, with {applied} document(s) applied");
    Err(crate::Failure::new("script.outcome", message)
        .result(v)
        .text())
}

/// Validates and binds once, captures the scope once, runs its jobs, and applies in captured
/// order. A `Scope Configure` script's inputs come from its form: headless, they must be given.
fn script_batch(ctx: &Context, a: &Args, preview: bool) -> Result<Value, String> {
    use crate::scripts::{self, RunOn};
    let host = crate::Host::with_plugins(ctx.plugin_dirs);
    let s = scripts::load(ctx.plugins, &host, Some(&saved_dir()));
    let (source, action) = scripts::source_of(&s, text(a, "script").unwrap_or_default(), ctx.cwd)?;
    // Write authority (S0): the action's declaration, or, for a plain file, the caller's.
    let structural = match &action {
        Some(x) => x.structural,
        None => a
            .get("structural")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    };
    let functions = scripts::HostFunctions {
        host: &host,
        ctx: Some(ctx),
    };
    let env = pw_script::Env {
        registry: &ctx.plugins.registry,
        functions: &functions,
        namespace: &s.namespace,
        execute: action.as_ref().is_some_and(|x| x.execute),
    };
    let v = pw_script::validate(&source, &env);
    let meta = v
        .metadata
        .filter(|_| v.valid)
        .ok_or_else(|| scripts::first_error(&v.diagnostics))?;
    let raw = text(a, "args").unwrap_or("{}");
    if meta.configure {
        let given: crate::Args = serde_json::from_str(raw).unwrap_or_default();
        if let Some(i) = meta.inputs.iter().find(|i| !given.contains_key(&i.name)) {
            return Err(crate::Failure::new(
                "script.form-required",
                format!(
                    "this script's form fills `{}` from the selection, so a run from here must give it",
                    i.name
                ),
            )
            .text());
        }
    }
    let args =
        pw_script::bind_arguments(&source, raw, &env).map_err(|d| scripts::first_error(&d))?;
    if !preview {
        if let Some(action) = &action {
            scripts::execution_allowed(action, &env, Some(ctx.workspace)).map_err(|f| f.text())?;
            // An action the user allowed still needs a caller that may run things.
            if action.execute && !ctx.invocation.allows(crate::Capability::Execute) {
                let message = format!(
                    "`{}` runs programs: it needs the `execute` capability",
                    action.id
                );
                return Err(crate::Failure::new("capability.missing", message).text());
            }
        }
    }
    let files: Vec<std::path::PathBuf> = crate::list(a, "files")
        .iter()
        .map(|f| ctx.path(f))
        .collect();
    if files.len() > MAX_RUN_FILES {
        let message = format!("{} files, and a run takes {MAX_RUN_FILES}", files.len());
        return Err(crate::Failure::new("script.too-many-files", message).text());
    }
    let select = crate::list(a, "select");
    if !select.is_empty() && files.len() != 1 {
        return Err("`select` needs exactly one file".into());
    }
    let apply = a.get("apply").and_then(|v| v.as_bool()).unwrap_or(false) && !preview;
    let mut limits = action
        .as_ref()
        .map_or_else(pw_script::Limits::default, scripts::action_limits);
    if let Some(left) = ctx.invocation.time_left() {
        let wall = limits.run.wall_clock.map_or(left, |w| w.min(left));
        limits.run.wall_clock = Some(wall);
    }
    let required = action
        .as_ref()
        .map_or_else(Vec::new, |x| scripts::required(x, ctx.workspace));
    let cancel = ctx.invocation.cancel.clone();
    let scope = match meta.scope {
        pw_script::ScopeKind::Block => "block",
        pw_script::ScopeKind::File => "file",
        pw_script::ScopeKind::Run => "run",
        pw_script::ScopeKind::Function => {
            return Err("a `Scope Function` script is called, never run".into())
        }
    };
    let targets: Vec<RunOn> = if scope == "run" {
        vec![RunOn::Scratch]
    } else if files.is_empty() {
        return Err("name the ACF `files` to run on".into());
    } else {
        files
            .iter()
            .map(|p| match scope {
                // No selection asks for every block, explicitly (the host never widens one).
                "block" if select.is_empty() => RunOn::AllBlocks { path: p },
                "block" => RunOn::Blocks {
                    path: p,
                    selected: &select,
                },
                _ => RunOn::File {
                    path: p,
                    selected: &select,
                },
            })
            .collect()
    };
    let paths: Vec<String> = if scope == "run" {
        vec![String::new()]
    } else {
        files.iter().map(|f| f.display().to_string()).collect()
    };
    let mut options = pw_script::Options::new(&limits, &cancel);
    options.preview = preview;
    options.jobs = a.get("jobs").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    options.requires = &required;
    options.block_types = action
        .as_ref()
        .filter(|x| x.execute)
        .map(|x| x.block_types.as_slice());
    let mut batch = scripts::run_documents(
        &source,
        &args,
        targets,
        &env,
        ctx.plugins,
        ctx.workspace,
        options,
        structural,
    );
    let mut documents = vec![];
    let mut outputs = vec![];
    let mut applied = 0u64;
    let mut outcome = batch.outcome;
    for (path, run) in paths.iter().zip(&mut batch.documents) {
        let run = match run {
            Ok(r) => r,
            Err(e) => {
                documents.push(json!({ "path": path, "error": e }));
                continue;
            }
        };
        let r = &run.result;
        let mut doc = json!({
            "path": path, "changed": r.changed, "summary": run.summary(), "messages": r.messages,
            "reports": r.reports(), "reportsDropped": r.reports_dropped, "counts": r.counts,
            "outcome": r.outcome, "error": r.error.as_ref().map(scripts::describe),
            "refused": run.refused, "applied": false, "calls": r.reads,
        });
        if preview {
            // At block scope, what the current selection would reach.
            let reaches: Vec<&str> = r.jobs.iter().take(1000).map(|j| j.id.as_str()).collect();
            doc["reaches"] = json!(reaches);
            doc["jobs"] = json!(r.jobs.len());
            if let Some(m) = &run.mount {
                doc["changes"] = scripts::changes(&m.acf.to_concept_file(), &r.candidate, 50);
            }
        }
        if !r.outcome.stops_publication() {
            if !preview && !r.outputs.is_empty() {
                let dir = pw_store::prefs::data_dir().join("outputs");
                let (kept, failed) = scripts::keep_outputs(&r.outputs, &dir);
                outputs.extend(kept.iter().map(|p| p.display().to_string()));
                if let Some(e) = failed {
                    doc["error"] = json!(e);
                    outcome = outcome.worst(pw_script::Outcome::Crashed);
                }
            }
            if apply && r.changed {
                // The one linearization point: what's committed stays, and nothing follows.
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    doc["error"] = json!("cancelled before it was applied");
                    outcome = outcome.worst(pw_script::Outcome::Cancelled);
                    documents.push(doc);
                    continue;
                }
                run.label = text(a, "script").unwrap_or_default().to_owned();
                match scripts::apply(run, ctx.workspace, ctx.plugins) {
                    Ok(_) => {
                        doc["applied"] = json!(true);
                        applied += 1;
                    }
                    Err(e) => {
                        doc["error"] = json!(e);
                        outcome = outcome.worst(pw_script::Outcome::Failed);
                    }
                }
            }
        }
        documents.push(doc);
    }
    batch.outcome = outcome;
    scripts::record_console(
        ctx.workspace,
        text(a, "script").unwrap_or_default(),
        &batch,
        ctx.cwd,
    );
    Ok(json!({
        "script": text(a, "script"), "scope": scope, "outcome": outcome,
        "applied": applied,
        "schedule": batch.schedule, "documents": documents, "outputs": outputs,
        "missing": batch.missing,
    }))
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
        "hideInvalidScripts",
        "autosaveMinutes",
        "influenceEdits",
        "userName",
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
            if let Some(b) = a.get("showDiagnostics").and_then(|v| v.as_bool()) {
                p.show_diagnostics = b;
            }
            if let Some(b) = a.get("hideInvalidScripts").and_then(|v| v.as_bool()) {
                p.hide_invalid_scripts = b;
            }
            if let Some(m) = a.get("autosaveMinutes").and_then(|v| v.as_i64()) {
                p.autosave_minutes =
                    u32::try_from(m).map_err(|_| "autosaveMinutes is 0 to 1440")?;
            }
            if let Some(b) = a.get("influenceEdits").and_then(|v| v.as_bool()) {
                p.influence_edits = b;
            }
            if let Some(n) = text(a, "userName") {
                p.user_name = Some(n.trim().to_owned()).filter(|n| !n.is_empty());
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

#[cfg(test)]
mod search_tests {
    use super::*;

    #[test]
    fn a_hit_names_who_claims_it_the_most_specific_glob_winning() {
        let claims = vec![
            ("sys.ui".to_owned(), vec!["apps/desktop/**".to_owned()]),
            (
                "sys.ui.graph".to_owned(),
                vec!["apps/desktop/src/render.rs".to_owned()],
            ),
            ("sys.a".to_owned(), vec!["shared/**".to_owned()]),
            ("sys.b".to_owned(), vec!["shared/**".to_owned()]),
            ("sys.acf".to_owned(), vec!["acf:**".to_owned()]),
        ];
        assert_eq!(owners_of(&claims, "apps/desktop/src/main.rs"), ["sys.ui"]);
        assert_eq!(
            owners_of(&claims, "apps/desktop/src/render.rs"),
            ["sys.ui.graph"]
        );
        assert_eq!(
            owners_of(&claims, "shared/x.rs"),
            ["sys.a", "sys.b"],
            "a tie is reported"
        );
        assert_eq!(owners_of(&claims, "acf:native/src/lib.rs"), ["sys.acf"]);
        assert!(owners_of(&claims, "docs/vision.md").is_empty());
    }
}

/// How long `patchwork:show` waits for a window's acknowledgement.
const SHOW_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// `patchwork:show`: point the person's running window at something, and say whether it took it.
fn show(ctx: &Context, a: &Args) -> Result<Value, String> {
    use pw_store::transfer;
    let invalid = |m: String| crate::Failure::new("argument.invalid", m).text();
    let name = text(a, "file").unwrap_or_default();
    let acf = ctx.acf(name)?;
    let path = ctx.cwd.join(name);
    let select: Vec<String> = a
        .get("select")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let marks: Vec<pw_render::canvas::Mark> = match text(a, "marks") {
        Some(m) => serde_json::from_str(m).map_err(|e| invalid(format!("`marks`: {e}")))?,
        None => vec![],
    };
    let known = |id: &str| acf.find(id).is_some();
    let named = text(a, "focus")
        .into_iter()
        .chain(select.iter().map(String::as_str))
        .chain(marks.iter().map(|m| m.id.as_str()));
    if let Some(id) = named.into_iter().find(|id| !known(id)) {
        return Err(invalid(format!("`{name}` has no block `{id}`")));
    }
    // A selected block shows at its owner's level, unless a level is named.
    let owners = pw_core::acf::owners(&ctx.plugins.registry, &acf);
    let focus = text(a, "focus").map(str::to_owned).or_else(|| {
        select
            .first()
            .and_then(|s| owners.get(s.as_str()))
            .map(|o| (*o).to_owned())
    });
    // Marks first: they're on the file, and a person who opens it later sees them.
    let marked = marks.len();
    if marked > 0 {
        pw_render::canvas::write_layer(&path, text(a, "layer").unwrap_or("agent"), marks)?;
    }
    let root = ctx
        .workspace
        .primary()
        .next()
        .ok_or("the Work Space has no primary root")?
        .path
        .clone();
    let Some(window) = transfer::live(&root).into_iter().next() else {
        return Err(crate::Failure::new(
            "window.none",
            format!(
                "no PatchWork window is open on this Work Space; {marked} mark(s) were written"
            ),
        )
        .recovery("open the Work Space in PatchWork, then call this again")
        .text());
    };
    let who = crate::influence::caller();
    let ticket = transfer::write(
        &root,
        &transfer::Ticket {
            id: transfer::new_id(),
            kind: "acf".into(),
            path,
            focus: focus.clone(),
            selection: select,
            draft: None,
            to: Some(window.pid),
            note: Some(match text(a, "note") {
                Some(n) => format!("{who}: {n}"),
                None => format!("Shown by {who}"),
            }),
        },
    )?;
    let started = std::time::Instant::now();
    while !transfer::ack_path(&ticket).exists() && started.elapsed() < SHOW_WAIT {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let shown = transfer::ack_path(&ticket).exists();
    transfer::discard(&ticket);
    if !shown {
        return Err(crate::Failure::new(
            "window.no-answer",
            format!(
                "window {} didn't take it within {} seconds",
                window.pid,
                SHOW_WAIT.as_secs()
            ),
        )
        .recovery("the window may be busy: call this again")
        .text());
    }
    Ok(json!({ "window": window.pid, "focus": focus, "marks": marked }))
}

/// What a block's template says, as CLI, MCP and scripts read it: `null` with no template, its
/// tags, or `unresolved`, which never means "none" (ADR 0024).
pub(crate) fn classification(
    reg: &pw_core::registry::Registry,
    b: pw_core::view::BlockRef<'_>,
) -> Value {
    use pw_core::registry::Classification::*;
    match reg.classification(b.template) {
        Untemplated => Value::Null,
        Resolved(tags) => json!({ "template": b.template, "tags": tags }),
        Unresolved => json!({ "template": b.template, "unresolved": true }),
    }
}

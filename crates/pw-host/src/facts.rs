//! Bounded reads of the code facts (A1, ADR 0021): `patchwork:facts`, `patchwork:entities`,
//! `patchwork:references` and `patchwork:units`, each over one pinned generation of the Work
//! Space's fact catalogue. A read without a cursor opens the catalogue (re-cutting only what
//! changed, publishing the result); a cursor pins its own generation and continues there, or
//! is refused when that generation is retired, never answered from another.
//!
//! Their effect is [`Effects::Derive`]: opening the catalogue may publish and retire local
//! derived data under `.patchwork/facts`, never sources or claims. Where no catalogue can be
//! kept (a read-only home root, or the code plugin's fact types not installed), the facts are cut
//! in memory and the answer says so: generation 0, and a cursor re-cuts.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use pw_index::blocks::Codec;
use pw_index::generations::{self, ClaimFile, Coverage, Discovery, Manifest, RootCoverage, Store};
use pw_index::query::{self, Budget, Cursor, Filter, Kind};
use pw_isolate::code::{Claims, ItemOwners};
use serde_json::{json, Value};

use crate::builtin::owners_of;
use crate::{text, Args, Context, Effects, Failure, FunctionDecl, Param, ParamType, Registrar};

fn decl(name: &str, description: &str, params: Vec<Param>, returns: &str) -> FunctionDecl {
    FunctionDecl {
        name: name.to_owned(),
        version: 1,
        description: description.to_owned(),
        params,
        returns: returns.to_owned(),
        effects: Effects::Derive,
        actions: vec![],
        shares: None,
        handle: None,
        highlights: vec![],
        output: None,
    }
}

fn acf_param() -> Param {
    Param::optional(
        "acf",
        ParamType::Path,
        "The architecture ACF whose code to read (default: the Work Space ACF).",
    )
}

/// The ACF a read is about: the one named, else the Work Space's.
fn acf_path(ctx: &Context, a: &Args) -> Result<PathBuf, String> {
    match text(a, "acf") {
        Some(p) => Ok(ctx.path(p)),
        None => ctx.workspace.acf.clone().ok_or_else(|| {
            "the Work Space names no ACF (`acf` in patchwork.workspace.json); pass `acf`".to_owned()
        }),
    }
}

/// The roots `acf` describes, with their files as discovery finds them now.
fn discover(ctx: &Context, acf: &Path, file: &pw_core::document::PwDocument) -> Discovery {
    let claimed = pw_store::search::claimed_roots(file, &ctx.plugins.registry);
    let (_, truncated, parts) = pw_store::search::code_files_for(
        ctx.workspace,
        acf,
        &claimed,
        pw_store::search::MAX_FILES_PER_ROOT,
    );
    Discovery {
        parts: parts
            .into_iter()
            .map(|p| pw_index::RootFiles {
                prefix: p.prefix,
                root: p.path,
                files: p.rels,
            })
            .collect(),
        truncated,
    }
}

/// What a read starts from: the catalogue (or why none can be kept), the ACF, what discovery
/// found, and the claims files the ACF binds (it and every file its mounts read, decision 5).
struct Scope<'a> {
    store: Result<Store, String>,
    file: crate::Snapshot<'a>,
    found: Discovery,
    claims: Vec<ClaimFile>,
}

fn scope<'a>(ctx: &'a Context, acf: &Path) -> Result<Scope<'a>, String> {
    let file = ctx.acf(&acf.to_string_lossy())?;
    let found = discover(ctx, acf, &file);
    let home = found
        .parts
        .first()
        .ok_or("the Work Space has no primary root for this ACF")?
        .root
        .clone();
    let claims = std::iter::once(acf.to_path_buf())
        .chain(pw_store::mount::mounted_files(ctx.workspace, &*file))
        .map(|p| ClaimFile {
            path: ctx.workspace.acf_identity(&p),
            file: p,
        })
        .collect();
    // Facts are blocks of the predicate types the pack names (ADR 0021).
    let store = Codec::for_active_pack(&ctx.plugins.registry, ctx.plugins.pack_identities())
        .and_then(|codec| Ok(Store::for_home(&home)?.with_codec(codec)));
    Ok(Scope {
        store,
        file,
        found,
        claims,
    })
}

/// What a read answers from: a published generation, or (generation 0) facts cut in memory.
struct Source {
    /// The catalogue's id (`memory` for facts cut in memory).
    catalogue: String,
    generation: u64,
    coverage: Coverage,
    facts: pw_index::Facts,
    manifest: Option<Manifest>,
    notes: Vec<String>,
}

/// The code facts an ACF maps onto, and their generation (0: cut in memory), for checks that
/// need them (an influence proposal's mapping report).
/// The facts for `acf`'s code, with the generation they answer from, what that covers and the
/// notes about how they were cut (an incomplete coverage is an unknown for whoever reads them).
pub(crate) fn facts_for(
    ctx: &Context,
    acf: &Path,
) -> Result<(pw_index::Facts, u64, Coverage, Vec<String>), String> {
    let mut a = Args::new();
    a.insert("acf".into(), json!(acf.to_string_lossy()));
    let s = source(ctx, &a, None)?;
    Ok((s.facts, s.generation, s.coverage, s.notes))
}

/// The catalogue id of facts cut in memory.
const MEMORY: &str = "memory";

/// Facts cut in memory, when no catalogue can be kept.
fn in_memory(found: &Discovery, why: &str) -> Result<Source, String> {
    let parts = &found.parts;
    let facts = pw_index::workspace_facts(parts)?;
    let coverage = Coverage {
        roots: parts
            .iter()
            .map(|p| RootCoverage {
                prefix: p.prefix.clone(),
                indexed: true,
                files: p.files.len(),
                problems: Vec::new(),
            })
            .collect(),
        tiers: Default::default(),
        complete: facts.problems.is_empty() && !found.truncated,
        truncated: found.truncated,
    };
    Ok(Source {
        catalogue: MEMORY.to_owned(),
        generation: 0,
        coverage,
        facts,
        manifest: None,
        notes: vec![format!(
            "not published ({why}): these facts were cut in memory, and a cursor cuts them again"
        )],
    })
}

/// The generation a read answers from, with its facts: the cursor's (pinned while it is read,
/// never re-cut), else the current one after opening the catalogue.
fn source(ctx: &Context, a: &Args, cursor: Option<&Cursor>) -> Result<Source, String> {
    let acf = acf_path(ctx, a)?;
    let sc = scope(ctx, &acf)?;
    let store = match sc.store {
        Ok(s) if cursor.is_none_or(|c| c.catalogue != MEMORY) => s,
        Ok(_) => return in_memory(&sc.found, "the cursor is from facts cut in memory"),
        Err(why) => return in_memory(&sc.found, &why),
    };
    if let Some(c) = cursor.filter(|c| c.catalogue != store.id()) {
        return Err(format!(
            "the cursor is from catalogue {}, not this one ({}): start the read again without it",
            c.catalogue,
            store.id()
        ));
    }
    let catalogue = store.id().to_owned();
    let from = |p: generations::Pinned, facts, notes| Source {
        catalogue: catalogue.clone(),
        generation: p.generation(),
        coverage: p.manifest.coverage.clone(),
        facts,
        manifest: Some(p.manifest.clone()),
        notes,
    };
    if let Some(c) = cursor {
        let p = store.pin(Some(c.generation)).map_err(|e| {
            format!("{e}: the cursor's generation is gone; start the read again without it")
        })?;
        let f = p.facts()?;
        return Ok(from(p, f, Vec::new()));
    }
    // Discovery is repeated under the catalogue lock: a file added or removed meanwhile refuses
    // publication like a changed one.
    let rediscover = || discover(ctx, &acf, &sc.file);
    let o = match generations::open(&store, &sc.found, &sc.claims, &rediscover) {
        Ok(o) => o,
        Err(e) => return in_memory(&sc.found, &e),
    };
    let mut notes = o.notes;
    notes.push(format!(
        "opened in {}",
        o.timings
            .iter()
            .map(|(k, ms)| format!("{k} {ms} ms"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    match o.pinned {
        Some(p) => Ok(from(p, o.facts, notes)),
        // Unpublished (inputs moved while cutting): the current generation still answers,
        // and the answer says it is not the newest inputs.
        None => {
            notes.push(
                "these facts are the last published generation, not the inputs on disk now".into(),
            );
            let p = store.pin(None)?;
            let f = p.facts()?;
            Ok(from(p, f, notes))
        }
    }
}

fn int(a: &Args, name: &str) -> Option<usize> {
    a.get(name).and_then(|v| v.as_u64()).map(|n| n as usize)
}

fn filter(a: &Args) -> Result<Filter, String> {
    let lines = match text(a, "lines") {
        None => None,
        Some(l) => {
            let (x, y) = l.split_once('-').unwrap_or((l, l));
            let n = |s: &str| {
                s.trim()
                    .parse::<u32>()
                    .map_err(|_| format!("`lines` is `start-end`, not `{l}`"))
            };
            Some((n(x)?, n(y)?))
        }
    };
    if let Some(p) = text(a, "path").filter(|p| p.contains(['/', '\\'])) {
        return Err(Failure::new(
            "argument.invalid",
            format!("`path` is a qualified path, not `{p}`"),
        )
        .recovery("for a folder pass `file` ending in `/`; for a symbol pass `name`")
        .text());
    }
    Ok(Filter {
        path: text(a, "path").map(str::to_owned),
        name: text(a, "name").map(str::to_owned),
        file: text(a, "file").map(str::to_owned),
        lines,
        kind: text(a, "kind").map(str::to_owned),
        template: text(a, "template").map(str::to_owned),
        tag: text(a, "tag").map(str::to_owned),
        krate: text(a, "crate").map(str::to_owned),
        to: text(a, "to").map(str::to_owned),
        within: None,
        parts: a.get("parts").and_then(|v| v.as_bool()).unwrap_or(false),
    })
}

fn read(ctx: &Context, a: &Args, kind: Kind) -> Result<Value, String> {
    let mut f = filter(a)?;
    // Items' owners take the facts, which the cursor below picks: filled in once they're read.
    let items = Arc::new(OnceLock::new());
    let scope = crate::builtin::Scope::of(ctx, a)?.map(Arc::new);
    if let Some(s) = &scope {
        f.within = Some(within(Arc::clone(s), Arc::clone(&items)));
    }
    let cursor = text(a, "cursor").map(Cursor::parse).transpose()?;
    if let Some(c) = &cursor {
        if c.kind != kind.name() || c.filter != f.digest() {
            return Err(Failure::new(
                "cursor.mismatch",
                format!(
                    "the cursor belongs to another read ({} with filter {})",
                    c.kind, c.filter
                ),
            )
            .recovery("pass the same filters as the read that gave it")
            .text());
        }
    }
    let src = source(ctx, a, cursor.as_ref())?;
    let unscoped;
    let claims = match &scope {
        Some(s) => s.claims(),
        None => {
            unscoped = crate::builtin::claims(ctx);
            &unscoped
        }
    };
    let items = items.get_or_init(|| claims.item_owners(&src.facts));
    // The budget is the scan's: a cold open must not starve the read it serves. `notes` reports
    // the opening, which the catalogue's own limits bound.
    let budget = Budget {
        bytes: int(a, "bytes").map_or(Budget::default().bytes, |b| b.min(query::MAX_BYTES)),
        started: Some(std::time::Instant::now()),
        ..Budget::rows(int(a, "limit").unwrap_or(200))
    };
    let page = query::read(
        &src.facts,
        &src.catalogue,
        src.generation,
        &src.coverage,
        kind,
        &f,
        cursor.map_or(0, |c| c.offset),
        &budget,
    );
    let mut v = query::page_json(&page);
    v["notes"] = json!(src.notes);
    let hints = hints(kind, &f, &page);
    if !hints.is_empty() {
        v["hints"] = json!(hints);
    }
    if kind != Kind::Units {
        let home = ctx.workspace.primary().next().map(|r| r.id.as_str());
        let mut seen = std::collections::HashMap::new();
        for list in ["rows", "possible"] {
            if let Some(rows) = v[list].as_array_mut() {
                rows.iter_mut()
                    .for_each(|r| place(r, claims, items, home, &mut seen));
            }
        }
    }
    if kind == Kind::Entities && f.name.is_some() {
        let ask = next_questions(&v);
        if !ask.is_empty() {
            v["ask"] = json!(ask);
        }
    }
    Ok(v)
}

/// The innermost item at a file's line, if the facts know one.
pub fn item_at(ctx: &Context, file: &str, line: u32) -> Result<Option<Value>, String> {
    let mut a = Args::new();
    a.insert("file".into(), json!(file));
    a.insert("lines".into(), json!(format!("{line}-{line}")));
    let page = read(ctx, &a, Kind::Entities)?;
    let span = |r: &Value| {
        let n = |k: &str| r["span"][k].as_u64().unwrap_or(0);
        n("endLine").saturating_sub(n("startLine"))
    };
    let rows = page["rows"].as_array().cloned().unwrap_or_default();
    Ok(rows.into_iter().min_by_key(span))
}

/// A question an answer offers, as the exact call that answers it.
pub fn question(text: String, function: &str, args: Value) -> Value {
    json!({ "question": text, "function": function, "args": args })
}

/// What can be asked next about a name's matches: only what the database can answer for that
/// row, so a method's references are offered as name matches, reached through its owner.
fn next_questions(page: &Value) -> Vec<Value> {
    // The first by path, so the answer doesn't follow the order facts were last cut in.
    let row = (page["rows"].as_array().into_iter().flatten())
        .min_by_key(|r| r["path"].as_str().unwrap_or_default());
    let Some(row) = row else {
        return vec![];
    };
    let Some(path) = row["path"].as_str() else {
        return vec![];
    };
    let tail = path.rsplit("::").next().unwrap_or(path);
    let mut out = Vec::new();
    match row["owner"].as_str() {
        Some(owner) => out.push(question(
            format!("What refers to `{path}`, among what can reach {owner}?"),
            "patchwork:references",
            json!({ "name": tail, "reach": owner }),
        )),
        None => out.push(question(
            format!("What refers to `{path}`?"),
            "patchwork:references",
            json!({ "to": path }),
        )),
    }
    if let Some(file) = row["file"].as_str() {
        out.push(question(
            format!("What else is in `{file}`?"),
            "patchwork:entities",
            json!({ "file": file }),
        ));
    }
    if let Some(owner) = row["owner"].as_str() {
        out.push(question(
            format!("How does {owner} fit together?"),
            "architecture:context",
            json!({ "target": owner }),
        ));
    }
    out
}

/// A scope as a filter, remembering each file: a fact read asks once per row.
fn within(s: Arc<crate::builtin::Scope>, items: Arc<OnceLock<ItemOwners>>) -> query::Within {
    let label = s.label.clone();
    let seen = std::sync::Mutex::new(std::collections::HashMap::<String, bool>::new());
    query::Within {
        label,
        holds: Arc::new(move |file, item| {
            if let Some(o) = item.and_then(|i| items.get()?.get(i)) {
                return s.holds_any(o);
            }
            let Ok(mut seen) = seen.lock() else {
                return s.holds(file);
            };
            if let Some(v) = seen.get(file) {
                return *v;
            }
            let v = s.holds(file);
            seen.insert(file.to_owned(), v);
            v
        }),
    }
}

/// A row's root and owning System: its item's owner, else its file's (ADR 0037). A row with no
/// answer has neither. `seen` keeps each file's owners, since a page holds many rows of few files.
fn place(
    row: &mut Value,
    claims: &Claims,
    items: &ItemOwners,
    home: Option<&str>,
    seen: &mut std::collections::HashMap<String, Vec<String>>,
) {
    let file = row["file"].as_str().unwrap_or_default().to_owned();
    row["root"] = json!(match file.split_once(':') {
        Some((root, _)) => Some(root),
        None => home,
    });
    let item = row["path"].as_str().or(row["from"].as_str());
    let carved = item.and_then(|i| items.get(i)).map(<[String]>::to_vec);
    let owners = match carved {
        Some(o) => o,
        None => seen
            .entry(file)
            .or_insert_with_key(|f| owners_of(claims, f))
            .clone(),
    };
    match owners.as_slice() {
        [] => {}
        [one] => row["owner"] = json!(one),
        many => row["owners"] = json!(many),
    }
}

/// What to try next, when a read gave nothing or found what another one starts from.
fn hints(kind: Kind, f: &Filter, page: &query::Page) -> Vec<String> {
    let bare = |p: &Option<String>| {
        p.as_deref()
            .filter(|p| !p.contains("::"))
            .map(str::to_owned)
    };
    let mut out = Vec::new();
    if page.rows.is_empty() && page.next.is_some() {
        out.push("nothing yet, not nothing: read again with `cursor` set to `next`".to_owned());
    } else if page.rows.is_empty() {
        if let Some(p) = bare(&f.path) {
            out.push(format!(
                "`path` is a qualified prefix, as in `pw_core::acf`: patchwork:entities with `name={p}` finds it by name"
            ));
        }
        if let Some(t) = bare(&f.to) {
            out.push(format!(
                "`to` is a qualified path: patchwork:entities with `name={t}` gives it"
            ));
        }
    }
    if kind == Kind::Entities && f.name.is_some() && !page.rows.is_empty() {
        out.push(
            "pass a row's `path` as `to` on patchwork:references for what refers to it".to_owned(),
        );
    }
    out
}

/// The entities a bare or partly qualified name could be, each with its root and owner.
pub fn named(ctx: &Context, name: &str) -> Result<Vec<Value>, String> {
    let mut a = Args::new();
    a.insert("name".into(), json!(name));
    a.insert("limit".into(), json!(query::MAX_POSSIBLE));
    // A cold open can spend a page's budget before its scan starts: `next` picks up from there.
    let mut rows = Vec::new();
    for _ in 0..NAMED_PAGES {
        let page = read(ctx, &a, Kind::Entities)?;
        rows.extend(page["rows"].as_array().cloned().unwrap_or_default());
        match page["next"].as_str() {
            Some(next) if rows.len() < query::MAX_POSSIBLE => {
                a.insert("cursor".into(), json!(next));
            }
            _ => break,
        }
    }
    Ok(rows)
}

/// Pages [`named`] reads before answering with what it has.
const NAMED_PAGES: usize = 4;

/// A page, as a schema: what every fact read shares.
fn page_schema(rows: Value) -> Value {
    json!({
        "type": "object",
        "required": ["generation", "kind", "rows", "consumed", "coverage", "unknowns", "answer"],
        "properties": {
            "generation": { "type": "integer" },
            "kind": { "type": "string" },
            "rows": { "type": "array", "items": rows },
            "next": { "type": "string", "description": "The cursor for the next page." },
            "truncated": { "type": "string", "description": "Which bound stopped the read." },
            "consumed": { "type": "object" },
            "coverage": { "type": "object" },
            "unknowns": { "type": "array", "items": { "type": "string" } },
            "notes": { "type": "array", "items": { "type": "string" } },
            "hints": { "type": "array", "items": { "type": "string" } },
            "ask": { "type": "array", "items": { "type": "object" }, "description": "What to ask next, as exact calls." },
            "answer": { "enum": ["found", "ambiguous", "incomplete", "empty"] },
            "possible": { "type": "array", "items": { "type": "object" } },
            "possibleTotal": { "type": "integer" },
            "resolution": { "type": "object", "additionalProperties": { "type": "object" } },
        },
    })
}

/// A row that sits in a file: where, and whose.
fn located(extra: Value) -> Value {
    let mut s = json!({
        "type": "object",
        "required": ["file"],
        "properties": {
            "file": { "type": "string" },
            "root": { "type": ["string", "null"] },
            "owner": { "type": "string", "description": "The System owning the item, else its file." },
            "owners": { "type": "array", "items": { "type": "string" }, "description": "Several claim it equally." },
        },
    });
    if let (Some(p), Some(e)) = (s["properties"].as_object_mut(), extra.as_object()) {
        p.extend(e.clone());
    }
    s
}

fn read_params(extra: &[(&str, &str)]) -> Vec<Param> {
    let mut p = vec![acf_param()];
    for (n, d) in extra {
        p.push(Param::optional(n, ParamType::Text, d));
    }
    p.extend(crate::builtin::scope_params());
    p.push(Param::optional(
        "limit",
        ParamType::Int,
        "Most rows (default 200, at most 10000).",
    ));
    p.push(Param::optional(
        "bytes",
        ParamType::Int,
        "Most bytes of rows (default 1 MiB, at most 4 MiB).",
    ));
    p.push(Param::optional(
        "cursor",
        ParamType::Text,
        "A page's `next`: continues the same read in the same generation.",
    ));
    p
}

const PAGE: &str = "{ generation, kind, answer, hints?, possible?, possibleTotal?, resolution?, rows, next?, truncated?, consumed: { rows, bytes, scanned, ms }, coverage, unknowns, notes }";

pub fn register(r: &mut Registrar) -> Result<(), String> {
    r.function(
        decl(
            "patchwork:facts",
            "The code facts' current generation: its number, inputs (pack, tools, roots, claims), coverage and segments. Opens the catalogue first, re-cutting only what changed.",
            vec![acf_param()],
            "{ generation, base, published, pack, tools, roots, claims, coverage, segments, resolutions, counts, notes }",
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let src = source(ctx, a, None)?;
            let counts = json!({ "entities": src.facts.entities.len(), "references": src.facts.references.len(), "referencesByKind": query::resolution(&src.facts), "units": src.facts.units.len() });
            let Some(m) = &src.manifest else {
                return Ok(json!({
                    "catalogue": src.catalogue, "generation": 0, "coverage": src.coverage,
                    "counts": counts, "notes": src.notes,
                }));
            };
            Ok(json!({
                "catalogue": src.catalogue, "generation": m.generation, "base": m.base, "published": m.published,
                "pack": m.inputs.pack, "tools": m.inputs.tools, "config": m.inputs.config,
                "analysis": m.analysis, "resolution": m.resolution,
                "roots": m.inputs.roots.iter().map(|r| json!({ "prefix": r.prefix, "root": r.root, "files": r.files.len() })).collect::<Vec<_>>(),
                "claims": m.claims.iter().map(|c| json!({ "path": c.path, "sha256": c.sha256, "bytes": c.bytes })).collect::<Vec<_>>(),
                "coverage": m.coverage,
                "segments": m.segments.len(),
                "resolutions": m.resolutions.iter().map(|r| json!({ "acf": r.acf, "sha256": r.sha256, "bytes": r.bytes })).collect::<Vec<_>>(),
                "counts": counts,
                "notes": src.notes,
            }))
        }),
    )?;
    r.function(
        decl(
            "patchwork:templates",
            "What the code facts are, by template: each one's label, base, tags and count, the templates not registered, and any entity with none. `unresolved` and `unclassified` empty means everything found is classified.",
            vec![acf_param()],
            "{ generation, entities, templates: List<{ template, label, base, tags, count }>, unresolved: List<{ template, count }>, unclassified }",
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let src = source(ctx, a, None)?;
            let reg = &ctx.plugins.registry;
            let mut facts = src.facts;
            facts.resolve_templates(reg);
            let unclassified = facts.entities.iter().filter(|e| e.template.is_empty()).count();
            let templates: Vec<Value> = facts
                .templates()
                .into_iter()
                .filter_map(|(t, count)| {
                    let r = reg.template(&t)?;
                    Some(json!({ "template": t, "label": r.decl.label, "base": r.decl.base, "tags": r.decl.tags, "count": count }))
                })
                .collect();
            let unresolved: Vec<Value> = facts
                .unresolved_templates()
                .into_iter()
                .map(|(t, count)| json!({ "template": t, "count": count }))
                .collect();
            Ok(json!({
                "generation": src.generation, "entities": facts.entities.len(),
                "templates": templates, "unresolved": unresolved, "unclassified": unclassified,
            }))
        }),
    )?;
    r.function(
        decl(
            "patchwork:entities",
            "Code items (functions, types, modules…) of one fact generation, filtered and paged within a budget.",
            read_params(&[
                ("name", "A bare name (`planned`) or the end of a path (`Registry::planned`): start here when you don't know the full path."),
                ("path", "Qualified path prefix (`pw_core::acf`)."),
                ("file", "Exact file, or a folder ending in `/` (qualified: `plugins:…` for another root)."),
                ("lines", "Line range in `file`, `start-end`: items overlapping it."),
                ("template", "What the item is, a registered template (`rust.struct`)."),
                ("tag", "A tag of its template (`code.callable`)."),
                ("crate", "Crate name."),
            ])
            .into_iter()
            .chain([Param::optional(
                "parts",
                ParamType::Bool,
                "The structure under items too (fields, variants, parameters, closures), which a list of items leaves out.",
            )])
            .collect(),
            PAGE,
        )
        .with_output(page_schema(located(json!({
            "path": { "type": "string", "description": "The identity: pass it as `to` or `path`." },
            "name": { "type": "string" },
            "kind": { "type": "string" },
        })))),
        Box::new(|ctx: &Context, a: &Args| read(ctx, a, Kind::Entities)),
    )?;
    r.function(
        decl(
            "patchwork:references",
            "References (calls, uses, type and macro mentions) of one fact generation, filtered and paged within a budget.",
            read_params(&[
                ("path", "The calling item's qualified path prefix."),
                ("file", "Exact file, or a folder ending in `/`."),
                ("lines", "Line range in `file`, `start-end`."),
                ("kind", "Reference kind (`call`, `use`, …)."),
                ("to", "Resolved target's qualified path prefix."),
                ("name", "A target's name (`planned`, `Registry::planned`), when its path isn't known or the reference can't resolve: resolved ones are `rows`, unresolved spellings of it are `possible`."),
            ]),
            PAGE,
        )
        .with_output(page_schema(located(json!({
            "line": { "type": "integer" },
            "from": { "type": "string", "description": "The calling item." },
            "kind": { "type": "string" },
            "text": { "type": "string" },
            "resolved": { "type": "string" },
        })))),
        Box::new(|ctx: &Context, a: &Args| read(ctx, a, Kind::References)),
    )?;
    r.function(
        decl(
            "patchwork:units",
            "Build units (packages, targets, declared dependencies) of one fact generation.",
            read_params(&[("path", "Package name."), ("file", "Its manifest file.")]),
            PAGE,
        ),
        Box::new(|ctx: &Context, a: &Args| read(ctx, a, Kind::Units)),
    )?;
    Ok(())
}

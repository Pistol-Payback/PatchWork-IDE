//! Influence edits in the host (ADR 0022): who is calling, how a person's ACF edit splits into
//! what lands directly and what becomes a proposal, the code-mapping report an ACF Apply must be
//! confirmed against, and the `influence:*` registered functions over `pw_store::influence`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::RwLock;

use pw_core::acf::{Block, ConceptFile};
use pw_core::registry::{EditMode, Registry};
use pw_store::changes::Actor;
use pw_store::influence::{self as inf, Anchor, Consideration, Proposal};
use pw_store::mount::{Edit, View};
use serde_json::{json, Value};

use crate::acf::sessions;
use crate::{list, text, Args, Context, Effects, FunctionDecl, Param, ParamType, Registrar};

static CALLER: RwLock<Option<String>> = RwLock::new(None);

/// Who this process acts for: `user:<name>`, a model id, or `script:<id>`. Declared, not
/// verified (ADR 0022 open question 5): set by the desktop for itself and its jobs, else
/// `PW_CALLER`; a process that declares nothing is `unknown`, never taken for a person, so
/// tests and agents are never turned into proposals by surprise.
pub fn caller() -> String {
    if let Some(c) = CALLER.read().ok().and_then(|c| c.clone()) {
        return c;
    }
    std::env::var("PW_CALLER")
        .ok()
        .filter(|c| !c.trim().is_empty())
        .unwrap_or_else(|| "unknown".to_owned())
}

pub fn set_caller(c: &str) {
    if let Ok(mut w) = CALLER.write() {
        *w = Some(c.to_owned());
    }
}

thread_local! {
    static DIRECT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether an ACF edit of `path` now is a person's with influence editing on (D1): then it
/// splits into a direct part and a proposal. Never for the edits ACF itself, nor inside the
/// direct part's own write.
pub fn takes_influence(ctx: &Context, path: &Path) -> bool {
    !DIRECT.with(std::cell::Cell::get)
        && is_person(&caller())
        && ctx.workspace.edits.as_deref().is_some_and(Path::is_file)
        && !ctx.workspace.is_edits_acf(path)
        && pw_store::prefs::load().influence_edits
}

/// A person's ACF edit: the direct part (D12) written at once, the rest recorded as one `acf`
/// proposal made against the bytes after the direct part.
pub fn person_edit(
    ctx: &Context,
    file: &str,
    base: Option<&str>,
    actor_: Actor,
    note: Option<&str>,
    e: Edit,
    considered: &[Consideration],
) -> Result<Value, String> {
    let path = ctx.path(file);
    let before = sessions().read(&path)?.acf;
    let mut after = before.clone();
    match &e {
        Edit::Upsert { blocks, roots } => {
            for b in blocks {
                match after.blocks.iter_mut().find(|x| x.id == b.id) {
                    Some(x) => *x = b.clone(),
                    None => after.blocks.push(b.clone()),
                }
            }
            for r in roots {
                if !after.roots.contains(r) {
                    after.roots.push(r.clone());
                }
            }
        }
        Edit::Remove { keys } => after.blocks.retain(|b| !keys.contains(&b.id)),
    }
    let s = split(&ctx.plugins.registry, &before, &after);
    let mut out = json!({ "file": path });
    DIRECT.with(|d| d.set(true));
    let direct = (|| -> Result<(), String> {
        if !s.direct_upserts.is_empty() {
            out["direct"] = crate::acf::edit(
                ctx,
                file,
                base,
                actor_.clone(),
                note,
                Edit::Upsert {
                    blocks: s.direct_upserts.clone(),
                    roots: vec![],
                },
                considered,
            )?;
        }
        if !s.direct_removes.is_empty() {
            out["direct"] = crate::acf::edit(
                ctx,
                file,
                None,
                actor_.clone(),
                note,
                Edit::Remove {
                    keys: s.direct_removes.clone(),
                },
                considered,
            )?;
        }
        Ok(())
    })();
    DIRECT.with(|d| d.set(false));
    direct?;
    if s.influence_upserts.is_empty() && s.influence_removes.is_empty() {
        return Ok(out);
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let keys: Vec<String> = s
        .influence_upserts
        .iter()
        .map(|b| b.id.clone())
        .chain(s.influence_removes.iter().cloned())
        .collect();
    let anchor = Anchor::acf(&ctx.workspace.acf_identity(&path), &bytes, keys);
    let change = json!({ "upserts": s.influence_upserts, "removes": s.influence_removes });
    let (id, revision) = inf::propose(
        sessions(),
        ctx.workspace,
        Actor::User,
        &caller(),
        "acf",
        anchor,
        change,
        vec![],
        None,
    )?;
    out["proposal"] = json!({ "id": id, "revision": revision, "note": "held as an influence proposal: apply it (influence:apply) to write it" });
    Ok(out)
}

/// Whether `caller` is a person (influence editing applies to people's saves, D1).
pub fn is_person(caller: &str) -> bool {
    caller.starts_with("user:")
}

/// A person's change of `before` into `after`, split by the types' `edit` declarations (D12):
/// blocks of a direct type (created, changed or removed), and changes only to a block's direct
/// links, land directly; everything else is an influence. The direct part comes first; the
/// proposal is made against the bytes after it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Split {
    pub direct_upserts: Vec<Block>,
    pub direct_removes: Vec<String>,
    pub influence_upserts: Vec<Block>,
    pub influence_removes: Vec<String>,
}

pub fn split(reg: &Registry, before: &ConceptFile, after: &ConceptFile) -> Split {
    let old: BTreeMap<&str, &Block> = before.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let new: BTreeMap<&str, &Block> = after.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let mut s = Split::default();
    for (id, b) in &new {
        let direct = match old.get(id) {
            Some(o) if *o == *b => continue,
            Some(o) => {
                reg.edit_mode(&b.ty) == EditMode::Direct
                    || (o.ty == b.ty
                        && o.name == b.name
                        && o.fields == b.fields
                        && o.links.keys().chain(b.links.keys()).all(|l| {
                            o.links.get(l) == b.links.get(l)
                                || reg.link_edit_mode(&b.ty, l) == EditMode::Direct
                        }))
            }
            None => reg.edit_mode(&b.ty) == EditMode::Direct,
        };
        if direct {
            s.direct_upserts.push((*b).clone());
        } else {
            s.influence_upserts.push((*b).clone());
        }
    }
    for (id, b) in &old {
        if !new.contains_key(id) {
            if reg.edit_mode(&b.ty) == EditMode::Direct {
                s.direct_removes.push((*id).to_owned());
            } else {
                s.influence_removes.push((*id).to_owned());
            }
        }
    }
    s
}

/// The code-mapping problems `candidate` would introduce over `current` (D4), and the digest a
/// confirmation must name: bound to the candidate, the registry, the facts' generation and the
/// warnings.
pub fn mapping_report(
    ctx: &Context,
    acf_path: &Path,
    current: &ConceptFile,
    candidate: &ConceptFile,
) -> Value {
    let reg = &ctx.plugins.registry;
    let claimed = pw_store::search::claimed_roots(candidate, reg);
    let (files, truncated, _) = pw_store::search::code_files_for(
        ctx.workspace,
        acf_path,
        &claimed,
        pw_store::search::MAX_FILES_PER_ROOT,
    );
    let files: Vec<pw_isolate::code::SourceFile> = files
        .into_iter()
        .map(|f| pw_isolate::code::SourceFile {
            rel: f.rel,
            abs: f.abs,
        })
        .collect();
    let (facts, generation, mut unknowns) = match crate::facts::facts_for(ctx, acf_path) {
        Ok((f, g)) => (Some(f), g, Vec::new()),
        Err(e) => (
            None,
            0,
            vec![format!(
                "no code facts ({e}): only file membership was checked"
            )],
        ),
    };
    let m0 = pw_isolate::code::membership(
        current,
        reg,
        &files,
        truncated,
        facts.as_ref(),
        &Default::default(),
    );
    let m1 = pw_isolate::code::membership(
        candidate,
        reg,
        &files,
        truncated,
        facts.as_ref(),
        &m0.bindings,
    );
    let mut warnings: Vec<String> = Vec::new();
    let before: BTreeSet<&String> = m0.unowned.iter().collect();
    for f in m1.unowned.iter().filter(|f| !before.contains(f)).take(200) {
        warnings.push(format!("no System would own `{f}`"));
    }
    let undeclared = |m: &pw_isolate::code::Membership| -> BTreeSet<(String, String)> {
        m.crossings
            .iter()
            .filter(|c| c.declared_by.is_empty())
            .map(|c| (c.consumer.clone(), c.provider.clone()))
            .collect()
    };
    let u0 = undeclared(&m0);
    for (c, p) in undeclared(&m1).difference(&u0).take(200) {
        warnings.push(format!(
            "`{c}` would depend on `{p}` with no Stitch declaring it"
        ));
    }
    let unresolved = |m: &pw_isolate::code::Membership| -> BTreeSet<(String, String)> {
        m.symbols
            .iter()
            .filter(|s| {
                !matches!(
                    s.status,
                    pw_isolate::code::SymbolStatus::Resolved { .. }
                        | pw_isolate::code::SymbolStatus::Planned
                )
            })
            .map(|s| (s.block.clone(), s.symbol.clone()))
            .collect()
    };
    let s0 = unresolved(&m0);
    for (b, sym) in unresolved(&m1).difference(&s0).take(200) {
        warnings.push(format!("`{b}`'s symbol `{sym}` would not resolve"));
    }
    let g0: BTreeSet<&(String, String)> = m0.empty_globs.iter().collect();
    for (b, g) in m1.empty_globs.iter().filter(|g| !g0.contains(g)).take(200) {
        warnings.push(format!("`{b}`'s glob `{g}` would match nothing"));
    }
    for l in m1.lost.iter().take(200) {
        warnings.push(format!(
            "`{}` would lose its binding ({}; candidates {:?})",
            l.key, l.verdict, l.candidates
        ));
    }
    if truncated {
        unknowns.push("the file list was cut at its bound: problems beyond it are not seen".into());
    }
    let packs: Vec<String> = ctx
        .plugins
        .pack_identities()
        .iter()
        .map(|(k, v)| format!("{k}={}", v.version))
        .collect();
    let digest = inf::digest(
        json!({ "candidate": candidate, "packs": packs, "generation": generation, "warnings": warnings, "unknowns": unknowns })
            .to_string()
            .as_bytes(),
    );
    json!({ "warnings": warnings, "unknowns": unknowns, "generation": generation, "digest": digest })
}

fn state_json(p: &Proposal, ws: &pw_store::workspace::Workspace) -> Value {
    let st = p.state();
    let r = p.current();
    let assessment = if r.kind == "code" || r.kind == "pseudo" {
        inf::resolve(ws, &r.anchor.file)
            .ok()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|t| serde_json::to_value(inf::assess(&r.anchor, &t)).unwrap_or(Value::Null))
            .unwrap_or(json!({ "state": "unavailable" }))
    } else {
        Value::Null
    };
    json!({
        "id": p.id, "author": p.author, "created": p.created, "kind": r.kind, "file": r.anchor.file,
        "revision": r.digest, "revisions": p.revisions.len(), "lifecycle": st.lifecycle,
        "discussion": st.discussion, "conflicts": st.conflicts, "assessment": assessment,
        "about": p.about, "realizes": p.realizes, "events": p.events.len(),
    })
}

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
        highlights: vec![],
    }
}

fn find<'a>(all: &'a [Proposal], id: &str) -> Result<&'a Proposal, String> {
    all.iter()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("no proposal `{id}`"))
}

fn actor(f: &str) -> Actor {
    if is_person(&caller()) {
        Actor::User
    } else {
        Actor::Call(f.to_owned())
    }
}

/// The events of `all` not at or before `heads` (an event cursor), and whether some head is
/// unknown (a gap: the cursor's events were rewritten or are on another branch).
fn since(all: &[Proposal], heads: &[String]) -> (Vec<Value>, bool) {
    let known: BTreeSet<&str> = all
        .iter()
        .flat_map(|p| p.events.iter().map(|e| e.id.as_str()))
        .collect();
    let gap = heads.iter().any(|h| !known.contains(h.as_str()));
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for p in all {
        let by: BTreeMap<&str, &inf::Event> = p.events.iter().map(|e| (e.id.as_str(), e)).collect();
        let mut stack: Vec<&str> = heads
            .iter()
            .map(String::as_str)
            .filter(|h| by.contains_key(h))
            .collect();
        while let Some(e) = stack.pop() {
            if seen.insert(e.to_owned()) {
                if let Some(ev) = by.get(e) {
                    stack.extend(ev.parents.iter().map(String::as_str));
                }
            }
        }
    }
    let events = all
        .iter()
        .flat_map(|p| p.events.iter().map(move |e| (p, e)))
        .filter(|(_, e)| gap || !seen.contains(&e.id))
        .take(10_000)
        .map(|(p, e)| json!({ "proposal": p.id, "event": e }))
        .collect();
    (events, gap)
}

pub fn register(r: &mut Registrar) -> Result<(), String> {
    r.function(
        decl(
            "influence:list",
            "Pending and decided influence proposals (ADR 0022): the person's edits held for the AI. Each with its state (lifecycle, discussion, conflicts) and its anchor's assessment against the file now. `since` (an event cursor: the `heads` of an earlier answer) also returns the events made after it, with `gap` when the cursor is unknown.",
            vec![
                Param::optional("lifecycle", ParamType::Text, "pending, applied, rejected or superseded."),
                Param::optional("file", ParamType::Text, "A file's Work Space identity (`root:path`)."),
                Param::optional("author", ParamType::Text, "Who proposed it."),
                Param::optional("since", ParamType::List, "An event cursor: the `heads` an earlier list returned."),
                Param::optional("limit", ParamType::Int, "Most proposals (default 200, at most 10000)."),
            ],
            "{ proposals, events?, gap?, heads, truncated }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let all = inf::proposals(sessions(), ctx.workspace)?;
            let limit = a.get("limit").and_then(Value::as_u64).map_or(200, |n| n.clamp(1, 10_000) as usize);
            let rows: Vec<Value> = all
                .iter()
                .filter(|p| text(a, "lifecycle").is_none_or(|l| p.state().lifecycle == l))
                .filter(|p| text(a, "file").is_none_or(|f| p.current().anchor.file == f))
                .filter(|p| text(a, "author").is_none_or(|w| p.author == w))
                .map(|p| state_json(p, ctx.workspace))
                .collect();
            let truncated = rows.len() > limit;
            let heads: Vec<String> = all.iter().flat_map(Proposal::heads).collect();
            let mut v = json!({ "proposals": rows.into_iter().take(limit).collect::<Vec<_>>(), "heads": heads, "truncated": truncated });
            if a.contains_key("since") {
                let (events, gap) = since(&all, &list(a, "since"));
                v["events"] = json!(events);
                v["gap"] = json!(gap);
            }
            Ok(v)
        }),
    )?;
    r.function(
        decl(
            "influence:get",
            "One proposal: its revisions (each immutable: kind, anchor, change), its events (comments and decisions with their causal parents), its derived state and its anchor's assessment.",
            vec![Param::required("id", ParamType::Text, "The proposal.")],
            "{ proposal, state }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let all = inf::proposals(sessions(), ctx.workspace)?;
            let p = find(&all, text(a, "id").unwrap_or_default())?;
            Ok(json!({ "proposal": p, "state": state_json(p, ctx.workspace) }))
        }),
    )?;
    r.function(
        decl(
            "influence:check",
            "What applying a proposal's current revision would do, computed in memory: for code, where its anchor stands and the text after it; for an ACF, its validity and the code-mapping problems it would introduce (D4), with the `digest` a confirmation must name.",
            vec![Param::required("id", ParamType::Text, "The proposal.")],
            "{ assessment?, preview?, valid?, problems?, mapping? }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let all = inf::proposals(sessions(), ctx.workspace)?;
            let p = find(&all, text(a, "id").unwrap_or_default())?;
            let r = p.current();
            let target = inf::resolve(ctx.workspace, &r.anchor.file)?;
            if r.kind == "acf" {
                let (current, candidate) = acf_candidate(&target, &r.change)?;
                let problems = candidate.validate(&ctx.plugins.registry);
                let mapping = mapping_report(ctx, &target, &current, &candidate);
                return Ok(json!({ "valid": problems.is_empty(), "problems": problems, "mapping": mapping }));
            }
            let text_now = std::fs::read_to_string(&target).map_err(|e| format!("{}: {e}", target.display()))?;
            let a = inf::assess(&r.anchor, &text_now);
            let preview = a.located().map(|(s, e)| {
                let new = r.change["text"].as_str().unwrap_or("");
                json!({ "start": s, "end": e, "before": &text_now[s..e], "after": new })
            });
            Ok(json!({ "assessment": a, "preview": preview }))
        }),
    )?;
    r.function(
        decl(
            "influence:propose",
            "Make a proposal: a code edit (`file`, the span `start`-`end` in bytes or `lines` `a-b`, the replacement `text`; `kind` pseudo for pseudo-code) or an ACF edit (`blocks`, JSON upserts, and `removes`). The real file is not touched. The author is this process's caller.",
            vec![
                Param::required("file", ParamType::Path, "The file, relative to the caller's folder."),
                Param::optional("kind", ParamType::Text, "code (default for other files), pseudo, or acf (default for .acf)."),
                Param::optional("start", ParamType::Int, "Code: the span's first byte."),
                Param::optional("end", ParamType::Int, "Code: the byte after the span."),
                Param::optional("lines", ParamType::Text, "Code: the span as whole lines `a-b` (1-based, inclusive)."),
                Param::optional("text", ParamType::Text, "Code: the replacement."),
                Param::optional("blocks", ParamType::Text, "ACF: JSON block or array to create or replace."),
                Param::optional("removes", ParamType::List, "ACF: keys to remove."),
                Param::optional("about", ParamType::List, "Blocks it concerns."),
                Param::optional("realizes", ParamType::Text, "The pseudo-code proposal this code realizes."),
                Param::optional("revise", ParamType::Text, "A pending proposal of yours this is a new revision of."),
            ],
            "{ id, revision }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, a: &Args| propose(ctx, a)),
    )?;
    for (name, kind, about) in [
        ("influence:comment", "comment", "Comment on a proposal's current revision (the AI's answer or question, or the person's); discussion becomes `answered`."),
        ("influence:decide", "", "Record a decision on a proposal's current revision: `decision` accept or decline, with a reason (`text`). A declined proposal is kept, never dropped."),
        ("influence:reject", "reject", "The person rejects a proposal: it will not be applied."),
    ] {
        let k = kind.to_owned();
        r.function(
            decl(
                name,
                about,
                {
                    let mut p = vec![Param::required("id", ParamType::Text, "The proposal.")];
                    if k.is_empty() {
                        p.push(Param::required("decision", ParamType::Text, "accept or decline."));
                    }
                    p.push(Param::optional("text", ParamType::Text, "The comment or the reason (at most 4 KiB)."));
                    p
                },
                "{ event, state }",
                Effects::Write,
            ),
            Box::new(move |ctx: &Context, a: &Args| {
                let kind = if k.is_empty() {
                    match text(a, "decision") {
                        Some(d @ ("accept" | "decline")) => d.to_owned(),
                        _ => return Err("`decision` is accept or decline".into()),
                    }
                } else {
                    k.clone()
                };
                let id = text(a, "id").unwrap_or_default();
                let fname = format!("influence:{kind}");
                let event = inf::record(sessions(), ctx.workspace, actor(&fname), id, &kind, &caller(), text(a, "text"), None)?;
                let all = inf::proposals(sessions(), ctx.workspace)?;
                Ok(json!({ "event": event, "state": state_json(find(&all, id)?, ctx.workspace) }))
            }),
        )?;
    }
    r.function(
        decl(
            "influence:apply",
            "Apply a proposal's current revision to the real document, as a durable operation (prepared, written, recorded). `revision` must be the one reviewed. For an ACF proposal, code-mapping warnings need `confirm` set to the `mapping.digest` influence:check returned. Other pending proposals the write touches need `considered`.",
            vec![
                Param::required("id", ParamType::Text, "The proposal."),
                Param::required("revision", ParamType::Text, "Its current revision's digest, as reviewed."),
                Param::optional("confirm", ParamType::Text, "The mapping report's digest, for an ACF proposal with warnings."),
                crate::acf::considered_param(),
            ],
            "{ operation, target, before, after, event, pendingRecord? }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, a: &Args| apply(ctx, a)),
    )?;
    r.function(
        decl(
            "influence:recover",
            "Finish or classify every interrupted Apply: committed (the target holds the applied bytes: its event is recorded now), not committed (abandoned) or diverged (neither: reported).",
            vec![],
            "{ recovered: List<{ operation, outcome }> }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, _a: &Args| {
            let r = inf::recover(sessions(), ctx.workspace, actor("influence:recover"))?;
            Ok(json!({ "recovered": r }))
        }),
    )?;
    Ok(())
}

fn lines_span(text: &str, spec: &str) -> Result<(usize, usize), String> {
    let (a, b) = spec.split_once('-').unwrap_or((spec, spec));
    let n = |s: &str| {
        s.trim()
            .parse::<usize>()
            .map_err(|_| format!("`lines` is `a-b`, not `{spec}`"))
    };
    let (a, b) = (n(a)?, n(b)?);
    if a == 0 || b < a {
        return Err(format!("`lines` {spec}: 1-based, start before end"));
    }
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let start = *starts
        .get(a - 1)
        .ok_or_else(|| format!("line {a} is past the end"))?;
    let end = starts.get(b).copied().unwrap_or(text.len());
    Ok((start, end))
}

fn propose(ctx: &Context, a: &Args) -> Result<Value, String> {
    let path = ctx.path(text(a, "file").unwrap_or_default());
    let ws = ctx.workspace;
    if ws.is_edits_acf(&path) {
        return Err("the edits ACF takes no proposals about itself".into());
    }
    let fid = ws.acf_identity(&path);
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let is_acf = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("acf"));
    let kind = text(a, "kind").map(str::to_owned).unwrap_or_else(|| {
        if is_acf {
            "acf".into()
        } else {
            "code".into()
        }
    });
    let author = caller();
    let (anchor, change) = if kind == "acf" {
        let upserts: Vec<Block> = match text(a, "blocks") {
            None => Vec::new(),
            Some(t) => {
                match serde_json::from_str::<Value>(t).map_err(|e| format!("blocks: {e}"))? {
                    Value::Array(v) => v
                        .into_iter()
                        .map(serde_json::from_value)
                        .collect::<Result<_, _>>()
                        .map_err(|e| format!("blocks: {e}"))?,
                    v => vec![serde_json::from_value(v).map_err(|e| format!("blocks: {e}"))?],
                }
            }
        };
        let removes = list(a, "removes");
        let keys: Vec<String> = upserts
            .iter()
            .map(|b| b.id.clone())
            .chain(removes.iter().cloned())
            .collect();
        (
            Anchor::acf(&fid, &bytes, keys),
            json!({ "upserts": upserts, "removes": removes }),
        )
    } else {
        let text_now = String::from_utf8(bytes)
            .map_err(|_| format!("{} is not UTF-8 text", path.display()))?;
        let (s, e) = match (
            a.get("start").and_then(Value::as_u64),
            a.get("end").and_then(Value::as_u64),
            text(a, "lines"),
        ) {
            (Some(s), Some(e), _) => (s as usize, e as usize),
            (_, _, Some(l)) => lines_span(&text_now, l)?,
            _ => {
                return Err("a code proposal names its span: `start` and `end`, or `lines`".into())
            }
        };
        let replacement = text(a, "text").ok_or("a code proposal needs its replacement `text`")?;
        (
            Anchor::code(&fid, &text_now, s, e)?,
            json!({ "text": replacement }),
        )
    };
    if let Some(prev) = text(a, "revise") {
        let rev = inf::revise(
            sessions(),
            ws,
            actor("influence:propose"),
            prev,
            &author,
            anchor,
            change,
        )?;
        return Ok(json!({ "id": prev, "revision": rev }));
    }
    let (id, rev) = inf::propose(
        sessions(),
        ws,
        actor("influence:propose"),
        &author,
        &kind,
        anchor,
        change,
        list(a, "about"),
        text(a, "realizes").map(str::to_owned),
    )?;
    Ok(json!({ "id": id, "revision": rev }))
}

/// The ACF at `target` now, and with an `acf` change applied.
fn acf_candidate(target: &Path, change: &Value) -> Result<(ConceptFile, ConceptFile), String> {
    let current = View::open(target)?.acf;
    let mut candidate = current.clone();
    let upserts: Vec<Block> = serde_json::from_value(change["upserts"].clone()).unwrap_or_default();
    let removes: Vec<String> =
        serde_json::from_value(change["removes"].clone()).unwrap_or_default();
    for b in upserts {
        match candidate.blocks.iter_mut().find(|x| x.id == b.id) {
            Some(x) => *x = b,
            None => candidate.blocks.push(b),
        }
    }
    candidate.blocks.retain(|b| !removes.contains(&b.id));
    candidate.roots.retain(|r| !removes.contains(r));
    Ok((current, candidate))
}

fn apply(ctx: &Context, a: &Args) -> Result<Value, String> {
    let ws = ctx.workspace;
    let who = caller();
    if !is_person(&who) && std::env::var("PW_INFLUENCE_DELEGATE").as_deref() != Ok("1") {
        return Err(format!(
            "Apply needs a person's approval (D11 authority): {who} is not a person; a delegated agent runs with PW_INFLUENCE_DELEGATE=1"
        ));
    }
    let id = text(a, "id").unwrap_or_default();
    let revision = text(a, "revision").unwrap_or_default();
    let considered = crate::acf::considered(a)?;
    let all = inf::proposals(sessions(), ws)?;
    let p = find(&all, id)?;
    if p.current().kind != "acf" {
        let r = inf::apply_code(
            sessions(),
            ws,
            actor("influence:apply"),
            id,
            revision,
            &who,
            &considered,
        )?;
        let _ = inf::log_save(
            ws,
            &inf::SaveEntry {
                path: p.current().anchor.file.clone(),
                before: r.before.clone(),
                after: r.after.clone(),
                actor: who.clone(),
                channel: "apply".into(),
                at: inf::utc(pw_store::changes::now_ms()),
            },
        );
        return serde_json::to_value(r).map_err(|e| e.to_string());
    }
    let st = p.state();
    if !st.conflicts.is_empty() {
        return Err(format!(
            "`{id}` has conflicting decisions: {}",
            st.conflicts.join("; ")
        ));
    }
    if st.lifecycle != "pending" {
        return Err(format!("`{id}` is {}: nothing to apply", st.lifecycle));
    }
    let r = p.current();
    if r.digest != revision {
        return Err(format!(
            "`{id}`'s current revision is {}, not {revision}: review it again",
            r.digest
        ));
    }
    let target = inf::resolve(ws, &r.anchor.file)?;
    let before = std::fs::read(&target).map_err(|e| format!("{}: {e}", target.display()))?;
    if inf::digest(&before) != r.anchor.base {
        return Err(format!(
            "{} changed since `{id}` was made: rebase the proposal (a new revision) before applying",
            target.display()
        ));
    }
    let (current, candidate) = acf_candidate(&target, &r.change)?;
    let mapping = mapping_report(ctx, &target, &current, &candidate);
    let warned = mapping["warnings"]
        .as_array()
        .is_some_and(|w| !w.is_empty());
    if warned && text(a, "confirm") != mapping["digest"].as_str() {
        return Err(format!(
            "applying `{id}` would break the code mapping: confirm with the report's digest {} (warnings: {})",
            mapping["digest"].as_str().unwrap_or(""),
            mapping["warnings"]
        ));
    }
    let mut considered = considered;
    considered.push(Consideration {
        proposal: id.to_owned(),
        revision: revision.to_owned(),
        decision: "apply".into(),
    });
    // The file's own encoding decides its bytes: recovery recognizes the applied state by the
    // document's content (`semantic`), not by bytes predicted here.
    let semantic = inf::digest(
        serde_json::to_string(&candidate)
            .map_err(|e| e.to_string())?
            .as_bytes(),
    );
    let op = inf::prepare(
        ws,
        id,
        revision,
        &target,
        &inf::digest(&before),
        "",
        Some(semantic),
        &who,
    )?;
    let upserts: Vec<Block> =
        serde_json::from_value(r.change["upserts"].clone()).unwrap_or_default();
    let removes: Vec<String> =
        serde_json::from_value(r.change["removes"].clone()).unwrap_or_default();
    let file = target.to_string_lossy().into_owned();
    // Apply writes the real document: never through the person branch again.
    DIRECT.with(|d| d.set(true));
    let wrote = (|| -> Result<(), String> {
        if !upserts.is_empty() {
            crate::acf::edit(
                ctx,
                &file,
                None,
                actor("influence:apply"),
                Some(&format!("apply {id}")),
                Edit::Upsert {
                    blocks: upserts,
                    roots: vec![],
                },
                &considered,
            )?;
        }
        if !removes.is_empty() {
            crate::acf::edit(
                ctx,
                &file,
                None,
                actor("influence:apply"),
                Some(&format!("apply {id}")),
                Edit::Remove { keys: removes },
                &considered,
            )?;
        }
        Ok(())
    })();
    DIRECT.with(|d| d.set(false));
    wrote?;
    let written = std::fs::read(&target).unwrap_or_default();
    let op = inf::Operation {
        after: inf::digest(&written),
        ..op
    };
    let (event, pending) = inf::complete(sessions(), ws, actor("influence:apply"), &op);
    let _ = inf::log_save(
        ws,
        &inf::SaveEntry {
            path: r.anchor.file.clone(),
            before: op.before.clone(),
            after: op.after.clone(),
            actor: who,
            channel: "apply".into(),
            at: inf::utc(pw_store::changes::now_ms()),
        },
    );
    Ok(
        json!({ "operation": op.id, "target": target, "before": op.before, "after": op.after, "event": event, "pendingRecord": pending, "mapping": mapping }),
    )
}

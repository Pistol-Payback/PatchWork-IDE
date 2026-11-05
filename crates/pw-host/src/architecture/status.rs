//! Where Systems stand against their specs, and everything a window needs about one System. Both
//! keep what they can say apart: a section unchanged since review, a selector that resolves and a
//! requirement met are three different claims, and none implies another.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use pw_core::acf::{Block, ConceptFile};
use pw_core::registry::Registry;
use pw_store::influence as inf;
use serde_json::{json, Value};

use crate::docs;
use crate::{text, Args, Context, Effects, FunctionDecl, Param, ParamType, Registrar};

const SPEC: &str = "architecture.spec";
const TODO: &str = "architecture.todo";
const ASSESSMENT: &str = "architecture.assessment";
const SYSTEM: &str = "architecture.system";
const GROUP: &str = "architecture.group";
const ENDPOINT: &str = "architecture.endpoint";

/// Blocks reported at most.
const MAX_ROWS: usize = 1000;
/// Items listed per kind on one block in a context answer.
const MAX_LISTED: usize = 64;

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
    Param::optional(
        "file",
        ParamType::Path,
        "The ACF (default: the Work Space's dedicated one).",
    )
}

fn load(ctx: &Context, a: &Args) -> Result<ConceptFile, String> {
    match text(a, "file") {
        Some(f) => ctx.acf(f),
        None => {
            let p = ctx
                .workspace
                .acf
                .as_ref()
                .ok_or("this Work Space names no ACF: pass `file`")?;
            ctx.acf(&p.to_string_lossy())
        }
    }
}

fn str_of<'a>(b: &'a Block, k: &str) -> Option<&'a str> {
    b.fields.get(k).and_then(Value::as_str)
}

fn index(acf: &ConceptFile) -> BTreeMap<&str, &Block> {
    acf.blocks.iter().map(|b| (b.id.as_str(), b)).collect()
}

fn notes_of<'a>(
    b: &Block,
    by: &BTreeMap<&str, &'a Block>,
    reg: &Registry,
    ty: &str,
) -> Vec<&'a Block> {
    b.links
        .get("notes")
        .into_iter()
        .flatten()
        .filter_map(|n| by.get(n.as_str()).copied())
        .filter(|n| reg.is_a(&n.ty, ty))
        .collect()
}

fn tags_of(b: &Block) -> Vec<String> {
    b.links.get("tags").cloned().unwrap_or_default()
}

/// One spec, each dimension separately. `unchanged` says only that the section still reads as
/// reviewed.
fn spec_row(ctx: &Context, s: &Block, assessed: &[&Block]) -> Value {
    let doc = str_of(s, "doc").unwrap_or_default();
    let file = doc.split('#').next().unwrap_or(doc);
    let resolved = inf::resolve(ctx.workspace, file);
    let (fresh, now) = match &resolved {
        Ok(p) => docs::assess(p, doc, str_of(s, "reviewed")),
        Err(e) => (docs::Freshness::Missing(e.clone()), None),
    };
    let declared = resolved
        .as_ref()
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| docs::authority(doc, &t));
    let over = str_of(s, "authority");
    let reason = match &fresh {
        docs::Freshness::Missing(r) => Some(r.clone()),
        docs::Freshness::Ambiguous(n) => Some(format!("{n} sections match")),
        _ => None,
    };
    let verdict = assessed
        .iter()
        .filter(|x| x.links.get("spec").is_some_and(|l| l.contains(&s.id)))
        .max_by_key(|x| str_of(x, "updated").map(str::to_owned));
    json!({
        "key": s.id, "doc": doc,
        "authority": over.or(declared),
        "authorityMismatch": over.is_some() && declared.is_some() && over != declared,
        "document": fresh.name(), "reason": reason, "basisNow": now,
        "conformance": verdict.and_then(|v| str_of(v, "verdict")).unwrap_or("none"),
        "assessment": verdict.map(|v| v.id.clone()),
        "evidence": verdict.map(|v| {
            if str_of(v, "inputs").is_some() && str_of(v, "inputs") == now.as_deref() {
                "current"
            } else {
                "needs-reassessment"
            }
        }),
    })
}

/// Whether an evidence selector still lands. `rust:` paths need the code facts, which this cheap
/// query doesn't open, so they report `incomplete` rather than a guess.
fn locate(ctx: &Context, selector: &str) -> &'static str {
    if selector.starts_with("rust:") {
        return "incomplete";
    }
    let (file, item) = match selector.split_once('#') {
        Some((f, i)) => (f, Some(i)),
        None => (selector, None),
    };
    let Ok(path) = inf::resolve(ctx.workspace, file) else {
        return "lost";
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return "lost";
    };
    let Some(item) = item else { return "unique" };
    let name = item.rsplit("::").next().unwrap_or(item);
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let n = text
        .match_indices(name)
        .filter(|(i, _)| {
            !text[..*i].chars().next_back().is_some_and(is_word)
                && !text[i + name.len()..].chars().next().is_some_and(is_word)
        })
        .count();
    match n {
        0 => "lost",
        1 => "unique",
        _ => "ambiguous",
    }
}

fn todo_row(ctx: &Context, t: &Block) -> Value {
    let evidence: Vec<Value> = t
        .fields
        .get("evidence")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| json!({ "selector": s, "locator": locate(ctx, s) }))
        .collect();
    json!({
        "key": t.id, "text": str_of(t, "text"), "class": str_of(t, "class"),
        "size": str_of(t, "size"), "status": str_of(t, "status"), "next": str_of(t, "next"),
        "spec": t.links.get("spec").and_then(|l| l.first()), "evidence": evidence,
    })
}

/// Open to-dos under each block: Systems through ownership, Groups through `includes`, since a
/// Group owns nothing. Bounded by the walk's `seen` sets.
fn rollup(
    acf: &ConceptFile,
    reg: &Registry,
    by: &BTreeMap<&str, &Block>,
    own: &BTreeMap<&str, usize>,
) -> BTreeMap<String, usize> {
    let owners = pw_core::acf::owners(reg, acf);
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    for (id, n) in own {
        let mut at: Option<&str> = Some(id);
        let mut seen = BTreeSet::new();
        while let Some(x) = at.filter(|x| seen.insert(x.to_owned())) {
            *out.entry(x.to_owned()).or_default() += n;
            at = owners.get(x).copied();
        }
    }
    let systems = out.clone();
    for g in acf.blocks.iter().filter(|b| reg.is_a(&b.ty, GROUP)) {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<&str> = vec![g.id.as_str()];
        let mut total = 0;
        while let Some(x) = stack.pop() {
            if !seen.insert(x) {
                continue;
            }
            if let Some(b) = by.get(x) {
                if reg.is_a(&b.ty, GROUP) {
                    stack.extend(
                        b.links
                            .get("includes")
                            .into_iter()
                            .flatten()
                            .map(String::as_str),
                    );
                    total += own.get(x).copied().unwrap_or(0);
                } else {
                    total += systems.get(x).copied().unwrap_or(0);
                }
            }
        }
        out.insert(g.id.clone(), total);
    }
    out
}

fn identity(path: Option<&Path>) -> Option<String> {
    path.and_then(|p| std::fs::read(p).ok())
        .map(|b| inf::digest(&b))
}

/// What a context answer describes.
fn inputs(ctx: &Context) -> Value {
    json!({
        "acf": identity(ctx.workspace.acf.as_deref()),
        "edits": identity(ctx.workspace.edits.as_deref()),
    })
}

fn pending_on(ctx: &Context, claims: &[(String, Vec<String>)], id: &str) -> Vec<Value> {
    let Ok(all) = inf::proposals(ctx.workspace) else {
        return vec![];
    };
    let prefix = format!("{id}.");
    all.iter()
        .filter(|p| p.state().lifecycle == "pending")
        .filter(|p| {
            let r = p.current();
            r.anchor
                .keys
                .iter()
                .any(|k| k == id || k.starts_with(&prefix))
                || crate::builtin::owners_of(claims, strip_home(ctx, &r.anchor.file))
                    .iter()
                    .any(|o| o == id)
        })
        .take(MAX_LISTED)
        .map(|p| {
            let r = p.current();
            json!({
                "id": p.id, "revision": r.digest, "kind": r.kind, "file": r.anchor.file,
                "author": p.author, "discussion": p.state().discussion,
            })
        })
        .collect()
}

/// A file identity without the home root's qualifier, as claims name it.
fn strip_home<'a>(ctx: &Context, file: &'a str) -> &'a str {
    ctx.workspace
        .primary()
        .next()
        .and_then(|r| file.strip_prefix(&format!("{}:", r.id)))
        .unwrap_or(file)
}

fn resolve_target(
    ctx: &Context,
    acf: &ConceptFile,
    reg: &Registry,
    claims: &[(String, Vec<String>)],
    target: &str,
) -> Resolved {
    let found = |owners, how| Resolved {
        owners,
        how,
        candidates: vec![],
        limit: None,
    };
    if acf.blocks.iter().any(|b| b.id == target) {
        return found(vec![target.to_owned()], "block");
    }
    let owners = pw_core::acf::owners(reg, acf);
    let by_symbol: Vec<String> = acf
        .blocks
        .iter()
        .filter(|b| reg.is_a(&b.ty, ENDPOINT) && str_of(b, "symbol") == Some(target))
        .filter_map(|b| owners.get(b.id.as_str()).map(|o| (*o).to_owned()))
        .collect();
    if !by_symbol.is_empty() {
        return found(by_symbol, "endpoint symbol");
    }
    let by_file = crate::builtin::owners_of(claims, strip_home(ctx, target));
    if !by_file.is_empty() || target.contains(['/', '\\']) {
        return found(by_file, "file, by claim globs");
    }
    // Neither a block nor a path: a name in the code facts, which may be several things.
    match crate::facts::named(ctx, target) {
        Ok(rows) if !rows.is_empty() => {
            let mut owners: Vec<String> = rows
                .iter()
                .flat_map(|r| {
                    let one = r["owner"].as_str().map(str::to_owned);
                    let many = r["owners"].as_array().into_iter().flatten();
                    one.into_iter()
                        .chain(many.filter_map(|o| o.as_str().map(str::to_owned)))
                })
                .collect();
            owners.sort();
            owners.dedup();
            Resolved {
                owners,
                how: "symbol, from the code facts",
                candidates: rows,
                limit: None,
            }
        }
        Ok(_) => found(vec![], "nothing"),
        Err(e) => Resolved {
            limit: Some(format!("the code facts could not be read: {e}")),
            ..found(vec![], "nothing")
        },
    }
}

/// What a target turned out to be.
struct Resolved {
    owners: Vec<String>,
    how: &'static str,
    /// The entities a symbol could be, each with its identity, root and owner.
    candidates: Vec<Value>,
    limit: Option<String>,
}

fn system_context(
    ctx: &Context,
    acf: &ConceptFile,
    reg: &Registry,
    by: &BTreeMap<&str, &Block>,
    claims: &[(String, Vec<String>)],
    id: &str,
) -> Value {
    let Some(b) = by.get(id).copied() else {
        return json!({ "id": id, "missing": true });
    };
    let owners = pw_core::acf::owners(reg, acf);
    let stitches: Vec<Value> = b
        .links
        .get("stitches")
        .into_iter()
        .flatten()
        .filter_map(|s| by.get(s.as_str()))
        .take(MAX_LISTED)
        .map(|s| {
            let with: Vec<&String> = s
                .links
                .get("systems")
                .into_iter()
                .flatten()
                .filter(|x| x.as_str() != id)
                .collect();
            let symbols: Vec<&str> = s
                .links
                .get("endpoints")
                .into_iter()
                .flatten()
                .filter_map(|e| by.get(e.as_str()).and_then(|e| str_of(e, "symbol")))
                .collect();
            json!({ "id": s.id, "with": with, "endpoints": symbols })
        })
        .collect();
    let stitch_count = b.links.get("stitches").map_or(0, Vec::len);
    let assessed = notes_of(b, by, reg, ASSESSMENT);
    let specs: Vec<Value> = notes_of(b, by, reg, SPEC)
        .iter()
        .take(MAX_LISTED)
        .map(|s| spec_row(ctx, s, &assessed))
        .collect();
    let all_todos = notes_of(b, by, reg, TODO);
    let todos: Vec<Value> = all_todos
        .iter()
        .take(MAX_LISTED)
        .map(|t| todo_row(ctx, t))
        .collect();
    let summary = notes_of(b, by, reg, pw_core::registry::NOTE)
        .iter()
        .find(|n| n.ty == "core.summary")
        .and_then(|n| str_of(n, "text"))
        .map(str::to_owned);
    let endpoints: Vec<&str> = b
        .links
        .get("endpoints")
        .into_iter()
        .flatten()
        .filter_map(|e| by.get(e.as_str()).and_then(|e| str_of(e, "symbol")))
        .take(MAX_LISTED)
        .collect();
    json!({
        "id": id, "name": b.name, "type": b.ty, "owner": owners.get(id),
        "summary": summary, "tags": tags_of(b),
        "claims": reg.role_strings(b, pw_core::registry::FieldRole::Code),
        "endpoints": endpoints,
        "stitches": stitches, "stitchesOmitted": stitch_count.saturating_sub(MAX_LISTED),
        "specs": specs, "todos": todos, "todosOmitted": all_todos.len().saturating_sub(MAX_LISTED),
        "pending": pending_on(ctx, claims, id),
    })
}

pub fn register(r: &mut Registrar) -> Result<(), String> {
    r.function(
        decl(
            "architecture:status",
            "Where Systems and Groups stand against their specs: the tags each carries, open to-dos by class, and for each spec whether the document is unchanged since review, whether evidence still resolves, and any assessment of conformance, as separate answers. An unchanged document does not mean the code meets it. Read a repository's tags with acf:tags first. Systems roll up through ownership, Groups through `includes`.",
            vec![
                file_param(),
                Param::optional("tag", ParamType::Text, "Only blocks carrying this tag (its key)."),
                Param::optional("class", ParamType::Text, "Only blocks with an open to-do of this class."),
                Param::optional("system", ParamType::Text, "Only this System or Group."),
                Param::optional("max", ParamType::Int, "Most rows (default 200, at most 1000)."),
            ],
            "{ rows: List<{ id, type, tags, open, byClass, rollup, rollupVia, specs, todos }>, truncated, limits }",
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let reg = &ctx.plugins.registry;
            let acf = load(ctx, a)?;
            let by = index(&acf);
            let max = a
                .get("max")
                .and_then(Value::as_u64)
                .map_or(200, |n| n.clamp(1, MAX_ROWS as u64)) as usize;
            let subjects: Vec<&Block> = acf
                .blocks
                .iter()
                .filter(|b| reg.is_a(&b.ty, SYSTEM) || reg.is_a(&b.ty, GROUP))
                .collect();
            let own: BTreeMap<&str, usize> = subjects
                .iter()
                .map(|b| (b.id.as_str(), notes_of(b, &by, reg, TODO).len()))
                .collect();
            let rolled = rollup(&acf, reg, &by, &own);
            let mut rows = Vec::new();
            let mut truncated = false;
            for b in subjects {
                let todos = notes_of(b, &by, reg, TODO);
                if text(a, "system").is_some_and(|s| s != b.id)
                    || text(a, "tag").is_some_and(|t| !tags_of(b).iter().any(|x| x == t))
                    || text(a, "class")
                        .is_some_and(|c| !todos.iter().any(|t| str_of(t, "class") == Some(c)))
                {
                    continue;
                }
                if rows.len() == max {
                    truncated = true;
                    break;
                }
                let mut by_class: BTreeMap<&str, usize> = BTreeMap::new();
                for t in &todos {
                    *by_class.entry(str_of(t, "class").unwrap_or("?")).or_default() += 1;
                }
                let assessed = notes_of(b, &by, reg, ASSESSMENT);
                let specs: Vec<Value> = notes_of(b, &by, reg, SPEC)
                    .iter()
                    .map(|s| spec_row(ctx, s, &assessed))
                    .collect();
                let listed: Vec<Value> = todos.iter().map(|t| todo_row(ctx, t)).collect();
                rows.push(json!({
                    "id": b.id, "name": b.name, "type": b.ty, "tags": tags_of(b),
                    "open": todos.len(), "byClass": by_class,
                    "rollup": rolled.get(&b.id).copied().unwrap_or(0),
                    "rollupVia": if reg.is_a(&b.ty, GROUP) { "includes" } else { "ownership" },
                    "specs": specs, "todos": listed,
                }));
            }
            Ok(json!({
                "rows": rows, "truncated": truncated,
                "limits": ["rust: selectors need the code facts: `incomplete` here; patchwork:entities resolves them"],
            }))
        }),
    )?;
    r.function(
        decl(
            "architecture:context",
            "Everything about a System to start work on it: ownership, its Stitches and the symbols they allow, its specs, open to-dos, and a person's pending proposals on it. `target` is a block key, an Endpoint's symbol, or a file; a file reports every System claiming it, or none. Compact: follow keys with acf:get. Cheap: ownership of a file comes from claim globs, not code analysis. `inputs` names what it describes.",
            vec![
                Param::required("target", ParamType::Text, "A block key, a code symbol, or a file path."),
                file_param(),
            ],
            "{ target, resolvedAs, owners, candidates, ask, systems, inputs, changed, limits }",
        )
        .with_output(json!({
            "type": "object",
            "required": ["target", "resolvedAs", "owners", "limits"],
            "properties": {
                "target": { "type": "string" },
                "resolvedAs": { "type": "string" },
                "owners": { "type": "array", "items": { "type": "string" } },
                "candidates": { "type": "array", "items": { "type": "object" } },
                "ask": { "type": "array", "items": { "type": "object" } },
                "systems": { "type": "array", "items": { "type": "object" } },
                "changed": { "type": "boolean" },
                "limits": { "type": "array", "items": { "type": "string" } },
            },
        })),
        Box::new(|ctx: &Context, a: &Args| {
            let reg = &ctx.plugins.registry;
            let before = inputs(ctx);
            let acf = load(ctx, a)?;
            let by = index(&acf);
            let claims = crate::builtin::claims(ctx);
            let target = text(a, "target").unwrap_or_default();
            let Resolved { owners, how, candidates, limit } =
                resolve_target(ctx, &acf, reg, &claims, target);
            let systems: Vec<Value> = owners
                .iter()
                .take(8)
                .map(|id| system_context(ctx, &acf, reg, &by, &claims, id))
                .collect();
            let mut limits = vec![
                "ownership of a file comes from claim globs: an item carved to another System isn't seen here".to_owned(),
            ];
            if owners.is_empty() {
                limits.push(format!(
                    "nothing claims `{target}`: it may be unowned, or a name this query doesn't resolve"
                ));
            }
            if owners.len() > 1 {
                limits.push(if candidates.is_empty() {
                    format!("{} Systems claim it equally", owners.len())
                } else {
                    format!("`{target}` names items in {} Systems: `candidates` tells them apart", owners.len())
                });
            }
            limits.extend(limit);
            let after = inputs(ctx);
            let changed = before != after;
            // With a System in hand, these are what the map can't answer by itself.
            let ask: Vec<Value> = owners
                .first()
                .into_iter()
                .flat_map(|o| {
                    [
                        crate::facts::question(
                            format!("What's left on {o}?"),
                            "architecture:status",
                            json!({ "system": o }),
                        ),
                        crate::facts::question(
                            format!("Can {o} be worked on in isolation?"),
                            "island:plan",
                            json!({ "system": o }),
                        ),
                    ]
                })
                .collect();
            Ok(json!({
                "target": target, "resolvedAs": how, "owners": owners, "systems": systems,
                "candidates": candidates, "ask": ask,
                "inputs": after, "changed": changed, "limits": limits,
            }))
        }),
    )
}

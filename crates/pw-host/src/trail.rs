//! The reverse walk: from a piece of code up the ACF to its root. Text search finds a place with no
//! context at all; this says what the place is part of, from the most specific block that maps to
//! it, with each level's notes and tags.
//!
//! The bottom of the trail is the code's item, then its Endpoint if it is one, then the System that
//! claims the file. Above that it follows ownership, then placement.

use std::collections::HashSet;

use pw_core::acf::ConceptFile;
use pw_core::registry::{FieldRole, NOTE, TAG};
use serde_json::{json, Value};

use crate::{text, Args, Context, Effects, Failure, FunctionDecl, Param, ParamType, Registrar};

/// Most notes reported on one level.
const MAX_NOTES: usize = 16;
/// Longest note text reported.
const MAX_NOTE_CHARS: usize = 400;
/// Most levels walked.
const MAX_LEVELS: usize = 64;

/// `file:line`, or a file.
fn split_at(at: &str) -> (&str, Option<u32>) {
    match at.rsplit_once(':') {
        Some((file, l)) => match l.parse() {
            Ok(n) => (file, Some(n)),
            Err(_) => (at, None),
        },
        None => (at, None),
    }
}

/// The block above `id`: its owner, else what places it.
fn parent<'a>(ctx: &Context, acf: &'a ConceptFile, id: &str) -> Option<&'a str> {
    let reg = &ctx.plugins.registry;
    if let Some(o) = pw_core::acf::owners(reg, acf).get(id) {
        return Some(o);
    }
    acf.blocks
        .iter()
        .find(|b| {
            reg.links(&b.ty).iter().any(|l| {
                l.kind == "child"
                    && b.links
                        .get(&l.label)
                        .is_some_and(|t| t.iter().any(|x| x == id))
            })
        })
        .map(|b| b.id.as_str())
}

/// One level: what the block is, and what's been written on it.
fn level(ctx: &Context, acf: &ConceptFile, id: &str) -> Value {
    let reg = &ctx.plugins.registry;
    let Some(b) = acf.blocks.iter().find(|b| b.id == id) else {
        return json!({ "key": id, "missing": true });
    };
    let linked = |label: &str| b.links.get(label).map(Vec::as_slice).unwrap_or_default();
    let of = |id: &String| acf.blocks.iter().find(|x| x.id == *id);
    let tags: Vec<&str> = linked("tags")
        .iter()
        .filter_map(of)
        .filter(|t| reg.is_a(&t.ty, TAG))
        .map(|t| t.name.as_deref().unwrap_or(t.id.as_str()))
        .collect();
    let notes: Vec<&pw_core::acf::Block> = linked("notes")
        .iter()
        .filter_map(of)
        .filter(|n| reg.is_a(&n.ty, NOTE))
        .collect();
    let shown: Vec<Value> = notes
        .iter()
        .take(MAX_NOTES)
        .map(|n| {
            let body: String = n
                .fields
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .chars()
                .take(MAX_NOTE_CHARS)
                .collect();
            json!({ "key": n.id, "type": n.ty, "status": n.fields.get("status"), "text": body })
        })
        .collect();
    json!({
        "key": id, "type": b.ty, "name": b.name, "tags": tags, "notes": shown,
        "notesOmitted": notes.len().saturating_sub(MAX_NOTES),
    })
}

/// The block an Endpoint-like role names `symbol` on, if one does.
fn symbol_block<'a>(ctx: &Context, acf: &'a ConceptFile, symbol: &str) -> Option<&'a str> {
    let reg = &ctx.plugins.registry;
    acf.blocks
        .iter()
        .find(|b| reg.role_value(b, FieldRole::Symbol).and_then(Value::as_str) == Some(symbol))
        .map(|b| b.id.as_str())
}

fn trail(ctx: &Context, a: &Args) -> Result<Value, String> {
    let at = text(a, "at").unwrap_or_default();
    let view = ctx
        .workspace
        .acf
        .as_ref()
        .and_then(|p| pw_store::mount::View::open(p).ok())
        .ok_or_else(|| {
            Failure::new("workspace.no-acf", "this Work Space names no ACF")
                .recovery("there's nothing to walk: use patchwork:grep and read the code")
                .text()
        })?;
    let acf = &view.acf;
    let mut unknowns: Vec<String> = Vec::new();
    let mut item = None;
    let mut candidates = Vec::new();
    let (file, line) = split_at(at);
    let claims = crate::builtin::claims(ctx);
    let mut start: Vec<String> = if acf.blocks.iter().any(|b| b.id == at) {
        vec![at.to_owned()]
    } else {
        crate::builtin::owners_of(&claims, file)
    };
    if !acf.blocks.iter().any(|b| b.id == at) {
        if start.is_empty() && !file.contains(['/', '.']) {
            // Not a path: a name. It may be several things, and each has its own trail.
            candidates = crate::facts::named(ctx, at)?;
            if let [one] = candidates.as_slice() {
                item = Some(one.clone());
                let f = one["file"].as_str().unwrap_or_default();
                start = crate::builtin::owners_of(&claims, f);
            }
        } else if let Some(l) = line {
            match crate::facts::item_at(ctx, file, l) {
                Ok(i) => item = i,
                Err(e) => unknowns.push(format!("the code facts could not be read: {e}")),
            }
        }
    }
    if let Some(p) = item.as_ref().and_then(|i| i["path"].as_str()) {
        if let Some(e) = symbol_block(ctx, acf, p) {
            start = vec![e.to_owned()];
        }
    }
    if start.len() > 1 {
        unknowns.push(format!(
            "{} blocks claim this equally: the trail starts from the first, `alsoClaimedBy` has the rest",
            start.len()
        ));
    }
    let mut levels = Vec::new();
    let mut seen = HashSet::new();
    let mut at_block = start.first().map(String::as_str);
    while let Some(id) = at_block {
        if !seen.insert(id.to_owned()) || levels.len() >= MAX_LEVELS {
            unknowns.push(format!("the walk stopped at `{id}`"));
            break;
        }
        levels.push(level(ctx, acf, id));
        at_block = parent(ctx, acf, id);
    }
    if levels.is_empty() && candidates.len() < 2 {
        unknowns.push(format!(
            "nothing in the ACF maps to `{at}`: it may be unclaimed, or a name the facts don't hold"
        ));
    }
    let answer = match (candidates.len() > 1, levels.is_empty()) {
        (true, _) => "ambiguous",
        (false, true) => "incomplete",
        (false, false) if unknowns.is_empty() => "found",
        (false, false) => "incomplete",
    };
    Ok(json!({
        "at": at, "item": item, "trail": levels, "answer": answer, "unknowns": unknowns,
        "candidates": candidates, "alsoClaimedBy": start.get(1..).unwrap_or_default(),
    }))
}

pub fn register(r: &mut Registrar) -> Result<(), String> {
    r.function(
        FunctionDecl {
            name: "patchwork:trail".to_owned(),
            version: 1,
            description: "What a piece of code is part of: walks from the most specific block that maps to it up to the root of the ACF, with each level's notes and tags. Takes what patchwork:grep gives. The walk up from a text hit, for context without searching the tree.".to_owned(),
            params: vec![Param::required(
                "at",
                ParamType::Text,
                "`file:line`, a file, a block key, or a name (`Registry::planned`). Other roots' files as `plugins:…`.",
            )],
            returns: "{ at, item?, trail: List<{ key, type, name, tags, notes, notesOmitted }>, answer, unknowns, candidates, alsoClaimedBy }: `trail` runs from the bottom up".to_owned(),
            output: Some(json!({
                "type": "object",
                "required": ["at", "trail", "answer", "unknowns"],
                "properties": {
                    "at": { "type": "string" },
                    "item": { "type": ["object", "null"] },
                    "trail": { "type": "array", "items": { "type": "object" } },
                    "answer": { "enum": ["found", "ambiguous", "incomplete"] },
                    "unknowns": { "type": "array", "items": { "type": "string" } },
                    "candidates": { "type": "array", "items": { "type": "object" } },
                },
            })),
            effects: Effects::Derive,
            actions: vec![],
            shares: None,
            handle: None,
            highlights: vec![],
        },
        Box::new(trail),
    )
}

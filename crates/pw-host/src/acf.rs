//! ACF files' foundation functions (H1: one session owner; design `patchscript-acf-runtime.md`
//! §1): `acf:info`, `get`, `find`, `walk`, `links`, `pull`, `push`, `set`, `remove` and
//! `convert`, registered by the IDE itself, so the CLI, PatchScript and agents reach them with no
//! native plugin loaded. Reads see what this process sees: a running script's candidate (S0),
//! else the file's open session ([`sessions`]), else the file. Writes go through that one
//! session per file and save two-phase, keeping the file's encoding; a JSON file stays one block
//! per line. Walks, finds and pulls are bounded and say when they were cut (rule 6). The names
//! are reserved ([`RESERVED`]): a plugin registering one is reported (`plugin.function-reserved`) and
//! keeps the rest of what it registers, so the `acf` plugin's renderers load either way.

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::OnceLock;

use pw_core::acf::{Block, ConceptFile};
use pw_core::registry::Role;
use pw_store::changes::Actor;
use pw_store::mount::{mounts_for, Edit, Encoding, Mount, Sessions, View};
use serde_json::{json, Value};

use crate::{list, text, Args, Context, Effects, FunctionDecl, Param, ParamType, Registrar};

/// The host's functions in the `acf:` namespace: no plugin may register these names.
pub const RESERVED: &[&str] = &[
    "acf:info",
    "acf:get",
    "acf:find",
    "acf:walk",
    "acf:links",
    "acf:pull",
    "acf:push",
    "acf:set",
    "acf:remove",
    "acf:convert",
];

/// Most blocks a walk visits, a find returns or a subtree pull carries.
pub const MAX_RESULTS: usize = 10_000;
/// Deepest walk.
pub const MAX_DEPTH: u64 = 64;

/// This process's sessions: one per file, shared by every writer in it.
pub fn sessions() -> &'static Sessions {
    static SESSIONS: OnceLock<Sessions> = OnceLock::new();
    SESSIONS.get_or_init(Sessions::new)
}

/// The document at `path` as a read sees it: a running script's candidate (S0), else the open
/// session's revision, else the file.
pub fn current(path: &Path) -> Result<View, String> {
    let v = sessions().read(path)?;
    match crate::candidate::of(path) {
        Some(acf) => Ok(View::of(path, v.encoding, acf, v.bytes)),
        None => Ok(v),
    }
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

fn file_param() -> Param {
    Param::required(
        "file",
        ParamType::Path,
        "The ACF (JSON or binary), relative to the caller's folder.",
    )
}

fn int(a: &Args, name: &str, default: u64, max: u64) -> u64 {
    a.get(name)
        .and_then(Value::as_u64)
        .unwrap_or(default)
        .min(max)
}

fn view(ctx: &Context, a: &Args) -> Result<View, String> {
    current(&ctx.path(text(a, "file").unwrap_or_default()))
}

fn block_json(b: &Block) -> Value {
    serde_json::to_value(b).unwrap_or(Value::Null)
}

/// Blocks given as JSON text: one block or an array.
fn blocks_arg(a: &Args) -> Result<Vec<Block>, String> {
    let raw = text(a, "blocks").unwrap_or_default();
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("blocks: {e}"))?;
    let v = if v.is_array() {
        v
    } else {
        Value::Array(vec![v])
    };
    serde_json::from_value(v).map_err(|e| format!("blocks: {e}"))
}

fn base_of(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(format!("{:016x}", pw_store::files::fingerprint(&bytes)))
}

/// Apply one edit through the file's session, validated against the block model (with the
/// repositories its links reach), and save; the change is logged beside the file (L1) as made
/// by `actor`, with `note` (why) when given. With `base`, refused unless the file is still the
/// one pulled. Returns the revision saved and the file's encoding.
pub fn edit(
    ctx: &Context,
    file: &str,
    base: Option<&str>,
    actor: Actor,
    note: Option<&str>,
    e: Edit,
) -> Result<Value, String> {
    let path = ctx.path(file);
    let reg = &ctx.plugins.registry;
    let packs = ctx.plugins.pack_identities();
    let ws = ctx.workspace;
    let (mut done, log) = sessions().edit(&path, reg, &packs, actor, note, |m: &mut Mount| {
        // Against the session's own baseline, after any reopen (P1): a push over a file that
        // changed since its pull is a conflict even when the session followed the change.
        if let Some(base) = base {
            let now = pw_store::changes::fingerprint_text(m.fingerprint());
            if base != now {
                return Err(format!(
                    "conflict: {} changed since it was pulled (base {base}, now {now})",
                    path.display()
                ));
            }
        }
        m.apply(m.revision, e, |acf: &ConceptFile| {
            acf.validate_mounted(reg, &mounts_for(ws, acf))
        })
        .map_err(|d| {
            format!(
                "the edit would make the ACF invalid: {}",
                d.iter()
                    .map(|x| format!("{} {}: {}", x.rule, x.subject, x.message))
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        })?;
        m.save(ws, reg, &packs)?;
        Ok(json!({
            "file": path, "encoding": m.encoding, "revision": m.revision, "blocks": m.acf.blocks.len(),
        }))
    })?;
    if let Some(e) = log {
        done["changeLog"] = json!(e);
    }
    Ok(done)
}

fn encoding_name(e: Encoding) -> &'static str {
    match e {
        Encoding::Json => "json",
        Encoding::Binary => "binary",
    }
}

/// Register the foundation functions (the built-in `patchwork` plugin calls this).
pub fn register(r: &mut Registrar) -> Result<(), String> {
    r.function(
        decl(
            "acf:info",
            "An ACF at a glance: its encoding, size, blocks by type, roots, and (binary) the plugins it was written with and its frozen blocks.",
            vec![file_param()],
            "{ encoding, bytes, base, blocks, roots, types, plugins, frozen, notes }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let path = ctx.path(text(a, "file").unwrap_or_default());
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let v = view(ctx, a)?;
            let mut types: BTreeMap<&str, usize> = BTreeMap::new();
            for b in &v.acf.blocks {
                *types.entry(b.ty.as_str()).or_default() += 1;
            }
            let (plugins, frozen, notes) = match v.encoding {
                Encoding::Binary => {
                    let d = pw_core::encoding::decode(&bytes, Some(&ctx.plugins.registry))
                        .map_err(|d| format!("{d:?}"))?;
                    let mut notes = d.notes.clone();
                    notes.extend(pw_core::encoding::pack_notes(
                        &d,
                        &ctx.plugins.pack_identities(),
                    ));
                    (
                        d.plugins
                            .iter()
                            .map(|p| json!({ "id": p.id, "version": p.pack.version, "byteLength": p.pack.byte_length }))
                            .collect::<Vec<_>>(),
                        d.frozen,
                        notes,
                    )
                }
                Encoding::Json => (vec![], vec![], vec![]),
            };
            Ok(json!({
                "file": path, "encoding": encoding_name(v.encoding), "bytes": bytes.len(),
                "base": format!("{:016x}", pw_store::files::fingerprint(&bytes)),
                "blocks": v.acf.blocks.len(), "roots": v.acf.roots, "types": types,
                "plugins": plugins, "frozen": frozen, "notes": notes,
            }))
        }),
    )?;
    r.function(
        decl(
            "acf:get",
            "One block by key: its type, name, fields and links, and the blocks that link to it.",
            vec![
                file_param(),
                Param::required("key", ParamType::Text, "The block's key (its id)."),
            ],
            "{ block, incoming: List<{ from, label }> }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let v = view(ctx, a)?;
            let key = text(a, "key").unwrap_or_default();
            let b = v.get(key).ok_or_else(|| format!("no block `{key}`"))?;
            let incoming: Vec<Value> = v
                .incoming(key)
                .iter()
                .map(|(from, label)| json!({ "from": from, "label": label }))
                .collect();
            Ok(json!({ "block": block_json(b), "incoming": incoming }))
        }),
    )?;
    r.function(
        decl(
            "acf:find",
            "Blocks whose key, name or type contains the query (case-insensitive), in file order; bounded.",
            vec![
                file_param(),
                Param::required("query", ParamType::Text, "Text to look for."),
                Param::optional("max", ParamType::Int, "Most results (default 50)."),
            ],
            "{ hits: List<{ key, type, name }>, truncated }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let v = view(ctx, a)?;
            let q = text(a, "query").unwrap_or_default().to_lowercase();
            let max = int(a, "max", 50, MAX_RESULTS as u64) as usize;
            let mut hits = Vec::new();
            let mut truncated = false;
            for b in &v.acf.blocks {
                let name = b.name.as_deref().unwrap_or_default();
                if [b.id.as_str(), name, b.ty.as_str()]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&q))
                {
                    if hits.len() == max {
                        truncated = true;
                        break;
                    }
                    hits.push(json!({ "key": b.id, "type": b.ty, "name": b.name }));
                }
            }
            Ok(json!({ "hits": hits, "truncated": truncated }))
        }),
    )?;
    r.function(
        decl(
            "acf:walk",
            "Walk the block graph breadth-first from a block (or the roots) along forward links, or along the link kinds named; each block once; bounded by depth and count.",
            vec![
                file_param(),
                Param::optional("from", ParamType::Text, "Start block (default: the roots)."),
                Param::optional("kinds", ParamType::List, "Link kinds to follow (default: every forward link)."),
                Param::optional("depth", ParamType::Int, "Deepest level (default 8, at most 64)."),
                Param::optional("max", ParamType::Int, "Most blocks (default 500)."),
            ],
            "{ visits: List<{ key, depth, from, label }>, truncated }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let v = view(ctx, a)?;
            let reg = &ctx.plugins.registry;
            let kinds = list(a, "kinds");
            let depth = int(a, "depth", 8, MAX_DEPTH);
            let max = int(a, "max", 500, MAX_RESULTS as u64) as usize;
            let starts: Vec<String> = match text(a, "from") {
                Some(k) => {
                    v.get(k).ok_or_else(|| format!("no block `{k}`"))?;
                    vec![k.to_owned()]
                }
                None => v.acf.roots.clone(),
            };
            let mut seen = std::collections::HashSet::new();
            let mut queue: VecDeque<(String, u64, Value, Value)> = starts
                .into_iter()
                .map(|k| (k, 0, Value::Null, Value::Null))
                .collect();
            let mut visits = Vec::new();
            let mut truncated = false;
            while let Some((key, d, from, label)) = queue.pop_front() {
                if !seen.insert(key.clone()) {
                    continue;
                }
                if visits.len() == max {
                    truncated = true;
                    break;
                }
                visits.push(json!({ "key": key, "depth": d, "from": from, "label": label }));
                let Some(b) = v.get(&key) else { continue };
                if d == depth {
                    truncated |= !b.links.is_empty();
                    continue;
                }
                for (l, targets) in &b.links {
                    let follow = match reg.link(&b.ty, l) {
                        Some(decl) if kinds.is_empty() => decl.role == Role::Forward,
                        Some(decl) => kinds.contains(&decl.kind),
                        None => false,
                    };
                    if follow {
                        for t in targets {
                            queue.push_back((t.clone(), d + 1, json!(key), json!(l)));
                        }
                    }
                }
            }
            Ok(json!({ "visits": visits, "truncated": truncated }))
        }),
    )?;
    r.function(
        decl(
            "acf:links",
            "A block's links both ways: its own (by label) and every block linking to it.",
            vec![
                file_param(),
                Param::required("key", ParamType::Text, "The block's key."),
            ],
            "{ outgoing: { label: List<key> }, incoming: List<{ from, label }> }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let v = view(ctx, a)?;
            let key = text(a, "key").unwrap_or_default();
            let b = v.get(key).ok_or_else(|| format!("no block `{key}`"))?;
            let incoming: Vec<Value> = v
                .incoming(key)
                .iter()
                .map(|(from, label)| json!({ "from": from, "label": label }))
                .collect();
            Ok(json!({ "outgoing": b.links, "incoming": incoming }))
        }),
    )?;
    r.function(
        decl(
            "acf:pull",
            "An ACF as JSON — the whole file, one block, or a block and its forward descendants — with the base (the file's fingerprint) a push names.",
            vec![
                file_param(),
                Param::optional("key", ParamType::Text, "One block (default: the whole file)."),
                Param::optional("subtree", ParamType::Bool, "With `key`: also its forward descendants."),
            ],
            "{ base, acf | blocks, truncated }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let path = ctx.path(text(a, "file").unwrap_or_default());
            let base = base_of(&path)?;
            let v = view(ctx, a)?;
            let Some(key) = text(a, "key") else {
                return Ok(json!({ "base": base, "acf": v.acf, "truncated": false }));
            };
            let root = v.get(key).ok_or_else(|| format!("no block `{key}`"))?;
            if a.get("subtree").and_then(Value::as_bool) != Some(true) {
                return Ok(
                    json!({ "base": base, "blocks": [block_json(root)], "truncated": false }),
                );
            }
            let reg = &ctx.plugins.registry;
            let mut seen = std::collections::HashSet::new();
            let mut queue = VecDeque::from([key.to_owned()]);
            let mut blocks = Vec::new();
            let mut truncated = false;
            while let Some(k) = queue.pop_front() {
                if !seen.insert(k.clone()) {
                    continue;
                }
                let Some(b) = v.get(&k) else { continue };
                if blocks.len() == MAX_RESULTS {
                    truncated = true;
                    break;
                }
                blocks.push(block_json(b));
                for (l, ts) in &b.links {
                    if reg.link(&b.ty, l).is_some_and(|d| d.role == Role::Forward) {
                        queue.extend(ts.iter().cloned());
                    }
                }
            }
            Ok(json!({ "base": base, "blocks": blocks, "truncated": truncated }))
        }),
    )?;
    r.function(
        decl(
            "acf:push",
            "Write pulled blocks back: create or replace them by key, refused if the file changed since the pull (`base`) or if the result is invalid.",
            vec![
                file_param(),
                Param::required("blocks", ParamType::Text, "JSON: one block or an array."),
                Param::required("base", ParamType::Text, "The `base` the pull returned."),
                Param::optional("note", ParamType::Text, "Why: recorded with the change in the file's change log (`<name>.changes.jsonl`)."),
            ],
            "{ file, encoding, revision, blocks }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let blocks = blocks_arg(a)?;
            edit(
                ctx,
                text(a, "file").unwrap_or_default(),
                text(a, "base"),
                Actor::Call("acf:push".into()),
                text(a, "note"),
                Edit::Upsert {
                    blocks,
                    roots: vec![],
                },
            )
        }),
    )?;
    r.function(
        decl(
            "acf:set",
            "Create or replace blocks by key (and add roots); refused if the result is invalid. The file keeps its encoding; a JSON file stays one block per line.",
            vec![
                file_param(),
                Param::required("blocks", ParamType::Text, "JSON: one block or an array."),
                Param::optional("roots", ParamType::List, "Also make these keys roots."),
                Param::optional("base", ParamType::Text, "Refuse unless the file is still the one with this `base` (from `acf:info` or `acf:pull`)."),
                Param::optional("note", ParamType::Text, "Why: recorded with the change in the file's change log (`<name>.changes.jsonl`)."),
            ],
            "{ file, encoding, revision, blocks }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let blocks = blocks_arg(a)?;
            edit(
                ctx,
                text(a, "file").unwrap_or_default(),
                text(a, "base"),
                Actor::Call("acf:set".into()),
                text(a, "note"),
                Edit::Upsert {
                    blocks,
                    roots: list(a, "roots"),
                },
            )
        }),
    )?;
    r.function(
        decl(
            "acf:remove",
            "Remove blocks (and their roots entries) by key; refused while other blocks still link to them.",
            vec![
                file_param(),
                Param::required("keys", ParamType::List, "Keys to remove (`a,b`)."),
                Param::optional("base", ParamType::Text, "Refuse unless the file is still the one with this `base`."),
                Param::optional("note", ParamType::Text, "Why: recorded with the change in the file's change log (`<name>.changes.jsonl`)."),
            ],
            "{ file, encoding, revision, blocks }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            edit(
                ctx,
                text(a, "file").unwrap_or_default(),
                text(a, "base"),
                Actor::Call("acf:remove".into()),
                text(a, "note"),
                Edit::Remove {
                    keys: list(a, "keys"),
                },
            )
        }),
    )?;
    r.function(
        decl(
            "acf:convert",
            "Write an ACF in the other encoding (or the one named) to a new file; never in place before the cutover.",
            vec![
                file_param(),
                Param::required("out", ParamType::Path, "Where to write it."),
                Param::optional("to", ParamType::Text, "`binary` or `json` (default: the other one)."),
            ],
            "{ file, out, to, bytes }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let path = ctx.path(text(a, "file").unwrap_or_default());
            let out = ctx.path(text(a, "out").unwrap_or_default());
            convert(ctx, &path, &out, text(a, "to")).map(|(to, bytes)| {
                json!({ "file": path, "out": out, "to": to, "bytes": bytes.len() })
            })
        }),
    )?;
    Ok(())
}

/// The bytes of `path` in the other encoding (or `to`), written to `out`; never in place.
/// Returns the encoding written and the bytes.
pub fn convert(
    ctx: &Context,
    path: &Path,
    out: &Path,
    to: Option<&str>,
) -> Result<(String, Vec<u8>), String> {
    if out == path {
        return Err(
            "give another `out`: ACFs are not converted in place until the cutover (ADR 0019)"
                .into(),
        );
    }
    let (to, bytes) = encode_as(ctx, path, to)?;
    std::fs::write(out, &bytes).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok((to, bytes))
}

/// `path` encoded as `to` (default: the other encoding), in memory.
pub fn encode_as(
    ctx: &Context,
    path: &Path,
    to: Option<&str>,
) -> Result<(String, Vec<u8>), String> {
    let reg = &ctx.plugins.registry;
    let packs = ctx.plugins.pack_identities();
    let m = Mount::open(path, reg, &packs)?;
    let to = to.unwrap_or(match m.encoding {
        Encoding::Json => "binary",
        Encoding::Binary => "json",
    });
    let bytes = match to {
        "binary" => {
            let mut binary = m.clone();
            binary.encoding = Encoding::Binary;
            binary.prepare_save(reg, &packs)?.bytes
        }
        "json" => pw_core::edit::canonical(&m.acf).into_bytes(),
        other => return Err(format!("to `{other}`: expected binary or json")),
    };
    Ok((to.to_owned(), bytes))
}

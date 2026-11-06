//! ACF files' foundation functions (H1: one session owner; design `patchscript-acf-runtime.md`
//! §1): `acf:info`, `get`, `find`, `walk`, `links`, `pull`, `push`, `set`, `remove` and
//! `convert`, registered by the IDE itself, so the CLI, PatchScript and agents reach them with no
//! native plugin loaded. Reads see what this process sees: a running script's candidate (S0),
//! else the file's open session ([`sessions`]), else the file. Writes go through that one
//! session per file and save two-phase. Walks, finds and pulls are bounded and say when they were cut (rule 6). The names
//! are reserved ([`RESERVED`]): a plugin registering one is reported (`plugin.function-reserved`) and
//! keeps the rest of what it registers, so the `acf` plugin's renderers load either way.

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::OnceLock;

use pw_core::acf::{Block, ConceptFile};
use pw_core::document::Document;
use pw_core::present::Presenter;
use pw_core::registry::{Registry, Role};
use pw_core::view::BlockRef;
use pw_store::changes::Actor;
use pw_store::mount::{mounts_for, Edit, Mount, Sessions, View};
use serde_json::{json, Value};

use crate::{list, text, Args, Context, Effects, FunctionDecl, Param, ParamType, Registrar};

/// The host's functions in the `acf:`, `architecture:` and `influence:` namespaces: no plugin may
/// register these names.
pub const RESERVED: &[&str] = &[
    "architecture:crossings",
    "architecture:island",
    "architecture:systems",
    "architecture:status",
    "architecture:context",
    "acf:info",
    "acf:get",
    "acf:find",
    "acf:walk",
    "acf:links",
    "acf:pull",
    "acf:push",
    "acf:set",
    "acf:note",
    "acf:tags",
    "acf:tag",
    "acf:remove",
    "acf:convert",
    "acf:move",
    "acf:copy",
    // Influence proposals (ADR 0022): the IDE's own, like the ACF functions.
    "influence:list",
    "influence:wait",
    "influence:request",
    "influence:take",
    "influence:answer",
    "influence:get",
    "influence:check",
    "influence:propose",
    "influence:comment",
    "influence:decide",
    "influence:reject",
    "influence:supersede",
    "influence:init",
    "influence:delegate",
    "influence:revoke",
    "influence:apply",
    "influence:recover",
];

/// Most blocks a walk visits, a find returns or a subtree pull carries.
pub const MAX_RESULTS: usize = 10_000;
/// Deepest walk.
pub const MAX_DEPTH: u64 = 64;

/// This process's sessions: one per file, shared by every writer in it.
/// Every document read as rows in this process (ADR 0030).
pub fn documents() -> &'static pw_store::mount::Documents {
    static DOCUMENTS: OnceLock<pw_store::mount::Documents> = OnceLock::new();
    DOCUMENTS.get_or_init(Default::default)
}

pub fn sessions() -> &'static Sessions {
    static SESSIONS: OnceLock<Sessions> = OnceLock::new();
    SESSIONS.get_or_init(Sessions::new)
}

/// The document at `path` as a read sees it: a running script's candidate (S0), else the open
/// session's revision, else the file.
pub fn current(path: &Path, reg: &Registry) -> Result<View, String> {
    if plan_path(path).exists() {
        return Err(format!(
            "{}: a move of this file is unfinished; any acf:* edit, or acf:move again, finishes it",
            path.display()
        ));
    }
    let v = sessions().read(path, reg)?;
    match crate::candidate::of(path) {
        Some(doc) => Ok(View::of(path, doc?, v.bytes)),
        None => Ok(v),
    }
}

/// The snapshot a plugin reads at `path`, as [`current`] sees it, with no bytes to carry: a plain
/// file with no open session stays out of the session table.
pub fn shared(
    path: &Path,
    reg: &Registry,
    session: u64,
) -> Result<std::sync::Arc<Document>, String> {
    if let Some(doc) = crate::candidate::of(path) {
        return doc;
    }
    if plan_path(path).exists() {
        return Err(format!(
            "{}: a move of this file is unfinished",
            path.display()
        ));
    }
    if let Some(v) = sessions().open_view(path) {
        return Ok(v.acf);
    }
    documents().open(path, reg, session)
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
        shares: None,
        handle: None,
        highlights: vec![],
        output: None,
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
        .and_then(|v| v.as_u64())
        .unwrap_or(default)
        .min(max)
}

fn view(ctx: &Context, a: &Args) -> Result<View, String> {
    current(
        &ctx.path(text(a, "file").unwrap_or_default()),
        &ctx.plugins.registry,
    )
}

fn block_json(b: BlockRef<'_>) -> Value {
    serde_json::to_value(b).unwrap_or(Value::Null)
}

/// Blocks given as JSON text: one block or an array.
/// The pending influence proposals a write took into account (ADR 0022 D10).
pub fn considered_param() -> Param {
    Param::optional(
        "considered",
        ParamType::List,
        "Pending influence proposals this write decided on, as `proposal@revision:decision` (ADR 0022): required for each one the write touches.",
    )
}

pub fn considered(a: &Args) -> Result<Vec<pw_store::influence::Consideration>, String> {
    list(a, "considered")
        .iter()
        .map(|c| pw_store::influence::Consideration::parse(c))
        .collect()
}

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

/// Refused unless the session's file is still the one pulled with fingerprint text `base`.
/// Against the session's own baseline, after any reopen (P1): a push over a file that changed
/// since its pull is a conflict even when the session followed the change.
pub(crate) fn check_base(m: &Mount, path: &Path, base: Option<&str>) -> Result<(), String> {
    if let Some(base) = base {
        let now = pw_store::changes::fingerprint_text(m.fingerprint());
        if base != now {
            return Err(format!(
                "conflict: {} changed since it was pulled (base {base}, now {now})",
                path.display()
            ));
        }
    }
    Ok(())
}

/// Admission of a change of blocks `keys` of the ACF at `path` against pending proposals (ADR
/// 0022 D10), read from disk (never through the session table, which the caller holds). The
/// edits ACF itself takes none; a configured edits ACF that is missing refuses.
pub(crate) fn admit_here(
    ws: &pw_store::workspace::Workspace,
    path: &Path,
    keys: &std::collections::BTreeSet<String>,
    considered: &[pw_store::influence::Consideration],
    except: Option<&str>,
) -> Result<(), String> {
    if ws.is_edits_acf(path) {
        return Ok(());
    }
    let all = pw_store::influence::proposals(ws)?;
    pw_store::influence::admit_acf(&all, &ws.acf_identity(path), keys, considered, except)
}

fn invalid(d: Vec<pw_core::registry::Diagnostic>) -> String {
    format!(
        "the edit would make the ACF invalid: {}",
        d.iter()
            .map(|x| format!("{} {}: {}", x.rule, x.subject, x.message))
            .collect::<Vec<_>>()
            .join("; ")
    )
}

/// Bytes of a note's text.
pub const MAX_NOTE_BYTES: usize = 4096;

/// A note's stamps, set here and never taken from the caller (N1): `author` is the caller,
/// `updated` now, `created` kept (or now), `status` `current` unless the edit sets it. An
/// unchanged note is left alone.
pub(crate) fn stamp_notes(reg: &Registry, acf: &Document, e: Edit) -> Result<Edit, String> {
    let Edit::Upsert { mut blocks, roots } = e else {
        return Ok(e);
    };
    let now = pw_store::influence::utc(pw_store::changes::now_ms());
    for b in blocks
        .iter_mut()
        .filter(|b| reg.matches(&b.ty, pw_core::registry::NOTE))
    {
        let old = acf.blocks().find(|x| x.id == b.id);
        let bytes = b
            .fields
            .get("text")
            .and_then(|v| v.as_str())
            .map_or(0, str::len);
        if bytes > MAX_NOTE_BYTES {
            return Err(format!(
                "note `{}`: {bytes} bytes, over the {MAX_NOTE_BYTES}-byte bound",
                b.id
            ));
        }
        // Everything but the host's own stamps: a new `class` or `doc` is a change too.
        let payload = |f: &serde_json::Map<String, Value>| {
            let mut f = f.clone();
            for k in ["author", "created", "updated"] {
                f.remove(k);
            }
            f
        };
        let old = old.map(|o| o.to_block());
        if let Some(o) = old
            .as_ref()
            .filter(|o| payload(&o.fields) == payload(&b.fields))
        {
            b.fields = o.fields.clone();
            continue;
        }
        let created = old
            .as_ref()
            .and_then(|o| o.fields.get("created"))
            .cloned()
            .unwrap_or_else(|| json!(now));
        b.fields.insert("created".into(), created);
        b.fields.insert("updated".into(), json!(now));
        b.fields
            .insert("author".into(), json!(crate::influence::caller()));
        b.fields.entry("status").or_insert_with(|| json!("current"));
    }
    Ok(Edit::Upsert { blocks, roots })
}

/// The tag blocks a name or key could mean, when it's a name more than one root declares: tags
/// are per root, so `legacy` here and `legacy` there are different tags.
fn ambiguous_tag(v: &View, reg: &Registry, tag: &str) -> Vec<String> {
    if v.get(tag).is_some() {
        return Vec::new();
    }
    let same: Vec<String> = v
        .acf
        .blocks()
        .filter(|b| reg.matches(b.ty, pw_core::registry::TAG) && b.name == Some(tag))
        .map(|b| b.id.to_owned())
        .collect();
    if same.len() > 1 {
        same
    } else {
        Vec::new()
    }
}

/// `block.notes-bound`: refused when `acf` would have too many notes of one kind on a block.
pub(crate) fn notes_bound(acf: &Document) -> Vec<pw_core::registry::Diagnostic> {
    let by_id: BTreeMap<&str, BlockRef<'_>> = acf.blocks().map(|b| (b.id, b)).collect();
    let mut out = Vec::new();
    for b in acf.blocks() {
        let Some(notes) = b.links.get("notes") else {
            continue;
        };
        if notes.len() <= pw_core::acf::MAX_NOTES_PER_KIND {
            continue;
        }
        let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
        for n in notes {
            if let Some(x) = by_id.get(n) {
                *kinds.entry(x.ty).or_default() += 1;
            }
        }
        for (k, n) in kinds {
            if n > pw_core::acf::MAX_NOTES_PER_KIND {
                out.push(pw_core::registry::Diagnostic {
                    rule: "block.notes-bound",
                    subject: b.id.to_owned(),
                    message: format!(
                        "{n} `{k}` notes, over the {} on one block: close some",
                        pw_core::acf::MAX_NOTES_PER_KIND
                    ),
                });
            }
        }
    }
    out
}

/// Whether `b` carries the tag `tag` (a tag block's key or name).
fn tagged(v: &View, b: BlockRef<'_>, tag: &str) -> bool {
    b.links.get("tags").is_some_and(|ts| {
        ts.iter()
            .any(|t| t == tag || v.get(t).and_then(|x| x.name) == Some(tag))
    })
}

/// What one ACF transaction checks besides validity.
#[derive(Default)]
pub(crate) struct Guard<'a> {
    /// The fingerprint text a pull returned.
    pub base: Option<&'a str>,
    /// SHA-256 of the bytes the change was made against (an Apply's anchor): checked inside the
    /// session, so what was checked is what is replaced.
    pub digest: Option<&'a str>,
    pub considered: &'a [pw_store::influence::Consideration],
    /// The proposal being applied (its own anchor needs no consideration).
    pub except: Option<&'a str>,
}

/// One transaction on the ACF at `path`: inside its session, the guard is checked, `build` makes
/// the whole candidate from the current document, it is admitted against pending proposals and
/// in one step (blocks, removals and roots together), `before_save` runs (an Apply's durable
/// record), and it is saved. Nothing is half-applied: a failure leaves the file as it was.
pub(crate) fn transact(
    ctx: &Context,
    path: &Path,
    g: Guard<'_>,
    actor: Actor,
    note: Option<&str>,
    build: impl FnOnce(&ConceptFile) -> Result<ConceptFile, String>,
    before_save: impl FnOnce(&Document) -> Result<(), String>,
) -> Result<Value, String> {
    let reg = &ctx.plugins.registry;
    let packs = ctx.plugins.pack_identities();
    let ws = ctx.workspace;
    let (mut done, log) = sessions().edit(path, reg, actor, note, |m: &mut Mount| {
        check_base(m, path, g.base)?;
        if let Some(d) = g.digest {
            let now = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            if m.dirty() || pw_store::influence::digest(&now) != d {
                return Err(format!(
                    "{} changed since the change was made: rebase it (a new revision) first",
                    path.display()
                ));
            }
        }
        let before = m.acf.to_concept_file();
        let candidate = build(&before)?;
        let keys = pw_store::influence::changed_keys(&before, &candidate);
        admit_here(ws, path, &keys, g.considered, g.except)?;
        m.admit(m.revision, candidate, reg, |acf: &Document| {
            let mut d = acf.validate_mounted(reg, &mounts_for(ws, acf, reg));
            d.extend(notes_bound(acf));
            d
        })
        .map_err(invalid)?;
        before_save(&m.acf)?;
        m.save(ws, reg, &packs)?;
        Ok(json!({
            "file": path, "revision": m.revision, "blocks": m.acf.len(),
        }))
    })?;
    if let Some(e) = log {
        done["changeLog"] = json!(e);
    }
    Ok(done)
}

/// Apply one edit through the file's session, validated against the block model (with the
/// repositories its links reach), and save; the change is logged beside the file (L1) as made
/// by `actor`, with `note` (why) when given. With `base`, refused unless the file is still the
/// one pulled. Returns the revision saved.
///
/// An edit of blocks a pending influence proposal anchors (ADR 0022 D10) is refused unless
/// `considered` names that proposal's current revision. A person's edit with influence editing
/// on splits into what lands directly and a proposal ([`crate::influence::person_edit`]); a
/// person's direct edit is entered in the save log.
#[allow(clippy::too_many_arguments)]
pub fn edit(
    ctx: &Context,
    file: &str,
    base: Option<&str>,
    actor: Actor,
    note: Option<&str>,
    e: Edit,
    considered: &[pw_store::influence::Consideration],
) -> Result<Value, String> {
    let path = ctx.path(file);
    finish_move(ctx, &path)?;
    if crate::influence::takes_influence(ctx, &path)? {
        return crate::influence::person_edit(ctx, file, base, actor, note, e, considered);
    }
    let reg = &ctx.plugins.registry;
    let packs = ctx.plugins.pack_identities();
    let ws = ctx.workspace;
    let before = crate::influence::logs_saves(ctx, &path)
        .then(|| std::fs::read(&path).ok())
        .flatten();
    let (mut done, log) = sessions().edit(&path, reg, actor, note, |m: &mut Mount| {
        check_base(m, &path, base)?;
        let e = stamp_notes(reg, &m.acf, e)?;
        let keys: std::collections::BTreeSet<String> = match &e {
            Edit::Upsert { blocks, roots } => blocks
                .iter()
                .map(|b| b.id.to_owned())
                .chain(roots.iter().cloned())
                .collect(),
            Edit::Remove { keys } => keys.iter().cloned().collect(),
        };
        admit_here(ws, &path, &keys, considered, None)?;
        m.apply(m.revision, e, reg, |acf: &Document| {
            let mut d = acf.validate_mounted(reg, &mounts_for(ws, acf, reg));
            d.extend(notes_bound(acf));
            d
        })
        .map_err(invalid)?;
        m.save(ws, reg, &packs)?;
        Ok(json!({
            "file": path, "revision": m.revision, "blocks": m.acf.len(),
        }))
    })?;
    if let Some(e) = log {
        done["changeLog"] = json!(e);
    }
    if let Some(before) = before {
        crate::influence::log_direct(ctx, &path, &before);
    }
    Ok(done)
}

/// Register the foundation functions (the built-in `patchwork` plugin calls this).
pub fn register(r: &mut Registrar) -> Result<(), String> {
    r.function(
        decl(
            "acf:info",
            "An ACF at a glance: its size, blocks by type, roots, and (binary) the plugins it was written with and its locked types.",
            vec![file_param()],
            "{ bytes, base, blocks, roots, types, plugins, locked, notes }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let path = ctx.path(text(a, "file").unwrap_or_default());
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let v = view(ctx, a)?;
            let mut types: BTreeMap<&str, usize> = BTreeMap::new();
            for b in v.acf.blocks() {
                *types.entry(b.ty).or_default() += 1;
            }
            let d = pw_core::encoding::decode(&bytes, Some(&ctx.plugins.registry))
                .map_err(|d| format!("{d:?}"))?;
            let mut notes = d.notes.clone();
            notes.extend(pw_core::encoding::pack_notes(
                &d,
                &ctx.plugins.pack_identities(),
            ));
            let plugins = d.plugins
                            .iter()
                            .map(|p| json!({ "id": p.id, "version": p.pack.version, "byteLength": p.pack.byte_length }))
                            .collect::<Vec<_>>();
            let locked = d.locked;
            Ok(json!({
                "file": path, "bytes": bytes.len(),
                "base": format!("{:016x}", pw_store::files::fingerprint(&bytes)),
                "blocks": v.acf.len(), "roots": v.acf.roots(), "types": types,
                "plugins": plugins, "locked": locked, "notes": notes,
            }))
        }),
    )?;
    r.function(
        decl(
            "acf:get",
            "One block by key: its type, name, fields and links, how it reads (`presentation`: its template, tags, notes and open work, as every view shows them), and the blocks that link to it.",
            vec![
                file_param(),
                Param::required("key", ParamType::Text, "The block's key (its id)."),
            ],
            "{ block, label, classification, presentation, incoming: List<{ from, label }> }",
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
            Ok(json!({
                "block": block_json(b),
                "label": ctx.plugins.registry.label(b),
                "classification": crate::builtin::classification(&ctx.plugins.registry, b),
                "presentation": Presenter::new(&ctx.plugins.registry, &v.acf).view(b),
                "incoming": incoming
            }))
        }),
    )?;
    r.function(
        decl(
            "acf:find",
            "Blocks whose key, name or type contains the query (case-insensitive), in file order; bounded.",
            vec![
                file_param(),
                Param::optional("query", ParamType::Text, "Text to look for (default: every block)."),
                Param::optional("tag", ParamType::Text, "Only blocks carrying this tag (its key or name)."),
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
            for b in v.acf.blocks() {
                let name = b.name.unwrap_or_default();
                if [b.id, name, b.ty]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&q))
                    && text(a, "tag").is_none_or(|t| tagged(&v, b, t))
                {
                    if hits.len() == max {
                        truncated = true;
                        break;
                    }
                    hits.push(json!({ "key": b.id, "type": b.ty, "name": b.name }));
                }
            }
            let reg = &ctx.plugins.registry;
            let ambiguous = text(a, "tag").map(|t| ambiguous_tag(&v, reg, t)).unwrap_or_default();
            let mut out = json!({ "hits": hits, "truncated": truncated });
            if !ambiguous.is_empty() {
                out["ambiguous"] = json!(ambiguous);
            }
            Ok(out)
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
                Param::optional("tag", ParamType::Text, "Report only blocks carrying this tag (the walk still passes through the others)."),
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
                None => v.acf.roots().into_iter().map(str::to_owned).collect(),
            };
            let follow = |key: &str, label: &str| {
                let Some(b) = v.acf.get(key) else {
                    return false;
                };
                match reg.link(b.ty, label) {
                    Some(decl) if kinds.is_empty() => decl.role == Role::Forward,
                    Some(decl) => kinds.contains(&decl.kind),
                    None => false,
                }
            };
            let walked = pw_core::traversal::walk(
                starts.iter().map(String::as_str),
                |k| pw_core::traversal::links_in(&v.acf, k),
                follow,
                pw_core::traversal::Bounds {
                    visits: max,
                    edges: usize::MAX,
                    depth: depth as usize,
                },
                true,
            );
            let truncated = walked.stopped.is_some();
            let tag = text(a, "tag");
            let visits: Vec<Value> = walked
                .visits
                .iter()
                .filter(|x| tag.is_none_or(|t| v.get(&x.key).is_some_and(|b| tagged(&v, b, t))))
                .map(|x| json!({ "key": x.key, "depth": x.depth, "from": x.from, "label": x.label }))
                .collect();
            let ambiguous = text(a, "tag").map(|t| ambiguous_tag(&v, reg, t)).unwrap_or_default();
            let mut out = json!({ "visits": visits, "truncated": truncated });
            if !ambiguous.is_empty() {
                out["ambiguous"] = json!(ambiguous);
            }
            Ok(out)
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
                return Ok(json!({ "base": base, "acf": &*v.acf, "truncated": false }));
            };
            let root = v.get(key).ok_or_else(|| format!("no block `{key}`"))?;
            if a.get("subtree").and_then(|v| v.as_bool()) != Some(true) {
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
                    if reg.link(b.ty, l).is_some_and(|d| d.role == Role::Forward) {
                        queue.extend(ts.iter().map(str::to_owned));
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
                considered_param(),
            ],
            "{ file, revision, blocks }",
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
                &considered(a)?,
            )
        }),
    )?;
    r.function(
        decl(
            "acf:set",
            "Create or replace blocks by key (and add roots); refused if the result is invalid. ",
            vec![
                file_param(),
                Param::required("blocks", ParamType::Text, "JSON: one block or an array."),
                Param::optional("roots", ParamType::List, "Also make these keys roots."),
                Param::optional("base", ParamType::Text, "Refuse unless the file is still the one with this `base` (from `acf:info` or `acf:pull`)."),
                Param::optional("note", ParamType::Text, "Why: recorded with the change in the file's change log (`<name>.changes.jsonl`)."),
                considered_param(),
            ],
            "{ file, revision, blocks }",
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
                &considered(a)?,
            )
        }),
    )?;
    r.function(
        decl(
            "acf:tags",
            "The tags this ACF registers: a repository defines its own, so read these first and query by key. Each with its description, root, lifecycle role if any, and how many blocks carry it. A tag with a role changes checks on those blocks.",
            vec![Param::optional("file", ParamType::Path, "The ACF (default: the Work Space's).")],
            "{ tags: List<{ key, name, description, root, lifecycle, blocks }> }",
            Effects::Read,
        )
        .with_output(json!({
            "type": "object",
            "required": ["tags"],
            "properties": { "tags": { "type": "array", "items": {
                "type": "object",
                "required": ["key"],
                "properties": {
                    "key": { "type": "string" },
                    "blocks": { "type": "integer" },
                },
            }}},
        })),
        Box::new(|ctx: &Context, a: &Args| {
            let v = match text(a, "file") {
                Some(f) => current(&ctx.path(f), &ctx.plugins.registry)?,
                None => current(ctx.workspace.acf.as_deref().ok_or_else(|| {
                    crate::Failure::new("workspace.no-acf", "this Work Space names no ACF")
                        .recovery("pass `file`")
                        .text()
                })?, &ctx.plugins.registry)?,
            };
            let reg = &ctx.plugins.registry;
            let field = |b: BlockRef<'_>, k: &str| b.fields.get(k).map_or(Value::Null, |v| v.to_json());
            let tags: Vec<Value> = v
                .acf
                .blocks()
                .filter(|t| reg.matches(t.ty, pw_core::registry::TAG))
                .take(MAX_RESULTS)
                .map(|t| {
                    let n = v
                        .acf
                        .blocks()
                        .filter(|b| b.links.get("tags").is_some_and(|l| l.contains(t.id)))
                        .count();
                    json!({
                        "key": t.id, "name": t.name, "description": field(t, "description"),
                        "root": field(t, "root"), "lifecycle": field(t, "lifecycle"), "blocks": n,
                    })
                })
                .collect();
            Ok(json!({ "tags": tags }))
        }),
    )?;
    r.function(
        decl(
            "acf:note",
            "Write a block's note (N1): its Summary, Intent or Reason, or a plugin's own note kind, as a block of its own owned by the block, keyed `<block>.<kind>`. Its author and times are set here. Lands at once even with influence editing on: notes are context.",
            vec![
                file_param(),
                Param::required("block", ParamType::Text, "The block it is on."),
                Param::required("kind", ParamType::Text, "summary, intent, reason, or a note type's qualified id."),
                Param::optional("text", ParamType::Text, "The note (at most 4 KiB)."),
                Param::optional("slug", ParamType::Text, "Names one of several notes of a kind: its key is `<block>.<kind>.<slug>`."),
                Param::optional("fields", ParamType::Text, "JSON object of the note type's other fields."),
                Param::optional("remove", ParamType::Bool, "Delete the note and its owning link, in one step. Needs `resolution`."),
                Param::optional("resolution", ParamType::Text, "Why it's closed. Recorded as a receipt with `evidence`.").one_of(&["fixed", "duplicate", "not-required", "withdrawn"]),
                Param::optional("evidence", ParamType::List, "What supports the resolution (commits, tests, assessments)."),
                Param::optional("status", ParamType::Text, "draft, current, stale or superseded."),
                Param::optional("note", ParamType::Text, "Why: recorded with the change."),
                considered_param(),
            ],
            "{ file, key, revision }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let reg = &ctx.plugins.registry;
            let file = text(a, "file").unwrap_or_default();
            let owner = text(a, "block").unwrap_or_default();
            let kind = text(a, "kind").unwrap_or_default();
            let full = if kind.contains('.') {
                kind.to_owned()
            } else {
                format!("core.{kind}")
            };
            let Some((ty, template)) = reg.note_kind(&full) else {
                return Err(format!("`{full}` is not a note type"));
            };
            let (ty, template) = (ty.to_owned(), template.map(str::to_owned));
            let v = view(ctx, a)?;
            let mut o = v.get(owner).ok_or_else(|| format!("no block `{owner}`"))?.to_block();
            let short = full.rsplit('.').next().unwrap_or(&full);
            let key = match text(a, "slug") {
                Some(s) => format!("{owner}.{short}.{s}"),
                None => format!("{owner}.{short}"),
            };
            if a.get("remove").and_then(|v| v.as_bool()).unwrap_or(false) {
                let resolution = match text(a, "resolution") {
                    Some(r @ ("fixed" | "duplicate" | "not-required" | "withdrawn")) => r,
                    _ => {
                        return Err(
                            "closing a note needs `resolution`: fixed, duplicate, not-required or withdrawn"
                                .into(),
                        )
                    }
                };
                let path = ctx.path(file);
                let k = key.clone();
                let closing = v.get(&key).map(|b| b.to_block());
                let mut done = transact(
                    ctx,
                    &path,
                    Guard {
                        considered: &considered(a)?,
                        ..Guard::default()
                    },
                    Actor::Call("acf:note".into()),
                    text(a, "note"),
                    move |acf| {
                        let mut c = acf.clone();
                        if !c.blocks.iter().any(|b| b.id == k) {
                            return Err(format!("no note `{k}`"));
                        }
                        c.blocks.retain(|b| b.id != k);
                        for b in &mut c.blocks {
                            if let Some(n) = b.links.get_mut("notes") {
                                n.retain(|x| *x != k);
                                if n.is_empty() {
                                    b.links.remove("notes");
                                }
                            }
                        }
                        Ok(c)
                    },
                    |_| Ok(()),
                )?;
                done["removed"] = json!(key);
                // A receipt: the change log truncates, and can't tell `fixed` from `withdrawn`.
                let receipt = json!({
                    "kind": "closed", "at": pw_store::influence::utc(pw_store::changes::now_ms()),
                    "key": key, "resolution": resolution, "actor": crate::influence::author(),
                    "evidence": list(a, "evidence"), "note": closing,
                    "base": base_of(&path).ok(),
                });
                if let Err(e) = pw_store::siblings::append_receipt(&path, &receipt) {
                    done["receiptNotWritten"] = json!(e);
                }
                return Ok(done);
            }
            let mut fields = v.get(&key).map(|n| n.to_block().fields).unwrap_or_default();
            match text(a, "text") {
                Some(t) => {
                    fields.insert("text".into(), json!(t));
                }
                None if !fields.contains_key("text") && full.starts_with("core.") => {
                    return Err(format!("`{full}` needs its `text`"));
                }
                None => {}
            }
            if let Some(t) = text(a, "fields") {
                let extra: serde_json::Map<String, Value> =
                    serde_json::from_str(t).map_err(|e| format!("fields: {e}"))?;
                fields.extend(extra);
            }
            if let Some(s) = text(a, "status") {
                fields.insert("status".into(), json!(s));
            }
            let n = Block {
                id: key.clone(),
                ty,
                template,
                name: None,
                fields,
                links: Default::default(),
            };
            let notes = o.links.entry("notes".into()).or_default();
            if !notes.contains(&key) {
                notes.push(key.clone());
            }
            let mut done = edit(
                ctx,
                file,
                None,
                Actor::Call("acf:note".into()),
                text(a, "note"),
                Edit::Upsert {
                    blocks: vec![n, o],
                    roots: vec![],
                },
                &considered(a)?,
            )?;
            done["key"] = json!(key);
            Ok(done)
        }),
    )?;
    r.function(
        decl(
            "acf:tag",
            "Apply a tag to a block, or take it off (T1): the block's `tags` link to a `core.tag` block. Lands at once even with influence editing on, and is in the change log.",
            vec![
                file_param(),
                Param::required("block", ParamType::Text, "The block."),
                Param::required("tag", ParamType::Text, "The tag block's key."),
                Param::optional("remove", ParamType::Bool, "Take it off."),
                Param::optional("note", ParamType::Text, "Why: recorded with the change."),
                considered_param(),
            ],
            "{ file, revision }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let file = text(a, "file").unwrap_or_default();
            let (key, tag) = (
                text(a, "block").unwrap_or_default(),
                text(a, "tag").unwrap_or_default(),
            );
            let v = view(ctx, a)?;
            if !v
                .get(tag)
                .is_some_and(|t| ctx.plugins.registry.matches(t.ty, pw_core::registry::TAG))
            {
                return Err(format!("no tag `{tag}`: declare a `core.tag` block first"));
            }
            let mut b = v.get(key).ok_or_else(|| format!("no block `{key}`"))?.to_block();
            let tags = b.links.entry("tags".into()).or_default();
            tags.retain(|t| t != tag);
            if !a.get("remove").and_then(|v| v.as_bool()).unwrap_or(false) {
                tags.push(tag.to_owned());
            }
            if tags.is_empty() {
                b.links.remove("tags");
            }
            edit(
                ctx,
                file,
                None,
                Actor::Call("acf:tag".into()),
                text(a, "note"),
                Edit::Upsert {
                    blocks: vec![b],
                    roots: vec![],
                },
                &considered(a)?,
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
                considered_param(),
            ],
            "{ file, revision, blocks }",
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
                &considered(a)?,
            )
        }),
    )?;
    r.function(
        decl(
            "acf:convert",
            "Export an ACF as its JSON projection, or import a JSON projection as a binary ACF, to a new file.",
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
    r.function(
        decl(
            "acf:move",
            "Move an ACF with everything kept about it: its change log, Endpoint baseline and binding history (rekeyed to the new path). Refused when anything is at the target; an interrupted move is finished by the next acf:* call on either path.",
            vec![
                file_param(),
                Param::required("to", ParamType::Path, "Its new path (ends in .acf)."),
                Param::optional("note", ParamType::Text, "Why: recorded in the change log."),
            ],
            "{ file, from, moved }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let from = ctx.path(text(a, "file").unwrap_or_default());
            let to = ctx.path(text(a, "to").unwrap_or_default());
            move_acf(ctx, &from, &to, Actor::Call("acf:move".into()), text(a, "note"))
        }),
    )?;
    r.function(
        decl(
            "acf:copy",
            "Copy an ACF as a new one with its own identity: its own change log (starting from where it came from), a copy of the Endpoint baseline and of the binding history (rekeyed). Refused when anything is at the target.",
            vec![
                file_param(),
                Param::required("to", ParamType::Path, "The copy's path (ends in .acf)."),
                Param::optional("note", ParamType::Text, "Why: recorded in the copy's change log."),
            ],
            "{ file, from, copied }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let from = ctx.path(text(a, "file").unwrap_or_default());
            let to = ctx.path(text(a, "to").unwrap_or_default());
            copy_acf(ctx, &from, &to, Actor::Call("acf:copy".into()), text(a, "note"))
        }),
    )?;
    Ok(())
}

/// A move in progress (M1), written beside both ends before anything moves and removed after:
/// whoever next touches either path finishes it (a move is only ever rolled forward, since the
/// plan names every file it moves).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct MovePlan {
    from: std::path::PathBuf,
    to: std::path::PathBuf,
}

fn plan_path(acf: &Path) -> std::path::PathBuf {
    let name = acf
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    acf.with_file_name(format!(".{name}.patchwork-move"))
}

/// Refused for a file in a read-only reference root (as a save is).
fn writable(ctx: &Context, path: &Path) -> Result<(), String> {
    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let owner = ctx.workspace.owner_of(&abs).or_else(|| {
        abs.parent()
            .and_then(|p| p.canonicalize().ok())
            .and_then(|p| ctx.workspace.owner_of(&p))
    });
    match owner {
        Some(r) if r.read_only || r.role == pw_store::workspace::Role::Reference => Err(format!(
            "{} is in the read-only reference root `{}`",
            path.display(),
            r.id
        )),
        _ => Ok(()),
    }
}

/// Where `acf`'s binding history is: under its home root, by its identity.
fn history_of(ctx: &Context, acf: &Path) -> Option<(std::path::PathBuf, String)> {
    let ws = ctx.workspace;
    let root = ws.code_root(acf)?.path.clone();
    let id = ws.acf_identity(acf);
    Some((pw_store::siblings::binding_history(&root, &id), id))
}

fn log_entry(acf: &Path, actor: &Actor, note: Option<&str>, change: pw_store::changes::Change) {
    let fingerprint = std::fs::read(acf)
        .map(|b| pw_store::changes::fingerprint_text(pw_store::files::fingerprint(&b)))
        .unwrap_or_default();
    let entry = pw_store::changes::Entry {
        v: pw_store::changes::LOG_VERSION,
        at: pw_store::changes::now_ms(),
        actor: actor.clone(),
        revision: (0, 0),
        fingerprint,
        changes: vec![change],
        truncated: 0,
        unknown: false,
        note: note.map(str::to_owned),
    };
    if let Err(e) = pw_store::changes::append(acf, &entry) {
        eprintln!("[changes] {e}");
    }
}

/// Carry each of `plan`'s files that has not moved yet, then the ACF, then log the move as done
/// and remove the plan. Every step is skipped when already done, so a move interrupted anywhere
/// finishes the same way. Returns what moved.
fn carry(
    ctx: &Context,
    plan: &MovePlan,
    actor: &Actor,
    note: Option<&str>,
) -> Result<Value, String> {
    let (from, to) = (&plan.from, &plan.to);
    let mut moved = Vec::new();
    for (a, b) in pw_store::siblings::beside(from)
        .into_iter()
        .zip(pw_store::siblings::beside(to))
    {
        if a.exists() && !b.exists() {
            std::fs::rename(&a, &b).map_err(|e| format!("{}: {e}", a.display()))?;
            moved.push(json!(b));
        }
    }
    // The history is keyed by the identity, which the move changes: its header is rewritten.
    if let (Some((ha, _)), Some((hb, idb))) = (history_of(ctx, from), history_of_target(ctx, to)) {
        if pw_store::siblings::carry_history(&ha, &hb, &idb, false)? {
            moved.push(json!(hb));
        }
    }
    if from.exists() && !to.exists() {
        std::fs::rename(from, to).map_err(|e| format!("{}: {e}", from.display()))?;
    }
    moved.insert(0, json!(to));
    let ws = ctx.workspace;
    log_entry(
        to,
        actor,
        note,
        pw_store::changes::Change::Moved {
            from: ws.acf_identity(from),
            to: ws.acf_identity(to),
            done: true,
        },
    );
    let _ = std::fs::remove_file(plan_path(from));
    let _ = std::fs::remove_file(plan_path(to));
    Ok(json!({ "file": to, "from": from, "moved": moved }))
}

/// The history location for a path that may not exist yet: its parent decides its root.
fn history_of_target(ctx: &Context, to: &Path) -> Option<(std::path::PathBuf, String)> {
    let ws = ctx.workspace;
    let parent = to.parent()?.canonicalize().ok()?;
    let at = parent.join(to.file_name()?);
    let root = ws.code_root(&at)?.path.clone();
    let id = ws.acf_identity(&at);
    Some((pw_store::siblings::binding_history(&root, &id), id))
}

/// Finish a move left unfinished beside `path` (either end), if any (M1).
pub fn finish_move(ctx: &Context, path: &Path) -> Result<Option<Value>, String> {
    let Ok(text) = std::fs::read_to_string(plan_path(path)) else {
        return Ok(None);
    };
    let plan: MovePlan =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", plan_path(path).display()))?;
    carry(
        ctx,
        &plan,
        &Actor::Outside,
        Some("finished an interrupted move"),
    )
    .map(Some)
}

/// Move an ACF with everything kept about it (M1): its change log (and rotated part), its
/// Endpoint baseline and its binding history (rekeyed to the new identity). Refused when the
/// target or any of its siblings exists, when the file has unsaved edits in this process, or in
/// a read-only root. A plan is written beside both ends first and the move logged as intent; an
/// interrupted move is finished by the next `acf:*` call on either path, or by moving again.
pub fn move_acf(
    ctx: &Context,
    from: &Path,
    to: &Path,
    actor: Actor,
    note: Option<&str>,
) -> Result<Value, String> {
    if let Some(done) = finish_move(ctx, from)? {
        if to.exists() && done["file"] == json!(to) {
            return Ok(done);
        }
    }
    finish_move(ctx, to)?;
    if !from.is_file() {
        return Err(format!("{}: no such ACF", from.display()));
    }
    if to.extension().and_then(|e| e.to_str()) != Some("acf") {
        return Err(format!("{}: an ACF's name ends in .acf", to.display()));
    }
    if let Some(taken) = std::iter::once(to.to_path_buf())
        .chain(pw_store::siblings::beside(to))
        .chain(history_of_target(ctx, to).map(|(h, _)| h))
        .find(|p| p.exists())
    {
        return Err(format!("{} already exists; nothing moved", taken.display()));
    }
    writable(ctx, from)?;
    writable(ctx, to)?;
    if sessions().dirty(from) {
        return Err(format!(
            "{} has unsaved edits in this process; save or discard them first",
            from.display()
        ));
    }
    sessions().close(from);
    let plan = MovePlan {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
    };
    let text = serde_json::to_string(&plan).map_err(|e| e.to_string())?;
    for at in [plan_path(from), plan_path(to)] {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&at)
            .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
            .map_err(|e| format!("{}: {e}", at.display()))?;
    }
    let ws = ctx.workspace;
    log_entry(
        from,
        &actor,
        note,
        pw_store::changes::Change::Moved {
            from: ws.acf_identity(from),
            to: format!("{}", to.display()),
            done: false,
        },
    );
    carry(ctx, &plan, &actor, note)
}

/// Copy an ACF (M1): a new file with its own identity, so its histories are its own from here.
/// It gets the original's Endpoint baseline and a copy of its binding history (rekeyed, so
/// rename help carries over), and a change log of its own that starts with where it came from.
/// Refused when the target or any of its siblings exists.
pub fn copy_acf(
    ctx: &Context,
    from: &Path,
    to: &Path,
    actor: Actor,
    note: Option<&str>,
) -> Result<Value, String> {
    finish_move(ctx, from)?;
    if !from.is_file() {
        return Err(format!("{}: no such ACF", from.display()));
    }
    if to.extension().and_then(|e| e.to_str()) != Some("acf") {
        return Err(format!("{}: an ACF's name ends in .acf", to.display()));
    }
    if let Some(taken) = std::iter::once(to.to_path_buf())
        .chain(pw_store::siblings::beside(to))
        .chain(history_of_target(ctx, to).map(|(h, _)| h))
        .find(|p| p.exists())
    {
        return Err(format!(
            "{} already exists; nothing copied",
            taken.display()
        ));
    }
    writable(ctx, to)?;
    let bytes = std::fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
    let tmp = to.with_extension("acf.patchwork-copy");
    std::fs::write(&tmp, &bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, to).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", to.display())
    })?;
    let mut copied = vec![json!(to)];
    let (ba, bb) = (
        pw_store::siblings::baseline(from),
        pw_store::siblings::baseline(to),
    );
    if ba.exists() {
        std::fs::copy(&ba, &bb).map_err(|e| format!("{}: {e}", bb.display()))?;
        copied.push(json!(bb));
    }
    if let (Some((ha, _)), Some((hb, idb))) = (history_of(ctx, from), history_of_target(ctx, to)) {
        if pw_store::siblings::carry_history(&ha, &hb, &idb, true)? {
            copied.push(json!(hb));
        }
    }
    log_entry(
        to,
        &actor,
        note,
        pw_store::changes::Change::Copied {
            from: ctx.workspace.acf_identity(from),
        },
    );
    copied.push(json!(pw_store::siblings::change_log(to)));
    Ok(json!({ "file": to, "from": from, "copied": copied }))
}

/// `path` exported or imported (default: the other form), written to `out`; never in place.
/// Returns the form written and the bytes.
pub fn convert(
    ctx: &Context,
    path: &Path,
    out: &Path,
    to: Option<&str>,
) -> Result<(String, Vec<u8>), String> {
    if out == path {
        return Err("give another `out`: a conversion writes a new file".into());
    }
    let (to, bytes) = encode_as(ctx, path, to)?;
    std::fs::write(out, &bytes).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok((to, bytes))
}

/// `path` as `to` (default: the other form), in memory: a binary ACF exports to JSON, a JSON
/// projection imports to a binary ACF.
pub fn encode_as(
    ctx: &Context,
    path: &Path,
    to: Option<&str>,
) -> Result<(String, Vec<u8>), String> {
    use pw_core::encoding as enc;
    let reg = &ctx.plugins.registry;
    let packs = ctx.plugins.pack_identities();
    let file = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let binary = enc::is_binary(&file);
    let to = to.unwrap_or(if binary { "json" } else { "binary" });
    let at = |e: String| format!("{}: {e}", path.display());
    let bytes = match (to, binary) {
        ("binary", true) => Mount::open(path, reg)?.prepare_save(reg, &packs)?.bytes,
        ("binary", false) => enc::import_json(&file, reg, &packs).map_err(at)?,
        ("json", true) => {
            pw_core::edit::canonical(&Mount::open(path, reg)?.acf.to_concept_file()).into_bytes()
        }
        ("json", false) => {
            pw_core::edit::canonical(&enc::parse_json(&file).map_err(at)?).into_bytes()
        }
        (other, _) => return Err(format!("to `{other}`: expected binary or json")),
    };
    Ok((to.to_owned(), bytes))
}

//! Influence edits in the host (ADR 0022): who is calling and how that was established, how a
//! person's ACF edit splits into what lands directly and what becomes a proposal, the
//! code-mapping report an ACF Apply must be confirmed against, and the `influence:*` registered
//! functions over `pw_store::influence`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::RwLock;

use pw_core::acf::{Block, ConceptFile};
use pw_core::registry::{EditMode, Registry};
use pw_store::changes::Actor;
use pw_store::influence::{self as inf, AcfChange, Anchor, Consideration, Proposal};
use pw_store::mount::{Edit, Mount, View};
use serde_json::{json, Value};

use crate::acf::sessions;
use crate::{list, text, Args, Context, Effects, FunctionDecl, Param, ParamType, Registrar};

static CALLER: RwLock<Option<String>> = RwLock::new(None);
static TOKEN: RwLock<Option<String>> = RwLock::new(None);

/// Tokens the desktop has issued, kept at most.
const MAX_TOKENS: usize = 64;

/// Who this process acts for: `user:<name>`, a model id, or `script:<id>`. Set in-process by the
/// desktop for itself, else `PW_CALLER`; a process that declares nothing is `unknown`, never
/// taken for a person, so tests and agents are never turned into proposals by surprise.
pub fn caller() -> String {
    if let Some(c) = CALLER.read().ok().and_then(|c| c.clone()) {
        return c;
    }
    std::env::var("PW_CALLER")
        .ok()
        .filter(|c| !c.trim().is_empty())
        .unwrap_or_else(|| "unknown".to_owned())
}

/// The desktop's own identity (the person at it), for this process.
pub fn set_caller(c: &str) {
    if let Ok(mut w) = CALLER.write() {
        *w = Some(c.to_owned());
    }
}

fn tokens_file() -> std::path::PathBuf {
    pw_store::prefs::data_dir().join("caller-tokens")
}

/// The desktop's session secret for the jobs it starts: its digest is kept in the per-user data
/// folder, the secret only in this process and its jobs' `PW_CALLER_TOKEN`. A job presenting it
/// was started by the desktop (`established: desktop`); one that only declares `PW_CALLER` is
/// `declared`.
pub fn issue_token() -> Result<(), String> {
    let secret = secret();
    let path = tokens_file();
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let mut kept: Vec<String> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    kept.push(inf::digest(secret.as_bytes()));
    let from = kept.len().saturating_sub(MAX_TOKENS);
    std::fs::write(&path, kept[from..].join("\n") + "\n")
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if let Ok(mut w) = TOKEN.write() {
        *w = Some(secret);
    }
    Ok(())
}

/// The environment a job the desktop starts gets: its caller and, when issued, the token.
pub fn job_env() -> Vec<(&'static str, String)> {
    let mut v = vec![("PW_CALLER", caller())];
    if let Some(t) = TOKEN.read().ok().and_then(|t| t.clone()) {
        v.push(("PW_CALLER_TOKEN", t));
    }
    v
}

/// One delegation: a person's grant letting an agent Apply. Issued by `influence:delegate`, its
/// secret shown once and kept only as a digest, in the per-user data folder.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Grant {
    id: String,
    digest: String,
    agent: String,
    by: String,
    expires_ms: u64,
}

/// Delegations kept at most.
const MAX_GRANTS: usize = 64;

fn grants_file() -> std::path::PathBuf {
    pw_store::prefs::data_dir().join("delegations.json")
}

fn grants() -> Vec<Grant> {
    std::fs::read(grants_file())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_grants(g: &[Grant]) -> Result<(), String> {
    let path = grants_file();
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(g).map_err(|e| e.to_string())?;
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// The live grant this process presents (`PW_DELEGATION_TOKEN`) for its own caller. An agent can
/// set the variable, but not forge a secret only the person was shown.
fn grant() -> Option<Grant> {
    let d = inf::digest(std::env::var("PW_DELEGATION_TOKEN").ok()?.as_bytes());
    let me = caller();
    let now = pw_store::changes::now_ms();
    grants()
        .into_iter()
        .find(|g| g.digest == d && g.agent == me && g.expires_ms > now)
}

/// A random secret, from the OS through the standard library's seeded hashers.
fn secret() -> String {
    use std::hash::{BuildHasher, Hasher};
    (0..4u64)
        .map(|i| {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u64(i ^ pw_store::changes::now_ms());
            h.write_u32(std::process::id());
            format!("{:016x}", h.finish())
        })
        .collect()
}

/// Who this process acts as, with how that was established and the metadata recorded with it:
/// `PW_SESSION` tells windows apart, `PW_MODEL` names the model. Ownership is the name alone.
pub fn author() -> inf::Author {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    inf::Author {
        session: env("PW_SESSION"),
        model: env("PW_MODEL"),
        granted_by: grant().map(|g| g.by),
        ..inf::Author::new(&caller(), established())
    }
}

/// How [`caller`] was established: `desktop` (set by the desktop, or a job presenting its
/// token), `delegated` (an agent holding a person's live grant), `declared` (only `PW_CALLER`),
/// or `process` (nothing declared).
pub fn established() -> &'static str {
    if grant().is_some() {
        return "delegated";
    }
    if CALLER.read().ok().is_some_and(|c| c.is_some()) {
        return "desktop";
    }
    if let Ok(t) = std::env::var("PW_CALLER_TOKEN") {
        let d = inf::digest(t.as_bytes());
        if std::fs::read_to_string(tokens_file()).is_ok_and(|f| f.lines().any(|l| l == d)) {
            return "desktop";
        }
    }
    if std::env::var("PW_CALLER").is_ok_and(|c| !c.trim().is_empty()) {
        "declared"
    } else {
        "process"
    }
}

/// Whether `caller` is a person (influence editing applies to people's saves, D1).
pub fn is_person(caller: &str) -> bool {
    caller.starts_with("user:")
}

/// Whether an ACF edit of `path` now is a person's with influence editing on (D1): then it
/// splits into a direct part and a proposal. Never for the edits ACF itself. A Work Space whose
/// configured edits ACF is missing refuses (influence state unavailable), never writes directly.
pub fn takes_influence(ctx: &Context, path: &Path) -> Result<bool, String> {
    if !is_person(&caller())
        || ctx.workspace.is_edits_acf(path)
        || !pw_store::prefs::load().influence_edits
    {
        return Ok(false);
    }
    Ok(inf::edits_path(ctx.workspace)?.is_some())
}

/// Whether a direct write of `path` now is entered in the save log (a person's, in a Work Space
/// with influence state).
pub fn logs_saves(ctx: &Context, path: &Path) -> bool {
    is_person(&caller()) && ctx.workspace.edits.is_some() && !ctx.workspace.is_edits_acf(path)
}

/// Enter a direct write of `path` (which held `before`) in the save log; observational, so a
/// failure only goes to stderr.
pub fn log_direct(ctx: &Context, path: &Path, before: &[u8]) {
    let after = std::fs::read(path).unwrap_or_default();
    if let Err(e) = inf::log_save(
        ctx.workspace,
        &inf::SaveEntry {
            path: ctx.workspace.acf_identity(path),
            before: inf::digest(before),
            after: inf::digest(&after),
            actor: caller(),
            channel: "direct".into(),
            at: inf::utc(pw_store::changes::now_ms()),
        },
    ) {
        eprintln!("[influence] the save log was not written: {e}");
    }
}

/// `acf` with an edit made, as the session would make it.
fn edited(acf: &ConceptFile, e: &Edit) -> ConceptFile {
    match e {
        Edit::Upsert { blocks, roots } => AcfChange {
            upserts: blocks.clone(),
            removes: vec![],
            roots: roots.clone(),
        }
        .applied_to(acf),
        Edit::Remove { keys } => AcfChange {
            removes: keys.clone(),
            ..Default::default()
        }
        .applied_to(acf),
    }
}

/// A person's ACF edit: the base checked first (a stale edit is refused whole), then the direct
/// part (D12) written in one transaction, then the rest recorded as one `acf` proposal made
/// against the bytes after the direct part. When the direct part landed but the proposal could
/// not be recorded, the result says so (`partial`), with the change that was not held.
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
    let reg = &ctx.plugins.registry;
    let packs = ctx.plugins.pack_identities();
    let ws = ctx.workspace;
    let before_bytes = std::fs::read(&path).unwrap_or_default();
    let ((s, bytes, revision), log) =
        sessions().edit(&path, reg, actor_, note, |m: &mut Mount| {
            crate::acf::check_base(m, &path, base)?;
            let before = m.acf.to_concept_file();
            let e = crate::acf::stamp_notes(reg, &m.acf, e)?;
            let s = split(reg, &before, &edited(&before, &e));
            if !s.direct.is_empty() {
                let direct = s.direct.applied_to(&before);
                let keys = inf::changed_keys(&before, &direct);
                crate::acf::admit_here(ws, &path, &keys, considered, None)?;
                m.admit(
                    m.revision,
                    direct,
                    reg,
                    |acf: &pw_core::document::Document| {
                        let mut d =
                            acf.validate_mounted(reg, &pw_store::mount::mounts_for(ws, acf, reg));
                        d.extend(crate::acf::notes_bound(acf));
                        d
                    },
                )
                .map_err(|d| {
                    d.iter()
                        .map(|x| format!("{} {}: {}", x.rule, x.subject, x.message))
                        .collect::<Vec<_>>()
                        .join("; ")
                })?;
                m.save(ws, reg, &packs)?;
            }
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok((s, bytes, m.revision))
        })?;
    let mut out = json!({ "file": path, "revision": revision });
    if let Some(l) = log {
        out["changeLog"] = json!(l);
    }
    if !s.direct.is_empty() {
        out["direct"] = json!(s.direct.keys());
        log_direct(ctx, &path, &before_bytes);
    }
    if s.influence.is_empty() {
        return Ok(out);
    }
    let anchor = Anchor::acf(&ws.acf_identity(&path), &bytes, s.influence.keys());
    let change = serde_json::to_value(&s.influence).map_err(|e| e.to_string())?;
    match inf::propose(
        sessions(),
        ws,
        Actor::User,
        &author(),
        "acf",
        anchor,
        change.clone(),
        vec![],
        None,
        vec![],
    ) {
        Ok((id, revision)) => {
            out["proposal"] = json!({ "id": id, "revision": revision, "note": "held as an influence proposal: apply it (influence:apply) to write it" });
            Ok(out)
        }
        Err(e) if !s.direct.is_empty() => {
            out["partial"] = json!({ "landed": "direct", "notHeld": change, "error": e });
            Ok(out)
        }
        Err(e) => Err(e),
    }
}

/// A person's change of `before` into `after`, split by the types' `edit` declarations (D12):
/// a block created or removed lands directly when its type is direct; a changed block when its
/// old and new types are both direct, or when only its direct links changed. Everything else,
/// new roots included, is an influence. The direct part comes first; the proposal is made
/// against the bytes after it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Split {
    pub direct: AcfChange,
    pub influence: AcfChange,
}

/// Whether link `l`'s change from `o` to `b` adds or removes a target carrying a role: a tag whose
/// lifecycle changes checks and islands isn't context, whatever its link declares (D12). This is
/// why the split reads data and not only the registry.
fn changes_a_role(
    reg: &Registry,
    l: &str,
    o: &Block,
    b: &Block,
    old: &BTreeMap<&str, &Block>,
    new: &BTreeMap<&str, &Block>,
) -> bool {
    let none = Vec::new();
    let (was, is) = (
        o.links.get(l).unwrap_or(&none),
        b.links.get(l).unwrap_or(&none),
    );
    was.iter()
        .filter(|t| !is.contains(t))
        .chain(is.iter().filter(|t| !was.contains(t)))
        .any(|t| {
            new.get(t.as_str())
                .or(old.get(t.as_str()))
                .is_some_and(|x| reg.draft_role_bearing(x))
        })
}

/// Whether link `l`'s change from `o` to `b` only creates or deletes blocks of direct types it
/// owns: a note's owning link is the note's lifecycle, not structure (D12).
fn owns_only_direct(
    reg: &Registry,
    l: &str,
    o: &Block,
    b: &Block,
    old: &BTreeMap<&str, &Block>,
    new: &BTreeMap<&str, &Block>,
) -> bool {
    if !reg
        .link(&b.ty, l)
        .is_some_and(|d| d.delete == pw_core::registry::DeletePolicy::Owned)
    {
        return false;
    }
    let none = Vec::new();
    let (was, is) = (
        o.links.get(l).unwrap_or(&none),
        b.links.get(l).unwrap_or(&none),
    );
    was.iter()
        .filter(|t| !is.contains(t))
        .chain(is.iter().filter(|t| !was.contains(t)))
        .all(|t| {
            new.get(t.as_str())
                .or(old.get(t.as_str()))
                .is_some_and(|x| reg.edit_mode(&x.ty) == EditMode::Direct)
        })
}

pub fn split(reg: &Registry, before: &ConceptFile, after: &ConceptFile) -> Split {
    let old: BTreeMap<&str, &Block> = before.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let new: BTreeMap<&str, &Block> = after.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let direct_type = |t: &str| reg.edit_mode(t) == EditMode::Direct;
    let mut s = Split::default();
    for (id, b) in &new {
        let direct = match old.get(id) {
            Some(o) if *o == *b => continue,
            Some(o) => {
                (direct_type(&o.ty) && direct_type(&b.ty))
                    || (o.ty == b.ty
                        && o.name == b.name
                        && o.fields == b.fields
                        && o.links.keys().chain(b.links.keys()).all(|l| {
                            o.links.get(l) == b.links.get(l)
                                || (reg.link_edit_mode(&b.ty, l) == EditMode::Direct
                                    && !changes_a_role(reg, l, o, b, &old, &new))
                                || owns_only_direct(reg, l, o, b, &old, &new)
                        }))
            }
            None => direct_type(&b.ty),
        };
        if direct {
            s.direct.upserts.push((*b).clone());
        } else {
            s.influence.upserts.push((*b).clone());
        }
    }
    for (id, b) in &old {
        if !new.contains_key(id) {
            if direct_type(&b.ty) {
                s.direct.removes.push((*id).to_owned());
            } else {
                s.influence.removes.push((*id).to_owned());
            }
        }
    }
    s.influence.roots = after
        .roots
        .iter()
        .filter(|r| !before.roots.contains(r))
        .cloned()
        .collect();
    s
}

/// Problems of one kind listed at most.
const MAX_LISTED: usize = 200;

/// The code-mapping problems `candidate` would introduce over `current` (D4), over one scope
/// (the files either version claims), with the facts' coverage and notes, what was left out, and
/// the digest a confirmation must name: bound to the candidate, the packs, the facts'
/// generation, the warnings and the unknowns. Unknowns need confirming too: an empty warning
/// list over incomplete facts is not a clean bill.
pub fn mapping_report(
    ctx: &Context,
    acf_path: &Path,
    current: &ConceptFile,
    candidate: &ConceptFile,
) -> Value {
    let reg = &ctx.plugins.registry;
    let (Ok(current), Ok(candidate)) = (current.document(reg), candidate.document(reg)) else {
        return json!({ "unknowns": ["the ACF could not be laid out"] });
    };
    let (current, candidate) = (&current, &candidate);
    let mut claimed = pw_store::search::claimed_roots(current, reg);
    for r in pw_store::search::claimed_roots(candidate, reg) {
        if !claimed.contains(&r) {
            claimed.push(r);
        }
    }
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
    let mut unknowns = Vec::new();
    let (facts, generation, coverage, notes) = match crate::facts::facts_for(ctx, acf_path) {
        Ok((f, g, c, n)) => {
            if !c.complete {
                unknowns.push(
                    "the code facts do not cover everything (see `coverage`): problems in what they miss are not seen"
                        .to_owned(),
                );
            }
            (Some(f), g, json!(c), n)
        }
        Err(e) => {
            unknowns.push(format!(
                "no code facts ({e}): only file membership was checked"
            ));
            (None, 0, Value::Null, vec![])
        }
    };
    if truncated {
        unknowns.push("the file list was cut at its bound: problems beyond it are not seen".into());
    }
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
    let mut omitted: BTreeMap<&str, usize> = BTreeMap::new();
    let mut list_some = |kind: &'static str, all: Vec<String>, w: &mut Vec<String>| {
        if all.len() > MAX_LISTED {
            omitted.insert(kind, all.len() - MAX_LISTED);
        }
        w.extend(all.into_iter().take(MAX_LISTED));
    };
    let before: BTreeSet<&String> = m0.unowned.iter().collect();
    list_some(
        "unowned",
        m1.unowned
            .iter()
            .filter(|f| !before.contains(f))
            .map(|f| format!("no System would own `{f}`"))
            .collect(),
        &mut warnings,
    );
    let undeclared = |m: &pw_isolate::code::Membership| -> BTreeSet<(String, String)> {
        m.crossings
            .iter()
            .filter(|c| c.declared_by.is_empty())
            .map(|c| (c.consumer.clone(), c.provider.clone()))
            .collect()
    };
    let u0 = undeclared(&m0);
    list_some(
        "undeclared",
        undeclared(&m1)
            .difference(&u0)
            .map(|(c, p)| format!("`{c}` would depend on `{p}` with no Stitch declaring it"))
            .collect(),
        &mut warnings,
    );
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
    list_some(
        "unresolved",
        unresolved(&m1)
            .difference(&s0)
            .map(|(b, sym)| format!("`{b}`'s symbol `{sym}` would not resolve"))
            .collect(),
        &mut warnings,
    );
    let g0: BTreeSet<&(String, String)> = m0.empty_globs.iter().collect();
    list_some(
        "emptyGlobs",
        m1.empty_globs
            .iter()
            .filter(|g| !g0.contains(g))
            .map(|(b, g)| format!("`{b}`'s glob `{g}` would match nothing"))
            .collect(),
        &mut warnings,
    );
    list_some(
        "lost",
        m1.lost
            .iter()
            .map(|l| {
                format!(
                    "`{}` would lose its binding ({}; candidates {:?})",
                    l.key, l.verdict, l.candidates
                )
            })
            .collect(),
        &mut warnings,
    );
    let packs: Vec<String> = ctx
        .plugins
        .pack_identities()
        .iter()
        .map(|(k, v)| format!("{k}={}", v.version))
        .collect();
    let digest = inf::digest(
        json!({ "candidate": candidate, "packs": packs, "generation": generation, "warnings": warnings, "unknowns": unknowns, "omitted": omitted })
            .to_string()
            .as_bytes(),
    );
    json!({
        "warnings": warnings, "unknowns": unknowns, "omitted": omitted, "generation": generation,
        "coverage": coverage, "notes": notes, "files": files.len(), "digest": digest,
        "needsConfirm": !warnings.is_empty() || !unknowns.is_empty(),
    })
}

fn state_json(p: &Proposal, ws: &pw_store::workspace::Workspace) -> Value {
    let st = p.state();
    let r = p.current();
    // Computed, never stored; `diverged` when something outside PatchWork wrote the target
    // (D10 layer 2), with where the anchor stands now in `was`.
    let target = inf::resolve(ws, &r.anchor.file).ok();
    let bytes = target.as_ref().and_then(|f| std::fs::read(f).ok());
    let assessment = match (&target, &bytes) {
        (Some(f), Some(b)) => {
            let at = if r.kind == "acf" {
                let same = inf::digest(b) == r.anchor.base;
                json!({ "state": if same { "exact" } else { "changed" } })
            } else {
                serde_json::to_value(inf::assess(&r.anchor, &String::from_utf8_lossy(b)))
                    .unwrap_or(Value::Null)
            };
            if inf::outside_write(ws, r, f, b) {
                json!({ "state": "diverged", "was": at })
            } else {
                at
            }
        }
        _ => json!({ "state": "unavailable" }),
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
        shares: None,
        handle: None,
        highlights: vec![],
        output: None,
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

/// The proposals `a`'s `file` and `author` keep, for a cursor read: `None` with neither.
fn kept(all: &[inf::Proposal], a: &Args) -> Option<std::collections::BTreeSet<String>> {
    let (file, author) = (text(a, "file"), text(a, "author"));
    (file.is_some() || author.is_some()).then(|| {
        all.iter()
            .filter(|p| file.is_none_or(|f| p.current().anchor.file == f))
            .filter(|p| author.is_none_or(|w| p.author == w))
            .map(|p| p.id.clone())
            .collect()
    })
}

/// A person's request for review (ADR 0023 decision 9), from the Ready button or the function.
pub fn request_review(
    ws: &pw_store::workspace::Workspace,
    note: Option<&str>,
    scope: Option<&str>,
    wanted: &dyn Fn(&inf::Proposal) -> bool,
) -> Result<inf::Review, String> {
    inf::request_review(
        sessions(),
        ws,
        actor("influence:request"),
        &author(),
        note,
        scope,
        wanted,
    )
}

/// Longest one `influence:wait` blocks, and how often it looks.
const MAX_WAIT_SECONDS: u64 = 600;
const WAIT_STEP: std::time::Duration = std::time::Duration::from_millis(500);

/// The rule for `influence:wait`: the requested kinds, and a scope; drops requests someone
/// already took, so a late window stays quiet.
fn wait(ctx: &Context, a: &Args) -> Result<Value, String> {
    let kinds = match list(a, "kinds") {
        k if k.is_empty() => vec![inf::REVIEW_REQUESTED.to_owned()],
        k => k,
    };
    let seconds = a
        .get("seconds")
        .and_then(Value::as_u64)
        .map_or(60, |s| s.clamp(0, MAX_WAIT_SECONDS));
    let scope = crate::builtin::Scope::of(ctx, a)?;
    let in_scope = |p: &inf::Proposal| {
        let file = &p.current().anchor.file;
        let bare = file.split_once(':').map_or(file.as_str(), |(_, rest)| rest);
        scope
            .as_ref()
            .is_none_or(|s| s.holds(file) || s.holds(bare))
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    let mut cursor = list(a, "since");
    loop {
        let (all, reviews) = inf::stream(ctx.workspace)?;
        let keep = match (kept(&all, a), scope.is_some()) {
            (k, false) => k,
            (k, true) => Some(
                all.iter()
                    .filter(|p| in_scope(p))
                    .filter(|p| k.as_ref().is_none_or(|k| k.contains(&p.id)))
                    .map(|p| p.id.clone())
                    .collect(),
            ),
        };
        let c = inf::changes(&all, &reviews, &cursor, inf::MAX_CHANGES, keep.as_ref());
        let states = inf::review_states(&reviews);
        let open = |item: &Value| {
            let id = item["review"]["id"].as_str().unwrap_or_default();
            states
                .iter()
                .find(|s| s.request.id == id)
                .is_none_or(|s| s.state == "sent")
        };
        let events: Vec<Value> = c
            .items
            .into_iter()
            .filter(|i| kinds.contains(&inf::item_kind(i)))
            .filter(|i| {
                inf::item_kind(i) != inf::REVIEW_REQUESTED
                    || a.get("taken").and_then(Value::as_bool) == Some(true)
                    || open(i)
            })
            .map(|mut i| {
                i["kind"] = json!(inf::item_kind(&i));
                i
            })
            .collect();
        cursor = c.next;
        let timed_out = std::time::Instant::now() >= deadline;
        if !events.is_empty() || timed_out {
            let timed_out = events.is_empty();
            return Ok(
                json!({ "events": events, "next": cursor, "timedOut": timed_out, "gap": c.gap }),
            );
        }
        if !c.truncated {
            std::thread::sleep(WAIT_STEP);
        }
    }
}

pub fn register(r: &mut Registrar) -> Result<(), String> {
    r.function(
        decl(
            "influence:list",
            "Pending and decided influence proposals (ADR 0022): the person's edits held for the AI. Each with its state (lifecycle, discussion about its current revision, conflicts) and its anchor's assessment against the file now. `since` (a cursor: the `next` of an earlier answer) also returns the revisions and events made after it, parents first, at most `changes` of them (`truncated`: read again with `next`; `gap`: the cursor is unknown, everything is returned).",
            vec![
                Param::optional("lifecycle", ParamType::Text, "pending, applied, rejected or superseded."),
                Param::optional("file", ParamType::Text, "A file's Work Space identity (`root:path`)."),
                Param::optional("author", ParamType::Text, "Who proposed it."),
                Param::optional("since", ParamType::List, "A cursor: the `next` an earlier list returned (empty: from the start)."),
                Param::optional("changes", ParamType::Int, "Most revisions, events and review steps after `since` (default 1000, at most 10000). `file` and `author` narrow them too."),
                Param::optional("limit", ParamType::Int, "Most proposals (default 200, at most 10000)."),
            ],
            "{ proposals, reviews, truncated, changes?: { items, next, truncated, gap } }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let (all, reviews) = inf::stream(ctx.workspace)?;
            let limit = a.get("limit").and_then(Value::as_u64).map_or(200, |n| n.clamp(1, 10_000) as usize);
            let rows: Vec<Value> = all
                .iter()
                .filter(|p| text(a, "lifecycle").is_none_or(|l| p.state().lifecycle == l))
                .filter(|p| text(a, "file").is_none_or(|f| p.current().anchor.file == f))
                .filter(|p| text(a, "author").is_none_or(|w| p.author == w))
                .take(limit + 1)
                .map(|p| state_json(p, ctx.workspace))
                .collect();
            let truncated = rows.len() > limit;
            let mut v = json!({
                "proposals": rows.into_iter().take(limit).collect::<Vec<_>>(),
                "reviews": inf::review_states(&reviews),
                "truncated": truncated,
            });
            if a.contains_key("since") {
                let n = a.get("changes").and_then(Value::as_u64).map_or(1000, |n| n.clamp(1, inf::MAX_CHANGES as u64) as usize);
                v["changes"] = json!(inf::changes(&all, &reviews, &list(a, "since"), n, kept(&all, a).as_ref()));
            }
            Ok(v)
        }),
    )?;
    r.function(
        decl(
            "influence:wait",
            "Wait for a person's review request (ADR 0023 decision 9), or other events: blocks until a matching one exists or `seconds` pass, then answers once. Reads committed state, so a restart loses nothing. Call it in a loop with `next`; Claude Code's Monitor can watch that loop, so a person's Ready click starts a turn. Without `since` it finds what's already waiting.",
            vec![
                Param::optional("since", ParamType::List, "A cursor: the `next` an earlier call returned (empty: from the start)."),
                Param::optional("kinds", ParamType::List, "Which: review.requested (the default), review.taken, review.answered, proposal.saved, proposal.revised, proposal.applied, proposal.comment and the other decisions."),
                Param::optional("file", ParamType::Text, "Only proposals on this file's Work Space identity (`root:path`)."),
                Param::optional("author", ParamType::Text, "Only proposals by this author."),
                Param::optional("system", ParamType::Block, "Only proposals on files this System and its children claim."),
                Param::optional("seconds", ParamType::Int, "Longest to wait (default 60, at most 600)."),
                Param::optional("taken", ParamType::Bool, "Include requests someone has already taken (default false)."),
            ],
            "{ events: List<{ kind, review? | proposal?, revision?, event? }>, next, timedOut, gap }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| wait(ctx, a)),
    )?;
    r.function(
        decl(
            "influence:request",
            "Send pending edits for review, as the Ready button does: a durable request naming every pending proposal no earlier request covered. Only a person at the desktop can: an agent can't ask itself.",
            vec![
                Param::optional("note", ParamType::Text, "What's wanted (at most 4 KiB). With a note, nothing need be pending."),
                Param::optional("file", ParamType::Text, "Only proposals on this file's Work Space identity (`root:path`)."),
            ],
            "{ request, covers }",
            Effects::Intent,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let file = text(a, "file");
            let r = request_review(ctx.workspace, text(a, "note"), file, &|p| {
                file.is_none_or(|f| p.current().anchor.file == f)
            })?;
            Ok(json!({ "request": r.id, "covers": r.covers }))
        }),
    )?;
    r.function(
        decl(
            "influence:take",
            "Take a review request, so other windows stay quiet. The first to take it holds it.",
            vec![Param::required(
                "request",
                ParamType::Text,
                "The request's id, from `influence:wait`.",
            )],
            "{ taken }",
            Effects::Intent,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let who = author();
            let id = text(a, "request").unwrap_or_default();
            let r = inf::take_review(sessions(), ctx.workspace, actor("influence:take"), &who, id)?;
            Ok(json!({ "taken": r.id }))
        }),
    )?;
    r.function(
        decl(
            "influence:answer",
            "End a review request you took, once your comments are on its proposals. `text` is a short summary the person sees.",
            vec![
                Param::required("request", ParamType::Text, "The request's id."),
                Param::optional("text", ParamType::Text, "A summary (at most 4 KiB)."),
            ],
            "{ answered }",
            Effects::Intent,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let who = author();
            let id = text(a, "request").unwrap_or_default();
            let r = inf::answer_review(sessions(), ctx.workspace, actor("influence:answer"), &who, id, text(a, "text"))?;
            Ok(json!({ "answered": r.id }))
        }),
    )?;
    r.function(
        decl(
            "influence:get",
            "One proposal: its revisions (each immutable, named by its digest: kind, anchor, change, parent), its events (comments and decisions, each about one revision, with their causal parents), its derived state and its anchor's assessment.",
            vec![Param::required("id", ParamType::Text, "The proposal.")],
            "{ proposal, state }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let all = inf::proposals(ctx.workspace)?;
            let p = find(&all, text(a, "id").unwrap_or_default())?;
            Ok(json!({ "proposal": p, "state": state_json(p, ctx.workspace) }))
        }),
    )?;
    r.function(
        decl(
            "influence:check",
            "What applying a proposal's current revision would do, computed in memory: for code, where its anchor stands and the text after it (Apply needs the exact base: a moved span is rebased as a new revision); for an ACF, its validity and the code-mapping report (D4) with the `digest` a confirmation must name when it has warnings or unknowns.",
            vec![Param::required("id", ParamType::Text, "The proposal.")],
            "{ revision, assessment?, preview?, valid?, problems?, mapping? }",
            Effects::Read,
        ),
        Box::new(|ctx: &Context, a: &Args| {
            let all = inf::proposals(ctx.workspace)?;
            let p = find(&all, text(a, "id").unwrap_or_default())?;
            let r = p.current();
            let target = inf::resolve(ctx.workspace, &r.anchor.file)?;
            if r.kind == "acf" {
                let (current, candidate) = acf_candidate(&target, &r.change, &ctx.plugins.registry)?;
                let problems = candidate.validate(&ctx.plugins.registry);
                let mapping = mapping_report(ctx, &target, &current, &candidate);
                return Ok(json!({ "revision": r.digest, "valid": problems.is_empty(), "problems": problems, "mapping": mapping }));
            }
            let text_now = std::fs::read_to_string(&target).map_err(|e| format!("{}: {e}", target.display()))?;
            let a = inf::assess(&r.anchor, &text_now);
            let preview = a.located().map(|(s, e)| {
                let new = r.change["text"].as_str().unwrap_or("");
                json!({ "start": s, "end": e, "before": &text_now[s..e], "after": new })
            });
            Ok(json!({ "revision": r.digest, "assessment": a, "preview": preview }))
        }),
    )?;
    r.function(
        decl(
            "influence:propose",
            "Make a proposal: a code edit (`file`, the span `start`-`end` in bytes or `lines` `a-b`, the replacement `text`; `kind` pseudo for pseudo-code) or an ACF edit (`blocks`, JSON upserts, `removes`, and `roots` to add). The real file is not touched. The author is this process's caller. `revise` (with `parent`, the revision it was made from) makes a new revision of a pending proposal of yours instead.",
            vec![
                Param::required("file", ParamType::Path, "The file, relative to the caller's folder."),
                Param::optional("kind", ParamType::Text, "code (default for other files), pseudo, pack (a plugin's block type pack, as a span and its replacement), or acf (default for .acf)."),
                Param::optional("start", ParamType::Int, "Code: the span's first byte."),
                Param::optional("end", ParamType::Int, "Code: the byte after the span."),
                Param::optional("lines", ParamType::Text, "Code: the span as whole lines `a-b` (1-based, inclusive)."),
                Param::optional("text", ParamType::Text, "Code: the replacement."),
                Param::optional("blocks", ParamType::Text, "ACF: JSON block or array to create or replace."),
                Param::optional("removes", ParamType::List, "ACF: keys to remove."),
                Param::optional("roots", ParamType::List, "ACF: root keys to add."),
                Param::optional("about", ParamType::List, "Blocks it concerns."),
                Param::optional("realizes", ParamType::Text, "The pseudo-code proposal this code realizes."),
                Param::optional("depends", ParamType::List, "Proposals that must be applied first (an ACF using a type a block type pack proposal adds)."),
                Param::optional("revise", ParamType::Text, "A pending proposal of yours this is a new revision of."),
                Param::optional("parent", ParamType::Text, "With `revise`: the revision this edit was made from (its current one)."),
            ],
            "{ id, revision }",
            Effects::Intent,
        ),
        Box::new(|ctx: &Context, a: &Args| propose(ctx, a)),
    )?;
    for (name, kind, about) in [
        ("influence:comment", "comment", "Comment on a proposal's revision (the AI's answer or question, or the person's); discussion about that revision becomes `answered`."),
        ("influence:decide", "", "Record a decision on a proposal's current revision: `decision` accept or decline, with a reason (`text`). `revision` must be the current one (the one you read). A declined proposal is kept, never dropped; a new revision needs a new decision."),
        ("influence:reject", "reject", "The person rejects a proposal at its current revision: it will not be applied."),
        ("influence:supersede", "supersede", "Retire a proposal at its current revision: a later edit or proposal took its place."),
    ] {
        let k = kind.to_owned();
        let effects = if kind == "reject" || kind == "supersede" { Effects::Write } else { Effects::Intent };
        r.function(
            decl(
                name,
                about,
                {
                    let mut p = vec![
                        Param::required("id", ParamType::Text, "The proposal."),
                        Param::optional("revision", ParamType::Text, "The revision (default: the current one; required to decide)."),
                    ];
                    if k.is_empty() {
                        p.push(Param::required("decision", ParamType::Text, "accept or decline.").one_of(&["accept", "decline"]));
                    }
                    p.push(Param::optional("text", ParamType::Text, "The comment or the reason (at most 4 KiB)."));
                    p
                },
                "{ event, state }",
                effects,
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
                let all = inf::proposals(ctx.workspace)?;
                let revision = match text(a, "revision") {
                    Some(r) => r.to_owned(),
                    None if kind == "accept" || kind == "decline" => {
                        return Err("name the `revision` you decided on (influence:get shows the current one)".into())
                    }
                    None => find(&all, id)?.current().digest.clone(),
                };
                if (kind == "reject" || kind == "supersede") && !is_person(&caller()) {
                    return Err(format!("{kind} is the person's: {} is not a person", caller()));
                }
                let fname = format!("influence:{kind}");
                let event = inf::record(sessions(), ctx.workspace, actor(&fname), id, &kind, &author(), &revision, text(a, "text"), None)?;
                let all = inf::proposals(ctx.workspace)?;
                Ok(json!({ "event": event, "state": state_json(find(&all, id)?, ctx.workspace) }))
            }),
        )?;
    }
    r.function(
        decl(
            "influence:apply",
            "Apply a proposal's revision to the real document as one durable operation (reserved, prepared, written, recorded; a retry returns the recorded outcome). `revision` must be the current one, as reviewed, and the file must still be its base. For an ACF proposal whose mapping report has warnings or unknowns, `confirm` names the report's digest. Other pending proposals the write touches need `considered`. Needs a person at the desktop, or an agent holding a live grant from influence:delegate.",
            vec![
                Param::required("id", ParamType::Text, "The proposal."),
                Param::required("revision", ParamType::Text, "Its current revision's digest, as reviewed."),
                Param::optional("confirm", ParamType::Text, "The mapping report's digest, for an ACF proposal with warnings or unknowns."),
                crate::acf::considered_param(),
            ],
            "{ operation, target, before, expect, event, pendingRecord?, already, mapping? }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, a: &Args| apply(ctx, a)),
    )?;
    r.function(
        decl(
            "influence:recover",
            "Finish or classify every interrupted Apply: committed (the target holds what was expected: its event is recorded now), not committed (abandoned), diverged (neither), in progress (its reservation is held), unresolved (the target cannot be read or decoded: left for later).",
            vec![],
            "{ recovered: List<{ operation, outcome, reason? }> }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, _a: &Args| {
            let r = inf::recover(sessions(), ctx.workspace, actor("influence:recover"))?;
            Ok(json!({ "recovered": r }))
        }),
    )?;
    r.function(
        decl(
            "influence:delegate",
            "A person lets an agent Apply proposals on their behalf for a limited time. Only a person at the desktop can grant it. Returns a secret, shown once: the agent runs with PW_DELEGATION_TOKEN set to it, and every Apply records the grant. `influence:revoke` ends it.",
            vec![
                Param::required("agent", ParamType::Text, "The agent's identity (its PW_CALLER)."),
                Param::optional("hours", ParamType::Int, "How long it lasts (default 8, at most 168)."),
            ],
            "{ id, secret, agent, expires }",
            Effects::Execute,
        ),
        Box::new(|_ctx: &Context, a: &Args| {
            let who = author();
            if !is_person(&who.name) || who.established != "desktop" {
                return Err(format!(
                    "only a person at the desktop can delegate: {} is {}",
                    who.name, who.established
                ));
            }
            let agent = text(a, "agent").unwrap_or_default();
            if is_person(agent) {
                return Err("delegation is to an agent, never to a person".into());
            }
            let hours = a.get("hours").and_then(Value::as_u64).unwrap_or(8).clamp(1, 168);
            let token = secret();
            let expires_ms = pw_store::changes::now_ms() + hours * 3_600_000;
            let mut all = grants();
            let id = format!("grant-{}", &inf::digest(token.as_bytes())[..12]);
            all.push(Grant {
                id: id.clone(),
                digest: inf::digest(token.as_bytes()),
                agent: agent.to_owned(),
                by: who.name,
                expires_ms,
            });
            let from = all.len().saturating_sub(MAX_GRANTS);
            save_grants(&all[from..])?;
            Ok(json!({ "id": id, "secret": token, "agent": agent, "expires": inf::utc(expires_ms) }))
        }),
    )?;
    r.function(
        decl(
            "influence:revoke",
            "End a delegation at once. Lists the live ones without `id`.",
            vec![Param::optional("id", ParamType::Text, "The grant to end.")],
            "{ grants: List<{ id, agent, by, expires }> }",
            Effects::Execute,
        ),
        Box::new(|_ctx: &Context, a: &Args| {
            let who = author();
            if !is_person(&who.name) || who.established != "desktop" {
                return Err(format!(
                    "only a person at the desktop can revoke: {} is {}",
                    who.name, who.established
                ));
            }
            let now = pw_store::changes::now_ms();
            let mut all = grants();
            all.retain(|g| g.expires_ms > now && text(a, "id") != Some(g.id.as_str()));
            save_grants(&all)?;
            let live: Vec<Value> = all
                .iter()
                .map(|g| json!({ "id": g.id, "agent": g.agent, "by": g.by, "expires": inf::utc(g.expires_ms) }))
                .collect();
            Ok(json!({ "grants": live }))
        }),
    )?;
    r.function(
        decl(
            "influence:init",
            "Create the empty edits ACF the Work Space names when it is missing (`influence.unavailable`): a person's explicit choice, since pending proposals it held are not recovered.",
            vec![],
            "{ file }",
            Effects::Write,
        ),
        Box::new(|ctx: &Context, _a: &Args| {
            let p = inf::init(ctx.workspace)?;
            Ok(json!({ "file": p }))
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
    let who = author();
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
        let change = AcfChange {
            upserts,
            removes: list(a, "removes"),
            roots: list(a, "roots"),
        };
        if change.is_empty() {
            return Err("an ACF proposal changes something: `blocks`, `removes` or `roots`".into());
        }
        (
            Anchor::acf(&fid, &bytes, change.keys()),
            serde_json::to_value(&change).map_err(|e| e.to_string())?,
        )
    } else {
        let text_now = String::from_utf8(bytes)
            .map_err(|_| format!("{} is not UTF-8 text", path.display()))?;
        let (s, e) = match (
            a.get("start").and_then(Value::as_u64),
            a.get("end").and_then(Value::as_u64),
            text(a, "lines"),
        ) {
            (Some(s), Some(e), _) => (
                usize::try_from(s).map_err(|_| "`start` is out of range")?,
                usize::try_from(e).map_err(|_| "`end` is out of range")?,
            ),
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
        let parent = text(a, "parent")
            .ok_or("`revise` needs `parent`: the revision the edit was made from")?;
        let rev = inf::revise(
            sessions(),
            ws,
            actor("influence:propose"),
            prev,
            &who,
            parent,
            anchor,
            change,
        )?;
        return Ok(json!({ "id": prev, "revision": rev }));
    }
    let (id, rev) = inf::propose(
        sessions(),
        ws,
        actor("influence:propose"),
        &who,
        &kind,
        anchor,
        change,
        list(a, "about"),
        text(a, "realizes").map(str::to_owned),
        list(a, "depends"),
    )?;
    Ok(json!({ "id": id, "revision": rev }))
}

/// The ACF at `target` now, and with an `acf` change made. A read-only file takes no change.
fn acf_candidate(
    target: &Path,
    change: &Value,
    reg: &Registry,
) -> Result<(ConceptFile, ConceptFile), String> {
    let view = View::open(target, reg)?;
    if let Some(t) = view.acf.locked_types().next() {
        return Err(format!(
            "session.read-only: {} is read-only: the installed plugins can't read `{t}`",
            target.display()
        ));
    }
    let current = view.acf.to_concept_file();
    let candidate = AcfChange::from_value(change)?.applied_to(&current);
    Ok((current, candidate))
}

fn apply(ctx: &Context, a: &Args) -> Result<Value, String> {
    let ws = ctx.workspace;
    let who = author();
    let person = is_person(&who.name) && who.established == "desktop";
    if !person && who.established != "delegated" {
        return Err(format!(
            "Apply needs a person's approval (D11 authority): {} is {}, not a person at the desktop; an agent needs a live grant from influence:delegate (PW_DELEGATION_TOKEN)",
            who.name, who.established
        ));
    }
    let id = text(a, "id").unwrap_or_default();
    let revision = text(a, "revision").unwrap_or_default();
    let considered = crate::acf::considered(a)?;
    let all = inf::proposals(ws)?;
    let kind = find(&all, id)?
        .revision(revision)
        .map(|r| r.kind.clone())
        .ok_or_else(|| format!("`{id}` has no revision {revision}"))?;
    let applied = if kind != "acf" {
        let target = inf::resolve(ws, &find(&all, id)?.current().anchor.file)?;
        let is_pack = kind == "pack";
        inf::apply_code(
            sessions(),
            ws,
            actor("influence:apply"),
            id,
            revision,
            &who,
            &considered,
            &|next| {
                if is_pack {
                    check_pack(ctx, &target, next)
                } else {
                    Ok(())
                }
            },
        )?
    } else {
        apply_acf(ctx, a, id, revision, &who, &considered)?
    };
    if !applied.already {
        if let Err(e) = inf::log_save(
            ws,
            &inf::SaveEntry {
                path: ws.acf_identity(&applied.target),
                before: applied.before.clone(),
                after: inf::digest(&std::fs::read(&applied.target).unwrap_or_default()),
                actor: who.name,
                channel: "apply".into(),
                at: inf::utc(pw_store::changes::now_ms()),
            },
        ) {
            eprintln!("[influence] the save log was not written: {e}");
        }
    }
    serde_json::to_value(applied).map_err(|e| e.to_string())
}

/// A `pack` proposal's text as it would be, against the block type pack it replaces in a loaded
/// plugin: it parses, its numbers and ledger hold, and every loaded pack still builds a registry
/// with it. A running PatchWork reads the new pack when its plugins next load.
fn check_pack(ctx: &Context, target: &Path, next: &str) -> Result<(), String> {
    use pw_core::registry::BlockPack;
    let pack: BlockPack = serde_json::from_str(next).map_err(|e| format!("the pack: {e}"))?;
    let now = std::fs::read(target).map_err(|e| format!("{}: {e}", target.display()))?;
    let id = pw_core::encoding::pack_identity("", &now);
    let mut problems = Vec::new();
    let (mut found, mut all) = (false, pw_plugins::built_in_packs());
    for p in &ctx.plugins.plugins {
        for (i, old) in p.packs.iter().enumerate() {
            let same = p.identities[i].sha256 == id.sha256;
            found |= same;
            if same {
                problems.extend(pw_core::ledger::check_numbers(&p.manifest.id, &pack));
                if let Some(l) = p.ledgers.get(i).and_then(Option::as_ref) {
                    problems.extend(pw_core::ledger::check(&pack, l));
                }
            }
            all.push((
                p.manifest.id.clone(),
                if same { pack.clone() } else { old.clone() },
            ));
        }
    }
    if !found {
        return Err(format!(
            "{} is not a loaded plugin's block type pack",
            target.display()
        ));
    }
    problems.extend(Registry::build(all).1);
    if problems.is_empty() {
        return Ok(());
    }
    Err(format!(
        "the block type pack would be invalid: {}",
        problems
            .iter()
            .map(|d| format!("{} {}: {}", d.rule, d.subject, d.message))
            .collect::<Vec<_>>()
            .join("; ")
    ))
}

/// An `acf` proposal's revision applied as one transaction on the target's session: reserved,
/// the base checked inside the session, the whole candidate (blocks, removals, roots) admitted
/// in one step, the prepared record written before the save, the apply event recorded after.
#[allow(clippy::too_many_arguments)]
fn apply_acf(
    ctx: &Context,
    a: &Args,
    id: &str,
    revision: &str,
    who: &inf::Author,
    considered: &[Consideration],
) -> Result<inf::Applied, String> {
    let ws = ctx.workspace;
    let res = match inf::reserve(ws, id, revision)? {
        inf::Reserved::Done(op) => {
            return Ok(inf::Applied {
                operation: op.id,
                target: op.target,
                before: op.before,
                expect: op.expect,
                event: None,
                pending_record: None,
                already: true,
            })
        }
        inf::Reserved::Interrupted(op) => {
            return Err(format!(
                "Apply {} of `{id}` was interrupted: run influence:recover",
                op.id
            ))
        }
        inf::Reserved::Fresh(r) => r,
    };
    let all = inf::proposals(ws)?;
    let r = inf::applicable(&all, id, revision)?.current().clone();
    let target = inf::resolve(ws, &r.anchor.file)?;
    let (current, candidate) = acf_candidate(&target, &r.change, &ctx.plugins.registry)?;
    if inf::digest(&std::fs::read(&target).map_err(|e| format!("{}: {e}", target.display()))?)
        != r.anchor.base
    {
        return Err(format!(
            "{} changed since `{id}` was made: rebase the proposal (a new revision) before applying",
            target.display()
        ));
    }
    let mapping = mapping_report(ctx, &target, &current, &candidate);
    if mapping["needsConfirm"] == json!(true) && text(a, "confirm") != mapping["digest"].as_str() {
        return Err(format!(
            "applying `{id}` needs confirming against its code-mapping report: confirm with its digest {} (warnings: {}; unknowns: {})",
            mapping["digest"].as_str().unwrap_or(""),
            mapping["warnings"],
            mapping["unknowns"]
        ));
    }
    let change = AcfChange::from_value(&r.change)?;
    let mut op: Option<inf::Operation> = None;
    crate::acf::transact(
        ctx,
        &target,
        crate::acf::Guard {
            base: None,
            digest: Some(&r.anchor.base),
            considered,
            except: Some(id),
        },
        actor("influence:apply"),
        Some(&format!("apply {id}@{revision}")),
        |cur| Ok(change.applied_to(cur)),
        |acf| {
            // Still applicable as the edits ACF stands now (a reject in another process).
            inf::applicable(&inf::proposals(ws)?, id, revision)?;
            op = Some(inf::prepare(
                &res,
                id,
                revision,
                &target,
                &r.anchor.base,
                inf::Expected::Acf(inf::content_digest(&acf.to_concept_file())?),
                who,
            )?);
            Ok(())
        },
    )?;
    let op = op.ok_or("the operation was not prepared")?;
    let (event, pending_record) = inf::complete(sessions(), ws, actor("influence:apply"), &op);
    drop(res);
    Ok(inf::Applied {
        operation: op.id,
        target,
        before: op.before,
        expect: op.expect,
        event,
        pending_record,
        already: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reg() -> Registry {
        let p: pw_core::registry::BlockPack = serde_json::from_str(
            r#"{"namespace":"n","types":[
            {"id":"note","number":1,"title":"Note","edit":"direct","fields":[{"name":"text","number":1,"type":"string"}]},
            {"id":"sub","number":2,"title":"Sub","tags": ["n.note"],"edit":"direct","fields":[{"name":"text","number":1,"type":"string"}]},
            {"id":"tag","number":3,"title":"Tag"},
            {"id":"thing","number":4,"title":"Thing","links":[
              {"label":"labels","number":1,"kind":"reference","targets":["n.tag"],"role":"back","delete":"back","edit":"direct"},
              {"label":"parts","number":2,"kind":"child","targets":["n.tag"],"role":"forward","delete":"back"}]}]}"#,
        )
        .unwrap();
        let (r, d) = Registry::build([("n".to_owned(), p)]);
        assert!(d.is_empty(), "{d:?}");
        r
    }

    fn b(id: &str, ty: &str, links: &[(&str, &str)]) -> Block {
        let mut x: Block = serde_json::from_value(json!({ "id": id, "type": ty })).unwrap();
        for (l, t) in links {
            x.links
                .entry((*l).to_owned())
                .or_default()
                .push((*t).to_owned());
        }
        x
    }

    fn acf(blocks: Vec<Block>, roots: &[&str]) -> ConceptFile {
        ConceptFile {
            schema_version: pw_core::acf::ACF_SCHEMA_VERSION,
            roots: roots.iter().map(|r| (*r).to_owned()).collect(),
            blocks,
        }
    }

    #[test]
    fn the_split_follows_effective_modes_both_types_and_links() {
        let r = reg();
        let before = acf(vec![b("t", "n.thing", &[]), b("x", "n.thing", &[])], &["t"]);
        // An inherited direct type lands directly; a tag (reference link) too.
        let after = acf(
            vec![
                b("t", "n.thing", &[("labels", "g")]),
                b("x", "n.thing", &[]),
                b("s", "n.sub", &[]),
            ],
            &["t"],
        );
        let s = split(&r, &before, &after);
        assert_eq!(
            s.direct.keys(),
            vec!["s".to_owned(), "t".to_owned()],
            "{s:?}"
        );
        assert!(s.influence.is_empty(), "{s:?}");
        // A structural link is an influence.
        let after = acf(
            vec![b("t", "n.thing", &[("parts", "g")]), b("x", "n.thing", &[])],
            &["t"],
        );
        assert_eq!(
            split(&r, &before, &after).influence.keys(),
            vec!["t".to_owned()]
        );
        // Retyping a structural block into a direct type is an influence (both types count),
        // and so is retyping a note into a structural type.
        let after = acf(vec![b("t", "n.note", &[]), b("x", "n.thing", &[])], &["t"]);
        assert_eq!(
            split(&r, &before, &after).influence.keys(),
            vec!["t".to_owned()]
        );
        let notes = acf(vec![b("t", "n.note", &[])], &[]);
        let retyped = acf(vec![b("t", "n.thing", &[])], &[]);
        assert_eq!(
            split(&r, &notes, &retyped).influence.keys(),
            vec!["t".to_owned()]
        );
        // A note's owning link lands directly with the note; another owned child does not.
        let after = acf(
            vec![
                b("t", "n.thing", &[("notes", "m")]),
                b("x", "n.thing", &[]),
                b("m", "n.sub", &[]),
            ],
            &["t"],
        );
        let s = split(&r, &before, &after);
        assert_eq!(
            s.direct.keys(),
            vec!["m".to_owned(), "t".to_owned()],
            "{s:?}"
        );
        assert!(s.influence.is_empty(), "{s:?}");
        let after = acf(
            vec![
                b("t", "n.thing", &[("children", "y")]),
                b("x", "n.thing", &[]),
                b("y", "n.thing", &[]),
            ],
            &["t"],
        );
        assert!(split(&r, &before, &after).direct.is_empty());
        // A new root is an influence, carried in the change.
        let after = acf(
            vec![b("t", "n.thing", &[]), b("x", "n.thing", &[])],
            &["t", "x"],
        );
        let s = split(&r, &before, &after);
        assert_eq!(s.influence.roots, vec!["x".to_owned()]);
        let applied = s.influence.applied_to(&before);
        assert_eq!(applied.roots, vec!["t".to_owned(), "x".to_owned()]);
    }
}

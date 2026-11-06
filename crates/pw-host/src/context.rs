//! `patchwork:context`: what a fresh context window needs before its first question (the Orient
//! step of `docs/contracts/agent-workflow.md`). It reads identities, never the code: no pack
//! runs and the catalogue isn't opened, so it stays cheap, and it is cached by those identities.
//! Every answer names its inputs; if they changed while it was assembled, it says so rather than
//! presenting a snapshot that never existed.

use std::path::Path;
use std::sync::Mutex;

use pw_store::influence as inf;
use serde_json::{json, Value};

use crate::{Args, Context, Effects, FunctionDecl, Param, ParamType, Registrar};

/// The digest of a file, or `missing`.
fn identity(path: Option<&Path>) -> String {
    match path.map(std::fs::read) {
        Some(Ok(b)) => inf::digest(&b),
        Some(Err(_)) => "missing".to_owned(),
        None => "none".to_owned(),
    }
}

/// What the answer describes: the definition, the dedicated ACF, the edits ACF, the roots in
/// effect and the fact generation. Two equal identities give the same answer.
fn inputs(ctx: &Context) -> Value {
    let ws = ctx.workspace;
    let generation = ws
        .primary()
        .next()
        .and_then(|r| pw_index::generations::Store::for_home(&r.path).ok())
        .and_then(|s| s.current().ok().flatten());
    json!({
        "definition": identity(ws.file.as_deref()),
        "acf": identity(ws.acf.as_deref()),
        "edits": identity(ws.edits.as_deref()),
        "roots": inf::digest(
            ws.roots
                .iter()
                .map(|r| format!("{}={}", r.id, r.path.display()))
                .collect::<Vec<_>>()
                .join(";")
                .as_bytes(),
        ),
        "factGeneration": generation,
    })
}

/// When the binary was built, as far as a stale one can be told: its size and time on disk.
fn binary() -> Value {
    let exe = std::env::current_exe().ok();
    let meta = exe.as_ref().and_then(|e| std::fs::metadata(e).ok());
    let built = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| inf::utc(d.as_millis() as u64));
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "commit": env!("PW_COMMIT"),
        "path": exe,
        "bytes": meta.map(|m| m.len()),
        "built": built,
    })
}

fn assemble(ctx: &Context) -> Value {
    let ws = ctx.workspace;
    let pending = inf::proposals(ws).map(|all| {
        all.iter()
            .filter(|p| p.state().lifecycle == "pending")
            .count()
    });
    let roots: Vec<Value> = ws
        .roots
        .iter()
        .map(|r| {
            json!({
                "id": r.id, "path": r.path, "role": format!("{:?}", r.role).to_lowercase(),
                "exists": r.exists, "readOnly": r.read_only,
            })
        })
        .collect();
    let packs: Vec<Value> = ctx
        .plugins
        .pack_identities()
        .iter()
        .map(|(k, v)| json!({ "plugin": k, "version": v.version }))
        .collect();
    let systems = ws
        .acf
        .as_ref()
        .and_then(|a| pw_store::mount::View::open(a, &ctx.plugins.registry).ok())
        .map(|v| v.acf.len());
    json!({
        "workspace": ws.definition.as_ref().map(|d| d.name.clone()),
        "definition": ws.file,
        "acf": ws.acf,
        "acfBlocks": systems,
        "editsAcf": ws.edits,
        "pendingProposals": pending.as_ref().ok(),
        "roots": roots,
        "binary": binary(),
        "packs": packs,
        "caller": crate::influence::author(),
        "health": crate::health(ws, ctx.plugins),
        "next": "acf:find and architecture:context for a System, file or symbol; influence:list before editing",
    })
}

/// The first thing an agent reads, so it stays small: primary roots in full, the rest as a count,
/// and what's wrong as a count. `detail` keeps everything.
fn compact(mut v: Value) -> Value {
    let all = v["roots"].as_array().cloned().unwrap_or_default();
    let (primary, other): (Vec<Value>, Vec<Value>) =
        all.into_iter().partition(|r| r["role"] == "primary");
    let cloned = other.iter().filter(|r| r["exists"] == true).count();
    v["roots"] = json!(primary);
    v["referenceRoots"] = json!({ "total": other.len(), "present": cloned });
    if let Some(h) = v["health"].as_object_mut() {
        for (k, x) in h.iter_mut() {
            if k != "limits" {
                if let Some(n) = x.as_array().map(Vec::len) {
                    *x = json!(n);
                }
            }
        }
    }
    v["detail"] = json!("`detail=true` lists every root and diagnostic");
    v
}

type Cached = Option<(Value, Value)>;

fn cache() -> &'static Mutex<Cached> {
    static C: std::sync::OnceLock<Mutex<Cached>> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

pub fn register(r: &mut Registrar) -> Result<(), String> {
    r.function(
        FunctionDecl {
            name: "patchwork:context".to_owned(),
            version: 1,
            description: "Start here. What this Work Space is: its roots and policies, its dedicated and edits ACFs, this binary and the loaded packs, who you are and how that was established, what is degraded, how many proposals are pending. Cheap: it reads no code. `inputs` names what the answer describes; `changed` says they moved while it was assembled.".to_owned(),
            params: vec![Param::optional(
                "detail",
                ParamType::Bool,
                "Every root and diagnostic, not the short form.",
            )],
            returns: "{ workspace, definition, acf, editsAcf, pendingProposals, roots, binary, packs, caller, health, inputs, changed, next }".to_owned(),
            effects: Effects::Read,
            actions: vec![],
            shares: None,
            handle: None,
            highlights: vec![],
            output: None,
        },
        Box::new(|ctx: &Context, a: &Args| {
            let shown = |v: Value| {
                if a.get("detail").and_then(Value::as_bool) == Some(true) {
                    v
                } else {
                    compact(v)
                }
            };
            let before = inputs(ctx);
            if let Ok(c) = cache().lock() {
                if let Some((key, v)) = c.as_ref() {
                    if *key == before {
                        let mut v = v.clone();
                        v["cached"] = json!(true);
                        return Ok(shown(v));
                    }
                }
            }
            let mut v = assemble(ctx);
            let after = inputs(ctx);
            let changed = before != after;
            v["inputs"] = after.clone();
            v["changed"] = json!(changed);
            v["cached"] = json!(false);
            if !changed {
                if let Ok(mut c) = cache().lock() {
                    *c = Some((after, v.clone()));
                }
            }
            Ok(shown(v))
        }),
    )
}

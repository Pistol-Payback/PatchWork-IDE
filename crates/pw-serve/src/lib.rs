//! `patchwork serve`: a localhost-only, read-only HTTP JSON API over the same functions as the
//! CLI (Work Space, search, check, island plans, blocks), for agents and as a scan target for
//! ZAP. Responses use the CLI envelope. Every route names the Stitches it crosses, and each
//! crossing is a fault point (`pw_fault`) so reliability runs can fail it on purpose.

pub mod http;

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use pw_core::acf::ConceptFile;
use pw_plugins::Loaded;
use pw_store::workspace::{Role, Workspace};
use serde_json::{json, Value};

pub use http::{parse_request, ParseError, Request, Response};

/// Concurrent connections served; more are answered 503.
pub const MAX_CONNECTIONS: usize = 32;
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// One API route and the Stitches its handler crosses (fault points, finding attribution).
#[derive(Debug, Clone, Copy)]
pub struct Route {
    pub path: &'static str,
    pub summary: &'static str,
    /// Query parameters: (name, required, description).
    pub params: &'static [(&'static str, bool, &'static str)],
    pub stitches: &'static [&'static str],
}

pub const ROUTES: &[Route] = &[
    Route {
        path: "/api/openapi.json",
        summary: "This API as OpenAPI 3.0.",
        params: &[],
        stitches: &[],
    },
    Route {
        path: "/api/workspace",
        summary: "The Work Space: roots with roles and whether each exists.",
        params: &[],
        stitches: &["stitch.serve.workspace@sys.serve#ep.workspace.workspace"],
    },
    Route {
        path: "/api/search",
        summary: "Bounded path and content search across the Work Space's roots.",
        params: &[
            ("q", true, "Text to find"),
            ("role", false, "primary or reference"),
            ("root", false, "Comma-separated root ids"),
            ("max", false, "Maximum hits (default 200, at most 1000)"),
        ],
        stitches: &["stitch.serve.workspace@sys.serve#ep.workspace.search"],
    },
    Route {
        path: "/api/check",
        summary: "Validate the architecture ACF and its code membership.",
        params: &[],
        stitches: &[
            "stitch.core.serve@sys.serve#ep.core.validate",
            "stitch.serve.workspace@sys.serve#ep.workspace.list-files",
            "stitch.isolate.serve@sys.serve#ep.isolate.membership",
        ],
    },
    Route {
        path: "/api/plan",
        summary: "Plan isolation islands for a selection of blocks.",
        params: &[
            ("select", true, "Comma-separated block ids"),
            ("mode", false, "together (default) or separately"),
        ],
        stitches: &["stitch.isolate.serve@sys.serve#ep.isolate.plan"],
    },
    Route {
        path: "/api/blocks",
        summary: "Every block of the architecture ACF: id, type, name.",
        params: &[("type", false, "Only blocks of this type")],
        stitches: &[],
    },
    Route {
        path: "/api/block",
        summary: "One block with its fields and links.",
        params: &[("id", true, "Block id")],
        stitches: &[],
    },
];

/// What the server answers from: loaded once at startup.
pub struct State {
    pub ws: Workspace,
    pub loaded: Loaded,
    pub acf_path: PathBuf,
    pub acf: ConceptFile,
}

impl State {
    pub fn load(ws: Workspace, plugin_dirs: &[PathBuf], acf_path: &Path) -> Result<State, String> {
        let bytes = std::fs::read(acf_path).map_err(|e| format!("{}: {e}", acf_path.display()))?;
        let acf: ConceptFile = pw_core::encoding::read_acf(&bytes)
            .map_err(|e| format!("{}: {e}", acf_path.display()))?;
        Ok(State {
            ws,
            loaded: pw_plugins::load(plugin_dirs),
            acf_path: acf_path.to_path_buf(),
            acf,
        })
    }
}

fn envelope(status: &str, data: Value) -> Vec<u8> {
    serde_json::to_vec(
        &json!({ "patchwork": env!("CARGO_PKG_VERSION"), "status": status, "data": data }),
    )
    .unwrap_or_default()
}

fn ok(data: Value) -> Response {
    Response {
        status: 200,
        content_type: "application/json",
        body: envelope("ok", data),
    }
}

pub fn error(status: u16, message: &str) -> Response {
    Response {
        status,
        content_type: "application/json",
        body: envelope("error", json!({ "message": message })),
    }
}

/// The OpenAPI 3.0 document for [`ROUTES`].
pub fn openapi() -> Value {
    let mut paths = serde_json::Map::new();
    for r in ROUTES {
        let params: Vec<Value> = r
            .params
            .iter()
            .map(|(name, required, description)| {
                json!({ "name": name, "in": "query", "required": required, "description": description, "schema": { "type": "string" } })
            })
            .collect();
        paths.insert(
            r.path.to_owned(),
            json!({ "get": { "summary": r.summary, "parameters": params, "responses": { "200": { "description": "CLI envelope", "content": { "application/json": {} } } } } }),
        );
    }
    json!({
        "openapi": "3.0.3",
        "info": { "title": "PatchWork", "version": env!("CARGO_PKG_VERSION"), "description": "Read-only localhost API over the PatchWork CLI." },
        "servers": [{ "url": "/" }],
        "paths": paths,
    })
}

fn fault(id: &str) -> Result<(), Response> {
    pw_fault::point(id).map_err(|e| error(503, &e.to_string()))
}

/// Answer one request. Pure apart from reading the Work Space; never writes.
pub fn handle(state: &State, req: &Request) -> Response {
    if req.method != "GET" && req.method != "HEAD" {
        return error(405, "read-only API: GET only");
    }
    match route(state, req) {
        Ok(r) | Err(r) => r,
    }
}

fn route(state: &State, req: &Request) -> Result<Response, Response> {
    let need = |name: &str| {
        req.param(name)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| error(400, &format!("missing query parameter `{name}`")))
    };
    Ok(match req.path.as_str() {
        // The document itself, not the envelope, so scanners and clients can import it.
        "/api/openapi.json" => Response {
            status: 200,
            content_type: "application/json",
            body: serde_json::to_vec(&openapi()).unwrap_or_default(),
        },
        "/api/workspace" => {
            fault("stitch.serve.workspace@sys.serve#ep.workspace.workspace")?;
            ok(
                json!({ "name": state.ws.name, "roots": state.ws.roots, "violations": state.ws.problems }),
            )
        }
        "/api/search" => {
            let text = need("q")?;
            let mut q = pw_store::search::Query::new(text);
            q.role = match req.param("role") {
                None | Some("") => None,
                Some("primary") => Some(Role::Primary),
                Some("reference") => Some(Role::Reference),
                Some(_) => return Err(error(400, "role must be primary or reference")),
            };
            q.roots = req
                .param("root")
                .map(|r| {
                    r.split(',')
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            if let Some(max) = req.param("max") {
                let n: usize = max
                    .parse()
                    .map_err(|_| error(400, "max must be a number"))?;
                q.max_hits = n.min(1000);
            }
            fault("stitch.serve.workspace@sys.serve#ep.workspace.search")?;
            ok(json!(pw_store::search::search(&state.ws, &q)))
        }
        "/api/check" => {
            fault("stitch.core.serve@sys.serve#ep.core.validate")?;
            let mut violations = state.loaded.diagnostics.clone();
            violations.extend(state.acf.validate(&state.loaded.registry));
            fault("stitch.serve.workspace@sys.serve#ep.workspace.list-files")?;
            let (files, truncated) =
                pw_store::search::code_files(&state.ws, pw_store::search::MAX_FILES_PER_ROOT);
            let files: Vec<_> = files
                .into_iter()
                .map(|f| pw_isolate::code::SourceFile {
                    rel: f.rel,
                    abs: f.abs,
                })
                .collect();
            fault("stitch.isolate.serve@sys.serve#ep.isolate.membership")?;
            let m = pw_isolate::code::membership(
                &state.acf,
                &state.loaded.registry,
                &files,
                truncated,
                // The syntax tier: `serve` answers requests, it does not host packs.
                None,
                &Default::default(),
            );
            violations.extend(pw_isolate::code::diagnostics(&m));
            // The same baseline rule as `check` (skipped while serve maps at the syntax tier:
            // without pack facts there are no calls to compare).
            violations.extend(pw_isolate::code::baseline_report(&m, &state.acf_path).diagnostics);
            // The CLI envelope's status: violations are not `ok`.
            let status = if violations.is_empty() {
                "ok"
            } else {
                "violations"
            };
            Response {
                status: 200,
                content_type: "application/json",
                body: envelope(
                    status,
                    json!({ "acf": state.acf_path, "violations": violations }),
                ),
            }
        }
        "/api/plan" => {
            let select: Vec<String> = need("select")?
                .split(',')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            let mode = match req.param("mode") {
                None | Some("") => pw_isolate::Mode::Together,
                Some(m) => pw_isolate::Mode::parse(m)
                    .ok_or_else(|| error(400, "mode must be together or separately"))?,
            };
            fault("stitch.isolate.serve@sys.serve#ep.isolate.plan")?;
            ok(json!(pw_isolate::plan(
                &state.acf,
                &state.loaded.registry,
                &select,
                mode
            )))
        }
        "/api/blocks" => {
            let ty = req.param("type");
            let blocks: Vec<Value> = state
                .acf
                .blocks
                .iter()
                .filter(|b| ty.is_none_or(|t| b.ty == t))
                .map(|b| json!({ "id": b.id, "type": b.ty, "name": b.name }))
                .collect();
            ok(json!({ "blocks": blocks }))
        }
        "/api/block" => {
            let id = need("id")?;
            let b = state
                .acf
                .blocks
                .iter()
                .find(|b| b.id == id)
                .ok_or_else(|| error(404, &format!("no block `{id}`")))?;
            ok(json!(b))
        }
        _ => error(404, "no such route; see /api/openapi.json"),
    })
}

/// Bind to `127.0.0.1:port` (0 = any free port). Never binds a non-loopback address.
pub fn bind(port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
}

fn respond(stream: &mut TcpStream, r: &Response, head_only: bool) {
    let mut bytes = r.to_bytes();
    if head_only {
        bytes.truncate(bytes.len() - r.body.len());
    }
    let _ = stream.write_all(&bytes);
    let _ = stream.flush();
}

fn connection(state: &State, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(READ_TIMEOUT));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let req = loop {
        match parse_request(&buf) {
            Ok((req, _)) => break req,
            Err(ParseError::Incomplete) => {}
            Err(e) => return respond(&mut stream, &error(e.status(), &e.to_string()), false),
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    // A panic inside a handler (a bug, or an injected fault) answers 500; the server stays up.
    let r = catch_unwind(AssertUnwindSafe(|| handle(state, &req)))
        .unwrap_or_else(|_| error(500, "internal error"));
    eprintln!("[serve] {} {} -> {}", req.method, req.path, r.status);
    respond(&mut stream, &r, req.method == "HEAD");
}

/// Serve until the process ends: one thread per connection, at most [`MAX_CONNECTIONS`].
pub fn serve(listener: TcpListener, state: Arc<State>) -> std::io::Result<()> {
    let active = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        if active.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
            active.fetch_sub(1, Ordering::AcqRel);
            respond(&mut stream, &error(503, "too many connections"), false);
            continue;
        }
        let (state, active) = (state.clone(), active.clone());
        std::thread::spawn(move || {
            connection(&state, stream);
            active.fetch_sub(1, Ordering::AcqRel);
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let ws = Workspace::discover(&root);
        State::load(
            ws,
            &pw_store::workspace::plugin_dirs_near(&root),
            &pw_store::workspace::Workspace::discover(&root).acf.unwrap(),
        )
        .unwrap()
    }

    fn get(state: &State, target: &str) -> (u16, Value) {
        let raw = format!("GET {target} HTTP/1.1\r\nHost: x\r\n\r\n");
        let (req, _) = parse_request(raw.as_bytes()).unwrap();
        let r = handle(state, &req);
        (r.status, serde_json::from_slice(&r.body).unwrap())
    }

    #[test]
    fn routes_answer_with_the_cli_envelope() {
        let s = state();
        let (code, v) = get(&s, "/api/workspace");
        assert_eq!((code, v["status"].as_str()), (200, Some("ok")));
        assert_eq!(v["data"]["name"], "PatchWork");
        let (code, v) = get(&s, "/api/plan?select=sys.workspace");
        assert_eq!(code, 200);
        assert!(!v["data"]["islands"].as_array().unwrap().is_empty());
        let (code, v) = get(&s, "/api/block?id=sys.core");
        assert_eq!((code, v["data"]["id"].as_str()), (200, Some("sys.core")));
        let (code, v) = get(&s, "/api/openapi.json");
        assert_eq!((code, v["openapi"].as_str()), (200, Some("3.0.3")));
        assert_eq!(v["paths"].as_object().unwrap().len(), ROUTES.len());
    }

    #[test]
    fn check_says_violations_in_the_envelope_status() {
        let (_, v) = get(&state(), "/api/check");
        let any = !v["data"]["violations"].as_array().unwrap().is_empty();
        assert_eq!(v["status"], if any { "violations" } else { "ok" });
    }

    #[test]
    fn bad_input_is_a_4xx_envelope_never_a_panic() {
        let s = state();
        assert_eq!(get(&s, "/api/search").0, 400);
        assert_eq!(get(&s, "/api/search?q=x&role=nope").0, 400);
        assert_eq!(get(&s, "/api/plan?select=a&mode=sideways").0, 400);
        assert_eq!(get(&s, "/api/block?id=nope").0, 404);
        let (code, v) = get(&s, "/nope");
        assert_eq!((code, v["status"].as_str()), (404, Some("error")));
        let (req, _) = parse_request(b"POST /api/check HTTP/1.1\r\n\r\n").unwrap();
        assert_eq!(handle(&s, &req).status, 405);
    }
}

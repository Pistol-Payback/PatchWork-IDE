//! PatchWork's own fuzz targets (`pw-fuzz` layouts over real entry points). One target per
//! process run, so an abort loses only that target:
//!
//! ```text
//! pw-fuzz-targets list
//! pw-fuzz-targets run <target> [--seconds 10] [--seed 1] [--hang-ms 2000] [--inflight <file>]
//! ```
//!
//! Prints one JSON object on stdout (the target list, or a `pw_fuzz::Report`). Exit status 3
//! means the report ends in a hang.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use pw_fuzz::layout::*;
use pw_fuzz::{Budget, Target};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const TOKEN: &str = "abcdefghijklmnopqrstuvwxyz0123456789-_.";

// ---- serve.request: HTTP requests into `patchwork serve` -----------------------------------

fn http_request() -> Node {
    let route = choice(
        pw_serve::ROUTES
            .iter()
            .map(|r| fixed(r.path))
            .chain([seq([fixed("/api/"), hole("path", Gen::text(TOKEN, 0, 12))])]),
    );
    let param = seq([
        choice([
            fixed("q"),
            fixed("select"),
            fixed("mode"),
            fixed("role"),
            fixed("root"),
            fixed("max"),
            fixed("id"),
            fixed("type"),
            hole("key", Gen::text(TOKEN, 0, 6)),
        ]),
        fixed("="),
        hole(
            "value",
            Gen::OneOf(
                [
                    "sys.core",
                    "sys.workspace,sys.index",
                    "together",
                    "separately",
                    "primary",
                    "reference",
                    "fn",
                    "10",
                    "0",
                    "architecture.system",
                ]
                .iter()
                .map(|s| s.as_bytes().to_vec())
                .collect(),
            ),
        ),
    ]);
    let header = seq([
        hole("name", Gen::text("abcdefghijklmnopqrstuvwxyz-", 1, 16)),
        fixed(": "),
        hole(
            "value",
            Gen::text("abcdefghijklmnopqrstuvwxyz0123456789 /;=,", 0, 24),
        ),
        fixed("\r\n"),
    ]);
    seq([
        choice([
            fixed("GET"),
            fixed("HEAD"),
            fixed("POST"),
            hole("method", Gen::text("ABCDEFGHIJKLMNOPQRSTUVWXYZ", 1, 8)),
        ]),
        fixed(" "),
        route,
        choice([fixed(""), seq([fixed("?"), repeat(param, 0, 4, "&")])]),
        fixed(" HTTP/1.1\r\nHost: 127.0.0.1\r\n"),
        repeat(header, 0, 4, ""),
        fixed("Content-Length: "),
        derived("body", Derive::Length, IntEnc::Decimal),
        fixed("\r\n\r\n"),
        named("body", hole("body", Gen::Bytes { min: 0, max: 64 })),
    ])
}

fn serve_state() -> &'static pw_serve::State {
    static STATE: OnceLock<pw_serve::State> = OnceLock::new();
    STATE.get_or_init(|| {
        // A tiny Work Space so search and check stay fast; the real ACF and plugins.
        let dir = std::env::temp_dir().join(format!("pw-fuzz-serve-{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("src"));
        let _ = std::fs::write(dir.join("src/lib.rs"), "pub fn plan() {}\n");
        let _ = std::fs::write(dir.join("README.md"), "fuzz fixture\n");
        let ws = pw_store::workspace::Workspace::implicit(&dir);
        pw_serve::State::load(
            ws,
            &pw_store::workspace::plugin_dirs_near(&repo()),
            &pw_store::workspace::Workspace::discover(&repo())
                .acf
                .unwrap(),
        )
        .expect("serve fixture state")
    })
}

fn run_http_request(bytes: &[u8]) {
    if let Ok((req, used)) = pw_serve::parse_request(bytes) {
        assert!(used <= bytes.len());
        let r = pw_serve::handle(serve_state(), &req);
        let v: serde_json::Value = serde_json::from_slice(&r.body).expect("response is JSON");
        assert!(
            v.get("status").is_some() || req.path == "/api/openapi.json",
            "response uses the envelope"
        );
    }
}

// ---- isolate.glob: System `paths` patterns against file paths -------------------------------

fn glob() -> Node {
    let segment = choice([
        fixed("*"),
        fixed("**"),
        fixed("?"),
        hole("lit", Gen::text("abc.", 1, 3)),
    ]);
    seq([
        named("pattern", repeat(segment, 0, 12, "/")),
        fixed("\0"),
        named(
            "path",
            repeat(hole("part", Gen::text("abc.", 1, 6)), 0, 12, "/"),
        ),
    ])
}

fn run_glob(bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    let (pattern, path) = text.split_once('\0').unwrap_or((&text, ""));
    pw_isolate::code::glob_match(pattern, path);
}

// ---- isolate.cargo-manifest: Cargo.toml parsing for code membership --------------------------

fn cargo_manifest() -> Node {
    let line = seq([
        hole("key", Gen::text(TOKEN, 0, 12)),
        choice([fixed(" = "), fixed("="), fixed(".workspace = "), fixed("")]),
        hole(
            "value",
            Gen::text("\"{}=,. abcdefghijklmnopqrstuvwxyz0123456789", 0, 24),
        ),
    ]);
    let section = seq([
        fixed("["),
        choice([
            fixed("package"),
            fixed("dependencies"),
            fixed("dev-dependencies"),
            fixed("target.'cfg(windows)'.dependencies"),
            hole("table", Gen::text(TOKEN, 0, 12)),
        ]),
        fixed("]\n"),
        repeat(line, 0, 6, "\n"),
    ]);
    repeat(section, 0, 5, "\n")
}

fn run_cargo_manifest(bytes: &[u8]) {
    let (_, deps) = pw_isolate::code::cargo_manifest(&String::from_utf8_lossy(bytes));
    assert!(deps.len() <= bytes.len());
}

// ---- core.acf: ACF documents through validation and island planning --------------------------

fn acf() -> Node {
    let id = || {
        hole(
            "id",
            Gen::OneOf(
                ["a", "b", "c", "sys.a", "sys.b", ""]
                    .iter()
                    .map(|s| s.as_bytes().to_vec())
                    .collect(),
            ),
        )
    };
    let link = seq([
        fixed("\""),
        choice([
            fixed("subsystems"),
            fixed("stitches"),
            fixed("endpoints"),
            fixed("systems"),
            fixed("members"),
            hole("label", Gen::text(TOKEN, 0, 8)),
        ]),
        fixed("\":[\""),
        repeat(id(), 0, 3, "\",\""),
        fixed("\"]"),
    ]);
    let block = seq([
        fixed("{\"id\":\""),
        id(),
        fixed("\",\"type\":\""),
        choice([
            fixed("architecture.system"),
            fixed("architecture.stitch"),
            fixed("core.abstract"),
            hole("type", Gen::text(TOKEN, 0, 12)),
        ]),
        fixed("\",\"name\":\""),
        hole("name", Gen::text("abc ", 0, 6)),
        fixed("\",\"fields\":{\"paths\":[\"crates/**\"]},\"links\":{"),
        repeat(link, 0, 3, ","),
        fixed("}}"),
    ]);
    seq([
        fixed("{\"schemaVersion\":"),
        hole(
            "version",
            Gen::Int {
                min: 0,
                max: 3,
                enc: IntEnc::Decimal,
            },
        ),
        fixed(",\"blocks\":["),
        repeat(block, 0, 6, ","),
        fixed("]}"),
    ])
}

fn registry() -> &'static pw_core::registry::Registry {
    static REG: OnceLock<pw_core::registry::Registry> = OnceLock::new();
    REG.get_or_init(|| pw_plugins::load(&pw_store::workspace::plugin_dirs_near(&repo())).registry)
}

fn run_acf(bytes: &[u8]) {
    let Ok(acf) = serde_json::from_slice::<pw_core::acf::ConceptFile>(bytes) else {
        return;
    };
    let reg = registry();
    let _ = acf.validate(reg);
    let ids: Vec<String> = acf.blocks.iter().map(|b| b.id.clone()).collect();
    let Ok(rows) = acf.document(reg) else {
        return;
    };
    for mode in [pw_isolate::Mode::Together, pw_isolate::Mode::Separately] {
        let _ = pw_isolate::plan(&rows, reg, &ids, mode);
    }
}

const TARGETS: &[Target] = &[
    Target {
        name: "serve.request",
        system: "sys.serve",
        stitch: Some("stitch.fuzz.serve"),
        summary: "HTTP requests (method, route, query, headers, Content-Length framed body) into the serve parser and handlers.",
        layout: http_request,
        run: run_http_request,
    },
    Target {
        name: "isolate.glob",
        system: "sys.isolate",
        stitch: Some("stitch.fuzz.isolate"),
        summary: "System `paths` globs (*, **, ?, literals) against file paths.",
        layout: glob,
        run: run_glob,
    },
    Target {
        name: "isolate.cargo-manifest",
        system: "sys.isolate",
        stitch: Some("stitch.fuzz.isolate"),
        summary: "Cargo.toml sections and dependency lines for code membership.",
        layout: cargo_manifest,
        run: run_cargo_manifest,
    },
    Target {
        name: "core.acf",
        system: "sys.core",
        stitch: Some("stitch.core.fuzz"),
        summary: "ACF documents (blocks, types, links, cycles) through validation and island planning.",
        layout: acf,
        run: run_acf,
    },
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    match args.first().map(String::as_str) {
        Some("list") => {
            let list: Vec<_> = TARGETS
                .iter()
                .map(|t| serde_json::json!({ "name": t.name, "system": t.system, "stitch": t.stitch, "summary": t.summary }))
                .collect();
            println!("{}", serde_json::Value::Array(list));
        }
        Some("run") => {
            let name = args.get(1).cloned().unwrap_or_default();
            let Some(target) = TARGETS.iter().find(|t| t.name == name) else {
                eprintln!("unknown target `{name}`; see `pw-fuzz-targets list`");
                std::process::exit(2);
            };
            let budget = Budget {
                seconds: flag("--seconds")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(10.0),
                seed: flag("--seed").and_then(|s| s.parse().ok()).unwrap_or(1),
                hang_ms: flag("--hang-ms")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(2000),
                ..Budget::default()
            };
            let inflight = flag("--inflight").map(PathBuf::from);
            let report = pw_fuzz::fuzz(target, &budget, inflight.as_deref());
            println!("{}", serde_json::to_string(&report).unwrap_or_default());
        }
        _ => {
            eprintln!("usage: pw-fuzz-targets list | run <target> [--seconds S] [--seed N] [--hang-ms M] [--inflight FILE]");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_layout_is_valid_and_renders() {
        for t in TARGETS {
            let l = (t.layout)();
            check(&l).unwrap_or_else(|e| panic!("{}: {e}", t.name));
            let mut rng = pw_fuzz::Rng::new(1);
            let v = pw_fuzz::generate(&l, &mut rng);
            assert!(!render(&l, &v).is_empty() || t.name == "isolate.cargo-manifest");
        }
    }
}

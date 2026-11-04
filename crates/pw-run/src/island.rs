//! Isolated builds (E1, ADR 0009): build one System's crate against facades of the crates its
//! outbound Stitches reach, run its unit tests, and report what the boundary did — calls that
//! bypass the declared Stitches (blocked at build time), Stitches replaced by stubs that tests
//! reached, and every limit the pack met. The pack plans the projection; this module executes.

use std::collections::BTreeMap;
use std::process::Command;

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{json, Value};

use crate::{Context, Finding, Options, Severity, Suite};

/// A call or import that the facade withheld: it names a dependency item no declared Stitch
/// covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Blocked {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct IslandRun {
    pub system: String,
    pub package: String,
    /// `E1`: enforced at build time.
    pub tier: String,
    pub projection: String,
    /// Per facade: types re-exported, Stitch functions and their policies, functions withheld.
    pub facades: Value,
    pub built: bool,
    pub blocked: Vec<Blocked>,
    pub passed: u32,
    pub failed: u32,
    /// Stitches whose stub a test reached (proof the substitution was live).
    pub stub_hits: Vec<String>,
    /// Failed tests that failed at a stub (expected under `stub`); other failures are real.
    pub stub_failures: u32,
    /// Blocked Stitches a test reached, and those tests: set aside, not failures (`block`).
    pub blocked_hits: Vec<String>,
    pub blocked_failures: u32,
    pub unsupported: Vec<String>,
    /// The command the host ran.
    pub command: Vec<String>,
}

/// Build errors that mean "this names a withheld dependency item": not found (E0425, E0432,
/// E0433) or private (E0603), each with its `--> file:line`.
pub fn parse_blocked(stderr: &str, root: &std::path::Path) -> Vec<Blocked> {
    let mut out: Vec<Blocked> = Vec::new();
    let lines: Vec<&str> = stderr.lines().collect();
    for (i, l) in lines.iter().enumerate() {
        let Some(msg) = l
            .strip_prefix("error[E0425]: ")
            .or_else(|| l.strip_prefix("error[E0432]: "))
            .or_else(|| l.strip_prefix("error[E0433]: "))
            // The facade's private glob import makes a withheld item visible but unreachable.
            .or_else(|| l.strip_prefix("error[E0603]: "))
        else {
            continue;
        };
        let at = lines[i + 1..]
            .iter()
            .take(4)
            .find_map(|x| x.trim().strip_prefix("--> "))
            .and_then(|loc| crate::tests::panic_location(&format!("panicked at {loc}:")));
        let (file, line) = match at {
            Some((f, l)) => {
                let f = f.replace('\\', "/");
                let root_s = crate::plain(root).to_string_lossy().replace('\\', "/");
                let rel = f
                    .strip_prefix(&root_s)
                    .map(|r| r.trim_start_matches('/').to_owned())
                    .unwrap_or(f);
                (Some(rel), Some(l))
            }
            None => (None, None),
        };
        if !out.iter().any(|b| b.message == msg && b.line == line) {
            out.push(Blocked {
                message: msg.to_owned(),
                file,
                line,
            });
        }
    }
    out
}

/// Build `system` in isolation: the Endpoints its outbound Stitch directions reach get their
/// policy from `policies` (keyed by `pw_isolate::item_key`, else `direction_key`; `pass` /
/// `stub` / `block`), else `default`. Facade entries are named by their item key, so stub and
/// blocked hits name the Stitch, the calling System and the Endpoint.
pub fn run(
    opts: &Options,
    ctx: &Context,
    files: &[String],
    system: &str,
    policies: &BTreeMap<String, String>,
    default: &str,
    inside: &std::collections::BTreeSet<String>,
) -> Result<IslandRun, String> {
    let crates: Vec<&pw_isolate::code::Crate> = ctx
        .membership
        .crates
        .iter()
        .filter(|c| c.owner == system)
        .collect();
    let [krate] = crates.as_slice() else {
        return Err(format!(
            "{system} owns {} crates; E1 isolates a System that owns exactly one",
            crates.len()
        ));
    };
    // A crate in another primary root of the Work Space ACF (`plugins:acf/native`) is built by
    // that root's own Cargo workspace; E1 builds only the home root's crates (W1 known gap).
    if let (Some(q), _) = pw_store::workspace::split_qualified(&krate.dir) {
        return Err(format!(
            "{system}'s crate {} is in the `{q}` root: E1 isolates only crates of the Work Space ACF's own root",
            krate.name
        ));
    }
    // Outbound Stitches, grouped by the crate of their provider.
    let plan = pw_isolate::plan(
        &ctx.acf,
        &ctx.registry,
        &[system.to_owned()],
        pw_isolate::Mode::Together,
    );
    let island = plan.islands.first().ok_or("no island for this System")?;
    let mut facades: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut skipped = Vec::new();
    let planned_blocks = ctx.registry.planned(&ctx.acf);
    let planned = |id: &str| planned_blocks.contains(id);
    for c in &island.outbound {
        // A Stitch to a System inside the session's island stays real.
        if inside.contains(&c.provider) || planned(&c.block) {
            continue;
        }
        for e in &c.via {
            let Some(b) = ctx.acf.blocks.iter().find(|b| &b.id == e) else {
                continue;
            };
            if planned(e) {
                continue;
            }
            let Some(symbol) = ctx
                .registry
                .role_str(b, pw_core::registry::FieldRole::Symbol)
            else {
                continue;
            };
            let key = pw_isolate::item_key(&c.block, &c.consumer, e);
            // Packages outside the Work Space have no projection to substitute: they stay real.
            if ctx.membership.external_systems.contains(&c.provider) {
                skipped.push(format!(
                    "{key}: external System {} stays real (packages outside the Work Space are not substituted at E1)",
                    c.provider
                ));
                continue;
            }
            let owner_crates: Vec<&str> = ctx
                .membership
                .crates
                .iter()
                .filter(|k| k.owner == c.provider)
                .map(|k| k.name.as_str())
                .collect();
            let [pkg] = owner_crates.as_slice() else {
                skipped.push(format!(
                    "{key}: provider {} owns {} crates",
                    c.provider,
                    owner_crates.len()
                ));
                continue;
            };
            let policy = pw_isolate::session::resolve(policies, &c.block, &c.consumer, e, default);
            facades
                .entry((*pkg).to_owned())
                .or_default()
                .push(json!({ "id": key, "symbol": symbol, "policy": policy }));
        }
    }
    // At the package's depth below the root (`crates/pw-store` → `.patchwork/pw-store`), so
    // `CARGO_MANIFEST_DIR`-relative paths in its tests still reach the same files.
    let depth = krate.dir.split('/').filter(|s| !s.is_empty()).count();
    let out = if depth >= 2 {
        let mut p = crate::plain(&opts.root).join(".patchwork");
        for _ in 2..depth {
            p.push("island");
        }
        p.join(&krate.name)
    } else {
        crate::plain(&opts.target_dir)
            .join("islands")
            .join(&krate.name)
    };
    let plan = json!({
        "package": krate.name,
        "out": out,
        "facades": facades.iter().map(|(p, s)| json!({ "package": p, "stitches": s })).collect::<Vec<_>>(),
    });
    let built = pw_index::pack_build(&opts.root, files, plan)?;
    let command: Vec<String> = built["commands"][0]
        .as_array()
        .ok_or("the pack returned no command")?
        .iter()
        .filter_map(|c| c.as_str().map(str::to_owned))
        .collect();
    let (exe, args) = command.split_first().ok_or("empty command")?;
    let o = Command::new(if exe == "cargo" {
        std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())
    } else {
        exe.clone()
    })
    .args(args)
    .current_dir(&opts.root)
    .env(
        "CARGO_TARGET_DIR",
        crate::plain(&opts.target_dir).join("islands-target"),
    )
    .output()
    .map_err(|e| format!("{exe}: {e}"))?;
    let stdout = String::from_utf8_lossy(&o.stdout);
    let stderr = String::from_utf8_lossy(&o.stderr);
    let results = crate::tests::parse_results(&stdout);
    let failures = crate::tests::parse_failures(&stdout);
    // Errors inside a facade are the projection failing to build, not bypasses.
    let (facade_errors, blocked): (Vec<Blocked>, Vec<Blocked>) = parse_blocked(&stderr, &opts.root)
        .into_iter()
        .partition(|b| b.file.as_deref().is_some_and(|f| f.starts_with("facades/")));
    let built_ok = blocked.is_empty()
        && facade_errors.is_empty()
        && (o.status.success() || !results.is_empty());
    let mut stub_hits: Vec<String> = Vec::new();
    let mut stub_failures = 0;
    let mut blocked_hits: Vec<String> = Vec::new();
    let mut blocked_failures = 0;
    for text in failures.values() {
        if let Some(rest) = text.split("PatchWork blocked: ").nth(1) {
            blocked_failures += 1;
            let id = rest.split_whitespace().next().unwrap_or("").to_owned();
            if !blocked_hits.contains(&id) {
                blocked_hits.push(id);
            }
            continue;
        }
        if let Some(rest) = text.split("PatchWork stub: ").nth(1) {
            stub_failures += 1;
            let id = rest.split_whitespace().next().unwrap_or("").to_owned();
            if !stub_hits.contains(&id) {
                stub_hits.push(id);
            }
        }
    }
    let mut unsupported: Vec<String> = built["unsupported"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| u.as_str().map(str::to_owned))
        .collect();
    unsupported.extend(skipped);
    for e in &facade_errors {
        unsupported.push(format!(
            "a facade did not compile ({}:{}): {}",
            e.file.as_deref().unwrap_or("?"),
            e.line.unwrap_or(0),
            e.message
        ));
    }
    if !built_ok && blocked.is_empty() {
        let tail: Vec<&str> = stderr
            .lines()
            .filter(|l| l.starts_with("error"))
            .take(5)
            .collect();
        unsupported.push(format!(
            "the projection did not build: {}",
            tail.join(" | ")
        ));
    }
    Ok(IslandRun {
        system: system.to_owned(),
        package: krate.name.clone(),
        tier: "E1".into(),
        projection: out.to_string_lossy().into_owned(),
        facades: built["facades"].clone(),
        built: built_ok,
        blocked,
        passed: results.iter().filter(|r| r.passed).count() as u32,
        failed: results.iter().filter(|r| !r.passed).count() as u32,
        stub_hits,
        stub_failures,
        blocked_hits,
        blocked_failures,
        unsupported,
        command,
    })
}

/// Findings for an isolated build: each blocked bypass is an error on the island's System
/// (with the caller's location); unsupported limits are a warning.
pub fn findings(r: &IslandRun) -> Vec<Finding> {
    let mut out: Vec<Finding> = r
        .blocked
        .iter()
        .map(|b| Finding {
            suite: Suite::Tests,
            system: r.system.clone(),
            stitch: None,
            severity: Severity::Error,
            title: format!("Bypasses the declared Stitches: {}", b.message),
            detail: format!(
                "Built in isolation (E1) against facades that expose only the declared Stitches; this use names a dependency item no Stitch declares, so the build refuses it. Declare a Stitch for it, or route through an existing one.\nProjection: {}",
                r.projection
            ),
            file: b.file.clone(),
            line: b.line,
        })
        .collect();
    if !r.unsupported.is_empty() {
        out.push(Finding {
            suite: Suite::Tests,
            system: r.system.clone(),
            stitch: None,
            severity: Severity::Warning,
            title: format!("Isolation limits met ({})", r.unsupported.len()),
            detail: r.unsupported.join("\n"),
            file: None,
            line: None,
        });
    }
    out
}

#[cfg(test)]
mod qualification {
    //! The E1 qualification fixtures (research doc): a stubbed outbound boundary with an
    //! attempted bypass must show the actual enforcement, not just a successful compilation.
    use super::*;

    /// PatchWork's fixture plugins (`tests/fixtures/plugins`): test data, never the default plugins.
    fn fixture_plugins() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins")
    }

    struct Fixture {
        dir: std::path::PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn fixture(name: &str, a_src: &str) -> Fixture {
        let dir = std::env::temp_dir().join(format!("pw-run-island-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let w = |rel: &str, body: &str| {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        w(
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\nresolver = \"2\"\n",
        );
        w("crates/a/Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\nb = { path = \"../b\" }\n");
        w("crates/a/src/lib.rs", a_src);
        w(
            "crates/b/Cargo.toml",
            "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        );
        w("crates/b/src/lib.rs", "pub struct Record(pub u8);\npub fn write(r: Record) -> u8 { r.0 + 1 }\npub fn secret() -> u8 { 42 }\n");
        w(
            "architecture.acf",
            r#"{ "schemaVersion": 1, "roots": ["sys.root"], "blocks": [
                { "id": "sys.root", "type": "fx.system", "name": "Root", "fields": { "kind": "abstract", "paths": ["Cargo.toml", "architecture.acf"] }, "links": { "subsystems": ["sys.a", "sys.b"], "stitches": ["stitch.a.b"] } },
                { "id": "sys.a", "type": "fx.system", "name": "A", "fields": { "kind": "crate", "paths": ["crates/a/**"] } },
                { "id": "sys.b", "type": "fx.system", "name": "B", "fields": { "kind": "crate", "paths": ["crates/b/**"] }, "links": { "endpoints": ["ep.b.write"] } },
                { "id": "ep.b.write", "type": "fx.endpoint", "name": "Write", "fields": { "symbol": "b::write" } },
                { "id": "stitch.a.b", "type": "fx.stitch", "name": "A ↔ B", "links": { "systems": ["sys.a", "sys.b"], "endpoints": ["ep.b.write"] } }
            ] }"#,
        );
        Fixture {
            dir: dir.canonicalize().unwrap(),
        }
    }

    fn island(fx: &Fixture, policy: &str) -> IslandRun {
        let plugins = vec![fixture_plugins()];
        let mut opts = Options::new(&fx.dir, &fx.dir.join("architecture.acf"), plugins);
        opts.target_dir = fx.dir.join("target");
        let ws = pw_store::workspace::Workspace::implicit(&fx.dir);
        pw_index::pack::in_process(pw_pack_rust::rpc::handle);
        let ctx = Context::load(&opts, &ws).unwrap();
        let files: Vec<String> = ["Cargo.toml", "crates/a/Cargo.toml", "crates/b/Cargo.toml"]
            .iter()
            .map(|s| (*s).into())
            .collect();
        run(
            &opts,
            &ctx,
            &files,
            "sys.a",
            &BTreeMap::new(),
            policy,
            &Default::default(),
        )
        .unwrap()
    }

    const TEST: &str = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn writes() {\n        assert_eq!(super::run(), 2);\n    }\n}\n";

    #[test]
    fn a_bypass_of_the_declared_stitches_is_blocked_at_build_time() {
        let fx = fixture(
            "bypass",
            &format!("pub fn run() -> u8 {{ b::write(b::Record(1)) + b::secret() }}\n{TEST}"),
        );
        let r = island(&fx, "pass");
        assert!(!r.built, "{r:#?}");
        assert_eq!(r.blocked.len(), 1, "{r:#?}");
        assert!(r.blocked[0].message.contains("secret"));
        assert_eq!(
            (r.blocked[0].file.as_deref(), r.blocked[0].line),
            (Some("crates/a/src/lib.rs"), Some(1))
        );
        assert_eq!(r.facades[0]["withheld"], json!(["b::secret"]));
        assert_eq!(findings(&r)[0].severity, Severity::Error);
    }

    #[test]
    fn pass_delegates_and_stub_is_reached_and_observed() {
        let fx = fixture(
            "pass",
            &format!("pub fn run() -> u8 {{ b::write(b::Record(1)) }}\n{TEST}"),
        );
        let r = island(&fx, "pass");
        assert!(r.built && r.blocked.is_empty(), "{r:#?}");
        assert_eq!(
            (r.passed, r.failed),
            (1, 0),
            "the real function ran through the facade"
        );
        assert!(r.stub_hits.is_empty());
        let r = island(&fx, "stub");
        assert_eq!((r.passed, r.failed), (0, 1), "{r:#?}");
        assert_eq!(
            r.stub_hits,
            ["stitch.a.b@sys.a#ep.b.write"],
            "the stub is what the test reached: the Stitch, its calling side and the Endpoint"
        );
        assert_eq!(r.stub_failures, r.failed, "every failure is a stub hit");
        let src = std::fs::read_to_string(
            std::path::Path::new(&r.projection).join("facades/b/src/lib.rs"),
        )
        .unwrap();
        assert!(src.contains("pub use pw_real_b::{Record};") && !src.contains("fn secret"));
    }

    #[test]
    fn a_blocked_stitch_still_builds_and_its_tests_are_set_aside() {
        let fx = fixture(
            "block",
            &format!("pub fn run() -> u8 {{ b::write(b::Record(1)) }}\n{TEST}"),
        );
        let r = island(&fx, "block");
        // The rest of the package builds: the blocked function is a stand-in, not missing.
        assert!(r.built && r.blocked.is_empty(), "{r:#?}");
        assert_eq!((r.passed, r.failed), (0, 1), "{r:#?}");
        assert_eq!(r.blocked_hits, ["stitch.a.b@sys.a#ep.b.write"]);
        assert_eq!(
            (r.blocked_failures, r.stub_failures),
            (1, 0),
            "the test is set aside as blocked, not counted as a stub or a failure"
        );
        let src = std::fs::read_to_string(
            std::path::Path::new(&r.projection).join("facades/b/src/lib.rs"),
        )
        .unwrap();
        assert!(
            src.contains("PatchWork blocked: stitch.a.b@sys.a#ep.b.write")
                && !src.contains("pw_real_b::write"),
            "the real code is not compiled into the island"
        );
    }
}

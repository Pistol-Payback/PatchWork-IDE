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
    /// Every test binary it started reported a result.
    pub finished: bool,
    /// Each test, and where it stopped if a stand-in stopped it.
    pub tests: Vec<crate::tests::TestOutcome>,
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

/// What to isolate, for [`run_tests`].
pub struct Request<'a> {
    pub system: &'a str,
    pub policies: &'a BTreeMap<String, String>,
    pub default: &'a str,
    pub inside: &'a std::collections::BTreeSet<String>,
    /// Run only these tests; empty runs them all.
    pub only: &'a [String],
    /// The folder of the root holding `system`'s crate, when that isn't `opts.root`. `files` are
    /// relative to it, and name the manifests of what it depends on in other roots.
    pub root: Option<&'a std::path::Path>,
}

/// [`run_tests`] on every test of a crate in `opts.root`.
pub fn run(
    opts: &Options,
    ctx: &Context,
    files: &[String],
    system: &str,
    policies: &BTreeMap<String, String>,
    default: &str,
    inside: &std::collections::BTreeSet<String>,
) -> Result<IslandRun, String> {
    run_tests(
        opts,
        ctx,
        files,
        &Request {
            system,
            policies,
            default,
            inside,
            only: &[],
            root: None,
        },
    )
}

/// Build `system` in isolation: the Endpoints its outbound Stitch directions reach get their
/// policy from `policies` (keyed by `pw_isolate::item_key`, else `direction_key`; `pass` /
/// `stub` / `block`), else `default`. Facade entries are named by their item key, so stub and
/// blocked hits name the Stitch, the calling System and the Endpoint.
pub fn run_tests(
    opts: &Options,
    ctx: &Context,
    files: &[String],
    request: &Request,
) -> Result<IslandRun, String> {
    let (system, policies, default, inside) = (
        request.system,
        request.policies,
        request.default,
        request.inside,
    );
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
    // A crate in another primary root (`acf-graph:native`) is built from that root.
    let (qualifier, dir) = pw_store::workspace::split_qualified(&krate.dir);
    if let (Some(q), None) = (qualifier, request.root) {
        return Err(format!(
            "{system}'s crate {} is in the `{q}` root: name that root to isolate it",
            krate.name
        ));
    }
    let root = request.root.unwrap_or(&opts.root);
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
            let mut owner_crates: Vec<&str> = ctx
                .membership
                .crates
                .iter()
                .filter(|k| k.owner == c.provider)
                .map(|k| k.name.as_str())
                .collect();
            // A System of many crates: the one the symbol names.
            if owner_crates.len() > 1 {
                let named = symbol.split("::").next().unwrap_or_default();
                owner_crates.retain(|k| k.replace('-', "_") == named);
            }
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
    let depth = dir.split('/').filter(|s| !s.is_empty()).count();
    let out = if depth >= 2 {
        let mut p = crate::plain(root).join(".patchwork");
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
    let built = pw_index::pack_build(root, files, plan)?;
    let mut command: Vec<String> = built["commands"][0]
        .as_array()
        .ok_or("the pack returned no command")?
        .iter()
        .filter_map(|c| c.as_str().map(str::to_owned))
        .collect();
    if !request.only.is_empty() {
        command.extend(crate::tests::exact(request.only));
    }
    let (exe, args) = command.split_first().ok_or("empty command")?;
    let o = Command::new(if exe == "cargo" {
        std::env::var("CARGO").unwrap_or_else(|_| "cargo".into())
    } else {
        exe.clone()
    })
    .args(args)
    .current_dir(root)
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
    let stand_ins: std::collections::BTreeSet<String> = facades
        .values()
        .flatten()
        .filter(|f| f["policy"] != "pass")
        .filter_map(|f| f["id"].as_str().map(str::to_owned))
        .collect();
    let tests = crate::tests::outcomes(&stdout, &stand_ins);
    let finished = crate::tests::finished(&stdout, &stderr);
    // Errors inside a facade are the projection failing to build, not bypasses.
    let (facade_errors, blocked): (Vec<Blocked>, Vec<Blocked>) = parse_blocked(&stderr, root)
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
        finished,
        tests,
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

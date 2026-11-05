//! `impact:tests`, what an agent calls before a commit (`docs/design/cross-repo-testing.md`): from a
//! change in one repository to the Stitch Endpoints it reaches, the tests of each, and those tests
//! run with the other repositories stubbed.
//!
//! It keeps apart what can each be true on its own: a test that **ran**, one that **stopped at a
//! stub** and so says nothing past it, one that **exists on the far side** and wasn't run, and an
//! Endpoint with **no test found**. A crossing with no Stitch or Endpoint isn't any of these: it's
//! an error in the ACF. It lives here beside `code_facts`, and `pw-run` is here too.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use pw_host::{
    text, Args, Context, Effects, Failure, FunctionDecl, Param, ParamType, Plugin, PluginInfo,
    Registrar, HOST_API,
};
use pw_impact::select::{Direction, EndpointReach, Selection, TestRef};
use pw_isolate::code::{EndpointBaseline, EndpointFinding, Membership};
use pw_run::tests::TestOutcome;
use pw_store::workspace::{split_qualified, Workspace};
use serde::Serialize;
use serde_json::{json, Value};

/// Tests run per crate: their names go on a command line, which has a limit of its own.
const MAX_TESTS_PER_CRATE: usize = 200;

/// The repository a change is in.
struct Repository {
    id: String,
    path: PathBuf,
    /// How its files are qualified: empty for the root the ACF's bare paths mean.
    prefix: String,
}

impl Repository {
    fn of(&self, file: &str, home: &str) -> bool {
        split_qualified(file).0.unwrap_or(home) == self.id
    }
}

/// The root named, else the one holding the caller's folder (the most specific), else the home.
fn repository(ctx: &Context, asked: Option<&str>, home: &str) -> Result<Repository, String> {
    let ws = ctx.workspace;
    let root = match asked {
        Some(id) => ws.root(id).filter(|r| ws.primary().any(|p| p.id == r.id)),
        None => {
            let here = ctx.cwd.canonicalize().unwrap_or(ctx.cwd.to_path_buf());
            ws.primary()
                .filter(|r| here.starts_with(r.path.canonicalize().unwrap_or(r.path.clone())))
                .max_by_key(|r| r.path.as_os_str().len())
                .or_else(|| ws.root(home))
        }
    }
    .ok_or_else(|| {
        Failure::new(
            "argument.invalid",
            format!("`{}` is no primary root", asked.unwrap_or(home)),
        )
        .allowed(ws.primary().map(|r| r.id.clone()).collect())
        .text()
    })?;
    Ok(Repository {
        id: root.id.clone(),
        path: root.path.clone(),
        prefix: if root.id == home {
            String::new()
        } else {
            format!("{}:", root.id)
        },
    })
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let o = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !o.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&o.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// A repository's change as lines of its files, with what a line diff can't place.
struct Change {
    lines: Vec<(String, Vec<(u32, u32)>)>,
    limits: Vec<String>,
}

fn change(repo: &Repository, rev: &str) -> Result<Change, String> {
    let diff = git(&repo.path, &["diff", "-U0", rev, "--"])?;
    let mut lines: Vec<_> = pw_impact::parse_diff(&diff)
        .into_iter()
        .map(|(f, r)| (format!("{}{f}", repo.prefix), r))
        .collect();
    let mut limits = Vec::new();
    let listed = |args: &[&str]| -> Result<Vec<String>, String> {
        Ok(git(&repo.path, args)?
            .lines()
            .map(|l| format!("{}{l}", repo.prefix))
            .collect())
    };
    for f in listed(&["diff", "--name-only", "--diff-filter=D", rev, "--"])? {
        limits.push(format!(
            "`{f}` was deleted: what called into it isn't traced"
        ));
    }
    // A new file isn't in a diff until it's added, and it's all change.
    for f in git(&repo.path, &["ls-files", "--others", "--exclude-standard"])?.lines() {
        let count = std::fs::read(repo.path.join(f))
            .map_or(0, |b| b.iter().filter(|c| **c == b'\n').count() as u32);
        lines.push((format!("{}{f}", repo.prefix), vec![(1, count.max(1))]));
    }
    Ok(Change { lines, limits })
}

/// The Endpoint's tests and how each went.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TestRow {
    test: String,
    repository: String,
    /// `passed`, `failed`, `stub`, `blocked`, `not-run` or `far-side`.
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    stopped_at: Option<String>,
    /// `stubbed`: the other repositories were stubbed for it. `real`: they were linked.
    #[serde(skip_serializing_if = "Option::is_none")]
    isolation: Option<&'static str>,
    /// Found by name, not by a resolved call: a likely cover, not a proved one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    by_name: bool,
}

/// One crate's tests, once.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CrateRun {
    #[serde(rename = "crate")]
    krate: String,
    system: String,
    selected: usize,
    built: bool,
    /// How many tests ran with the far side stubbed; the rest ran with it real.
    isolated: usize,
    /// The directions stubbed for them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    stubbed: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    detail: String,
    #[serde(skip)]
    outcomes: BTreeMap<String, TestOutcome>,
    /// The tests in `outcomes` that ran isolated.
    #[serde(skip)]
    stubbed_tests: BTreeSet<String>,
}

/// Directions out of an island that lead to another repository. Packages outside the Work Space
/// stay real.
fn far_side<'a>(
    plan: &'a pw_isolate::Plan,
    m: &Membership,
    repository_of: &BTreeMap<String, String>,
    repo: &str,
) -> Vec<&'a pw_isolate::Crossing> {
    plan.islands
        .iter()
        .flat_map(|i| &i.outbound)
        .filter(|c| !m.external_systems.contains(&c.provider))
        .filter(|c| repository_of.get(&c.provider).is_some_and(|r| r != repo))
        .collect()
}

/// The repository each System's code is in, from where its first file is. A System with no file
/// has none, so it's never taken for the far side.
fn repositories(m: &Membership, home: &str) -> BTreeMap<String, String> {
    m.files
        .iter()
        .filter_map(|(system, files)| {
            let root = split_qualified(files.first()?).0.unwrap_or(home);
            Some((system.clone(), root.to_owned()))
        })
        .collect()
}

/// A run of one crate's selected tests: stubbed when it has a far side, else as it is.
struct Runner<'a> {
    ctx: &'a Context<'a>,
    acf_path: &'a Path,
    acf: &'a pw_core::acf::ConceptFile,
    repo: &'a Repository,
    membership: &'a Membership,
    repository_of: &'a BTreeMap<String, String>,
    /// Loaded when a crate first needs stubbing: it reads the code again.
    isolation: Option<pw_run::Context>,
}

impl Runner<'_> {
    fn options(&self) -> pw_run::Options {
        let home = self.ctx.workspace.code_root(self.acf_path);
        let root = home.map_or(self.repo.path.as_path(), |r| r.path.as_path());
        pw_run::Options::new(root, self.acf_path, self.ctx.plugin_dirs.to_vec())
    }

    /// This repository's files, root-relative, and the manifests of `providers`' crates.
    fn pack_files(&self, providers: &BTreeSet<&str>) -> Result<Vec<String>, String> {
        let ws = self.ctx.workspace;
        let mut files: Vec<String> =
            git(&self.repo.path, &["ls-files", "-co", "--exclude-standard"])?
                .lines()
                .map(str::to_owned)
                .collect();
        for k in self
            .membership
            .crates
            .iter()
            .filter(|k| providers.contains(k.owner.as_str()))
        {
            let (root, dir) = split_qualified(&k.dir);
            let root = root
                .and_then(|id| ws.root(id))
                .map_or_else(|| self.options().root, |r| r.path.clone());
            files.push(
                pw_run::plain(&root.join(dir).join("Cargo.toml"))
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
        Ok(files)
    }

    fn run(
        &mut self,
        krate: &pw_isolate::code::Crate,
        selected: &Selected,
        limits: &mut Vec<String>,
    ) -> Result<CrateRun, String> {
        let names = selected.names.as_slice();
        let m = self.membership;
        let opts = self.options();
        let (_, dir) = split_qualified(&krate.dir);
        let reg = &self.ctx.plugins.registry;
        let plan = pw_isolate::plan(
            self.acf,
            reg,
            std::slice::from_ref(&krate.owner),
            pw_isolate::Mode::Together,
        );
        let far = far_side(&plan, m, self.repository_of, &self.repo.id);
        let stubs: BTreeMap<String, String> =
            far.iter().map(|c| (c.key(), "stub".to_owned())).collect();
        let sole = m.crates.iter().filter(|c| c.owner == krate.owner).count() == 1;
        let mut run = CrateRun {
            krate: krate.name.clone(),
            system: krate.owner.clone(),
            selected: names.len(),
            built: false,
            isolated: 0,
            stubbed: vec![],
            detail: String::new(),
            outcomes: BTreeMap::new(),
            stubbed_tests: BTreeSet::new(),
        };
        if !stubs.is_empty() && !sole {
            limits.push(format!(
                "`{}` ran with the far side real: E1 isolates a System that owns exactly one crate, and {} owns more",
                krate.name, krate.owner
            ));
        }
        if !stubs.is_empty() && sole {
            if self.isolation.is_none() {
                self.isolation = Some(pw_run::Context::load(&opts, self.ctx.workspace)?);
            }
            // The rest of this repository stays real: only other repositories are the far side.
            let inside: BTreeSet<String> = self
                .repository_of
                .iter()
                .filter(|(_, r)| **r == self.repo.id)
                .map(|(s, _)| s.clone())
                .collect();
            let providers = far.iter().map(|c| c.provider.as_str()).collect();
            let files = self.pack_files(&providers)?;
            let request = pw_run::island::Request {
                system: &krate.owner,
                policies: &stubs,
                default: "pass",
                inside: &inside,
                only: names,
                root: Some(&self.repo.path),
            };
            let isolated = pw_run::island::run_tests(
                &opts,
                self.isolation.as_ref().ok_or("no isolation context")?,
                &files,
                &request,
            );
            match isolated {
                Ok(r) if r.built => {
                    limits.extend(
                        r.unsupported
                            .iter()
                            .map(|u| format!("`{}`, isolated: {u}", krate.name)),
                    );
                    run.stubbed = stubs.keys().cloned().collect();
                    run.built = true;
                    run.stubbed_tests = r.tests.iter().map(|t| t.name.clone()).collect();
                    run.isolated = r.tests.len();
                    run.outcomes = r.tests.into_iter().map(|t| (t.name.clone(), t)).collect();
                    // E1 builds a library's unit tests: the others can only run real.
                    let left: Vec<String> = names
                        .iter()
                        .filter(|n| !run.outcomes.contains_key(*n))
                        .cloned()
                        .collect();
                    let others: Vec<String> = selected
                        .targets
                        .iter()
                        .filter(|t| *t != "--lib")
                        .cloned()
                        .collect();
                    if !left.is_empty() && !others.is_empty() {
                        limits.push(format!(
                            "`{}`: tests outside its library ran with the far side real: E1 builds unit tests only",
                            krate.name
                        ));
                        let real =
                            pw_run::tests::run_named(&opts, &self.repo.path, dir, &others, &left)?;
                        run.built = real.built;
                        run.detail = real.detail;
                        run.outcomes
                            .extend(real.tests.into_iter().map(|t| (t.name.clone(), t)));
                    }
                    return Ok(run);
                }
                Ok(r) => limits.push(format!(
                    "`{}` ran with the far side real: it didn't build isolated: {}",
                    krate.name,
                    r.blocked
                        .iter()
                        .map(|b| b.message.clone())
                        .chain(r.unsupported.iter().cloned())
                        .take(5)
                        .collect::<Vec<_>>()
                        .join("; ")
                )),
                Err(e) => limits.push(format!("`{}` ran with the far side real: {e}", krate.name)),
            }
        }
        let plain =
            pw_run::tests::run_named(&opts, &self.repo.path, dir, &selected.targets, names)?;
        run.built = plain.built;
        run.detail = plain.detail;
        run.outcomes = plain
            .tests
            .into_iter()
            .map(|t| (t.name.clone(), t))
            .collect();
        Ok(run)
    }
}

/// The crate a file is in: the longest folder holding it.
fn crate_of<'a>(m: &'a Membership, file: &str) -> Option<&'a pw_isolate::code::Crate> {
    m.crates
        .iter()
        .filter(|c| {
            file.strip_prefix(c.dir.as_str())
                .is_some_and(|r| r.starts_with('/'))
        })
        .max_by_key(|c| c.dir.len())
}

/// One crate's tests to run, and the test targets that hold them.
struct Selected {
    names: Vec<String>,
    targets: Vec<String>,
}

/// The build target of a test's qualified path, by the crate name its first segment is. A target
/// the facts don't name falls back on all of them, so it's slower and never smaller.
fn selector(units: &[pw_index::Unit], package: &str, path: &str) -> Vec<String> {
    let first = path.split("::").next().unwrap_or_default();
    units
        .iter()
        .filter(|u| u.package == package)
        .flat_map(|u| &u.targets)
        .find(|t| t.krate == first)
        .and_then(|t| pw_run::tests::selector(&t.kind, &t.name))
        .unwrap_or_else(|| vec!["--tests".to_owned()])
}

/// What to run: the tests in this repository, per crate, with what a bound left out.
fn plan_tests<'a>(
    selection: &'a Selection,
    units: &[pw_index::Unit],
    m: &'a Membership,
    repo: &Repository,
    home: &str,
    limits: &mut Vec<String>,
) -> BTreeMap<String, (&'a pw_isolate::code::Crate, Selected)> {
    let mut wanted: BTreeMap<String, (&pw_isolate::code::Crate, BTreeSet<&TestRef>)> =
        BTreeMap::new();
    let tests: BTreeSet<&TestRef> = selection.endpoints.iter().flat_map(|e| &e.tests).collect();
    for t in tests.into_iter().filter(|t| repo.of(&t.file, home)) {
        match crate_of(m, &t.file) {
            Some(c) => {
                wanted
                    .entry(c.name.clone())
                    .or_insert_with(|| (c, BTreeSet::new()))
                    .1
                    .insert(t);
            }
            None => limits.push(format!(
                "`{}` isn't in a crate a System owns, so it wasn't run",
                t.path
            )),
        }
    }
    wanted
        .into_iter()
        .map(|(name, (c, names))| {
            if names.len() > MAX_TESTS_PER_CRATE {
                limits.push(format!(
                    "`{name}`: {} tests selected, the first {MAX_TESTS_PER_CRATE} ran",
                    names.len()
                ));
            }
            let kept: Vec<&TestRef> = names.into_iter().take(MAX_TESTS_PER_CRATE).collect();
            let targets: BTreeSet<Vec<String>> = kept
                .iter()
                .map(|t| selector(units, &c.name, &t.path))
                .collect();
            let unique: BTreeSet<&String> = kept.iter().map(|t| &t.name).collect();
            let selected = Selected {
                names: unique.into_iter().cloned().collect(),
                targets: targets.into_iter().flatten().collect(),
            };
            (name, (c, selected))
        })
        .collect()
}

/// How one reached Endpoint stands, once its tests are read.
fn assess(
    e: &EndpointReach,
    repo: &Repository,
    home: &str,
    m: &Membership,
    runs: &BTreeMap<String, CrateRun>,
) -> (Value, Option<Value>) {
    let rows: Vec<TestRow> = e
        .tests
        .iter()
        .map(|t| {
            let repository = split_qualified(&t.file).0.unwrap_or(home).to_owned();
            if !repo.of(&t.file, home) {
                return TestRow {
                    test: t.path.clone(),
                    repository,
                    status: "far-side".into(),
                    stopped_at: None,
                    isolation: None,
                    by_name: t.by_name,
                };
            }
            let run = crate_of(m, &t.file).and_then(|c| runs.get(&c.name));
            let outcome = run.and_then(|r| r.outcomes.get(&t.name));
            TestRow {
                test: t.path.clone(),
                repository,
                status: outcome.map_or_else(|| "not-run".to_owned(), |o| o.status.clone()),
                stopped_at: outcome.and_then(|o| o.stopped_at.clone()),
                isolation: run.filter(|_| outcome.is_some()).map(|r| {
                    if r.stubbed_tests.contains(&t.name) {
                        "stubbed"
                    } else {
                        "real"
                    }
                }),
                by_name: t.by_name,
            }
        })
        .collect();
    let exercised = rows
        .iter()
        .any(|t| matches!(t.status.as_str(), "passed" | "stub"));
    let far = rows.iter().any(|t| t.status == "far-side");
    let why = (!exercised).then(|| {
        if rows.iter().any(|t| t.status == "failed") {
            "every test that reached it failed"
        } else if rows.iter().any(|t| t.status == "not-run") {
            "its tests here didn't run"
        } else if far {
            "its only tests are on the far side, which this repository doesn't run"
        } else if e.dynamic {
            "no test found, but it's called through a receiver or trait, which the walk can't follow"
        } else {
            "no test reaches it"
        }
    });
    let row = json!({
        "stitch": e.stitch,
        "endpoint": e.endpoint,
        "symbol": e.symbol,
        "direction": e.direction,
        "consumer": e.consumer,
        "provider": e.provider,
        "tests": rows,
    });
    let gap = why.map(
        |why| json!({ "stitch": e.stitch, "endpoint": e.endpoint, "symbol": e.symbol, "why": why }),
    );
    (row, gap)
}

fn baselined(acf_path: &Path) -> BTreeSet<EndpointFinding> {
    std::fs::read(pw_isolate::code::baseline_path(acf_path))
        .ok()
        .and_then(|b| serde_json::from_slice::<EndpointBaseline>(&b).ok())
        .map(|b| b.findings.into_iter().collect())
        .unwrap_or_default()
}

fn crossing_row(c: &pw_impact::select::Missing, accepted: &BTreeSet<EndpointFinding>) -> Value {
    let finding = EndpointFinding {
        consumer: c.consumer.clone(),
        caller: c.from.clone(),
        provider: c.provider.clone(),
        target: c.to.clone(),
        kind: c.kind.clone(),
    };
    json!({ "crossing": c, "baselined": accepted.contains(&finding) })
}

fn tests(ctx: &Context, a: &Args) -> Result<Value, String> {
    let ws: &Workspace = ctx.workspace;
    let acf_path = ws.acf.clone().ok_or_else(|| {
        Failure::new("workspace.no-acf", "this Work Space names no ACF")
            .recovery("Stitches are in the ACF: there's nothing to select from")
            .text()
    })?;
    let acf = ctx.acf(&acf_path.to_string_lossy())?;
    let reg = &ctx.plugins.registry;
    let home = ws
        .code_root(&acf_path)
        .ok_or("the Work Space has no primary root")?
        .id
        .clone();
    let repo = repository(ctx, text(a, "root"), &home)?;
    let rev = text(a, "diff").unwrap_or("HEAD");
    let execute = a.get("run").and_then(Value::as_bool).unwrap_or(true);

    let (m, facts, _, _) = crate::code_facts_in(ws, &acf, &acf_path, reg, false)?;
    let facts = facts.ok_or_else(|| {
        Failure::new(
            "tool.unavailable",
            "no code facts: selecting tests needs the language pack",
        )
        .recovery("build a language plugin's program and allow it with `patchwork plugins allow <plugin>`")
        .text()
    })?;
    let Change { lines, mut limits } = change(&repo, rev)?;
    let items = pw_impact::items_for_lines(&facts, &lines);
    let holding: BTreeSet<&str> = facts.entities.iter().map(|e| e.file.as_str()).collect();
    for (file, _) in lines.iter().filter(|(f, _)| !holding.contains(f.as_str())) {
        limits.push(format!(
            "`{file}` changed, but no item of the code facts is in it: what it affects isn't traced"
        ));
    }
    let contracts = acf_path
        .parent()
        .unwrap_or(Path::new("."))
        .join("contracts");
    let input = pw_impact::Input {
        acf: &acf,
        membership: &m,
        facts: &facts,
        contracts_dir: Some(&contracts),
    };
    let selection =
        pw_impact::select::select(&input, &items, pw_impact::MAX_DEPTH, pw_impact::MAX_ITEMS);
    if selection.truncated {
        limits.push(format!(
            "a walk was cut at depth {} or {} items: more may be reached",
            pw_impact::MAX_DEPTH,
            pw_impact::MAX_ITEMS
        ));
    }
    let impact = pw_impact::report(
        &input,
        &format!("diff {rev}"),
        &items,
        pw_impact::MAX_DEPTH,
        pw_impact::MAX_ITEMS,
    );

    let repository_of = repositories(&m, &home);
    let planned = plan_tests(&selection, &facts.units, &m, &repo, &home, &mut limits);
    let mut runs: BTreeMap<String, CrateRun> = BTreeMap::new();
    if execute {
        let mut runner = Runner {
            ctx,
            acf_path: &acf_path,
            acf: &acf,
            repo: &repo,
            membership: &m,
            repository_of: &repository_of,
            isolation: None,
        };
        for (name, (krate, selected)) in &planned {
            let run = runner.run(krate, selected, &mut limits)?;
            let missing: Vec<&String> = selected
                .names
                .iter()
                .filter(|n| run.built && !run.outcomes.contains_key(*n))
                .collect();
            if !missing.is_empty() {
                limits.push(format!(
                    "`{name}`: {} selected test(s) never ran ({}): ignored, or outside what this run builds",
                    missing.len(),
                    missing
                        .iter()
                        .take(5)
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            runs.insert(name.clone(), run);
        }
    } else {
        limits.push("`run` is false: nothing was executed".to_owned());
    }

    let mut reached = Vec::new();
    let mut uncovered = Vec::new();
    for e in &selection.endpoints {
        let (row, gap) = assess(e, &repo, &home, &m, &runs);
        reached.push(row);
        uncovered.extend(gap);
    }
    let accepted = baselined(&acf_path);
    let missing: Vec<Value> = selection
        .missing
        .iter()
        .map(|c| crossing_row(c, &accepted))
        .collect();
    let failed: Vec<Value> = runs
        .values()
        .flat_map(|r| {
            r.outcomes
                .values()
                .filter(|o| o.status == "failed")
                .map(|o| json!({ "crate": r.krate, "test": o.name, "detail": o.detail }))
        })
        .collect();
    let unbuilt: Vec<&str> = runs
        .values()
        .filter(|r| !r.built)
        .map(|r| r.krate.as_str())
        .collect();
    let verdict = if !missing.is_empty() || !failed.is_empty() || !unbuilt.is_empty() {
        "failed"
    } else if !execute {
        "selected"
    } else if !uncovered.is_empty() || !limits.is_empty() {
        "incomplete"
    } else {
        "passed"
    };
    let inbound = selection
        .endpoints
        .iter()
        .filter(|e| e.direction == Direction::Inbound)
        .count();
    let stitches: BTreeSet<&str> = selection
        .endpoints
        .iter()
        .map(|e| e.stitch.as_str())
        .collect();
    let summary = format!(
        "{verdict}: {} item(s) changed in `{}` reach {} Endpoint(s) ({inbound} inbound) on {} Stitch(es); {} failed, {} Endpoint(s) not covered here, {} crossing(s) missing from the ACF",
        items.len(),
        repo.id,
        selection.endpoints.len(),
        stitches.len(),
        failed.len() + unbuilt.len(),
        uncovered.len(),
        missing.len(),
    );
    let report = json!({
        "verdict": verdict,
        "summary": summary,
        "repository": repo.id,
        "diff": rev,
        "changed": items,
        "reached": reached,
        "ran": runs.values().collect::<Vec<_>>(),
        "failed": failed,
        "didNotBuild": unbuilt,
        "uncovered": uncovered,
        "missing": missing,
        "limits": limits,
        "unknowns": impact.unknowns,
        "read": "a test with status `stub` stopped at the far side: it shows the Endpoint is reached, not what comes after. `far-side` tests weren't run. `byName` means the test's reference spells the item but isn't resolved: a likely cover, not a proved one. E1 stubs free functions only: methods and whatever a test reaches through a re-exported type stay real, and `limits` names them. `limits` are this run's; `unknowns` hold for every impact report",
    });
    if verdict == "failed" || verdict == "incomplete" {
        return Err(Failure::new("impact.tests", summary)
            .recovery(if missing.is_empty() {
                "fix what failed, or add a test for each entry in `uncovered`; `limits` says what this run couldn't see"
            } else {
                "declare each `missing` crossing in the Work Space ACF: every crossing needs a Stitch and an Endpoint"
            })
            .result(report)
            .text());
    }
    Ok(report)
}

pub struct SelectionPlugin;

impl Plugin for SelectionPlugin {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            id: "impact".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            api: HOST_API,
        }
    }

    fn load(&self, r: &mut Registrar) -> Result<(), String> {
        r.function(
            FunctionDecl {
                name: "impact:tests".to_owned(),
                version: 1,
                description: "Call before a commit. From a change in one repository: the Stitch Endpoints it reaches, the tests of each, run with the other repositories stubbed, and what it couldn't cover. `passed` means every reached Endpoint was exercised here and nothing was out of its sight. Anything else fails, with the report in `result`; a crossing with no Stitch or Endpoint is an error in the ACF. It blocks until the tests finish, and building them can take minutes.".to_owned(),
                params: vec![
                    Param::optional("diff", ParamType::Text, "The revision to diff against. Default: HEAD, the uncommitted change."),
                    Param::optional("root", ParamType::Text, "The repository. Default: the one holding the caller's folder."),
                    Param::optional("run", ParamType::Bool, "False names the tests and runs nothing. Default: true."),
                ],
                returns: "{ verdict, summary, repository, diff, changed, reached, ran, failed, didNotBuild, uncovered, missing, limits, unknowns, read }".to_owned(),
                effects: Effects::Execute,
                actions: vec![],
                shares: None,
                handle: None,
                highlights: vec![],
                output: None,
            },
            Box::new(tests),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pw_impact::select::Direction;

    fn repo(id: &str, prefix: &str) -> Repository {
        Repository {
            id: id.into(),
            path: PathBuf::from("."),
            prefix: prefix.into(),
        }
    }

    fn membership(crates: &[(&str, &str, &str)]) -> Membership {
        Membership {
            crates: crates
                .iter()
                .map(|(name, dir, owner)| pw_isolate::code::Crate {
                    name: (*name).into(),
                    dir: (*dir).into(),
                    owner: (*owner).into(),
                })
                .collect(),
            ..Membership::default()
        }
    }

    fn endpoint(tests: &[(&str, &str)], dynamic: bool) -> EndpointReach {
        EndpointReach {
            stitch: "stitch.a.b".into(),
            endpoint: "ep.b.write".into(),
            symbol: "b::write".into(),
            consumer: "sys.a".into(),
            provider: "sys.b".into(),
            direction: Direction::Inbound,
            tests: tests
                .iter()
                .map(|(path, file)| TestRef {
                    path: (*path).into(),
                    name: path.split_once("::").unwrap().1.into(),
                    file: (*file).into(),
                    system: None,
                    by_name: false,
                })
                .collect(),
            dynamic,
        }
    }

    fn ran(krate: &str, outcomes: &[(&str, &str)]) -> BTreeMap<String, CrateRun> {
        let run = CrateRun {
            krate: krate.into(),
            system: "sys.b".into(),
            selected: outcomes.len(),
            built: true,
            isolated: 0,
            stubbed: vec![],
            detail: String::new(),
            stubbed_tests: BTreeSet::new(),
            outcomes: outcomes
                .iter()
                .map(|(n, s)| {
                    (
                        (*n).to_owned(),
                        TestOutcome {
                            name: (*n).into(),
                            status: (*s).into(),
                            stopped_at: None,
                            detail: String::new(),
                        },
                    )
                })
                .collect(),
        };
        BTreeMap::from([(krate.to_owned(), run)])
    }

    #[test]
    fn an_endpoint_with_a_passing_test_here_is_covered() {
        let m = membership(&[("b", "crates/b", "sys.b")]);
        let e = endpoint(&[("b::tests::t", "crates/b/src/lib.rs")], false);
        let (row, gap) = assess(
            &e,
            &repo("app", ""),
            "app",
            &m,
            &ran("b", &[("tests::t", "passed")]),
        );
        assert_eq!(row["tests"][0]["status"], "passed");
        assert_eq!(row["tests"][0]["isolation"], "real");
        assert!(gap.is_none());
    }

    #[test]
    fn a_test_stopped_at_a_stub_covers_it_and_says_so() {
        let m = membership(&[("b", "crates/b", "sys.b")]);
        let e = endpoint(&[("b::tests::t", "crates/b/src/lib.rs")], false);
        let (row, gap) = assess(
            &e,
            &repo("app", ""),
            "app",
            &m,
            &ran("b", &[("tests::t", "stub")]),
        );
        assert_eq!(row["tests"][0]["status"], "stub");
        assert!(gap.is_none());
    }

    #[test]
    fn a_test_only_on_the_far_side_is_not_covered_here() {
        let m = membership(&[("p", "plug:native", "sys.p")]);
        let e = endpoint(&[("p::tests::t", "plug:native/src/lib.rs")], false);
        let (row, gap) = assess(&e, &repo("app", ""), "app", &m, &BTreeMap::new());
        assert_eq!(row["tests"][0]["status"], "far-side");
        assert_eq!(row["tests"][0]["repository"], "plug");
        assert!(gap.unwrap()["why"].as_str().unwrap().contains("far side"));
    }

    #[test]
    fn no_test_on_a_method_says_the_walk_cannot_tell() {
        let m = membership(&[]);
        let (_, gap) = assess(
            &endpoint(&[], true),
            &repo("app", ""),
            "app",
            &m,
            &BTreeMap::new(),
        );
        assert!(gap.unwrap()["why"]
            .as_str()
            .unwrap()
            .contains("can't follow"));
        let (_, gap) = assess(
            &endpoint(&[], false),
            &repo("app", ""),
            "app",
            &m,
            &BTreeMap::new(),
        );
        assert_eq!(gap.unwrap()["why"], "no test reaches it");
    }

    #[test]
    fn a_selected_test_that_never_ran_is_not_covered() {
        let m = membership(&[("b", "crates/b", "sys.b")]);
        let e = endpoint(&[("b::tests::t", "crates/b/src/lib.rs")], false);
        let (row, gap) = assess(&e, &repo("app", ""), "app", &m, &ran("b", &[]));
        assert_eq!(row["tests"][0]["status"], "not-run");
        assert_eq!(gap.unwrap()["why"], "its tests here didn't run");
    }

    #[test]
    fn a_test_runs_in_the_target_its_path_names() {
        let target = |kind: &str, name: &str, krate: &str| pw_index::UnitTarget {
            kind: vec![kind.to_owned()],
            name: name.into(),
            krate: krate.into(),
            src: String::new(),
        };
        let units = [pw_index::Unit {
            package: "pw-plugin-acf".into(),
            version: String::new(),
            manifest: String::new(),
            dir: String::new(),
            workspace: String::new(),
            targets: vec![
                target("lib", "pw-plugin-acf", "acf_native"),
                target("test", "scripts", "scripts"),
                target("bin", "tool", "tool"),
            ],
            deps: vec![],
        }];
        let at = |path| selector(&units, "pw-plugin-acf", path);
        assert_eq!(at("acf_native::graph::tests::t"), ["--lib"]);
        assert_eq!(at("scripts::t"), ["--test", "scripts"]);
        assert_eq!(at("tool::tests::t"), ["--bin", "tool"]);
        assert_eq!(at("unknown::t"), ["--tests"], "never a smaller run");
    }

    #[test]
    fn a_file_belongs_to_the_most_specific_crate() {
        let m = membership(&[
            ("a", "crates/a", "sys.a"),
            ("n", "crates/a/nested", "sys.n"),
        ]);
        assert_eq!(
            crate_of(&m, "crates/a/nested/src/lib.rs").unwrap().name,
            "n"
        );
        assert_eq!(crate_of(&m, "crates/a/src/lib.rs").unwrap().name, "a");
        assert!(crate_of(&m, "crates/ab/src/lib.rs").is_none());
    }
}

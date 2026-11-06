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
        .allowed(ws.primary().map(|r| r.id.to_owned()).collect())
        .text()
    })?;
    Ok(Repository {
        id: root.id.to_owned(),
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
            .map_or(0, |b| String::from_utf8_lossy(&b).lines().count() as u32);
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
    /// This run shows it reached the Endpoint.
    exercised: bool,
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
    /// Every test binary it started reported a result: one that died leaves passes behind it.
    finished: bool,
    /// How many tests ran with the far side stubbed; the rest ran with it real.
    isolated: usize,
    /// The directions stubbed for them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    stubbed: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    detail: String,
    /// By qualified path: two targets can each hold a test of the same name.
    #[serde(skip)]
    outcomes: BTreeMap<String, TestOutcome>,
    /// The tests in `outcomes` that ran isolated.
    #[serde(skip)]
    stubbed_tests: BTreeSet<String>,
}

impl CrateRun {
    /// One target's results, under the crate name its tests' paths start with.
    fn record(&mut self, target: &str, tests: Vec<TestOutcome>) -> BTreeSet<String> {
        let mut paths = BTreeSet::new();
        for t in tests {
            let path = format!("{target}::{}", t.name);
            paths.insert(path.clone());
            self.outcomes.insert(path, t);
        }
        paths
    }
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

/// The repository each System's code is in, from where its first file is, or an item it owns when
/// it owns no whole file. A System with neither has no code, so it has no far side to be.
fn repositories(m: &Membership, facts: &pw_index::Facts, home: &str) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = m
        .files
        .iter()
        .filter_map(|(system, files)| {
            let root = split_qualified(files.first()?).0.unwrap_or(home);
            Some((system.clone(), root.to_owned()))
        })
        .collect();
    for e in &facts.entities {
        if let Some(system) = m.entity_owner.get(&e.path) {
            let root = split_qualified(&e.file).0.unwrap_or(home);
            out.entry(system.clone()).or_insert_with(|| root.to_owned());
        }
    }
    out
}

/// A run of one crate's selected tests: stubbed when it has a far side, else as it is.
struct Runner<'a> {
    ctx: &'a Context<'a>,
    acf_path: &'a Path,
    acf: &'a pw_core::document::PwDocument,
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
            selected: selected.targets.values().map(|t| t.names.len()).sum(),
            built: true,
            finished: true,
            isolated: 0,
            stubbed: vec![],
            detail: String::new(),
            outcomes: BTreeMap::new(),
            stubbed_tests: BTreeSet::new(),
        };
        let mut left: Vec<(&String, &Target)> = selected.targets.iter().collect();
        if !stubs.is_empty() && !sole {
            limits.push(format!(
                "`{}` ran with the far side real: E1 isolates a System that owns exactly one crate, and {} owns more",
                krate.name, krate.owner
            ));
        }
        let library = left
            .iter()
            .position(|(_, t)| t.selector == ["--lib"])
            .filter(|_| !stubs.is_empty() && sole);
        if let Some(at) = library {
            if self.isolation.is_none() {
                self.isolation = Some(pw_run::Context::load(&opts, self.ctx.workspace)?);
            }
            let (name, target) = left[at];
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
                only: &target.names,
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
                    run.finished &= r.finished;
                    run.isolated = r.tests.len();
                    run.stubbed_tests = run.record(name, r.tests);
                    left.remove(at);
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
        if !stubs.is_empty() && !left.is_empty() && library.is_some() && run.isolated > 0 {
            limits.push(format!(
                "`{}`: tests outside its library ran with the far side real: E1 builds unit tests only",
                krate.name
            ));
        } else if !stubs.is_empty() && sole && library.is_none() {
            limits.push(format!(
                "`{}` ran with the far side real: E1 builds unit tests only, and none were selected",
                krate.name
            ));
        }
        for (name, target) in left {
            let real = pw_run::tests::run_named(
                &opts,
                &self.repo.path,
                dir,
                &target.selector,
                &target.names,
            )?;
            run.built &= real.built;
            run.finished &= real.finished;
            if !real.detail.is_empty() {
                run.detail = real.detail;
            }
            run.record(name, real.tests);
        }
        Ok(run)
    }
}

/// The crate a file is in: the longest folder holding it.
fn crate_of<'a>(m: &'a Membership, file: &str) -> Option<&'a pw_isolate::code::Crate> {
    let (root, path) = split_qualified(file);
    m.crates
        .iter()
        .filter(|c| {
            let (krate_root, dir) = split_qualified(&c.dir);
            krate_root == root
                && (dir.is_empty() || path.strip_prefix(dir).is_some_and(|r| r.starts_with('/')))
        })
        .max_by_key(|c| c.dir.len())
}

/// One build target's tests, and how to select it.
struct Target {
    selector: Vec<String>,
    names: Vec<String>,
}

/// One crate's tests to run, by the crate name their paths start with. Each target runs on its
/// own, so a test's result can't be taken for another's of the same name.
struct Selected {
    targets: BTreeMap<String, Target>,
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
            let mut targets: BTreeMap<String, Target> = BTreeMap::new();
            for t in names.into_iter().take(MAX_TESTS_PER_CRATE) {
                let first = t.path.split("::").next().unwrap_or_default();
                let target = targets.entry(first.to_owned()).or_insert_with(|| Target {
                    selector: selector(units, &c.name, &t.path),
                    names: vec![],
                });
                if !target.names.contains(&t.name) {
                    target.names.push(t.name.clone());
                }
            }
            (name, (c, Selected { targets }))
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
    let key = pw_isolate::item_key(&e.stitch, &e.consumer, &e.endpoint);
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
                    exercised: false,
                };
            }
            let run = crate_of(m, &t.file).and_then(|c| runs.get(&c.name));
            let outcome = run.and_then(|r| r.outcomes.get(&t.path));
            let stubbed = run.is_some_and(|r| r.stubbed_tests.contains(&t.path));
            // Under a stub of this direction, passing means it never got there.
            let stubs_it = stubbed
                && run.is_some_and(|r| {
                    r.stubbed
                        .contains(&pw_isolate::direction_key(&e.stitch, &e.consumer))
                });
            let exercised = !t.by_name
                && outcome.is_some_and(|o| match o.status.as_str() {
                    "passed" => !stubs_it,
                    "stub" => o.stopped_at.as_deref() == Some(&*key),
                    _ => false,
                });
            TestRow {
                test: t.path.clone(),
                repository,
                status: outcome.map_or_else(|| "not-run".to_owned(), |o| o.status.clone()),
                stopped_at: outcome.and_then(|o| o.stopped_at.clone()),
                isolation: outcome.map(|_| if stubbed { "stubbed" } else { "real" }),
                by_name: t.by_name,
                exercised,
            }
        })
        .collect();
    let exercised = rows.iter().any(|t| t.exercised);
    let far = rows.iter().any(|t| t.status == "far-side");
    let ran = |status: &str| rows.iter().any(|t| t.status == status);
    let why = (!exercised).then(|| {
        if ran("failed") {
            "every test that reached it failed"
        } else if ran("passed") && rows.iter().all(|t| t.by_name || t.status != "passed") {
            "only a test found by name passed: a likely cover, not a proved one"
        } else if ran("passed") || ran("stub") {
            "its tests ran but none reached it: they passed before it or stopped at another stub"
        } else if ran("not-run") {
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

/// Changed lines with text on them that no item spans: a blank line affects nothing, and a module's
/// imports can.
fn unplaced(
    repo: &Repository,
    facts: &pw_index::Facts,
    file: &str,
    ranges: &[(u32, u32)],
) -> Vec<u32> {
    let path = repo
        .path
        .join(file.strip_prefix(&repo.prefix).unwrap_or(file));
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    ranges
        .iter()
        .flat_map(|&(a, b)| a..=b.max(a))
        .filter(|&l| {
            lines
                .get(l as usize - 1)
                .is_some_and(|t| !t.trim().is_empty())
        })
        .filter(|&l| pw_impact::item_at(facts, file, l).is_none())
        .collect()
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
    let execute = a.get("run").and_then(|v| v.as_bool()).unwrap_or(true);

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
    for (file, ranges) in &lines {
        if !holding.contains(file.as_str()) {
            limits.push(format!(
                "`{file}` changed, but no item of the code facts is in it: what it affects isn't traced"
            ));
            continue;
        }
        let outside = unplaced(&repo, &facts, file, ranges);
        if let Some(first) = outside.first() {
            limits.push(format!(
                "`{file}`: {} changed line(s) are in no item, from line {first}: what they affect isn't traced",
                outside.len()
            ));
        }
    }
    // What the inventory couldn't see can hold a crossing, so nothing here is proved clean.
    if m.truncated {
        limits.push("the file list was cut by a limit: there may be more code".to_owned());
    }
    limits.extend(facts.problems.iter().map(|p| format!("code facts: {p}")));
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

    let repository_of = repositories(&m, &facts, &home);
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
                .targets
                .iter()
                .flat_map(|(first, t)| t.names.iter().map(move |n| (first, n)))
                .filter(|(first, n)| {
                    run.built && !run.outcomes.contains_key(&format!("{first}::{n}"))
                })
                .map(|(_, n)| n)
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
    let died: Vec<&str> = runs
        .values()
        .filter(|r| r.built && !r.finished)
        .map(|r| r.krate.as_str())
        .collect();
    let verdict =
        if !missing.is_empty() || !failed.is_empty() || !unbuilt.is_empty() || !died.is_empty() {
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
        failed.len() + unbuilt.len() + died.len(),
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
        "didNotFinish": died,
        "uncovered": uncovered,
        "missing": missing,
        "limits": limits,
        "unknowns": impact.unknowns,
        "read": "a test with status `stub` stopped at the far side: it shows the Endpoint is reached, not what comes after. `far-side` tests weren't run. `exercised` says this run shows a test reached that Endpoint: a test found `byName` never counts, since its reference spells the item but isn't resolved, a `stub` counts only for the Endpoint it stopped at, and a pass under this direction's stub means it never got there. Reach runs through callers: what a reached caller also calls isn't reached. E1 stubs free functions only: methods and whatever a test reaches through a re-exported type stay real, and `limits` names them. `limits` are this run's; `unknowns` hold for every impact report",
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
            version: pw_plugins::info::PluginVersion::new(1, 0, 0),
            links: Default::default(),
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
                returns: "{ verdict, summary, repository, diff, changed, reached, ran, failed, didNotBuild, didNotFinish, uncovered, missing, limits, unknowns, read }".to_owned(),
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

    /// A run of `b` whose outcomes are by path: `(path, status, stopped at)`.
    fn ran(
        outcomes: &[(&str, &str, Option<&str>)],
        stubbed: &[&str],
    ) -> BTreeMap<String, CrateRun> {
        let run = CrateRun {
            krate: "b".into(),
            system: "sys.b".into(),
            selected: outcomes.len(),
            built: true,
            finished: true,
            isolated: 0,
            stubbed: stubbed.iter().map(|s| (*s).to_owned()).collect(),
            detail: String::new(),
            stubbed_tests: outcomes
                .iter()
                .filter(|_| !stubbed.is_empty())
                .map(|(p, _, _)| (*p).to_owned())
                .collect(),
            outcomes: outcomes
                .iter()
                .map(|(p, s, stopped)| {
                    (
                        (*p).to_owned(),
                        TestOutcome {
                            name: (*p).into(),
                            status: (*s).into(),
                            stopped_at: stopped.map(str::to_owned),
                            detail: String::new(),
                        },
                    )
                })
                .collect(),
        };
        BTreeMap::from([("b".to_owned(), run)])
    }

    const LIB: &str = "crates/b/src/lib.rs";
    const KEY: &str = "stitch.a.b@sys.a#ep.b.write";
    const DIRECTION: &str = "stitch.a.b@sys.a";

    fn judged(e: &EndpointReach, runs: &BTreeMap<String, CrateRun>) -> (Value, Option<Value>) {
        let m = membership(&[("b", "crates/b", "sys.b")]);
        assess(e, &repo("app", ""), "app", &m, runs)
    }

    #[test]
    fn an_endpoint_with_a_passing_test_here_is_covered() {
        let e = endpoint(&[("b::tests::t", LIB)], false);
        let (row, gap) = judged(&e, &ran(&[("b::tests::t", "passed", None)], &[]));
        assert_eq!(row["tests"][0]["status"], "passed");
        assert_eq!(row["tests"][0]["isolation"], "real");
        assert_eq!(row["tests"][0]["exercised"], true);
        assert!(gap.is_none());
    }

    #[test]
    fn a_test_stopped_at_its_stub_covers_it_and_says_so() {
        let e = endpoint(&[("b::tests::t", LIB)], false);
        let runs = ran(&[("b::tests::t", "stub", Some(KEY))], &[DIRECTION]);
        let (row, gap) = judged(&e, &runs);
        assert_eq!(row["tests"][0]["status"], "stub");
        assert_eq!(row["tests"][0]["stoppedAt"], KEY);
        assert_eq!(row["tests"][0]["isolation"], "stubbed");
        assert!(gap.is_none());
    }

    /// It stopped at the first Endpoint, so it says nothing of the one after it.
    #[test]
    fn stopping_at_another_stub_covers_nothing_here() {
        let e = endpoint(&[("b::tests::t", LIB)], false);
        let runs = ran(
            &[("b::tests::t", "stub", Some("stitch.a.b@sys.a#ep.b.other"))],
            &[DIRECTION],
        );
        let (row, gap) = judged(&e, &runs);
        assert_eq!(row["tests"][0]["exercised"], false);
        assert!(gap.unwrap()["why"]
            .as_str()
            .unwrap()
            .contains("none reached it"));
    }

    /// Reaching a stub stops a test, so a test that passed under it never got there.
    #[test]
    fn a_pass_under_this_directions_stub_never_reached_it() {
        let e = endpoint(&[("b::tests::t", LIB)], false);
        let runs = ran(&[("b::tests::t", "passed", None)], &[DIRECTION]);
        let (row, gap) = judged(&e, &runs);
        assert_eq!(row["tests"][0]["exercised"], false);
        assert!(gap.is_some());
    }

    #[test]
    fn a_test_found_by_name_runs_but_proves_nothing() {
        let mut e = endpoint(&[("b::tests::t", LIB)], false);
        e.tests[0].by_name = true;
        let (row, gap) = judged(&e, &ran(&[("b::tests::t", "passed", None)], &[]));
        assert_eq!(row["tests"][0]["status"], "passed");
        assert_eq!(row["tests"][0]["byName"], true);
        assert_eq!(row["tests"][0]["exercised"], false);
        assert!(gap.unwrap()["why"].as_str().unwrap().contains("by name"));
    }

    /// `tests::t` in the library was ignored; the same name in an integration target passed.
    #[test]
    fn a_test_is_not_covered_by_another_targets_of_the_same_name() {
        let e = endpoint(&[("b::tests::t", LIB)], false);
        let (row, gap) = judged(&e, &ran(&[("flow::tests::t", "passed", None)], &[]));
        assert_eq!(row["tests"][0]["status"], "not-run");
        assert!(gap.is_some());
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
        let none = BTreeMap::new();
        let (_, gap) = judged(&endpoint(&[], true), &none);
        assert!(gap.unwrap()["why"]
            .as_str()
            .unwrap()
            .contains("can't follow"));
        let (_, gap) = judged(&endpoint(&[], false), &none);
        assert_eq!(gap.unwrap()["why"], "no test reaches it");
    }

    #[test]
    fn a_selected_test_that_never_ran_is_not_covered() {
        let e = endpoint(&[("b::tests::t", LIB)], false);
        let (row, gap) = judged(&e, &ran(&[], &[]));
        assert_eq!(row["tests"][0]["status"], "not-run");
        assert_eq!(gap.unwrap()["why"], "its tests here didn't run");
    }

    #[test]
    fn a_package_at_a_roots_top_holds_its_files() {
        let m = membership(&[("app", "", "sys.app"), ("p", "plug:", "sys.p")]);
        assert_eq!(crate_of(&m, "src/lib.rs").unwrap().name, "app");
        assert_eq!(crate_of(&m, "plug:src/lib.rs").unwrap().name, "p");
    }

    #[test]
    fn a_blank_line_needs_no_item_and_text_outside_one_does() {
        let dir = std::env::temp_dir().join(format!("pw-selection-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.rs"), "use x::y;\n\nfn f() {}").unwrap();
        let r = Repository {
            path: dir.clone(),
            ..repo("app", "")
        };
        let facts = pw_index::Facts::default();
        assert_eq!(unplaced(&r, &facts, "a.rs", &[(1, 3)]), [1, 3]);
        let _ = std::fs::remove_dir_all(&dir);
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

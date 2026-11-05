//! Tests suite: build once, then run each selected crate's tests `repeat` times. A test that
//! fails every time is an error; one that both passes and fails is flaky (a warning). A crate
//! that does not build is an error on its System.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use schemars::JsonSchema;
use serde::Serialize;

use crate::stats::Raw;
use crate::{cargo, Context, Finding, Options, Outcome, Progress, Severity, Suite};

/// One test's outcome in one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestLine {
    pub name: String,
    pub passed: bool,
}

/// `test <name> ... ok|FAILED|ignored` lines (ignored tests are skipped).
pub fn parse_results(stdout: &str) -> Vec<TestLine> {
    stdout
        .lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("test ")?;
            let (name, result) = rest.rsplit_once(" ... ")?;
            let passed = match result.trim() {
                "ok" => true,
                "FAILED" => false,
                _ => return None,
            };
            Some(TestLine {
                name: name.trim().to_owned(),
                passed,
            })
        })
        .collect()
}

/// Failure output per test: the `---- <name> stdout ----` blocks.
pub fn parse_failures(stdout: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut current: Option<(String, Vec<&str>)> = None;
    for l in stdout.lines() {
        if let Some(name) = l
            .strip_prefix("---- ")
            .and_then(|r| r.strip_suffix(" stdout ----"))
        {
            if let Some((n, body)) = current.take() {
                out.insert(n, body.join("\n"));
            }
            current = Some((name.to_owned(), vec![]));
        } else if l == "failures:" || l.starts_with("test result:") {
            if let Some((n, body)) = current.take() {
                out.insert(n, body.join("\n"));
            }
        } else if let Some((_, body)) = current.as_mut() {
            if body.len() < 40 {
                body.push(l);
            }
        }
    }
    if let Some((n, body)) = current {
        out.insert(n, body.join("\n"));
    }
    out
}

/// `panicked at <file>:<line>:<col>:` in a failure block.
pub fn panic_location(text: &str) -> Option<(String, u32)> {
    let at = text.split("panicked at ").nth(1)?;
    let loc = at.lines().next()?.trim_end_matches(':');
    let mut parts = loc.rsplitn(3, ':');
    let _col = parts.next()?;
    let line = parts.next()?.parse().ok()?;
    Some((parts.next()?.to_owned(), line))
}

/// What became of one test when a run named it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TestOutcome {
    pub name: String,
    /// `passed`; `failed`; `stub` or `blocked`: it stopped at that policy's stand-in, so it says
    /// nothing about what comes after.
    pub status: String,
    /// The policy key of the stand-in it stopped at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<String>,
    /// Why it failed: the panic's first lines.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

/// One outcome per test: a name two targets run is `failed` if either failed. A test stopped at a
/// stand-in only if `stand_ins` holds the key it names: text in a failure proves nothing, and a run
/// that installed none has none to stop at.
pub fn outcomes(stdout: &str, stand_ins: &BTreeSet<String>) -> Vec<TestOutcome> {
    let failures = parse_failures(stdout);
    let mut out: BTreeMap<String, TestOutcome> = BTreeMap::new();
    for line in parse_results(stdout) {
        let text = failures.get(&line.name).map_or("", String::as_str);
        let stand_in = ["blocked", "stub"].into_iter().find_map(|kind| {
            let rest = text.split(&format!("PatchWork {kind}: ")).nth(1)?;
            let key = rest.split_whitespace().next()?;
            stand_ins.contains(key).then(|| (kind, key.to_owned()))
        });
        let (status, stopped_at) = match (line.passed, stand_in) {
            (true, _) => ("passed", None),
            (false, Some((kind, key))) => (kind, Some(key)),
            (false, None) => ("failed", None),
        };
        let detail = match status {
            "failed" => text
                .lines()
                .filter(|l| !l.trim().is_empty())
                .take(4)
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        let next = TestOutcome {
            name: line.name.clone(),
            status: status.to_owned(),
            stopped_at,
            detail,
        };
        match out.get(&line.name) {
            Some(o) if o.status == "failed" || next.status == "passed" => {}
            _ => {
                out.insert(line.name, next);
            }
        }
    }
    out.into_values().collect()
}

/// Whether every test binary cargo started reported a result: one that dies, by an abort or an
/// overflow, can leave passing lines behind it and no failing one.
pub fn finished(stdout: &str, stderr: &str) -> bool {
    let started = stderr
        .lines()
        .filter(|l| l.trim_start().starts_with("Running "))
        .count();
    let reported = stdout
        .lines()
        .filter(|l| l.starts_with("test result:"))
        .count();
    reported >= started
}

/// A run of named tests in one crate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NamedRun {
    pub built: bool,
    /// Every test binary it started reported a result.
    pub finished: bool,
    pub tests: Vec<TestOutcome>,
    /// The compiler's first errors, when it didn't build.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    pub command: Vec<String>,
}

/// Cargo's selector for a build target: `None` when its kind isn't one that holds tests.
pub fn selector(kinds: &[String], name: &str) -> Option<Vec<String>> {
    let is = |k: &str| kinds.iter().any(|x| x == k);
    if is("lib") || is("rlib") {
        Some(vec!["--lib".to_owned()])
    } else if is("test") {
        Some(vec!["--test".to_owned(), name.to_owned()])
    } else if is("bin") {
        Some(vec!["--bin".to_owned(), name.to_owned()])
    } else {
        None
    }
}

/// Run exactly `names` from `targets` of the crate in `dir` of `root`. Its dependencies are the
/// real ones: [`crate::island::run_tests`] stubs them.
pub fn run_named(
    opts: &Options,
    root: &Path,
    dir: &str,
    targets: &[String],
    names: &[String],
) -> Result<NamedRun, String> {
    let manifest = root.join(dir).join("Cargo.toml");
    let mut args: Vec<String> = ["test", "--no-fail-fast", "--manifest-path"]
        .map(str::to_owned)
        .to_vec();
    args.push(manifest.to_string_lossy().into_owned());
    args.extend_from_slice(targets);
    args.extend(exact(names));
    let o = cargo(opts)
        .args(&args)
        .output()
        .map_err(|e| format!("cargo: {e}"))?;
    let stdout = String::from_utf8_lossy(&o.stdout);
    let stderr = String::from_utf8_lossy(&o.stderr);
    // The tests failing is an exit that says so: `finished` is what tells them from a crash.
    let tests = outcomes(&stdout, &BTreeSet::new());
    let built = o.status.success() || !tests.is_empty();
    let detail = if built {
        String::new()
    } else {
        stderr
            .lines()
            .skip_while(|l| !l.starts_with("error"))
            .take(12)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut command = vec!["cargo".to_owned()];
    command.extend(args);
    Ok(NamedRun {
        built,
        finished: finished(&stdout, &stderr),
        tests,
        detail,
        command,
    })
}

/// Test-binary arguments that run exactly `names`.
pub(crate) fn exact(names: &[String]) -> Vec<String> {
    ["--".to_owned(), "--exact".to_owned()]
        .into_iter()
        .chain(names.iter().cloned())
        .collect()
}

#[derive(Default)]
struct Tally {
    passed: u32,
    failed: u32,
    failure: String,
}

/// The crate's manifest: works for workspace members and standalone crates (a tool with its
/// own `[workspace]`) alike, where `-p` only finds members.
fn manifest(opts: &Options, c: &pw_isolate::code::Crate) -> std::path::PathBuf {
    opts.root.join(&c.dir).join("Cargo.toml")
}

pub fn run(
    opts: &Options,
    ctx: &Context,
    raw: &mut Raw,
    progress: Progress,
) -> Result<Outcome, String> {
    let crates = ctx.crates();
    if crates.is_empty() {
        return Ok(Outcome::Skipped("no crates in the selected Systems".into()));
    }
    let mut findings = Vec::new();
    progress(&format!("tests: building {} crates", crates.len()));
    for c in &crates {
        let out = cargo(opts)
            .args(["test", "--no-run", "--manifest-path"])
            .arg(manifest(opts, c))
            .output()
            .map_err(|e| format!("cargo: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let first = err
                .lines()
                .skip_while(|l| !l.starts_with("error"))
                .take(12)
                .collect::<Vec<_>>()
                .join("\n");
            // The compiler's first `--> file:line:col`, relative to the crate.
            let at = err.lines().find_map(|l| {
                let loc = l.trim().strip_prefix("--> ")?;
                let (file, line) = panic_location(&format!("panicked at {loc}:"))?;
                let rel = format!("{}/{}", c.dir, file.replace('\\', "/"));
                Some((rel.trim_start_matches('/').to_owned(), line))
            });
            findings.push(Finding {
                suite: Suite::Tests,
                system: c.owner.clone(),
                stitch: None,
                severity: Severity::Error,
                title: format!("`{}` does not build its tests", c.name),
                detail: first,
                file: at.as_ref().map(|(f, _)| f.clone()),
                line: at.map(|(_, l)| l),
            });
            raw.build_failed.insert(c.owner.clone());
        }
    }
    for c in crates
        .iter()
        .filter(|c| !raw.build_failed.contains(&c.owner))
    {
        let mut tally: BTreeMap<String, Tally> = BTreeMap::new();
        for i in 0..opts.repeat.max(1) {
            progress(&format!(
                "tests: {} run {}/{}",
                c.name,
                i + 1,
                opts.repeat.max(1)
            ));
            let t = Instant::now();
            let out = cargo(opts)
                .args(["test", "--no-fail-fast", "--manifest-path"])
                .arg(manifest(opts, c))
                .output()
                .map_err(|e| format!("cargo: {e}"))?;
            let seconds = t.elapsed().as_secs_f64();
            let stdout = String::from_utf8_lossy(&out.stdout);
            let failures = parse_failures(&stdout);
            let results = parse_results(&stdout);
            if !out.status.success() && results.iter().all(|l| l.passed) {
                // The test process died without reporting a failing test (abort, overflow).
                let stderr = String::from_utf8_lossy(&out.stderr);
                let tail: Vec<&str> = stderr.lines().rev().take(15).collect();
                let e = tally
                    .entry("(test process exited abnormally)".into())
                    .or_default();
                e.failed += 1;
                e.failure = tail.into_iter().rev().collect::<Vec<_>>().join(
                    "
",
                );
            } else if out.status.success() {
                tally
                    .entry("(test process exited abnormally)".into())
                    .or_default()
                    .passed += 1;
            }
            for l in results {
                let e = tally.entry(l.name.clone()).or_default();
                if l.passed {
                    e.passed += 1;
                } else {
                    e.failed += 1;
                    if let Some(f) = failures.get(&l.name) {
                        e.failure = f.clone();
                    }
                }
            }
            let (passed, failed) = summary(&stdout);
            let r = raw.tests.entry(c.owner.clone()).or_default();
            r.runs += 1;
            r.tests = r.tests.max(passed + failed);
            if out.status.success() {
                r.passed_runs += 1;
            }
            r.seconds.push(seconds);
        }
        for (name, t) in tally {
            if t.failed == 0 {
                continue;
            }
            let flaky = t.passed > 0;
            let (file, line, system) = match panic_location(&t.failure) {
                Some((f, l)) => match ctx.system_of_location(&f, Some(l), &opts.root) {
                    Some((sys, rel)) => (Some(rel), Some(l), sys),
                    None => (Some(f), Some(l), c.owner.clone()),
                },
                None => (None, None, c.owner.clone()),
            };
            let r = raw.tests.entry(c.owner.clone()).or_default();
            if flaky {
                r.flaky += 1;
            } else {
                r.failing += 1;
            }
            findings.push(Finding {
                suite: Suite::Tests,
                system,
                stitch: None,
                severity: if flaky {
                    Severity::Warning
                } else {
                    Severity::Error
                },
                title: if flaky {
                    format!(
                        "Flaky test `{name}` ({} of {} runs failed)",
                        t.failed,
                        t.failed + t.passed
                    )
                } else {
                    format!("Failing test `{name}`")
                },
                detail: t.failure.trim().to_owned(),
                file,
                line,
            });
        }
    }
    Ok(Outcome::Ran(findings))
}

/// Sum of `test result: ... N passed; M failed` lines.
pub fn summary(stdout: &str) -> (u32, u32) {
    let mut totals = (0, 0);
    for l in stdout.lines().filter(|l| l.starts_with("test result:")) {
        let num = |word: &str| {
            l.split(';')
                .find_map(|p| {
                    p.trim().strip_suffix(word).map(|n| {
                        n.trim()
                            .trim_start_matches("test result: ok. ")
                            .trim_start_matches("test result: FAILED. ")
                            .trim()
                            .parse::<u32>()
                            .unwrap_or(0)
                    })
                })
                .unwrap_or(0)
        };
        totals.0 += num("passed");
        totals.1 += num("failed");
    }
    totals
}

#[cfg(test)]
mod parsing {
    use super::*;

    const OUT: &str = "running 3 tests
test a::one ... ok
test a::two ... FAILED
test a::three ... ignored

failures:

---- a::two stdout ----

thread 'a::two' panicked at crates\\pw-core\\src\\acf.rs:12:5:
assertion failed: false

failures:
    a::two

test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s
";

    #[test]
    fn outcomes_keep_a_stand_in_apart_from_a_failure() {
        let out = "
test a::passes ... ok
test a::stopped ... FAILED
test a::set_aside ... FAILED
test a::wrong ... FAILED

failures:

---- a::stopped stdout ----
thread 'a::stopped' panicked at facades/pw-core/src/lib.rs:3:5:
PatchWork stub: stitch.a.b@sys.a#ep.b.write (b::write)

---- a::set_aside stdout ----
thread 'a::set_aside' panicked at facades/pw-core/src/lib.rs:9:5:
PatchWork blocked: stitch.a.c@sys.a#ep.c.read (c::read)

---- a::wrong stdout ----
thread 'a::wrong' panicked at src/lib.rs:1:1:
assertion failed: false

failures:
    a::wrong

test result: FAILED. 1 passed; 3 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
";
        let installed = BTreeSet::from([
            "stitch.a.b@sys.a#ep.b.write".to_owned(),
            "stitch.a.c@sys.a#ep.c.read".to_owned(),
        ]);
        let got = outcomes(out, &installed);
        let of = |n: &str| got.iter().find(|o| o.name == n).unwrap();
        assert_eq!(of("a::passes").status, "passed");
        assert_eq!(of("a::stopped").status, "stub");
        assert_eq!(
            of("a::stopped").stopped_at.as_deref(),
            Some("stitch.a.b@sys.a#ep.b.write")
        );
        assert_eq!(of("a::set_aside").status, "blocked");
        assert_eq!(of("a::wrong").status, "failed");
        assert!(of("a::wrong").detail.contains("assertion failed"));
    }

    #[test]
    fn a_name_two_targets_run_fails_if_either_failed() {
        let out = "test t ... FAILED\n\n---- t stdout ----\nboom\n\ntest result: FAILED.\n\ntest t ... ok\n";
        assert_eq!(outcomes(out, &BTreeSet::new())[0].status, "failed");
    }

    /// A panic that quotes a stub's words isn't one: only a stand-in this run installed stops a test.
    #[test]
    fn failure_text_cannot_pass_for_a_stub() {
        let out = "test t ... FAILED\n\n---- t stdout ----\npanicked: PatchWork stub: made.up (x)\n\ntest result: FAILED.\n";
        let got = outcomes(out, &BTreeSet::new());
        assert_eq!(got[0].status, "failed");
        assert_eq!(got[0].stopped_at, None);
        let got = outcomes(out, &BTreeSet::from(["other.key".to_owned()]));
        assert_eq!(got[0].status, "failed", "a key this run didn't install");
    }

    #[test]
    fn a_binary_that_died_leaves_a_run_unfinished() {
        let stderr = "     Running unittests src/lib.rs\n     Running tests/a.rs\n";
        assert!(!finished("test t ... ok\ntest result: ok.\n", stderr));
        assert!(finished("test result: ok.\ntest result: ok.\n", stderr));
        assert!(finished("", "error: could not compile"), "nothing started");
    }

    #[test]
    fn a_target_is_selected_by_its_kind() {
        let kind = |k: &str| vec![k.to_owned()];
        assert_eq!(selector(&kind("lib"), "x").unwrap(), ["--lib"]);
        assert_eq!(selector(&kind("test"), "x").unwrap(), ["--test", "x"]);
        assert_eq!(selector(&kind("bin"), "x").unwrap(), ["--bin", "x"]);
        assert!(selector(&kind("custom-build"), "x").is_none());
    }

    #[test]
    fn parses_results_failures_and_locations() {
        let r = parse_results(OUT);
        assert_eq!(r.len(), 2);
        assert!(r[0].passed && !r[1].passed);
        let f = parse_failures(OUT);
        assert!(f["a::two"].contains("assertion failed"));
        assert_eq!(
            panic_location(&f["a::two"]),
            Some(("crates\\pw-core\\src\\acf.rs".into(), 12))
        );
        assert_eq!(summary(OUT), (1, 1));
    }
}

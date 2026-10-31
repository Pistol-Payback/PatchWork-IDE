//! Tests suite: build once, then run each selected crate's tests `repeat` times. A test that
//! fails every time is an error; one that both passes and fails is flaky (a warning). A crate
//! that does not build is an error on its System.

use std::collections::BTreeMap;
use std::time::Instant;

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

#[derive(Default)]
struct Tally {
    passed: u32,
    failed: u32,
    failure: String,
}

/// The crate's manifest: works for workspace members and standalone crates (a spike with its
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

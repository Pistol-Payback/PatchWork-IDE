//! Fault suite (reliability): for every outbound Stitch of the serving System, start
//! `patchwork serve` with that Stitch failing half the time (`PW_FAULTS`), as an error, a panic
//! and a 1.5 s stall, drive the routes that cross it, and check the server degrades gracefully:
//! every answer is a JSON envelope, injected errors surface as 503, injected panics as 500,
//! stalls only slow the faulted calls, and the server is still up afterwards.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::stats::Raw;
use crate::{cargo, Context, Finding, Options, Outcome, Progress, Severity, Suite};

/// A running `patchwork serve`, killed on drop.
pub struct Served {
    child: Child,
    pub url: String,
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn cli(opts: &Options) -> std::path::PathBuf {
    let name = if cfg!(windows) {
        "patchwork.exe"
    } else {
        "patchwork"
    };
    opts.target_dir.join("debug").join(name)
}

/// Build the CLI that serves (once per suite; cargo makes repeats cheap).
pub fn build_cli(opts: &Options, progress: Progress) -> Result<(), String> {
    progress("building the patchwork CLI");
    let out = cargo(opts)
        .args(["build", "-p", "patchwork-cli"])
        .output()
        .map_err(|e| format!("cargo: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err("the patchwork CLI does not build".into())
    }
}

impl Served {
    /// Start `serve` (built by [`build_cli`]) on a free port, optionally with fault rules.
    pub fn start(opts: &Options, faults: Option<&str>) -> Result<Served, String> {
        let mut cmd = Command::new(cli(opts));
        cmd.current_dir(&opts.root);
        for d in &opts.plugin_dirs {
            cmd.arg("--plugins").arg(d);
        }
        cmd.args(["serve", "--port", "0", "--file"])
            .arg(&opts.acf_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        match faults {
            Some(f) => cmd.env(pw_fault::ENV, f),
            None => cmd.env_remove(pw_fault::ENV),
        };
        let mut child = cmd.spawn().map_err(|e| format!("patchwork serve: {e}"))?;
        let mut line = String::new();
        let stdout = child.stdout.take().ok_or("serve: no stdout")?;
        BufReader::new(stdout)
            .read_line(&mut line)
            .map_err(|e| format!("serve: {e}"))?;
        let v: serde_json::Value =
            serde_json::from_str(&line).map_err(|e| format!("serve did not start: {e}: {line}"))?;
        let Some(url) = v["data"]["url"].as_str().map(str::to_owned) else {
            let _ = child.kill();
            return Err(format!("serve did not start: {line}"));
        };
        Ok(Served { child, url })
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

/// One GET over a fresh connection: (status, body, elapsed).
pub fn get(base: &str, path: &str, timeout: Duration) -> Result<(u16, Vec<u8>, Duration), String> {
    let addr = base.trim_start_matches("http://");
    let started = Instant::now();
    let mut s = TcpStream::connect(addr).map_err(|e| format!("connect: {e}"))?;
    s.set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )
    .map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).map_err(|e| format!("read: {e}"))?;
    let head_end = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("no response head")?;
    let head = String::from_utf8_lossy(&buf[..head_end]);
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .ok_or("no status code")?;
    Ok((status, buf[head_end + 4..].to_vec(), started.elapsed()))
}

/// A request that crosses a route's Stitches.
fn sample(path: &str) -> String {
    match path {
        "/api/search" => "/api/search?q=fn&max=5".into(),
        "/api/plan" => "/api/plan?select=sys.core".into(),
        "/api/block" => "/api/block?id=sys.core".into(),
        p => p.into(),
    }
}

const KINDS: [(&str, &str); 3] = [
    ("error", "error@0.5"),
    ("panic", "panic@0.5"),
    ("delay", "delay:1500@0.5"),
];
const REQUESTS: usize = 6;
const TIMEOUT: Duration = Duration::from_secs(10);

/// `only`: run just these fault points with these rules (a session's `fault` policies, by
/// policy key); `None` runs every fault point with every kind.
pub fn run(
    opts: &Options,
    ctx: &Context,
    raw: &mut Raw,
    progress: Progress,
    only: Option<&std::collections::BTreeMap<String, String>>,
) -> Result<Outcome, String> {
    let Some(system) = ctx
        .membership
        .crates
        .iter()
        .find(|c| c.name == "pw-serve")
        .map(|c| c.owner.clone())
    else {
        return Ok(Outcome::Skipped("no System owns the pw-serve crate".into()));
    };
    if !ctx.selected.contains(&system) {
        return Ok(Outcome::Skipped(format!(
            "{system} (the System with fault points) is not selected"
        )));
    }
    let mut points: Vec<(&str, &str)> = Vec::new();
    for r in pw_serve::ROUTES {
        for s in r.stitches {
            if !points.iter().any(|(p, _)| p == s) {
                points.push((s, r.path));
            }
        }
    }
    build_cli(opts, progress)?;
    let mut findings = Vec::new();
    // A fault point is an Endpoint key (`<stitch>@<caller>#<endpoint>`); a rule on its whole
    // direction (`<stitch>@<caller>`) covers it too.
    let rule_for = |only: &std::collections::BTreeMap<String, String>, point: &str| {
        only.get(point).cloned().or_else(|| {
            let (s, from, _) = pw_isolate::session::parse_key(point)?;
            only.get(&pw_isolate::direction_key(s, from)).cloned()
        })
    };
    if let Some(only) = only {
        points.retain(|(s, _)| rule_for(only, s).is_some());
    }
    for (stitch, route) in points {
        let kinds: Vec<(String, String)> = match only.and_then(|o| rule_for(o, stitch)) {
            Some(rule) => {
                let rule = if rule.contains('@') {
                    rule.clone()
                } else {
                    format!("{rule}@0.5")
                };
                let kind = rule.split(['@', ':']).next().unwrap_or("error").to_owned();
                vec![(kind, rule)]
            }
            None => KINDS
                .iter()
                .map(|(k, r)| ((*k).to_owned(), (*r).to_owned()))
                .collect(),
        };
        for (kind, rule) in kinds {
            let (kind, rule) = (kind.as_str(), rule.as_str());
            progress(&format!("faults: {kind} at {stitch}"));
            let mut served = Served::start(opts, Some(&format!("{stitch}={rule}")))?;
            let f = raw.faults.entry(system.clone()).or_default();
            f.scenarios += 1;
            let mut problems: Vec<String> = Vec::new();
            let mut statuses = Vec::new();
            for _ in 0..REQUESTS {
                match get(&served.url, &sample(route), TIMEOUT) {
                    Ok((status, body, took)) => {
                        statuses.push((status, took));
                        let ok_json = serde_json::from_slice::<serde_json::Value>(&body)
                            .ok()
                            .is_some_and(|v| v.get("status").is_some());
                        if !ok_json {
                            problems.push(format!("{status} answer is not a JSON envelope"));
                        }
                    }
                    Err(e) => problems.push(format!("request failed: {e}")),
                }
            }
            let faulted: Vec<u16> = statuses
                .iter()
                .map(|(s, _)| *s)
                .filter(|s| *s != 200)
                .collect();
            let expected = match kind {
                "error" => Some(503),
                "panic" => Some(500),
                _ => None,
            };
            match expected {
                Some(code) => {
                    if faulted.is_empty() {
                        problems.push(format!(
                            "the fault point never fired (all {REQUESTS} answers were 200)"
                        ));
                    }
                    if let Some(bad) = faulted.iter().find(|s| **s != code) {
                        problems.push(format!(
                            "an injected {kind} surfaced as {bad}, expected {code}"
                        ));
                    }
                }
                None => {
                    if !faulted.is_empty() {
                        problems.push(format!("a stall made requests fail ({faulted:?})"));
                    }
                    if !statuses
                        .iter()
                        .any(|(_, t)| *t >= Duration::from_millis(1400))
                    {
                        problems
                            .push("the fault point never fired (no request was delayed)".into());
                    }
                }
            }
            let health = get(&served.url, "/api/openapi.json", TIMEOUT);
            if !served.alive() || !matches!(health, Ok((200, _, _))) {
                problems.push("the server did not survive (no healthy answer afterwards)".into());
            }
            drop(served);
            if problems.is_empty() {
                f.survived += 1;
                continue;
            }
            let crashed = problems
                .iter()
                .any(|p| p.contains("did not survive") || p.contains("request failed"));
            findings.push(Finding {
                suite: Suite::Faults,
                system: system.clone(),
                stitch: Some(stitch.to_owned()),
                severity: if crashed {
                    Severity::Error
                } else {
                    Severity::Warning
                },
                title: format!("Does not degrade gracefully under an injected {kind} at {stitch}"),
                detail: format!(
                    "PW_FAULTS={stitch}={rule}, {REQUESTS} × GET {}\nStatuses: {:?}\n- {}",
                    sample(route),
                    statuses
                        .iter()
                        .map(|(s, t)| format!("{s} in {} ms", t.as_millis()))
                        .collect::<Vec<_>>(),
                    problems.join("\n- ")
                ),
                file: None,
                line: None,
            });
        }
    }
    Ok(Outcome::Ran(findings))
}

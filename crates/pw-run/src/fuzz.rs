//! Fuzz suite: build `pw-fuzz-targets` (release), then run every target whose System is
//! selected in its own process. A panic is attributed to the System owning the panicking file
//! (else the target's System); a hang or an abort to the target's System. An abort keeps the
//! in-flight input from `--inflight`.

use std::path::Path;
use std::process::Stdio;

use serde::Deserialize;

use crate::stats::Raw;
use crate::{cargo, Context, Finding, Options, Outcome, Progress, Severity, Suite};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TargetInfo {
    name: String,
    system: String,
    stitch: Option<String>,
    summary: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReportFinding {
    kind: String,
    message: String,
    file: Option<String>,
    line: Option<u32>,
    input_text: String,
    input_hex: String,
    original_len: usize,
    framing_broken: bool,
    hits: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    execs: u64,
    seconds: f64,
    findings: Vec<ReportFinding>,
}

fn exe(opts: &Options) -> std::path::PathBuf {
    let name = if cfg!(windows) {
        "pw-fuzz-targets.exe"
    } else {
        "pw-fuzz-targets"
    };
    opts.target_dir.join("release").join(name)
}

pub fn run(
    opts: &Options,
    ctx: &Context,
    dir: &Path,
    raw: &mut Raw,
    progress: Progress,
) -> Result<Outcome, String> {
    progress("fuzz: building targets (release)");
    let out = cargo(opts)
        .args(["build", "--release", "-p", "pw-fuzz-targets"])
        .output()
        .map_err(|e| format!("cargo: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "pw-fuzz-targets does not build:\n{}",
            String::from_utf8_lossy(&out.stderr)
                .lines()
                .rev()
                .take(12)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n")
        ));
    }
    let list = std::process::Command::new(exe(opts))
        .arg("list")
        .output()
        .map_err(|e| format!("pw-fuzz-targets: {e}"))?;
    let targets: Vec<TargetInfo> =
        serde_json::from_slice(&list.stdout).map_err(|e| format!("pw-fuzz-targets list: {e}"))?;
    let targets: Vec<_> = targets
        .into_iter()
        .filter(|t| ctx.selected.contains(&t.system))
        .collect();
    if targets.is_empty() {
        return Ok(Outcome::Skipped(
            "no fuzz targets in the selected Systems".into(),
        ));
    }
    let mut findings = Vec::new();
    for t in targets {
        progress(&format!("fuzz: {} ({:.0} s)", t.name, opts.fuzz_seconds));
        let inflight = dir.join(format!("fuzz-{}.inflight", t.name));
        let fuzz = |seconds: f64, inflight: Option<&Path>| {
            let mut c = std::process::Command::new(exe(opts));
            c.args([
                "run",
                &t.name,
                "--seconds",
                &seconds.to_string(),
                "--seed",
                "1",
                "--hang-ms",
                "2000",
            ]);
            if let Some(p) = inflight {
                c.arg("--inflight").arg(p);
            }
            c.current_dir(&opts.root)
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("pw-fuzz-targets: {e}"))
        };
        let mut out = fuzz(opts.fuzz_seconds, None)?;
        if serde_json::from_slice::<Report>(&out.stdout).is_err() {
            // Aborted without a report. Inputs are deterministic per seed, so replay with the
            // in-flight input recorded (slower) to keep the input that kills the process.
            progress(&format!(
                "fuzz: {} aborted; replaying to record the input",
                t.name
            ));
            out = fuzz(opts.fuzz_seconds * 50.0, Some(&inflight))?;
        }
        let report: Option<Report> = serde_json::from_slice(&out.stdout).ok();
        let r = raw.fuzz.entry(t.system.clone()).or_default();
        r.targets += 1;
        match report {
            Some(rep) => {
                r.execs += rep.execs;
                r.seconds += rep.seconds;
                for f in rep.findings {
                    if f.kind == "hang" {
                        r.hangs += 1;
                    } else {
                        r.crashes += 1;
                    }
                    let at = t.stitch.as_deref().and_then(|s| ctx.stitch_location(s));
                    let (system, file, line) = match f
                        .file
                        .as_deref()
                        .and_then(|p| ctx.system_of_location(p, f.line, &opts.root))
                    {
                        Some((sys, rel)) => (sys, Some(rel), f.line),
                        // Hangs carry no location: point at the entry the target drives.
                        None => match (&f.file, at) {
                            (None, Some((file, line))) => {
                                (t.system.clone(), Some(file), Some(line))
                            }
                            _ => (t.system.clone(), f.file.clone(), f.line),
                        },
                    };
                    findings.push(Finding {
                        suite: Suite::Fuzz,
                        system,
                        stitch: t.stitch.clone(),
                        severity: Severity::Error,
                        title: match f.kind.as_str() {
                            "hang" => format!("Hang in fuzz target `{}`", t.name),
                            _ => format!("Panic in fuzz target `{}`: {}", t.name, first_line(&f.message)),
                        },
                        detail: format!(
                            "{}\n\nTarget: {}\nInput ({} bytes, shrunk from {}{}; hit {} times):\n{}\n\nhex: {}",
                            f.message,
                            t.summary,
                            f.input_hex.len() / 2,
                            f.original_len,
                            if f.framing_broken { ", framing deliberately broken" } else { "" },
                            f.hits,
                            f.input_text,
                            clip(&f.input_hex, 512),
                        ),
                        file,
                        line,
                    });
                }
            }
            None => {
                let at = t.stitch.as_deref().and_then(|s| ctx.stitch_location(s));
                // The process died without a report: an abort (stack overflow, OOM, …).
                r.crashes += 1;
                let input = std::fs::read(&inflight).unwrap_or_default();
                findings.push(Finding {
                    suite: Suite::Fuzz,
                    system: t.system.clone(),
                    stitch: t.stitch.clone(),
                    severity: Severity::Error,
                    title: format!(
                        "Fuzz target `{}` aborted the process ({})",
                        t.name, out.status
                    ),
                    detail: format!(
                        "Target: {}\nLast input ({} bytes):\n{}\n\nstderr:\n{}",
                        t.summary,
                        input.len(),
                        String::from_utf8_lossy(&input[..input.len().min(400)]),
                        String::from_utf8_lossy(&out.stderr)
                            .lines()
                            .rev()
                            .take(10)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ),
                    file: at.as_ref().map(|(f, _)| f.clone()),
                    line: at.as_ref().map(|(_, l)| *l),
                });
            }
        }
        let _ = std::fs::remove_file(&inflight);
    }
    Ok(Outcome::Ran(findings))
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or(s)
}

fn clip(s: &str, n: usize) -> String {
    if s.len() <= n {
        s.to_owned()
    } else {
        format!("{}…", &s[..n])
    }
}

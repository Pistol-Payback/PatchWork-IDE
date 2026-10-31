//! ZAP suite: start `patchwork serve`, run ZAP headless with an Automation Framework plan
//! (OpenAPI import, passive scan, a bounded active scan, a JSON report), and map each alert to
//! the System that owns the server's code. Skipped, with the reason, when ZAP is not installed
//! or the serving System is not selected.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::faults::Served;
use crate::stats::Raw;
use crate::{Context, Finding, Options, Outcome, Progress, Severity, Suite};

/// `PW_ZAP`, else the default install location for this platform, if present.
pub fn locate(opts: &Options) -> Option<PathBuf> {
    let candidates: Vec<PathBuf> = opts
        .zap
        .clone()
        .into_iter()
        .chain(std::env::var_os("PW_ZAP").map(PathBuf::from))
        .chain(if cfg!(windows) {
            vec![PathBuf::from(
                r"C:\Program Files\ZAP\Zed Attack Proxy\zap.bat",
            )]
        } else {
            vec![
                PathBuf::from("/usr/share/zaproxy/zap.sh"),
                PathBuf::from("/opt/zaproxy/zap.sh"),
                PathBuf::from("/Applications/ZAP.app/Contents/Java/zap.sh"),
            ]
        })
        .collect();
    candidates.into_iter().find(|p| p.is_file())
}

/// The Automation Framework plan.
pub fn plan(url: &str, report_dir: &Path, minutes: u32) -> String {
    let dir = report_dir.to_string_lossy().replace('\\', "/");
    format!(
        r#"env:
  contexts:
    - name: patchwork
      urls:
        - "{url}"
      includePaths:
        - "{url}/.*"
  parameters:
    failOnError: true
    failOnWarning: false
    progressToStdout: true
jobs:
  - type: openapi
    parameters:
      apiUrl: "{url}/api/openapi.json"
      context: patchwork
      targetUrl: "{url}"
  - type: passiveScan-wait
    parameters:
      maxDuration: 2
  - type: activeScan
    parameters:
      context: patchwork
      maxScanDurationInMins: {minutes}
      maxRuleDurationInMins: 1
  - type: passiveScan-wait
    parameters:
      maxDuration: 2
  - type: report
    parameters:
      template: traditional-json
      reportDir: "{dir}"
      reportFile: zap-report
"#
    )
}

#[derive(Debug, Deserialize)]
struct ZapReport {
    #[serde(default)]
    site: Vec<Site>,
}

#[derive(Debug, Deserialize)]
struct Site {
    #[serde(default)]
    alerts: Vec<Alert>,
}

#[derive(Debug, Deserialize)]
struct Alert {
    #[serde(default)]
    alert: String,
    #[serde(default)]
    riskcode: String,
    #[serde(default)]
    confidence: String,
    #[serde(default)]
    desc: String,
    #[serde(default)]
    solution: String,
    #[serde(default)]
    cweid: String,
    #[serde(default)]
    pluginid: String,
    #[serde(default)]
    instances: Vec<Instance>,
}

#[derive(Debug, Deserialize)]
struct Instance {
    #[serde(default)]
    uri: String,
    #[serde(default)]
    method: String,
    #[serde(default)]
    param: String,
    #[serde(default)]
    evidence: String,
}

fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' => {
                tag = false;
                out.push(' ');
            }
            c if !tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Alerts → findings on `system`. Risk High/Medium → error, Low → warning, Info → info.
pub fn findings(report: &str, system: &str, raw: &mut Raw) -> Result<Vec<Finding>, String> {
    let r: ZapReport = serde_json::from_str(report).map_err(|e| format!("ZAP report: {e}"))?;
    let z = raw.zap.entry(system.to_owned()).or_default();
    let mut out = Vec::new();
    for a in r.site.iter().flat_map(|s| &s.alerts) {
        let (severity, risk) = match a.riskcode.as_str() {
            "3" => (Severity::Error, "High"),
            "2" => (Severity::Error, "Medium"),
            "1" => (Severity::Warning, "Low"),
            _ => (Severity::Info, "Informational"),
        };
        match risk {
            "High" => z.high += 1,
            "Medium" => z.medium += 1,
            "Low" => z.low += 1,
            _ => z.info += 1,
        }
        let instances: Vec<String> = a
            .instances
            .iter()
            .take(8)
            .map(|i| {
                format!(
                    "{} {}{}{}",
                    i.method,
                    i.uri,
                    if i.param.is_empty() {
                        String::new()
                    } else {
                        format!(" (param {})", i.param)
                    },
                    if i.evidence.is_empty() {
                        String::new()
                    } else {
                        format!(" evidence: {}", i.evidence)
                    }
                )
            })
            .collect();
        out.push(Finding {
            suite: Suite::Zap,
            system: system.to_owned(),
            stitch: None,
            severity,
            title: format!("ZAP {risk}: {}", a.alert),
            detail: format!(
                "{}\n\nSolution: {}\nConfidence: {} · CWE-{} · rule {}\n{} instance(s):\n{}",
                strip_tags(&a.desc),
                strip_tags(&a.solution),
                a.confidence,
                a.cweid,
                a.pluginid,
                a.instances.len(),
                instances.join("\n")
            ),
            file: None,
            line: None,
        });
    }
    Ok(out)
}

pub fn run(
    opts: &Options,
    ctx: &Context,
    dir: &Path,
    raw: &mut Raw,
    progress: Progress,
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
            "{system} (the HTTP API ZAP scans) is not selected"
        )));
    }
    let Some(zap) = locate(opts) else {
        return Ok(Outcome::Skipped(
            "ZAP not found (set PW_ZAP to zap.bat / zap.sh)".into(),
        ));
    };
    crate::faults::build_cli(opts, progress)?;
    let served = Served::start(opts, None)?;
    let plan_path = dir.join("zap-plan.yaml");
    std::fs::write(&plan_path, plan(&served.url, dir, opts.zap_minutes))
        .map_err(|e| format!("{}: {e}", plan_path.display()))?;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .map_err(|e| e.to_string())?;
    progress(&format!(
        "zap: scanning {} (active scan up to {} min)",
        served.url, opts.zap_minutes
    ));
    let log = std::fs::File::create(dir.join("zap.log")).map_err(|e| e.to_string())?;
    let mut child = Command::new(&zap)
        .current_dir(zap.parent().unwrap_or(Path::new(".")))
        .args(["-cmd", "-silent", "-autorun"])
        .arg(&plan_path)
        .arg("-dir")
        .arg(dir.join("zap-home"))
        .args(["-port", &port.to_string()])
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        .spawn()
        .map_err(|e| format!("{}: {e}", zap.display()))?;
    let deadline = Instant::now() + Duration::from_secs(u64::from(opts.zap_minutes) * 60 + 600);
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break Some(s);
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(Duration::from_secs(1));
    };
    drop(served);
    let report = dir.join("zap-report.json");
    let text = std::fs::read_to_string(&report).map_err(|_| {
        format!(
            "ZAP produced no report ({}); see {}",
            status.map_or("timed out".into(), |s| s.to_string()),
            dir.join("zap.log").display()
        )
    })?;
    Ok(Outcome::Ran(findings(&text, &system, raw)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alerts_become_findings_by_risk() {
        let report = r#"{"site":[{"@name":"http://127.0.0.1:1","alerts":[
            {"pluginid":"10021","alert":"X-Content-Type-Options Header Missing","riskcode":"1","confidence":"2","desc":"<p>The header is missing.</p>","solution":"<p>Set it.</p>","cweid":"693","instances":[{"uri":"http://127.0.0.1:1/api/workspace","method":"GET","param":"x-content-type-options","evidence":""}]},
            {"pluginid":"40018","alert":"SQL Injection","riskcode":"3","confidence":"2","desc":"d","solution":"s","cweid":"89","instances":[]}]}]}"#;
        let mut raw = Raw::default();
        let f = findings(report, "sys.serve", &mut raw).unwrap();
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].severity, Severity::Warning);
        assert!(f[0].title.contains("Low") && f[0].detail.contains("The header is missing."));
        assert!(f[0].detail.contains("GET http://127.0.0.1:1/api/workspace"));
        assert_eq!(f[1].severity, Severity::Error);
        assert_eq!(
            (raw.zap["sys.serve"].low, raw.zap["sys.serve"].high),
            (1, 1)
        );
        assert!(plan("http://127.0.0.1:9", Path::new("C:\\r"), 2).contains("reportDir: \"C:/r\""));
    }
}

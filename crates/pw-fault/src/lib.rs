//! Fault points at Stitch call sites (reliability runs, ADR 0008; isolated verification E1).
//!
//! A caller places `pw_fault::point("<stitch>@<caller>#<endpoint>")?` just before it calls an
//! Endpoint through a Stitch (the key isolation policies use, ADR 0013). With no
//! rules installed this is one relaxed atomic load. A run installs rules (from `PW_FAULTS` at
//! startup or [`install`]) to make chosen Stitches fail, panic or stall, deterministically:
//!
//! ```text
//! PW_FAULTS="stitch.serve.workspace@sys.serve#ep.workspace.search=error@0.5;stitch.core.serve@sys.serve#ep.core.validate=delay:1500@1"
//! ```
//!
//! `rate` 0..=1 fires on a fixed schedule (call n fires when ⌊(n+1)·rate⌋ > ⌊n·rate⌋), so a run
//! is reproducible without randomness.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::RwLock;
use std::time::Duration;

/// Environment variable read by [`install_from_env`].
pub const ENV: &str = "PW_FAULTS";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The Stitch returns an error to its caller.
    Error,
    /// The Stitch panics (a crash inside the callee).
    Panic,
    /// The Stitch stalls for the given milliseconds, then proceeds.
    Delay(u64),
}

#[derive(Debug)]
struct Rule {
    point: String,
    kind: Kind,
    rate: f64,
    calls: AtomicU64,
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static RULES: RwLock<Vec<Rule>> = RwLock::new(Vec::new());

/// An injected failure, returned to the caller of the faulted Stitch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Injected {
    pub point: String,
}

impl std::fmt::Display for Injected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "injected fault at {}", self.point)
    }
}

impl std::error::Error for Injected {}

fn parse_rule(text: &str) -> Result<Rule, String> {
    let (point, rest) = text
        .split_once('=')
        .ok_or_else(|| format!("fault rule `{text}`: expected `<stitch>=<kind>[@rate]`"))?;
    let (kind, rate) = rest.split_once('@').unwrap_or((rest, "1"));
    let kind = match kind.trim() {
        "error" => Kind::Error,
        "panic" => Kind::Panic,
        k => match k.strip_prefix("delay:") {
            Some(ms) => Kind::Delay(
                ms.parse()
                    .map_err(|_| format!("fault rule `{text}`: bad delay `{ms}`"))?,
            ),
            None => return Err(format!("fault rule `{text}`: unknown kind `{k}`")),
        },
    };
    let rate: f64 = rate
        .trim()
        .parse()
        .map_err(|_| format!("fault rule `{text}`: bad rate `{rate}`"))?;
    if !(0.0..=1.0).contains(&rate) {
        return Err(format!("fault rule `{text}`: rate must be within 0..=1"));
    }
    Ok(Rule {
        point: point.trim().to_owned(),
        kind,
        rate,
        calls: AtomicU64::new(0),
    })
}

/// Replace the installed rules (`;`-separated). An empty spec removes every rule.
pub fn install(spec: &str) -> Result<(), String> {
    let rules = spec
        .split(';')
        .filter(|r| !r.trim().is_empty())
        .map(parse_rule)
        .collect::<Result<Vec<_>, _>>()?;
    let active = !rules.is_empty();
    *RULES.write().unwrap_or_else(|e| e.into_inner()) = rules;
    ACTIVE.store(active, Ordering::Release);
    Ok(())
}

/// Install rules from `PW_FAULTS`, if set.
pub fn install_from_env() -> Result<(), String> {
    match std::env::var(ENV) {
        Ok(spec) => install(&spec),
        Err(_) => Ok(()),
    }
}

fn fires(rate: f64, n: u64) -> bool {
    ((n + 1) as f64 * rate).floor() > (n as f64 * rate).floor()
}

/// A Stitch call site. Returns `Err` for an injected error, panics for an injected panic,
/// sleeps for an injected delay; otherwise does nothing.
pub fn point(id: &str) -> Result<(), Injected> {
    if !ACTIVE.load(Ordering::Acquire) {
        return Ok(());
    }
    let hit = {
        let rules = RULES.read().unwrap_or_else(|e| e.into_inner());
        rules.iter().find(|r| r.point == id).and_then(|r| {
            let n = r.calls.fetch_add(1, Ordering::Relaxed);
            fires(r.rate, n).then_some(r.kind)
        })
    };
    match hit {
        None => Ok(()),
        Some(Kind::Error) => Err(Injected {
            point: id.to_owned(),
        }),
        Some(Kind::Panic) => panic!("injected panic at {id}"),
        Some(Kind::Delay(ms)) => {
            std::thread::sleep(Duration::from_millis(ms));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // One test owns the global rules, so ordering between tests cannot interfere.
    #[test]
    fn rules_parse_fire_on_schedule_and_clear() {
        assert!(install("x=boom").unwrap_err().contains("unknown kind"));
        assert!(install("x=error@2").unwrap_err().contains("0..=1"));
        assert!(point("a").is_ok(), "no rules: nothing fires");

        install("a=error@0.5; b=delay:1@1").unwrap();
        let fired: Vec<bool> = (0..6).map(|_| point("a").is_err()).collect();
        assert_eq!(fired, [false, true, false, true, false, true]);
        assert!(point("b").is_ok() && point("c").is_ok());
        assert!(point("a").is_ok(), "call 6 of rate 0.5 does not fire");

        install("p=panic").unwrap();
        assert!(std::panic::catch_unwind(|| point("p")).is_err());
        install("").unwrap();
        assert!(point("a").is_ok() && point("p").is_ok());
    }
}

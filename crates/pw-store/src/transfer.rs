//! Tickets and window records (`docs/contracts/ui-workspace.md`, "Windows"): how one process hands
//! a running window something to show. A window tearing out a tab and `patchwork:show` both write a
//! ticket addressed to a window; it adopts the ticket from its inbox and acknowledges. Files, so
//! anything on the machine can reach a window with no connection to hold.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// How often a window republishes its record, and how old a record can be for it to count as live:
/// a window that was killed never retires it.
pub const HEARTBEAT: Duration = Duration::from_secs(1);
pub const LIVE_WITHIN: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ticket {
    pub id: String,
    /// `acf` (the render window: an ACF at a level, with a selection) or `code`.
    pub kind: String,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selection: Vec<String>,
    /// A code tab's unsaved text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    /// The window (process id) the tab was dropped on; `None`: a new window adopts it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<u32>,
    /// What the window says about it, when it isn't a moved tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What a window publishes so other windows can drop tabs on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowRecord {
    pub pid: u32,
    /// The top-level window handle (0 where the OS has none).
    pub hwnd: i64,
    /// The tab strip in physical screen pixels: x, y, width, height.
    pub rail: [i32; 4],
}

fn windows_dir(root: &Path) -> PathBuf {
    dir(root).join("windows")
}

/// Publish (or update) this window's record.
pub fn publish(root: &Path, r: &WindowRecord) -> Result<(), String> {
    let d = windows_dir(root);
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let path = d.join(format!("{}.json", r.pid));
    let tmp = d.join(format!("{}.tmp", r.pid));
    let text = serde_json::to_string(r).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Withdraw this window's record (it is closing).
pub fn retire(root: &Path, pid: u32) {
    let _ = std::fs::remove_file(windows_dir(root).join(format!("{pid}.json")));
}

/// Windows that published within [`LIVE_WITHIN`], most recently heard first. A killed window's
/// record stays behind, so age is the test, on any platform and with no process to ask.
pub fn live(root: &Path) -> Vec<WindowRecord> {
    let mut found: Vec<(SystemTime, WindowRecord)> = std::fs::read_dir(windows_dir(root))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let at = e.metadata().ok()?.modified().ok()?;
            let age = SystemTime::now().duration_since(at).unwrap_or_default();
            (age <= LIVE_WITHIN).then_some(())?;
            let r = serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()?;
            Some((at, r))
        })
        .collect();
    found.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    found.into_iter().map(|(_, r)| r).collect()
}

/// Every published window record (live or not: the caller checks liveness).
pub fn records(root: &Path) -> Vec<WindowRecord> {
    std::fs::read_dir(windows_dir(root))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok())
        .collect()
}

/// Tickets addressed to window `pid` that it has not acknowledged yet.
pub fn inbox(root: &Path, pid: u32) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir(root))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".ticket.json"))
        .filter(|p| !ack_path(p).exists())
        .filter(|p| read(p).is_ok_and(|t| t.to == Some(pid)))
        .collect();
    out.sort();
    out
}

/// Where tickets live: `.patchwork/transfers` in the primary root.
pub fn dir(root: &Path) -> PathBuf {
    root.join(".patchwork").join("transfers")
}

/// A fresh ticket id: 32 hex digits from the clock, the process and a counter.
pub fn new_id() -> String {
    use std::hash::{Hash, Hasher};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (nanos, std::process::id(), N.fetch_add(1, Ordering::Relaxed)).hash(&mut h);
    format!("{:016x}{:016x}", h.finish(), nanos as u64)
}

/// Write `t` durably (temporary file, then rename) and return its path.
pub fn write(root: &Path, t: &Ticket) -> Result<PathBuf, String> {
    let d = dir(root);
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let path = d.join(format!("{}.ticket.json", t.id));
    let tmp = d.join(format!("{}.tmp", t.id));
    let text = serde_json::to_string_pretty(t).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

pub fn read(path: &Path) -> Result<Ticket, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The acknowledgement the destination writes once it shows the document.
pub fn ack_path(ticket: &Path) -> PathBuf {
    ticket.with_extension("ack")
}

pub fn acknowledge(ticket: &Path) -> Result<(), String> {
    let ack = ack_path(ticket);
    std::fs::write(&ack, b"acknowledged").map_err(|e| format!("{}: {e}", ack.display()))
}

/// Remove a settled ticket and its acknowledgement.
pub fn discard(ticket: &Path) {
    let _ = std::fs::remove_file(ack_path(ticket));
    let _ = std::fs::remove_file(ticket);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_finds_the_tickets_addressed_to_it() {
        let root = std::env::temp_dir().join(format!("pw-inbox-{}", std::process::id()));
        let ticket = |to: Option<u32>| Ticket {
            id: new_id(),
            kind: "code".into(),
            path: "a.rs".into(),
            to,
            ..Ticket::default()
        };
        let mine = write(&root, &ticket(Some(9))).unwrap();
        write(&root, &ticket(Some(10))).unwrap();
        write(&root, &ticket(None)).unwrap();
        assert_eq!(inbox(&root, 9), std::slice::from_ref(&mine));
        acknowledge(&mine).unwrap();
        assert!(inbox(&root, 9).is_empty(), "acknowledged tickets are done");
        let r = WindowRecord {
            pid: 9,
            hwnd: 1,
            rail: [0, 0, 10, 10],
        };
        publish(&root, &r).unwrap();
        assert_eq!(records(&root), [r]);
        retire(&root, 9);
        assert!(records(&root).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_window_stops_counting_as_live_when_it_stops_publishing() {
        let root = std::env::temp_dir().join(format!("pw-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let r = WindowRecord {
            pid: 9,
            hwnd: 1,
            rail: [0, 0, 10, 10],
        };
        publish(&root, &r).unwrap();
        assert_eq!(live(&root), std::slice::from_ref(&r));
        // A record left by a killed window: there, and not live.
        let file = windows_dir(&root).join("9.json");
        let old = SystemTime::now() - LIVE_WITHIN * 2;
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(live(&root).is_empty());
        assert_eq!(records(&root).len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}

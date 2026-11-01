//! Document tab tear-out, ported from Nif Kit (`docs/contracts/ui-workspace.md`, "Windows"):
//! dragging a tab out of the window starts a **new PatchWork process** showing it. The tab is
//! captured into a ticket file under `.patchwork/transfers`; the new window adopts it and writes
//! an acknowledgement; only then does the source close its tab. If the new window never
//! acknowledges, the ticket expires and the tab stays where it was — nothing is lost.
//!
//! PatchWork's documents are files, so a ticket carries a path plus what is not on disk: the
//! ACF view's level and selection, or a code tab's unsaved text.
//!
//! Dropping a tab on **another PatchWork window's tab strip** moves it there instead: every
//! window publishes its strip's screen rectangle (`windows/<pid>.json`); the drop asks the OS
//! which top-level window is under the pointer ([`route_at`]) and addresses the ticket to that
//! window (`to`), which adopts it from its inbox. A drop on the source window, or elsewhere on
//! another PatchWork window, cancels; anywhere else opens a new window.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pw_store::workspace::Workspace;
use serde::{Deserialize, Serialize};

/// Transfers a window may have in flight.
pub const MAX_PENDING: usize = 16;
/// How long the source waits for the new window's acknowledgement.
pub const EXPIRES: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

/// Where a dropped tab goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Over the source window, or over another PatchWork window but not its tab strip.
    Cancel,
    /// Onto another PatchWork window's tab strip (its process id).
    Window(u32),
    /// Anywhere else: a new window at the drop point.
    NewWindow,
}

/// Pixels around a tab strip that still count as dropping on it.
const RAIL_MARGIN: i32 = 12;

/// Route a drop at `cursor` (physical screen px). `under`: the top-level window under the
/// cursor (0: none); `own`: the source window's; `records`: live PatchWork windows.
pub fn route_at(cursor: (i32, i32), under: i64, own: i64, records: &[WindowRecord]) -> Route {
    if under != 0 && under == own {
        return Route::Cancel;
    }
    match records.iter().find(|r| r.hwnd != 0 && r.hwnd == under) {
        Some(r) => {
            let [x, y, w, h] = r.rail;
            let on_rail = cursor.0 >= x - RAIL_MARGIN
                && cursor.0 < x + w + RAIL_MARGIN
                && cursor.1 >= y - RAIL_MARGIN
                && cursor.1 < y + h + RAIL_MARGIN;
            if on_rail && w > 0 && h > 0 {
                Route::Window(r.pid)
            } else {
                Route::Cancel
            }
        }
        None => Route::NewWindow,
    }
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

/// Start another PatchWork window on the same Work Space: with a ticket to adopt, and at a
/// screen position (physical px), when given.
pub fn spawn(ws: &Workspace, ticket: Option<&Path>, at: Option<(i32, i32)>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let target = ws
        .file
        .clone()
        .or_else(|| ws.primary().next().map(|r| r.path.clone()))
        .ok_or("the Work Space has no primary root")?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(target);
    if let Some(t) = ticket {
        cmd.arg("--transfer").arg(t);
    }
    if let Some((x, y)) = at {
        cmd.arg("--at").arg(format!("{x},{y}"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("could not start a new window: {e}"))
}

/// `--at x,y` → screen position.
pub fn parse_at(s: &str) -> Option<(i32, i32)> {
    let (x, y) = s.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tickets_round_trip_and_acknowledge() {
        let root = std::env::temp_dir().join(format!("pw-transfer-{}", std::process::id()));
        let t = Ticket {
            id: new_id(),
            kind: "code".into(),
            path: "crates/x/src/lib.rs".into(),
            focus: None,
            selection: vec![],
            draft: Some("fn main() {}\n".into()),
            to: Some(7),
        };
        let p = write(&root, &t).unwrap();
        assert_eq!(read(&p).unwrap(), t);
        assert!(!ack_path(&p).exists());
        acknowledge(&p).unwrap();
        assert!(ack_path(&p).exists());
        discard(&p);
        assert!(!p.exists() && !ack_path(&p).exists());
        assert_ne!(new_id(), new_id());
        assert_eq!(parse_at("12,-40"), Some((12, -40)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn drops_route_to_a_window_tab_strip_a_new_window_or_nowhere() {
        let other = WindowRecord {
            pid: 42,
            hwnd: 900,
            rail: [100, 50, 400, 30],
        };
        let records = [other];
        // On the other window's tab strip (or just beside it): move there.
        assert_eq!(route_at((150, 60), 900, 500, &records), Route::Window(42));
        assert_eq!(route_at((95, 45), 900, 500, &records), Route::Window(42));
        // On that window but far from its strip: nothing happens.
        assert_eq!(route_at((150, 400), 900, 500, &records), Route::Cancel);
        // On the source window itself: nothing happens.
        assert_eq!(route_at((150, 60), 500, 500, &records), Route::Cancel);
        // On the desktop or another program: a new window.
        assert_eq!(route_at((150, 60), 0, 500, &records), Route::NewWindow);
        assert_eq!(route_at((150, 60), 777, 500, &records), Route::NewWindow);
    }

    #[test]
    fn a_window_finds_the_tickets_addressed_to_it() {
        let root = std::env::temp_dir().join(format!("pw-inbox-{}", std::process::id()));
        let ticket = |to: Option<u32>| Ticket {
            id: new_id(),
            kind: "code".into(),
            path: "a.rs".into(),
            focus: None,
            selection: vec![],
            draft: None,
            to,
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
}

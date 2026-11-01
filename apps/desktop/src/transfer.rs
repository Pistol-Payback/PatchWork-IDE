//! Document tab tear-out, ported from Nif Kit (`docs/contracts/ui-workspace.md`, "Windows"):
//! dragging a tab out of the window starts a **new PatchWork process** showing it. The tab is
//! captured into a ticket file under `.patchwork/transfers`; the new window adopts it and writes
//! an acknowledgement; only then does the source close its tab. If the new window never
//! acknowledges, the ticket expires and the tab stays where it was — nothing is lost.
//!
//! PatchWork's documents are files, so a ticket carries a path plus what is not on disk: the
//! ACF view's level and selection, or a code tab's unsaved text.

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
}

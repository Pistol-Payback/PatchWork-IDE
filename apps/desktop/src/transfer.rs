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

use std::path::Path;
use std::time::Duration;

pub use pw_store::transfer::*;
use pw_store::workspace::Workspace;

/// Transfers a window may have in flight.
pub const MAX_PENDING: usize = 16;
/// How long the source waits for the new window's acknowledgement.
pub const EXPIRES: Duration = Duration::from_secs(60);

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
            draft: Some("fn main() {}\n".into()),
            to: Some(7),
            ..Ticket::default()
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
}

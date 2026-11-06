//! The change log beside an ACF (L1, owner decision 2026-11-02): every edit the session table
//! saves is appended to `<name>.changes.jsonl` next to the file, one JSON object per line, as
//! semantic changes by stable key (a block added or removed, its name, type, fields, links;
//! the roots), who made it and, when given, why. An AI reads it to learn what the user wants
//! changed. The ACF stays state; the log is history and intent, append-only so it merges
//! cleanly (`merge=union`). Each entry records the ACF's fingerprint after the save, so a file
//! changed outside PatchWork is noticed and recorded, with its difference when the previous
//! state is known and as unknown otherwise. Bounded: an entry holds at most
//! [`MAX_CHANGES`] changes (more is `truncated`), a field value at most [`MAX_VALUE`] bytes, and
//! a log past [`MAX_LOG_BYTES`] is rotated to `<name>.changes.old.jsonl`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use pw_core::document::Document;
use pw_core::view::BlockRef;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const LOG_VERSION: u32 = 1;
/// Changes one entry lists; the rest are counted as `truncated`.
pub const MAX_CHANGES: usize = 200;
/// A field value longer than this (as JSON) is recorded as its length only.
pub const MAX_VALUE: usize = 2048;
/// A log larger than this is rotated before the next entry.
pub const MAX_LOG_BYTES: u64 = 4 << 20;
/// Entries [`read`] returns at most.
pub const MAX_READ: usize = 10_000;

/// Who made a change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "camelCase")]
pub enum Actor {
    /// The user, in the desktop.
    User,
    /// A PatchScript run's Apply (its action id or file).
    Script(String),
    /// A registered function called by the CLI or an agent (`acf:set`, …).
    Call(String),
    /// Seen on disk, made by something that does not log (a text editor, `git checkout`).
    Outside,
}

/// One semantic change, by stable key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Change {
    Added {
        key: String,
        #[serde(rename = "type")]
        ty: String,
    },
    Removed {
        key: String,
        #[serde(rename = "type")]
        ty: String,
    },
    Renamed {
        key: String,
        from: Option<String>,
        to: Option<String>,
    },
    Retyped {
        key: String,
        from: String,
        to: String,
    },
    Field {
        key: String,
        field: String,
        from: Option<Value>,
        to: Option<Value>,
    },
    Links {
        key: String,
        label: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        added: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        removed: Vec<String>,
    },
    Roots {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        added: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        removed: Vec<String>,
    },
    /// The ACF moved (M1), by identity: an entry as intent before anything moves
    /// (`done: false`) and one as done after (`done: true`).
    Moved {
        from: String,
        to: String,
        done: bool,
    },
    /// The ACF was copied from another (M1); a copy's log starts here.
    Copied { from: String },
}

/// One line of the log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub v: u32,
    /// Milliseconds since the Unix epoch.
    pub at: u64,
    pub actor: Actor,
    /// The session's revision before and after (0, 0 for a change seen from outside).
    pub revision: (u64, u64),
    /// The ACF's fingerprint after the change.
    pub fingerprint: String,
    pub changes: Vec<Change>,
    /// Changes beyond [`MAX_CHANGES`] (left out).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub truncated: usize,
    /// For a change seen from outside with no previous state to compare: what changed is not
    /// known, only that the file did.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unknown: bool,
    /// Why, in the actor's words, when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// `a.acf` → `a.changes.jsonl` beside it ([`crate::siblings::change_log`]).
pub fn log_path(acf: &Path) -> PathBuf {
    crate::siblings::change_log(acf)
}

fn old_path(acf: &Path) -> PathBuf {
    crate::siblings::rotated_change_log(acf)
}

/// A fingerprint as the log writes it.
pub fn fingerprint_text(fp: u64) -> String {
    format!("{fp:016x}")
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn bounded(v: Option<&Value>) -> Option<Value> {
    let v = v?;
    let len = v.to_string().len();
    Some(if len > MAX_VALUE {
        serde_json::json!({ "omitted": true, "bytes": len })
    } else {
        v.clone()
    })
}

/// What changed from `before` to `after`, by key, in `after`'s block order (removals first);
/// at most [`MAX_CHANGES`], with the count left out.
pub fn diff(before: &Document, after: &Document) -> (Vec<Change>, usize) {
    let old: BTreeMap<&str, BlockRef<'_>> = before.blocks().map(|b| (b.id, b)).collect();
    let new: BTreeMap<&str, BlockRef<'_>> = after.blocks().map(|b| (b.id, b)).collect();
    let mut out = Vec::new();
    for b in before.blocks() {
        if !new.contains_key(b.id) {
            out.push(Change::Removed {
                key: b.id.to_owned(),
                ty: b.ty.to_owned(),
            });
        }
    }
    for b in after.blocks() {
        let Some(o) = old.get(b.id) else {
            out.push(Change::Added {
                key: b.id.to_owned(),
                ty: b.ty.to_owned(),
            });
            continue;
        };
        if o.name != b.name {
            out.push(Change::Renamed {
                key: b.id.to_owned(),
                from: o.name.map(str::to_owned),
                to: b.name.map(str::to_owned),
            });
        }
        if o.ty != b.ty {
            out.push(Change::Retyped {
                key: b.id.to_owned(),
                from: o.ty.to_owned(),
                to: b.ty.to_owned(),
            });
        }
        let fields: std::collections::BTreeSet<&str> =
            o.fields.keys().chain(b.fields.keys()).collect();
        for f in fields {
            if o.fields.get(f) != b.fields.get(f) {
                out.push(Change::Field {
                    key: b.id.to_owned(),
                    field: f.to_owned(),
                    from: bounded(o.fields.get(f).map(|v| v.to_json()).as_ref()),
                    to: bounded(b.fields.get(f).map(|v| v.to_json()).as_ref()),
                });
            }
        }
        let labels: std::collections::BTreeSet<&str> =
            o.links.keys().chain(b.links.keys()).collect();
        for l in labels {
            let was = o.links.get(l).map(|t| t.to_vec()).unwrap_or_default();
            let is = b.links.get(l).map(|t| t.to_vec()).unwrap_or_default();
            let added: Vec<String> = is.iter().filter(|t| !was.contains(t)).cloned().collect();
            let removed: Vec<String> = was.iter().filter(|t| !is.contains(t)).cloned().collect();
            if !added.is_empty() || !removed.is_empty() {
                out.push(Change::Links {
                    key: b.id.to_owned(),
                    label: l.to_owned(),
                    added,
                    removed,
                });
            }
        }
    }
    let (was, is) = (before.roots(), after.roots());
    let added: Vec<String> = is
        .iter()
        .filter(|r| !was.contains(r))
        .map(|r| (*r).to_owned())
        .collect();
    let removed: Vec<String> = was
        .iter()
        .filter(|r| !is.contains(r))
        .map(|r| (*r).to_owned())
        .collect();
    if !added.is_empty() || !removed.is_empty() {
        out.push(Change::Roots { added, removed });
    }
    let cut = out.len().saturating_sub(MAX_CHANGES);
    out.truncate(MAX_CHANGES);
    (out, cut)
}

/// Append `entry` to `acf`'s log, rotating a log past [`MAX_LOG_BYTES`] first.
pub fn append(acf: &Path, entry: &Entry) -> Result<(), String> {
    let path = log_path(acf);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
        std::fs::rename(&path, old_path(acf)).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let mut line = serde_json::to_string(entry).map_err(|e| e.to_string())?;
    line.push('\n');
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| f.write_all(line.as_bytes()))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The fingerprint the log's last entry recorded; `None` when there is no log (or no entry).
pub fn last_fingerprint(acf: &Path) -> Option<String> {
    let text = std::fs::read_to_string(log_path(acf)).ok()?;
    let last = text.lines().rev().find(|l| !l.trim().is_empty())?;
    serde_json::from_str::<Entry>(last)
        .ok()
        .map(|e| e.fingerprint)
}

/// The log's entries, oldest first, at most `max` (the newest kept); `true` when some were
/// left out. Lines that do not parse are skipped and counted in the second number.
pub fn read(acf: &Path, max: usize) -> (Vec<Entry>, bool, usize) {
    let Ok(text) = std::fs::read_to_string(log_path(acf)) else {
        return (Vec::new(), false, 0);
    };
    let mut bad = 0;
    let mut out: Vec<Entry> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| match serde_json::from_str(l) {
            Ok(e) => Some(e),
            Err(_) => {
                bad += 1;
                None
            }
        })
        .collect();
    let max = max.min(MAX_READ);
    let cut = out.len() > max;
    if cut {
        out.drain(..out.len() - max);
    }
    (out, cut, bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acf(json: serde_json::Value) -> Document {
        let draft: pw_core::acf::ConceptFile = serde_json::from_value(json).unwrap();
        draft
            .document(&pw_core::registry::Registry::empty())
            .unwrap()
    }

    #[test]
    fn a_diff_names_each_change_by_key() {
        let before = acf(
            serde_json::json!({ "schemaVersion": 1, "roots": ["a"], "blocks": [
            { "id": "a", "type": "t", "name": "A", "fields": { "x": 1 }, "links": { "children": ["b"] } },
            { "id": "b", "type": "t" },
            { "id": "gone", "type": "u" } ] }),
        );
        let after = acf(
            serde_json::json!({ "schemaVersion": 1, "roots": ["a", "c"], "blocks": [
            { "id": "a", "type": "t", "name": "A2", "fields": { "x": 2, "y": "new" }, "links": { "children": ["c"] } },
            { "id": "b", "type": "t2" },
            { "id": "c", "type": "t" } ] }),
        );
        let (changes, cut) = diff(&before, &after);
        assert_eq!(cut, 0);
        let text = serde_json::to_string(&changes).unwrap();
        for want in [
            r#"{"op":"removed","key":"gone","type":"u"}"#,
            r#"{"op":"renamed","key":"a","from":"A","to":"A2"}"#,
            r#"{"op":"field","key":"a","field":"x","from":1,"to":2}"#,
            r#"{"op":"field","key":"a","field":"y","from":null,"to":"new"}"#,
            r#"{"op":"links","key":"a","label":"children","added":["c"],"removed":["b"]}"#,
            r#"{"op":"retyped","key":"b","from":"t","to":"t2"}"#,
            r#"{"op":"added","key":"c","type":"t"}"#,
            r#"{"op":"roots","added":["c"]}"#,
        ] {
            assert!(text.contains(want), "{want}: {text}");
        }
    }

    #[test]
    fn the_log_appends_reads_and_rotates() {
        let dir = std::env::temp_dir().join(format!("pw-changes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("arch.acf");
        assert_eq!(log_path(&file), dir.join("arch.changes.jsonl"));
        assert_eq!(last_fingerprint(&file), None);
        let entry = |fp: &str| Entry {
            v: LOG_VERSION,
            at: now_ms(),
            actor: Actor::Call("acf:set".into()),
            revision: (0, 1),
            fingerprint: fp.into(),
            changes: vec![Change::Added {
                key: "k".into(),
                ty: "t".into(),
            }],
            truncated: 0,
            unknown: false,
            note: Some("why".into()),
        };
        append(&file, &entry("01")).unwrap();
        append(&file, &entry("02")).unwrap();
        assert_eq!(last_fingerprint(&file).as_deref(), Some("02"));
        let (all, cut, bad) = read(&file, 1);
        assert_eq!((all.len(), cut, bad), (1, true, 0));
        assert_eq!(all[0], entry("02").clone_with_at(all[0].at));
        // One JSON object per line, readable without PatchWork.
        let text = std::fs::read_to_string(log_path(&file)).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.lines().all(|l| l.starts_with(r#"{"v":1,"#)), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    impl Entry {
        fn clone_with_at(mut self, at: u64) -> Entry {
            self.at = at;
            self
        }
    }
}

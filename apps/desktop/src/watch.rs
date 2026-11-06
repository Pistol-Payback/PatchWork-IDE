//! Live activity, phase A3 (`docs/design/live-activity.md`): watch the primary root's source
//! files and, once a batch of changes has settled, re-cut only the crates that own them, diff
//! the items and calls, attribute them to Systems and Stitches, and hand the result to the
//! session. Polling (no OS notifications yet): every file's modification time and length,
//! bounded by the file listing's limit. The heavy work runs outside the session lock.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{AppHandle, Emitter};

use crate::session::{code_files, map_code, root_files, FileMeta, Session};

const POLL: Duration = Duration::from_millis(400);

/// Files whose changes count: source code and manifests.
fn watched(rel: &str) -> bool {
    pw_isolate::code::is_source(rel) || rel.ends_with("Cargo.toml")
}

fn meta(path: &std::path::Path) -> Option<FileMeta> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok(), m.len()))
}

/// Batches file changes: a batch is released once a poll sees no further change.
#[derive(Default)]
pub struct Settle {
    seen: Option<HashMap<String, Option<FileMeta>>>,
    pending: BTreeSet<String>,
}

impl Settle {
    /// Feed one poll's files; returns the settled batch of changed files, if any.
    pub fn poll(&mut self, now: HashMap<String, Option<FileMeta>>) -> Option<Vec<String>> {
        let prev = self.seen.replace(now.clone())?;
        let changed: Vec<String> = now
            .iter()
            .filter(|(k, v)| prev.get(*k) != Some(v))
            .map(|(k, _)| k.clone())
            .chain(prev.keys().filter(|k| !now.contains_key(*k)).cloned())
            .collect();
        if !changed.is_empty() {
            // Still changing: wait for a quiet poll.
            self.pending.extend(changed);
            return None;
        }
        if self.pending.is_empty() {
            return None;
        }
        Some(std::mem::take(&mut self.pending).into_iter().collect())
    }
}

pub fn run(session: Arc<Mutex<Session>>, app: AppHandle) {
    let mut settle = Settle::default();
    while !crate::render::STOP.load(Ordering::Relaxed) {
        std::thread::sleep(POLL);
        // An opened ACF waiting for its code (F1): mapped here, off the session lock.
        let request = {
            let mut s = session.lock().unwrap();
            s.map_request
                .take()
                .map(|r| (r, s.ws.clone(), s.loaded.registry.clone()))
        };
        if let Some((r, ws, reg)) = request {
            let mapped = map_code(&ws, &reg, &r.acf, Some(&r.path), None);
            let p = session.lock().unwrap().adopt_mapping(r.generation, mapped);
            if let Some(p) = p {
                let _ = app.emit("patch", p);
            }
            continue;
        }
        let (ws, path, doc, reg) = {
            let s = session.lock().unwrap();
            (
                s.ws.clone(),
                s.doc.as_ref().map(|d| d.path.clone()),
                s.doc.as_ref().map(|d| d.acf.clone()),
                s.loaded.registry.clone(),
            )
        };
        // The code the open ACF describes: its roots and those its claims name.
        let (files, _, parts) =
            code_files(&ws, path.as_deref(), doc.as_ref().map(|d| (&**d, &reg)));
        if parts.is_empty() {
            continue;
        }
        let now: HashMap<String, Option<FileMeta>> = files
            .iter()
            .filter(|f| watched(&f.rel))
            .map(|f| (f.rel.clone(), meta(&f.abs)))
            .collect();
        let Some(batch) = settle.poll(now) else {
            continue;
        };
        let (old, acf, reg) = {
            let s = session.lock().unwrap();
            let old = s.facts.borrow().clone();
            (
                old,
                s.doc.as_ref().map(|d| d.acf.clone()),
                s.loaded.registry.clone(),
            )
        };
        let (Some(old), Some(acf)) = (old, acf) else {
            continue;
        };
        // The header's activity line while the change is re-cut and attributed.
        let begin = session
            .lock()
            .unwrap()
            .begin_work("code", "Analysing code changes");
        let _ = app.emit("patch", begin);
        let Ok(new) = pw_index::workspace_facts_update(&root_files(&parts), &old, &batch) else {
            let end = session.lock().unwrap().end_work("code");
            let _ = app.emit("patch", end);
            continue;
        };
        let changes = pw_index::diff(&old, &new, &batch);
        let m = map_code(&ws, &reg, &acf, path.as_deref(), Some(&new)).map(|(m, _)| m);
        let touches = m
            .as_ref()
            .map(|m| pw_isolate::code::attribute(&acf, &reg, m, &changes))
            .unwrap_or_default();
        // Blast radius: what the changed items could affect through their callers.
        let changed: Vec<String> = changes
            .items
            .iter()
            .map(|i| i.path.clone())
            .chain(changes.calls.iter().map(|c| c.from.clone()))
            .collect();
        let blast = m
            .as_ref()
            .map(|m| {
                let input = pw_impact::Input {
                    acf: &acf,
                    membership: m,
                    facts: &new,
                    contracts_dir: None,
                };
                pw_impact::blast_radius(&input, &changed)
            })
            .unwrap_or_default();
        let p = {
            let mut s = session.lock().unwrap();
            let mut p = s.adopt_code(new, m, touches, blast);
            p.extend(s.end_work("code"));
            p
        };
        let _ = app.emit("patch", p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_batch_is_released_once_a_poll_sees_no_change() {
        let at = |len: u64| Some((None, len));
        let files = |a: u64, b: Option<u64>| {
            let mut m = HashMap::new();
            m.insert("a.rs".to_owned(), at(a));
            if let Some(b) = b {
                m.insert("b.rs".to_owned(), at(b));
            }
            m
        };
        let mut s = Settle::default();
        assert_eq!(s.poll(files(1, None)), None, "first poll is the baseline");
        assert_eq!(s.poll(files(2, Some(1))), None, "changing: wait");
        assert_eq!(s.poll(files(3, Some(1))), None, "still changing");
        assert_eq!(
            s.poll(files(3, Some(1))),
            Some(vec!["a.rs".to_owned(), "b.rs".to_owned()]),
            "settled: one batch with both files"
        );
        assert_eq!(s.poll(files(3, Some(1))), None, "nothing new");
        assert_eq!(s.poll(files(3, None)), None, "a deleted file is a change");
        assert_eq!(s.poll(files(3, None)), Some(vec!["b.rs".to_owned()]));
    }
}

//! What a renderer shows in place of a file: the file with its unapplied edits (ADR 0035). Only a
//! renderer's reads see this, so an unapplied edit reaches nothing that writes.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use pw_core::document::Document;

/// The file on show and its snapshot: one, so this stays bounded.
static SHOWN: Mutex<Option<(PathBuf, Arc<Document>)>> = Mutex::new(None);

fn plain(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Show `doc` in place of the file at `path`.
pub fn show(path: &Path, doc: Arc<Document>) {
    if let Ok(mut shown) = SHOWN.lock() {
        *shown = Some((plain(path), doc));
    }
}

/// Show files as they are.
pub fn clear() {
    if let Ok(mut shown) = SHOWN.lock() {
        *shown = None;
    }
}

/// The snapshot on show in place of `path`, if there is one.
pub fn of(path: &Path) -> Option<Arc<Document>> {
    let shown = SHOWN.lock().ok()?;
    let (at, doc) = shown.as_ref()?;
    (*at == plain(path)).then(|| Arc::clone(doc))
}

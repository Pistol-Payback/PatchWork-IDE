//! Admission of native code (ADR 0017): a plugin's library loads only if the user allowed its
//! exact bytes. The decisions are PatchWork's, stored in the user's data — never in the plugin's
//! folder, so copying a plugin cannot authorise it — and changed bytes need deciding again.
//! Agents never decide: only the user's own command (`patchwork plugins allow`) or the
//! desktop's Allow button writes an `allow`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Entries kept (bounded).
pub const MAX_ENTRIES: usize = 1024;
/// The largest library hashed.
pub const MAX_LIBRARY_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    Allow,
    Deny,
}

/// One decision: a plugin's library, by its exact bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub plugin: String,
    pub library: PathBuf,
    pub sha256: String,
    pub bytes: u64,
    pub decision: Decision,
    /// Seconds since the Unix epoch.
    pub at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    pub entries: Vec<Entry>,
}

/// PatchWork's folder in the user's data: `PW_DATA_DIR`, else `%APPDATA%\PatchWork` (Windows),
/// `$XDG_CONFIG_HOME/patchwork` or `~/.config/patchwork`.
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("PW_DATA_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(d);
    }
    if cfg!(windows) {
        if let Some(a) = std::env::var_os("APPDATA") {
            return PathBuf::from(a).join("PatchWork");
        }
    }
    if let Some(x) = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()) {
        return PathBuf::from(x).join("patchwork");
    }
    std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join(".config/patchwork"))
        .unwrap_or_else(|| PathBuf::from(".patchwork-user"))
}

pub fn store_file() -> PathBuf {
    store_file_in(&data_dir())
}

/// The store file inside a given data folder (a test copy's own store, ADR 0018).
pub fn store_file_in(dir: &Path) -> PathBuf {
    dir.join("plugin-admission.json")
}

/// Where allowed libraries are copied before loading, named by their hash: the built file is
/// never held open, so rebuilding a plugin is not blocked by the running app.
pub fn cache_dir() -> PathBuf {
    data_dir().join("native-cache")
}

/// The file's SHA-256 (hex) and length, bounded by [`MAX_LIBRARY_BYTES`].
pub fn fingerprint(path: &Path) -> Result<(String, u64), String> {
    let len = std::fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if len > MAX_LIBRARY_BYTES {
        return Err(format!(
            "{}: {len} bytes exceeds the {MAX_LIBRARY_BYTES}-byte limit",
            path.display()
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let hex: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((hex, len))
}

impl Store {
    pub fn load() -> Store {
        Store::load_from(&data_dir())
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&data_dir())
    }

    /// The store of a given data folder (a test copy's own; never the user's by accident).
    pub fn load_from(dir: &Path) -> Store {
        std::fs::read_to_string(store_file_in(dir))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save_to(&self, dir: &Path) -> Result<(), String> {
        let f = store_file_in(dir);
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&f, text).map_err(|e| format!("{}: {e}", f.display()))
    }

    /// The decision for this plugin's library with exactly these bytes, if any.
    pub fn decision(&self, plugin: &str, sha256: &str) -> Option<Decision> {
        self.entries
            .iter()
            .rev()
            .find(|e| e.plugin == plugin && e.sha256 == sha256)
            .map(|e| e.decision)
    }

    /// Record a decision for a library as it is now (replacing one for the same bytes).
    pub fn decide(
        &mut self,
        plugin: &str,
        library: &Path,
        decision: Decision,
    ) -> Result<Entry, String> {
        let (sha256, bytes) = fingerprint(library)?;
        self.entries
            .retain(|e| !(e.plugin == plugin && e.sha256 == sha256));
        let entry = Entry {
            plugin: plugin.to_owned(),
            library: library.to_path_buf(),
            sha256,
            bytes,
            decision,
            at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
        };
        self.entries.push(entry.clone());
        let extra = self.entries.len().saturating_sub(MAX_ENTRIES);
        self.entries.drain(..extra);
        Ok(entry)
    }
}

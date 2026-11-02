//! Autosave backups (Nif Kit's autosave): every `autosaveMinutes` the desktop writes a
//! versioned copy of each code tab with unsaved changes into the data folder's `backups`. A
//! backup never overwrites the file it copies and never marks it saved. Bounded: drafts over
//! [`MAX_BYTES`] are refused and each file keeps its newest [`KEEP`] backups.

use std::path::{Path, PathBuf};

/// The backups folder inside the data folder.
pub const DIR: &str = "backups";
/// Backups kept per file, newest first.
pub const KEEP: usize = 10;
/// The largest draft backed up.
pub const MAX_BYTES: usize = 16 * 1024 * 1024;

/// The folder holding `source`'s backups: its file name and a hash of its whole path, so two
/// files with one name never share a folder.
pub fn folder(data: &Path, source: &Path) -> PathBuf {
    // FNV-1a over the path's text: stable across runs, unlike `DefaultHasher`.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in source.to_string_lossy().bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    let name: String = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || ".-_".contains(c) {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    data.join(DIR).join(format!("{name}-{h:016x}"))
}

/// Write `text` as a new backup of `source` (stamped `at`, seconds since the Unix epoch) and
/// drop all but the newest [`KEEP`]: the backup's path.
pub fn write(data: &Path, source: &Path, text: &str, at: u64) -> Result<PathBuf, String> {
    if text.len() > MAX_BYTES {
        return Err(format!(
            "{}: {} bytes exceeds the {MAX_BYTES}-byte backup limit",
            source.display(),
            text.len()
        ));
    }
    let dir = folder(data, source);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut file = dir.join(format!("{at}.bak"));
    let mut n = 1;
    while file.exists() {
        file = dir.join(format!("{at}-{n}.bak"));
        n += 1;
    }
    std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    // The source's path beside its backups, so they can be found again by hand.
    let _ = std::fs::write(dir.join("source.txt"), source.to_string_lossy().as_bytes());
    for old in list(&dir).into_iter().skip(KEEP) {
        let _ = std::fs::remove_file(old);
    }
    Ok(file)
}

/// `dir`'s backups, newest first.
pub fn list(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "bak"))
        .map(|p| {
            let t = std::fs::metadata(&p)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            (t, p)
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    files.into_iter().map(|(_, p)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backups_are_versioned_bounded_and_never_touch_the_source() {
        let data = std::env::temp_dir().join(format!("pw-backups-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let source = data.join("src").join("main.rs");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, "saved").unwrap();
        let other = data.join("other").join("main.rs");
        assert_ne!(folder(&data, &source), folder(&data, &other));
        for i in 0..(KEEP as u64 + 3) {
            write(&data, &source, &format!("draft {i}"), 1_000).unwrap();
        }
        let kept = list(&folder(&data, &source));
        let saved = std::fs::read_to_string(&source).unwrap();
        let big = write(&data, &source, &"x".repeat(MAX_BYTES + 1), 2_000);
        let _ = std::fs::remove_dir_all(&data);
        assert_eq!(kept.len(), KEEP);
        assert_eq!(saved, "saved", "the source is never written");
        assert!(big.is_err());
    }
}

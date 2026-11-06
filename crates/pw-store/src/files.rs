//! Reading and saving text files of a Work Space for the editor (`Stitch_ReadFile`,
//! `Stitch_WriteFile`). Bytes are returned and written exactly (`workspace.bytes-canonical`);
//! a save names the content it was based on and is refused if the file changed on disk since
//! (`workspace.optimistic-concurrency`); reference roots are never written
//! (`workspace.references-read-only`). The revisioned store will sit behind the same calls.

use std::path::{Path, PathBuf};

use crate::workspace::{Role, Workspace};

/// Files larger than this are not opened as text.
pub const MAX_TEXT_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextFile {
    pub path: PathBuf,
    /// Id of the owning root.
    pub root: String,
    /// Root-relative, `/`-separated.
    pub rel: String,
    pub text: String,
    /// In a reference root (or a root marked read-only): never written.
    pub read_only: bool,
    /// Fingerprint of the bytes read; a save must name it.
    pub base: u64,
}

/// FNV-1a 64 over the exact bytes: identifies a file's content between read and save.
pub fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn owner<'a>(ws: &'a Workspace, path: &Path) -> Result<&'a crate::workspace::Root, String> {
    ws.owner_of(path)
        .or_else(|| path.canonicalize().ok().and_then(|p| ws.owner_of(&p)))
        .or_else(|| ws.top_of(path))
        .ok_or_else(|| format!("{} is outside the Work Space", path.display()))
}

/// Read a UTF-8 text file in some root of the Work Space. A binary ACF reads as its text outline,
/// read-only (ADR 0019): `base` stays the fingerprint of the file's bytes.
pub fn read_file(ws: &Workspace, path: &Path) -> Result<TextFile, String> {
    let root = owner(ws, path)?;
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a file", path.display()));
    }
    if meta.len() > MAX_TEXT_BYTES {
        return Err(format!(
            "{} is {} bytes; the editor opens text files up to {MAX_TEXT_BYTES} bytes",
            path.display(),
            meta.len()
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let base = fingerprint(&bytes);
    let projected = pw_core::encoding::is_binary(&bytes);
    let text = if projected {
        let acf =
            pw_core::encoding::read_acf(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        pw_core::edit::outline(&acf, MAX_TEXT_BYTES as usize)
    } else {
        if bytes[..bytes.len().min(8000)].contains(&0) {
            return Err(format!("{} is a binary file", path.display()));
        }
        String::from_utf8(bytes).map_err(|_| {
            format!(
                "{} is not UTF-8 text; it is not opened so it cannot be re-encoded on save",
                path.display()
            )
        })?
    };
    let rel = path
        .strip_prefix(&root.path)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    Ok(TextFile {
        path: path.to_path_buf(),
        root: root.id.clone(),
        rel,
        text,
        read_only: projected || root.read_only || root.role == Role::Reference,
        base,
    })
}

/// Save `text` over a file read with fingerprint `base`. Refused for read-only roots and when
/// the file on disk no longer has fingerprint `base` (changed elsewhere). Under the file's save
/// lock (P1's, shared with ACF saves: two saves of one file never both pass the base check),
/// written to a temporary file private to this process and renamed into place. Returns the new
/// fingerprint.
///
/// A write over a region a pending influence proposal anchors (ADR 0022) is refused unless
/// `considered` names that proposal's current revision ([`crate::influence::admit`]). `actor` is
/// who saved, for the save log.
pub fn write_file(
    ws: &Workspace,
    path: &Path,
    text: &str,
    base: u64,
    considered: &[crate::influence::Consideration],
    actor: &str,
) -> Result<Saved, String> {
    let root = owner(ws, path)?;
    if root.read_only || root.role == Role::Reference {
        return Err(format!(
            "{} is in the read-only reference root `{}`",
            path.display(),
            root.id
        ));
    }
    let _lock = crate::mount::SaveLock::take(path)?;
    let current = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if fingerprint(&current) != base {
        return Err(format!(
            "conflict: {} changed on disk since it was opened; reopen it to see the change",
            path.display()
        ));
    }
    // Lock order: this file's save lock, then (reading only) the edits ACF. A configured edits
    // ACF that is missing refuses the write (influence state unavailable).
    let all = crate::influence::proposals(ws)?;
    let notes = crate::influence::admit(
        &all,
        &ws.acf_identity(path),
        &String::from_utf8_lossy(&current),
        text,
        considered,
        None,
    )?;
    replace_locked(path, text)?;
    // The save log tells this write from an outside one (ADR 0022 D10 layer 2, D13).
    if ws.edits.is_some() {
        let entry = crate::influence::SaveEntry {
            path: ws.acf_identity(path),
            before: crate::influence::digest(&current),
            after: crate::influence::digest(text.as_bytes()),
            actor: actor.to_owned(),
            channel: "direct".into(),
            at: crate::influence::utc(crate::changes::now_ms()),
        };
        if let Err(e) = crate::influence::log_save(ws, &entry) {
            eprintln!("[influence] the save log was not written: {e}");
        }
    }
    Ok(Saved {
        fingerprint: fingerprint(text.as_bytes()),
        notes,
    })
}

/// What [`write_file`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub fingerprint: u64,
    /// Pending proposals on the file that no longer locate (reattach or reject them).
    pub notes: Vec<String>,
}

/// Replace `path`'s bytes with `text` through a temporary file private to this process and a
/// rename. The caller holds the file's save lock.
pub(crate) fn replace_locked(path: &Path, text: &str) -> Result<(), String> {
    replace_bytes_locked(path, text.as_bytes())
}

/// [`replace_locked`] for bytes. The caller holds the file's save lock
/// ([`crate::mount::SaveLock`]).
pub fn replace_bytes_locked(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let text = bytes;
    let name = path
        .file_name()
        .ok_or_else(|| format!("{} has no file name", path.display()))?;
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = path.with_file_name(format!(
        ".{}.{}-{}.patchwork-save",
        name.to_string_lossy(),
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway Work Space: primary root `.` and a reference root `ref`.
    fn scratch(name: &str) -> (PathBuf, Workspace) {
        let dir =
            std::env::temp_dir().join(format!("pw-store-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ref")).unwrap();
        std::fs::write(
            dir.join(crate::workspace::FILE_NAME),
            r#"{ "workspaceVersion": 1, "name": "T", "roots": [
                { "id": "main", "path": ".", "role": "primary", "exclude": ["ref"] },
                { "id": "ref", "path": "ref", "role": "reference" } ] }"#,
        )
        .unwrap();
        let ws = Workspace::discover(&dir);
        assert!(ws.problems.is_empty(), "{:?}", ws.problems);
        let dir = ws.primary().next().unwrap().path.clone();
        (dir, ws)
    }

    #[test]
    fn save_round_trips_exact_bytes_and_refuses_stale_bases() {
        let (dir, ws) = scratch("save");
        let path = dir.join("a.txt");
        std::fs::write(&path, "one\r\ntwo\r\n").unwrap();
        let f = read_file(&ws, &path).unwrap();
        assert_eq!((f.rel.as_str(), f.read_only), ("a.txt", false));
        assert_eq!(f.text, "one\r\ntwo\r\n", "line endings preserved");
        let next = write_file(&ws, &path, "one\r\nTWO\r\n", f.base, &[], "test")
            .unwrap()
            .fingerprint;
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\r\nTWO\r\n");
        // Saving again on the old base is a conflict; on the new one it succeeds.
        assert!(write_file(&ws, &path, "x", f.base, &[], "test")
            .unwrap_err()
            .contains("conflict"));
        std::fs::write(&path, "changed elsewhere").unwrap();
        assert!(write_file(&ws, &path, "x", next, &[], "test")
            .unwrap_err()
            .contains("conflict"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "changed elsewhere");
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("patchwork-"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_saves_on_one_base_publish_one_and_refuse_the_rest() {
        // The pre-P1 race: each saver passed the base check, then all wrote.
        let (dir, ws) = scratch("race");
        let path = dir.join("c.txt");
        std::fs::write(&path, "base").unwrap();
        let base = read_file(&ws, &path).unwrap().base;
        let results: Vec<(String, Result<Saved, String>)> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..6)
                .map(|i| {
                    let (ws, path) = (&ws, &path);
                    s.spawn(move || {
                        let text = format!("saver {i}");
                        let r = write_file(ws, path, &text, base, &[], "test");
                        (text, r)
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let won: Vec<&String> = results
            .iter()
            .filter(|(_, r)| r.is_ok())
            .map(|(t, _)| t)
            .collect();
        assert_eq!(won.len(), 1, "{results:?}");
        assert!(
            results
                .iter()
                .filter_map(|(_, r)| r.as_ref().err())
                .all(|e| e.starts_with("conflict:")),
            "{results:?}"
        );
        assert_eq!(&std::fs::read_to_string(&path).unwrap(), won[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn references_are_read_only_and_binary_or_foreign_files_are_refused() {
        let (dir, ws) = scratch("ro");
        let r = dir.join("ref/b.txt");
        std::fs::write(&r, "reference").unwrap();
        let f = read_file(&ws, &r).unwrap();
        assert!(f.read_only && f.root == "ref");
        assert!(write_file(&ws, &r, "x", f.base, &[], "test")
            .unwrap_err()
            .contains("read-only"));
        assert_eq!(std::fs::read_to_string(&r).unwrap(), "reference");

        std::fs::write(dir.join("bin"), [0u8, 1, 2]).unwrap();
        assert!(read_file(&ws, &dir.join("bin"))
            .unwrap_err()
            .contains("binary"));
        std::fs::write(dir.join("latin1"), [b'a', 0xe9, b'b']).unwrap();
        assert!(read_file(&ws, &dir.join("latin1"))
            .unwrap_err()
            .contains("not UTF-8"));
        let outside = std::env::temp_dir().join("pw-store-outside.txt");
        std::fs::write(&outside, "x").unwrap();
        assert!(read_file(&ws, &outside).unwrap_err().contains("outside"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

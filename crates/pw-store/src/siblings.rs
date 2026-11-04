//! The files an ACF keeps beside it and about it (M1): one place for their path rules, so moving
//! or copying an ACF carries all of them. Beside the ACF, versioned with it: its change log (L1)
//! and that log's rotated part, and its Endpoint baseline (C0). Under its home root's
//! `.patchwork/` (local): its binding history (H3), keyed by the ACF's identity.

use std::path::{Path, PathBuf};

fn stem(acf: &Path) -> String {
    acf.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `a.acf` → `a.changes.jsonl` beside it.
pub fn change_log(acf: &Path) -> PathBuf {
    acf.with_file_name(format!("{}.changes.jsonl", stem(acf)))
}

/// The change log's rotated part: `a.changes.old.jsonl`.
pub fn rotated_change_log(acf: &Path) -> PathBuf {
    acf.with_file_name(format!("{}.changes.old.jsonl", stem(acf)))
}

/// `a.acf` → `a.endpoint-baseline.json` beside it.
pub fn baseline(acf: &Path) -> PathBuf {
    acf.with_file_name(format!("{}.endpoint-baseline.json", stem(acf)))
}

/// `a.acf` → `a.receipts.jsonl` beside it: durable outcomes, one line each. The change log
/// truncates values and rotates, and can fail after a save, so a receipt is how the next window
/// tells `fixed` from `withdrawn`.
pub fn receipts(acf: &Path) -> PathBuf {
    acf.with_file_name(format!("{}.receipts.jsonl", stem(acf)))
}

/// Bytes of one ACF's receipts: past this an outcome isn't recorded, and the caller reports that.
pub const MAX_RECEIPTS_BYTES: u64 = 16 << 20;

/// Append `entry` to `acf`'s receipts. One sibling for every outcome, closures and Applies alike,
/// and `merge=union`, so two branches keep both sides.
pub fn append_receipt(acf: &Path, entry: &serde_json::Value) -> Result<(), String> {
    use std::io::Write as _;
    let path = receipts(acf);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_RECEIPTS_BYTES) {
        return Err(format!(
            "{}: over its {MAX_RECEIPTS_BYTES}-byte bound, so this outcome wasn't recorded",
            path.display()
        ));
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| writeln!(f, "{entry}"))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The siblings kept beside an ACF, in the order a move carries them.
pub fn beside(acf: &Path) -> [PathBuf; 4] {
    [
        change_log(acf),
        rotated_change_log(acf),
        baseline(acf),
        receipts(acf),
    ]
}

/// One ACF's binding history under `root` (the root its home code is in), by its `identity`
/// (`Workspace::acf_identity`): `.patchwork/index/bindings/<sanitized identity>-<hash>.json`.
pub fn binding_history(root: &Path, identity: &str) -> PathBuf {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in identity.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    let mut name: String = identity
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    name.truncate(80);
    root.join(format!(
        ".patchwork/index/bindings/{name}-{:08x}.json",
        h as u32
    ))
}

/// Write the binding history at `from` to `to` as `identity`'s (its header names the new
/// identity; its observations, pack and generation are kept), never over an existing file:
/// written to a sibling temporary file and renamed into place. With `keep`, `from` stays (a
/// copy); without, it is removed (a move). `Ok(false)` when there is no history to carry.
pub fn carry_history(from: &Path, to: &Path, identity: &str, keep: bool) -> Result<bool, String> {
    let text = match std::fs::read_to_string(from) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("{}: {e}", from.display())),
    };
    if to.exists() {
        return Err(format!(
            "{}: a binding history is already there; not overwritten",
            to.display()
        ));
    }
    let mut v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", from.display()))?;
    v["acf"] = serde_json::Value::String(identity.to_owned());
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = to.with_extension("json.tmp");
    let out = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, out).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, to).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", to.display())
    })?;
    if !keep {
        std::fs::remove_file(from).map_err(|e| format!("{}: {e}", from.display()))?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sibling_follows_the_acfs_path() {
        let a = Path::new("arch/payments.acf");
        assert_eq!(change_log(a), Path::new("arch/payments.changes.jsonl"));
        assert_eq!(
            baseline(a),
            Path::new("arch/payments.endpoint-baseline.json")
        );
        let h = binding_history(Path::new("r"), "me:arch/payments.acf");
        assert!(h
            .to_string_lossy()
            .replace('\\', "/")
            .starts_with("r/.patchwork/index/bindings/me_arch_payments.acf-"));
        assert_ne!(h, binding_history(Path::new("r"), "me:other/payments.acf"));
    }

    #[test]
    fn a_carried_history_names_its_new_owner_and_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("pw-siblings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("a.json"), dir.join("sub/b.json"));
        std::fs::write(
            &from,
            r#"{"acf":"me:a.acf","pack":"p","generation":3,"bindings":{}}"#,
        )
        .unwrap();
        assert!(carry_history(&from, &to, "me:b.acf", true).unwrap());
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&to).unwrap()).unwrap();
        assert_eq!(
            (v["acf"].as_str(), v["generation"].as_u64()),
            (Some("me:b.acf"), Some(3))
        );
        assert!(from.exists(), "a copy keeps the original's");
        assert!(carry_history(&from, &to, "me:b.acf", false).is_err());
        assert!(!carry_history(&dir.join("none.json"), &to, "x", false).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

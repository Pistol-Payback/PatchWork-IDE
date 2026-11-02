//! The app's own data folder and preferences (Nif Kit's rule, ADR 0002): a portable `data`
//! folder beside the executable, so every copy of PatchWork (a cargo build, a test copy's
//! `New` or `Base`) keeps its own preferences and plugin consent store. `PW_DATA_DIR` names
//! another folder (no fallback); only when the portable folder is not writable does the
//! per-user folder stand in.
//!
//! Preferences remember the Work Space (the definition file a copy opens, like a solution in
//! an IDE), the recently opened ones and the plugin folders a copy loads instead of discovering
//! them. They hold no secrets and no code.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The preferences file inside the data folder.
pub const FILE: &str = "preferences.json";
/// Recently opened Work Spaces kept, newest first.
pub const MAX_RECENT: usize = 10;
/// Plugin folders a preference may name.
pub const MAX_PLUGIN_DIRS: usize = 32;
/// Plugins a load order may list, and file types a default view may be set for.
pub const MAX_PLUGIN_ORDER: usize = 512;
pub const MAX_DEFAULT_VIEWS: usize = 128;
const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Preferences {
    pub version: u32,
    /// The Work Space opened when none is named on the command line: a definition file
    /// (`patchwork.workspace.json`) or a folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<PathBuf>,
    /// Recently opened Work Spaces, newest first (at most `MAX_RECENT`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<PathBuf>,
    /// Plugin folders to load instead of discovering them in the Work Space's primary roots
    /// (a test copy loads its own); empty means discovery.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugin_dirs: Vec<PathBuf>,
    /// The plugin load order, by plugin id: a plugin later in it wins where several offer the
    /// same thing (the view a file opens in, a render profile). Plugins it does not list load
    /// after it, in discovery order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugin_order: Vec<String>,
    /// The view each file type opens in by default, by pattern (`*.acf` → `block-graph@1`),
    /// over the load order.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub default_views: std::collections::BTreeMap<String, String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Preferences {
            version: VERSION,
            workspace: None,
            recent: vec![],
            plugin_dirs: vec![],
            plugin_order: vec![],
            default_views: Default::default(),
        }
    }
}

impl Preferences {
    /// The default view for a file, by its extension's pattern (`*.acf`).
    pub fn default_view(&self, path: &Path) -> Option<&str> {
        self.default_views
            .get(&view_pattern(path)?)
            .map(String::as_str)
    }

    /// Remember `ws` as the Work Space to open next time, first among the recent ones.
    pub fn opened(&mut self, ws: &Path) {
        self.workspace = Some(ws.to_path_buf());
        self.recent.retain(|r| r != ws);
        self.recent.insert(0, ws.to_path_buf());
        self.recent.truncate(MAX_RECENT);
    }

    fn validate(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err(format!(
                "preferences version {} (expected {VERSION})",
                self.version
            ));
        }
        if self.recent.len() > MAX_RECENT
            || self.plugin_dirs.len() > MAX_PLUGIN_DIRS
            || self.plugin_order.len() > MAX_PLUGIN_ORDER
            || self.default_views.len() > MAX_DEFAULT_VIEWS
        {
            return Err(format!(
                "at most {MAX_RECENT} recent Work Spaces, {MAX_PLUGIN_DIRS} plugin folders, {MAX_PLUGIN_ORDER} plugins in the load order and {MAX_DEFAULT_VIEWS} default views"
            ));
        }
        Ok(())
    }
}

/// The pattern a default view is kept under: `*.` and the file's extension, lowercase.
pub fn view_pattern(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    Some(format!("*.{ext}"))
}

/// The data folder this process uses, resolved once.
pub fn data_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        resolve(
            std::env::var_os("PW_DATA_DIR")
                .filter(|d| !d.is_empty())
                .map(PathBuf::from),
            std::env::current_exe()
                .ok()
                .and_then(|e| e.parent().map(|p| p.join("data"))),
            user_dir(),
            writable,
        )
    })
    .clone()
}

/// `PW_DATA_DIR` when set; else the portable folder when writable; else the per-user one.
fn resolve(
    over: Option<PathBuf>,
    portable: Option<PathBuf>,
    user: Option<PathBuf>,
    writable: impl Fn(&Path) -> bool,
) -> PathBuf {
    if let Some(d) = over {
        return d;
    }
    match (portable, user) {
        (Some(p), _) if writable(&p) => p,
        (_, Some(u)) => u,
        (Some(p), None) => p,
        (None, None) => PathBuf::from(".patchwork-user"),
    }
}

/// The per-user folder: `%LOCALAPPDATA%\PatchWork` (Windows), `$XDG_DATA_HOME/patchwork` or
/// `~/.local/share/patchwork`.
fn user_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join("PatchWork"));
    }
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .map(|b| b.join("patchwork"))
}

/// Whether files can be created in `dir` (creating it if needed).
fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".write-probe-{}", std::process::id()));
    std::fs::create_dir_all(dir).is_ok()
        && std::fs::write(&probe, b"probe").is_ok()
        && std::fs::remove_file(&probe).is_ok()
}

/// This process's preferences (defaults when there are none or they cannot be read).
pub fn load() -> Preferences {
    load_from(&data_dir())
}

pub fn save(p: &Preferences) -> Result<(), String> {
    save_to(&data_dir(), p)
}

/// The preferences in data folder `dir`; defaults when missing or invalid.
pub fn load_from(dir: &Path) -> Preferences {
    std::fs::read_to_string(dir.join(FILE))
        .ok()
        .and_then(|t| serde_json::from_str::<Preferences>(&t).ok())
        .filter(|p| p.validate().is_ok())
        .unwrap_or_default()
}

/// Save to data folder `dir`, replacing the file whole (written beside it, then renamed).
pub fn save_to(dir: &Path, p: &Preferences) -> Result<(), String> {
    p.validate()?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join(FILE);
    let tmp = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
    let text = serde_json::to_string_pretty(p).map_err(|e| e.to_string())? + "\n";
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &file).map_err(|e| format!("{}: {e}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_folder_is_portable_unless_named_or_unwritable() {
        let (p, u) = (PathBuf::from("exe/data"), PathBuf::from("user"));
        let yes = |_: &Path| true;
        let no = |_: &Path| false;
        assert_eq!(resolve(None, Some(p.clone()), Some(u.clone()), yes), p);
        assert_eq!(resolve(None, Some(p.clone()), Some(u.clone()), no), u);
        let named = PathBuf::from("named");
        assert_eq!(resolve(Some(named.clone()), Some(p), Some(u), no), named);
    }

    #[test]
    fn preferences_remember_the_work_space_and_round_trip() {
        let dir = std::env::temp_dir().join(format!("pw-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load_from(&dir), Preferences::default(), "none yet");
        let mut p = Preferences::default();
        for i in 0..12 {
            p.opened(Path::new(&format!("ws{i}")));
        }
        p.opened(Path::new("ws3"));
        assert_eq!(p.workspace.as_deref(), Some(Path::new("ws3")));
        assert_eq!(p.recent.len(), MAX_RECENT);
        assert_eq!(p.recent[0], Path::new("ws3"));
        assert_eq!(
            p.recent.iter().filter(|r| *r == Path::new("ws3")).count(),
            1
        );
        p.plugin_dirs = vec!["plugins".into()];
        p.plugin_order = vec!["acf".into(), "patchwork-architecture".into()];
        p.default_views
            .insert("*.acf".into(), "block-graph@1".into());
        assert_eq!(p.default_view(Path::new("a/B.ACF")), Some("block-graph@1"));
        assert_eq!(p.default_view(Path::new("a/b.rs")), None);
        save_to(&dir, &p).unwrap();
        let back = load_from(&dir);
        std::fs::write(dir.join(FILE), r#"{"version": 99}"#).unwrap();
        let bad = load_from(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(back, p);
        assert_eq!(
            bad,
            Preferences::default(),
            "an unknown version is not used"
        );
    }
}

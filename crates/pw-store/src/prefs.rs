//! The app's own data folder and preferences (Nif Kit's rule, ADR 0002): a portable `data`
//! folder beside the executable, so every copy of PatchWork (a cargo build, a test copy's
//! `New` or `Base`) keeps its own preferences and plugin consent store. `PW_DATA_DIR` names
//! another folder (no fallback); only when the portable folder is not writable does the
//! per-user folder stand in.
//!
//! Preferences remember the Work Space (the definition file a copy opens, like a solution in
//! an IDE), the recently opened ones, the plugin folders a copy loads instead of discovering
//! them, the load order, default views and the General settings (density, the Warnings
//! summary, autosave backups). They hold no secrets and no code. Every field is bounded and
//! checked on load and save; version 1 is migrated, an unknown version is not used.

use std::collections::BTreeMap;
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
/// Autosave backups run every 1 to this many minutes; 0 turns them off (Nif Kit's bound).
pub const MAX_AUTOSAVE_MINUTES: u32 = 1440;
/// The longest plugin id, view id or file pattern kept.
pub const MAX_ID_LEN: usize = 128;
/// The largest preferences file read: anything bigger is not used.
pub const MAX_FILE_BYTES: u64 = 256 * 1024;
/// The current version. Version 1 (no General settings) is migrated on load.
pub const VERSION: u32 = 2;

/// How tightly the desktop lays out rows and controls (Nif Kit's density).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Density {
    #[default]
    Compact,
    Comfortable,
}

impl Density {
    pub fn as_str(self) -> &'static str {
        match self {
            Density::Compact => "compact",
            Density::Comfortable => "comfortable",
        }
    }

    pub fn parse(s: &str) -> Option<Density> {
        match s {
            "compact" => Some(Density::Compact),
            "comfortable" => Some(Density::Comfortable),
            _ => None,
        }
    }
}

fn yes() -> bool {
    true
}

fn twenty() -> u32 {
    20
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Preferences {
    pub version: u32,
    /// Row and control spacing.
    #[serde(default)]
    pub density: Density,
    /// Show the Warnings summary in the header (validation still runs when hidden).
    #[serde(default = "yes")]
    pub show_diagnostics: bool,
    /// Hide scripts that don't compile, rather than list them with why.
    #[serde(default)]
    pub hide_invalid_scripts: bool,
    /// Back up code tabs with unsaved changes every this many minutes (0: off), into the data
    /// folder's `backups` ([`crate::backups`]): never over the file, and never marking it saved.
    #[serde(default = "twenty")]
    pub autosave_minutes: u32,
    /// Influence editing (ADR 0022 D7): a person's Save records a pending proposal the AI reads
    /// before it is applied; off, Save writes directly like any IDE. A property of the app.
    #[serde(default = "yes")]
    pub influence_edits: bool,
    /// The person's name as edits and decisions record it (`user:<name>`); the system user
    /// name when unset. A linked GitHub or Modfolio account will default it (deferred).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub default_views: BTreeMap<String, String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Preferences {
            version: VERSION,
            density: Density::Compact,
            show_diagnostics: true,
            hide_invalid_scripts: false,
            autosave_minutes: twenty(),
            influence_edits: true,
            user_name: None,
            workspace: None,
            recent: vec![],
            plugin_dirs: vec![],
            plugin_order: vec![],
            default_views: Default::default(),
        }
    }
}

impl Preferences {
    /// The person's identity for edits and decisions: `user:<name>`.
    pub fn person(&self) -> String {
        let name = self
            .user_name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .or_else(|| std::env::var("USERNAME").ok())
            .or_else(|| std::env::var("USER").ok())
            .unwrap_or_else(|| "unknown".to_owned());
        format!("user:{}", name.trim())
    }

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

    /// Remove `ws` from the recent Work Spaces (Settings' Forget); the one opened next time
    /// stays.
    pub fn forget(&mut self, ws: &Path) {
        self.recent.retain(|r| r != ws);
    }

    /// The saved load order, then each of `loaded` it does not list, in their order: the order
    /// plugins load in at the next start.
    pub fn full_order<'a>(&self, loaded: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let mut order = self.plugin_order.clone();
        for id in loaded {
            if !order.iter().any(|o| o == id) {
                order.push(id.to_owned());
            }
        }
        order
    }

    /// Place plugin `id` at index `to` (clamped) of the load order completed with `loaded`
    /// ([`Preferences::full_order`]), and keep that as the saved order.
    pub fn place_plugin<'a>(
        &mut self,
        loaded: impl IntoIterator<Item = &'a str>,
        id: &str,
        to: usize,
    ) {
        let mut order = self.full_order(loaded);
        if let Some(i) = order.iter().position(|o| o == id) {
            let item = order.remove(i);
            order.insert(to.min(order.len()), item);
        }
        order.truncate(MAX_PLUGIN_ORDER);
        self.plugin_order = order;
    }

    /// Move plugin `id` by `delta` places in the load order (↑ / ↓).
    pub fn move_plugin<'a>(
        &mut self,
        loaded: impl IntoIterator<Item = &'a str> + Clone,
        id: &str,
        delta: i64,
    ) {
        let order = self.full_order(loaded.clone());
        if let Some(i) = order.iter().position(|o| o == id) {
            let to = (i as i64 + delta).clamp(0, order.len() as i64 - 1) as usize;
            self.place_plugin(loaded, id, to);
        }
    }

    /// Set (`Some`) or clear (`None`) the view files like `pattern` open in; refused when the
    /// pattern or view id is malformed or the map is full.
    pub fn set_default_view(&mut self, pattern: &str, view: Option<&str>) -> Result<(), String> {
        let mut next = self.default_views.clone();
        match view {
            None => {
                next.remove(pattern);
            }
            Some(v) => {
                next.insert(pattern.to_owned(), v.to_owned());
            }
        }
        check_views(&next)?;
        self.default_views = next;
        Ok(())
    }

    /// Every rule a saved record must keep: the version, the bounds, no empty or repeated
    /// paths, well-formed plugin ids, patterns and view ids.
    pub fn validate(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err(format!(
                "preferences version {} (expected {VERSION})",
                self.version
            ));
        }
        if self.recent.len() > MAX_RECENT
            || self.plugin_dirs.len() > MAX_PLUGIN_DIRS
            || self.plugin_order.len() > MAX_PLUGIN_ORDER
        {
            return Err(format!(
                "at most {MAX_RECENT} recent Work Spaces, {MAX_PLUGIN_DIRS} plugin folders and {MAX_PLUGIN_ORDER} plugins in the load order"
            ));
        }
        if self
            .user_name
            .as_deref()
            .is_some_and(|n| n.len() > 64 || n.chars().any(|c| c.is_control() || c == ':'))
        {
            return Err(
                "a user name is at most 64 characters, without `:` or control characters".into(),
            );
        }
        if self.autosave_minutes > MAX_AUTOSAVE_MINUTES {
            return Err(format!(
                "autosave every 1 to {MAX_AUTOSAVE_MINUTES} minutes, or 0 for off (got {})",
                self.autosave_minutes
            ));
        }
        let empty = |ps: &[PathBuf]| ps.iter().any(|p| p.as_os_str().is_empty());
        if self
            .workspace
            .as_ref()
            .is_some_and(|w| w.as_os_str().is_empty())
            || empty(&self.recent)
            || empty(&self.plugin_dirs)
        {
            return Err("a Work Space or plugin folder path is empty".into());
        }
        if let Some(d) = dupe(self.recent.iter()).or(dupe(self.plugin_dirs.iter())) {
            return Err(format!("`{}` is listed twice", d.display()));
        }
        if let Some(id) = self.plugin_order.iter().find(|id| !valid_id(id)) {
            return Err(format!("`{id}` is not a plugin id"));
        }
        if let Some(d) = dupe(self.plugin_order.iter()) {
            return Err(format!("`{d}` is twice in the load order"));
        }
        check_views(&self.default_views)
    }
}

/// The first item seen twice.
fn dupe<T: Ord>(items: impl Iterator<Item = T>) -> Option<T> {
    let mut seen = std::collections::BTreeSet::new();
    for i in items {
        if seen.contains(&i) {
            return Some(i);
        }
        seen.insert(i);
    }
    None
}

/// A plugin or view id: 1 to [`MAX_ID_LEN`] bytes with no spaces or control characters.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && !id.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// A default-view pattern: `*.` and a lowercase extension of letters, digits, `-` or `_`.
pub fn valid_pattern(p: &str) -> bool {
    p.len() <= MAX_ID_LEN
        && p.strip_prefix("*.").is_some_and(|ext| {
            !ext.is_empty()
                && ext
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        })
}

fn check_views(views: &BTreeMap<String, String>) -> Result<(), String> {
    if views.len() > MAX_DEFAULT_VIEWS {
        return Err(format!("at most {MAX_DEFAULT_VIEWS} default views"));
    }
    for (pattern, view) in views {
        if !valid_pattern(pattern) {
            return Err(format!("`{pattern}` is not a file pattern like `*.acf`"));
        }
        if !valid_id(view) {
            return Err(format!("`{view}` is not a view id"));
        }
    }
    Ok(())
}

/// Bring an older record to [`VERSION`]: version 1 had no General settings, which take their
/// defaults. Any other version is left as it is (and refused by `validate`).
fn migrate(mut v: serde_json::Value) -> serde_json::Value {
    if v.get("version").and_then(serde_json::Value::as_u64) == Some(1) {
        v["version"] = VERSION.into();
    }
    v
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

/// Load, change with `f`, check and save this process's preferences: the saved preferences, or
/// why nothing was written.
pub fn update(
    f: impl FnOnce(&mut Preferences) -> Result<(), String>,
) -> Result<Preferences, String> {
    update_in(&data_dir(), f)
}

pub fn update_in(
    dir: &Path,
    f: impl FnOnce(&mut Preferences) -> Result<(), String>,
) -> Result<Preferences, String> {
    let mut p = load_from(dir);
    f(&mut p)?;
    save_to(dir, &p)?;
    Ok(p)
}

/// The preferences in data folder `dir`; defaults when missing or unusable.
pub fn load_from(dir: &Path) -> Preferences {
    read_from(dir).ok().flatten().unwrap_or_default()
}

/// The preferences in data folder `dir` (`None`: none saved yet), migrated, or why they cannot
/// be used (too large, malformed, an unknown version, out of bounds): Settings shows it.
pub fn read_from(dir: &Path) -> Result<Option<Preferences>, String> {
    let file = dir.join(FILE);
    let len = match std::fs::metadata(&file) {
        Ok(m) => m.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    if len > MAX_FILE_BYTES {
        return Err(format!(
            "{}: {len} bytes exceeds the {MAX_FILE_BYTES}-byte limit",
            file.display()
        ));
    }
    let bad = |e: String| format!("{}: {e}", file.display());
    let text = std::fs::read_to_string(&file).map_err(|e| bad(e.to_string()))?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| bad(e.to_string()))?;
    let p: Preferences = serde_json::from_value(migrate(v)).map_err(|e| bad(e.to_string()))?;
    p.validate().map_err(bad)?;
    Ok(Some(p))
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

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pw-prefs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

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
        let dir = scratch("round-trip");
        assert_eq!(load_from(&dir), Preferences::default(), "none yet");
        assert_eq!(read_from(&dir), Ok(None));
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
        p.forget(Path::new("ws5"));
        assert!(!p.recent.iter().any(|r| r == Path::new("ws5")));
        p.plugin_dirs = vec!["plugins".into()];
        p.plugin_order = vec!["acf-graph".into(), "patchwork-rust".into()];
        p.density = Density::Comfortable;
        p.show_diagnostics = false;
        p.autosave_minutes = 0;
        p.set_default_view("*.acf", Some("block-graph@1")).unwrap();
        assert_eq!(p.default_view(Path::new("a/B.ACF")), Some("block-graph@1"));
        assert_eq!(p.default_view(Path::new("a/b.rs")), None);
        save_to(&dir, &p).unwrap();
        let back = load_from(&dir);
        std::fs::write(dir.join(FILE), r#"{"version": 99}"#).unwrap();
        let bad = load_from(&dir);
        let why = read_from(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(back, p);
        assert_eq!(
            bad,
            Preferences::default(),
            "an unknown version is not used"
        );
        assert!(why.unwrap_err().contains("version 99"));
    }

    // Nif Kit `only_the_current_version_loads_and_choices_survive_reload`, with a migration:
    // PatchWork's version 1 is read, its choices kept and the General settings defaulted.
    #[test]
    fn version_1_is_migrated_with_its_choices() {
        let dir = scratch("migrate");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(FILE),
            r#"{"version":1,"workspace":"ws","recent":["ws"],"pluginOrder":["acf"],"defaultViews":{"*.acf":"block-graph@1"}}"#,
        )
        .unwrap();
        let p = read_from(&dir).unwrap().unwrap();
        assert_eq!(p.version, VERSION);
        assert_eq!(p.workspace.as_deref(), Some(Path::new("ws")));
        assert_eq!(p.plugin_order, ["acf"]);
        assert_eq!(p.density, Density::Compact);
        assert!(p.show_diagnostics);
        assert_eq!(p.autosave_minutes, 20);
        // Saving writes the current version.
        save_to(&dir, &p).unwrap();
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(text.contains(r#""version": 2"#), "{text}");
        assert!(text.contains(r#""density": "compact""#), "{text}");
    }

    // Nif Kit `failed_writes_do_not_relocate_and_invalid_content_is_rejected` and
    // `corrupt_preferences_and_invalid_patches_are_preserved`.
    #[test]
    fn invalid_records_are_refused_and_never_saved() {
        let dir = scratch("invalid");
        std::fs::create_dir_all(&dir).unwrap();
        let refused = |text: &str| {
            std::fs::write(dir.join(FILE), text).unwrap();
            read_from(&dir).is_err()
        };
        assert!(refused("not json"));
        assert!(refused(r#"{"version":2,"density":"unknown"}"#));
        assert!(refused(r#"{"version":2,"path":"x"}"#), "unknown field");
        assert!(refused(r#"{"version":2,"autosaveMinutes":1441}"#));
        assert!(refused(r#"{"version":2,"pluginOrder":["a","a"]}"#));
        assert!(refused(r#"{"version":2,"pluginOrder":["has space"]}"#));
        assert!(refused(r#"{"version":2,"recent":["a","a"]}"#));
        assert!(refused(r#"{"version":2,"defaultViews":{"acf":"v"}}"#));
        assert!(refused(r#"{"version":2,"defaultViews":{"*.ACF":"v"}}"#));
        assert!(!refused(r#"{"version":2,"autosaveMinutes":1440}"#));
        // Too large to read.
        std::fs::write(dir.join(FILE), " ".repeat(MAX_FILE_BYTES as usize + 1)).unwrap();
        assert!(read_from(&dir).unwrap_err().contains("limit"));
        // An invalid change is not written: the file keeps what it had.
        std::fs::write(dir.join(FILE), r#"{"version":2,"autosaveMinutes":5}"#).unwrap();
        let r = update_in(&dir, |p| {
            p.autosave_minutes = 5000;
            Ok(())
        });
        let kept = load_from(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(r.is_err());
        assert_eq!(kept.autosave_minutes, 5);
        let mut p = Preferences::default();
        assert!(p.set_default_view("acf", Some("x")).is_err());
        assert!(p.set_default_view("*.acf", Some("")).is_err());
        assert!(p.default_views.is_empty(), "a refused change leaves it");
    }

    #[test]
    fn the_load_order_moves_and_places_plugins() {
        let mut p = Preferences {
            plugin_order: vec!["b".into()],
            ..Default::default()
        };
        let loaded = ["a", "b", "c"];
        assert_eq!(p.full_order(loaded), ["b", "a", "c"]);
        p.move_plugin(loaded, "b", 1);
        assert_eq!(p.plugin_order, ["a", "b", "c"]);
        p.move_plugin(loaded, "a", -5);
        assert_eq!(p.plugin_order, ["a", "b", "c"], "clamped at the top");
        p.place_plugin(loaded, "a", 99);
        assert_eq!(p.plugin_order, ["b", "c", "a"]);
        p.place_plugin(loaded, "missing", 0);
        assert_eq!(p.plugin_order, ["b", "c", "a"], "unknown ids move nothing");
        assert!(p.validate().is_ok());
    }
}

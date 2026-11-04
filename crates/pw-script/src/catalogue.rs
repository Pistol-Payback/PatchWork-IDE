//! Script plugins and saved copies (Nif Kit `script_packs.rs`, `docs/specs/installed-plugins.md`
//! "Script plugins"; contract `docs/contracts/plugins.md`). Nothing is compiled in: every script
//! is a plugin's `scripts` component — actions (`<plugin>:<action>`) and the `Scope Function`
//! sources every script may call — or a copy the user saved in the data folder's `scripts/`.
//!
//! [`read`] reads only the files the components declare, bounded, and checks the declarations;
//! the host then validates each source against its registry and functions ([`Catalogue::check`])
//! so one broken plugin reports for itself and its neighbours still load. Applicability tags are
//! discovery metadata only: they grant nothing ([`Action::matches`]).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One file a component declares, at most.
pub const MAX_FILE_BYTES: u64 = 64 * 1024;
/// Files one plugin may declare, and bytes all plugins' scripts may hold together.
pub const MAX_FILES_PER_PLUGIN: usize = 512;
pub const MAX_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
/// Saved copies kept in the scripts folder.
pub const MAX_SAVED: usize = 2048;
/// The tag that makes an action relevant in Batch whatever is selected.
pub const ALL: &str = "All";

/// What a script runs over (`Scope Block`, `Scope File`, `Scope Run`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionScope {
    Block,
    File,
    Run,
}

impl ActionScope {
    pub fn keyword(self) -> &'static str {
        match self {
            ActionScope::Block => "block",
            ActionScope::File => "file",
            ActionScope::Run => "run",
        }
    }
}

/// An action as a plugin declares it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ActionDecl {
    id: String,
    title: String,
    #[serde(default)]
    description: String,
    source: String,
    #[serde(default)]
    form: Option<String>,
    scope: ActionScope,
    #[serde(default)]
    block_types: Vec<String>,
    /// Whether the action may change structure (add, remove or rekey blocks, links, roots;
    /// S0). Without it a run changes only fields and names.
    #[serde(default)]
    structural: bool,
    /// Whether it may call `execute` functions (ADR 0025 decision 5): the user allows it by the
    /// bytes of its whole source. Grants no process, file or network authority of its own.
    #[serde(default)]
    execute: bool,
    /// Suites it must start (ADR 0025 decision 6), and its own execution limits.
    #[serde(default)]
    requires: Vec<RequiredSuite>,
    #[serde(default)]
    limits: ActionLimits,
}

/// A suite an action must start: `roots` is `primary` or one root's id. A required suite never
/// started leaves the run `inconclusive`, whatever the script declared (`run.required-covered`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RequiredSuite {
    pub suite: String,
    pub roots: String,
}

/// An action's own limits on what it runs, apart from the VM's: the host's maxima bound them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionLimits {
    /// `execute` calls, across the run's jobs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execute_calls: Option<u32>,
    /// The run's wall clock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_clock_seconds: Option<u64>,
}

/// A runnable script: a plugin's action or a saved copy.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    /// `<plugin>:<action>`, or `saved:<id>` for a saved copy.
    pub id: String,
    /// The plugin, or `saved`.
    pub plugin: String,
    /// The component's title (its group when categories are seeded), or `Saved copies`.
    pub pack: String,
    pub title: String,
    pub description: String,
    pub scope: ActionScope,
    /// `All` and/or qualified block types; empty means none (Batch only, never recommended).
    pub block_types: Vec<String>,
    /// Whether it may call `execute` functions, once the user allows it.
    pub execute: bool,
    pub requires: Vec<RequiredSuite>,
    pub limits: ActionLimits,
    /// Write authority (S0): `true` lets a run add, remove or rekey blocks and change links,
    /// types and roots; otherwise only fields and names change. Saved copies have none yet.
    pub structural: bool,
    /// Where the source was read from.
    pub source_path: PathBuf,
    pub source: String,
    pub form_path: Option<PathBuf>,
    pub form: Option<String>,
    /// Packaged scripts open read-only; saved copies are editable.
    pub read_only: bool,
    /// For a saved copy: the action it was copied from, if any.
    pub origin: Option<String>,
}

impl Action {
    /// Whether the action is relevant to blocks of `types` (Nif Kit `matches`): `All`, or one
    /// of its tagged types is among them or an ancestor of one (`is_a`). Presentation only.
    pub fn matches(&self, types: &[String], is_a: impl Fn(&str, &str) -> bool) -> bool {
        self.block_types.iter().any(|t| t == ALL)
            || self
                .block_types
                .iter()
                .any(|tag| types.iter().any(|t| t == tag || is_a(t, tag)))
    }
}

/// A plugin's `scripts` component, as its manifest declares it.
#[derive(Debug, Clone)]
pub struct Component<'a> {
    pub plugin: &'a str,
    pub folder: &'a Path,
    pub id: &'a str,
    pub title: &'a str,
    pub functions: &'a [String],
    pub actions: &'a [Value],
    pub handlers: &'a [Value],
}

/// A problem with one plugin's scripts (shown in the Scripts tab and `patchwork plugins`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub plugin: String,
    pub message: String,
}

/// An event handler a `scripts` component declares (ADR 0017): a `Scope Function` of the
/// namespace, or a registered function (`plugin:name`), called when `event` is dispatched and
/// its `filters` match. Higher priorities run first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandlerDecl {
    pub event: String,
    pub function: String,
    #[serde(default = "default_priority")]
    pub priority: i32,
    #[serde(default)]
    pub filters: serde_json::Map<String, Value>,
    #[serde(default)]
    pub plugin: String,
}

fn default_priority() -> i32 {
    1
}

/// Every action and function the plugins declare, and what could not be used.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalogue {
    pub actions: Vec<Action>,
    /// `Scope Function` sources: (origin `<plugin>/<path>`, source).
    pub functions: Vec<(String, String)>,
    pub handlers: Vec<HandlerDecl>,
    pub problems: Vec<Problem>,
}

/// A path a manifest may name: relative, `/`-separated, no `..` or dot-prefixed parts.
pub fn relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains(':')
        && path
            .split('/')
            .all(|p| !p.is_empty() && !p.starts_with('.'))
}

/// An action id: 1–64 lowercase letters, digits, `-` or `_`.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// Read a declared file, bounded, and count it against the plugin's and the total budget.
fn read_file(
    folder: &Path,
    rel: &str,
    files: &mut usize,
    total: &mut u64,
) -> Result<(PathBuf, String), String> {
    if !relative_path(rel) {
        return Err(format!("`{rel}` must be a relative path inside the plugin"));
    }
    *files += 1;
    if *files > MAX_FILES_PER_PLUGIN {
        return Err(format!("more than {MAX_FILES_PER_PLUGIN} script files"));
    }
    let path = folder.join(rel);
    let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("`{rel}`: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!("`{rel}` is not a plain file"));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!(
            "`{rel}` is {} bytes (at most {MAX_FILE_BYTES})",
            meta.len()
        ));
    }
    *total += meta.len();
    if *total > MAX_TOTAL_BYTES {
        return Err(format!(
            "plugin scripts exceed {MAX_TOTAL_BYTES} bytes in all"
        ));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("`{rel}`: {e}"))?;
    Ok((path, text))
}

/// Read the plugins' `scripts` components: their declared files only, bounded. A component that
/// breaks a rule is left out with a problem; the others still load.
pub fn read(components: &[Component]) -> Catalogue {
    let mut out = Catalogue::default();
    let mut total = 0u64;
    let mut per_plugin: std::collections::BTreeMap<&str, usize> = Default::default();
    for c in components {
        let files = per_plugin.entry(c.plugin).or_default();
        let problem = |m: String| Problem {
            plugin: c.plugin.to_owned(),
            message: format!("scripts `{}`: {m}", c.id),
        };
        let mut actions = vec![];
        let mut functions = vec![];
        let mut handlers = vec![];
        let result: Result<(), String> = (|| {
            for h in c.handlers {
                let mut d: HandlerDecl =
                    serde_json::from_value(h.clone()).map_err(|e| format!("a handler: {e}"))?;
                if !(-9999..=9999).contains(&d.priority) {
                    return Err(format!("`{}`: a priority is -9999 to 9999", d.function));
                }
                d.plugin = c.plugin.to_owned();
                handlers.push(d);
            }
            for f in c.functions {
                let (_, text) = read_file(c.folder, f, files, &mut total)?;
                functions.push((format!("{}/{f}", c.plugin), text));
            }
            for a in c.actions {
                let d: ActionDecl =
                    serde_json::from_value(a.clone()).map_err(|e| format!("an action: {e}"))?;
                if !valid_id(&d.id) {
                    return Err(format!("`{}` is not an action id", d.id));
                }
                if d.title.trim().is_empty() || d.title.len() > 120 {
                    return Err(format!("`{}` needs a title of 1–120 bytes", d.id));
                }
                let (source_path, source) = read_file(c.folder, &d.source, files, &mut total)?;
                let (form_path, form) = match &d.form {
                    Some(f) => {
                        let (p, t) = read_file(c.folder, f, files, &mut total)?;
                        (Some(p), Some(t))
                    }
                    None => (None, None),
                };
                actions.push(Action {
                    id: format!("{}:{}", c.plugin, d.id),
                    plugin: c.plugin.to_owned(),
                    pack: c.title.to_owned(),
                    title: d.title,
                    description: d.description,
                    scope: d.scope,
                    block_types: d.block_types,
                    structural: d.structural,
                    execute: d.execute,
                    requires: d.requires,
                    limits: d.limits,
                    source_path,
                    source,
                    form_path,
                    form,
                    read_only: true,
                    origin: None,
                });
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                for a in actions {
                    if out.actions.iter().any(|x| x.id == a.id) {
                        out.problems
                            .push(problem(format!("`{}` is declared twice", a.id)));
                    } else {
                        out.actions.push(a);
                    }
                }
                out.functions.extend(functions);
                out.handlers.extend(handlers);
            }
            Err(m) => out.problems.push(problem(m)),
        }
    }
    out
}

impl Catalogue {
    /// Check every action with the host's validator (it parses and compiles a source and returns
    /// its scope keyword, `block` / `file` / `run`, or why it is invalid) and known block types:
    /// an action whose script does not validate, whose `scope` differs from the script's, or
    /// that tags an unknown type is left out with a problem.
    pub fn check(
        &mut self,
        validate: impl Fn(&Action) -> Result<String, String>,
        known_type: impl Fn(&str) -> bool,
    ) {
        let mut kept = vec![];
        for a in std::mem::take(&mut self.actions) {
            let bad = match validate(&a) {
                Err(e) => Some(format!("`{}`: {e}", a.id)),
                Ok(scope) if scope != a.scope.keyword() => Some(format!(
                    "`{}` declares scope `{}` but its script is `Scope {}`",
                    a.id,
                    a.scope.keyword(),
                    scope
                )),
                Ok(_) => a
                    .block_types
                    .iter()
                    .find(|t| *t != ALL && !known_type(t))
                    .map(|t| format!("`{}` tags unknown block type `{t}`", a.id)),
            };
            match bad {
                Some(message) => self.problems.push(Problem {
                    plugin: a.plugin.clone(),
                    message,
                }),
                None => kept.push(a),
            }
        }
        self.actions = kept;
    }

    pub fn get(&self, id: &str) -> Option<&Action> {
        self.actions.iter().find(|a| a.id == id)
    }
}

// ---- Saved copies -----------------------------------------------------------------------------

/// A saved copy's metadata, beside its source (`<id>.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedMeta {
    pub version: u32,
    pub title: String,
    /// The action it was copied from (`<plugin>:<action>`), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    /// [`content_hash`] of what was saved: replacing it needs this.
    pub hash: String,
}

/// The saved-content hash of a source and its form (FNV-1a, stable across runs). A script
/// without a form hashes its source alone.
pub fn content_hash(source: &str, form: Option<&str>) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    eat(source.as_bytes());
    if let Some(f) = form {
        eat(b"\0form\0");
        eat(f.as_bytes());
    }
    format!("{h:016x}")
}

fn valid_saved_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A new saved-copy id, unused in `dir`: the time in milliseconds and a counter.
pub fn new_saved_id(dir: &Path) -> String {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    (0u32..)
        .map(|n| format!("s{ms}-{n}"))
        .find(|id| !dir.join(format!("{id}.json")).exists())
        .unwrap_or_default()
}

/// The saved copies in `dir` (the data folder's `scripts/`), as editable actions. Their scope
/// and tags come from the host's validation; until then a copy is a `file` script tagged `All`.
/// Unreadable ones are reported, not dropped silently.
pub fn saved(dir: &Path) -> (Vec<Action>, Vec<Problem>) {
    let mut out = vec![];
    let mut problems = vec![];
    let mut metas: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    metas.sort();
    if metas.len() > MAX_SAVED {
        problems.push(Problem {
            plugin: "saved".into(),
            message: format!(
                "{} saved scripts; only the first {MAX_SAVED} are listed",
                metas.len()
            ),
        });
        metas.truncate(MAX_SAVED);
    }
    for m in metas {
        let id = m
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        match read_saved(dir, &id) {
            Ok(a) => out.push(a),
            Err(message) => problems.push(Problem {
                plugin: "saved".into(),
                message,
            }),
        }
    }
    (out, problems)
}

/// One saved copy, by id.
pub fn read_saved(dir: &Path, id: &str) -> Result<Action, String> {
    if !valid_saved_id(id) {
        return Err(format!("`{id}` is not a saved script id"));
    }
    let bounded = |p: &Path| -> Result<Option<String>, String> {
        match std::fs::metadata(p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{}: {e}", p.display())),
            Ok(m) if m.len() > MAX_FILE_BYTES => Err(format!(
                "{}: {} bytes (at most {MAX_FILE_BYTES})",
                p.display(),
                m.len()
            )),
            Ok(_) => std::fs::read_to_string(p)
                .map(Some)
                .map_err(|e| format!("{}: {e}", p.display())),
        }
    };
    let meta_path = dir.join(format!("{id}.json"));
    let meta: SavedMeta = serde_json::from_str(
        &bounded(&meta_path)?.ok_or_else(|| format!("{} is missing", meta_path.display()))?,
    )
    .map_err(|e| format!("{}: {e}", meta_path.display()))?;
    let source_path = dir.join(format!("{id}.pws"));
    let source =
        bounded(&source_path)?.ok_or_else(|| format!("{} is missing", source_path.display()))?;
    let form_path = dir.join(format!("{id}.form.html"));
    let form = bounded(&form_path)?;
    Ok(Action {
        execute: false,
        requires: Vec::new(),
        limits: ActionLimits::default(),
        id: format!("saved:{id}"),
        plugin: "saved".into(),
        pack: "Saved copies".into(),
        title: meta.title,
        description: String::new(),
        scope: ActionScope::File,
        block_types: vec![ALL.into()],
        structural: false,
        source_path,
        form_path: form.as_ref().map(|_| form_path),
        source,
        form,
        read_only: false,
        origin: meta.origin,
    })
}

/// Save a copy: its source, its form (`None` or blank removes it) and metadata. Replacing an
/// existing copy needs the hash it was read with (`expected`); a different one on disk means it
/// changed elsewhere and nothing is written. Files are written beside and renamed. Returns the
/// new hash.
pub fn save_copy(
    dir: &Path,
    id: &str,
    title: &str,
    origin: Option<&str>,
    source: &str,
    form: Option<&str>,
    expected: Option<&str>,
) -> Result<String, String> {
    if !valid_saved_id(id) {
        return Err(format!("`{id}` is not a saved script id"));
    }
    let title = title.trim();
    if title.is_empty() || title.len() > 120 {
        return Err("a saved script needs a title of 1–120 bytes".into());
    }
    let form = form.filter(|f| !f.trim().is_empty());
    if source.len() as u64 > MAX_FILE_BYTES || form.is_some_and(|f| f.len() as u64 > MAX_FILE_BYTES)
    {
        return Err(format!(
            "a script and its form hold at most {MAX_FILE_BYTES} bytes each"
        ));
    }
    let meta_path = dir.join(format!("{id}.json"));
    let current = std::fs::read_to_string(&meta_path)
        .ok()
        .and_then(|t| serde_json::from_str::<SavedMeta>(&t).ok());
    match (&current, expected) {
        (Some(c), Some(e)) if c.hash != e => {
            return Err(
                "this script changed since it was opened: reopen it to see the newer copy".into(),
            )
        }
        (Some(_), None) => return Err(format!("a saved script `{id}` already exists")),
        (None, Some(_)) => return Err("this saved script no longer exists".into()),
        _ => {}
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let hash = content_hash(source, form);
    let write = |name: String, text: &str| -> Result<(), String> {
        let path = dir.join(&name);
        let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
        std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))
    };
    write(format!("{id}.pws"), source)?;
    let form_name = format!("{id}.form.html");
    match form {
        Some(f) => write(form_name, f)?,
        None => {
            let _ = std::fs::remove_file(dir.join(form_name));
        }
    }
    let meta = SavedMeta {
        version: 1,
        title: title.to_owned(),
        origin: origin.map(str::to_owned),
        hash: hash.clone(),
    };
    // Metadata last: it is what marks the copy as saved.
    write(
        format!("{id}.json"),
        &(serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())? + "\n"),
    )?;
    Ok(hash)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pw-script-cat-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    // Nif Kit `script_plugins.rs`: declared files only, bounded; a broken component reports
    // for itself and its neighbours load.
    #[test]
    fn components_read_declared_files_and_isolate_problems() {
        let dir = scratch("read");
        std::fs::create_dir_all(dir.join("good/scripts")).unwrap();
        std::fs::write(dir.join("good/scripts/a.pws"), "Scope File\nend\n").unwrap();
        std::fs::write(dir.join("good/scripts/a.form.html"), "<p>form</p>").unwrap();
        std::fs::write(dir.join("good/scripts/lib.pws"), "Scope Function f\nend\n").unwrap();
        std::fs::create_dir_all(dir.join("bad")).unwrap();
        let good_actions = vec![json!({
            "id": "a", "title": "A", "source": "scripts/a.pws", "form": "scripts/a.form.html",
            "scope": "file", "blockTypes": ["All"]
        })];
        let bad_actions =
            vec![json!({ "id": "x", "title": "X", "source": "../escape.pws", "scope": "file" })];
        let funcs = vec!["scripts/lib.pws".to_owned()];
        let good = dir.join("good");
        let bad = dir.join("bad");
        let c = read(&[
            Component {
                plugin: "good",
                folder: &good,
                id: "core",
                title: "Good scripts",
                functions: &funcs,
                actions: &good_actions,
                handlers: &[],
            },
            Component {
                plugin: "bad",
                folder: &bad,
                id: "core",
                title: "Bad",
                functions: &[],
                actions: &bad_actions,
                handlers: &[],
            },
        ]);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(c.actions.len(), 1);
        let a = &c.actions[0];
        assert_eq!(a.id, "good:a");
        assert_eq!(a.pack, "Good scripts");
        assert!(a.read_only && a.form.as_deref() == Some("<p>form</p>"));
        assert_eq!(c.functions.len(), 1);
        assert_eq!(c.problems.len(), 1);
        assert_eq!(c.problems[0].plugin, "bad");
        assert!(
            c.problems[0].message.contains("relative path"),
            "{:?}",
            c.problems
        );
        for p in ["a/b.pws", "x.pws"] {
            assert!(relative_path(p));
        }
        for p in ["", "/a", "a/../b", ".hidden/a", "a\\b", "C:/a", "a//b"] {
            assert!(!relative_path(p), "{p}");
        }
    }

    #[test]
    fn check_drops_invalid_mismatched_and_unknown_tagged_actions() {
        let action = |id: &str, scope: ActionScope, types: &[&str]| Action {
            id: format!("p:{id}"),
            plugin: "p".into(),
            pack: "P".into(),
            title: id.into(),
            description: String::new(),
            scope,
            block_types: types.iter().map(|t| (*t).to_owned()).collect(),
            structural: false,
            execute: false,
            requires: Vec::new(),
            limits: ActionLimits::default(),
            source_path: PathBuf::new(),
            source: id.into(),
            form_path: None,
            form: None,
            read_only: true,
            origin: None,
        };
        let mut c = Catalogue {
            actions: vec![
                action("ok", ActionScope::Block, &["architecture.system"]),
                action("broken", ActionScope::File, &[]),
                action("mismatch", ActionScope::Run, &[ALL]),
                action("unknown", ActionScope::Block, &["no.such"]),
            ],
            ..Default::default()
        };
        c.check(
            |a| match a.source.as_str() {
                "broken" => Err("line 1: expected Scope".into()),
                "mismatch" => Ok("file".into()),
                _ => Ok("block".into()),
            },
            |t| t == "architecture.system",
        );
        assert_eq!(c.actions.len(), 1);
        assert_eq!(c.problems.len(), 3);
        let ok = &c.actions[0];
        let is_a = |t: &str, a: &str| t == "architecture.subsystem" && a == "architecture.system";
        assert!(ok.matches(&["architecture.subsystem".into()], is_a));
        assert!(!ok.matches(&["code.function".into()], is_a));
        let mut all = action("all", ActionScope::Run, &[ALL]);
        assert!(all.matches(&[], |_, _| false));
        all.block_types.clear();
        assert!(
            !all.matches(&["x".into()], |_, _| true),
            "untagged is never recommended"
        );
    }

    // Nif Kit script editor: saved copies replace only the content they were read with.
    #[test]
    fn saved_copies_round_trip_and_refuse_stale_replacements() {
        let dir = scratch("saved");
        let id = new_saved_id(&dir);
        let h1 = save_copy(
            &dir,
            &id,
            "Mine",
            Some("p:a"),
            "Scope File\nend\n",
            Some("<p>f</p>"),
            None,
        )
        .unwrap();
        assert!(
            save_copy(&dir, &id, "Mine", None, "x", None, None).is_err(),
            "exists"
        );
        let a = read_saved(&dir, &id).unwrap();
        assert_eq!(a.id, format!("saved:{id}"));
        assert!(!a.read_only && a.origin.as_deref() == Some("p:a"));
        assert_eq!(a.form.as_deref(), Some("<p>f</p>"));
        let h2 = save_copy(
            &dir,
            &id,
            "Mine",
            Some("p:a"),
            "Scope Run\nend\n",
            Some("  "),
            Some(&h1),
        )
        .unwrap();
        assert_ne!(h1, h2);
        let stale = save_copy(&dir, &id, "Mine", None, "y", None, Some(&h1));
        let back = read_saved(&dir, &id).unwrap();
        let (list, problems) = saved(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(stale.unwrap_err().contains("changed since"));
        assert_eq!(back.source, "Scope Run\nend\n");
        assert!(back.form.is_none(), "a blank form removes it");
        assert_eq!(list.len(), 1);
        assert!(problems.is_empty());
        assert!(read_saved(Path::new("."), "../x").is_err());
        assert_eq!(content_hash("a", None), content_hash("a", None));
        assert_ne!(content_hash("a", None), content_hash("a", Some("")));
    }
}

//! Plugin discovery and admission. Contract: `docs/contracts/plugins.md`.
//!
//! A plugin is a folder with `plugin.json` (Nif Kit script-plugin manifest, version 1) whose
//! components are `blocks` (a block type pack), `renderer` (a render profile for ACF files),
//! `scripts` (PatchScript actions), `native` (a library) or `languagePack` (a program). A broken
//! plugin produces diagnostics for itself only; every other plugin still loads.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component as PathPart, Path, PathBuf};

use pw_core::registry::{BlockPack, Diagnostic, Registry};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub mod info;
pub mod render;

use info::{Candidate, PluginLinks, PluginVersion};
use render::RenderProfile;

/// The block type packs PatchWork ships, `(namespace, pack, ledger)`: the concepts the IDE itself
/// works on, so they load with no plugin (ADR 0029). Each stands for itself in a binary ACF's
/// plugin table, as `core` does.
pub const BUILT_IN_PACKS: &[(&str, &str, &str)] = &[
    (
        "code",
        include_str!("../packs/code.json"),
        include_str!("../packs/code.ledger.json"),
    ),
    (
        "architecture",
        include_str!("../packs/architecture.json"),
        include_str!("../packs/architecture.ledger.json"),
    ),
    (
        "testing",
        include_str!("../packs/testing.json"),
        include_str!("../packs/testing.ledger.json"),
    ),
];

/// [`BUILT_IN_PACKS`] parsed, each under its namespace.
pub fn built_in_packs() -> Vec<(String, BlockPack)> {
    BUILT_IN_PACKS
        .iter()
        .map(|(namespace, pack, _)| {
            let pack = serde_json::from_str(pack).expect("a built-in pack is valid");
            ((*namespace).to_owned(), pack)
        })
        .collect()
}

pub const MANIFEST_VERSION: u32 = 1;
pub const MAX_FILE_BYTES: u64 = 64 * 1024;
pub const MAX_PLUGINS_PER_DIR: usize = 512;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub manifest_version: u32,
    /// Must equal the folder name. Action ids are `<plugin id>:<action id>`.
    pub id: String,
    pub title: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Files people and agents should read to use the plugin.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<String>,
    /// What it needs of other plugins (ADR 0032). A plugin with a query passes this there instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<PluginLinks>,
    pub components: Vec<Component>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Component {
    /// Block types: `source` is a block type pack (`schemas/block-pack.schema.json`); `ledger` its
    /// published allocation ledger (ADR 0019, `pw_core::ledger`), when it has one.
    Blocks {
        id: String,
        title: String,
        source: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ledger: Option<String>,
    },
    /// A render profile (`schemas/render-profile.schema.json`) for the render window.
    Renderer {
        id: String,
        title: String,
        source: String,
    },
    /// Native code (ADR 0017): a library the host loads — only after the user allowed its exact
    /// bytes — which registers functions and render plugins. `library` is the path inside the
    /// plugin without the platform's prefix and extension (`bin/acf_native` →
    /// `bin/acf_native.dll`, `bin/libacf_native.so`).
    Native {
        id: String,
        title: String,
        library: String,
    },
    /// A language pack (ADR 0006): a program the host runs as a child process and speaks the
    /// pack protocol to, only after the user allowed its exact bytes. `program` is the path
    /// inside the plugin without the platform's extension (`bin/pw-pack-rust` →
    /// `bin/pw-pack-rust.exe` on Windows).
    LanguagePack {
        id: String,
        title: String,
        program: String,
        /// The languages it answers for.
        languages: Vec<String>,
        /// Whether it runs only in a Work Space that names it (`languagePack`, ADR 0036).
        #[serde(default, rename = "onRequest")]
        on_request: bool,
    },
    /// PatchScript functions and actions (run once `pw-script` exists).
    #[serde(rename_all = "camelCase")]
    Scripts {
        id: String,
        title: String,
        #[serde(default)]
        functions: Vec<String>,
        #[serde(default)]
        actions: Vec<serde_json::Value>,
        /// Event handlers (ADR 0017): `{ event, function, priority, filters }`.
        #[serde(default)]
        handlers: Vec<serde_json::Value>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedPlugin {
    pub path: PathBuf,
    pub manifest: Manifest,
    #[serde(skip)]
    pub packs: Vec<BlockPack>,
    /// Each pack file's exact identity (version, `(sha256, byteLength)`), in the same order as
    /// `packs`: what a binary ACF records about the pack its types came from (ADR 0019).
    #[serde(skip)]
    pub identities: Vec<pw_core::encoding::PackIdentity>,
    /// Each pack's published ledger, in the same order as `packs`.
    #[serde(skip)]
    pub ledgers: Vec<Option<pw_core::ledger::Ledger>>,
    #[serde(skip)]
    pub profiles: Vec<RenderProfile>,
    /// Its native components, with their libraries resolved for this platform.
    pub natives: Vec<NativeComponent>,
    /// Its language packs, with their programs resolved for this platform.
    pub language_packs: Vec<LanguagePackComponent>,
}

/// A plugin's language pack: what the host runs once the user allowed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanguagePackComponent {
    pub id: String,
    pub title: String,
    /// The program for this platform (it may not be built yet).
    pub program: PathBuf,
    pub languages: Vec<String>,
    /// Whether it runs only in a Work Space that names it (ADR 0036).
    #[serde(default)]
    pub on_request: bool,
}

/// A plugin's native component: what the host loads once the user allowed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeComponent {
    pub id: String,
    pub title: String,
    /// The library for this platform (it may not be built yet).
    pub library: PathBuf,
}

/// `rel` (`bin/acf_native`) as this platform names a library
/// (`bin/acf_native.dll`).
pub fn library_file(rel: &str) -> PathBuf {
    let p = Path::new(rel);
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file = format!(
        "{}{name}{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    p.with_file_name(file)
}

/// `rel` (`bin/pw-pack-rust`) as this platform names a program (`bin/pw-pack-rust.exe`).
pub fn program_file(rel: &str) -> PathBuf {
    PathBuf::from(format!("{rel}{}", std::env::consts::EXE_SUFFIX))
}

/// A render profile that passed validation, under its qualified id `<plugin>:<profile>`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredProfile {
    pub id: String,
    pub plugin: String,
    pub profile: RenderProfile,
}

/// Plugins found in `dirs` (each a folder of plugin folders), the registry their packs build
/// and their valid render profiles: those naming the types they admit first, those that admit
/// any ACF (`admits` empty, e.g. `acf-graph:block-graph`) last.
pub struct Loaded {
    pub plugins: Vec<LoadedPlugin>,
    pub registry: Registry,
    /// What `registry` was built from, in order.
    pub packs: Vec<(String, BlockPack)>,
    pub profiles: Vec<RegisteredProfile>,
    pub diagnostics: Vec<Diagnostic>,
    /// Whether plugin info changed the order `plugins` came in: `plugins` is the corrected one.
    pub corrected: bool,
}

/// A plugin session as data: what a library rebuilds it from, so it never reads plugin folders of
/// its own, and can't load a different session from the host's. A session starts only at boot,
/// so a library's copy can't go stale, and it holds metadata, never a document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: u64,
    /// [`Registry::index_check`] of the host's registry.
    pub index_check: u64,
    plugins: Vec<SessionPlugin>,
    packs: Vec<(String, BlockPack)>,
    profiles: Vec<RegisteredProfile>,
    corrected: bool,
}

/// A [`LoadedPlugin`], all of it.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionPlugin {
    path: PathBuf,
    manifest: Manifest,
    packs: Vec<BlockPack>,
    identities: Vec<pw_core::encoding::PackIdentity>,
    ledgers: Vec<Option<pw_core::ledger::Ledger>>,
    profiles: Vec<RenderProfile>,
    natives: Vec<NativeComponent>,
    language_packs: Vec<LanguagePackComponent>,
}

impl Session {
    /// The session `loaded` is.
    pub fn of(loaded: &Loaded) -> Session {
        let plugins = (loaded.plugins.iter())
            .map(|p| SessionPlugin {
                path: p.path.clone(),
                manifest: p.manifest.clone(),
                packs: p.packs.clone(),
                identities: p.identities.clone(),
                ledgers: p.ledgers.clone(),
                profiles: p.profiles.clone(),
                natives: p.natives.clone(),
                language_packs: p.language_packs.clone(),
            })
            .collect();
        Session {
            id: loaded.session_id(),
            index_check: loaded.registry.index_check(),
            plugins,
            packs: loaded.packs.clone(),
            profiles: loaded.profiles.clone(),
            corrected: loaded.corrected,
        }
    }

    /// The session again, refused unless every type and tag index means what it does in the host.
    pub fn load(self) -> Result<Loaded, String> {
        let (registry, _) = Registry::build(self.packs.clone());
        if registry.index_check() != self.index_check {
            return Err("this library's registry doesn't match the host's".to_owned());
        }
        let plugins = (self.plugins.into_iter())
            .map(|p| LoadedPlugin {
                path: p.path,
                manifest: p.manifest,
                packs: p.packs,
                identities: p.identities,
                ledgers: p.ledgers,
                profiles: p.profiles,
                natives: p.natives,
                language_packs: p.language_packs,
            })
            .collect();
        Ok(Loaded {
            plugins,
            registry,
            packs: self.packs,
            profiles: self.profiles,
            diagnostics: Vec::new(),
            corrected: self.corrected,
        })
    }
}

impl Loaded {
    /// A number for this session, to ask for it and to keep it by.
    pub fn session_id(&self) -> u64 {
        let plugins = self.plugins.iter().map(|p| p.manifest.id.as_str());
        let profiles = self.profiles.iter().map(|p| p.id.as_str());
        plugins
            .chain(profiles)
            .fold(self.registry.index_check(), |h, s| {
                (h ^ pw_core::strings::hash(s)).wrapping_mul(0x0000_0100_0000_01b3)
            })
    }

    /// Every loaded pack's exact identity by plugin id, the built-in `core` pack's included: what
    /// a binary ACF's plugin table records (ADR 0019).
    pub fn pack_identities(&self) -> BTreeMap<String, pw_core::encoding::PackIdentity> {
        let mut out = BTreeMap::new();
        out.insert(
            pw_core::registry::CORE_NAMESPACE.to_owned(),
            pw_core::encoding::pack_identity(
                env!("CARGO_PKG_VERSION"),
                pw_core::registry::core_pack_bytes(),
            ),
        );
        for (namespace, pack, _) in BUILT_IN_PACKS {
            out.insert(
                (*namespace).to_owned(),
                pw_core::encoding::pack_identity(env!("CARGO_PKG_VERSION"), pack.as_bytes()),
            );
        }
        for p in &self.plugins {
            if let Some(id) = p.identities.last() {
                out.insert(p.manifest.id.clone(), id.clone());
            }
        }
        out
    }

    /// Every profile with its admission for `acf`, in catalogue order, and the default: the
    /// first admitting profile (Nif Kit's default-profile rule). `None` when no loaded profile
    /// admits it: the ACF is then shown as plain text.
    pub fn admissions(
        &self,
        acf: &pw_core::document::PwDocument,
    ) -> (Vec<render::Admission>, Option<String>) {
        let list: Vec<_> = self
            .profiles
            .iter()
            .map(|p| render::admits(&p.id, &p.profile, acf, &self.registry))
            .collect();
        let default = list
            .iter()
            .find(|a| a.admits == "full")
            .map(|a| a.profile.clone());
        (list, default)
    }
}

pub fn load(dirs: &[PathBuf]) -> Loaded {
    load_ordered(dirs, &[])
}

/// The plugins in `dir`, sorted: `dir` itself when it is a plugin (a plugin's own repository), else
/// its direct sub-folders with a `plugin.json`.
pub fn plugin_folders(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    if dir.join("plugin.json").is_file() {
        return Ok(vec![dir.to_path_buf()]);
    }
    let mut folders: Vec<PathBuf> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("plugin.json").is_file())
        .collect();
    folders.sort();
    Ok(folders)
}

/// [`load`] in a load order (plugin ids): plugins it lists come first, in its order; the rest
/// follow in discovery order. A plugin later in the order wins: its render profiles are tried
/// first.
pub fn load_ordered(dirs: &[PathBuf], order: &[String]) -> Loaded {
    load_queried(dirs, order, &|_| Query::Manifest)
}

/// What a plugin's query answered, before anything loads.
pub enum Query {
    /// It has no query, or none that can run: its manifest speaks for it.
    Manifest,
    /// A native plugin waiting for consent.
    Waiting,
    Queried {
        id: String,
        version: String,
        links: PluginLinks,
    },
}

/// [`load_ordered`] with each plugin's query, then the pass over plugin info (ADR 0032): a plugin
/// that fails stays out, and nothing of it registers.
pub fn load_queried(
    dirs: &[PathBuf],
    order: &[String],
    query: &dyn Fn(&LoadedPlugin) -> Query,
) -> Loaded {
    let mut plugins = Vec::new();
    let mut diagnostics = Vec::new();
    let mut seen: HashMap<String, PathBuf> = HashMap::new();
    // A folder named twice (the Work Space's and an explicit `--plugins`) loads once.
    let mut dirs_seen = std::collections::HashSet::new();
    for dir in dirs {
        if !dirs_seen.insert(dir.canonicalize().unwrap_or_else(|_| dir.clone())) {
            continue;
        }
        let mut folders = match plugin_folders(dir) {
            Ok(folders) => folders,
            Err(e) => {
                diagnostics.push(diag(
                    "plugins.dir-readable",
                    dir.display().to_string(),
                    e.to_string(),
                ));
                continue;
            }
        };
        if folders.len() > MAX_PLUGINS_PER_DIR {
            diagnostics.push(diag(
                "plugins.dir-limit",
                dir.display().to_string(),
                format!(
                    "{} plugins; only the first {MAX_PLUGINS_PER_DIR} are loaded",
                    folders.len()
                ),
            ));
            folders.truncate(MAX_PLUGINS_PER_DIR);
        }
        for folder in folders {
            match load_plugin(&folder) {
                Ok(p) => {
                    if let Some(prev) = seen.insert(p.manifest.id.clone(), folder.clone()) {
                        diagnostics.push(diag(
                            "plugin.unique-id",
                            &p.manifest.id,
                            format!("also declared at {}", prev.display()),
                        ));
                        continue;
                    }
                    plugins.push(p);
                }
                Err(d) => diagnostics.push(d),
            }
        }
    }
    // Stable: listed plugins in the order's order, then the rest as discovered.
    let rank = |id: &str| order.iter().position(|o| o == id).unwrap_or(order.len());
    plugins.sort_by_key(|p: &LoadedPlugin| rank(&p.manifest.id));
    let mut candidates = Vec::new();
    plugins.retain(|p| match candidate(p, query(p)) {
        Ok(c) => {
            candidates.push(c);
            true
        }
        Err(d) => {
            diagnostics.push(d);
            false
        }
    });
    let resolved = info::resolve(&candidates, &built_ins());
    diagnostics.extend(resolved.diagnostics);
    // An order nobody set is corrected the same way every time, so only a saved one is news.
    if resolved.corrected && !order.is_empty() {
        diagnostics.push(diag(
            "plugin.order-corrected",
            "pluginOrder",
            format!(
                "the load order is now {}: a master loads before what needs it, and load hints move the rest",
                resolved.order.join(", ")
            ),
        ));
    }
    plugins.retain(|p| !resolved.left_out.contains(&p.manifest.id));
    let place = |id: &str| resolved.order.iter().position(|x| x == id);
    plugins.sort_by_key(|p: &LoadedPlugin| place(&p.manifest.id));
    // A pack without permanent numbers, or one that breaks its published ledger, is rejected as
    // a whole like any pack rule (ADR 0019).
    let mut packs = built_in_packs();
    for p in &plugins {
        for (k, ledger) in p.packs.iter().zip(&p.ledgers) {
            let mut d = pw_core::ledger::check_numbers(&p.manifest.id, k);
            if let Some(l) = ledger {
                d.extend(pw_core::ledger::check(k, l));
            }
            if d.is_empty() {
                packs.push((p.manifest.id.clone(), k.clone()));
            } else {
                diagnostics.extend(d);
            }
        }
    }
    let (registry, pack_diags) = Registry::build(packs.clone());
    diagnostics.extend(pack_diags);

    let mut profiles = Vec::new();
    let mut profile_ids = std::collections::HashSet::new();
    // The later a plugin loads, the earlier its profiles are tried (it wins); a plugin's own
    // profiles keep their catalogue order.
    for p in plugins.iter().rev() {
        for profile in &p.profiles {
            let id = format!("{}:{}", p.manifest.id, profile.id);
            if !profile_ids.insert(id.clone()) {
                diagnostics.push(diag("renderer.unique-id", &id, "profile declared twice"));
                continue;
            }
            let d = render::validate(&id, profile, &registry);
            if d.is_empty() {
                profiles.push(RegisteredProfile {
                    id,
                    plugin: p.manifest.id.clone(),
                    profile: profile.clone(),
                });
            } else {
                diagnostics.extend(d);
            }
        }
    }
    // Stable: catalogue order within each kind.
    profiles.sort_by_key(|p| p.profile.admits.is_empty());
    Loaded {
        plugins,
        registry,
        packs,
        profiles,
        diagnostics,
        corrected: resolved.corrected,
    }
}

/// What's always there for a master to name, at this build's version.
fn built_ins() -> Vec<(String, PluginVersion)> {
    let version = PluginVersion::parse(env!("CARGO_PKG_VERSION")).unwrap_or_default();
    let packs = BUILT_IN_PACKS.iter().map(|(namespace, _, _)| *namespace);
    (["core", "patchwork", "console"].into_iter().chain(packs))
        .map(|id| (id.to_owned(), version))
        .collect()
}

fn candidate(p: &LoadedPlugin, query: Query) -> Result<Candidate, Diagnostic> {
    let id = &p.manifest.id;
    let version = PluginVersion::parse(&p.manifest.version).ok_or_else(|| {
        let v = &p.manifest.version;
        diag(
            "plugin.version-invalid",
            id,
            format!("`{v}` isn't major.minor.patch"),
        )
    })?;
    let manifest = p.manifest.info.clone().unwrap_or_default();
    let (links, waiting) = match query {
        Query::Manifest => (manifest, false),
        Query::Waiting => (manifest, true),
        Query::Queried {
            id: queried,
            version: said,
            links,
        } => {
            if queried != *id || said != p.manifest.version || p.manifest.info.is_some() {
                return Err(diag(
                    "plugin.info-mismatch",
                    id,
                    format!("its query says `{queried}` {said}, and its manifest `{id}` {version}, which must leave `info` out"),
                ));
            }
            (links, false)
        }
    };
    Ok(Candidate {
        id: id.clone(),
        version,
        links,
        waiting,
    })
}

fn load_plugin(folder: &Path) -> Result<LoadedPlugin, Diagnostic> {
    let subject = folder.display().to_string();
    let manifest: Manifest = read_json(&folder.join("plugin.json"))
        .map_err(|m| diag("plugin.manifest-valid", &subject, m))?;
    if manifest.manifest_version != MANIFEST_VERSION {
        return Err(diag(
            "plugin.manifest-version",
            &manifest.id,
            format!(
                "manifestVersion {} is not {MANIFEST_VERSION}",
                manifest.manifest_version
            ),
        ));
    }
    if folder.file_name().and_then(|n| n.to_str()) != Some(manifest.id.as_str()) {
        return Err(diag(
            "plugin.id-matches-folder",
            &manifest.id,
            format!("folder is {subject}"),
        ));
    }
    let mut packs = Vec::new();
    let mut identities = Vec::new();
    let mut ledgers = Vec::new();
    let mut profiles = Vec::new();
    let mut natives = Vec::new();
    let mut language_packs = Vec::new();
    for c in &manifest.components {
        let (source, rule) = match c {
            Component::Blocks { source, .. } => (source, "pack.valid-json"),
            Component::Renderer { source, .. } => (source, "renderer.valid-json"),
            Component::Native { id, title, library } => {
                contained(folder, library).ok_or_else(|| {
                    diag(
                        "plugin.paths-contained",
                        &manifest.id,
                        format!("`{library}` must be a relative path inside the plugin"),
                    )
                })?;
                natives.push(NativeComponent {
                    id: id.clone(),
                    title: title.clone(),
                    library: folder.join(library_file(library)),
                });
                continue;
            }
            Component::LanguagePack {
                id,
                title,
                program,
                languages,
                on_request,
            } => {
                contained(folder, program).ok_or_else(|| {
                    diag(
                        "plugin.paths-contained",
                        &manifest.id,
                        format!("`{program}` must be a relative path inside the plugin"),
                    )
                })?;
                language_packs.push(LanguagePackComponent {
                    id: id.clone(),
                    title: title.clone(),
                    program: folder.join(program_file(program)),
                    languages: languages.clone(),
                    on_request: *on_request,
                });
                continue;
            }
            Component::Scripts { .. } => continue,
        };
        let path = contained(folder, source).ok_or_else(|| {
            diag(
                "plugin.paths-contained",
                &manifest.id,
                format!("`{source}` must be a relative path inside the plugin"),
            )
        })?;
        match c {
            Component::Blocks { ledger, .. } => {
                let bytes = read_bytes(&path).map_err(|m| diag(rule, &manifest.id, m))?;
                packs.push(
                    serde_json::from_slice(&bytes).map_err(|e| {
                        diag(rule, &manifest.id, format!("{}: {e}", path.display()))
                    })?,
                );
                identities.push(pw_core::encoding::pack_identity(&manifest.version, &bytes));
                let ledger = match ledger {
                    None => None,
                    Some(l) => {
                        let lp = contained(folder, l).ok_or_else(|| {
                            diag(
                                "plugin.paths-contained",
                                &manifest.id,
                                format!("`{l}` must be a relative path inside the plugin"),
                            )
                        })?;
                        // Named but not written yet: nothing is published (the first
                        // `patchwork plugins ledger --publish` writes it).
                        match lp.is_file() {
                            true => Some(
                                read_json(&lp)
                                    .map_err(|m| diag("ledger.valid-json", &manifest.id, m))?,
                            ),
                            false => None,
                        }
                    }
                };
                ledgers.push(ledger);
            }
            _ => profiles.push(read_json(&path).map_err(|m| diag(rule, &manifest.id, m))?),
        }
    }
    Ok(LoadedPlugin {
        path: folder.to_path_buf(),
        manifest,
        packs,
        identities,
        ledgers,
        profiles,
        natives,
        language_packs,
    })
}

fn contained(folder: &Path, rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    p.components()
        .all(|c| matches!(c, PathPart::Normal(_)))
        .then(|| folder.join(p))
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let len = std::fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if len > MAX_FILE_BYTES {
        return Err(format!(
            "{}: {len} bytes exceeds the {MAX_FILE_BYTES}-byte limit",
            path.display()
        ));
    }
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let bytes = read_bytes(path)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

fn diag(rule: &'static str, subject: impl Into<String>, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        rule,
        subject: subject.into(),
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_container_rule_names_a_bool_field_of_its_type() {
        let (reg, diags) = Registry::build(built_in_packs());
        assert!(diags.is_empty(), "{diags:?}");
        let rules = |field: &str| {
            let profile = serde_json::json!({
                "id": "p", "label": "P", "plugin": "p@1", "admits": ["architecture.group"],
                "nodes": [{ "type": "architecture.group", "shape": "pill", "container": field }],
            });
            let profile: render::RenderProfile = serde_json::from_value(profile).unwrap();
            let found = render::validate("p", &profile, &reg);
            found
                .iter()
                .filter(|d| d.rule == "renderer.container-field")
                .count()
        };
        assert_eq!(rules("container"), 0);
        assert_eq!(rules("includes"), 1, "a link isn't a field");
        assert_eq!(rules("nothing"), 1);
    }

    #[test]
    fn the_built_in_packs_are_numbered_and_match_their_published_ledgers() {
        for (namespace, pack, ledger) in BUILT_IN_PACKS {
            let pack: BlockPack = serde_json::from_str(pack).unwrap();
            let ledger: pw_core::ledger::Ledger = serde_json::from_str(ledger).unwrap();
            assert_eq!(pack.namespace, *namespace);
            assert!(pw_core::ledger::check_numbers(namespace, &pack).is_empty());
            assert!(pw_core::ledger::check(&pack, &ledger).is_empty());
            assert!(pw_core::ledger::unpublished(&pack, Some(&ledger)).is_empty());
        }
    }

    use super::*;

    #[test]
    fn a_language_pack_component_resolves_its_program_and_stays_inside_the_plugin() {
        let dir = std::env::temp_dir().join(format!("pw-language-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let write = |id: &str, program: &str| {
            std::fs::create_dir_all(dir.join(id)).unwrap();
            std::fs::write(
                dir.join(id).join("plugin.json"),
                format!(
                    r#"{{"manifestVersion": 1, "id": "{id}", "title": "{id}", "version": "1.0.0", "components": [
                        {{"kind": "languagePack", "id": "pack", "title": "Pack", "program": "{program}", "languages": ["x"]}}]}}"#
                ),
            )
            .unwrap();
        };
        write("good", "bin/pack");
        write("escapes", "../pack");
        let loaded = load(std::slice::from_ref(&dir));
        let good = loaded
            .plugins
            .iter()
            .find(|p| p.manifest.id == "good")
            .unwrap();
        assert_eq!(good.language_packs[0].languages, ["x"]);
        assert_eq!(
            good.language_packs[0].program,
            dir.join("good").join(program_file("bin/pack"))
        );
        assert!(
            loaded
                .diagnostics
                .iter()
                .any(|d| d.rule == "plugin.paths-contained" && d.subject == "escapes"),
            "{:?}",
            loaded.diagnostics
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_that_is_itself_a_plugin_loads_as_that_plugin() {
        let parent = std::env::temp_dir().join(format!("pw-plugin-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&parent);
        let dir = parent.join("alone");
        std::fs::create_dir_all(dir.join("native")).unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            r#"{"manifestVersion": 1, "id": "alone", "title": "Alone", "version": "1.0.0", "components": []}"#,
        )
        .unwrap();
        let loaded = load(std::slice::from_ref(&dir));
        let ids: Vec<_> = loaded.plugins.iter().map(|p| &p.manifest.id).collect();
        assert_eq!(ids, ["alone"], "{:?}", loaded.diagnostics);
        let _ = std::fs::remove_dir_all(&parent);
    }

    #[test]
    fn the_load_order_puts_listed_plugins_first_and_later_ones_win() {
        let dir = std::env::temp_dir().join(format!("pw-load-order-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for id in ["alpha", "beta", "gamma"] {
            std::fs::create_dir_all(dir.join(id)).unwrap();
            std::fs::write(
                dir.join(id).join("plugin.json"),
                format!(
                    r#"{{"manifestVersion": 1, "id": "{id}", "title": "{id}", "version": "1.0.0", "components": []}}"#
                ),
            )
            .unwrap();
        }
        let ids = |order: &[&str]| -> Vec<String> {
            let order: Vec<String> = order.iter().map(|s| (*s).to_owned()).collect();
            load_ordered(std::slice::from_ref(&dir), &order)
                .plugins
                .iter()
                .map(|p| p.manifest.id.clone())
                .collect()
        };
        let unordered = ids(&[]);
        let ordered = ids(&["gamma", "alpha"]);
        let unknown = ids(&["nope", "beta"]);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(unordered, ["alpha", "beta", "gamma"], "discovery order");
        assert_eq!(
            ordered,
            ["gamma", "alpha", "beta"],
            "listed first, the rest after"
        );
        assert_eq!(
            unknown,
            ["beta", "alpha", "gamma"],
            "unknown ids are skipped"
        );
    }

    #[test]
    fn drawing_code_takes_a_claim_and_rules_and_hides_nothing() {
        use render::{CodeNodeRule, CodeRules, NodeRule, NodeShape, RenderProfile};
        let reg = load(&[]).registry;
        let rule = |ty: &str| NodeRule {
            ty: ty.into(),
            shape: NodeShape::Circle,
            enter: None,
            open: None,
            container: None,
            code: true,
            related: vec![],
            related_incoming: vec![],
            icon: None,
            reason: None,
        };
        let profile = |ty: &str, shape: Option<NodeShape>| RenderProfile {
            id: "p".into(),
            label: "p".into(),
            plugin: "x@1".into(),
            description: String::new(),
            admits: vec![],
            nodes: vec![rule(ty)],
            edges: vec![],
            code: shape.map(|shape| CodeRules {
                nodes: vec![CodeNodeRule {
                    tag: None,
                    shape,
                    icon: None,
                }],
                references: vec![],
                subroutine: None,
            }),
        };
        let rules = |p: &RenderProfile| -> Vec<&'static str> {
            render::validate("p", p, &reg)
                .iter()
                .map(|d| d.rule)
                .collect()
        };
        let system = "architecture.system";
        assert_eq!(rules(&profile(system, Some(NodeShape::Circle))), [""; 0]);
        assert_eq!(rules(&profile(system, None)), ["renderer.code-claim"]);
        assert_eq!(
            rules(&profile("architecture.group", Some(NodeShape::Circle))),
            ["renderer.code-claim"],
            "a group claims no code"
        );
        assert_eq!(
            rules(&profile(system, Some(NodeShape::Hidden))),
            ["renderer.hidden-reason"]
        );
    }

    /// PatchWork's fixture plugins (`tests/fixtures/plugins`): test data, never the default plugins.
    fn fixture_plugins() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins")
    }

    #[test]
    fn profiles_that_admit_any_acf_come_last_and_without_one_nothing_is_the_default() {
        let loaded = load(&[fixture_plugins()]);
        let generic: Vec<_> = loaded
            .profiles
            .iter()
            .map(|p| p.profile.admits.is_empty())
            .collect();
        assert!(
            generic.windows(2).all(|w| w[0] <= w[1]),
            "generic profiles last"
        );
        // Without any plugin folder there is no profile, so no default: plain text.
        let empty = std::env::temp_dir().join(format!("pw-plugins-none-{}", std::process::id()));
        std::fs::create_dir_all(&empty).unwrap();
        let none = load(std::slice::from_ref(&empty));
        assert!(none.profiles.is_empty());
        let acf: pw_core::acf::ConceptFile = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1, "blocks": [{ "id": "a", "type": "core.abstract" }]
        }))
        .unwrap();
        let acf = acf.document(&none.registry).unwrap();
        assert_eq!(none.admissions(&acf).1, None);
        let _ = std::fs::remove_dir_all(&empty);
    }

    #[test]
    fn a_profile_admits_its_types_and_the_generic_one_takes_the_rest() {
        let loaded = load(&[fixture_plugins()]);
        let acf = |ty: &str| -> pw_core::acf::ConceptFile {
            serde_json::from_value(serde_json::json!({
                "schemaVersion": 1, "blocks": [{ "id": "a", "type": ty }]
            }))
            .unwrap()
        };
        let (_, default) = loaded.admissions(&acf("fx.system").document(&loaded.registry).unwrap());
        assert_eq!(default.as_deref(), Some("fixture-graph:graph"));
        let (list, default) =
            loaded.admissions(&acf("core.abstract").document(&loaded.registry).unwrap());
        assert_eq!(default.as_deref(), Some("fixture-graph:any"));
        assert_eq!(list[0].admits, "none");
    }

    #[test]
    fn a_rule_naming_a_template_tag_reaches_the_template_base() {
        let mut packs = built_in_packs();
        let pack = serde_json::json!({ "namespace": "stack", "templates": [
            { "id": "server", "number": 1, "base": "architecture.system", "label": "Server",
              "tags": ["stack.tier"] }] });
        packs.push(("stack".into(), serde_json::from_value(pack).unwrap()));
        let (reg, diags) = Registry::build(packs);
        assert!(diags.is_empty(), "{diags:?}");
        let profile = serde_json::json!({
            "id": "p", "label": "P", "plugin": "p@1", "admits": ["stack.tier"],
            "nodes": [{ "type": "stack.tier", "shape": "box", "enter": "subsystems",
                        "related": ["stitches"], "relatedIncoming": ["systems"] }],
        });
        let profile: render::RenderProfile = serde_json::from_value(profile).unwrap();
        let found = render::validate("p", &profile, &reg);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn profiles_are_validated_against_the_registry() {
        let reg = Registry::with_core();
        let p: RenderProfile = serde_json::from_value(serde_json::json!({
            "id": "x", "label": "X", "plugin": "nope@1",
            "nodes": [{ "type": "core.workspace", "shape": "box", "enter": "missing" }],
            "edges": [{ "type": "core.workspace", "from": "roots", "to": "roots" }]
        }))
        .unwrap();
        let rules: Vec<_> = render::validate("p:x", &p, &reg)
            .into_iter()
            .map(|d| d.rule)
            .collect();
        assert!(rules.contains(&"renderer.link-declared"));
        assert!(rules.contains(&"renderer.edge-ends-single"));
    }

    #[test]
    fn escaping_paths_are_rejected() {
        assert!(contained(Path::new("p"), "../x.json").is_none());
        assert!(contained(Path::new("p"), "blocks/x.json").is_some());
    }

    #[test]
    fn a_session_comes_back_with_the_hosts_indices_or_not_at_all() {
        let dirs =
            [std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins")];
        let host = load(&dirs);
        let session = Session::of(&host);
        let bytes = serde_json::to_vec(&session).unwrap();
        let back: Session = serde_json::from_slice(&bytes).unwrap();
        let copy = back.clone().load().unwrap();
        assert_eq!(copy.registry.index_check(), host.registry.index_check());
        assert_eq!(copy.session_id(), host.session_id());
        assert_eq!(copy.profiles.len(), host.profiles.len());
        assert_eq!(copy.pack_identities(), host.pack_identities());
        for t in host.registry.types() {
            let ix = host.registry.ix(&t.id).unwrap();
            assert_eq!(copy.registry.at(ix).id, t.id);
        }
        let mut wrong = back;
        wrong.index_check ^= 1;
        assert!(wrong.load().is_err(), "a mismatch is refused");
    }
}

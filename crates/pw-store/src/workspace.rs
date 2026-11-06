//! Work Space definitions (ADR 0007, ADR 0018).
//!
//! A `patchwork.workspace.json` names the roots worked on together: a plain, versioned,
//! bounded config file, as Nif Kit's Work Space profiles are (ADR 0018 amendment 1). The Work
//! Space's ACF view is built from it in memory ([`Workspace::view`]). **Primary** roots are the
//! code under development: plugins and ACF files are discovered there, and edits go there.
//! **Reference** roots are read-only material — the reference library (`references/manifest.json`
//! expands to one root per repository, carrying its purpose and area), a sibling project, docs.
//! Like Nif Kit's Additional paths, they are browsable and searchable but never written.
//!
//! Roots are arranged in **groups** with any name (`Patchwork`, `Plugins`, `References`,
//! `External Dependencies`): the Explorer's top-level dropdowns, in definition order. A group is
//! placement only — what a root *is* (primary or reference) is its `role`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use pw_core::acf::{Block, ConceptFile};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The Work Space definition: a config file (ADR 0018 amendment 1).
pub const FILE_NAME: &str = "patchwork.workspace.json";
/// Names the app's Work Space for tools run outside the app: the definition is the app's, in its
/// data folder, and a tool built from a repository has another data folder (ADR 0027).
pub const WORKSPACE_ENV: &str = "PW_WORKSPACE";
/// The retired W1a form, an ACF of the built-in `core.*` types: still read when a folder has no
/// `patchwork.workspace.json` (reported).
pub const RETIRED_ACF_NAME: &str = "patchwork.workspace.acf";
/// Where the Stitches between repositories live, relative to the definition.
pub const STITCHES_FILE: &str = "architecture/workspace.acf";
/// Separates a root id from a root-relative path in a Work Space ACF's `paths`
/// (`acf-graph:native/**`) and in the code files and facts mapped onto it (ADR 0018 amendment 2).
pub const ROOT_SEP: char = ':';
/// Prefixes of language packs' item selectors in `paths` (`item:a::b::c`): never root ids, so
/// a claim reads the same whatever the roots are called.
pub const SELECTOR_PREFIXES: &[&str] = &["item", "rust"];

/// A root-qualified path split into its root id and the root-relative rest; a path without a
/// qualifier (`crates/**`) is `(None, path)`. A qualifier is a root id: letters, digits, `-`,
/// `_` and `.`, before the first `:`, and never a selector prefix ([`SELECTOR_PREFIXES`]).
pub fn split_qualified(path: &str) -> (Option<&str>, &str) {
    match path.split_once(ROOT_SEP) {
        Some((q, rest))
            if !q.is_empty()
                && !SELECTOR_PREFIXES.contains(&q)
                && q.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) =>
        {
            (Some(q), rest)
        }
        _ => (None, path),
    }
}
pub const WORKSPACE_VERSION: u32 = 1;

/// Definition files larger than this are refused.
pub const MAX_FILE_BYTES: u64 = 1 << 20;
/// At most this many groups are read; the rest are reported.
pub const MAX_GROUPS: usize = 256;
/// At most this many declared roots are read (reference-manifest roots not counted).
pub const MAX_ROOTS: usize = 4096;
/// At most this many `architecture` entries per root.
pub const MAX_ARCHITECTURE: usize = 64;

/// The Work Space definition in `dir`: the config file, else the retired ACF.
pub fn definition_in(dir: &Path) -> Option<PathBuf> {
    [FILE_NAME, RETIRED_ACF_NAME]
        .iter()
        .map(|n| dir.join(n))
        .find(|f| f.is_file())
}

/// Whether `path` names a Work Space definition (either form).
pub fn is_definition(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
        n.eq_ignore_ascii_case(FILE_NAME) || n.eq_ignore_ascii_case(RETIRED_ACF_NAME)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    /// Code under development: plugins and ACFs are discovered here; writes are allowed.
    Primary,
    /// Read-only material: browsable and searchable, never written, no plugin discovery.
    Reference,
}

/// A root as written in the definition file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RootDecl {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where the root sits in the Work Space, relative to the definition (ADR 0028). This
    /// machine's checkout is at its place unless a location says otherwise.
    #[serde(rename = "place", alias = "path")]
    pub path: String,
    pub role: Role,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Root-relative paths (`/`-separated) hidden from this root: e.g. `references` when those
    /// are mounted as their own reference roots, or build output.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    /// A repository's version control (`jj`, `git`, `none`); `None` for a plain folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vcs: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// The root's own ACFs, relative to the root.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub architecture: Vec<String>,
    /// How Rebuild builds it (a repository's `build` field, ADR 0018).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<serde_json::Value>,
}

/// Expand a reference-library manifest into reference roots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReferenceManifest {
    /// The manifest (`references/manifest.json`), relative to the definition file.
    pub path: String,
    /// Where the clones live, relative to the definition file; `PW_REFERENCES_DIR` overrides.
    pub clones: String,
}

/// A named group of roots: one top-level dropdown in the Explorer. Its roots, and the roots a
/// reference manifest expands to, are listed under it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GroupDecl {
    /// Any name, shown as written.
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<RootDecl>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_manifest: Option<ReferenceManifest>,
}

/// `patchwork.workspace.json` (`schemas/workspace.schema.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Definition {
    pub workspace_version: u32,
    /// The Work Space's stable id (ADR 0028): its `.patchwork` and this machine's locations are
    /// bound to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The test root: versioned builds, `New`, `Base` (ADR 0018), relative to the definition.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<String>,
    /// The ACF holding the Stitches between repositories (ids qualified by root id), relative to
    /// the definition: its root is a `core.workspace` block linking only `stitches`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stitches: Option<String>,
    /// The **Work Space ACF** (ADR 0018 amendment 2), relative to the definition: one authored
    /// ACF holding the architecture of every primary root, whose Systems claim other roots'
    /// files by root-qualified paths (`acf-graph:native/**`). With it, roots list no `architecture`
    /// and there is no `stitches` file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acf: Option<String>,
    /// The Work Space's **edits ACF** (ADR 0022), relative to the definition: pending influence
    /// proposals. Never a claims file: no root's `architecture` lists it, and it is not `acf`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edits: Option<String>,
    /// The plugin whose language pack this Work Space uses (ADR 0036): a process has one pack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language_pack: Option<String>,
    /// The roots, by group, in the order the Explorer shows them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<GroupDecl>,
    /// Ungrouped roots (the older form): each primary root is its own group, named after it;
    /// reference roots go to `References`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<RootDecl>,
    /// Ungrouped reference manifest (the older form): its roots go to `References`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_manifest: Option<ReferenceManifest>,
}

impl Definition {
    /// The definition an island's tree opens with (ADR 0026): only `placed`'s roots, each at its
    /// folder in the tree, and `acf` as the Work Space ACF. The test root, the edits ACF and the
    /// reference library stay the origin's, so a tree can't reach them through it.
    pub fn merged_down(
        &self,
        placed: &BTreeMap<String, String>,
        acf: Option<String>,
    ) -> Definition {
        let groups = self
            .groups
            .iter()
            .filter_map(|g| {
                let roots: Vec<RootDecl> = g
                    .roots
                    .iter()
                    .filter_map(|r| {
                        let path = placed.get(&r.id)?.clone();
                        Some(RootDecl { path, ..r.clone() })
                    })
                    .collect();
                (!roots.is_empty()).then(|| GroupDecl {
                    name: g.name.clone(),
                    description: g.description.clone(),
                    roots,
                    reference_manifest: None,
                })
            })
            .collect();
        Definition {
            language_pack: None,
            workspace_version: self.workspace_version,
            id: self.id.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            tests: None,
            stitches: None,
            acf,
            edits: None,
            groups,
            roots: vec![],
            reference_manifest: None,
        }
    }
}

/// The group ungrouped reference roots fall into.
pub const REFERENCES: &str = "References";

/// A resolved root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Root {
    pub id: String,
    pub name: String,
    /// The group it is listed under.
    pub group: String,
    pub path: PathBuf,
    pub role: Role,
    pub read_only: bool,
    pub description: String,
    /// Reference-library area (`language`, `analysis`, `proof`, …), when from a manifest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<String>,
    pub exclude: Vec<String>,
    /// A repository's version control (`jj`, `git`, `none`); `None` for a plain folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vcs: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// The root's own ACFs (`core.acf` blocks it links as `architecture`), resolved.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub architecture: Vec<PathBuf>,
    /// How Rebuild builds it (`steps`, `outputs`; ADR 0018).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<serde_json::Value>,
    /// The folder exists (a reference may not be cloned yet).
    pub exists: bool,
}

impl Root {
    /// Whether `path` (inside this root) is hidden by `exclude`.
    pub fn excludes(&self, path: &Path) -> bool {
        let Ok(rel) = path.strip_prefix(&self.path) else {
            return false;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        self.exclude
            .iter()
            .any(|e| rel == *e || rel.starts_with(&format!("{e}/")))
    }
}

/// A resolved group: its name and description; its roots name it in `group`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub name: String,
    pub description: String,
    /// Groups in the order the Explorer shows them.
    pub groups: Vec<Group>,
    /// The definition file, or `None` for an implicit single-root Work Space.
    pub file: Option<PathBuf>,
    pub roots: Vec<Root>,
    /// The Work Space root as a root, for its own files ([`Workspace::top_of`]).
    #[serde(skip)]
    pub top: Option<Root>,
    /// Problems found while resolving (unreadable manifest, duplicate ids, …).
    pub problems: Vec<String>,
    /// The test root, resolved (`tests` on the Work Space; ADR 0018): where Rebuild puts
    /// versioned builds and the `New` and `Base` copies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tests: Option<PathBuf>,
    /// The Stitches ACF (`stitches`), resolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stitches: Option<PathBuf>,
    /// The Work Space ACF (`acf`), resolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acf: Option<PathBuf>,
    /// The plugin whose language pack it uses, if it names one (ADR 0036).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language_pack: Option<String>,
    /// The edits ACF (`edits`), resolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edits: Option<PathBuf>,
    /// The definition as read, groups normalized (the older ungrouped form folded in): what
    /// [`Workspace::view`] is built from.
    #[serde(skip)]
    pub definition: Option<Definition>,
}

/// `path` with `.` and `..` resolved, without touching the disk.
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// `path` in a form two spellings of it share: lexical, without Windows's verbatim prefix.
fn comparable(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    lexical(Path::new(text.strip_prefix(r"\\?\").unwrap_or(&text)))
}

/// Whether `dir` directly holds plugin folders (sub-folders with a `plugin.json`).
fn holds_plugins(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|rd| {
        rd.flatten()
            .take(4096)
            .any(|e| e.path().join("plugin.json").is_file())
    })
}

/// The `plugins` folder in the program's own folder `dir`, when it holds any.
fn beside(dir: &Path) -> Option<PathBuf> {
    let plugins = dir.join("plugins");
    holds_plugins(&plugins).then_some(plugins)
}

/// The plugin folders of the Work Space at or above `dir` (the nearest folder holding a
/// Work Space definition; without one, `dir` as one primary root). How tests and tools
/// find PatchWork's plugins: through the Work Space, never a fixed path.
pub fn plugin_dirs_near(dir: &Path) -> Vec<PathBuf> {
    Workspace::discover(dir).plugin_dirs()
}

fn resolve(base: &Path, p: &str) -> PathBuf {
    let p = Path::new(p);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    };
    joined.canonicalize().unwrap_or(joined)
}

impl Workspace {
    /// A Work Space of one primary root (no definition file).
    pub fn implicit(dir: &Path) -> Workspace {
        let path = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        let name = path
            .file_name()
            .map_or_else(|| "Work Space".into(), |n| n.to_string_lossy().into_owned());
        Workspace {
            language_pack: None,
            name: name.clone(),
            description: String::new(),
            groups: vec![Group {
                name: name.clone(),
                description: String::new(),
            }],
            file: None,
            roots: vec![Root {
                id: name.to_lowercase(),
                group: name.clone(),
                name,
                exists: path.is_dir(),
                path,
                role: Role::Primary,
                read_only: false,
                description: String::new(),
                area: None,
                exclude: vec![],
                vcs: None,
                remote: None,
                architecture: vec![],
                build: None,
            }],
            problems: vec![],
            tests: None,
            stitches: None,
            acf: None,
            edits: None,
            definition: None,
            top: None,
        }
    }

    /// The definition at or above `dir` (ADR 0007 D4: `patchwork.workspace.json`, else the
    /// retired `patchwork.workspace.acf`), else an implicit Work Space of `dir`.
    pub fn discover(dir: &Path) -> Workspace {
        let Some(file) = dir.ancestors().find_map(definition_in) else {
            return Workspace::app_owned(dir).unwrap_or_else(|| Workspace::implicit(dir));
        };
        match Workspace::load(&file) {
            Ok(ws) => ws.stand_in_for(dir),
            Err(e) => {
                let mut ws = Workspace::implicit(dir);
                ws.problems.push(e);
                ws
            }
        }
    }

    /// The app's Work Space, when `dir` is in one of its primary roots: a folder needs no
    /// definition of its own (ADR 0027). `PW_WORKSPACE` names it, else the app's preferences.
    fn app_owned(dir: &Path) -> Option<Workspace> {
        let named = std::env::var_os(WORKSPACE_ENV)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| crate::prefs::load().workspace)?;
        let file = if named.is_file() {
            named
        } else {
            definition_in(&named)?
        };
        let here = dir.canonicalize().ok()?;
        let mut ws = match Workspace::load(&file) {
            Ok(ws) => ws,
            Err(e) => {
                let mut ws = Workspace::implicit(dir);
                ws.problems.push(e);
                return Some(ws);
            }
        };
        if !ws.primary().any(|r| here.starts_with(&r.path)) {
            return None;
        }
        ws.worktree_stands_in(&here);
        Some(ws)
    }

    /// [`Workspace::worktree_stands_in`] for a definition loaded by name: the caller's folder says
    /// which checkout it means, however the definition was found.
    pub fn stand_in_for(mut self, dir: &Path) -> Workspace {
        if let Ok(here) = dir.canonicalize() {
            self.worktree_stands_in(&here);
        }
        self
    }

    /// A git worktree beneath a root (`.git` is a file there) is that root on another branch: the
    /// run works on its files, and the other roots stay where the definition puts them. A submodule
    /// has a `.git` file too, and it's a repository of its own.
    fn worktree_stands_in(&mut self, here: &Path) {
        let Some(worktree) = here.ancestors().find(|d| {
            std::fs::read_to_string(d.join(".git"))
                .is_ok_and(|g| !g.replace('\\', "/").contains("/modules/"))
        }) else {
            return;
        };
        let Some(root) = self
            .roots
            .iter_mut()
            .filter(|r| worktree.starts_with(&r.path) && worktree != r.path)
            .max_by_key(|r| r.path.components().count())
        else {
            return;
        };
        let home = std::mem::replace(&mut root.path, worktree.to_path_buf());
        for file in [&mut self.acf, &mut self.edits, &mut self.stitches] {
            // A root's path is canonical and a file's is as the definition wrote it, so on
            // Windows only one of them has the verbatim prefix.
            let at = file.as_deref().map(comparable);
            let rest = at
                .as_ref()
                .and_then(|f| f.strip_prefix(comparable(&home)).ok());
            if let Some(rest) = rest {
                *file = Some(worktree.join(rest));
            }
        }
    }

    /// Load a definition: the config file, or the retired ACF form (`.acf`, reported).
    pub fn load(file: &Path) -> Result<Workspace, String> {
        let len = std::fs::metadata(file)
            .map_err(|e| format!("{}: {e}", file.display()))?
            .len();
        if len > MAX_FILE_BYTES {
            return Err(format!(
                "{}: {len} bytes exceeds the {MAX_FILE_BYTES}-byte limit",
                file.display()
            ));
        }
        let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let is_acf = file
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("acf"));
        let (mut def, mut problems) = if is_acf {
            let (mut def, mut problems) = definition_from_acf_bytes(&bytes)
                .map_err(|e| format!("{}: {e}", file.display()))?;
            problems.insert(0, format!(
                "{RETIRED_ACF_NAME} is the retired form of the Work Space definition (ADR 0018 amendment 1): replace it with `patchwork.workspace.json`"
            ));
            // Its Stitches are still where W1c put them: in the file itself.
            def.stitches = file.file_name().map(|n| n.to_string_lossy().into_owned());
            (def, problems)
        } else {
            let def: Definition =
                serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", file.display()))?;
            if def.workspace_version != WORKSPACE_VERSION {
                return Err(format!(
                    "{}: workspaceVersion {} is not {WORKSPACE_VERSION}",
                    file.display(),
                    def.workspace_version
                ));
            }
            (def, Vec::new())
        };
        let base = file.parent().unwrap_or(Path::new("."));
        // Bounded (AGENTS rule 6): what is beyond a limit is reported, never read silently.
        if def.groups.len() > MAX_GROUPS {
            problems.push(format!(
                "{} groups: only the first {MAX_GROUPS} are read",
                def.groups.len()
            ));
            def.groups.truncate(MAX_GROUPS);
        }
        let mut budget = MAX_ROOTS;
        for roots in def
            .groups
            .iter_mut()
            .map(|g| &mut g.roots)
            .chain(std::iter::once(&mut def.roots))
        {
            if roots.len() > budget {
                problems.push(format!(
                    "more than {MAX_ROOTS} roots: the rest are not read"
                ));
                roots.truncate(budget);
            }
            budget -= roots.len();
            for r in roots.iter_mut() {
                if r.architecture.len() > MAX_ARCHITECTURE {
                    problems.push(format!(
                        "root `{}` names {} ACFs: only the first {MAX_ARCHITECTURE} are read",
                        r.id,
                        r.architecture.len()
                    ));
                    r.architecture.truncate(MAX_ARCHITECTURE);
                }
            }
        }
        // The older, ungrouped form becomes groups: each primary root its own, references in
        // `References`.
        let mut groups = def.groups.clone();
        for r in &def.roots {
            let name = match r.role {
                Role::Primary => r.name.clone().unwrap_or_else(|| r.id.clone()),
                Role::Reference => REFERENCES.to_owned(),
            };
            let at = match groups.iter().position(|g| g.name == name) {
                Some(i) => i,
                None => {
                    groups.push(GroupDecl {
                        name,
                        description: String::new(),
                        roots: vec![],
                        reference_manifest: None,
                    });
                    groups.len() - 1
                }
            };
            groups[at].roots.push(r.clone());
        }
        if let Some(m) = &def.reference_manifest {
            match groups.iter_mut().find(|g| g.name == REFERENCES) {
                Some(g) if g.reference_manifest.is_none() => g.reference_manifest = Some(m.clone()),
                Some(_) => problems.push(format!("`{REFERENCES}` has two reference manifests")),
                None => groups.push(GroupDecl {
                    name: REFERENCES.to_owned(),
                    description: String::new(),
                    roots: vec![],
                    reference_manifest: Some(m.clone()),
                }),
            }
        }
        let mut roots: Vec<Root> = Vec::new();
        for g in &groups {
            for r in &g.roots {
                let path = root_override(&r.id)
                    .or_else(|| location(def.id.as_deref(), &r.id))
                    .unwrap_or_else(|| resolve(base, &r.path));
                roots.push(Root {
                    id: r.id.clone(),
                    name: r.name.clone().unwrap_or_else(|| r.id.clone()),
                    group: g.name.clone(),
                    exists: path.is_dir(),
                    read_only: r.role == Role::Reference,
                    architecture: r.architecture.iter().map(|a| path.join(a)).collect(),
                    path,
                    role: r.role,
                    description: r.description.clone(),
                    area: None,
                    exclude: r.exclude.clone(),
                    vcs: r.vcs.clone(),
                    remote: r.remote.clone(),
                    build: r.build.clone(),
                });
            }
            if let Some(m) = &g.reference_manifest {
                let clones = match std::env::var("PW_REFERENCES_DIR") {
                    Ok(d) if !d.is_empty() => PathBuf::from(d),
                    _ => resolve(base, &m.clones),
                };
                match reference_roots(&resolve(base, &m.path), &clones) {
                    Ok(refs) => roots.extend(refs.into_iter().map(|mut r| {
                        r.group = g.name.clone();
                        r
                    })),
                    Err(e) => problems.push(e),
                }
            }
        }
        let mut names = std::collections::HashSet::new();
        for g in &groups {
            if !names.insert(g.name.as_str()) {
                problems.push(format!("duplicate group `{}`", g.name));
            }
        }
        let mut seen = std::collections::HashSet::new();
        for r in &roots {
            if !seen.insert(r.id.as_str()) {
                problems.push(format!("duplicate root id `{}`", r.id));
            }
            if SELECTOR_PREFIXES.contains(&r.id.as_str()) {
                problems.push(format!(
                    "root id `{}` is a language pack's selector prefix (`{}:a::b`): a claim could not name this root; choose another id",
                    r.id, r.id
                ));
            }
            if !r.exists && r.role == Role::Primary {
                problems.push(format!(
                    "primary root `{}` does not exist: {}",
                    r.id,
                    r.path.display()
                ));
            }
        }
        let stitches = def.stitches.as_deref().map(|s| resolve(base, s));
        let tests = def.tests.as_deref().map(|t| resolve(base, t));
        let acf = def.acf.as_deref().map(|a| resolve(base, a));
        let edits = def.edits.as_deref().map(|e| resolve(base, e));
        // Pending intent is never a claims file (ADR 0022 D3).
        if let Some(e) = &edits {
            let same = |p: &Path| {
                p == e || matches!((p.canonicalize(), e.canonicalize()), (Ok(x), Ok(y)) if x == y)
            };
            if acf.as_deref().is_some_and(same) {
                problems.push(
                    "`edits` names the Work Space ACF: the edits ACF is never a claims file"
                        .to_owned(),
                );
            }
            for r in groups.iter().flat_map(|g| &g.roots) {
                let root = resolve(base, &r.path);
                if r.architecture.iter().any(|a| same(&root.join(a))) {
                    problems.push(format!(
                        "root `{}` lists the edits ACF in `architecture`: the edits ACF is never a claims file",
                        r.id
                    ));
                }
            }
        }
        // One Work Space ACF holds the whole architecture: per-root ACFs and a separate
        // Stitches ACF would be a second source of truth.
        if acf.is_some() {
            if def.stitches.is_some() {
                problems.push(
                    "`stitches` is not used with `acf`: the Work Space ACF holds every Stitch"
                        .to_owned(),
                );
            }
            for r in groups.iter().flat_map(|g| &g.roots) {
                if !r.architecture.is_empty() {
                    problems.push(format!(
                        "root `{}` lists `architecture`, which is not used with `acf`: the Work Space ACF holds every root's Systems",
                        r.id
                    ));
                }
            }
        }
        let definition = Definition {
            groups: groups.clone(),
            roots: vec![],
            reference_manifest: None,
            ..def.clone()
        };
        let folder = file.parent().unwrap_or(file);
        let top = Root {
            id: "workspace".to_owned(),
            name: definition.name.clone(),
            group: String::new(),
            path: folder
                .canonicalize()
                .unwrap_or_else(|_| folder.to_path_buf()),
            role: Role::Primary,
            read_only: false,
            description: String::new(),
            area: None,
            exclude: vec![],
            vcs: None,
            remote: None,
            architecture: vec![],
            build: None,
            exists: true,
        };
        Ok(Workspace {
            language_pack: def.language_pack.clone(),
            name: def.name,
            description: def.description,
            groups: groups
                .iter()
                .map(|g| Group {
                    name: g.name.clone(),
                    description: g.description.clone(),
                })
                .collect(),
            file: Some(file.to_path_buf()),
            roots,
            problems,
            tests,
            stitches,
            acf,
            edits,
            definition: Some(definition),
            top: Some(top),
        })
    }

    /// Every ACF of the Work Space: under its primary roots and its `architecture` folder, past
    /// what a root excludes. Bounded.
    pub fn acf_files(&self) -> Vec<PathBuf> {
        const SKIP: &[&str] = &[
            ".git",
            "target",
            "node_modules",
            ".lake",
            ".patchwork",
            "dist",
        ];
        const MAX_FILES: usize = 4096;
        let hidden: Vec<PathBuf> = (self.primary())
            .flat_map(|r| r.exclude.iter().map(|e| r.path.join(e)))
            .collect();
        let top = self.top.iter().map(|t| t.path.join("architecture"));
        let mut stack: Vec<PathBuf> = self.primary().map(|r| r.path.clone()).chain(top).collect();
        let mut out = Vec::new();
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for p in entries.flatten().map(|e| e.path()) {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                if p.is_dir() {
                    if !SKIP.contains(&name) && !hidden.contains(&p) {
                        stack.push(p);
                    }
                } else if p.extension().is_some_and(|e| e == "acf") && out.len() < MAX_FILES {
                    out.push(p);
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    pub fn primary(&self) -> impl Iterator<Item = &Root> {
        self.roots.iter().filter(|r| r.role == Role::Primary)
    }

    pub fn references(&self) -> impl Iterator<Item = &Root> {
        self.roots.iter().filter(|r| r.role == Role::Reference)
    }

    pub fn root(&self, id: &str) -> Option<&Root> {
        self.roots.iter().find(|r| r.id == id)
    }

    /// The Work Space root as a root, when `path` is one of its own files: the definition, or what's
    /// under `architecture` or `scripts`. No System claims code here (ADR 0028), and everything
    /// else below it belongs to a repository.
    pub fn top_of(&self, path: &Path) -> Option<&Root> {
        let top = self.top.as_ref()?;
        let path = lexical(path);
        let folder = self.home()?;
        let rel = path
            .strip_prefix(&top.path)
            .or_else(|_| path.strip_prefix(&folder))
            .ok()?;
        let first = rel.components().next()?.as_os_str().to_str()?;
        let own = rel == Path::new(FILE_NAME) || ["architecture", "scripts"].contains(&first);
        own.then_some(top)
    }

    /// The Work Space root: the definition's folder (ADR 0028), else the first primary root.
    pub fn home(&self) -> Option<PathBuf> {
        let folder = self.file.as_ref().and_then(|f| f.parent());
        folder
            .map(Path::to_path_buf)
            .or_else(|| self.primary().next().map(|r| r.path.clone()))
    }

    /// Where the definition places a root, lexically: its layout, whichever checkout stands in
    /// for it. With no definition, it's the root's folder.
    pub fn declared(&self, id: &str) -> Option<PathBuf> {
        let decl = self
            .definition
            .as_ref()
            .and_then(|d| d.groups.iter().flat_map(|g| &g.roots).find(|r| r.id == id));
        let folder = self.file.as_ref().and_then(|f| f.parent());
        match (decl, folder) {
            (Some(r), Some(folder)) => Some(lexical(&folder.join(&r.path))),
            _ => self.root(id).map(|r| r.path.clone()),
        }
    }

    /// An ACF's identity for what is kept about it per file (its binding history, H3): its
    /// path in the root that holds it, `<root id>:<path>` (`patchwork:architecture/workspace.acf`),
    /// `/`-separated; a file outside every root, its absolute path. The full path, so two files
    /// with one name stay distinct, and a copy never shares the original's identity; moving a
    /// file gives it a new one. The same file under two Work Space definitions has two.
    pub fn acf_identity(&self, path: &Path) -> String {
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let slash = |p: &Path| p.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
        match self
            .owner_of(&path)
            .and_then(|r| path.strip_prefix(&r.path).ok().map(|rel| (r, rel)))
        {
            Some((r, rel)) => format!("{}{ROOT_SEP}{}", r.id, slash(rel)),
            None => slash(&path),
        }
    }

    /// Whether `path` is the Work Space's edits ACF (ADR 0022).
    pub fn is_edits_acf(&self, path: &Path) -> bool {
        self.edits.as_deref().is_some_and(|a| {
            a == path || matches!((a.canonicalize(), path.canonicalize()), (Ok(x), Ok(y)) if x == y)
        })
    }

    /// Whether `path` is this Work Space's ACF (`acf`), whose code is every primary root's.
    pub fn is_workspace_acf(&self, path: &Path) -> bool {
        self.acf.as_deref().is_some_and(|a| {
            a == path || matches!((a.canonicalize(), path.canonicalize()), (Ok(x), Ok(y)) if x == y)
        })
    }

    /// The primary root whose code an architecture ACF describes: the one holding the file (a
    /// repository's own ACF describes that repository), else the first primary root. For the
    /// Work Space ACF this is its **home** root: its files are unqualified, other primary
    /// roots' files are qualified by their id (ADR 0018 amendment 2).
    pub fn code_root(&self, acf: &Path) -> Option<&Root> {
        let acf = acf.canonicalize().unwrap_or_else(|_| acf.to_path_buf());
        self.owner_of(&acf)
            .filter(|r| r.role == Role::Primary)
            .or_else(|| self.primary().next())
    }

    /// The root containing `path` (most specific wins) and whether it may be written.
    pub fn owner_of(&self, path: &Path) -> Option<&Root> {
        self.roots
            .iter()
            .filter(|r| path.starts_with(&r.path) && !r.excludes(path))
            .max_by_key(|r| r.path.components().count())
    }

    /// Plugin folders: a **primary** root that is a plugin (a plugin's own repository) or directly
    /// holds plugin folders, else every directory named `plugins` within two levels of it
    /// (excluded paths skipped), then the `plugins` folder beside the program, so a portable copy
    /// loads its own. Reference roots never contribute plugins. `PW_PLUGIN_DIRS` (a path list)
    /// replaces all of it; so do the plugin folders the preferences name (a test copy's own,
    /// `pw_store::prefs`) while one of them exists: a moved copy's are all gone.
    pub fn plugin_dirs(&self) -> Vec<PathBuf> {
        // A test copy launched by Rebuild (ADR 0018) loads only its own plugins, never the
        // repositories' freshly built ones: `PW_PLUGIN_DIRS` replaces discovery.
        if let Some(dirs) = std::env::var_os("PW_PLUGIN_DIRS").filter(|d| !d.is_empty()) {
            return std::env::split_paths(&dirs).collect();
        }
        let named = crate::prefs::load().plugin_dirs;
        if named.iter().any(|d| d.is_dir()) {
            return named;
        }
        let mut out = Vec::new();
        for root in self.primary() {
            // A root that is itself a plugin, or a folder of plugin folders.
            if root.path.join("plugin.json").is_file() || holds_plugins(&root.path) {
                out.push(root.path.clone());
                continue;
            }
            let mut level = vec![root.path.clone()];
            for _ in 0..3 {
                let mut next = Vec::new();
                for dir in level {
                    let Ok(rd) = std::fs::read_dir(&dir) else {
                        continue;
                    };
                    let mut subs: Vec<PathBuf> = rd
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.is_dir())
                        .collect();
                    subs.sort();
                    for p in subs {
                        if root.excludes(&p) {
                            continue;
                        }
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                        if name == "plugins" {
                            out.push(p);
                        } else if !name.starts_with('.')
                            && !matches!(name, "target" | "node_modules" | "dist")
                        {
                            next.push(p);
                        }
                    }
                }
                level = next;
            }
        }
        let program = std::env::current_exe().ok();
        out.extend(program.and_then(|p| beside(p.parent()?)));
        out
    }
}

/// One reference root per manifest entry: clones under `clones/<id>`, `local` entries in place;
/// an entry's `exclude` hides root-relative folders, as on a Work Space root.
fn reference_roots(manifest: &Path, clones: &Path) -> Result<Vec<Root>, String> {
    let text =
        std::fs::read_to_string(manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let v: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let repos = v["repos"]
        .as_array()
        .ok_or_else(|| format!("{}: no `repos` array", manifest.display()))?;
    Ok(repos
        .iter()
        .filter_map(|r| {
            let id = r["id"].as_str()?;
            let path = match r["local"].as_str() {
                Some(local) => PathBuf::from(local),
                None => clones.join(id),
            };
            Some(Root {
                id: id.to_owned(),
                name: id.to_owned(),
                group: REFERENCES.to_owned(),
                exists: path.is_dir(),
                path,
                role: Role::Reference,
                read_only: true,
                description: r["purpose"].as_str().unwrap_or_default().to_owned(),
                area: r["area"].as_str().map(str::to_owned),
                exclude: r["exclude"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|e| e.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                vcs: None,
                remote: None,
                architecture: vec![],
                build: None,
            })
        })
        .collect())
}

/// The built-in view types the Work Space is shown in (`crates/pw-core/src/core-blocks.json`).
const WORKSPACE: &str = "core.workspace";
const GROUP: &str = "core.group";
const ROOT: &str = "core.root";
const REPO: &str = "core.repo";
const ACF: &str = "core.acf";
const SUMMARY: &str = "core.summary";
const NOTE: &str = pw_core::registry::NOTE;

/// Where `PW_ROOTS` (`id=path;id=path`, set by `--root-path`) puts root `id`, overriding the
/// definition: a worktree has no sibling of its repository, so a relative root would dangle.
fn root_override(id: &str) -> Option<PathBuf> {
    std::env::var("PW_ROOTS")
        .ok()?
        .split(';')
        .filter_map(|e| e.split_once('='))
        .find(|(k, _)| *k == id)
        .map(|(_, v)| PathBuf::from(v))
}

/// Where this machine keeps root `id`, when that isn't its place: local data, in the app's data
/// folder, never tracked (ADR 0028).
fn location(workspace: Option<&str>, id: &str) -> Option<PathBuf> {
    let file = crate::prefs::data_dir()
        .join("workspaces")
        .join(workspace?)
        .join("locations.json");
    let locations: BTreeMap<String, PathBuf> =
        serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    locations.get(id).cloned()
}

/// How deep groups may nest inside groups.
const MAX_GROUP_DEPTH: usize = 8;
/// The view's Work Space block when there is no Stitches ACF to take the id from.
const VIEW_ID: &str = "ws";

/// Whether `ty` is one of the view types the Work Space view synthesizes itself.
fn is_view_type(ty: &str) -> bool {
    matches!(ty, WORKSPACE | GROUP | ROOT | REPO | ACF)
}

/// `grp.<name>`: lowercase ASCII letters and digits, `-` for the rest.
fn group_id(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    format!("grp.{}", if slug.is_empty() { "group" } else { slug })
}

impl Workspace {
    /// The Work Space as an ACF of the built-in view types (ADR 0018 amendment 1), built in
    /// memory from the definition: what the `workspace` render profile draws and `patchwork
    /// check` validates. The Stitches ACF (`stitches`) gives its Work Space block's id and
    /// `stitches`, and every block it holds that is not a view type. Read-only: it is never
    /// written back. Problems reading the Stitches ACF are returned beside it.
    pub fn view(&self) -> (ConceptFile, Vec<String>) {
        let mut problems = Vec::new();
        // The Work Space ACF (ADR 0018 amendment 2) is shown as its home repository's ACF.
        let home = self
            .acf
            .as_deref()
            .and_then(|a| self.code_root(a).map(|r| (r.id.clone(), r.path.clone(), a)));
        let stitches = self.stitches.as_deref().and_then(|p| {
            crate::mount::read_bounded(p)
                .and_then(|b| {
                    pw_core::encoding::read_acf(&b).map_err(|e| format!("{}: {e}", p.display()))
                })
                .map_err(|e| problems.push(e))
                .ok()
        });
        let empty = Definition {
            language_pack: None,
            id: None,
            workspace_version: WORKSPACE_VERSION,
            name: self.name.clone(),
            description: String::new(),
            groups: vec![],
            roots: vec![],
            reference_manifest: None,
            tests: None,
            stitches: None,
            acf: None,
            edits: None,
        };
        let def = self.definition.as_ref().unwrap_or(&empty);
        let owner = stitches.as_ref().and_then(|s| {
            s.roots
                .iter()
                .filter_map(|r| s.blocks.iter().find(|b| &b.id == r))
                .find(|b| b.ty == WORKSPACE)
        });
        if stitches.is_some() && owner.is_none() {
            problems.push(format!(
                "the Stitches ACF has no `{WORKSPACE}` root block to own its Stitches"
            ));
        }
        let ws_id = owner.map_or_else(|| VIEW_ID.to_owned(), |b| b.id.clone());
        let block = |id: &str, ty: &str, name: Option<&str>| Block {
            id: id.to_owned(),
            ty: ty.to_owned(),
            template: None,
            name: name.map(str::to_owned),
            fields: serde_json::Map::new(),
            links: BTreeMap::new(),
        };
        let text = |v: &str| serde_json::Value::String(v.to_owned());
        // A description is a `core.summary` note (N1) owned by its block.
        let describe = |b: &mut Block, description: &str, notes: &mut Vec<Block>| {
            if description.is_empty() {
                return;
            }
            let id = format!("{}.summary", b.id);
            let mut n = block(&id, NOTE, None);
            n.template = Some(SUMMARY.to_owned());
            n.fields.insert("text".into(), text(description));
            b.links.insert("notes".into(), vec![id]);
            notes.push(n);
        };
        let mut notes = Vec::new();
        let mut ws = block(&ws_id, WORKSPACE, Some(&def.name));
        describe(&mut ws, &def.description, &mut notes);
        if let Some(t) = &def.tests {
            ws.fields.insert("tests".into(), text(t));
        }
        let mut blocks = Vec::new();
        let (mut roots, mut groups) = (Vec::new(), Vec::new());
        for g in &def.groups {
            let mut id = group_id(&g.name);
            let mut n = 2;
            while groups.contains(&id) {
                id = format!("{}-{n}", group_id(&g.name));
                n += 1;
            }
            let mut gb = block(&id, GROUP, Some(&g.name));
            describe(&mut gb, &g.description, &mut notes);
            let mut includes = Vec::new();
            let mut members = Vec::new();
            for r in &g.roots {
                let ty = if r.vcs.is_some() { REPO } else { ROOT };
                let mut rb = block(&r.id, ty, r.name.as_deref());
                rb.fields.insert("path".into(), text(&r.path));
                let role = match r.role {
                    Role::Primary => "primary",
                    Role::Reference => "reference",
                };
                rb.fields.insert("role".into(), text(role));
                if !r.exclude.is_empty() {
                    rb.fields
                        .insert("exclude".into(), serde_json::json!(r.exclude));
                }
                describe(&mut rb, &r.description, &mut notes);
                for (k, v) in [("vcs", &r.vcs), ("remote", &r.remote)] {
                    if let Some(v) = v {
                        rb.fields.insert(k.into(), text(v));
                    }
                }
                if let Some(b) = &r.build {
                    rb.fields.insert("build".into(), b.clone());
                }
                let mut arch = Vec::new();
                let workspace_acf =
                    home.as_ref()
                        .filter(|(id, ..)| *id == r.id)
                        .map(|(_, path, a)| match a.strip_prefix(path) {
                            Ok(rel) => rel
                                .to_string_lossy()
                                .replace(std::path::MAIN_SEPARATOR, "/"),
                            // Beside the roots, at the Work Space root (ADR 0028).
                            Err(_) => a.to_string_lossy().into_owned(),
                        });
                for (i, a) in r
                    .architecture
                    .iter()
                    .chain(workspace_acf.iter())
                    .enumerate()
                {
                    let aid = match i {
                        0 => format!("{}.architecture", r.id),
                        _ => format!("{}.architecture.{}", r.id, i + 1),
                    };
                    let name = Path::new(a).file_name().map(|n| n.to_string_lossy());
                    let mut ab = block(&aid, ACF, name.as_deref());
                    ab.fields.insert("path".into(), text(a));
                    arch.push(aid);
                    members.push(ab);
                }
                if !arch.is_empty() {
                    rb.links.insert("architecture".into(), arch);
                }
                includes.push(r.id.clone());
                roots.push(r.id.clone());
                members.insert(0, rb);
                blocks.append(&mut members);
            }
            if let Some(m) = &g.reference_manifest {
                let mid = format!("{id}.manifest");
                let mut mb = block(&mid, ACF, Some(&g.name));
                mb.fields.insert("path".into(), text(&m.path));
                mb.fields
                    .insert("format".into(), text("reference-manifest"));
                mb.fields.insert("clones".into(), text(&m.clones));
                includes.push(mid);
                blocks.push(mb);
            }
            gb.links.insert("includes".into(), includes);
            groups.push(id);
            blocks.push(gb);
        }
        ws.links.insert("roots".into(), roots);
        ws.links.insert("groups".into(), groups);
        if let Some(o) = owner {
            if let Some(st) = o.links.get("stitches") {
                ws.links.insert("stitches".into(), st.clone());
            }
        }
        blocks.insert(0, ws);
        blocks.extend(notes);
        if let Some(s) = stitches {
            blocks.extend(s.blocks.into_iter().filter(|b| !is_view_type(&b.ty)));
        }
        (
            ConceptFile {
                schema_version: pw_core::acf::ACF_SCHEMA_VERSION,
                roots: vec![ws_id],
                blocks,
            },
            problems,
        )
    }
}

/// Where a new Work Space's dedicated ACF goes, relative to its definition.
pub const ACF_FILE: &str = "architecture/workspace.acf";

/// Where a new Work Space's edits ACF goes (ADR 0022), beside its dedicated ACF.
pub const EDITS_FILE: &str = "architecture/workspace.edits.acf";

/// What [`create`] made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Created {
    pub definition: PathBuf,
    pub acf: PathBuf,
    /// The ACF was already there and became the Work Space's (never overwritten).
    pub adopted: bool,
    /// The edits ACF (ADR 0022), created empty or adopted.
    pub edits: PathBuf,
    pub workspace: Workspace,
}

/// Create a Work Space in `dir` (created if missing): its definition, `patchwork.workspace.json`,
/// with `dir` as its one primary root, and its **dedicated ACF** at [`ACF_FILE`], which the
/// definition names (`acf`). A Work Space has exactly one; every other ACF in it is the user's,
/// for whatever abstraction they model, in the same format. Refused when `dir` already has a
/// definition; an ACF already at [`ACF_FILE`] is adopted, never overwritten. The root's version
/// control is detected (`.jj`, then `.git`). Creators are serialized by the definition's save
/// lock, so a rollback only ever removes the ACF its own call created.
pub fn create(dir: &Path, name: Option<&str>) -> Result<Created, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let definition = dir.join(FILE_NAME);
    // One creator at a time (P1's lock on the definition's name): another cannot adopt the ACF
    // this one is about to create and then lose it to this one's rollback.
    let _lock = crate::mount::SaveLock::take(&definition)?;
    if let Some(d) = definition_in(dir) {
        return Err(format!(
            "{} is already a Work Space ({}): nothing was written",
            dir.display(),
            d.display()
        ));
    }
    let folder = dir
        .canonicalize()
        .ok()
        .and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "Work Space".to_owned());
    let name = name.map_or(folder, str::to_owned);
    let mut id: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_owned();
    if id.is_empty() || SELECTOR_PREFIXES.contains(&id.as_str()) {
        id = format!("root-{id}").trim_end_matches('-').to_owned();
    }
    let vcs = [("jj", ".jj"), ("git", ".git")]
        .iter()
        .find(|(_, d)| dir.join(d).exists())
        .map(|(v, _)| (*v).to_owned());
    let acf = dir.join(ACF_FILE);
    let adopted = acf.exists();
    if !adopted {
        if let Some(parent) = acf.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        write_new(&acf, &pw_core::encoding::empty_acf())?;
    }
    let edits = dir.join(EDITS_FILE);
    let made_edits = !edits.exists();
    if made_edits {
        if let Err(e) = write_new(&edits, &pw_core::encoding::empty_acf()) {
            if !adopted {
                let _ = std::fs::remove_file(&acf);
            }
            return Err(e);
        }
    }
    let def = Definition {
        language_pack: None,
        id: None,
        workspace_version: WORKSPACE_VERSION,
        name: name.clone(),
        description: String::new(),
        tests: None,
        stitches: None,
        acf: Some(ACF_FILE.to_owned()),
        edits: Some(EDITS_FILE.to_owned()),
        groups: vec![GroupDecl {
            name: name.clone(),
            description: String::new(),
            roots: vec![RootDecl {
                id,
                name: Some(name),
                path: ".".into(),
                role: Role::Primary,
                description: String::new(),
                exclude: vec!["target".into(), "node_modules".into()],
                vcs,
                remote: None,
                architecture: Vec::new(),
                build: None,
            }],
            reference_manifest: None,
        }],
        roots: Vec::new(),
        reference_manifest: None,
    };
    let text = serde_json::to_string_pretty(&def).map_err(|e| e.to_string())? + "\n";
    write_new(&definition, text.as_bytes()).inspect_err(|_| {
        if !adopted {
            let _ = std::fs::remove_file(&acf);
        }
        if made_edits {
            let _ = std::fs::remove_file(&edits);
        }
    })?;
    let workspace = Workspace::load(&definition)?;
    Ok(Created {
        definition,
        acf,
        adopted,
        edits,
        workspace,
    })
}

/// Write a file that must not exist yet (never overwriting one another process made meanwhile).
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Where a Work Space writes its view for ACF tools, beside its definition: derived, rewritten
/// from the definition whenever it is opened, and ignored by version control (`.patchwork/`).
pub const VIEW_FILE: &str = ".patchwork/workspace.view.acf";

impl Workspace {
    /// Write the Work Space view ([`Workspace::view`]) as a plain ACF of `core.*` blocks at
    /// [`VIEW_FILE`] beside the definition, so the ACF tools (the `acf` plugin, `patchwork scene`,
    /// `acf:*` functions) read it like any ACF and never the definition's own format. Root paths
    /// are written absolute (the view lives one folder down); everything else is as the view
    /// builds it. Returns the file and what building the view could not read.
    pub fn write_view(&self) -> Result<(PathBuf, Vec<String>), String> {
        let file = self
            .file
            .as_deref()
            .ok_or("this Work Space has no definition file to write a view beside")?;
        let dir = file.parent().unwrap_or(Path::new("."));
        let (mut acf, mut unread) = self.view();
        unread.extend(self.problems.iter().cloned());
        for b in &mut acf.blocks {
            if b.ty != ROOT && b.ty != REPO {
                continue;
            }
            if let Some(serde_json::Value::String(p)) = b.fields.get_mut("path") {
                let abs = resolve(dir, p);
                *p = abs.to_string_lossy().replace('\\', "/");
            }
        }
        let out = dir.join(VIEW_FILE);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let bytes = pw_core::encoding::encode_core(&acf)?;
        // Rewrite only when it changed, so a reader watching it reloads only on real changes.
        if std::fs::read(&out).ok().as_deref() != Some(bytes.as_slice()) {
            std::fs::write(&out, bytes).map_err(|e| format!("{}: {e}", out.display()))?;
        }
        Ok((out, unread))
    }
}

/// [`definition_from_acf`] on either encoding (ADR 0019's dual reader): the binary one decodes
/// without plugins, which the Work Space must, since it is read before any plugin is found.
fn definition_from_acf_bytes(bytes: &[u8]) -> Result<(Definition, Vec<String>), String> {
    let acf = pw_core::encoding::read_acf(bytes)?;
    let text = serde_json::to_string(&acf).map_err(|e| e.to_string())?;
    definition_from_acf(&text)
}

/// A retired Work Space ACF (ADR 0018 W1a) as the definition the config file gives: its `core.workspace`
/// block, the `core.group`s it lists (in order) with the `core.root` / `core.repo` blocks they
/// include, and `core.acf` blocks in the `reference-manifest` format as reference manifests.
/// Read structurally, since these types are built in; `patchwork check` validates the file
/// against the block model. Roots the Work Space owns but no group places get a group of their
/// own, as in the older form. Nested groups place their roots in the outermost group.
fn definition_from_acf(text: &str) -> Result<(Definition, Vec<String>), String> {
    use serde_json::Value;
    let doc: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let blocks: Vec<&Value> = doc["blocks"]
        .as_array()
        .ok_or("no `blocks` array")?
        .iter()
        .collect();
    let by_id = |id: &str| blocks.iter().copied().find(|b| b["id"] == id);
    let ty = |b: &Value| b["type"].as_str().unwrap_or_default().to_owned();
    let ids = |b: &Value, label: &str| -> Vec<String> {
        b["links"][label]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let text_field = |b: &Value, name: &str| b["fields"][name].as_str().map(str::to_owned);
    // A description is its block's `core.summary` note.
    let summary_of = |b: &Value| {
        ids(b, "notes")
            .iter()
            .filter_map(|n| by_id(n))
            .find(|n| n["template"].as_str() == Some(SUMMARY))
            .and_then(|n| text_field(n, "text"))
    };
    let strings = |b: &Value, name: &str| -> Vec<String> {
        b["fields"][name]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let roots_listed: Vec<String> = doc["roots"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let ws = roots_listed
        .iter()
        .filter_map(|id| by_id(id))
        .chain(blocks.iter().copied())
        .find(|b| ty(b) == WORKSPACE)
        .ok_or(format!("no `{WORKSPACE}` block"))?;
    let mut problems = Vec::new();
    let root_decl = |b: &Value| -> Result<RootDecl, String> {
        let id = b["id"].as_str().unwrap_or_default().to_owned();
        let path = text_field(b, "path").ok_or(format!("root `{id}` has no `path`"))?;
        let role = match text_field(b, "role").as_deref() {
            None | Some("primary") => Role::Primary,
            Some("reference") => Role::Reference,
            Some(other) => {
                return Err(format!(
                    "root `{id}`: role `{other}` is not primary or reference"
                ))
            }
        };
        let architecture = ids(b, "architecture")
            .iter()
            .filter_map(|a| by_id(a))
            .filter(|a| ty(a) == ACF)
            .filter_map(|a| text_field(a, "path"))
            .collect();
        Ok(RootDecl {
            name: b["name"].as_str().map(str::to_owned),
            description: summary_of(b).unwrap_or_default(),
            exclude: strings(b, "exclude"),
            vcs: text_field(b, "vcs"),
            remote: text_field(b, "remote"),
            build: b["fields"].get("build").cloned(),
            architecture,
            id,
            path,
            role,
        })
    };
    let owned = ids(ws, "roots");
    let mut placed = std::collections::HashSet::new();
    let mut groups = Vec::new();
    for gid in ids(ws, "groups") {
        let Some(g) = by_id(&gid).filter(|g| ty(g) == GROUP) else {
            problems.push(format!("group `{gid}` is not a `{GROUP}` block"));
            continue;
        };
        let mut decl = GroupDecl {
            name: g["name"].as_str().unwrap_or(&gid).to_owned(),
            description: summary_of(g).unwrap_or_default(),
            roots: vec![],
            reference_manifest: None,
        };
        // Depth-bounded walk of what the group places (groups inside groups flatten into it).
        let mut stack: Vec<(String, usize)> = ids(g, "includes")
            .into_iter()
            .rev()
            .map(|i| (i, 1))
            .collect();
        while let Some((id, depth)) = stack.pop() {
            let Some(b) = by_id(&id) else {
                problems.push(format!(
                    "group `{gid}` includes `{id}`, which is not in the file"
                ));
                continue;
            };
            match ty(b).as_str() {
                ROOT | REPO => {
                    if !placed.insert(id.clone()) {
                        continue; // already listed under an earlier group
                    }
                    if !owned.contains(&id) {
                        problems.push(format!("root `{id}` is placed in `{gid}` but not one of the Work Space's `roots`"));
                    }
                    match root_decl(b) {
                        Ok(r) => decl.roots.push(r),
                        Err(e) => problems.push(e),
                    }
                }
                ACF if text_field(b, "format").as_deref() == Some("reference-manifest") => {
                    let manifest = ReferenceManifest {
                        path: text_field(b, "path").unwrap_or_default(),
                        clones: text_field(b, "clones").unwrap_or_else(|| "references".into()),
                    };
                    if decl.reference_manifest.replace(manifest).is_some() {
                        problems.push(format!("group `{gid}` has two reference manifests"));
                    }
                }
                ACF => problems.push(format!(
                    "group `{gid}` places the ACF `{id}`; mounted ACFs are not shown in the Explorer yet"
                )),
                GROUP if depth < MAX_GROUP_DEPTH => {
                    stack.extend(ids(b, "includes").into_iter().rev().map(|i| (i, depth + 1)));
                }
                GROUP => problems.push(format!("group `{id}` is nested deeper than {MAX_GROUP_DEPTH}")),
                other => problems.push(format!("group `{gid}` places `{id}` of type `{other}`, which the Explorer does not list")),
            }
        }
        groups.push(decl);
    }
    // Owned roots no group places: a group of their own (the older form's rule).
    let mut loose = Vec::new();
    for id in &owned {
        if placed.contains(id) {
            continue;
        }
        match by_id(id).filter(|b| matches!(ty(b).as_str(), ROOT | REPO)) {
            Some(b) => match root_decl(b) {
                Ok(r) => loose.push(r),
                Err(e) => problems.push(e),
            },
            None => problems.push(format!(
                "the Work Space's root `{id}` is not a `{ROOT}` or `{REPO}` block"
            )),
        }
    }
    Ok((
        Definition {
            language_pack: None,
            id: None,
            workspace_version: WORKSPACE_VERSION,
            name: ws["name"].as_str().unwrap_or("Work Space").to_owned(),
            description: summary_of(ws).unwrap_or_default(),
            groups,
            roots: loose,
            reference_manifest: None,
            tests: text_field(ws, "tests"),
            stitches: None,
            acf: None,
            edits: None,
        },
        problems,
    ))
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_portable_copy_finds_the_plugins_beside_it() {
        let dir = std::env::temp_dir().join(format!("pw-beside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("plugins/empty")).unwrap();
        assert_eq!(
            super::beside(&dir),
            None,
            "a `plugins` folder with no plugin"
        );
        assert_eq!(super::beside(&dir.join("missing")), None);
        std::fs::write(dir.join("plugins/empty/plugin.json"), "{}").unwrap();
        assert_eq!(super::beside(&dir), Some(dir.join("plugins")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_work_space_has_its_one_dedicated_acf() {
        let dir = std::env::temp_dir().join(format!("pw-ws-create-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let c = create(&dir.join("My Shop"), None).unwrap();
        assert!(!c.adopted);
        assert_eq!(
            std::fs::read(&c.acf).unwrap(),
            pw_core::encoding::empty_acf()
        );
        assert!(c.workspace.is_workspace_acf(&c.acf));
        assert!(c.workspace.is_edits_acf(&c.edits) && !c.workspace.is_edits_acf(&c.acf));
        assert_eq!(
            std::fs::read(&c.edits).unwrap(),
            pw_core::encoding::empty_acf()
        );
        let def: Definition =
            serde_json::from_str(&std::fs::read_to_string(&c.definition).unwrap()).unwrap();
        assert_eq!(def.name, "My Shop");
        assert_eq!(def.acf.as_deref(), Some(ACF_FILE));
        assert_eq!(def.groups[0].roots[0].id, "my-shop");
        assert!(
            c.workspace.problems.is_empty(),
            "{:?}",
            c.workspace.problems
        );
        // Never twice, never over an existing definition.
        assert!(create(&dir.join("My Shop"), None)
            .unwrap_err()
            .contains("already a Work Space"));
        // An ACF already there is adopted, not overwritten.
        let other = dir.join("kept");
        std::fs::create_dir_all(other.join("architecture")).unwrap();
        let mine = pw_core::encoding::empty_acf();
        std::fs::write(other.join(ACF_FILE), &mine).unwrap();
        let c = create(&other, Some("Kept")).unwrap();
        assert!(c.adopted);
        assert_eq!(std::fs::read(&c.acf).unwrap(), mine);
        // Concurrent creators of one folder: one wins, the rest are refused, and the winner's
        // definition and ACF are both there.
        let race = dir.join("race");
        let results: Vec<Result<Created, String>> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..6).map(|_| s.spawn(|| create(&race, None))).collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(
            results.iter().filter(|r| r.is_ok()).count(),
            1,
            "{results:?}"
        );
        assert!(race.join(FILE_NAME).is_file() && race.join(ACF_FILE).is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap()
    }

    #[test]
    fn patchwork_workspace_has_a_primary_root_and_the_reference_library() {
        let ws = Workspace::discover(&repo());
        assert_eq!(ws.name, "PatchWork");
        assert!(ws.problems.is_empty(), "{:?}", ws.problems);
        // Defined by the config file (ADR 0018 amendment 1); its whole architecture, both
        // repositories, in one Work Space ACF (amendment 2): no per-root ACFs, no Stitches ACF.
        assert!(ws.file.as_deref().is_some_and(|f| f.ends_with(FILE_NAME)));
        assert!(ws
            .acf
            .as_deref()
            .is_some_and(|f| f.ends_with("architecture/workspace.acf") && f.is_file()));
        assert!(ws.stitches.is_none());
        let definition = ws.file.as_deref().and_then(Path::parent).unwrap();
        assert_eq!(ws.tests, Some(resolve(definition, "../PatchWork-Test")));
        let groups: Vec<_> = ws.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(groups, ["Patchwork", "Plugins", "References"]);
        let primary: Vec<_> = ws.primary().map(|r| r.id.as_str()).collect();
        assert_eq!(primary[..2], ["patchwork", "acf-graph"]);
        assert_eq!(
            primary.len(),
            9,
            "PatchWork and one root per plugin (ADR 0029)"
        );
        let me = ws.root("patchwork").unwrap();
        assert_eq!(me.vcs.as_deref(), Some("git"));
        assert!(ws.primary().all(|r| r.architecture.is_empty()));
        assert!(ws.is_workspace_acf(ws.acf.as_ref().unwrap()));
        // A plugin's repository is itself a plugin folder.
        let plugin = ws.root("acf-graph").unwrap();
        assert!(ws.plugin_dirs().contains(&plugin.path));
        let scip = ws.root("scip").expect("scip reference root");
        assert!(scip.read_only && scip.role == Role::Reference);
        assert_eq!(scip.area.as_deref(), Some("language"));
        assert!(ws
            .root("nifkit")
            .is_some_and(|r| r.path.ends_with("NifKit")));
        assert!(ws.references().count() >= 37);
    }

    #[test]
    fn one_workspace_acf_is_its_home_repositorys_acf_in_the_view() {
        let ws = Workspace::discover(&repo());
        let (acf, problems) = ws.view();
        assert!(problems.is_empty(), "{problems:?}");
        let b = |id: &str| acf.blocks.iter().find(|b| b.id == id).unwrap();
        // The view still shows groups and repositories (Rebuild, Launch); the repository that
        // holds the Work Space ACF links it, the other repository links none.
        assert_eq!(
            b("patchwork").links["architecture"],
            ["patchwork.architecture"]
        );
        assert_eq!(
            Path::new(b("patchwork.architecture").fields["path"].as_str().unwrap()),
            ws.acf.as_deref().unwrap()
        );
        assert!(!b("acf-graph").links.contains_key("architecture"));
        assert!(!b("ws").links.contains_key("stitches"));
        // With `acf`, per-root ACFs and a Stitches ACF are a second source of truth: reported.
        let dir = std::env::temp_dir().join(format!("pw-ws-acf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(
            dir.join(FILE_NAME),
            r#"{ "workspaceVersion": 1, "name": "T", "acf": "w.acf", "stitches": "s.acf",
                 "groups": [{ "name": "A", "roots": [{ "id": "a", "path": "a", "role": "primary", "architecture": ["x.acf"] }] }] }"#,
        )
        .unwrap();
        let ws = Workspace::discover(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(ws
            .problems
            .iter()
            .any(|p| p.contains("`stitches` is not used with `acf`")));
        assert!(ws
            .problems
            .iter()
            .any(|p| p.contains("root `a` lists `architecture`")));
    }

    /// A Work Space in the per-repository form (ADR 0018 amendment 1): two repositories with
    /// their own ACFs, a Stitches ACF between them, and a reference manifest.
    fn per_repo_fixture(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pw-ws-fx-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["me", "plugins", "architecture"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(dir.join("refs.json"), r#"{ "repos": [] }"#).unwrap();
        std::fs::write(
            dir.join(FILE_NAME),
            r#"{ "workspaceVersion": 1, "name": "T", "tests": "../T-Test", "stitches": "architecture/workspace.acf",
                 "groups": [
                   { "name": "Patchwork", "roots": [{ "id": "patchwork", "path": "me", "role": "primary", "vcs": "git",
                     "architecture": ["architecture/patchwork.acf"], "build": { "steps": [] } }] },
                   { "name": "Plugins", "roots": [{ "id": "plugins", "path": "plugins", "role": "primary", "vcs": "git",
                     "architecture": ["architecture/plugins.acf"] }] },
                   { "name": "References", "referenceManifest": { "path": "refs.json", "clones": "refs" } } ] }"#,
        )
        .unwrap();
        let pack = r#"{ "namespace": "architecture", "types": [{ "id": "stitch", "number": 1, "title": "Stitch" }] }"#;
        let (reg, _) = pw_core::registry::Registry::build([(
            "architecture".to_owned(),
            serde_json::from_str(pack).unwrap(),
        )]);
        std::fs::write(
            dir.join(STITCHES_FILE),
            pw_core::encoding::import_json(
                            r#"{ "schemaVersion": 1, "roots": ["ws"], "blocks": [
                 { "id": "ws", "type": "core.workspace", "links": { "stitches": ["st.a", "st.b"] } },
                 { "id": "st.a", "type": "architecture.stitch", "links": { "systems": ["plugins/sys.p", "patchwork/sys.core"] } },
                 { "id": "st.b", "type": "architecture.stitch", "links": { "systems": ["plugins/sys.q", "patchwork/sys.core"] } } ] }"#
                    .as_bytes(),
                &reg,
                &BTreeMap::new(),
            )
            .unwrap(),
        )
        .unwrap();
        dir
    }

    #[test]
    fn a_retired_workspace_acf_places_repos_in_groups_and_reports_what_it_cannot_place() {
        let dir = std::env::temp_dir().join(format!("pw-store-ws-acf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["app", "lib", "loose", "notes"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(
            dir.join(RETIRED_ACF_NAME),
            pw_core::encoding::import_core(
                            r#"{ "schemaVersion": 1, "roots": ["ws"], "blocks": [
                { "id": "ws", "type": "core.workspace", "name": "T",
                  "links": { "roots": ["app", "lib", "loose", "notes"], "groups": ["g.code", "g.docs", "g.bad"] } },
                { "id": "g.code", "type": "core.group", "name": "Code", "links": { "includes": ["app", "g.inner"] } },
                { "id": "g.inner", "type": "core.group", "name": "Inner", "links": { "includes": ["lib", "app"] } },
                { "id": "g.docs", "type": "core.group", "name": "Docs", "links": { "includes": ["notes", "mounted", "missing"] } },
                { "id": "g.bad", "type": "core.repo", "name": "Not a group", "fields": { "path": "app" } },
                { "id": "app", "type": "core.repo", "name": "App", "fields": { "path": "app", "vcs": "jj", "remote": "modfolio:app" },
                  "links": { "architecture": ["app.acf"] } },
                { "id": "app.acf", "type": "core.acf", "fields": { "path": "architecture/app.acf" } },
                { "id": "lib", "type": "core.root", "fields": { "path": "lib" } },
                { "id": "loose", "type": "core.root", "name": "Loose", "fields": { "path": "loose" } },
                { "id": "notes", "type": "core.root", "fields": { "path": "notes", "role": "reference" } },
                { "id": "mounted", "type": "core.acf", "fields": { "path": "other.acf" } }
            ] }"#
                    .as_bytes(),
            )
            .unwrap(),
        )
        .unwrap();
        let ws = Workspace::discover(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        let groups: Vec<_> = ws.groups.iter().map(|g| g.name.as_str()).collect();
        // A nested group places its roots in the outer one; a root no group places gets its own.
        assert_eq!(groups, ["Code", "Docs", "Loose"]);
        let placed: Vec<_> = ws
            .roots
            .iter()
            .map(|r| (r.id.as_str(), r.group.as_str()))
            .collect();
        assert_eq!(
            placed,
            [
                ("app", "Code"),
                ("lib", "Code"),
                ("notes", "Docs"),
                ("loose", "Loose")
            ]
        );
        let app = ws.root("app").unwrap();
        assert_eq!(
            (app.vcs.as_deref(), app.remote.as_deref()),
            (Some("jj"), Some("modfolio:app"))
        );
        assert!(app.architecture[0].ends_with("architecture/app.acf"));
        assert!(ws.root("notes").unwrap().read_only);
        assert_eq!(ws.problems.len(), 4, "{:?}", ws.problems);
        assert!(ws.problems[0].contains("retired"), "{:?}", ws.problems);
        assert!(ws
            .problems
            .iter()
            .any(|p| p.contains("`g.bad` is not a `core.group`")));
        assert!(ws
            .problems
            .iter()
            .any(|p| p.contains("places the ACF `mounted`")));
        assert!(ws
            .problems
            .iter()
            .any(|p| p.contains("`missing`, which is not in the file")));
    }

    #[test]
    fn the_view_is_the_w1_workspace_acf_built_from_the_config() {
        let dir = per_repo_fixture("view");
        let ws = Workspace::discover(&dir);
        let (acf, problems) = ws.view();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(acf.roots, ["ws"]);
        let b = |id: &str| acf.blocks.iter().find(|b| b.id == id).unwrap();
        let w = b("ws");
        assert_eq!(w.ty, "core.workspace");
        assert_eq!(
            w.links["groups"],
            ["grp.patchwork", "grp.plugins", "grp.references"]
        );
        assert_eq!(w.links["roots"], ["patchwork", "plugins"]);
        assert_eq!(w.links["stitches"].len(), 2);
        assert_eq!(w.fields["tests"], "../T-Test");
        let me = b("patchwork");
        assert_eq!(me.ty, "core.repo");
        assert_eq!(me.links["architecture"], ["patchwork.architecture"]);
        assert_eq!(
            b("patchwork.architecture").fields["path"],
            "architecture/patchwork.acf"
        );
        assert!(me.fields["build"]["steps"].is_array());
        assert_eq!(
            b("grp.references").links["includes"],
            ["grp.references.manifest"]
        );
        assert_eq!(
            b("grp.references.manifest").fields["format"],
            "reference-manifest"
        );
        // Valid against the built-in types, but for the Stitches (a plugin's type): the view
        // is checked against the full registry by `patchwork check`.
        let reg = pw_core::registry::Registry::with_core();
        let core_only = ConceptFile {
            blocks: acf
                .blocks
                .iter()
                .filter(|b| b.ty.starts_with("core."))
                .cloned()
                .map(|mut b| {
                    b.links.remove("stitches");
                    b
                })
                .collect(),
            ..acf.clone()
        };
        assert!(
            core_only.validate(&reg).is_empty(),
            "{:?}",
            core_only.validate(&reg)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_retired_acf_loads_as_the_same_workspace() {
        let dir = per_repo_fixture("migrate");
        let ws = Workspace::discover(&dir);
        let (view, _) = ws.view();
        // The view is what W1a wrote by hand: written out (binary, core blocks only, which a
        // core-only registry can encode) it loads as a retired definition with the same roots.
        let mut acf = view.clone();
        acf.blocks.retain(|b| b.ty.starts_with("core."));
        for b in &mut acf.blocks {
            b.links.remove("stitches");
        }
        let reg = pw_core::registry::Registry::with_core();
        let bytes = pw_core::encoding::encode(&acf, &reg, &std::collections::BTreeMap::new(), None)
            .unwrap();
        let file = dir.join(format!(".ws-bin-{}.acf", std::process::id()));
        std::fs::write(&file, &bytes).unwrap();
        let bin = Workspace::load(&file);
        let _ = std::fs::remove_file(&file);
        let bin = bin.unwrap();
        let ids = |w: &Workspace| w.roots.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&bin), ids(&ws));
        assert_eq!(bin.groups, ws.groups);
        assert!(bin.problems[0].contains("retired"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_view_is_written_as_a_plain_acf_and_acf_readers_never_read_the_definition() {
        let dir = std::env::temp_dir().join(format!("pw-ws-view-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let def = r#"{ "workspaceVersion": 1, "name": "T", "groups": [{ "name": "A", "roots": [{ "id": "a", "path": "a", "role": "primary", "vcs": "git" }] }] }"#;
        std::fs::write(dir.join(FILE_NAME), def).unwrap();
        std::fs::create_dir_all(dir.join("a")).unwrap();
        let ws = Workspace::load(&dir.join(FILE_NAME)).unwrap();
        let (file, _) = ws.write_view().unwrap();
        assert!(file.ends_with(VIEW_FILE));
        // An ACF of core.* blocks, read by the ACF tools like any ACF; root paths absolute.
        let reg = pw_core::registry::Registry::with_core();
        let view = crate::mount::View::open(&file, &reg).unwrap();
        let repo = view.acf.get("a").unwrap();
        assert_eq!(repo.ty, REPO);
        let path = repo.fields.get("path").unwrap();
        let path = path.as_str().unwrap();
        assert!(Path::new(path).is_absolute(), "{path}");
        // The definition itself is not an ACF to the ACF tools.
        assert!(crate::mount::View::open(&dir.join(FILE_NAME), &reg).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_definition_is_bounded() {
        let dir = std::env::temp_dir().join(format!("pw-ws-bounds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let groups: Vec<_> = (0..MAX_GROUPS + 2)
            .map(|i| serde_json::json!({ "name": format!("g{i}") }))
            .collect();
        let arch: Vec<_> = (0..MAX_ARCHITECTURE + 1)
            .map(|i| format!("a{i}.acf"))
            .collect();
        let def = serde_json::json!({
            "workspaceVersion": 1, "name": "B",
            "roots": [{ "id": "me", "path": ".", "role": "primary", "architecture": arch }],
            "groups": groups,
        });
        std::fs::write(dir.join(FILE_NAME), def.to_string()).unwrap();
        let ws = Workspace::discover(&dir);
        assert!(ws
            .problems
            .iter()
            .any(|p| p.contains("groups: only the first")));
        assert!(ws
            .problems
            .iter()
            .any(|p| p.contains("ACFs: only the first")));
        assert_eq!(ws.root("me").unwrap().architecture.len(), MAX_ARCHITECTURE);
        // Too large to read at all; an unknown key is refused.
        std::fs::write(dir.join(FILE_NAME), vec![b' '; MAX_FILE_BYTES as usize + 1]).unwrap();
        assert!(Workspace::load(&dir.join(FILE_NAME)).is_err());
        std::fs::write(
            dir.join(FILE_NAME),
            r#"{ "workspaceVersion": 1, "name": "B", "repos": [] }"#,
        )
        .unwrap();
        assert!(Workspace::load(&dir.join(FILE_NAME)).is_err_and(|e| e.contains("unknown field")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_acf_is_identified_by_its_root_and_path() {
        let ws = Workspace::discover(&repo());
        let me = ws.root("patchwork").unwrap();
        assert_eq!(
            ws.acf_identity(&me.path.join("architecture/workspace.acf")),
            "patchwork:architecture/workspace.acf"
        );
        let plugin = ws.root("acf-graph").unwrap();
        assert_eq!(
            ws.acf_identity(&plugin.path.join("x.acf")),
            "acf-graph:x.acf"
        );
    }

    #[test]
    fn the_work_space_root_holds_only_its_own_files() {
        let dir = std::env::temp_dir().join(format!("pw-ws-top-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app")).unwrap();
        std::fs::create_dir_all(dir.join("architecture")).unwrap();
        std::fs::write(
            dir.join(FILE_NAME),
            r#"{ "workspaceVersion": 1, "name": "T", "acf": "architecture/w.acf", "groups": [
                { "name": "A", "roots": [{ "id": "app", "place": "app", "role": "primary" }] }] }"#,
        )
        .unwrap();
        let ws = Workspace::load(&dir.join(FILE_NAME)).unwrap();
        assert!(ws.top_of(&dir.join(FILE_NAME)).is_some());
        assert!(ws.top_of(&dir.join("architecture/w.acf")).is_some());
        assert!(ws.top_of(&dir.join("scripts/gate.sh")).is_some());
        assert!(ws.top_of(&dir.join("app/src/lib.rs")).is_none());
        assert!(ws.top_of(&dir.join("notes.txt")).is_none());
        assert!(ws.top_of(&dir.join("../elsewhere/w.acf")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_worktree_beneath_a_root_stands_in_for_it() {
        let dir = std::env::temp_dir().join(format!("pw-ws-worktree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let worktree = dir.join("app/.claude/worktrees/w");
        std::fs::create_dir_all(worktree.join("architecture")).unwrap();
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        std::fs::write(worktree.join(".git"), "gitdir: elsewhere").unwrap();
        std::fs::write(
            dir.join(FILE_NAME),
            r#"{ "workspaceVersion": 1, "name": "T", "acf": "app/architecture/w.acf", "roots": [
                { "id": "app", "path": "app", "role": "primary" },
                { "id": "lib", "path": "lib", "role": "primary" }] }"#,
        )
        .unwrap();
        let mut ws = Workspace::load(&dir.join(FILE_NAME)).unwrap();
        let lib = ws.root("lib").unwrap().path.clone();
        let wt = worktree.canonicalize().unwrap();
        ws.worktree_stands_in(&wt.join("architecture"));
        assert_eq!(ws.root("app").unwrap().path, wt);
        assert_eq!(ws.acf, Some(wt.join("architecture/w.acf")));
        assert_eq!(ws.root("lib").unwrap().path, lib, "the other roots stay");
        // The definition is above every checkout, so finding it must do the same.
        let found = Workspace::discover(&worktree.join("architecture"));
        assert_eq!(found.root("app").unwrap().path, wt);
        // Named by file, the caller's folder still decides.
        let named = Workspace::load(&dir.join(FILE_NAME)).unwrap();
        let named = named.stand_in_for(&worktree.join("architecture"));
        assert_eq!(named.root("app").unwrap().path, wt);
        // A submodule isn't this root on another branch.
        let module = dir.join("app/vendor/sub");
        std::fs::create_dir_all(&module).unwrap();
        std::fs::write(module.join(".git"), "gitdir: ../../.git/modules/sub").unwrap();
        let ws = Workspace::discover(&module);
        assert_ne!(ws.root("app").unwrap().path, module.canonicalize().unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn root_qualified_paths_split_at_a_root_id() {
        assert_eq!(split_qualified("acf:native/**"), (Some("acf"), "native/**"));
        assert_eq!(split_qualified("crates/**"), (None, "crates/**"));
        // Not a root id before the `:`.
        assert_eq!(split_qualified("a b:c"), (None, "a b:c"));
        assert_eq!(split_qualified(":x"), (None, ":x"));
        // A selector prefix is never a root, and a root may not take its name.
        assert_eq!(split_qualified("rust:a::b"), (None, "rust:a::b"));
        let dir = std::env::temp_dir().join(format!("pw-ws-rust-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("r")).unwrap();
        std::fs::write(
            dir.join(FILE_NAME),
            r#"{ "workspaceVersion": 1, "name": "T", "roots": [{ "id": "rust", "path": "r", "role": "primary" }] }"#,
        )
        .unwrap();
        let ws = Workspace::discover(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            ws.problems.iter().any(|p| p.contains("selector prefix")),
            "{:?}",
            ws.problems
        );
    }

    #[test]
    fn the_workspace_acfs_code_is_every_primary_roots_files_qualified() {
        let ws = Workspace::discover(&repo());
        let acf = ws.acf.clone().unwrap();
        let (files, truncated, parts) = crate::search::code_files_for(&ws, &acf, &[], 200_000);
        assert!(!truncated);
        let ids: Vec<&str> = parts.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids[..2], ["patchwork", "acf-graph"], "the home root first");
        assert_eq!(
            (parts[0].prefix.as_str(), parts[1].prefix.as_str()),
            ("", "acf-graph:")
        );
        assert!(files.iter().any(|f| f.rel == "crates/pw-core/src/acf.rs"));
        assert!(files.iter().any(|f| f.rel == "acf-graph:native/src/lib.rs"));
        assert!(parts[1].rels.iter().any(|r| r == "native/src/lib.rs"));
        // Any other ACF describes its own root only.
        let (files, _, parts) =
            crate::search::code_files_for(&ws, &repo().join("examples/aws-shop.acf"), &[], 200_000);
        assert_eq!(parts.len(), 1);
        assert!(files.iter().all(|f| split_qualified(&f.rel).0.is_none()));
        // …unless its claims name another root: then it describes that root too.
        let (files, _, parts) = crate::search::code_files_for(
            &ws,
            &repo().join("examples/aws-shop.acf"),
            &["acf-graph".to_owned(), "scip".to_owned()],
            200_000,
        );
        let ids: Vec<&str> = parts.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            ["patchwork", "acf-graph"],
            "a reference root is never code"
        );
        assert!(files.iter().any(|f| f.rel == "acf-graph:native/src/lib.rs"));
        // The roots a graph's claims name, read by role.
        let acf: ConceptFile = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1, "roots": ["s"], "blocks": [
                { "id": "s", "type": "t.system", "fields": { "paths": ["crates/**", "acf:**", "rust:a::b"] } } ] }))
        .unwrap();
        let pack: pw_core::registry::BlockPack = serde_json::from_value(serde_json::json!({
            "namespace": "t", "types": [{ "id": "system", "number": 1, "title": "System",
                "fields": [{ "name": "paths", "number": 1, "type": "stringList", "role": "code" }] }] }))
        .unwrap();
        let (reg, diags) = pw_core::registry::Registry::build([("t".to_owned(), pack)]);
        assert!(diags.is_empty(), "{diags:?}");
        let acf = acf.document(&reg).unwrap();
        assert_eq!(crate::search::claimed_roots(&acf, &reg), ["acf"]);
    }

    #[test]
    fn an_acf_describes_the_primary_root_that_holds_it() {
        let ws = Workspace::discover(&repo());
        let me = ws.root("patchwork").unwrap();
        let plugin = ws.root("acf-graph").unwrap();
        let code_root = |p: &Path| ws.code_root(p).map(|r| r.id.as_str());
        assert_eq!(
            code_root(&me.path.join("architecture/workspace.acf")),
            Some("patchwork")
        );
        // Any other ACF in a root describes that root.
        assert_eq!(code_root(&plugin.path.join("x.acf")), Some("acf-graph"));
        // Outside every primary root (or in a reference root): the first primary root.
        assert_eq!(code_root(Path::new("/nowhere/x.acf")), Some("patchwork"));
        let scip = ws.root("scip").unwrap();
        assert_eq!(code_root(&scip.path.join("x.acf")), Some("patchwork"));
    }

    #[test]
    fn references_are_excluded_from_the_primary_root_and_from_plugins() {
        let ws = Workspace::discover(&repo());
        let main = ws.root("patchwork").unwrap();
        assert!(!ws.root("scip").unwrap().path.starts_with(&main.path));
        assert!(!main.excludes(&main.path.join("crates/pw-core")));
        for d in ws.plugin_dirs() {
            assert!(
                !d.to_string_lossy()
                    .replace('\\', "/")
                    .contains("/references/"),
                "{}",
                d.display()
            );
        }
        // A path inside a cloned reference belongs to that reference root, not to the repo.
        if let Some(scip) = ws.root("scip").filter(|r| r.exists) {
            let owner = ws.owner_of(&scip.path.join("scip.proto")).unwrap();
            assert_eq!(owner.id, "scip");
        }
    }

    #[test]
    fn groups_take_any_name_and_order_and_hold_any_role() {
        let dir = std::env::temp_dir().join(format!("pw-ws-groups-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["main", "plugs", "dep"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(
            dir.join(FILE_NAME),
            r#"{ "workspaceVersion": 1, "name": "W", "groups": [
                { "name": "External Dependencies", "roots": [{ "id": "dep", "path": "dep", "role": "reference" }] },
                { "name": "Patchwork", "roots": [{ "id": "main", "path": "main", "role": "primary" }] },
                { "name": "Plugins", "description": "Default plugins", "roots": [{ "id": "plugs", "path": "plugs", "role": "primary" }] }
            ] }"#,
        )
        .unwrap();
        let ws = Workspace::discover(&dir);
        assert!(ws.problems.is_empty(), "{:?}", ws.problems);
        let names: Vec<_> = ws.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["External Dependencies", "Patchwork", "Plugins"]);
        assert_eq!(ws.root("plugs").unwrap().group, "Plugins");
        assert_eq!(ws.root("dep").unwrap().role, Role::Reference);
        let primary: Vec<_> = ws.primary().map(|r| r.id.as_str()).collect();
        assert_eq!(primary, ["main", "plugs"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_without_a_definition_is_one_primary_root() {
        let dir = std::env::temp_dir().join(format!("pw-no-definition-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ws = Workspace::discover(&dir);
        assert!(ws.file.is_none());
        assert_eq!(ws.roots.len(), 1);
        assert_eq!(ws.roots[0].role, Role::Primary);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_definition_is_found_at_or_above_the_folder() {
        let ws = Workspace::discover(&repo().join("crates/pw-store/src"));
        assert_eq!(
            ws.file.as_deref().and_then(Path::file_name),
            Some(std::ffi::OsStr::new("patchwork.workspace.json"))
        );
    }
}

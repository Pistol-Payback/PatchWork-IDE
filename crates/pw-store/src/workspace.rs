//! Work Space definitions (ADR 0007).
//!
//! A `patchwork.workspace.json` names the roots worked on together. **Primary** roots are the
//! code under development: plugins and ACF files are discovered there, and edits go there.
//! **Reference** roots are read-only material — the reference library (`references/manifest.json`
//! expands to one root per repository, carrying its purpose and area), a sibling project, docs.
//! Like Nif Kit's Additional paths, they are browsable and searchable but never written.

use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "patchwork.workspace.json";
pub const WORKSPACE_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    /// Code under development: plugins and ACFs are discovered here; writes are allowed.
    Primary,
    /// Read-only material: browsable and searchable, never written, no plugin discovery.
    Reference,
}

/// A root as written in the definition file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RootDecl {
    pub id: String,
    /// Absolute, or relative to the definition file.
    pub path: String,
    pub role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Root-relative paths (`/`-separated) hidden from this root: e.g. `references` when those
    /// are mounted as their own reference roots, or build output.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
}

/// Expand a reference-library manifest into reference roots.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReferenceManifest {
    /// The manifest (`references/manifest.json`), relative to the definition file.
    pub path: String,
    /// Where the clones live, relative to the definition file; `PW_REFERENCES_DIR` overrides.
    pub clones: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Definition {
    pub workspace_version: u32,
    pub name: String,
    pub roots: Vec<RootDecl>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_manifest: Option<ReferenceManifest>,
}

/// A resolved root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Root {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub role: Role,
    pub read_only: bool,
    pub description: String,
    /// Reference-library area (`language`, `analysis`, `proof`, …), when from a manifest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<String>,
    pub exclude: Vec<String>,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub name: String,
    /// The definition file, or `None` for an implicit single-root Work Space.
    pub file: Option<PathBuf>,
    pub roots: Vec<Root>,
    /// Problems found while resolving (unreadable manifest, duplicate ids, …).
    pub problems: Vec<String>,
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
            name: name.clone(),
            file: None,
            roots: vec![Root {
                id: name.to_lowercase(),
                name,
                exists: path.is_dir(),
                path,
                role: Role::Primary,
                read_only: false,
                description: String::new(),
                area: None,
                exclude: vec![],
            }],
            problems: vec![],
        }
    }

    /// `dir/patchwork.workspace.json` if present, else an implicit Work Space of `dir`.
    pub fn discover(dir: &Path) -> Workspace {
        let file = dir.join(FILE_NAME);
        if file.is_file() {
            Workspace::load(&file).unwrap_or_else(|e| {
                let mut ws = Workspace::implicit(dir);
                ws.problems.push(e);
                ws
            })
        } else {
            Workspace::implicit(dir)
        }
    }

    pub fn load(file: &Path) -> Result<Workspace, String> {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let def: Definition =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        if def.workspace_version != WORKSPACE_VERSION {
            return Err(format!(
                "{}: workspaceVersion {} is not {WORKSPACE_VERSION}",
                file.display(),
                def.workspace_version
            ));
        }
        let base = file.parent().unwrap_or(Path::new("."));
        let mut problems = Vec::new();
        let mut roots: Vec<Root> = def
            .roots
            .iter()
            .map(|r| {
                let path = resolve(base, &r.path);
                Root {
                    id: r.id.clone(),
                    name: r.name.clone().unwrap_or_else(|| r.id.clone()),
                    exists: path.is_dir(),
                    read_only: r.role == Role::Reference,
                    path,
                    role: r.role,
                    description: r.description.clone(),
                    area: None,
                    exclude: r.exclude.clone(),
                }
            })
            .collect();
        if let Some(m) = &def.reference_manifest {
            let clones = match std::env::var("PW_REFERENCES_DIR") {
                Ok(d) if !d.is_empty() => PathBuf::from(d),
                _ => resolve(base, &m.clones),
            };
            match reference_roots(&resolve(base, &m.path), &clones) {
                Ok(refs) => roots.extend(refs),
                Err(e) => problems.push(e),
            }
        }
        let mut seen = std::collections::HashSet::new();
        for r in &roots {
            if !seen.insert(r.id.as_str()) {
                problems.push(format!("duplicate root id `{}`", r.id));
            }
            if !r.exists && r.role == Role::Primary {
                problems.push(format!(
                    "primary root `{}` does not exist: {}",
                    r.id,
                    r.path.display()
                ));
            }
        }
        Ok(Workspace {
            name: def.name,
            file: Some(file.to_path_buf()),
            roots,
            problems,
        })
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

    /// The root containing `path` (most specific wins) and whether it may be written.
    pub fn owner_of(&self, path: &Path) -> Option<&Root> {
        self.roots
            .iter()
            .filter(|r| path.starts_with(&r.path) && !r.excludes(path))
            .max_by_key(|r| r.path.components().count())
    }

    /// Plugin folders: every directory named `plugins` within two levels of a **primary** root
    /// (excluded paths skipped). Reference roots never contribute plugins.
    pub fn plugin_dirs(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for root in self.primary() {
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
        out
    }
}

/// One reference root per manifest entry: clones under `clones/<id>`, `local` entries in place.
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
                exists: path.is_dir(),
                path,
                role: Role::Reference,
                read_only: true,
                description: r["purpose"].as_str().unwrap_or_default().to_owned(),
                area: r["area"].as_str().map(str::to_owned),
                exclude: vec![],
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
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
        let primary: Vec<_> = ws.primary().map(|r| r.id.as_str()).collect();
        assert_eq!(primary, ["patchwork"]);
        let scip = ws.root("scip").expect("scip reference root");
        assert!(scip.read_only && scip.role == Role::Reference);
        assert_eq!(scip.area.as_deref(), Some("language"));
        assert!(ws
            .root("nifkit")
            .is_some_and(|r| r.path.ends_with("NifKit")));
        assert!(ws.references().count() >= 37);
    }

    #[test]
    fn references_are_excluded_from_the_primary_root_and_from_plugins() {
        let ws = Workspace::discover(&repo());
        let main = ws.root("patchwork").unwrap();
        assert!(main.excludes(&main.path.join("references/scip/scip.proto")));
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
    fn a_folder_without_a_definition_is_one_primary_root() {
        let dir = repo().join("crates");
        let ws = Workspace::discover(&dir);
        assert!(ws.file.is_none());
        assert_eq!(ws.roots.len(), 1);
        assert_eq!(ws.roots[0].role, Role::Primary);
    }
}

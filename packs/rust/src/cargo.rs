//! Build units from `cargo metadata` (no dependency resolution, `--no-deps`): packages, their
//! targets and declared dependencies with kind, rename, target condition and path. Replaces
//! line-reading `Cargo.toml`, which misses renames, inherited workspace dependencies and kinds.
//! Feature unification and the resolved graph are not computed here (declared, not resolved).

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnitTarget {
    /// `lib`, `bin`, `test`, `example`, `bench`, `custom-build`, `proc-macro`, …
    pub kind: Vec<String>,
    pub name: String,
    /// The crate name paths use (`pw-core` → `pw_core`).
    pub krate: String,
    /// Root-relative source root (`crates/pw-core/src/lib.rs`).
    pub src: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dep {
    /// Package depended on.
    pub package: String,
    /// The name code uses for it (a `rename`, else the package name), `-` → `_`.
    pub name: String,
    /// `normal`, `dev` or `build`.
    pub kind: String,
    /// `cfg(…)` or a target triple the dependency is limited to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub optional: bool,
    /// Root-relative directory of a path dependency (a local package).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Version requirement (`^1.0`; `*` for path dependencies without one).
    #[serde(default)]
    pub req: String,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default = "yes")]
    pub default_features: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Unit {
    pub package: String,
    pub version: String,
    #[serde(default)]
    pub edition: String,
    /// Root-relative `Cargo.toml`.
    pub manifest: String,
    /// Root-relative package directory (`""` for the root package).
    pub dir: String,
    /// Root-relative workspace root.
    pub workspace: String,
    pub targets: Vec<UnitTarget>,
    pub deps: Vec<Dep>,
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<MPackage>,
    workspace_root: String,
}

#[derive(Deserialize)]
struct MPackage {
    name: String,
    version: String,
    #[serde(default)]
    edition: String,
    manifest_path: String,
    targets: Vec<MTarget>,
    dependencies: Vec<MDep>,
}

#[derive(Deserialize)]
struct MTarget {
    kind: Vec<String>,
    name: String,
    src_path: String,
}

#[derive(Deserialize)]
struct MDep {
    name: String,
    #[serde(default)]
    rename: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    optional: bool,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    req: String,
    #[serde(default)]
    features: Vec<String>,
    #[serde(default = "yes")]
    uses_default_features: bool,
}

/// Without the Windows verbatim prefix, `/`-separated, for prefix comparisons.
fn norm(p: &str) -> String {
    p.trim_start_matches(r"\\?\").replace('\\', "/")
}

/// `path` relative to `root`, `/`-separated (unchanged when outside it).
pub fn rel(root: &Path, path: &str) -> String {
    let root = norm(&root.to_string_lossy());
    let p = norm(path);
    p.strip_prefix(&root)
        .map(|r| r.trim_start_matches('/').to_owned())
        .unwrap_or(p)
}

/// Build units for every Cargo workspace whose manifest is among `manifests` (root-relative
/// `Cargo.toml` paths): one `cargo metadata --no-deps` per workspace, root-most first. Returns
/// the units and the manifests cargo could not read.
pub fn units(root: &Path, manifests: &[String]) -> (Vec<Unit>, Vec<String>) {
    let mut ordered: Vec<&String> = manifests.iter().collect();
    ordered.sort_by_key(|m| (m.matches('/').count(), (*m).clone()));
    let mut covered: BTreeSet<String> = BTreeSet::new();
    let (mut out, mut problems) = (Vec::new(), Vec::new());
    for m in ordered {
        if covered.contains(m) {
            continue;
        }
        let o = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args([
                "metadata",
                "--no-deps",
                "--format-version",
                "1",
                "--manifest-path",
            ])
            .arg(root.join(m))
            .current_dir(root)
            .output();
        let meta = match o {
            Ok(o) if o.status.success() => {
                serde_json::from_slice::<Metadata>(&o.stdout).map_err(|e| e.to_string())
            }
            Ok(o) => Err(String::from_utf8_lossy(&o.stderr)
                .lines()
                .find(|l| l.contains("error"))
                .unwrap_or("cargo metadata failed")
                .to_owned()),
            Err(e) => Err(e.to_string()),
        };
        let meta = match meta {
            Ok(meta) => meta,
            Err(e) => {
                problems.push(format!("{m}: {e}"));
                covered.insert(m.clone());
                continue;
            }
        };
        let workspace = rel(root, &meta.workspace_root);
        covered.insert(if workspace.is_empty() {
            "Cargo.toml".into()
        } else {
            format!("{workspace}/Cargo.toml")
        });
        for p in meta.packages {
            let manifest = rel(root, &p.manifest_path);
            if !covered.insert(manifest.clone())
                && out.iter().any(|u: &Unit| u.manifest == manifest)
            {
                continue;
            }
            let dir = manifest
                .strip_suffix("Cargo.toml")
                .unwrap_or("")
                .trim_end_matches('/')
                .to_owned();
            out.push(Unit {
                targets: p
                    .targets
                    .iter()
                    .map(|t| UnitTarget {
                        kind: t.kind.clone(),
                        name: t.name.clone(),
                        krate: t.name.replace('-', "_"),
                        src: rel(root, &t.src_path),
                    })
                    .collect(),
                deps: p
                    .dependencies
                    .iter()
                    .map(|d| Dep {
                        package: d.name.clone(),
                        name: d
                            .rename
                            .clone()
                            .unwrap_or_else(|| d.name.clone())
                            .replace('-', "_"),
                        kind: d.kind.clone().unwrap_or_else(|| "normal".into()),
                        target: d.target.clone(),
                        optional: d.optional,
                        path: d.path.as_deref().map(|x| rel(root, x)),
                        req: d.req.clone(),
                        features: d.features.clone(),
                        default_features: d.uses_default_features,
                    })
                    .collect(),
                package: p.name,
                version: p.version,
                edition: p.edition,
                manifest,
                dir,
                workspace: workspace.clone(),
            });
        }
    }
    (out, problems)
}

/// The targets to cut: every target of every unit, with the dependency crate names its paths
/// can use (normal and build deps; dev deps too for tests, examples and benches; the package's
/// own library for its binaries and tests).
/// The unit owning `file`: the one whose folder is the longest prefix of it.
pub fn unit_of<'a>(units: &'a [Unit], file: &str) -> Option<&'a Unit> {
    units
        .iter()
        .filter(|u| u.dir.is_empty() || file.starts_with(&format!("{}/", u.dir)))
        .max_by_key(|u| u.dir.len())
}

pub fn cut_targets(units: &[Unit]) -> Vec<crate::cut::Target> {
    let mut out = Vec::new();
    for u in units {
        let lib = u.targets.iter().find(|t| {
            t.kind
                .iter()
                .any(|k| k == "lib" || k == "proc-macro" || k == "rlib")
        });
        for t in &u.targets {
            if t.kind.iter().any(|k| k == "custom-build") {
                continue;
            }
            let dev = t
                .kind
                .iter()
                .any(|k| k == "test" || k == "example" || k == "bench");
            let mut externs: BTreeSet<String> = u
                .deps
                .iter()
                .filter(|d| d.kind != "dev" || dev)
                .map(|d| d.name.clone())
                .collect();
            if let Some(l) = lib.filter(|l| l.name != t.name) {
                externs.insert(l.krate.clone());
            }
            out.push(crate::cut::Target {
                krate: t.krate.clone(),
                root_file: t.src.clone(),
                externs,
            });
        }
    }
    out
}

/// Root-relative `Cargo.toml` paths among `files`.
pub fn manifests<'a>(files: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    files
        .into_iter()
        .filter(|f| *f == "Cargo.toml" || f.ends_with("/Cargo.toml"))
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap()
    }

    #[test]
    fn standalone_workspaces_are_found_beside_the_root_one() {
        let root = std::env::temp_dir().join(format!("pw-pack-cargo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let w = |rel: &str, body: &str| {
            let f = root.join(rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, body).unwrap();
        };
        w(
            "Cargo.toml",
            "[workspace]
members = [\"crates/a\"]
resolver = \"2\"
",
        );
        w(
            "crates/a/Cargo.toml",
            "[package]
name = \"a\"
version = \"0.1.0\"
edition = \"2021\"
",
        );
        w(
            "crates/a/src/lib.rs",
            "pub fn a() {}
",
        );
        // A tool with its own `[workspace]`, outside the root workspace's members.
        w(
            "tools/t/Cargo.toml",
            "[package]
name = \"t\"
version = \"0.1.0\"
edition = \"2021\"
[workspace]
",
        );
        w(
            "tools/t/src/main.rs",
            "fn main() {}
",
        );
        let (units, problems) = units(
            &root,
            &[
                "Cargo.toml".into(),
                "crates/a/Cargo.toml".into(),
                "tools/t/Cargo.toml".into(),
            ],
        );
        assert!(problems.is_empty(), "{problems:?}");
        let ws = |p: &str| {
            units
                .iter()
                .find(|u| u.package == p)
                .unwrap()
                .workspace
                .clone()
        };
        assert_eq!(ws("a"), "");
        assert_eq!(ws("t"), "tools/t", "standalone workspaces are found");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn patchwork_units_carry_dep_kinds_and_targets() {
        let root = repo();
        let (units, problems) = units(
            &root,
            &["Cargo.toml".into(), "crates/pw-core/Cargo.toml".into()],
        );
        assert!(problems.is_empty(), "{problems:?}");
        let core = units.iter().find(|u| u.package == "pw-core").unwrap();
        assert_eq!(
            (core.dir.as_str(), core.workspace.as_str()),
            ("crates/pw-core", "")
        );
        assert!(core
            .targets
            .iter()
            .any(|t| t.krate == "pw_core" && t.src == "crates/pw-core/src/lib.rs"));
        let isolate = units.iter().find(|u| u.package == "pw-isolate").unwrap();
        let plugins = isolate
            .deps
            .iter()
            .find(|d| d.package == "pw-plugins")
            .unwrap();
        assert_eq!(plugins.kind, "dev", "dev dependencies keep their kind");
        assert_eq!(plugins.path.as_deref(), Some("crates/pw-plugins"));
        let desktop = units
            .iter()
            .find(|u| u.package == "patchwork-desktop")
            .unwrap();
        assert!(desktop
            .deps
            .iter()
            .any(|d| d.package == "windows" && d.target.as_deref() == Some("cfg(windows)")));
        assert_eq!(
            units.iter().filter(|u| u.package == "pw-core").count(),
            1,
            "no duplicates"
        );
        let targets = cut_targets(&units);
        let cli = targets.iter().find(|t| t.krate == "patchwork").unwrap();
        assert!(cli.externs.contains("pw_isolate") && cli.externs.contains("clap"));
    }
}

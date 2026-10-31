//! Code membership: which real files, crates and symbols a System stands for, and which code
//! dependencies cross System boundaries without a declared Stitch. Islands are only as honest as
//! this mapping (`docs/contracts/systems-and-stitches.md`, rules `system.*` and `stitch.*`).
//!
//! Generic over concept types: a block owns code through a `paths` field (globs relative to a
//! primary root), a crossing block names its implementation in `symbol` and may be marked
//! `status: "planned"`. Containment and endpoints come from the registry, as in [`crate::plan`].
//!
//! Rust specifics (Cargo manifests, `fn`/`struct` definitions) are a syntax-tier stand-in until
//! the Rust language pack (ADR 0006) supplies `cut` facts; results say `analysis: "syntax"`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use pw_core::acf::ConceptFile;
use pw_core::registry::{Diagnostic, Registry};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use crate::{crossings, island};

/// Extensions counted as source code (every one must be owned by some block).
pub const SOURCE_EXTENSIONS: &[&str] = &[
    "rs", "lean", "bend", "hvm", "js", "ts", "html", "css", "py", "ps1", "sh",
];
/// Bytes read per file when resolving symbols or manifests.
const MAX_READ: u64 = 1024 * 1024;

/// A file in a primary root, as the caller listed it (e.g. `pw_store::search::list_files`).
#[derive(Debug, Clone)]
pub struct SourceFile {
    /// Root-relative, `/`-separated; globs in `paths` match against this.
    pub rel: String,
    pub abs: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", tag = "status")]
pub enum SymbolStatus {
    /// Defined in a file the provider (or a block it contains) owns.
    Resolved {
        file: String,
        line: usize,
    },
    /// Marked `status: "planned"`: not expected to exist yet.
    Planned,
    /// Defined only outside the provider's code.
    Elsewhere {
        file: String,
        line: usize,
    },
    Missing,
    /// The provider owns no files a syntax check can read.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SymbolCheck {
    pub block: String,
    pub symbol: String,
    #[serde(flatten)]
    pub status: SymbolStatus,
}

/// A code dependency between crates owned by different blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CodeCrossing {
    /// The depending side (would be a Stitch's consumer).
    pub consumer: String,
    /// The depended-on side (would be a Stitch's provider).
    pub provider: String,
    pub from_crate: String,
    pub to_crate: String,
    /// Crossing blocks (Stitches) that declare it; empty = undeclared.
    pub declared_by: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Crate {
    pub name: String,
    /// Root-relative folder holding `Cargo.toml`.
    pub dir: String,
    pub owner: String,
}

/// A dependency on code outside the Work Space (ADR 0007), found at some evidence tier
/// (`docs/design/code-identity-and-externals.md`). Always outbound from its consumer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExternalCrossing {
    pub consumer: String,
    pub from_crate: String,
    /// Ecosystem-qualified package id, e.g. `cargo:serde`.
    pub package: String,
    /// How it is known: `manifest` (the dependency exists; which calls are used is unknown).
    pub tier: &'static str,
    /// The external System that claims the package (`packages` field); `None` = unmapped.
    pub mapped_by: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Membership {
    pub analysis: &'static str,
    /// Source files by owning block (most specific glob wins).
    pub files: BTreeMap<String, Vec<String>>,
    /// Source files no block owns.
    pub unowned: Vec<String>,
    /// Files whose most specific globs tie between blocks: (file, blocks).
    pub overlaps: Vec<(String, Vec<String>)>,
    /// Globs matching no file at all: (block, glob).
    pub empty_globs: Vec<(String, String)>,
    pub crates: Vec<Crate>,
    pub crossings: Vec<CodeCrossing>,
    pub symbols: Vec<SymbolCheck>,
    /// Dependencies on packages outside the Work Space.
    pub externals: Vec<ExternalCrossing>,
    /// The file list was cut by a limit upstream.
    pub truncated: bool,
    /// Blocks that can own code: ends of a crossing type (e.g. Systems).
    #[serde(skip)]
    pub mappable: BTreeSet<String>,
    /// Blocks that stand for external packages (non-empty `packages`).
    #[serde(skip)]
    pub external_systems: BTreeSet<String>,
}

/// Wildcard matching by dynamic programming: `m[i][j]` = pattern[i..] matches text[j..].
/// O(|pattern| · |text|) cells, each O(1), so no input backtracks exponentially (the fuzz
/// target `isolate.glob` found the recursive version hanging on `**/**/…` patterns).
fn wildcard<P, T>(
    pattern: &[P],
    text: &[T],
    is_star: impl Fn(&P) -> bool,
    eq: impl Fn(&P, &T) -> bool,
) -> bool {
    let (np, nt) = (pattern.len(), text.len());
    let mut next = vec![false; nt + 1];
    next[nt] = true; // empty pattern matches only empty text
    for i in (0..np).rev() {
        let mut cur = vec![false; nt + 1];
        for j in (0..=nt).rev() {
            cur[j] = if is_star(&pattern[i]) {
                // Match nothing, or consume one item and stay on the star.
                next[j] || (j < nt && cur[j + 1])
            } else {
                j < nt && eq(&pattern[i], &text[j]) && next[j + 1]
            };
        }
        next = cur;
    }
    next[0]
}

/// `*` and `?` within a segment, `**` across segments.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let seg = |p: &str, s: &str| {
        wildcard(
            p.as_bytes(),
            s.as_bytes(),
            |c| *c == b'*',
            |a, b| *a == b'?' || a == b,
        )
    };
    let p: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
    let s: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    wildcard(&p, &s, |x| *x == "**", |a, b| seg(a, b))
}

/// Literal characters in a glob: the more, the more specific.
fn specificity(pattern: &str) -> usize {
    pattern.chars().filter(|c| !matches!(c, '*' | '?')).count()
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn read(f: &SourceFile) -> Option<String> {
    let meta = std::fs::metadata(&f.abs).ok()?;
    if meta.len() > MAX_READ {
        return None;
    }
    std::fs::read_to_string(&f.abs).ok()
}

fn is_source(rel: &str) -> bool {
    rel.rsplit_once('.')
        .is_some_and(|(_, ext)| SOURCE_EXTENSIONS.contains(&ext))
}

/// `[package] name` and the names in `[dependencies]` / `[target.*.dependencies]` tables
/// (dev and build dependencies are not runtime crossings).
pub fn cargo_manifest(text: &str) -> (Option<String>, Vec<String>) {
    let (mut section, mut name, mut deps) = (String::new(), None, Vec::new());
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.trim_matches(|c| c == '[' || c == ']').to_owned();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if section == "package" && key == "name" {
            name = Some(value.trim().trim_matches('"').to_owned());
        } else if (section == "dependencies" || section.ends_with(".dependencies"))
            && !section.contains("dev-")
            && !section.contains("build-")
            && !key.is_empty()
        {
            deps.push(key.split('.').next().unwrap_or(key).trim().to_owned());
        }
    }
    (name, deps)
}

/// Line of a Rust item definition named `name` (`fn`, `struct`, `enum`, `trait`, `type`, `mod`,
/// `const`, `static`), 1-based. The item keyword must start the line, after optional
/// qualifiers (`pub(crate)`, `async`, `unsafe`, …), so mentions in strings and comments miss.
fn rust_definition(text: &str, name: &str) -> Option<usize> {
    const KEYWORDS: &[&str] = &[
        "fn", "struct", "enum", "trait", "type", "mod", "const", "static",
    ];
    const QUALIFIERS: &[&str] = &["async", "unsafe", "extern", "\"C\"", "default"];
    let defines = |line: &str| {
        let words: Vec<&str> = line.split_whitespace().collect();
        for (i, w) in words.iter().enumerate() {
            if KEYWORDS.contains(w) {
                let ident: String = words
                    .get(i + 1)
                    .into_iter()
                    .flat_map(|n| n.chars())
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                if ident == name {
                    return true;
                }
                if *w != "const" {
                    return false; // `const fn name` continues; other items stop here
                }
            } else if !(w.starts_with("pub") || QUALIFIERS.contains(w)) {
                return false;
            }
        }
        false
    };
    text.lines().position(defines).map(|i| i + 1)
}

/// Map every block with `paths` to its files, crates and symbols; find code crossings.
pub fn membership(
    acf: &ConceptFile,
    reg: &Registry,
    files: &[SourceFile],
    truncated: bool,
) -> Membership {
    let globs: Vec<(&str, Vec<String>)> = acf
        .blocks
        .iter()
        .map(|b| (b.id.as_str(), strings(b.fields.get("paths"))))
        .filter(|(_, g)| !g.is_empty())
        .collect();
    let mut m = Membership {
        analysis: "syntax",
        truncated,
        mappable: acf
            .blocks
            .iter()
            .filter(|b| reg.is_endpoint_target(&b.ty))
            .map(|b| b.id.clone())
            .collect(),
        ..Membership::default()
    };
    let mut claims: BTreeMap<String, String> = BTreeMap::new();
    for b in &acf.blocks {
        for p in strings(b.fields.get("packages")) {
            claims.entry(p).or_insert_with(|| b.id.clone());
            m.external_systems.insert(b.id.clone());
        }
    }

    // Ownership of every file: the most specific matching glob wins.
    let mut owner_of: BTreeMap<&str, &str> = BTreeMap::new();
    let mut hit: BTreeSet<(&str, &str)> = BTreeSet::new();
    for f in files {
        let mut best: Vec<(usize, &str)> = Vec::new();
        for (block, gs) in &globs {
            for g in gs {
                if glob_match(g, &f.rel) {
                    hit.insert((block, g));
                    best.push((specificity(g), block));
                }
            }
        }
        let Some(top) = best.iter().map(|(s, _)| *s).max() else {
            if is_source(&f.rel) {
                m.unowned.push(f.rel.clone());
            }
            continue;
        };
        let winners: BTreeSet<&str> = best
            .iter()
            .filter(|(s, _)| *s == top)
            .map(|(_, b)| *b)
            .collect();
        if winners.len() > 1 {
            m.overlaps.push((
                f.rel.clone(),
                winners.iter().map(|w| (*w).to_owned()).collect(),
            ));
            continue;
        }
        let owner = *winners.iter().next().unwrap();
        owner_of.insert(&f.rel, owner);
        if is_source(&f.rel) {
            m.files
                .entry(owner.to_owned())
                .or_default()
                .push(f.rel.clone());
        }
    }
    for (block, gs) in &globs {
        for g in gs {
            if !hit.contains(&(*block, g.as_str())) {
                m.empty_globs.push(((*block).to_owned(), g.clone()));
            }
        }
    }

    // Each block's code is its own files plus those of blocks it contains.
    let subtree = |id: &str| island(acf, reg, &[id]);

    // Crates and their runtime dependencies.
    let mut deps: Vec<(String, Vec<String>)> = Vec::new();
    for f in files
        .iter()
        .filter(|f| f.rel == "Cargo.toml" || f.rel.ends_with("/Cargo.toml"))
    {
        let Some(owner) = owner_of.get(f.rel.as_str()) else {
            continue;
        };
        let Some(text) = read(f) else { continue };
        let (Some(name), d) = cargo_manifest(&text) else {
            continue;
        };
        let dir = f
            .rel
            .strip_suffix("Cargo.toml")
            .unwrap_or("")
            .trim_end_matches('/');
        m.crates.push(Crate {
            name: name.clone(),
            dir: dir.to_owned(),
            owner: (*owner).to_owned(),
        });
        deps.push((name, d));
    }
    let crate_owner: BTreeMap<&str, &str> = m
        .crates
        .iter()
        .map(|c| (c.name.as_str(), c.owner.as_str()))
        .collect();
    let declared = crossings(acf, reg);
    for (from, ds) in &deps {
        let from_owner = crate_owner.get(from.as_str()).copied().unwrap_or_default();
        for to in ds.iter().filter(|d| !crate_owner.contains_key(d.as_str())) {
            let package = format!("cargo:{to}");
            m.externals.push(ExternalCrossing {
                consumer: from_owner.to_owned(),
                from_crate: from.clone(),
                mapped_by: claims.get(&package).cloned(),
                package,
                tier: "manifest",
            });
        }
        for to in ds {
            let (Some(a), Some(b)) = (crate_owner.get(from.as_str()), crate_owner.get(to.as_str()))
            else {
                continue;
            };
            if a == b {
                continue;
            }
            let (consumers, providers) = (subtree(a), subtree(b));
            if consumers.contains(*b) || providers.contains(*a) {
                continue; // containment, not a crossing
            }
            let declared_by = declared
                .iter()
                .filter(|(_, p, c)| providers.contains(p) && consumers.contains(c))
                .map(|(id, _, _)| id.clone())
                .collect();
            m.crossings.push(CodeCrossing {
                consumer: (*a).to_owned(),
                provider: (*b).to_owned(),
                from_crate: from.clone(),
                to_crate: to.clone(),
                declared_by,
            });
        }
    }

    // Symbols named by crossing blocks resolve in their provider's code.
    let rust_files: Vec<&SourceFile> = files.iter().filter(|f| f.rel.ends_with(".rs")).collect();
    let texts: BTreeMap<&str, String> = rust_files
        .iter()
        .filter_map(|f| Some((f.rel.as_str(), read(f)?)))
        .collect();
    for (block, provider, _) in &declared {
        let Some(b) = acf.blocks.iter().find(|b| &b.id == block) else {
            continue;
        };
        let Some(symbol) = b.fields.get("symbol").and_then(Value::as_str) else {
            continue;
        };
        let status = if b.fields.get("status").and_then(Value::as_str) == Some("planned") {
            SymbolStatus::Planned
        } else {
            let name = symbol.rsplit("::").next().unwrap_or(symbol);
            let mine = subtree(provider);
            let own: Vec<&str> = texts
                .keys()
                .copied()
                .filter(|rel| owner_of.get(rel).is_some_and(|o| mine.contains(*o)))
                .collect();
            let find = |rels: &[&str]| {
                rels.iter().find_map(|rel| {
                    rust_definition(&texts[rel], name).map(|line| ((*rel).to_owned(), line))
                })
            };
            let all: Vec<&str> = texts.keys().copied().collect();
            if own.is_empty() {
                SymbolStatus::Unknown
            } else if let Some((file, line)) = find(&own) {
                SymbolStatus::Resolved { file, line }
            } else if let Some((file, line)) = find(&all) {
                SymbolStatus::Elsewhere { file, line }
            } else {
                SymbolStatus::Missing
            }
        };
        m.symbols.push(SymbolCheck {
            block: block.clone(),
            symbol: symbol.to_owned(),
            status,
        });
    }
    m
}

/// A line of code that mentions a symbol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    /// Root-relative, `/`-separated.
    pub file: String,
    pub line: u32,
    pub text: String,
}

/// Lines in the Rust files owned by `systems` that mention `name` as a whole identifier,
/// skipping its definition. Syntax tier: textual, so it finds calls, imports and mentions alike
/// (the Rust language pack replaces it with resolved references). At most `limit` lines; the
/// flag says whether more were cut.
pub fn references(
    m: &Membership,
    root: &std::path::Path,
    systems: &BTreeSet<String>,
    name: &str,
    limit: usize,
) -> (Vec<Reference>, bool) {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mentions = |line: &str| {
        line.match_indices(name).any(|(i, _)| {
            !line[..i].chars().next_back().is_some_and(ident)
                && !line[i + name.len()..].chars().next().is_some_and(ident)
        })
    };
    let mut out = Vec::new();
    for (system, files) in &m.files {
        if !systems.contains(system) {
            continue;
        }
        for rel in files.iter().filter(|f| f.ends_with(".rs")) {
            let f = SourceFile {
                rel: rel.clone(),
                abs: root.join(rel),
            };
            let Some(text) = read(&f) else { continue };
            let def = rust_definition(&text, name);
            for (i, line) in text.lines().enumerate() {
                if Some(i + 1) == def || !mentions(line) {
                    continue;
                }
                if out.len() == limit {
                    return (out, true);
                }
                out.push(Reference {
                    file: rel.clone(),
                    line: (i + 1) as u32,
                    text: line.trim().chars().take(160).collect(),
                });
            }
        }
    }
    (out, false)
}

/// Violations for `patchwork check`.
pub fn diagnostics(m: &Membership) -> Vec<Diagnostic> {
    let d = |rule: &'static str, subject: &str, message: String| Diagnostic {
        rule,
        subject: subject.to_owned(),
        message,
    };
    let mut out = Vec::new();
    let mut unmapped: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for e in m.externals.iter().filter(|e| e.mapped_by.is_none()) {
        unmapped.entry(&e.package).or_default().push(&e.from_crate);
    }
    for (package, users) in unmapped {
        out.push(d(
            "external.mapped",
            package,
            format!(
                "`{package}` (used by {}) is outside the Work Space and no external System claims it (add it to a System's `packages`)",
                users.join(", ")
            ),
        ));
    }
    for f in &m.unowned {
        out.push(d(
            "system.code-owned",
            f,
            format!("source file `{f}` is owned by no System (add it to a System's `paths`)"),
        ));
    }
    for (f, blocks) in &m.overlaps {
        out.push(d(
            "system.paths-partition",
            f,
            format!(
                "`{f}` is claimed equally by {}; make one glob more specific",
                blocks.join(", ")
            ),
        ));
    }
    for s in &m.symbols {
        match &s.status {
            SymbolStatus::Missing => out.push(d("stitch.symbol-resolves", &s.block, format!("`{}` is not defined in its owner's code (mark the Stitch `status: \"planned\"` if it is not built yet)", s.symbol))),
            SymbolStatus::Elsewhere { file, .. } => out.push(d("stitch.symbol-resolves", &s.block, format!("`{}` is defined in `{file}`, outside its owner's code", s.symbol))),
            _ => {}
        }
    }
    for c in m.crossings.iter().filter(|c| c.declared_by.is_empty()) {
        out.push(d(
            "stitch.crossing-declared",
            &c.consumer,
            format!(
                "crate `{}` ({}) depends on `{}` ({}) but no Stitch owned by {} is called by {}",
                c.from_crate, c.consumer, c.to_crate, c.provider, c.provider, c.consumer
            ),
        ));
    }
    out
}

/// What an island stands for in code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct IslandCode {
    pub files: usize,
    pub crates: Vec<String>,
    /// Undeclared code crossings on the island's boundary: hidden coupling an isolated run
    /// cannot cut. Reported as unknowns, never hidden.
    pub undeclared: Vec<CodeCrossing>,
    /// Members that own no code (conceptual, or not mapped yet).
    pub unmapped: Vec<String>,
    /// External crossings with exactly one end in the island: dependencies of island code on
    /// packages outside it, or (for a selected external System) its users outside.
    pub externals: Vec<ExternalCrossing>,
}

pub fn island_code(m: &Membership, members: &[String]) -> IslandCode {
    let inside: BTreeSet<&str> = members.iter().map(String::as_str).collect();
    let crates_owned: BTreeSet<&str> = m.crates.iter().map(|c| c.owner.as_str()).collect();
    IslandCode {
        files: members
            .iter()
            .filter_map(|b| m.files.get(b))
            .map(Vec::len)
            .sum(),
        crates: m
            .crates
            .iter()
            .filter(|c| inside.contains(c.owner.as_str()))
            .map(|c| c.name.clone())
            .collect(),
        undeclared: m
            .crossings
            .iter()
            .filter(|c| {
                c.declared_by.is_empty()
                    && inside.contains(c.consumer.as_str()) != inside.contains(c.provider.as_str())
            })
            .cloned()
            .collect(),
        externals: m
            .externals
            .iter()
            .filter(|e| {
                inside.contains(e.consumer.as_str())
                    != e.mapped_by.as_deref().is_some_and(|x| inside.contains(x))
            })
            .cloned()
            .collect(),
        unmapped: members
            .iter()
            .filter(|b| {
                m.mappable.contains(*b)
                    && !m.external_systems.contains(*b)
                    && !m.files.contains_key(*b)
                    && !crates_owned.contains(b.as_str())
            })
            .cloned()
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patchwork() -> (ConceptFile, Registry, Vec<SourceFile>) {
        use pw_store::workspace::{Role, Workspace};
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let loaded = pw_plugins::load(&[root.join("plugins")]);
        let text = std::fs::read_to_string(root.join("architecture/patchwork.acf")).unwrap();
        let ws = Workspace::discover(&root);
        let (files, truncated) = pw_store::search::list_files(&ws, Some(Role::Primary), 100_000);
        assert!(!truncated);
        let files = files
            .into_iter()
            .map(|f| SourceFile {
                rel: f.rel,
                abs: f.abs,
            })
            .collect();
        (serde_json::from_str(&text).unwrap(), loaded.registry, files)
    }

    #[test]
    fn patchwork_maps_every_source_file_and_declares_every_crossing() {
        let (acf, reg, files) = patchwork();
        let m = membership(&acf, &reg, &files, false);
        assert!(diagnostics(&m).is_empty(), "{:#?}", diagnostics(&m));
        // The most specific glob wins: sys.isolate's exact path over sys.verify's `proofs/**`.
        assert!(
            m.files["sys.isolate"].contains(&"proofs/PatchWorkProofs/Isolation.lean".to_owned())
        );
        assert!(
            !m.files["sys.verify"].contains(&"proofs/PatchWorkProofs/Isolation.lean".to_owned())
        );
        let c = m
            .crossings
            .iter()
            .find(|c| c.from_crate == "pw-isolate" && c.to_crate == "pw-core")
            .unwrap();
        assert_eq!(c.declared_by, ["stitch.core.endpoints.isolate"]);
        assert!(m.symbols.iter().any(|s| s.block == "stitch.isolate.plan.cli"
            && matches!(&s.status, SymbolStatus::Resolved { file, .. } if file == "crates/pw-isolate/src/lib.rs")));
    }

    #[test]
    fn references_find_a_stitch_symbol_in_its_caller_code() {
        let (acf, reg, files) = patchwork();
        let m = membership(&acf, &reg, &files, false);
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let cli: BTreeSet<String> = ["sys.cli".to_owned()].into();
        // `pw_isolate::plan` (stitch.isolate.plan.cli) is called from the CLI.
        let (refs, _) = references(&m, &root, &cli, "plan", 50);
        assert!(
            refs.iter()
                .any(|r| r.file == "apps/cli/src/main.rs" && r.text.contains("pw_isolate::plan(")),
            "{refs:?}"
        );
        // Whole identifiers only: `plan` does not match `island_plan` or `plans`.
        assert!(refs.iter().all(|r| r.text.contains("plan")));
        let (none, _) = references(&m, &root, &cli, "island_plan_xyz", 50);
        assert!(none.is_empty());
        let (few, cut) = references(&m, &root, &cli, "plan", 1);
        assert_eq!((few.len(), cut), (1, true));
    }

    #[test]
    fn a_missing_stitch_is_an_undeclared_crossing_on_the_island_boundary() {
        let (mut acf, reg, files) = patchwork();
        acf.blocks
            .retain(|b| b.id != "stitch.core.endpoints.isolate");
        let m = membership(&acf, &reg, &files, false);
        let d = diagnostics(&m);
        assert!(
            d.iter()
                .any(|d| d.rule == "stitch.crossing-declared" && d.subject == "sys.isolate"),
            "{d:#?}"
        );
        let code = island_code(
            &m,
            &crate::island(&acf, &reg, &["sys.isolate"])
                .into_iter()
                .collect::<Vec<_>>(),
        );
        assert_eq!(code.crates, ["pw-isolate"]);
        assert_eq!(code.undeclared.len(), 1);
        assert_eq!(code.undeclared[0].provider, "sys.core");
    }

    #[test]
    fn external_packages_are_crossings_mapped_by_external_systems() {
        let (mut acf, reg, files) = patchwork();
        let m = membership(&acf, &reg, &files, false);
        let serde = m
            .externals
            .iter()
            .find(|e| e.from_crate == "pw-core" && e.package == "cargo:serde")
            .unwrap();
        assert_eq!(serde.tier, "manifest");
        assert_eq!(serde.consumer, "sys.core");
        assert!(serde.mapped_by.is_some());
        assert!(m.externals.iter().all(|e| e.mapped_by.is_some()));
        assert!(m
            .externals
            .iter()
            .all(|e| !e.package.starts_with("cargo:pw-")));
        // The island of a crate lists its packages; an external System lists its users.
        let core = island_code(&m, &["sys.core".to_owned()]);
        assert!(core.externals.iter().any(|e| e.package == "cargo:serde"));
        let ext = island_code(&m, &[serde.mapped_by.clone().unwrap()]);
        assert!(ext.externals.iter().any(|e| e.from_crate == "pw-core"));
        assert!(
            ext.unmapped.is_empty(),
            "external Systems own no files by design"
        );

        // Unclaimed packages are reported once per package.
        for b in &mut acf.blocks {
            b.fields.remove("packages");
        }
        let d = diagnostics(&membership(&acf, &reg, &files, false));
        let serde: Vec<_> = d
            .iter()
            .filter(|d| d.rule == "external.mapped" && d.subject == "cargo:serde")
            .collect();
        assert_eq!(serde.len(), 1);
        assert!(serde[0].message.contains("pw-core"));
    }

    #[test]
    fn globs_match_segments_and_specificity_orders_them() {
        assert!(glob_match("crates/pw-core/**", "crates/pw-core/src/lib.rs"));
        assert!(glob_match("crates/pw-core/**", "crates/pw-core/Cargo.toml"));
        assert!(!glob_match(
            "crates/pw-core/**",
            "crates/pw-core-x/src/lib.rs"
        ));
        assert!(glob_match("proofs/**/*.lean", "proofs/A/B.lean"));
        assert!(glob_match("src/*.rs", "src/a.rs") && !glob_match("src/*.rs", "src/a/b.rs"));
        assert!(specificity("proofs/PatchWorkProofs/Isolation.lean") > specificity("proofs/**"));
    }

    #[test]
    fn globs_never_backtrack_exponentially() {
        // Shapes the fuzz target `isolate.glob` hung on: many `**` and `*` that cannot match.
        let pattern = format!("{}x", "**/".repeat(40));
        let path = "a/".repeat(60);
        let started = std::time::Instant::now();
        assert!(!glob_match(&pattern, &path));
        let stars = format!("{}b", "*".repeat(60));
        assert!(!glob_match(&stars, &"a".repeat(200)));
        assert!(started.elapsed() < std::time::Duration::from_millis(500));
        // Semantics kept: `**` spans zero or more segments; `*` stays within one.
        assert!(glob_match("**", "") && glob_match("a/**", "a") && glob_match("**/b", "a/x/b"));
        assert!(glob_match("a*c", "abbc") && glob_match("a*", "a") && !glob_match("a*", "b"));
        assert!(!glob_match("a/*", "a/b/c") && glob_match("a/*/c", "a/b/c"));
    }

    #[test]
    fn cargo_manifests_list_runtime_dependencies_only() {
        let (name, deps) = cargo_manifest(
            "[package]\nname = \"pw-x\"\n[dependencies]\npw-core.workspace = true\nserde = { version = \"1\" }\n[dev-dependencies]\npw-plugins.workspace = true\n",
        );
        assert_eq!(name.as_deref(), Some("pw-x"));
        assert_eq!(deps, ["pw-core", "serde"]);
    }

    #[test]
    fn rust_definitions_are_found_by_item_keyword() {
        let text = "use x;\npub fn plan(a: u8) {}\npub struct Registry {\n";
        assert_eq!(rust_definition(text, "plan"), Some(2));
        assert_eq!(rust_definition(text, "Registry"), Some(3));
        assert_eq!(rust_definition(text, "plans"), None);
        assert_eq!(rust_definition("pub(crate) const fn x() {}", "x"), Some(1));
        assert_eq!(
            rust_definition(
                "let s = \"fn plan()\";
// fn plan",
                "plan"
            ),
            None
        );
    }
}

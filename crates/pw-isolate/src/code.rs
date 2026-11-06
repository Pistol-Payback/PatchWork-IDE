//! Code membership: which real files, crates and symbols a System stands for, and which code
//! dependencies cross System boundaries without a declared Stitch. Islands are only as honest as
//! this mapping (`docs/contracts/systems-and-stitches.md`, rules `system.*` and `stitch.*`).
//!
//! Generic over concept types: a block owns code through a `paths` field (globs relative to a
//! primary root), a crossing block names its implementation in `symbol` and may be marked
//! a tag whose `lifecycle` is `planned`. Containment and endpoints come from the registry, as in [`crate::plan`].
//!
//! Rust specifics (Cargo manifests, `fn`/`struct` definitions) are a syntax-tier stand-in until
//! the Rust language pack (ADR 0006) supplies `cut` facts; results say `analysis: "syntax"`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use pw_core::document::PwDocument;
use pw_core::registry::{Diagnostic, Registry};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use pw_index::class;

use crate::{crossings, island};

/// Extensions counted as source code (every one must be owned by some block).
pub const SOURCE_EXTENSIONS: &[&str] = &[
    "rs", "lean", "bend", "hvm", "js", "ts", "html", "css", "py", "ps1", "sh",
];
/// Unresolved references kept as examples per System.
const UNRESOLVED_SITES: usize = 5;
/// Pack `unsupported` and `problems` entries kept (counts are kept in full).
const PACK_LIMITS: usize = 100;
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
    /// Marked a tag whose `lifecycle` is `planned`: not expected to exist yet.
    Planned,
    /// Defined only outside the provider's code.
    Elsewhere {
        file: String,
        line: usize,
    },
    Missing,
    /// The provider owns no files a syntax check can read.
    Unknown,
    /// Owned by an external System: the symbol names a package it claims (its crate path,
    /// e.g. `tauri` for `cargo:tauri`).
    Package {
        package: String,
    },
    /// Owned by an external System, but the symbol's crate is not one of its `packages`.
    Unclaimed,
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
    /// Stitches owned by that external System (or a part of it) and called by the consumer (or
    /// a part of it); empty = undeclared (`external.crossing-declared`).
    pub declared_by: Vec<String>,
}

/// The crate path of a claimed package (`cargo:tree-sitter` → `tree_sitter`).
fn crate_path(package: &str) -> Option<String> {
    package.strip_prefix("cargo:").map(|c| c.replace('-', "_"))
}

/// For a Stitch owned by an external System: the claimed package its symbol's first segment
/// names.
fn external_symbol(acf: &PwDocument, reg: &Registry, provider: &str, symbol: &str) -> SymbolStatus {
    let head = symbol.split("::").next().unwrap_or(symbol);
    acf.blocks()
        .find(|b| b.id == provider)
        .into_iter()
        .flat_map(|b| reg.role_strings(b, pw_core::registry::FieldRole::Packages))
        .find(|p| crate_path(p).as_deref() == Some(head))
        .map_or(SymbolStatus::Unclaimed, |package| SymbolStatus::Package {
            package,
        })
}

/// An item owned by a System other than its file's (function-level ownership).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Carved {
    pub entity: String,
    pub file: String,
    pub owner: String,
    pub file_owner: Option<String>,
}

/// A resolved reference from one System's function to another System's item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CallCrossing {
    /// The calling function's path, and the item it names (re-exports followed).
    pub from: String,
    pub to: String,
    pub consumer: String,
    pub provider: String,
    pub file: String,
    pub line: u32,
    /// The strongest kind seen between this caller and target (`call` over `macro` over `path`
    /// over `type` over `use`); `file` and `line` are its first site.
    pub kind: String,
    /// Every kind seen between this caller and target: a function that both names `b::secret`
    /// and calls it is a call, whichever reference the pack emitted first.
    #[serde(default)]
    pub kinds: Vec<String>,
    /// The target item's kind (`fn`, `method`, `macro`, `struct`, `const`, …).
    #[serde(default)]
    pub target_kind: String,
    /// Whether that item can be called.
    pub target_callable: bool,
    /// When no Stitch declares this crossing: Stitches that exist nearby but do not cover it,
    /// with why: `other direction` (a Stitch lets the provider use the consumer, not this way)
    /// or `parent level` (a Stitch joins Systems that contain these two, but a crossing between
    /// sub-Systems needs its own Stitch). Empty when there is no Stitch near at all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub near: Vec<(String, String)>,
    /// Crossing blocks (Stitches) declared between the two Systems; empty = undeclared.
    pub declared_by: Vec<String>,
    /// The Endpoint (referenced by a declared Stitch) whose symbol is exactly this item, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// The declared Stitch that references that Endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stitch: Option<String>,
}

/// References the pack could not resolve, kept where they start: the System owning the calling
/// function (or the file, for references outside functions), or `None` (inventory scope) when no
/// System owns it. A call whose destination is unknown can still leave its System, so these are
/// unknowns of every island holding `system`, never dropped for want of a crossing to attach to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Unresolved {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    pub count: usize,
    /// Count per reference kind (`method`, `call`, `use`, …).
    pub kinds: BTreeMap<String, usize>,
    /// The first few: (file, line, text).
    pub sites: Vec<(String, u32, String)>,
}

/// What a pack limit is about. The pack reports limits as text; the host scopes each one to a
/// file or crate it names, and anything it cannot place to the whole inventory, which then makes
/// every island's coverage incomplete instead of silently dropping out of their reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", tag = "scope", content = "name")]
pub enum LimitScope {
    File(String),
    Crate(String),
    Inventory,
}

/// One entry of the pack's `unsupported` (`problem: false`) or `problems` (`problem: true`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PackLimit {
    pub scope: LimitScope,
    pub problem: bool,
    pub text: String,
}

/// Crates (path identifiers) the pack indexed completely: it has items for them, no pack limit
/// touches them (and none is inventory-wide), none of their `use` imports went unresolved (a glob
/// or unfollowed re-export can bring items in), and they define no `macro_rules!` (which can
/// generate items). Only in such a crate is a missing item evidence that it is gone.
fn complete_crates(
    m: &Membership,
    f: &pw_index::Facts,
    crate_owner: &BTreeMap<String, String>,
) -> BTreeSet<String> {
    if m.pack_limits
        .iter()
        .any(|l| l.scope == LimitScope::Inventory)
    {
        return BTreeSet::new();
    }
    let mut files_of: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut macros: BTreeSet<&str> = BTreeSet::new();
    for e in &f.entities {
        files_of
            .entry(e.krate.as_str())
            .or_default()
            .insert(e.file.as_str());
        if e.is(class::MACRO) {
            macros.insert(e.krate.as_str());
        }
    }
    let crate_of_file = |file: &str| {
        files_of
            .iter()
            .find(|(_, fs)| fs.contains(file))
            .map(|(k, _)| *k)
    };
    let mut incomplete: BTreeSet<&str> = macros;
    for r in f
        .references
        .iter()
        .filter(|r| r.resolved.is_none() && r.kind == "use")
    {
        if let Some(k) = crate_of_file(&r.file) {
            incomplete.insert(k);
        }
    }
    for l in &m.pack_limits {
        match &l.scope {
            LimitScope::Crate(c) => {
                let ident = c.replace('-', "_");
                if let Some(k) = files_of.keys().find(|k| **k == ident) {
                    incomplete.insert(k);
                }
            }
            LimitScope::File(file) => {
                if let Some(k) = crate_of_file(file) {
                    incomplete.insert(k);
                }
            }
            LimitScope::Inventory => {}
        }
    }
    crate_owner
        .keys()
        .filter(|k| files_of.contains_key(k.as_str()) && !incomplete.contains(k.as_str()))
        .cloned()
        .collect()
}

/// Scope a pack limit's text: `<file>: …` (root-relative or absolute) or `<crate>: …`, else the
/// whole inventory.
fn limit_scope(text: &str, files: &BTreeSet<&str>, crates: &BTreeSet<&str>) -> LimitScope {
    let head = text.split(": ").next().unwrap_or("").replace('\\', "/");
    if files.contains(head.as_str()) {
        return LimitScope::File(head);
    }
    if let Some(f) = files.iter().find(|f| head.ends_with(&format!("/{f}"))) {
        return LimitScope::File((*f).to_owned());
    }
    if crates.contains(head.as_str()) {
        return LimitScope::Crate(head);
    }
    LimitScope::Inventory
}

/// An item selector that binds to several items (`glob#helper` matching every `helper` in its
/// files): all of them are carved, but only the first is remembered as its binding, so a rename
/// of the others goes unnoticed. Reported so the selector can be narrowed (`Type::method`, a
/// qualified `rust:` path) when one item is meant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MultiBound {
    pub system: String,
    pub selector: String,
    pub count: usize,
    /// The first few items it binds.
    pub items: Vec<String>,
}

/// One qualified path the pack gives to several items (same-named methods in several `impl`
/// blocks of one type, items behind `#[cfg]`): references to it, bindings and baseline targets
/// cannot tell them apart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DuplicatePath {
    pub path: String,
    /// (file, line) of each item.
    pub sites: Vec<(String, u32)>,
}

/// A reference whose path resolves into a crate of the Work Space but names no item there
/// (a call to a deleted function, a stale path). `broken` when the target crate was indexed
/// completely (no pack limits on it, no unfollowed `use`, no `macro_rules!` that could generate
/// the item): there is evidence the item is gone. Otherwise `unknown`, with the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Dangling {
    /// The System the reference starts in (`None`: inventory scope).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// The calling function, or the file for references outside functions.
    pub caller: String,
    pub target: String,
    /// The System owning the target's crate, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_system: Option<String>,
    pub file: String,
    pub line: u32,
    pub kind: String,
    /// `broken` or `unknown`.
    pub status: String,
    pub reason: String,
}

/// Whether an Endpoint a Stitch references is used by code on the Stitch's other side (rule
/// `endpoint.symbol-called`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EndpointUse {
    /// The Endpoint.
    pub block: String,
    /// The Stitch that references it.
    pub stitch: String,
    /// The System expected to use it (the Stitch's other side).
    pub consumer: String,
    pub symbol: String,
    /// `called` (resolved references to the exact item), `unverified` (a method: only calls with
    /// its name were seen; receivers are not resolved at the syntax tier, so the use is unknown,
    /// never counted as satisfying `endpoint.symbol-called`) or `uncalled`.
    pub status: &'static str,
    /// References counted: (file, line) of the first few.
    pub sites: Vec<(String, u32)>,
}

pub use pw_index::Binding;

/// A name that bound before and binds to nothing now, with rebinding candidates: items whose
/// fingerprint equals the last binding's (evidence of a rename or move, never proof).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Lost {
    pub key: String,
    pub previous: Binding,
    pub candidates: Vec<String>,
    /// `probable rename or move` (one candidate), `ambiguous` (several), `no candidate`.
    pub verdict: String,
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
    /// Globs matching no file at all: (block, glob). Planned Systems are not checked.
    pub empty_globs: Vec<(String, String)>,
    /// Systems marked a tag whose `lifecycle` is `planned`: their code does not exist yet.
    pub planned_systems: Vec<String>,
    pub crates: Vec<Crate>,
    pub crossings: Vec<CodeCrossing>,
    pub symbols: Vec<SymbolCheck>,
    /// Dependencies on packages outside the Work Space.
    pub externals: Vec<ExternalCrossing>,
    /// The file list was cut by a limit upstream.
    pub truncated: bool,
    /// The language pack whose facts refined this (e.g. `rust 0.1.0 (syntax)`); `None` = the
    /// built-in syntax tier only (whole files, manifest lines, item names).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pack: Option<String>,
    /// Items owned by a System other than their file's.
    pub carved: Vec<Carved>,
    /// Resolved references between Systems' items (with a pack).
    pub calls: Vec<CallCrossing>,
    /// References the pack could not resolve, per System they start in (with a pack).
    pub unresolved: Vec<Unresolved>,
    /// References into a Work Space crate that name no item there (with a pack).
    pub dangling: Vec<Dangling>,
    /// Resolved references whose caller or target lies in a file no System owns, per System they
    /// start in (`None`: the caller's file is unowned too): counted, since the island boundary
    /// cannot be drawn through them.
    pub unattributed: Vec<Unresolved>,
    /// References to members the pack does not index (enum variants, trait items, associated
    /// constants: a path whose parent is a type): resolved to their type, not crossings of their
    /// own. Counted so nothing is dropped without a number.
    pub member_refs: usize,
    /// What the pack says it could not do (`unsupported`: syntax errors, unreadable files, a walk
    /// cap, constructs it does not model) and failed outright (`problems`: e.g. `cargo metadata`),
    /// the first `PACK_LIMITS` of each. A selector that binds to nothing may be the pack's limit,
    /// not the ACF's mistake.
    pub pack_limits: Vec<PackLimit>,
    /// How many of each there were in all (the lists above are cut).
    pub pack_limit_counts: (usize, usize),
    /// Current bindings of item selectors (`selector:<system>:<selector>`) and Endpoint
    /// symbols (`symbol:<endpoint>`), to remember for the next snapshot.
    pub bindings: BTreeMap<String, Binding>,
    /// Names that bound in the previous snapshot and no longer do.
    pub lost: Vec<Lost>,
    /// Item selectors that bind to nothing: (System, selector).
    pub unbound: Vec<(String, String)>,
    /// Item selectors that bind to several items (with a pack).
    pub multi_bound: Vec<MultiBound>,
    /// Stitches whose referenced Endpoints are all methods, at the syntax tier: the pack does
    /// not resolve receivers, so whether the other side really uses them cannot be established
    /// (`stitch.unverifiable`, reported, not a violation; a semantic tier resolves it).
    pub unverifiable_stitches: Vec<String>,
    /// Crossing ends (Systems) placed under another crossing end by a forward link but owned by
    /// nothing: (orphan, placed under). Placement never brings them into an island
    /// (`island.owner-missing`).
    pub orphans: Vec<(String, String)>,
    /// Crossing ends that claim no code at all (no code-role value, not external, not planned,
    /// not owning code through sub-Systems): reported, not a violation, since a conceptual System
    /// may legitimately own nothing.
    pub unclaimed: Vec<String>,
    /// Qualified paths the pack gives to several items (with a pack).
    pub duplicate_paths: Vec<DuplicatePath>,
    /// Per Stitch and resolved Endpoint, whether the other side's code uses it (with a pack).
    pub endpoint_use: Vec<EndpointUse>,
    /// Entities per template (with a pack).
    pub templates: BTreeMap<String, usize>,
    /// Those whose template isn't registered.
    pub unresolved_templates: BTreeMap<String, usize>,
    /// Item path → owning System (with a pack).
    #[serde(skip)]
    pub entity_owner: BTreeMap<String, String>,
    /// Blocks that can own code: sides of a crossing type (e.g. Systems).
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

/// A path's segments; a root qualifier (`acf:`) is a segment of its own, so `acf:**` is that root.
fn segments(path: &str) -> Vec<&str> {
    let (root, rest) = match path.split_once(':') {
        Some((q, _)) if !q.contains('/') => path.split_at(q.len() + 1),
        _ => ("", path),
    };
    std::iter::once(root)
        .chain(rest.split('/'))
        .filter(|s| !s.is_empty())
        .collect()
}

/// `*` and `?` within a segment, `**` across segments.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    Glob::new(pattern).matches(&segments(path))
}

/// A glob split once, for when many files meet it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Glob {
    raw: String,
    segments: Vec<String>,
}

impl Glob {
    fn new(pattern: &str) -> Glob {
        Glob {
            raw: pattern.to_owned(),
            segments: segments(pattern).into_iter().map(str::to_owned).collect(),
        }
    }

    /// Whether a path, as [`segments`] splits it, matches.
    fn matches(&self, path: &[&str]) -> bool {
        let seg = |p: &str, s: &str| {
            wildcard(
                p.as_bytes(),
                s.as_bytes(),
                |c| *c == b'*',
                |a, b| *a == b'?' || a == b,
            )
        };
        wildcard(&self.segments, path, |x| x == "**", |a, b| seg(a, b))
    }
}

/// Literal characters in a glob: the more, the more specific.
fn specificity(pattern: &str) -> usize {
    pattern.chars().filter(|c| !matches!(c, '*' | '?')).count()
}

/// Whether `id` is an External System: one that claims `packages` from outside the Work
/// Space. Isolated builds never substitute those packages (E1): Stitches to it stay real.
pub fn is_external_system(acf: &PwDocument, reg: &Registry, id: &str) -> bool {
    acf.blocks().any(|b| {
        b.id == id
            && !reg
                .role_strings(b, pw_core::registry::FieldRole::Packages)
                .is_empty()
    })
}

fn read(f: &SourceFile) -> Option<String> {
    let meta = std::fs::metadata(&f.abs).ok()?;
    if meta.len() > MAX_READ {
        return None;
    }
    std::fs::read_to_string(&f.abs).ok()
}

pub fn is_source(rel: &str) -> bool {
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
/// An item selector in `paths`: `item:a::b::c` or `rust:a::b::c` (a qualified item) or `glob#name` (items named
/// `name`, or a `Type::method` suffix, in files matching `glob`). Children (methods of a type,
/// items of a module) follow their parent.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ItemSelector {
    Qualified(String),
    InFiles { glob: String, item: String },
}

impl ItemSelector {
    fn parse(s: &str) -> Option<ItemSelector> {
        // A selector prefix is never a root id (`pw_store::workspace::SELECTOR_PREFIXES`).
        if let Some(q) = s.strip_prefix("item:").or_else(|| s.strip_prefix("rust:")) {
            return Some(ItemSelector::Qualified(q.to_owned()));
        }
        let (glob, item) = s.split_once('#')?;
        Some(ItemSelector::InFiles {
            glob: glob.to_owned(),
            item: item.to_owned(),
        })
    }

    /// The path an entity stands for: an impl block stands for its type.
    fn subject(e: &pw_index::Entity) -> String {
        if e.is(class::IMPL) {
            let module = e.path.rsplit_once("::<impl").map_or("", |(m, _)| m);
            format!("{module}::{}", e.name)
        } else {
            e.path.clone()
        }
    }

    /// Specificity (higher wins), when this selector covers the entity.
    fn covers(&self, e: &pw_index::Entity) -> Option<usize> {
        let subject = Self::subject(e);
        let under = |p: &str| subject == p || subject.starts_with(&format!("{p}::"));
        match self {
            ItemSelector::Qualified(q) => under(q).then(|| 2000 + q.len()),
            ItemSelector::InFiles { glob, item } => {
                if !glob_match(glob, &e.file) {
                    return None;
                }
                let suffix = format!("::{item}");
                let hit = subject.ends_with(&suffix) || subject.contains(&format!("{suffix}::"));
                hit.then(|| 1000 + specificity(glob) + item.len())
            }
        }
    }
}

/// One item selector and the System it claims for.
#[derive(Debug, Clone)]
struct ItemClaim {
    system: String,
    raw: String,
    selector: ItemSelector,
}

/// Who owns what, compiled from an ACF's `paths`: the one answer `membership` and fact reads both
/// use (ADR 0037). Its cost doesn't depend on how many claims there are.
#[derive(Debug, Clone, Default)]
pub struct Claims {
    /// Each block's globs, which alone say who owns a file.
    files: Vec<(String, Vec<Glob>)>,
    items: Vec<ItemClaim>,
    /// Indexes into `items`: qualified selectors by their path, the others by their item.
    qualified: HashMap<String, Vec<usize>>,
    named: HashMap<String, Vec<usize>>,
}

impl Claims {
    pub fn of(acf: &PwDocument, reg: &Registry) -> Claims {
        let mut claims = Claims::default();
        for b in acf.blocks() {
            let paths = reg.role_strings(b, pw_core::registry::FieldRole::Code);
            if paths.is_empty() {
                continue;
            }
            let (selectors, globs): (Vec<_>, Vec<_>) = paths
                .into_iter()
                .partition(|p| ItemSelector::parse(p).is_some());
            claims.files.push((
                b.id.to_owned(),
                globs.iter().map(|g| Glob::new(g)).collect(),
            ));
            for raw in selectors {
                if let Some(selector) = ItemSelector::parse(&raw) {
                    claims.add(b.id, raw, selector);
                }
            }
        }
        claims
    }

    /// Blocks and their file globs, with no item selectors.
    pub fn from_globs(globs: &[(&str, &[&str])]) -> Claims {
        Claims {
            files: globs
                .iter()
                .map(|(b, gs)| ((*b).to_owned(), gs.iter().map(|g| Glob::new(g)).collect()))
                .collect(),
            ..Claims::default()
        }
    }

    fn add(&mut self, system: &str, raw: String, selector: ItemSelector) {
        let i = self.items.len();
        match &selector {
            ItemSelector::Qualified(q) => self.qualified.entry(q.clone()),
            ItemSelector::InFiles { item, .. } => self.named.entry(item.clone()),
        }
        .or_default()
        .push(i);
        self.items.push(ItemClaim {
            system: system.to_owned(),
            raw,
            selector,
        });
    }

    /// Each block's file globs that match `at`, with their specificity.
    fn matching<'a>(&'a self, at: &str) -> Vec<(usize, &'a str, &'a str)> {
        let path = segments(at);
        let mut out = Vec::new();
        for (block, globs) in &self.files {
            for g in globs.iter().filter(|g| g.matches(&path)) {
                out.push((specificity(&g.raw), block.as_str(), g.raw.as_str()));
            }
        }
        out
    }

    /// The blocks owning the file `at`: the most specific glob's, several on a tie.
    pub fn file_owners(&self, at: &str) -> Vec<String> {
        let best = self.matching(at);
        let top = best.iter().map(|(s, _, _)| *s).max();
        let mut out: Vec<String> = Vec::new();
        for (_, block, _) in best.iter().filter(|(s, _, _)| Some(*s) == top) {
            if !out.iter().any(|b| b == block) {
                out.push((*block).to_owned());
            }
        }
        out
    }

    /// The selectors covering `e`, with their specificity, in the order the ACF gives them. Found
    /// from the segments of its path, so an item costs its depth and not the number of claims.
    fn covering(&self, e: &pw_index::Entity) -> Vec<(usize, &ItemClaim)> {
        let subject = ItemSelector::subject(e);
        let parts: Vec<&str> = subject.split("::").collect();
        let mut found: Vec<usize> = Vec::new();
        for start in 0..parts.len() {
            for end in start + 1..=parts.len() {
                let key = parts[start..end].join("::");
                // A qualified path starts the subject; a named item follows a `::`.
                let index = if start == 0 {
                    &self.qualified
                } else {
                    &self.named
                };
                found.extend(index.get(&key).into_iter().flatten());
            }
        }
        found.sort_unstable();
        found.dedup();
        found
            .into_iter()
            .filter_map(|i| {
                let claim = &self.items[i];
                Some((claim.selector.covers(e)?, claim))
            })
            .collect()
    }

    /// Each item an item selector decides, and who owns it. Anything else has its file's owner.
    pub fn item_owners(&self, facts: &pw_index::Facts) -> ItemOwners {
        let mut owners: HashMap<String, Vec<String>> = HashMap::new();
        if self.items.is_empty() {
            return ItemOwners(owners);
        }
        for e in facts.entities.iter().filter(|e| !e.is(class::PART)) {
            let won = winners(&self.covering(e));
            if !won.is_empty() {
                owners.insert(e.path.clone(), won);
            }
        }
        // A part has what holds it for an owner.
        for e in facts.entities.iter().filter(|e| e.is(class::PART)) {
            let mut at = e.parent.as_deref().unwrap_or(&e.path);
            let held = loop {
                if let Some(o) = owners.get(at) {
                    break Some(o.clone());
                }
                let Some((outer, _)) = at.rsplit_once('.').or_else(|| at.rsplit_once("::")) else {
                    break None;
                };
                at = outer;
            };
            if let Some(o) = held {
                owners.insert(e.path.clone(), o);
            }
        }
        ItemOwners(owners)
    }
}

/// The Systems of the most specific selectors: more than one is a tie.
fn winners(covering: &[(usize, &ItemClaim)]) -> Vec<String> {
    let top = covering.iter().map(|(s, _)| *s).max();
    let won: BTreeSet<&str> = covering
        .iter()
        .filter(|(s, _)| Some(*s) == top)
        .map(|(_, c)| c.system.as_str())
        .collect();
    won.into_iter().map(str::to_owned).collect()
}

/// Items' owners where a selector decides them ([`Claims::item_owners`]).
#[derive(Debug, Clone, Default)]
pub struct ItemOwners(HashMap<String, Vec<String>>);

impl ItemOwners {
    pub fn get(&self, path: &str) -> Option<&[String]> {
        self.0.get(path).map(Vec::as_slice)
    }
}

pub fn membership(
    acf: &PwDocument,
    reg: &Registry,
    files: &[SourceFile],
    truncated: bool,
    facts: Option<&pw_index::Facts>,
    previous: &BTreeMap<String, Binding>,
) -> Membership {
    let claims = Claims::of(acf, reg);
    let mut m = Membership {
        analysis: "syntax",
        truncated,
        mappable: acf
            .blocks()
            .filter(|b| reg.is_crossing_side(b.ty))
            .map(|b| b.id.to_owned())
            .collect(),
        pack: facts.map(|f| f.pack.clone()),
        templates: facts.map(|f| f.templates()).unwrap_or_default(),
        unresolved_templates: facts.map(|f| f.unresolved_templates()).unwrap_or_default(),
        ..Membership::default()
    };
    if facts.is_some() {
        m.analysis = "syntax (language pack)";
    }
    let mut packages: BTreeMap<String, String> = BTreeMap::new();
    for b in acf.blocks() {
        // The same rule as `is_external_system`.
        for p in reg.role_strings(b, pw_core::registry::FieldRole::Packages) {
            packages.entry(p).or_insert_with(|| b.id.to_owned());
            m.external_systems.insert(b.id.to_owned());
        }
    }

    // Ownership of every file: the most specific matching glob wins.
    let mut owner_of: BTreeMap<&str, &str> = BTreeMap::new();
    let mut hit: BTreeSet<(&str, &str)> = BTreeSet::new();
    // A file the pack read is source, whatever its language.
    let cut: BTreeSet<&str> = facts
        .iter()
        .flat_map(|f| f.files.iter().map(String::as_str))
        .collect();
    let source = |rel: &str| is_source(rel) || cut.contains(rel);
    for f in files {
        let best = claims.matching(&f.rel);
        hit.extend(best.iter().map(|(_, block, g)| (*block, *g)));
        let Some(top) = best.iter().map(|(s, _, _)| *s).max() else {
            if source(&f.rel) {
                m.unowned.push(f.rel.clone());
            }
            continue;
        };
        let winners: BTreeSet<&str> = best
            .iter()
            .filter(|(s, _, _)| *s == top)
            .map(|(_, b, _)| *b)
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
        if source(&f.rel) {
            m.files
                .entry(owner.to_owned())
                .or_default()
                .push(f.rel.clone());
        }
    }
    // Orphans: crossing ends placed under another crossing end that nobody owns.
    let owners = pw_core::acf::owners(reg, acf);
    for b in acf.blocks().filter(|b| reg.is_crossing_side(b.ty)) {
        for (label, targets) in &b.links {
            if !reg
                .link(b.ty, label)
                .is_some_and(|l| l.role == pw_core::registry::Role::Forward)
            {
                continue;
            }
            for t in targets {
                let placed = acf.blocks().find(|x| x.id == t);
                if placed.is_some_and(|x| reg.is_crossing_side(x.ty)) && !owners.contains_key(t) {
                    m.orphans.push((t.to_owned(), b.id.to_owned()));
                }
            }
        }
    }
    // Unclaimed: crossing ends with no code claim of their own.
    let planned_blocks = reg.planned(acf);
    m.unclaimed = acf
        .blocks()
        .filter(|b| reg.is_crossing_side(b.ty) && !planned_blocks.contains(b.id))
        .filter(|b| !m.external_systems.contains(b.id))
        .filter(|b| {
            !claims
                .files
                .iter()
                .any(|(x, gs)| x == b.id && !gs.is_empty())
                && !claims.items.iter().any(|c| c.system == b.id)
        })
        .map(|b| b.id.to_owned())
        .collect();

    // A planned System's globs name code that does not exist yet: not reported as empty.
    let planned = |id: &str| planned_blocks.contains(id);
    for (block, gs) in &claims.files {
        if planned(block) {
            m.planned_systems.push(block.clone());
            continue;
        }
        for g in gs {
            if !hit.contains(&(block.as_str(), g.raw.as_str())) {
                m.empty_globs.push((block.clone(), g.raw.clone()));
            }
        }
    }

    // Each block's code is its own files plus those of blocks it contains.
    let subtree = subtrees(acf, reg);

    // Crates and their runtime dependencies: build units from the pack (cargo metadata), else
    // manifest lines.
    let mut deps: Vec<(String, Vec<String>)> = Vec::new();
    if let Some(f) = facts {
        let local: BTreeSet<&str> = f.units.iter().map(|u| u.package.as_str()).collect();
        for u in &f.units {
            let Some(owner) = owner_of.get(u.manifest.as_str()) else {
                continue;
            };
            m.crates.push(Crate {
                name: u.package.clone(),
                dir: u.dir.clone(),
                owner: (*owner).to_owned(),
            });
            let runtime: Vec<String> = u
                .deps
                .iter()
                .filter(|d| d.kind == "normal")
                .map(|d| d.package.clone())
                .collect();
            deps.push((u.package.clone(), runtime));
        }
        let _ = local;
    }
    for f in files
        .iter()
        .filter(|_| facts.is_none())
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
    let dirs = crossings(acf, reg);
    let declared: Vec<(String, String, String)> = dirs
        .iter()
        .map(|(b, p, c, _)| (b.clone(), p.clone(), c.clone()))
        .collect();
    let channels = channels(&dirs);
    for (from, ds) in &deps {
        let from_owner = crate_owner.get(from.as_str()).copied().unwrap_or_default();
        for to in ds.iter().filter(|d| !crate_owner.contains_key(d.as_str())) {
            let package = format!("cargo:{to}");
            let mapped_by = packages.get(&package).cloned();
            let declared_by = match &mapped_by {
                Some(x) => {
                    let (consumers, providers) = (subtree(from_owner), subtree(x));
                    declared
                        .iter()
                        .filter(|(_, p, c)| providers.contains(p) && consumers.contains(c))
                        .map(|(id, _, _)| id.clone())
                        .collect()
                }
                None => vec![],
            };
            m.externals.push(ExternalCrossing {
                consumer: from_owner.to_owned(),
                from_crate: from.clone(),
                mapped_by,
                declared_by,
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

    if let Some(f) = facts {
        m.pack_limit_counts = (f.unsupported.len(), f.problems.len());
        let files: BTreeSet<&str> = owner_of.keys().copied().collect();
        let crates: BTreeSet<&str> = m.crates.iter().map(|c| c.name.as_str()).collect();
        m.pack_limits = if f.limits.is_empty() {
            // An older pack: scope each limit from its text.
            let limits = |list: &[String], problem: bool| -> Vec<PackLimit> {
                list.iter()
                    .take(PACK_LIMITS)
                    .map(|t| PackLimit {
                        scope: limit_scope(t, &files, &crates),
                        problem,
                        text: t.clone(),
                    })
                    .collect()
            };
            let mut all = limits(&f.unsupported, false);
            all.extend(limits(&f.problems, true));
            all
        } else {
            // The pack says what each limit is about: no text is parsed.
            let mut problems = 0;
            let mut unsupported = 0;
            f.limits
                .iter()
                .filter(|l| {
                    let n = if l.problem {
                        &mut problems
                    } else {
                        &mut unsupported
                    };
                    *n += 1;
                    *n <= PACK_LIMITS
                })
                .map(|l| PackLimit {
                    scope: match (&l.file, &l.krate) {
                        (Some(f), _) => LimitScope::File(f.clone()),
                        (None, Some(k)) => LimitScope::Crate(k.clone()),
                        (None, None) => LimitScope::Inventory,
                    },
                    problem: l.problem,
                    text: l.text.clone(),
                })
                .collect()
        };
        items(
            &mut m, acf, reg, f, &claims, &owner_of, &declared, &channels, previous,
        );
        return m;
    }

    // Endpoint symbols resolve in their owning System's code.
    let rust_files: Vec<&SourceFile> = files.iter().filter(|f| f.rel.ends_with(".rs")).collect();
    let texts: BTreeMap<&str, String> = rust_files
        .iter()
        .filter_map(|f| Some((f.rel.as_str(), read(f)?)))
        .collect();
    for (block, provider) in endpoints_of(&channels) {
        let Some(b) = acf.blocks().find(|b| b.id == block) else {
            continue;
        };
        let Some(symbol) = reg.role_str(b, pw_core::registry::FieldRole::Symbol) else {
            continue;
        };
        let status = if planned_blocks.contains(b.id) {
            SymbolStatus::Planned
        } else if m.external_systems.contains(provider) {
            external_symbol(acf, reg, provider, symbol)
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
            block: block.to_owned(),
            symbol: symbol.to_owned(),
            status,
        });
    }
    m
}

/// One Endpoint as one Stitch direction uses it: `(endpoint, stitch, provider, consumer)`.
type Channel = (String, String, String, String);

fn channels(dirs: &[crate::Direction]) -> Vec<Channel> {
    dirs.iter()
        .flat_map(|(b, p, c, via)| {
            via.iter()
                .map(move |e| (e.clone(), b.clone(), p.clone(), c.clone()))
        })
        .collect()
}

/// Each Endpoint some Stitch references, once, with its owning System.
fn endpoints_of(channels: &[Channel]) -> Vec<(&str, &str)> {
    let mut out: Vec<(&str, &str)> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for (e, _, p, _) in channels {
        if seen.insert(e) {
            out.push((e, p));
        }
    }
    out
}

/// A lookup of each block's subtree, worked out once: `membership` asks for every call and
/// Endpoint, and a subtree costs a walk of the whole ACF (ADR 0037 decision 6).
fn subtrees<'a>(
    acf: &'a PwDocument,
    reg: &'a Registry,
) -> impl Fn(&str) -> Rc<BTreeSet<String>> + 'a {
    let seen = RefCell::new(HashMap::<String, Rc<BTreeSet<String>>>::new());
    move |id| {
        seen.borrow_mut()
            .entry(id.to_owned())
            .or_insert_with(|| Rc::new(island(acf, reg, &[id])))
            .clone()
    }
}

/// Function-level membership from pack facts: entity ownership (item selectors over file
/// ownership), exact Endpoint symbols, call crossings and bindings.
#[allow(clippy::too_many_arguments)]
fn items(
    m: &mut Membership,
    acf: &PwDocument,
    reg: &Registry,
    f: &pw_index::Facts,
    claims: &Claims,
    owner_of: &BTreeMap<&str, &str>,
    declared: &[(String, String, String)],
    channels: &[Channel],
    previous: &BTreeMap<String, Binding>,
) {
    let subtree = subtrees(acf, reg);
    let bind = |e: &pw_index::Entity, claim: &str| Binding {
        path: e.path.clone(),
        file: e.file.clone(),
        line: e.span.start_line,
        kind: e.template.clone(),
        fingerprint: e.fingerprint.clone(),
        claim: claim.to_owned(),
    };
    let candidates = |b: &Binding| -> Vec<String> {
        f.entities
            .iter()
            .filter(|e| e.fingerprint == b.fingerprint && e.template == b.kind && e.path != b.path)
            .map(|e| e.path.clone())
            .collect()
    };
    // A lost name's history counts only while its claim is the one observed (H3): an edited
    // claim is a new question, not a rename of the old answer.
    let lose = |m: &mut Membership, key: String, claim: &str| {
        if let Some(prev) = previous
            .get(&key)
            .filter(|p| p.claim.is_empty() || p.claim == claim)
        {
            let c = candidates(prev);
            let verdict = match c.len() {
                0 => "no candidate",
                1 => "probable rename or move",
                _ => "ambiguous",
            };
            m.lost.push(Lost {
                key,
                previous: prev.clone(),
                candidates: c,
                verdict: verdict.into(),
            });
        }
    };

    // Paths the pack gives to more than one item (`impl` blocks are named by their type and
    // trait, so two of them may share a path too).
    let mut by_path: BTreeMap<&str, Vec<(String, u32)>> = BTreeMap::new();
    for e in f.entities.iter().filter(|e| !e.is(class::PART)) {
        by_path
            .entry(e.path.as_str())
            .or_default()
            .push((e.file.clone(), e.span.start_line));
    }
    m.duplicate_paths = by_path
        .into_iter()
        .filter(|(_, sites)| sites.len() > 1)
        .map(|(path, sites)| DuplicatePath {
            path: path.to_owned(),
            sites,
        })
        .collect();

    // Entity ownership: the file's owner, unless an item selector claims it (most specific wins).
    let mut bound: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut bound_items: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for e in f.entities.iter().filter(|e| !e.is(class::PART)) {
        let file_owner = owner_of.get(e.file.as_str()).map(|o| (*o).to_owned());
        let covering = claims.covering(e);
        for (_, claim) in &covering {
            let (system, raw) = (&claim.system, &claim.raw);
            *bound.entry((system.clone(), raw.clone())).or_default() += 1;
            let items = bound_items
                .entry((system.clone(), raw.clone()))
                .or_default();
            if items.len() < UNRESOLVED_SITES {
                items.push(e.path.clone());
            }
            m.bindings
                .entry(format!("selector:{system}:{raw}"))
                .or_insert_with(|| bind(e, raw));
        }
        let won = winners(&covering);
        let owner = match won.as_slice() {
            [] => file_owner,
            [one] => {
                if file_owner.as_deref() != Some(one.as_str()) {
                    m.carved.push(Carved {
                        entity: e.path.clone(),
                        file: e.file.clone(),
                        owner: one.clone(),
                        file_owner: file_owner.clone(),
                    });
                }
                Some(one.clone())
            }
            _ => {
                m.overlaps.push((e.path.clone(), won));
                continue;
            }
        };
        if let Some(o) = owner {
            m.entity_owner.insert(e.path.clone(), o);
        }
    }
    for ItemClaim { system, raw, .. } in &claims.items {
        if !bound.contains_key(&(system.clone(), raw.clone())) {
            m.unbound.push((system.clone(), raw.clone()));
            lose(m, format!("selector:{system}:{raw}"), raw);
        }
    }
    m.multi_bound = bound
        .iter()
        .filter(|(_, n)| **n > 1)
        .map(|((system, selector), n)| MultiBound {
            system: system.clone(),
            selector: selector.clone(),
            count: *n,
            items: bound_items
                .get(&(system.clone(), selector.clone()))
                .cloned()
                .unwrap_or_default(),
        })
        .collect();

    // Endpoint symbols: the exact item, re-exports followed, owned within the provider's
    // subtree.
    let planned_blocks = reg.planned(acf);
    let by_id: HashMap<&str, _> = acf.blocks().map(|b| (b.id, b)).collect();
    for (block, provider) in endpoints_of(channels) {
        let Some(&b) = by_id.get(block) else {
            continue;
        };
        let Some(symbol) = reg.role_str(b, pw_core::registry::FieldRole::Symbol) else {
            continue;
        };
        let key = format!("symbol:{block}");
        let status = if planned_blocks.contains(b.id) {
            SymbolStatus::Planned
        } else if m.external_systems.contains(provider) {
            external_symbol(acf, reg, provider, symbol)
        } else {
            match f.entity(symbol) {
                Some(e) => {
                    m.bindings.insert(key, bind(e, symbol));
                    let mine = subtree(provider);
                    let at = (e.file.clone(), e.span.start_line as usize);
                    if m.entity_owner
                        .get(&e.path)
                        .is_some_and(|o| mine.contains(o))
                    {
                        SymbolStatus::Resolved {
                            file: at.0,
                            line: at.1,
                        }
                    } else {
                        SymbolStatus::Elsewhere {
                            file: at.0,
                            line: at.1,
                        }
                    }
                }
                None => {
                    lose(m, key, symbol);
                    SymbolStatus::Missing
                }
            }
        };
        m.symbols.push(SymbolCheck {
            block: block.to_owned(),
            symbol: symbol.to_owned(),
            status,
        });
    }

    // Call crossings: resolved references from one System's function to another's item.
    let mut symbol_of: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for s in m
        .symbols
        .iter()
        .filter(|s| matches!(s.status, SymbolStatus::Resolved { .. }))
    {
        if let Some(e) = f.entity(&s.symbol) {
            symbol_of
                .entry(e.path.clone())
                .or_default()
                .push(s.block.as_str());
        }
    }
    // One crossing per (caller, target), keeping every kind seen and the strongest one.
    let strength = |k: &str| match k {
        "call" => 0,
        "macro" => 1,
        "path" => 2,
        "type" => 3,
        "use" => 4,
        _ => 5,
    };
    let mut seen: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut contained: BTreeSet<(String, String)> = BTreeSet::new();
    // Crates of the Work Space (by their path identifier) and their owners; which of them the
    // pack indexed completely, so a missing item there is evidence, not a gap.
    let crate_owner: BTreeMap<String, String> = m
        .crates
        .iter()
        .map(|c| (c.name.replace('-', "_"), c.owner.clone()))
        .collect();
    let complete = complete_crates(m, f, &crate_owner);
    let mut unattributed: BTreeMap<Option<String>, Unresolved> = BTreeMap::new();
    let mut dangling = Vec::new();
    let mut member_refs = 0;
    for r in &f.references {
        let Some(to) = &r.resolved else { continue };
        // A reference outside any function (`use`, `impl b::Trait for T`, module scope) starts
        // at its file, owned by the file's System.
        let from = r.from.clone().unwrap_or_else(|| r.file.clone());
        let a = match &r.from {
            Some(x) => m.entity_owner.get(x).cloned(),
            None => owner_of.get(r.file.as_str()).map(|o| (*o).to_owned()),
        };
        let Some(target) = f.entity(to) else {
            let head = to.split("::").next().unwrap_or("");
            if !crate_owner.contains_key(head) {
                continue; // `std`, `core`, `alloc` or a dependency: an external (see `externals`)
            }
            // `use a_crate;` and `use m::{self}` name a crate or module, not a missing item.
            let to = to.strip_suffix("::self").unwrap_or(to);
            if to == head || f.entity(to).is_some_and(|e| e.is(class::MODULE)) {
                continue;
            }
            let (parent, _) = to.rsplit_once("::").unwrap_or((to, ""));
            let parent_entity = f.entity(parent);
            if parent_entity.is_some_and(|e| e.is(class::CONTAINER) || e.is(class::IMPL)) {
                member_refs += 1;
                continue;
            }
            let module_indexed =
                parent == head || parent_entity.is_some_and(|e| e.is(class::MODULE));
            let (status, reason) = if !module_indexed {
                (
                    "unknown",
                    "its module is not indexed (a re-exported or generated module)",
                )
            } else if complete.contains(head) {
                (
                    "broken",
                    "no such item in a module the pack indexed completely",
                )
            } else {
                ("unknown", "no such item, but the pack did not index this crate completely (limits, unfollowed `use`, or `macro_rules!`)")
            };
            dangling.push(Dangling {
                system: a,
                caller: from,
                target: to.to_owned(),
                target_system: crate_owner.get(head).cloned(),
                file: r.file.clone(),
                line: r.line,
                kind: r.kind.clone(),
                status: status.into(),
                reason: reason.into(),
            });
            continue;
        };
        let b = m.entity_owner.get(&target.path).cloned();
        let (Some(a), Some(b)) = (a.clone(), b) else {
            let u = unattributed.entry(a.clone()).or_insert_with(|| Unresolved {
                system: a,
                count: 0,
                kinds: BTreeMap::new(),
                sites: vec![],
            });
            u.count += 1;
            *u.kinds.entry(r.kind.clone()).or_default() += 1;
            if u.sites.len() < UNRESOLVED_SITES {
                u.sites.push((r.file.clone(), r.line, r.text.clone()));
            }
            continue;
        };
        let (a, b) = (&a, &b);
        if a == b {
            continue;
        }
        if let Some(&i) = seen.get(&(from.clone(), target.path.clone())) {
            let c = &mut m.calls[i];
            if !c.kinds.contains(&r.kind) {
                c.kinds.push(r.kind.clone());
                c.kinds.sort_by_key(|k| strength(k));
            }
            if strength(&r.kind) < strength(&c.kind) {
                c.kind = r.kind.clone();
                c.file = r.file.clone();
                c.line = r.line;
            }
            continue;
        }
        if contained.contains(&(a.clone(), b.clone())) {
            continue;
        }
        let (consumers, providers) = (subtree(a), subtree(b));
        if consumers.contains(b) || providers.contains(a) {
            contained.insert((a.clone(), b.clone()));
            continue; // containment, not a crossing
        }
        let declared_by: Vec<String> = declared
            .iter()
            .filter(|(_, p, c)| providers.contains(p) && consumers.contains(c))
            .map(|(id, _, _)| id.clone())
            .collect();
        // Nothing declares it: say whether a Stitch exists in the other direction or between
        // the Systems that contain these two, so "no Stitch" is not said when there is one.
        let near: Vec<(String, String)> = if declared_by.is_empty() {
            let mut near = Vec::new();
            for (id, p, c) in declared {
                if consumers.contains(p) && providers.contains(c) {
                    near.push((id.clone(), "other direction".to_owned()));
                } else if subtree(p).contains(b) && subtree(c).contains(a) {
                    near.push((id.clone(), "parent level".to_owned()));
                }
            }
            near.sort();
            near.dedup();
            near
        } else {
            vec![]
        };
        let (endpoint, stitch) = symbol_of
            .get(&target.path)
            .and_then(|es| {
                channels.iter().find(|(x, s, _, _)| {
                    es.iter().any(|e| e == x) && declared_by.iter().any(|d| d == s)
                })
            })
            .map(|(e, s, _, _)| (Some(e.clone()), Some(s.clone())))
            .unwrap_or_default();
        seen.insert((from.clone(), target.path.clone()), m.calls.len());
        m.calls.push(CallCrossing {
            from,
            to: target.path.clone(),
            consumer: a.clone(),
            provider: b.clone(),
            file: r.file.clone(),
            line: r.line,
            kind: r.kind.clone(),
            kinds: vec![r.kind.clone()],
            target_kind: target.template.clone(),
            target_callable: target.is(class::CALLABLE),
            near,
            declared_by,
            endpoint,
            stitch,
        });
    }

    m.dangling = dangling;
    m.unattributed = unattributed.into_values().collect();
    m.member_refs = member_refs;

    // Unresolved references: unknowns at the System they start in.
    let mut unresolved: BTreeMap<Option<String>, Unresolved> = BTreeMap::new();
    for r in f.references.iter().filter(|r| r.resolved.is_none()) {
        let system = match &r.from {
            Some(from) => m.entity_owner.get(from).cloned(),
            None => owner_of.get(r.file.as_str()).map(|o| (*o).to_owned()),
        };
        let u = unresolved
            .entry(system.clone())
            .or_insert_with(|| Unresolved {
                system,
                count: 0,
                kinds: BTreeMap::new(),
                sites: vec![],
            });
        u.count += 1;
        *u.kinds.entry(r.kind.clone()).or_default() += 1;
        if u.sites.len() < UNRESOLVED_SITES {
            u.sites.push((r.file.clone(), r.line, r.text.clone()));
        }
    }
    m.unresolved = unresolved.into_values().collect();

    // Endpoint use: per Stitch, each resolved Endpoint it references must be referenced (not
    // merely imported) by a function the Stitch's other side owns. A method seen only by name
    // (the syntax tier does not resolve receivers) is `unverified`: an unknown, not a use.
    const SITES: usize = 3;
    let planned_blocks = reg.planned(acf);
    let planned = |id: &str| planned_blocks.contains(id);
    let mut uses = Vec::new();
    let mut resolved: HashMap<&str, &SymbolCheck> = HashMap::new();
    for s in m
        .symbols
        .iter()
        .filter(|s| matches!(s.status, SymbolStatus::Resolved { .. }))
    {
        resolved.entry(s.block.as_str()).or_insert(s);
    }
    let mut refs_to: HashMap<&str, Vec<&pw_index::Reference>> = HashMap::new();
    let mut methods_named: HashMap<&str, Vec<&pw_index::Reference>> = HashMap::new();
    for r in &f.references {
        if r.kind != "use" {
            if let Some(e) = r.resolved.as_deref().and_then(|x| f.entity(x)) {
                refs_to.entry(e.path.as_str()).or_default().push(r);
            }
        }
        if r.kind == "method" {
            if let Some(name) = r.text.rsplit('.').next() {
                methods_named.entry(name).or_default().push(r);
            }
        }
    }
    for (e, stitch, _, consumer) in channels {
        let Some(&s) = resolved.get(e.as_str()) else {
            continue;
        };
        if planned(stitch) {
            continue;
        }
        let Some(target) = f.entity(&s.symbol) else {
            continue;
        };
        let callers = subtree(consumer);
        let by_caller = |r: &&pw_index::Reference| {
            r.from
                .as_ref()
                .and_then(|from| m.entity_owner.get(from))
                .is_some_and(|o| callers.contains(o))
        };
        let exact: Vec<(String, u32)> = refs_to
            .get(target.path.as_str())
            .into_iter()
            .flatten()
            .copied()
            .filter(by_caller)
            .map(|r| (r.file.clone(), r.line))
            .collect();
        let name = target.path.rsplit("::").next().unwrap_or(&target.path);
        let named: Vec<(String, u32)> = if exact.is_empty() && target.is(class::METHOD) {
            methods_named
                .get(name)
                .into_iter()
                .flatten()
                .copied()
                .filter(by_caller)
                .map(|r| (r.file.clone(), r.line))
                .collect()
        } else {
            vec![]
        };
        let (status, sites) = match (exact.is_empty(), named.is_empty()) {
            (false, _) => ("called", exact),
            (true, false) => ("unverified", named),
            (true, true) => ("uncalled", vec![]),
        };
        uses.push(EndpointUse {
            block: s.block.clone(),
            stitch: stitch.clone(),
            consumer: consumer.clone(),
            symbol: s.symbol.clone(),
            status,
            sites: sites.into_iter().take(SITES).collect(),
        });
    }
    // External Endpoints: used when code the other side owns refers into any package their
    // owner claims — calls, types, paths and imports alike (a derive needs only its `use`).
    // References outside functions count for the file's owner.
    for (e, stitch, provider, consumer) in channels {
        let Some(s) = m
            .symbols
            .iter()
            .find(|s| &s.block == e && matches!(s.status, SymbolStatus::Package { .. }))
        else {
            continue;
        };
        let crates: BTreeSet<String> = acf
            .blocks()
            .filter(|b| b.id == provider)
            .flat_map(|b| reg.role_strings(b, pw_core::registry::FieldRole::Packages))
            .filter_map(|p| crate_path(&p))
            .collect();
        let callers = subtree(consumer);
        let sites: Vec<(String, u32)> = f
            .references
            .iter()
            .filter(|r| {
                r.resolved
                    .as_deref()
                    .and_then(|x| x.split("::").next())
                    .is_some_and(|head| crates.contains(head))
            })
            .filter(|r| {
                let owner = match &r.from {
                    Some(from) => m.entity_owner.get(from).map(String::as_str),
                    None => owner_of.get(r.file.as_str()).copied(),
                };
                owner.is_some_and(|o| callers.contains(o))
            })
            .map(|r| (r.file.clone(), r.line))
            .collect();
        uses.push(EndpointUse {
            block: s.block.clone(),
            stitch: stitch.clone(),
            consumer: consumer.clone(),
            symbol: s.symbol.clone(),
            status: if sites.is_empty() {
                "uncalled"
            } else {
                "called"
            },
            sites: sites.into_iter().take(SITES).collect(),
        });
    }
    // Unverifiable at this tier: every resolved Endpoint the Stitch references is a method.
    let syntax_tier = m.pack.as_deref().is_some_and(|p| p.contains("(syntax)"));
    if syntax_tier {
        let mut by_stitch: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for u in &uses {
            let e = by_stitch.entry(u.stitch.as_str()).or_default();
            e.0 += 1;
            if f.entity(&u.symbol).is_some_and(|x| x.is(class::METHOD)) {
                e.1 += 1;
            }
        }
        m.unverifiable_stitches = by_stitch
            .into_iter()
            .filter(|(_, (all, methods))| *all > 0 && all == methods)
            .map(|(s, _)| s.to_owned())
            .collect();
    }
    m.endpoint_use = uses;
}

/// Exact call sites of item `target` (re-exports followed) from functions owned by `systems`
/// (pack facts; syntax-resolved, so method calls are not among them).
pub fn call_sites(
    m: &Membership,
    facts: &pw_index::Facts,
    systems: &BTreeSet<String>,
    target: &str,
) -> Vec<Reference> {
    let Some(t) = facts.entity(target) else {
        return vec![];
    };
    facts
        .references
        .iter()
        .filter(|r| r.kind != "use")
        .filter(|r| {
            r.resolved
                .as_deref()
                .and_then(|x| facts.entity(x))
                .is_some_and(|e| e.path == t.path)
        })
        .filter(|r| {
            r.from
                .as_ref()
                .and_then(|f| m.entity_owner.get(f))
                .is_some_and(|o| systems.contains(o))
        })
        .map(|r| Reference {
            file: r.file.clone(),
            line: r.line,
            text: format!("{} in {}", r.text, r.from.as_deref().unwrap_or("?")),
        })
        .collect()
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

/// A repository's dependency on a crate another repository of the Work Space provides (ADR 0018,
/// W1c): a crossing between repositories, not an external. Ids are qualified by repository
/// (`plugins/sys.block-graph` → `patchwork/sys.plugins`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RepoCrossing {
    /// The depending System, qualified (`plugins/sys.block-graph`).
    pub caller: String,
    pub from_crate: String,
    /// The System owning the crate depended on, qualified (`patchwork/sys.plugins`).
    pub provider: String,
    pub to_crate: String,
    /// Stitches of the Work Space's Stitches ACF that declare it.
    pub declared_by: Vec<String>,
}

/// Move out of `m.externals` the dependencies on crates another repository of the Work Space
/// provides (`provided`: crate names). They are crossings between repositories, declared in the
/// Work Space's Stitches ACF and checked by [`repo_crossings`]; the externals rules no longer see them.
pub fn take_workspace_crates(
    m: &mut Membership,
    provided: &BTreeSet<String>,
) -> Vec<ExternalCrossing> {
    let (inside, outside): (Vec<_>, Vec<_>) =
        std::mem::take(&mut m.externals).into_iter().partition(|e| {
            e.package
                .strip_prefix("cargo:")
                .is_some_and(|c| provided.contains(c))
        });
    m.externals = outside;
    inside
}

/// The crossings between repositories (`repos`: each repository's qualifier, its membership and
/// the dependencies [`take_workspace_crates`] took from it), each with the Stitches of the
/// composed Work Space view (`workspace`, ids qualified) that declare it: a crossing block whose
/// two sides are the caller and the provider, or Systems that own them.
pub fn repo_crossings(
    repos: &[(String, &Membership, Vec<ExternalCrossing>)],
    workspace: &PwDocument,
    reg: &Registry,
) -> Vec<RepoCrossing> {
    let provider_of: BTreeMap<&str, (&str, &str)> = repos
        .iter()
        .flat_map(|(q, m, _)| {
            m.crates
                .iter()
                .map(move |c| (c.name.as_str(), (q.as_str(), c.owner.as_str())))
        })
        .collect();
    let owners = pw_core::acf::owners(reg, workspace);
    // A System and every System that owns it (bounded by the file's size: owners form a tree).
    let lineage = |id: &str| -> Vec<String> {
        let mut out = vec![id.to_owned()];
        while let Some(o) = owners.get(out.last().unwrap().as_str()) {
            if out.len() > workspace.len() || out.iter().any(|x| x == o) {
                break;
            }
            out.push((*o).to_owned());
        }
        out
    };
    let stitches: Vec<(&str, pw_core::view::TargetsRef<'_>)> = workspace
        .blocks()
        .filter_map(|b| {
            let (sides, _) = reg.crossing(b.ty)?;
            Some((b.id, b.links.get(&sides.label)?))
        })
        .collect();
    let mut out: Vec<RepoCrossing> = Vec::new();
    for (q, _, taken) in repos {
        for e in taken {
            let Some(name) = e.package.strip_prefix("cargo:") else {
                continue;
            };
            let Some((pq, owner)) = provider_of.get(name) else {
                continue;
            };
            if pq == q {
                continue;
            }
            let caller = format!("{q}/{}", e.consumer);
            let provider = format!("{pq}/{owner}");
            if out.iter().any(|c| {
                c.caller == caller
                    && c.provider == provider
                    && c.from_crate == e.from_crate
                    && c.to_crate == name
            }) {
                continue;
            }
            let (from, to) = (lineage(&caller), lineage(&provider));
            let declared_by = stitches
                .iter()
                .filter(|(_, sides)| {
                    sides.iter().any(|s| from.iter().any(|x| x == s))
                        && sides.iter().any(|s| to.iter().any(|x| x == s))
                })
                .map(|(id, _)| (*id).to_owned())
                .collect();
            out.push(RepoCrossing {
                caller,
                from_crate: e.from_crate.clone(),
                provider,
                to_crate: name.to_owned(),
                declared_by,
            });
        }
    }
    out
}

/// `workspace.crossing-declared`: every crossing between repositories is declared by a Stitch of
/// the Work Space's Stitches ACF. One violation per caller and provider.
pub fn repo_crossing_diagnostics(crossings: &[RepoCrossing]) -> Vec<Diagnostic> {
    let mut undeclared: BTreeMap<(&str, &str), Vec<&str>> = BTreeMap::new();
    for c in crossings.iter().filter(|c| c.declared_by.is_empty()) {
        let crates = undeclared
            .entry((c.caller.as_str(), c.provider.as_str()))
            .or_default();
        if !crates.contains(&c.to_crate.as_str()) {
            crates.push(&c.to_crate);
        }
    }
    undeclared
        .into_iter()
        .map(|((caller, provider), crates)| Diagnostic {
            rule: "workspace.crossing-declared",
            subject: caller.to_owned(),
            message: format!(
                "{caller} depends on {} ({provider}, another repository of the Work Space) but no Stitch in the Work Space's Stitches ACF joins {caller} to {provider}",
                crates.join(", ")
            ),
        })
        .collect()
}

/// Calls between two Systems that a Stitch joins, to an item none of that Stitch's Endpoints
/// names (`stitch.endpoint-missing`): the Stitch exists, but this call does not go through it, so
/// an isolated (E1) build withholds the item. Grouped per (consumer, provider, Stitch).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EndpointMissing {
    pub consumer: String,
    pub provider: String,
    pub stitches: Vec<String>,
    pub count: usize,
    /// Count per reference kind (`call`, `type`, `path`, `macro`).
    pub kinds: BTreeMap<String, usize>,
    /// The first few items reached: (item, file, line).
    pub items: Vec<(String, String, u32)>,
}

pub fn endpoint_missing(m: &Membership) -> Vec<EndpointMissing> {
    let mut groups: BTreeMap<(&str, &str), EndpointMissing> = BTreeMap::new();
    for c in m
        .calls
        .iter()
        .filter(|c| !c.declared_by.is_empty() && c.endpoint.is_none())
    {
        let g = groups
            .entry((c.consumer.as_str(), c.provider.as_str()))
            .or_insert_with(|| EndpointMissing {
                consumer: c.consumer.clone(),
                provider: c.provider.clone(),
                stitches: c.declared_by.clone(),
                count: 0,
                kinds: BTreeMap::new(),
                items: vec![],
            });
        g.count += 1;
        *g.kinds.entry(c.kind.clone()).or_default() += 1;
        if g.items.len() < UNRESOLVED_SITES {
            g.items.push((c.to.clone(), c.file.clone(), c.line));
        }
    }
    groups.into_values().collect()
}

/// A call the semantic tier resolved: where it is, and what it reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedReference {
    /// Qualified as facts are (`plugins:…` for another root).
    pub file: String,
    pub line: u32,
    /// The target's qualified path, by the tool's symbol.
    pub path: String,
    /// Where it's defined, when this root indexed it: the surest way to its item.
    pub defined_in: Option<String>,
    pub defined_at: Option<u32>,
}

/// Calls between two Systems no Stitch joins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndeclaredStitch {
    pub consumer: String,
    pub provider: String,
    pub references: usize,
    pub sample: Vec<(String, u32, String)>,
}

/// A function reached across a boundary with no Endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingEndpoint {
    pub symbol: String,
    pub provider: String,
    pub consumers: Vec<String>,
    pub references: usize,
    /// The Stitches that would carry it, if the Systems are joined.
    pub stitches: Vec<String>,
}

/// What code does against what the ACF declares, by the semantic tier. A report, not a check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivedReport {
    pub counts: DerivedCounts,
    pub stitches: DerivedStitches,
    pub endpoints: DerivedEndpoints,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivedCounts {
    pub references: usize,
    /// Reached a function in the facts.
    pub matched: usize,
    /// Its target is outside the Work Space, or isn't in the facts.
    pub unmatched: usize,
    /// From test code: left out, since a test may reach across a boundary on purpose.
    pub tests: usize,
    /// Inside one System, or between a System and one it contains.
    pub internal: usize,
    pub crossing: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivedStitches {
    pub declared: usize,
    pub used: usize,
    pub undeclared: Vec<UndeclaredStitch>,
    /// Stitches no call or syntax-tier reference uses: (Stitch, its Systems).
    pub unused: Vec<(String, Vec<String>)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DerivedEndpoints {
    pub declared: usize,
    pub used: usize,
    /// Endpoints no call or syntax-tier reference reaches: (Endpoint, symbol).
    pub unused: Vec<(String, String)>,
    pub unused_total: usize,
    pub missing: Vec<MissingEndpoint>,
    pub missing_total: usize,
}

/// Set what `references` reach against the ACF's Stitches and Endpoints. `max` cuts each list; each
/// says its total. The syntax tier's crossings count as use too: it sees types and paths, and the
/// semantic reader sees only functions.
pub fn derived_report(
    m: &Membership,
    f: &pw_index::Facts,
    acf: &PwDocument,
    reg: &Registry,
    references: &[DerivedReference],
    max: usize,
) -> DerivedReport {
    use pw_core::registry::FieldRole;
    // The innermost item at a line, with the items of each file together.
    let mut items: BTreeMap<&str, Vec<&pw_index::Entity>> = BTreeMap::new();
    for e in f.entities.iter().filter(|e| !e.is(class::PART)) {
        items.entry(e.file.as_str()).or_default().push(e);
    }
    let at = |file: &str, line: u32| {
        items
            .get(file)?
            .iter()
            .filter(|e| e.span.start_line <= line && line <= e.span.end_line)
            .filter(|e| !e.is(class::MODULE) && !e.is(class::IMPL))
            .min_by_key(|e| e.span.end_line - e.span.start_line)
            .copied()
    };
    let file_owner: BTreeMap<&str, &str> = m
        .files
        .iter()
        .flat_map(|(o, fs)| fs.iter().map(move |f| (f.as_str(), o.as_str())))
        .collect();
    let owner_of = pw_core::acf::owners(reg, acf);
    let contains = |a: &str, b: &str| {
        let mut x = Some(b);
        for _ in 0..64 {
            let Some(id) = x else { return false };
            if id == a {
                return true;
            }
            x = owner_of.get(id).copied();
        }
        false
    };
    // Each pair's Stitches, and which block names each symbol.
    let mut joined: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    let mut stitches: Vec<(String, Vec<String>)> = Vec::new();
    for b in acf.blocks() {
        if let (Some(_), Some([x, y])) = (reg.crossing(b.ty), crate::sides(reg, b)) {
            joined
                .entry((x.clone(), y.clone()))
                .or_default()
                .push(b.id.to_owned());
            joined
                .entry((y.clone(), x.clone()))
                .or_default()
                .push(b.id.to_owned());
            stitches.push((b.id.to_owned(), vec![x, y]));
        }
    }
    let via: BTreeSet<&str> = acf
        .blocks()
        .filter_map(|b| Some((b, reg.crossing(b.ty)?.1)))
        .flat_map(|(b, l)| b.links.get(&l.label).into_iter().flatten())
        .collect();
    // By the item a symbol is, so one naming a re-export matches a call of the item behind it.
    let endpoints: BTreeMap<String, (&str, &str)> = acf
        .blocks()
        .filter(|b| via.contains(b.id))
        .filter_map(|b| {
            let s = reg.role_value(b, FieldRole::Symbol)?.as_str()?;
            let item = f.entity(s).map_or(s, |e| e.path.as_str());
            Some((item.to_owned(), (b.id, s)))
        })
        .collect();

    let mut counts = DerivedCounts {
        references: references.len(),
        ..DerivedCounts::default()
    };
    let mut undeclared: BTreeMap<(String, String), UndeclaredStitch> = BTreeMap::new();
    let mut missing: BTreeMap<String, MissingEndpoint> = BTreeMap::new();
    let mut used_pairs: BTreeSet<(String, String)> = BTreeSet::new();
    let mut used_symbols: BTreeSet<String> = BTreeSet::new();
    for r in references {
        let target = r
            .defined_in
            .as_deref()
            .zip(r.defined_at)
            .and_then(|(file, line)| at(file, line))
            .or_else(|| f.entity(&r.path));
        let Some(target) = target else {
            counts.unmatched += 1;
            continue;
        };
        counts.matched += 1;
        let caller = at(&r.file, r.line);
        let test = r.file.contains("/tests/")
            || caller.is_some_and(|c| c.path.contains("::tests::") || c.is(class::TEST));
        if test {
            counts.tests += 1;
            continue;
        }
        let a = caller
            .and_then(|c| m.entity_owner.get(&c.path).map(String::as_str))
            .or_else(|| file_owner.get(r.file.as_str()).copied());
        let b = m.entity_owner.get(&target.path).map(String::as_str);
        let (Some(a), Some(b)) = (a, b) else {
            counts.unmatched += 1;
            continue;
        };
        if a == b || contains(a, b) || contains(b, a) {
            counts.internal += 1;
            continue;
        }
        counts.crossing += 1;
        let pair = (a.to_owned(), b.to_owned());
        used_pairs.insert(pair.clone());
        used_symbols.insert(target.path.clone());
        let declared = joined.get(&pair);
        if declared.is_none() {
            let u = undeclared
                .entry(pair.clone())
                .or_insert_with(|| UndeclaredStitch {
                    consumer: pair.0.clone(),
                    provider: pair.1.clone(),
                    references: 0,
                    sample: vec![],
                });
            u.references += 1;
            if u.sample.len() < UNRESOLVED_SITES {
                u.sample.push((r.file.clone(), r.line, target.path.clone()));
            }
        }
        if !endpoints.contains_key(target.path.as_str()) {
            let e = missing
                .entry(target.path.clone())
                .or_insert_with(|| MissingEndpoint {
                    symbol: target.path.clone(),
                    provider: b.to_owned(),
                    consumers: vec![],
                    references: 0,
                    stitches: vec![],
                });
            e.references += 1;
            if !e.consumers.iter().any(|c| c == a) {
                e.consumers.push(a.to_owned());
            }
            for s in declared.into_iter().flatten() {
                if !e.stitches.contains(s) {
                    e.stitches.push(s.clone());
                }
            }
        }
    }
    // What the syntax tier saw counts as use too.
    for c in &m.calls {
        used_pairs.insert((c.consumer.clone(), c.provider.clone()));
        used_symbols.insert(c.to.clone());
    }
    let declared_stitches = stitches.len();
    let used_stitches = stitches
        .iter()
        .filter(|(_, s)| {
            used_pairs.contains(&(s[0].clone(), s[1].clone()))
                || used_pairs.contains(&(s[1].clone(), s[0].clone()))
        })
        .count();
    let unused_stitches: Vec<(String, Vec<String>)> = stitches
        .into_iter()
        .filter(|(_, s)| {
            !used_pairs.contains(&(s[0].clone(), s[1].clone()))
                && !used_pairs.contains(&(s[1].clone(), s[0].clone()))
        })
        .take(max)
        .collect();
    let unused: Vec<(String, String)> = endpoints
        .iter()
        .filter(|(item, _)| !used_symbols.contains(*item))
        .map(|(_, (e, s))| ((*e).to_owned(), (*s).to_owned()))
        .collect();
    let mut undeclared: Vec<UndeclaredStitch> = undeclared.into_values().collect();
    undeclared.sort_by_key(|u| std::cmp::Reverse(u.references));
    undeclared.truncate(max);
    let mut missing: Vec<MissingEndpoint> = missing.into_values().collect();
    missing.sort_by_key(|e| std::cmp::Reverse(e.references));
    let missing_total = missing.len();
    missing.truncate(max);
    DerivedReport {
        counts,
        stitches: DerivedStitches {
            declared: declared_stitches,
            used: used_stitches,
            undeclared,
            unused: unused_stitches,
        },
        endpoints: DerivedEndpoints {
            declared: endpoints.len(),
            used: endpoints.len() - unused.len(),
            unused_total: unused.len(),
            unused: unused.into_iter().take(max).collect(),
            missing,
            missing_total,
        },
    }
}

/// The identity of a `stitch.endpoint-missing` finding: a call (its strongest kind) from a
/// function one System owns to another System's item that a Stitch between them covers but none
/// of its Endpoints names. No file or line: moving code keeps it; a new caller of the same item
/// is a new finding.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EndpointFinding {
    pub consumer: String,
    pub caller: String,
    pub provider: String,
    pub target: String,
    pub kind: String,
}

/// Today's accepted `stitch.endpoint-missing` findings, beside the ACF
/// (`<name>.endpoint-baseline.json`). It may only shrink: a finding not in it is a violation,
/// and an entry no longer found must be removed (`baseline.stale`), so fixing one finding never
/// buys room for another.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EndpointBaseline {
    pub version: u32,
    pub findings: Vec<EndpointFinding>,
}

/// The baseline file beside `acf_path`.
pub fn baseline_path(acf_path: &Path) -> std::path::PathBuf {
    pw_store::siblings::baseline(acf_path)
}

/// Whether a reference must go through an Endpoint (`stitch.endpoint-missing`): a call; a
/// function or method used as a value (`path` to a `fn` / `method`, called later, so a function
/// pointer cannot escape the rule); another System's macro (E1 facades do not re-export macros,
/// so an isolated build fails on it). Type, constant and static references are reported, not
/// enforced: facades re-export public types.
pub fn needs_endpoint(c: &CallCrossing) -> bool {
    match c.kind.as_str() {
        "call" | "macro" => true,
        "path" => c.target_callable,
        _ => false,
    }
}

/// Every `stitch.endpoint-missing` finding, sorted.
pub fn endpoint_findings(m: &Membership) -> Vec<EndpointFinding> {
    let mut out: Vec<EndpointFinding> = m
        .calls
        .iter()
        .filter(|c| needs_endpoint(c) && !c.declared_by.is_empty() && c.endpoint.is_none())
        .map(|c| EndpointFinding {
            consumer: c.consumer.clone(),
            caller: c.from.clone(),
            provider: c.provider.clone(),
            target: c.to.clone(),
            kind: c.kind.clone(),
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The current findings as a baseline, to write beside the ACF.
pub fn current_baseline(m: &Membership) -> EndpointBaseline {
    EndpointBaseline {
        version: 1,
        findings: endpoint_findings(m),
    }
}

/// Why the baseline cannot be compared, or `None` when it can: without a pack's facts there are
/// no calls to compare (the syntax tier finds none), and a pack problem or an inventory-wide
/// limit means it may have seen less. A comparison then would turn "the mapper saw less" into
/// stale entries.
pub fn baseline_blocked(m: &Membership) -> Option<&'static str> {
    if m.pack.is_none() {
        return Some("no language pack facts: calls are not known, so the baseline is not checked");
    }
    if m.pack_limit_counts.1 > 0 {
        return Some("the language pack reported problems: entries it no longer finds are not reported stale");
    }
    if m.pack_limits
        .iter()
        .any(|l| l.scope == LimitScope::Inventory)
    {
        return Some("the language pack has inventory-wide limits: entries it no longer finds are not reported stale");
    }
    None
}

/// Systems a scoped pack limit touches (through the file's or crate's owner).
fn limited_systems(m: &Membership) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for l in &m.pack_limits {
        match &l.scope {
            LimitScope::File(f) => {
                if let Some((owner, _)) = m.files.iter().find(|(_, fs)| fs.contains(f)) {
                    out.insert(owner.clone());
                }
            }
            LimitScope::Crate(c) => {
                if let Some(k) = m.crates.iter().find(|k| &k.name == c) {
                    out.insert(k.owner.clone());
                }
            }
            LimitScope::Inventory => {}
        }
    }
    out
}

/// The baseline compared with what was found.
#[derive(Debug, Clone, Default, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BaselineReport {
    #[serde(skip)]
    pub diagnostics: Vec<Diagnostic>,
    /// Whether a baseline file exists beside the ACF.
    pub present: bool,
    /// Why it was not compared (no pack facts), if so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<&'static str>,
    /// Entries no longer found but not reported stale, because the pack may have seen less.
    pub stale_suppressed: usize,
    /// Why staleness was suppressed, if it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppressed_because: Option<&'static str>,
}

/// `stitch.endpoint-missing` for calls not in the ACF's baseline, `baseline.stale` for entries no
/// longer found, `baseline.invalid` for an unreadable baseline. With no baseline file every
/// finding is a violation (the first one says how to record a baseline). Not compared at all
/// without a pack's facts; staleness is suppressed while the pack reports problems or
/// inventory-wide limits, and for entries whose consumer or provider a scoped limit touches.
pub fn baseline_report(m: &Membership, acf_path: &Path) -> BaselineReport {
    let path = baseline_path(acf_path);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut report = BaselineReport::default();
    let text = std::fs::read_to_string(&path).ok();
    report.present = text.is_some();
    if m.pack.is_none() {
        report.skipped = baseline_blocked(m);
        return report;
    }
    let baseline: EndpointBaseline = match text.as_deref().map(serde_json::from_str) {
        Some(Ok(b)) => b,
        Some(Err(e)) => {
            report.diagnostics.push(Diagnostic {
                rule: "baseline.invalid",
                subject: name,
                message: format!("{e}"),
            });
            return report;
        }
        None => EndpointBaseline::default(),
    };
    let known: BTreeSet<&EndpointFinding> = baseline.findings.iter().collect();
    let found = endpoint_findings(m);
    let current: BTreeSet<&EndpointFinding> = found.iter().collect();
    for (i, f) in found.iter().filter(|f| !known.contains(f)).enumerate() {
        let hint = if i == 0 && !report.present {
            format!(" (no `{name}` yet: `patchwork check --write-baseline` records today's findings so only new ones fail)")
        } else {
            String::new()
        };
        report.diagnostics.push(Diagnostic {
            rule: "stitch.endpoint-missing",
            subject: f.consumer.clone(),
            message: format!(
                "`{}` {} `{}` ({}), which no Endpoint of the Stitch joining {} to {} names: add an Endpoint for it, or go through one that exists{hint}",
                f.caller,
                match f.kind.as_str() {
                    "path" => "uses as a value",
                    "macro" => "uses the macro",
                    _ => "calls",
                },
                f.target,
                f.provider,
                f.consumer,
                f.provider
            ),
        });
    }
    let blocked = baseline_blocked(m);
    let limited = limited_systems(m);
    for f in baseline.findings.iter().filter(|f| !current.contains(f)) {
        if blocked.is_some() || limited.contains(&f.consumer) || limited.contains(&f.provider) {
            report.stale_suppressed += 1;
            report.suppressed_because =
                Some(blocked.unwrap_or(
                    "a pack limit touches the entry's Systems: it may not have been seen",
                ));
            continue;
        }
        report.diagnostics.push(Diagnostic {
            rule: "baseline.stale",
            subject: name.clone(),
            message: format!(
                "`{}` → `{}` is no longer found; remove it from the baseline (it may only shrink)",
                f.caller, f.target
            ),
        });
    }
    report
}

/// The report's notes for a person, as warnings (never violations): that the baseline was not
/// compared, or that entries were not reported stale because the pack may have seen less.
pub fn baseline_notes(r: &BaselineReport, file: &str) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    if let Some(why) = r.skipped {
        out.push(Diagnostic {
            rule: "baseline.skipped",
            subject: file.to_owned(),
            message: why.to_owned(),
        });
    }
    if r.stale_suppressed > 0 {
        out.push(Diagnostic {
            rule: "baseline.suppressed",
            subject: file.to_owned(),
            message: format!(
                "{} entr{} not reported stale: {}",
                r.stale_suppressed,
                if r.stale_suppressed == 1 { "y" } else { "ies" },
                r.suppressed_because
                    .unwrap_or("the pack may have seen less")
            ),
        });
    }
    out
}

/// The diagnostics of [`baseline_report`].
pub fn baseline_diagnostics(m: &Membership, acf_path: &Path) -> Vec<Diagnostic> {
    baseline_report(m, acf_path).diagnostics
}

/// The baseline `--write-baseline` would write, with what it adds and removes. Refused without a
/// pack's facts or while the pack reports problems or inventory-wide limits (it would drop
/// entries the pack merely failed to see), and refused when it would add findings unless
/// `allow_new` (the baseline only shrinks; adding is a deliberate, reviewed act).
pub fn baseline_write(
    m: &Membership,
    acf_path: &Path,
    allow_new: bool,
) -> Result<(EndpointBaseline, Vec<EndpointFinding>, Vec<EndpointFinding>), String> {
    if let Some(why) = baseline_blocked(m) {
        return Err(format!("not writing the baseline: {why}"));
    }
    let existing: Option<EndpointBaseline> = std::fs::read_to_string(baseline_path(acf_path))
        .ok()
        .map(|t| serde_json::from_str(&t))
        .transpose()
        .map_err(|e| format!("the existing baseline is invalid: {e}"))?;
    let mut next = current_baseline(m);
    let old: BTreeSet<&EndpointFinding> = existing
        .as_ref()
        .map(|b| b.findings.iter().collect())
        .unwrap_or_default();
    // Entries the pack may not have seen (a scoped limit touches their Systems) are carried
    // forward, as reading suppresses them: a syntax error in one crate never shrinks the
    // baseline for calls it merely hid.
    let limited = limited_systems(m);
    let carried: Vec<EndpointFinding> = old
        .iter()
        .filter(|f| !next.findings.contains(f))
        .filter(|f| limited.contains(&f.consumer) || limited.contains(&f.provider))
        .map(|f| (*f).clone())
        .collect();
    next.findings.extend(carried);
    next.findings.sort();
    let new: BTreeSet<&EndpointFinding> = next.findings.iter().collect();
    let added: Vec<EndpointFinding> = new.difference(&old).map(|f| (*f).clone()).collect();
    let removed: Vec<EndpointFinding> = old.difference(&new).map(|f| (*f).clone()).collect();
    if existing.is_some() && !added.is_empty() && !allow_new {
        let first: Vec<String> = added
            .iter()
            .take(10)
            .map(|f| format!("{} → {}", f.caller, f.target))
            .collect();
        return Err(format!(
            "the baseline would grow by {} finding(s) ({}{}); fix them, or pass --allow-new to accept them",
            added.len(),
            first.join(", "),
            if added.len() > 10 { ", …" } else { "" }
        ));
    }
    Ok((next, added, removed))
}

/// Why no Stitch covers crossing `c`: none at all, or one at another level or direction.
pub fn no_stitch_reason(c: &CallCrossing) -> String {
    if c.near.is_empty() {
        return "no Stitch is declared between them".to_owned();
    }
    let near: Vec<String> = c
        .near
        .iter()
        .map(|(s, why)| format!("`{s}` ({why})"))
        .collect();
    format!(
        "no Stitch declares this direction between these two Systems; nearby: {}",
        near.join(", ")
    )
}

/// Violations for `patchwork check`.
pub fn diagnostics(m: &Membership) -> Vec<Diagnostic> {
    let d = |rule: &'static str, subject: &str, message: String| Diagnostic {
        rule,
        subject: subject.to_owned(),
        message,
    };
    let mut out = Vec::new();
    for (system, sel) in &m.unbound {
        let lost = m
            .lost
            .iter()
            .find(|l| l.key == format!("selector:{system}:{sel}"));
        out.push(d(
            "system.selector-bound",
            system,
            match lost {
                Some(l) if !l.candidates.is_empty() => format!(
                    "`{sel}` binds to no item; it was `{}` ({}:{}) — {}: {}",
                    l.previous.path,
                    l.previous.file,
                    l.previous.line,
                    l.verdict,
                    l.candidates.join(", ")
                ),
                _ => format!("`{sel}` binds to no item"),
            },
        ));
    }
    for c in m.calls.iter().filter(|c| c.declared_by.is_empty()) {
        out.push(d(
            "stitch.crossing-declared",
            &c.consumer,
            format!(
                "`{}` ({}) {}s `{}` ({}) at {}:{} but {}",
                c.from,
                c.consumer,
                c.kind,
                c.to,
                c.provider,
                c.file,
                c.line,
                no_stitch_reason(c)
            ),
        ));
    }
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
    let mut undeclared: BTreeMap<(&str, &str), Vec<&str>> = BTreeMap::new();
    for e in m.externals.iter().filter(|e| e.declared_by.is_empty()) {
        if let Some(x) = &e.mapped_by {
            undeclared
                .entry((e.consumer.as_str(), x.as_str()))
                .or_default()
                .push(&e.package);
        }
    }
    for ((consumer, external), mut packages) in undeclared {
        packages.dedup();
        out.push(d(
            "external.crossing-declared",
            consumer,
            format!(
                "{consumer} uses {} ({external}) but no Stitch joins {consumer} to {external} through an Endpoint {external} owns",
                packages.join(", ")
            ),
        ));
    }
    // A built System whose code is not in the Work Space (its globs match no file).
    let mut empty: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (system, glob) in &m.empty_globs {
        empty.entry(system).or_default().push(glob);
    }
    for (system, globs) in empty {
        out.push(d(
            "system.code-present",
            system,
            format!(
                "its code is not in the Work Space: {} match{} no file (add the root that holds it, or mark the System `status: \"planned\"`)",
                globs.iter().map(|g| format!("`{g}`")).collect::<Vec<_>>().join(", "),
                if globs.len() == 1 { "es" } else { "" }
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
        let lost = m
            .lost
            .iter()
            .find(|l| l.key == format!("symbol:{}", s.block));
        match &s.status {
            SymbolStatus::Missing if lost.is_some_and(|l| !l.candidates.is_empty()) => {
                let l = lost.unwrap();
                out.push(d(
                    "endpoint.symbol-resolves",
                    &s.block,
                    format!(
                        "`{}` no longer exists; it was at {}:{} — {}: {} (update the Endpoint's symbol to confirm)",
                        s.symbol, l.previous.file, l.previous.line, l.verdict, l.candidates.join(", ")
                    ),
                ));
            }
            SymbolStatus::Missing => out.push(d("endpoint.symbol-resolves", &s.block, format!("`{}` is not defined in its owner's code (mark the Endpoint `status: \"planned\"` if it is not built yet)", s.symbol))),
            SymbolStatus::Elsewhere { file, .. } => out.push(d("endpoint.symbol-resolves", &s.block, format!("`{}` is defined in `{file}`, outside its owner's code", s.symbol))),
            SymbolStatus::Unclaimed => out.push(d("endpoint.symbol-resolves", &s.block, format!("`{}` names a crate its external owner does not claim in `packages`", s.symbol))),
            _ => {}
        }
    }
    for (orphan, under) in &m.orphans {
        out.push(d(
            "island.owner-missing",
            orphan,
            format!("`{orphan}` is placed under `{under}` but nothing owns it: give it an owner (placement alone never brings it into an island)"),
        ));
    }
    for x in m.dangling.iter().filter(|x| x.status == "broken") {
        out.push(d(
            "code.dangling",
            x.system.as_deref().unwrap_or("inventory"),
            format!(
                "`{}` refers to `{}` ({}:{}), which no longer exists in {} (indexed completely)",
                x.caller,
                x.target,
                x.file,
                x.line,
                x.target_system.as_deref().unwrap_or("its crate")
            ),
        ));
    }
    for u in m.endpoint_use.iter().filter(|u| u.status == "uncalled") {
        out.push(d(
            "endpoint.symbol-called",
            &u.stitch,
            format!("`{}` ({}) is never used by code {} owns (fix the symbol, drop it from this Stitch, or mark the Stitch `status: \"planned\"`)", u.symbol, u.block, u.consumer),
        ));
    }
    for c in m.crossings.iter().filter(|c| c.declared_by.is_empty()) {
        out.push(d(
            "stitch.crossing-declared",
            &c.consumer,
            format!(
                "crate `{}` ({}) depends on `{}` ({}) but no Stitch joins them through an Endpoint {} owns",
                c.from_crate, c.consumer, c.to_crate, c.provider, c.provider
            ),
        ));
    }
    out
}

/// One thing a code change touched, in ACF terms (live activity,
/// `docs/design/live-activity.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Touch {
    /// The System or Stitch touched; empty for unowned code.
    pub block: String,
    /// `item` (an owned item changed), `call` (a call from the System changed), `boundary` (an
    /// Endpoint a Stitch references changed shape, was moved or removed), `stitch` (a call
    /// through a Stitch was added, removed or sits in a changed function), `text` (no item
    /// changed) or `unowned` (code no System owns).
    pub kind: String,
    /// `added`, `removed`, `body`, `signature`, `moved`, `call added`, `call removed`, `text`.
    pub change: String,
    /// The item path, the call `from → to`, or the file.
    pub what: String,
    pub file: String,
    pub line: u32,
}

/// What `changes` (in the changed `files`) touched under membership `m`: owning Systems, the
/// Stitches whose symbol or calls changed, and code no System owns.
pub fn attribute(
    acf: &PwDocument,
    reg: &Registry,
    m: &Membership,
    changes: &pw_index::Changes,
) -> Vec<Touch> {
    let file_owner: BTreeMap<&str, &str> = m
        .files
        .iter()
        .flat_map(|(o, fs)| fs.iter().map(move |f| (f.as_str(), o.as_str())))
        .collect();
    let owner = |path: &str, file: &str| -> Option<String> {
        m.entity_owner
            .get(path)
            .cloned()
            .or_else(|| file_owner.get(file).map(|o| (*o).to_owned()))
    };
    // Endpoint symbols by the item they bind to.
    let symbol_of: BTreeMap<&str, Vec<&str>> = m.bindings.iter().fold(
        BTreeMap::new(),
        |mut acc: BTreeMap<&str, Vec<&str>>, (k, b)| {
            if let Some(endpoint) = k.strip_prefix("symbol:") {
                acc.entry(b.path.as_str()).or_default().push(endpoint);
            }
            acc
        },
    );
    let declared = crossings(acf, reg);
    // The Stitches referencing an Endpoint.
    let stitches_of = |e: &str| -> Vec<String> {
        let mut out: Vec<String> = declared
            .iter()
            .filter(|(_, _, _, via)| via.iter().any(|v| v == e))
            .map(|(id, _, _, _)| id.clone())
            .collect();
        out.dedup();
        out
    };
    let external_crates: BTreeMap<&str, BTreeSet<String>> = acf
        .blocks()
        .filter(|b| m.external_systems.contains(b.id))
        .map(|b| {
            (
                b.id,
                reg.role_strings(b, pw_core::registry::FieldRole::Packages)
                    .iter()
                    .filter_map(|p| crate_path(p))
                    .collect(),
            )
        })
        .collect();
    let mut out: Vec<Touch> = Vec::new();
    let mut push = |t: Touch| {
        if !out.contains(&t) {
            out.push(t);
        }
    };
    for i in &changes.items {
        let what = match &i.from {
            Some(f) => format!("{f} → {}", i.path),
            None => i.path.clone(),
        };
        match owner(&i.path, &i.file) {
            Some(o) => push(Touch {
                block: o,
                kind: "item".into(),
                change: i.change.clone(),
                what: what.clone(),
                file: i.file.clone(),
                line: i.line,
            }),
            None => push(Touch {
                block: String::new(),
                kind: "unowned".into(),
                change: i.change.clone(),
                what: what.clone(),
                file: i.file.clone(),
                line: i.line,
            }),
        }
        let old = i.from.as_deref().unwrap_or(&i.path);
        for s in symbol_of
            .get(old)
            .into_iter()
            .flatten()
            .flat_map(|e| stitches_of(e))
        {
            let boundary = matches!(i.change.as_str(), "signature" | "moved" | "removed");
            push(Touch {
                block: s,
                kind: if boundary { "boundary" } else { "stitch" }.into(),
                change: i.change.clone(),
                what: what.clone(),
                file: i.file.clone(),
                line: i.line,
            });
        }
    }
    for c in &changes.calls {
        let Some(caller) = owner(&c.from, &c.file) else {
            continue;
        };
        let change = if c.added {
            "call added"
        } else {
            "call removed"
        };
        let what = format!("{} → {}", c.from, c.to);
        push(Touch {
            block: caller.clone(),
            kind: "call".into(),
            change: change.into(),
            what: what.clone(),
            file: c.file.clone(),
            line: c.line,
        });
        let head = c.to.split("::").next().unwrap_or(&c.to);
        for (id, provider, consumer, via) in &declared {
            if !island(acf, reg, &[consumer.as_str()]).contains(&caller) {
                continue;
            }
            let named = symbol_of
                .get(c.to.as_str())
                .is_some_and(|es| es.iter().any(|e| via.iter().any(|v| v == e)));
            let external = external_crates
                .get(provider.as_str())
                .is_some_and(|cs| cs.contains(head));
            if named || external {
                push(Touch {
                    block: id.clone(),
                    kind: "stitch".into(),
                    change: change.into(),
                    what: what.clone(),
                    file: c.file.clone(),
                    line: c.line,
                });
            }
        }
    }
    for f in &changes.text_only {
        match file_owner.get(f.as_str()) {
            Some(o) => push(Touch {
                block: (*o).to_owned(),
                kind: "text".into(),
                change: "text".into(),
                what: f.clone(),
                file: f.clone(),
                line: 0,
            }),
            None if is_source(f) => push(Touch {
                block: String::new(),
                kind: "unowned".into(),
                change: "text".into(),
                what: f.clone(),
                file: f.clone(),
                line: 0,
            }),
            None => {}
        }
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
    /// References inside the island the pack could not resolve: their destination may lie
    /// outside, so the island cannot be called closed while any remain. Unknowns, never hidden.
    pub unresolved: Vec<Unresolved>,
    /// References from the island's code out to another System's item that no declared Stitch's
    /// Endpoint names (no Stitch, or a Stitch whose Endpoints do not include it): calls, and
    /// type and path references too (methods of re-exported types stay reachable). An
    /// architecture finding; whether an isolated build withholds one depends on the E1 plan and
    /// is said by the run, not here.
    pub undeclared_outbound: Vec<CallCrossing>,
    /// References from code outside the island into it that no declared Stitch's Endpoint names:
    /// callers that removing or changing the island's items would affect (origin impact, merge
    /// review), not something the island's build sees.
    pub outside_callers: Vec<CallCrossing>,
    /// The pack's limits on the island: those scoped to its files or crates, and every
    /// inventory-wide one (which leaves the island's coverage incomplete).
    pub pack_limits: Vec<PackLimit>,
    /// References from the island's code into a Work Space crate that name no item there:
    /// `broken` (evidence the item is gone) or `unknown`.
    pub dangling: Vec<Dangling>,
    /// Resolved references from the island whose target lies in a file no System owns.
    pub unattributed: Vec<Unresolved>,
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
        unresolved: m
            .unresolved
            .iter()
            .filter(|u| u.system.as_deref().is_some_and(|s| inside.contains(s)))
            .cloned()
            .collect(),
        dangling: m
            .dangling
            .iter()
            .filter(|x| x.system.as_deref().is_some_and(|s| inside.contains(s)))
            .cloned()
            .collect(),
        unattributed: m
            .unattributed
            .iter()
            .filter(|u| u.system.as_deref().is_some_and(|s| inside.contains(s)))
            .cloned()
            .collect(),
        undeclared_outbound: m
            .calls
            .iter()
            .filter(|c| {
                c.endpoint.is_none()
                    && inside.contains(c.consumer.as_str())
                    && !inside.contains(c.provider.as_str())
            })
            .cloned()
            .collect(),
        outside_callers: m
            .calls
            .iter()
            .filter(|c| {
                c.endpoint.is_none()
                    && !inside.contains(c.consumer.as_str())
                    && inside.contains(c.provider.as_str())
            })
            .cloned()
            .collect(),
        pack_limits: {
            let files: BTreeSet<&str> = members
                .iter()
                .filter_map(|b| m.files.get(b))
                .flatten()
                .map(String::as_str)
                .collect();
            let crates: BTreeSet<&str> = m
                .crates
                .iter()
                .filter(|c| inside.contains(c.owner.as_str()))
                .map(|c| c.name.as_str())
                .collect();
            m.pack_limits
                .iter()
                .filter(|l| match &l.scope {
                    LimitScope::File(f) => files.contains(f.as_str()),
                    LimitScope::Crate(c) => crates.contains(c.as_str()),
                    LimitScope::Inventory => true,
                })
                .cloned()
                .collect()
        },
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
    /// Facts from the stub pack, which answers with what each test's fixture spells out.
    fn pack_facts(root: &Path, files: &[String]) -> Result<pw_index::Facts, String> {
        pw_index::pack::in_process(pw_pack_stub::handle);
        pw_index::pack_facts(root, files)
    }

    fn workspace_facts(parts: &[pw_index::RootFiles]) -> Result<pw_index::Facts, String> {
        pw_index::pack::in_process(pw_pack_stub::handle);
        pw_index::workspace_facts(parts)
    }

    use super::*;

    /// PatchWork's fixture plugins (`tests/fixtures/plugins`): test data, never the default plugins.
    fn fixture_plugins() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/plugins")
    }

    fn patchwork() -> (pw_core::document::Document, Registry, Vec<SourceFile>) {
        use pw_store::workspace::Workspace;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let loaded = pw_plugins::load(&pw_store::workspace::plugin_dirs_near(&root));
        let bytes =
            std::fs::read(pw_store::workspace::Workspace::discover(&root).acf.unwrap()).unwrap();
        let ws = Workspace::discover(&root);
        // The Work Space ACF describes both repositories (ADR 0018 amendment 2).
        let (files, truncated, _) = pw_store::search::code_files_for(
            &ws,
            &pw_store::workspace::Workspace::discover(&root).acf.unwrap(),
            &[],
            100_000,
        );
        assert!(!truncated);
        let files = files
            .into_iter()
            .map(|f| SourceFile {
                rel: f.rel,
                abs: f.abs,
            })
            .collect();
        (
            pw_core::encoding::read_document(&bytes, &loaded.registry).unwrap(),
            loaded.registry,
            files,
        )
    }

    /// `a`'s default source: calls into `b`, and a method call the pack left unresolved.
    const A_SRC: &str = "fn run call:b::write call:b::secret call:a::helper\nfn helper\nfn drive type:b::S ?method:s.go\n";

    /// Two units: `a` calls `b`, and the ACF maps them to `sys.a` / `sys.b`.
    struct Fixture {
        dir: std::path::PathBuf,
    }

    impl Fixture {
        fn new(name: &str, b_src: &str) -> Fixture {
            Fixture::with_a(name, A_SRC, b_src)
        }

        /// Like `new`, with `a`'s source given too.
        fn with_a(name: &str, a_src: &str, b_src: &str) -> Fixture {
            let dir = std::env::temp_dir()
                .join(format!("pw-isolate-items-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let w = |rel: &str, body: &str| {
                let p = dir.join(rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, body).unwrap();
            };
            w("stub.unit", "");
            w("crates/a/stub.unit", "package a\ndep b\n");
            w("crates/a/src/lib.stub", a_src);
            w("crates/b/stub.unit", "package b\n");
            w("crates/b/src/lib.stub", b_src);
            Fixture {
                dir: dir.canonicalize().unwrap(),
            }
        }

        fn acf(helper_selector: Option<&str>) -> pw_core::acf::ConceptFile {
            let mut b_paths = vec![serde_json::json!("crates/b/**")];
            if let Some(s) = helper_selector {
                b_paths.push(serde_json::json!(s));
            }
            serde_json::from_value(serde_json::json!({ "schemaVersion": 1, "roots": ["sys.root"], "blocks": [
                { "id": "sys.root", "type": "fx.system", "name": "Root", "fields": { "kind": "abstract", "paths": ["stub.unit"] }, "links": { "subsystems": ["sys.a", "sys.b"], "stitches": ["stitch.a.b"] } },
                { "id": "sys.a", "type": "fx.system", "name": "A", "fields": { "kind": "crate", "paths": ["crates/a/**"] }, "links": { "owner": ["sys.root"] } },
                { "id": "sys.b", "type": "fx.system", "name": "B", "fields": { "kind": "crate", "paths": b_paths }, "links": { "owner": ["sys.root"], "endpoints": ["ep.b.write"] } },
                { "id": "ep.b.write", "type": "fx.endpoint", "name": "Write", "fields": { "symbol": "b::write" } },
                { "id": "stitch.a.b", "type": "fx.stitch", "name": "A ↔ B", "links": { "systems": ["sys.a", "sys.b"], "endpoints": ["ep.b.write"] } }
            ] })).unwrap()
        }

        /// Add Endpoint `id` (`symbol`) to B and to the Stitch between A and B.
        fn add_endpoint(acf: &mut pw_core::acf::ConceptFile, id: &str, symbol: &str) {
            acf.blocks.push(
                serde_json::from_value(serde_json::json!({ "id": id, "type": "fx.endpoint", "name": id, "fields": { "symbol": symbol } })).unwrap(),
            );
            for (owner, label) in [("sys.b", "endpoints"), ("stitch.a.b", "endpoints")] {
                acf.blocks
                    .iter_mut()
                    .find(|b| b.id == owner)
                    .unwrap()
                    .links
                    .get_mut(label)
                    .unwrap()
                    .push(id.into());
            }
        }

        fn files(&self) -> Vec<SourceFile> {
            [
                "stub.unit",
                "crates/a/stub.unit",
                "crates/a/src/lib.stub",
                "crates/b/stub.unit",
                "crates/b/src/lib.stub",
            ]
            .iter()
            .map(|r| SourceFile {
                rel: (*r).into(),
                abs: self.dir.join(r),
            })
            .collect()
        }

        fn membership(
            &self,
            acf: &pw_core::acf::ConceptFile,
            previous: &BTreeMap<String, Binding>,
        ) -> Membership {
            let reg = pw_plugins::load(&[fixture_plugins()]).registry;
            let acf = &acf.document(&reg).unwrap();
            let rels: Vec<String> = self.files().into_iter().map(|f| f.rel).collect();
            let facts = pack_facts(&self.dir, &rels).unwrap();
            membership(acf, &reg, &self.files(), false, Some(&facts), previous)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn the_stub_pack_is_a_plugin_as_a_language_plugin_is() {
        let fixtures =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        let loaded = pw_plugins::load(&[fixtures]);
        let p = loaded
            .plugins
            .iter()
            .find(|p| p.manifest.id == "pack-stub")
            .unwrap_or_else(|| panic!("{:#?}", loaded.diagnostics));
        assert_eq!(p.language_packs[0].languages, ["stub"]);
        assert_eq!(p.packs.len(), 1);
    }

    #[test]
    fn derived_calls_show_what_the_acf_leaves_out() {
        let fx = Fixture::new(
            "derived",
            "fn write body=x+1\nfn secret\nstruct S\nmethod S::go\n",
        );
        let acf = Fixture::acf(None);
        let reg = pw_plugins::load(&[fixture_plugins()]).registry;
        let rels: Vec<String> = fx.files().into_iter().map(|f| f.rel).collect();
        let facts = pack_facts(&fx.dir, &rels).unwrap();
        let m = fx.membership(&acf, &BTreeMap::new());
        let call = |path: &str| DerivedReference {
            file: "crates/a/src/lib.stub".into(),
            line: 1,
            path: path.into(),
            defined_in: None,
            defined_at: None,
        };
        let refs = [call("b::S::go"), call("b::write"), call("std::mem::swap")];
        let r = derived_report(&m, &facts, &acf.document(&reg).unwrap(), &reg, &refs, 10);
        assert_eq!((r.counts.crossing, r.counts.unmatched), (2, 1), "{r:#?}");
        assert_eq!(r.endpoints.missing_total, 1, "{r:#?}");
        let e = &r.endpoints.missing[0];
        assert_eq!(e.symbol, "b::S::go");
        assert_eq!(e.stitches, ["stitch.a.b"]);
        assert!(r.stitches.undeclared.is_empty(), "{r:#?}");
        assert_eq!(r.endpoints.unused_total, 0, "{r:#?}");
    }

    #[test]
    fn items_resolve_exactly_and_calls_cross_declared_stitches() {
        let fx = Fixture::new("calls", "fn write body=x+1\nfn secret\n");
        let m = fx.membership(&Fixture::acf(None), &BTreeMap::new());
        assert!(m.pack.as_deref().is_some_and(|p| p.starts_with("stub ")));
        assert_eq!(
            m.crates
                .iter()
                .map(|c| (c.name.as_str(), c.owner.as_str()))
                .collect::<Vec<_>>(),
            [("a", "sys.a"), ("b", "sys.b")]
        );
        let s = &m.symbols[0];
        assert!(
            matches!(&s.status, SymbolStatus::Resolved { file, line: 1 } if file == "crates/b/src/lib.stub"),
            "{s:?}"
        );
        let call = |to: &str| m.calls.iter().find(|c| c.to == to).unwrap();
        assert_eq!(
            call("b::write").endpoint.as_deref(),
            Some("ep.b.write"),
            "the call reaches the Stitch's Endpoint"
        );
        let secret = call("b::secret");
        assert!(
            secret.endpoint.is_none() && secret.declared_by == ["stitch.a.b"],
            "covered by the Stitch, not one of its Endpoints"
        );
        // `a`'s `drive` names a type this `b` does not define: the one violation is that
        // broken reference, found because `b` was indexed completely.
        let rules: Vec<_> = diagnostics(&m).into_iter().map(|d| d.rule).collect();
        assert_eq!(rules, ["code.dangling"], "{:#?}", diagnostics(&m));
        // The Stitch exists but names no Endpoint for `b::secret`: listed, not "declared".
        let missing = endpoint_missing(&m);
        assert_eq!(missing.len(), 1, "{missing:#?}");
        assert_eq!(
            (missing[0].consumer.as_str(), missing[0].provider.as_str()),
            ("sys.a", "sys.b")
        );
        assert_eq!(missing[0].stitches, ["stitch.a.b"]);
        assert!(missing[0].items.iter().any(|(i, _, _)| i == "b::secret"));
        assert!(!missing[0].items.iter().any(|(i, _, _)| i == "b::write"));
        // On A's island, the outbound call outside the Stitch's Endpoints is listed; on B's
        // island the same call is an outside caller, a different finding.
        let code = island_code(&m, &["sys.a".to_owned()]);
        let out: Vec<&str> = code
            .undeclared_outbound
            .iter()
            .map(|c| c.to.as_str())
            .collect();
        assert_eq!(
            out,
            ["b::secret"],
            "only the call outside the Stitch's Endpoints"
        );
        assert!(code.outside_callers.is_empty());
        let b = island_code(&m, &["sys.b".to_owned()]);
        assert!(b.undeclared_outbound.is_empty());
        let callers: Vec<&str> = b.outside_callers.iter().map(|c| c.from.as_str()).collect();
        assert_eq!(callers, ["a::run"]);
        let both = island_code(&m, &["sys.a".to_owned(), "sys.b".to_owned()]);
        assert!(
            both.undeclared_outbound.is_empty() && both.outside_callers.is_empty(),
            "inside the island, not on its boundary"
        );
    }

    #[test]
    fn a_dependency_on_another_repository_needs_a_stitch_in_the_workspace() {
        let reg = pw_plugins::load(&[fixture_plugins()]).registry;
        let crate_of = |name: &str, owner: &str| Crate {
            name: name.into(),
            dir: name.into(),
            owner: owner.into(),
        };
        let host = Membership {
            crates: vec![crate_of("pw-host", "sys.host")],
            ..Default::default()
        };
        let mut plug = Membership {
            crates: vec![crate_of("my-plugin", "sys.plug")],
            externals: ["cargo:pw-host", "cargo:serde_json"]
                .iter()
                .map(|p| ExternalCrossing {
                    consumer: "sys.plug".into(),
                    from_crate: "my-plugin".into(),
                    package: (*p).into(),
                    tier: "manifest",
                    mapped_by: None,
                    declared_by: vec![],
                })
                .collect(),
            ..Default::default()
        };
        // The crate another repository provides stops being an external.
        let provided: BTreeSet<String> = ["pw-host".to_owned()].into();
        let taken = take_workspace_crates(&mut plug, &provided);
        assert_eq!(taken.len(), 1);
        assert_eq!(plug.externals.len(), 1);
        assert_eq!(plug.externals[0].package, "cargo:serde_json");

        let workspace = |stitches: &str| -> pw_core::acf::ConceptFile {
            serde_json::from_str(&format!(
                r#"{{"schemaVersion":1,"blocks":[
                {{"id":"plug/sys.top","type":"fx.system","links":{{"subsystems":["plug/sys.plug"]}}}},
                {{"id":"plug/sys.plug","type":"fx.system","links":{{"owner":["plug/sys.top"]}}}},
                {{"id":"host/sys.host","type":"fx.system"}}{stitches}]}}"#
            ))
            .unwrap()
        };
        let repos = [
            ("host".to_owned(), &host, vec![]),
            ("plug".to_owned(), &plug, taken),
        ];
        let undeclared = repo_crossings(&repos, &workspace("").document(&reg).unwrap(), &reg);
        assert_eq!(undeclared.len(), 1);
        assert_eq!(
            (
                undeclared[0].caller.as_str(),
                undeclared[0].provider.as_str()
            ),
            ("plug/sys.plug", "host/sys.host")
        );
        let d = repo_crossing_diagnostics(&undeclared);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].rule, "workspace.crossing-declared");
        // A Stitch joining a System that owns the caller declares it.
        let declared = repo_crossings(&repos, &workspace(r#",{"id":"st","type":"fx.stitch","links":{"systems":["plug/sys.top","host/sys.host"]}}"#).document(&reg).unwrap(), &reg);
        assert_eq!(declared[0].declared_by, ["st"]);
        assert!(repo_crossing_diagnostics(&declared).is_empty());
    }

    #[test]
    fn changes_are_attributed_to_their_systems_and_stitches() {
        let fx = Fixture::new("activity", "fn write body=x+1\nfn secret\n");
        let acf = Fixture::acf(None);
        let reg = pw_plugins::load(&[fixture_plugins()]).registry;
        let rels: Vec<String> = fx.files().into_iter().map(|f| f.rel).collect();
        let before = pack_facts(&fx.dir, &rels).unwrap();
        // b changes the Stitch's body; a stops calling it.
        std::fs::write(
            fx.dir.join("crates/b/src/lib.stub"),
            "fn write body=x*3\nfn secret\n",
        )
        .unwrap();
        std::fs::write(
            fx.dir.join("crates/a/src/lib.stub"),
            "fn run call:b::secret call:a::helper\nfn helper\nfn drive type:b::S ?method:s.go\n",
        )
        .unwrap();
        let changed = vec![
            "crates/a/src/lib.stub".to_owned(),
            "crates/b/src/lib.stub".to_owned(),
        ];
        let after = pw_index::pack_facts_update(&fx.dir, &rels, &before, &changed).unwrap();
        let mut changes = pw_index::diff(&before, &after, &changed);
        // A file of another language A owns (no language pack: attributed at file level).
        let mut files = fx.files();
        files.push(SourceFile {
            rel: "crates/a/web/app.js".into(),
            abs: fx.dir.join("crates/a/web/app.js"),
        });
        let m = membership(
            &acf.document(&reg).unwrap(),
            &reg,
            &files,
            false,
            Some(&after),
            &BTreeMap::new(),
        );
        changes.text_only.push("tools/new.py".into());
        changes.text_only.push("crates/a/web/app.js".into());
        let t = attribute(&acf.document(&reg).unwrap(), &reg, &m, &changes);
        let has = |block: &str, kind: &str, change: &str| {
            t.iter()
                .any(|x| x.block == block && x.kind == kind && x.change == change)
        };
        assert!(has("sys.b", "item", "body"), "{t:#?}");
        assert!(has("stitch.a.b", "stitch", "body"), "{t:#?}");
        assert!(has("sys.a", "call", "call removed"), "{t:#?}");
        assert!(has("stitch.a.b", "stitch", "call removed"), "{t:#?}");
        assert!(has("", "unowned", "text"), "a new file no System owns");
        assert!(
            has("sys.a", "text", "text"),
            "other languages pulse their System by file"
        );
    }

    #[test]
    fn an_unresolved_call_stays_an_unknown_of_its_callers_system_and_island() {
        let fx = Fixture::new(
            "unresolved",
            "fn write body=x+1\nfn secret\nstruct S\nmethod S::go\n",
        );
        let acf = Fixture::acf(None);
        let m = fx.membership(&acf, &BTreeMap::new());
        // `drive`'s `s.go`: unresolved, so the call's destination is unknown; it is kept at the
        // caller's System, not dropped.
        let a = m
            .unresolved
            .iter()
            .find(|u| u.system.as_deref() == Some("sys.a"))
            .unwrap_or_else(|| panic!("no unknown at sys.a: {:#?}", m.unresolved));
        assert!(a.kinds.get("method").copied().unwrap_or(0) >= 1, "{a:#?}");
        assert!(a.sites.iter().any(|(_, _, t)| t.contains("go")), "{a:#?}");
        assert!(
            !m.calls.iter().any(|c| c.to.ends_with("::go")),
            "an unresolved call is no crossing either"
        );
        // The island holding sys.a carries it; an island without sys.a does not.
        let code = island_code(&m, &["sys.a".to_owned()]);
        assert_eq!(code.unresolved, vec![a.clone()]);
        let b = island_code(&m, &["sys.b".to_owned()]);
        assert!(b
            .unresolved
            .iter()
            .all(|u| u.system.as_deref() == Some("sys.b")));
    }

    #[test]
    fn pack_limits_are_reported_and_reach_the_islands_they_touch() {
        // A limit on a file of `a`: the pack reports it as unsupported.
        let fx = Fixture::with_a(
            "limits",
            "fn run call:b::write\nlimit syntax errors\n",
            "fn write body=x+1\n",
        );
        let m = fx.membership(&Fixture::acf(None), &BTreeMap::new());
        assert!(m.pack_limit_counts.0 >= 1, "{:#?}", m.pack_limits);
        assert!(
            m.pack_limits.iter().any(|l| l.scope
                == LimitScope::File("crates/a/src/lib.stub".into())
                && l.text.contains("syntax")),
            "{:#?}",
            m.pack_limits
        );
        let a = island_code(&m, &["sys.a".to_owned()]);
        assert!(
            a.pack_limits.iter().any(|l| l.text.contains("syntax")),
            "{a:#?}"
        );
        let b = island_code(&m, &["sys.b".to_owned()]);
        assert!(b.pack_limits.is_empty(), "{b:#?}");
    }

    #[test]
    fn calls_outside_a_stitchs_endpoints_are_violations_unless_baselined() {
        let fx = Fixture::new("baseline", "fn write body=x+1\nfn secret\n");
        let m = fx.membership(&Fixture::acf(None), &BTreeMap::new());
        let acf = fx.dir.join("architecture.acf");
        let rules = |d: Vec<Diagnostic>| d.into_iter().map(|d| d.rule).collect::<Vec<_>>();
        // No baseline: the call to `b::secret` is a violation; `b::write` goes through an Endpoint.
        assert_eq!(
            rules(baseline_diagnostics(&m, &acf)),
            ["stitch.endpoint-missing"]
        );
        let found = endpoint_findings(&m);
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].caller.as_str(), found[0].target.as_str()),
            ("a::run", "b::secret")
        );
        // Baselined: no violation.
        let write = |b: &EndpointBaseline| {
            std::fs::write(baseline_path(&acf), serde_json::to_string(b).unwrap()).unwrap()
        };
        write(&current_baseline(&m));
        assert!(baseline_diagnostics(&m, &acf).is_empty());
        // A stale entry must be removed: the baseline only shrinks.
        let mut extra = current_baseline(&m);
        extra.findings.push(EndpointFinding {
            caller: "a::gone".into(),
            ..found[0].clone()
        });
        write(&extra);
        assert_eq!(rules(baseline_diagnostics(&m, &acf)), ["baseline.stale"]);
        // A new caller of the same item is a new finding, not covered by the old entry.
        let mut other = m.clone();
        let mut c = other
            .calls
            .iter()
            .find(|c| c.to == "b::secret")
            .unwrap()
            .clone();
        c.from = "a::helper".into();
        other.calls.push(c);
        write(&current_baseline(&m));
        assert_eq!(
            rules(baseline_diagnostics(&other, &acf)),
            ["stitch.endpoint-missing"]
        );
        // A type reference is reported, never a violation.
        let mut typed = m.clone();
        for c in &mut typed.calls {
            if c.to == "b::secret" {
                c.kind = "type".into();
            }
        }
        std::fs::remove_file(baseline_path(&acf)).unwrap();
        assert!(baseline_diagnostics(&typed, &acf).is_empty());
    }

    #[test]
    fn a_pack_that_saw_less_never_turns_the_baseline_stale() {
        let fx = Fixture::new("seeless", "fn write body=x+1\nfn secret\n");
        let m = fx.membership(&Fixture::acf(None), &BTreeMap::new());
        let acf = fx.dir.join("architecture.acf");
        let path = baseline_path(&acf);
        std::fs::write(&path, serde_json::to_string(&current_baseline(&m)).unwrap()).unwrap();
        assert!(baseline_diagnostics(&m, &acf).is_empty());

        // No pack facts (e.g. `cargo metadata` failed upstream): no calls are known, so the
        // baseline is not compared at all, rather than every entry being stale.
        let syntax = Membership {
            pack: None,
            ..m.clone()
        };
        let r = baseline_report(&syntax, &acf);
        assert!(
            r.diagnostics.is_empty() && r.present && r.skipped.is_some(),
            "{r:#?}"
        );

        // The pack ran but reported a problem (or an inventory-wide limit) and found fewer calls:
        // entries it no longer sees are suppressed, not stale.
        let mut fewer = m.clone();
        fewer.calls.retain(|c| c.to != "b::secret");
        assert_eq!(
            baseline_diagnostics(&fewer, &acf)
                .into_iter()
                .map(|d| d.rule)
                .collect::<Vec<_>>(),
            ["baseline.stale"],
            "with a clean pack, a vanished finding is stale"
        );
        let mut troubled = fewer.clone();
        troubled.pack_limit_counts = (0, 1);
        troubled.pack_limits = vec![PackLimit {
            scope: LimitScope::Inventory,
            problem: true,
            text: "cargo metadata: failed".into(),
        }];
        let r = baseline_report(&troubled, &acf);
        assert!(r.diagnostics.is_empty(), "{r:#?}");
        assert_eq!(r.stale_suppressed, 1);
        // A limit scoped to the consumer's file suppresses that entry only.
        let mut scoped = fewer.clone();
        scoped.pack_limits = vec![PackLimit {
            scope: LimitScope::File("crates/a/src/lib.stub".into()),
            problem: false,
            text: "crates/a/src/lib.stub: syntax errors".into(),
        }];
        let r = baseline_report(&scoped, &acf);
        assert!(
            r.diagnostics.is_empty() && r.stale_suppressed == 1,
            "{r:#?}"
        );

        // Writing: refused without facts or with problems (it would drop what the pack missed),
        // and refused when it would grow unless new findings are allowed explicitly.
        assert!(baseline_write(&syntax, &acf, false).is_err());
        assert!(baseline_write(&troubled, &acf, false).is_err());
        std::fs::write(
            &path,
            serde_json::to_string(&current_baseline(&fewer)).unwrap(),
        )
        .unwrap();
        let grow = baseline_write(&m, &acf, false).unwrap_err();
        assert!(grow.contains("a::run → b::secret"), "{grow}");
        let (b, added, removed) = baseline_write(&m, &acf, true).unwrap();
        assert_eq!((b.findings.len(), added.len(), removed.len()), (1, 1, 0));
        // Under a limit scoped to the consumer's file, the entry the pack did not see is
        // carried forward, not dropped.
        std::fs::write(&path, serde_json::to_string(&current_baseline(&m)).unwrap()).unwrap();
        let (b, _, removed) = baseline_write(&scoped, &acf, false).unwrap();
        assert!(removed.is_empty() && b.findings.len() == 1, "{b:#?}");
        let (_, added, removed) = baseline_write(&fewer, &acf, false).unwrap();
        assert_eq!(
            (added.len(), removed.len()),
            (0, 1),
            "shrinking needs no permission"
        );

        // Without a baseline file the first violation says how to record one.
        std::fs::remove_file(&path).unwrap();
        let d = baseline_diagnostics(&m, &acf);
        assert!(d[0].message.contains("--write-baseline"), "{d:#?}");
    }

    #[test]
    fn the_pack_says_what_each_limit_is_about() {
        // A pack's structured `limits`: a limit names its file, so the host scopes it without
        // reading the text.
        let fx = Fixture::with_a(
            "structured",
            "fn run call:b::write\nlimit syntax errors\n",
            "fn write body=x+1\n",
        );
        let m = fx.membership(&Fixture::acf(None), &BTreeMap::new());
        assert!(
            m.pack_limits
                .iter()
                .any(|l| l.scope == LimitScope::File("crates/a/src/lib.stub".into()) && !l.problem),
            "{:#?}",
            m.pack_limits
        );
    }

    #[test]
    fn a_pack_limit_naming_nothing_known_is_inventory_wide_and_reaches_every_island() {
        let files: BTreeSet<&str> = ["crates/a/src/lib.stub"].into();
        let crates: BTreeSet<&str> = ["a"].into();
        let scope = |t: &str| limit_scope(t, &files, &crates);
        assert_eq!(
            scope("crates/a/src/lib.stub: syntax errors"),
            LimitScope::File("crates/a/src/lib.stub".into())
        );
        assert_eq!(
            scope("J:/w/crates/a/src/lib.stub: unreadable"),
            LimitScope::File("crates/a/src/lib.stub".into())
        );
        assert_eq!(
            scope("a: module walk stopped"),
            LimitScope::Crate("a".into())
        );
        assert_eq!(scope("cargo metadata: failed"), LimitScope::Inventory);
        let m = Membership {
            pack_limits: vec![PackLimit {
                scope: LimitScope::Inventory,
                problem: true,
                text: "cargo metadata: failed".into(),
            }],
            ..Default::default()
        };
        for island in [vec!["sys.a".to_owned()], vec!["sys.b".to_owned()]] {
            assert_eq!(island_code(&m, &island).pack_limits.len(), 1);
        }
    }

    #[test]
    fn a_call_to_a_deleted_function_is_broken_only_where_the_crate_was_indexed_completely() {
        // `b::gone` does not exist; `b` defines no macro and has no pack limits.
        let fx = Fixture::with_a(
            "dangling",
            "fn run call:b::write call:b::gone call:std::mem::drop\n",
            "fn write body=x+1\n",
        );
        let m = fx.membership(&Fixture::acf(None), &BTreeMap::new());
        let gone: Vec<&Dangling> = m
            .dangling
            .iter()
            .filter(|x| x.target == "b::gone")
            .collect();
        assert_eq!(gone.len(), 1, "{:#?}", m.dangling);
        assert_eq!(gone[0].status, "broken");
        assert_eq!(gone[0].system.as_deref(), Some("sys.a"));
        assert_eq!(gone[0].target_system.as_deref(), Some("sys.b"));
        assert!(
            !m.dangling.iter().any(|x| x.target.starts_with("std::")),
            "std is an external, never dangling"
        );
        assert!(diagnostics(&m)
            .iter()
            .any(|d| d.rule == "code.dangling" && d.subject == "sys.a"));
        assert_eq!(island_code(&m, &["sys.a".to_owned()]).dangling.len(), 1);
        assert!(island_code(&m, &["sys.b".to_owned()]).dangling.is_empty());

        // The same call into a crate defining a macro (it could generate `gone`): unknown.
        let fx = Fixture::with_a(
            "dangling-macro",
            "fn run call:b::write call:b::gone\n",
            "fn write body=x+1\nmacro mk\n",
        );
        let m = fx.membership(&Fixture::acf(None), &BTreeMap::new());
        let gone = m.dangling.iter().find(|x| x.target == "b::gone").unwrap();
        assert_eq!(gone.status, "unknown", "{gone:#?}");
        assert!(!diagnostics(&m).iter().any(|d| d.rule == "code.dangling"));
    }

    #[test]
    fn references_outside_functions_and_from_unowned_files_are_kept() {
        // A reference from the file is a crossing from the file; `extra.stub` is reached by the
        // pack but no System owns it, so its call is counted as unattributed.
        let fx = Fixture::with_a(
            "outside",
            "ref use:b::write\nreach crates/a/src/extra.stub\nfn run call:b::write\n",
            "fn write body=x+1\nfn secret\n",
        );
        std::fs::write(
            fx.dir.join("crates/a/src/extra.stub"),
            "fn x call:b::secret\n",
        )
        .unwrap();
        let m = fx.membership(&Fixture::acf(None), &BTreeMap::new());
        assert!(
            m.calls.iter().any(|c| c.from == "crates/a/src/lib.stub"
                && c.to == "b::write"
                && c.kind == "use"
                && c.consumer == "sys.a"),
            "{:#?}",
            m.calls
        );
        let n: usize = m.unattributed.iter().map(|u| u.count).sum();
        assert!(n >= 1, "{:#?}", m.unattributed);
        assert!(m.unattributed.iter().any(|u| u
            .sites
            .iter()
            .any(|(f, _, _)| f == "crates/a/src/extra.stub")));
    }

    #[test]
    fn a_selector_binding_several_items_and_a_shared_path_are_reported() {
        // `helper` exists twice in B's file; the selector carves both into A.
        let fx = Fixture::new(
            "multi",
            "fn write body=x+1\nfn secret\nfn helper\nmod inner\nfn inner::helper\nstruct S\nmethod S::go\nmethod S::go body=2\n",
        );
        let mut acf = Fixture::acf(None);
        acf.blocks
            .iter_mut()
            .find(|b| b.id == "sys.a")
            .unwrap()
            .fields
            .get_mut("paths")
            .unwrap()
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!("crates/b/src/lib.stub#helper"));
        let m = fx.membership(&acf, &BTreeMap::new());
        let mb = m
            .multi_bound
            .iter()
            .find(|x| x.selector == "crates/b/src/lib.stub#helper")
            .unwrap_or_else(|| panic!("{:#?}", m.multi_bound));
        assert_eq!((mb.system.as_str(), mb.count), ("sys.a", 2));
        // Two `impl S` blocks define `go`: one path, two items.
        let dup = m
            .duplicate_paths
            .iter()
            .find(|d| d.path == "b::S::go")
            .unwrap_or_else(|| panic!("{:#?}", m.duplicate_paths));
        assert_eq!(dup.sites.len(), 2);
    }

    #[test]
    fn an_orphan_placed_under_a_system_is_flagged_and_never_enters_its_island() {
        let reg = pw_plugins::load(&[fixture_plugins()]).registry;
        let acf: pw_core::acf::ConceptFile = serde_json::from_value(serde_json::json!({ "schemaVersion": 1, "roots": ["sys.root"], "blocks": [
            { "id": "sys.root", "type": "fx.system", "name": "Root", "fields": { "kind": "abstract", "paths": ["stub.unit"] }, "links": { "subsystems": ["sys.a", "sys.orphan"] } },
            { "id": "sys.a", "type": "fx.system", "name": "A", "fields": { "kind": "crate", "paths": ["a/**"] }, "links": { "owner": ["sys.root"] } },
            { "id": "sys.orphan", "type": "fx.system", "name": "Orphan", "fields": { "kind": "crate" } }
        ] })).unwrap();
        let island = crate::island(&acf.document(&reg).unwrap(), &reg, &["sys.root"]);
        assert!(island.contains("sys.a"), "owned: in");
        assert!(!island.contains("sys.orphan"), "placed but unowned: out");
        let m = membership(
            &acf.document(&reg).unwrap(),
            &reg,
            &[],
            false,
            None,
            &BTreeMap::new(),
        );
        assert_eq!(
            m.orphans,
            [("sys.orphan".to_owned(), "sys.root".to_owned())]
        );
        assert!(diagnostics(&m)
            .iter()
            .any(|d| d.rule == "island.owner-missing" && d.subject == "sys.orphan"));
        assert!(
            m.unclaimed.contains(&"sys.orphan".to_owned()),
            "{:?}",
            m.unclaimed
        );
        assert!(!m.unclaimed.contains(&"sys.a".to_owned()));
    }

    #[test]
    fn a_function_value_and_a_foreign_macro_need_an_endpoint_but_a_constant_does_not() {
        let fx = Fixture::with_a(
            "valuemacro",
            "fn run call:b::write path:b::secret macro:b::shout path:b::LIMIT\n",
            "fn write body=x+1\nfn secret\nconst LIMIT\nmacro shout\n",
        );
        let m = fx.membership(&Fixture::acf(None), &BTreeMap::new());
        let found: Vec<(String, String)> = endpoint_findings(&m)
            .into_iter()
            .map(|f| (f.target, f.kind))
            .collect();
        assert!(
            found.contains(&("b::secret".into(), "path".into())),
            "a function value: {found:?}"
        );
        assert!(
            found
                .iter()
                .any(|(t, k)| t.ends_with("shout") && k == "macro"),
            "{found:?}"
        );
        assert!(
            !found.iter().any(|(t, _)| t == "b::LIMIT"),
            "a constant: reported only"
        );
        assert!(endpoint_missing(&m)
            .iter()
            .any(|g| g.items.iter().any(|(i, _, _)| i == "b::LIMIT")));
    }

    #[test]
    fn a_stitch_at_another_level_or_direction_is_named_not_reported_as_none() {
        let fx = Fixture::new("near", "fn write body=x+1\nfn secret\n");
        // The Stitch lets B use A, not A use B: A's calls into B are undeclared, but the message
        // names the Stitch in the other direction instead of saying there is none.
        let mut acf = Fixture::acf(None);
        for b in &mut acf.blocks {
            if b.id == "stitch.a.b" {
                b.links.insert("endpoints".into(), vec!["ep.a.run".into()]);
            }
            if b.id == "sys.b" {
                b.links.insert("endpoints".into(), vec![]);
            }
            if b.id == "sys.a" {
                b.links.insert("endpoints".into(), vec!["ep.a.run".into()]);
            }
        }
        acf.blocks.retain(|b| b.id != "ep.b.write");
        acf.blocks.push(
            serde_json::from_value(serde_json::json!({ "id": "ep.a.run", "type": "fx.endpoint", "name": "run", "fields": { "symbol": "a::run" } })).unwrap(),
        );
        let m = fx.membership(&acf, &BTreeMap::new());
        let c = m.calls.iter().find(|c| c.to == "b::write").unwrap();
        assert!(c.declared_by.is_empty(), "{c:#?}");
        assert_eq!(
            c.near,
            [("stitch.a.b".to_owned(), "other direction".to_owned())]
        );
        let d = diagnostics(&m);
        let msg = &d
            .iter()
            .find(|d| d.rule == "stitch.crossing-declared" && d.message.contains("b::write"))
            .unwrap()
            .message;
        assert!(msg.contains("`stitch.a.b` (other direction)"), "{msg}");
    }

    #[test]
    fn a_stitch_whose_endpoints_are_all_methods_is_unverifiable_at_the_syntax_tier() {
        let fx = Fixture::new(
            "methods",
            "fn write body=x+1\nfn secret\nstruct S\nmethod S::go\n",
        );
        // Stitch A ↔ B through `write` (a function) and `S::go` (a method): verifiable.
        let mut acf = Fixture::acf(None);
        Fixture::add_endpoint(&mut acf, "ep.b.go", "b::S::go");
        let m = fx.membership(&acf, &BTreeMap::new());
        assert!(
            m.unverifiable_stitches.is_empty(),
            "{:?}",
            m.unverifiable_stitches
        );
        // Only the method: unverifiable.
        for b in &mut acf.blocks {
            if b.id == "stitch.a.b" {
                b.links.insert("endpoints".into(), vec!["ep.b.go".into()]);
            }
        }
        let m = fx.membership(&acf, &BTreeMap::new());
        assert_eq!(m.unverifiable_stitches, ["stitch.a.b"]);
    }

    #[test]
    fn a_same_named_method_on_another_receiver_leaves_the_endpoint_unverified() {
        // `a` never calls `b::S::go`; it calls `go` on its own type `T`.
        let fx = Fixture::with_a(
            "samename",
            "fn run call:b::write\nstruct T\nmethod T::go\nfn other ?method:t.go\n",
            "fn write body=x+1\nstruct S\nmethod S::go\n",
        );
        let mut acf = Fixture::acf(None);
        Fixture::add_endpoint(&mut acf, "ep.b.go", "b::S::go");
        let m = fx.membership(&acf, &BTreeMap::new());
        let u = m
            .endpoint_use
            .iter()
            .find(|u| u.block == "ep.b.go")
            .unwrap();
        assert_eq!(
            u.status, "unverified",
            "a name match is not a use of `b::S::go`"
        );
        assert!(m
            .unresolved
            .iter()
            .any(|u| u.system.as_deref() == Some("sys.a")));
    }

    #[test]
    fn a_stitch_whose_symbol_its_caller_never_uses_is_flagged() {
        let fx = Fixture::new(
            "uses",
            "fn write body=x+1\nfn secret\nfn unused\nstruct S\nmethod S::go\nmethod S::stop\n",
        );
        let mut acf = Fixture::acf(None);
        for (id, symbol) in [
            ("ep.b.unused", "b::unused"),
            ("ep.b.go", "b::S::go"),
            ("ep.b.stop", "b::S::stop"),
        ] {
            Fixture::add_endpoint(&mut acf, id, symbol);
        }
        let m = fx.membership(&acf, &BTreeMap::new());
        let status = |id: &str| {
            m.endpoint_use
                .iter()
                .find(|u| u.block == id)
                .map(|u| u.status)
        };
        assert_eq!(status("ep.b.write"), Some("called"));
        assert_eq!(status("ep.b.unused"), Some("uncalled"));
        assert_eq!(
            status("ep.b.go"),
            Some("unverified"),
            "a method seen only by name is unknown, not a use"
        );
        assert_eq!(status("ep.b.stop"), Some("uncalled"));
        let flagged: Vec<(String, String)> = diagnostics(&m)
            .into_iter()
            .filter(|d| d.rule == "endpoint.symbol-called")
            .map(|d| (d.subject, d.message))
            .collect();
        assert_eq!(flagged.len(), 2);
        assert!(
            flagged.iter().all(|(s, _)| s == "stitch.a.b"),
            "on the Stitch"
        );
        assert!(flagged[0].1.contains("ep.b.unused") && flagged[1].1.contains("ep.b.stop"));
    }

    #[test]
    fn an_item_selector_carves_a_function_out_of_its_file() {
        let fx = Fixture::new("carve", "fn write body=x+1\nfn secret\n");
        let m = fx.membership(
            &Fixture::acf(Some("crates/a/src/lib.stub#helper")),
            &BTreeMap::new(),
        );
        assert_eq!(
            m.entity_owner["a::helper"], "sys.b",
            "the selector beats the file pattern"
        );
        assert_eq!(m.entity_owner["a::run"], "sys.a");
        assert_eq!(m.carved.len(), 1);
        assert!(m
            .calls
            .iter()
            .any(|c| c.from == "a::run" && c.to == "a::helper" && c.provider == "sys.b"));
        assert!(m
            .bindings
            .contains_key("selector:sys.b:crates/a/src/lib.stub#helper"));
    }

    #[test]
    fn claims_answer_reads_as_membership_does() {
        let fx = Fixture::new("claims", "fn write body=x+1\nfn secret\n");
        let reg = pw_plugins::load(&[fixture_plugins()]).registry;
        let acf = Fixture::acf(Some("item:a::helper"));
        let m = fx.membership(&acf, &BTreeMap::new());
        assert_eq!(
            m.entity_owner["a::helper"], "sys.b",
            "a qualified item claim"
        );
        let claims = Claims::of(&acf.document(&reg).unwrap(), &reg);
        let mut facts = pw_index::Facts::default();
        let entity = |path: &str, tags: Vec<String>, parent: Option<&str>| pw_index::Entity {
            file: "crates/a/src/lib.stub".into(),
            krate: "a".into(),
            path: path.into(),
            name: path.into(),
            template: "code.entity".into(),
            base: "code.entity".into(),
            tags,
            parent: parent.map(str::to_owned),
            ..Default::default()
        };
        facts.entities = vec![
            entity("a::helper", vec![], None),
            entity(
                "a::helper.field",
                vec![class::PART.into()],
                Some("a::helper"),
            ),
            entity("a::run", vec![], None),
        ];
        let owners = claims.item_owners(&facts);
        assert_eq!(owners.get("a::helper"), Some(&["sys.b".to_owned()][..]));
        assert_eq!(
            owners.get("a::helper.field"),
            Some(&["sys.b".to_owned()][..]),
            "a part has its parent's owner"
        );
        assert_eq!(owners.get("a::run"), None, "the rest is its file's");
    }

    #[test]
    fn a_renamed_symbol_is_lost_with_a_candidate_and_a_copy_is_ambiguous() {
        let acf = Fixture::acf(None);
        let before = Fixture::new("rename0", "fn write body=x+1\nfn secret\n");
        let previous = before.membership(&acf, &BTreeMap::new()).bindings;
        drop(before);
        // Renamed, same body: the old name binds to nothing, the new one is the candidate.
        let renamed = Fixture::new("rename1", "fn put_record body=x+1\nfn secret\n");
        let m = renamed.membership(&acf, &previous);
        assert!(matches!(m.symbols[0].status, SymbolStatus::Missing));
        let lost = &m.lost[0];
        assert_eq!(
            (lost.key.as_str(), lost.verdict.as_str()),
            ("symbol:ep.b.write", "probable rename or move")
        );
        assert_eq!(lost.candidates, ["b::put_record"]);
        // Its history was observed for this claim (H3): had the claim been edited since, it
        // would be a new question, not a rename of the old answer.
        assert_eq!(previous["symbol:ep.b.write"].claim, "b::write");
        let mut edited_claim = previous.clone();
        edited_claim.get_mut("symbol:ep.b.write").unwrap().claim = "b::other".into();
        assert!(renamed.membership(&acf, &edited_claim).lost.is_empty());
        let d = diagnostics(&m);
        assert!(
            d.iter().any(
                |d| d.rule == "endpoint.symbol-resolves" && d.message.contains("b::put_record")
            ),
            "{d:#?}"
        );
        drop(renamed);
        // Two identical copies: equal hashes prove equal content, not lineage.
        let copied = Fixture::new(
            "rename2",
            "fn put_a body=x+1\nfn put_b body=x+1\nfn secret\n",
        );
        let m = copied.membership(&acf, &previous);
        assert_eq!(m.lost[0].verdict, "ambiguous");
        assert_eq!(m.lost[0].candidates.len(), 2);
        drop(copied);
        // A body edit under the same name keeps the binding.
        let edited = Fixture::new("rename3", "fn write body=x*2\nfn secret\n");
        let m = edited.membership(&acf, &previous);
        assert!(m.lost.is_empty() && matches!(m.symbols[0].status, SymbolStatus::Resolved { .. }));
    }

    #[test]
    fn a_system_whose_code_is_not_here_says_so() {
        let m = Membership {
            empty_globs: vec![
                ("sys.a".into(), "crates/a/**".into()),
                ("sys.a".into(), "docs/a.md".into()),
                ("sys.b".into(), "crates/b/**".into()),
            ],
            ..Membership::default()
        };
        let d: Vec<_> = diagnostics(&m)
            .into_iter()
            .filter(|d| d.rule == "system.code-present")
            .collect();
        assert_eq!(d.len(), 2, "one per System");
        assert_eq!(d[0].subject, "sys.a");
        assert!(d[0]
            .message
            .contains("`crates/a/**`, `docs/a.md` match no file"));
        assert!(d[1].message.contains("`crates/b/**` matches no file"));
    }

    #[test]
    fn a_workspace_acf_checks_calls_from_one_repository_into_another() {
        // ADR 0018 amendment 2: `b` lives in the home root, `a` in another root (`other`) and
        // depends on it by path; one ACF claims both, `a` by root-qualified paths.
        let dir = std::env::temp_dir().join(format!("pw-isolate-two-roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let w = |rel: &str, body: &str| {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        w("home/stub.unit", "");
        w("home/crates/b/stub.unit", "package b\n");
        w("home/crates/b/src/lib.stub", "fn write body=x\nfn secret\n");
        w("other/stub.unit", "");
        w("other/crates/a/stub.unit", "package a\ndep b\n");
        w(
            "other/crates/a/src/lib.stub",
            "fn run call:b::write call:b::secret\n",
        );
        let dir = dir.canonicalize().unwrap();
        let home = ["stub.unit", "crates/b/stub.unit", "crates/b/src/lib.stub"];
        let other = ["stub.unit", "crates/a/stub.unit", "crates/a/src/lib.stub"];
        let mut files: Vec<SourceFile> = home
            .iter()
            .map(|r| SourceFile {
                rel: (*r).into(),
                abs: dir.join("home").join(r),
            })
            .collect();
        files.extend(other.iter().map(|r| SourceFile {
            rel: format!("other:{r}"),
            abs: dir.join("other").join(r),
        }));
        let facts = workspace_facts(&[
            pw_index::RootFiles {
                prefix: String::new(),
                root: dir.join("home"),
                files: home.iter().map(|r| (*r).to_owned()).collect(),
            },
            pw_index::RootFiles {
                prefix: "other:".into(),
                root: dir.join("other"),
                files: other.iter().map(|r| (*r).to_owned()).collect(),
            },
        ])
        .unwrap();
        let acf = |stitched: bool| -> pw_core::acf::ConceptFile {
            let stitches: Vec<&str> = if stitched { vec!["stitch.a.b"] } else { vec![] };
            let mut blocks = vec![
                serde_json::json!({ "id": "sys.root", "type": "fx.system", "name": "Root", "fields": { "kind": "abstract", "paths": ["stub.unit", "other:stub.unit"] }, "links": { "subsystems": ["sys.a", "sys.b"], "stitches": stitches } }),
                serde_json::json!({ "id": "sys.a", "type": "fx.system", "name": "A", "fields": { "kind": "crate", "paths": ["other:crates/a/**"] }, "links": { "owner": ["sys.root"] } }),
                serde_json::json!({ "id": "sys.b", "type": "fx.system", "name": "B", "fields": { "kind": "crate", "paths": ["crates/b/**"] }, "links": { "owner": ["sys.root"], "endpoints": ["ep.b.write"] } }),
                serde_json::json!({ "id": "ep.b.write", "type": "fx.endpoint", "name": "Write", "fields": { "symbol": "b::write" } }),
            ];
            if stitched {
                blocks.push(serde_json::json!({ "id": "stitch.a.b", "type": "fx.stitch", "name": "A ↔ B", "links": { "systems": ["sys.a", "sys.b"], "endpoints": ["ep.b.write"] } }));
            }
            serde_json::from_value(
                serde_json::json!({ "schemaVersion": 1, "roots": ["sys.root"], "blocks": blocks }),
            )
            .unwrap()
        };
        let reg = pw_plugins::load(&[fixture_plugins()]).registry;
        let m = membership(
            &acf(true).document(&reg).unwrap(),
            &reg,
            &files,
            false,
            Some(&facts),
            &BTreeMap::new(),
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            diagnostics(&m)
                .iter()
                .all(|d| d.rule != "system.code-present"),
            "{:#?}",
            diagnostics(&m)
        );
        // Each file belongs to the System its (qualified) glob names.
        assert!(m.files["sys.a"].contains(&"other:crates/a/src/lib.stub".to_owned()));
        // The call across the repository line reaches B's Endpoint; the undeclared one does not.
        let to = |t: &str| {
            m.calls
                .iter()
                .find(|c| c.to == t)
                .map(|c| c.endpoint.clone())
        };
        assert_eq!(
            to("b::write"),
            Some(Some("ep.b.write".to_owned())),
            "{:#?}",
            m.calls
        );
        assert_eq!(to("b::secret"), Some(None));
        // Without a Stitch, the crossing between the repositories is undeclared.
        let m = membership(
            &acf(false).document(&reg).unwrap(),
            &reg,
            &files,
            false,
            Some(&facts),
            &BTreeMap::new(),
        );
        assert!(
            diagnostics(&m)
                .iter()
                .any(|d| d.rule == "stitch.crossing-declared" && d.subject == "sys.a"),
            "{:#?}",
            diagnostics(&m)
        );
    }

    #[test]
    fn patchwork_maps_every_source_file_and_declares_every_crossing() {
        let (acf, reg, files) = patchwork();
        let m = membership(&acf, &reg, &files, false, None, &BTreeMap::new());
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
        assert!(
            c.declared_by.iter().any(|s| s == "stitch.core.isolate"),
            "{:?}",
            c.declared_by
        );
        assert!(m.symbols.iter().any(|s| s.block == "ep.isolate.plan"
            && matches!(&s.status, SymbolStatus::Resolved { file, .. } if file == "crates/pw-isolate/src/lib.rs")));
    }

    #[test]
    fn references_find_a_stitch_symbol_in_its_caller_code() {
        let (acf, reg, files) = patchwork();
        let m = membership(&acf, &reg, &files, false, None, &BTreeMap::new());
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let cli: BTreeSet<String> = ["sys.cli".to_owned()].into();
        // `pw_isolate::plan` (ep.isolate.plan, via stitch.cli.isolate) is called from the CLI.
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
        let (rows, reg, files) = patchwork();
        let mut acf = rows.to_concept_file();
        // The Stitch between sys.core and sys.isolate goes, so the crossing is undeclared.
        acf.blocks.retain(|b| b.id != "stitch.core.isolate");
        let m = membership(
            &acf.document(&reg).unwrap(),
            &reg,
            &files,
            false,
            None,
            &BTreeMap::new(),
        );
        let d = diagnostics(&m);
        assert!(
            d.iter()
                .any(|d| d.rule == "stitch.crossing-declared" && d.subject == "sys.isolate"),
            "{d:#?}"
        );
        let code = island_code(
            &m,
            &crate::island(&acf.document(&reg).unwrap(), &reg, &["sys.isolate"])
                .into_iter()
                .collect::<Vec<_>>(),
        );
        assert_eq!(code.crates, ["pw-isolate"]);
        assert_eq!(code.undeclared.len(), 1);
        assert_eq!(code.undeclared[0].provider, "sys.core");
    }

    #[test]
    fn external_packages_are_crossings_mapped_by_external_systems() {
        let (rows, reg, files) = patchwork();
        let mut acf = rows.to_concept_file();
        let m = membership(
            &acf.document(&reg).unwrap(),
            &reg,
            &files,
            false,
            None,
            &BTreeMap::new(),
        );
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
        let d = diagnostics(&membership(
            &acf.document(&reg).unwrap(),
            &reg,
            &files,
            false,
            None,
            &BTreeMap::new(),
        ));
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
        // A root-qualified glob: the qualifier is a segment, so `acf:**` is the whole root.
        assert!(glob_match("acf:**", "acf:native/src/lib.rs"));
        assert!(glob_match("acf:native/**", "acf:native/src/lib.rs"));
        assert!(!glob_match("acf:**", "acf-x:native/src/lib.rs"));
        assert!(!glob_match("acf:**", "native/src/lib.rs"));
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

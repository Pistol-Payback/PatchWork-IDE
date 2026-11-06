//! ACF (Abstract Concept File, `.acf`): any concept mapped into a block tree, validated
//! against a [`Registry`]. The render window draws an ACF the way Nif Kit's draws a NIF.
//!
//! A loaded ACF is a [`Document`]: rows, read through [`BlockRef`]. [`ConceptFile`] and [`Block`]
//! are its **draft**: the owned form an edit changes and JSON imports and exports through, turned
//! back into rows before anything validates it. Contract: `docs/contracts/block-model.md`.
//! Links are values (`{ label: [blockId, ...] }`); incoming edges are always derived.

use std::collections::{BTreeMap, HashMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::document::{Document, PwDocument};
use crate::registry::{
    diag, Cardinality, DeletePolicy, Diagnostic, FieldDecl, FieldType, LinkDecl, Registry, Role,
};
use crate::strings::FixedStringPool;
use crate::view::{BlockRef, ValueRef};

/// The rule that keeps facts (blocks of predicate types, ADR 0021) out of claims files: every
/// edit validates its candidate, so no edit authors one.
pub const PREDICATE_AUTHORED: &str = "block.predicate-authored";

pub const ACF_SCHEMA_VERSION: u32 = 1;

/// Notes of one kind on one block (`block.notes-bound`).
pub const MAX_NOTES_PER_KIND: usize = 256;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConceptFile {
    pub schema_version: u32,
    /// Blocks shown at the top of the tree.
    #[serde(default)]
    pub roots: Vec<String>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Block {
    pub id: String,
    /// Qualified type id, e.g. `architecture.system`.
    #[serde(rename = "type")]
    pub ty: String,
    /// Qualified template id (ADR 0024). `type` stays the base, so the block can still say what
    /// it is when the template is gone; labels and tags are read from the registry at runtime
    /// and never copied here. An unregistered template is kept as it is, and reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub fields: serde_json::Map<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<String, Vec<String>>,
}

/// Whatever names mounts: a document, or a draft of one.
pub trait Qualified {
    fn mounts_named(&self) -> Vec<&str>;
}

impl Qualified for Document {
    fn mounts_named(&self) -> Vec<&str> {
        self.qualifiers()
    }
}

impl Qualified for PwDocument {
    fn mounts_named(&self) -> Vec<&str> {
        self.qualifiers()
    }
}

impl Qualified for ConceptFile {
    fn mounts_named(&self) -> Vec<&str> {
        self.qualifiers()
    }
}

impl ConceptFile {
    /// [`Document::validate_facts`] on this draft.
    pub fn validate_facts(&self, reg: &Registry) -> Vec<Diagnostic> {
        let mut d = self.validate(reg);
        d.retain(|x| x.rule != PREDICATE_AUTHORED);
        d
    }

    /// A draft in rows, over a new pool: what validation and every reader work on.
    pub fn document(&self, reg: &Registry) -> Result<Document, String> {
        Document::of_draft(self, reg, std::sync::Arc::new(FixedStringPool::new()))
    }

    /// Every rule in `block-model.md` "Document rules", on this draft.
    pub fn validate(&self, reg: &Registry) -> Vec<Diagnostic> {
        match self.document(reg) {
            Ok(d) => d.validate(reg),
            Err(e) => vec![diag("encoding.bounds", "acf", e)],
        }
    }

    /// The mounts this draft's links name, each once.
    pub fn qualifiers(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for b in &self.blocks {
            for q in b.links.values().flatten().filter_map(|t| qualifier(t)) {
                if !out.contains(&q) {
                    out.push(q);
                }
            }
        }
        out
    }
}

impl PwDocument {
    /// Every rule in `block-model.md` "Document rules". An empty result means valid.
    ///
    /// Linear in blocks and links (S4a): per-type lookups are computed once per type of the
    /// document, ownerships once, and the cycle, owner-chain and placement checks visit each
    /// block a bounded number of times (placement searches only when an owner does not place
    /// its block directly, once per such owner).
    /// A fact segment's checks (ADR 0021): the same schema and link rules, without the one
    /// that keeps facts out of claims files.
    pub fn validate_facts(&self, reg: &Registry) -> Vec<Diagnostic> {
        let mut d = self.validate(reg);
        d.retain(|x| x.rule != PREDICATE_AUTHORED);
        d
    }

    /// Templates this file names that aren't registered, with how many blocks name each. Not a
    /// violation: the blocks keep their identity, and `check` lists them.
    pub fn unresolved_templates(&self, reg: &Registry) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        for t in self.blocks().filter_map(|b| b.template) {
            if reg.template(t).is_none() {
                *out.entry(t.to_owned()).or_default() += 1;
            }
        }
        out
    }

    pub fn validate(&self, reg: &Registry) -> Vec<Diagnostic> {
        if self.read_only() {
            return self.locked_findings();
        }
        let mut d = Vec::new();
        if self.schema_version != ACF_SCHEMA_VERSION {
            d.push(diag(
                "acf.schema-version",
                "acf",
                format!(
                    "schemaVersion {} is not {ACF_SCHEMA_VERSION}",
                    self.schema_version
                ),
            ));
        }
        let types = Types::of(reg, self);
        let mut by_id: HashMap<&str, BlockRef<'_>> = HashMap::with_capacity(self.len());
        for b in self.blocks() {
            if by_id.insert(b.id, b).is_some() {
                d.push(diag("block.unique-id", b.id, "duplicate block id"));
            }
        }
        for r in self.roots() {
            if !by_id.contains_key(r) {
                d.push(diag(
                    "acf.roots-exist",
                    r,
                    "root is not a block in this ACF",
                ));
            }
        }
        for b in self.blocks() {
            if !types.known(b.ty) {
                d.push(diag(
                    "block.type-registered",
                    b.id,
                    format!("type `{}` is not registered", b.ty),
                ));
                continue;
            }
            if reg.is_predicate(b.ty) {
                d.push(diag(
                    PREDICATE_AUTHORED,
                    b.id,
                    format!(
                        "`{}` is a predicate: its blocks are facts the fact catalogue publishes, never claims in an ACF",
                        b.ty
                    ),
                ));
            }
            if let Some(t) = b.template.and_then(|t| reg.template(t)) {
                if b.ty != t.decl.base {
                    d.push(diag(
                        "block.template-base",
                        b.id,
                        format!(
                            "template `{}` is for `{}`, and `{}` isn't one",
                            t.id, t.decl.base, b.ty
                        ),
                    ));
                }
            }
            check_fields(&types, b, &mut d);
            check_links(&types, b, &by_id, &mut d);
            check_link_constraints(&types, b, &mut d);
        }
        let owned = ownerships_with(&types, self);
        check_ownership(&types, self, &owned, &mut d);
        check_crossings(&types, self, &owned, &mut d);
        d
    }
}

/// What a validation needs to know about one type, read from the registry once per type of the
/// document.
struct TypeInfo<'r> {
    links: Vec<&'r LinkDecl>,
    fields: Vec<&'r FieldDecl>,
    distinct: Vec<&'r Vec<String>>,
    open: bool,
    crossing: Option<(&'r LinkDecl, &'r LinkDecl)>,
}

/// The cached per-type lookups of one document; types it does not hold fall back to the
/// registry.
struct Types<'r> {
    reg: &'r Registry,
    info: HashMap<String, TypeInfo<'r>>,
}

impl<'r> Types<'r> {
    fn of(reg: &'r Registry, doc: &PwDocument) -> Self {
        let mut info: HashMap<String, TypeInfo<'r>> = HashMap::new();
        for b in doc.blocks() {
            if info.contains_key(b.ty) {
                continue;
            }
            let Some(t) = reg.get(b.ty) else { continue };
            info.insert(
                b.ty.to_owned(),
                TypeInfo {
                    links: reg.links(b.ty),
                    fields: reg.fields(b.ty),
                    distinct: reg.distinct_links(b.ty),
                    open: t.decl.open_fields,
                    crossing: reg.crossing(b.ty),
                },
            );
        }
        Types { reg, info }
    }

    fn known(&self, ty: &str) -> bool {
        self.info.contains_key(ty)
    }

    fn links(&self, ty: &str) -> Vec<&'r LinkDecl> {
        match self.info.get(ty) {
            Some(i) => i.links.clone(),
            None => self.reg.links(ty),
        }
    }

    fn link(&self, ty: &str, label: &str) -> Option<&'r LinkDecl> {
        match self.info.get(ty) {
            Some(i) => i.links.iter().copied().find(|l| l.label == label),
            None => self.reg.link(ty, label),
        }
    }

    fn owner_slot(&self, ty: &str) -> Option<&'r LinkDecl> {
        match self.info.get(ty) {
            Some(i) => i.links.iter().copied().find(|l| l.owner),
            None => self.reg.owner_slot(ty),
        }
    }

    fn forward(&self, ty: &str, label: &str) -> bool {
        self.link(ty, label)
            .is_some_and(|l| l.role == Role::Forward)
    }
}

/// Every ownership in `doc`, as `(owned, owner)` pairs in block order: a block's owner slot
/// (`owner: true`, Nif Skope's `Ptr`), and the targets of owned forward links (`delete:
/// owned`, e.g. a System's `endpoints`). Placement alone (a Group's `includes`) owns nothing.
/// A valid ACF gives each block at most one owner (`block.single-owner`).
pub fn ownerships<'a>(reg: &Registry, doc: &'a PwDocument) -> Vec<(&'a str, &'a str)> {
    ownerships_with(&Types::of(reg, doc), doc)
}

fn ownerships_with<'a>(types: &Types, doc: &'a PwDocument) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    for b in doc.blocks() {
        if let Some(slot) = types.owner_slot(b.ty) {
            for o in b.links.get(&slot.label).into_iter().flatten() {
                out.push((b.id, o));
            }
        }
        for (label, targets) in &b.links {
            if types
                .link(b.ty, label)
                .is_some_and(|l| l.role == Role::Forward && l.delete == DeletePolicy::Owned)
            {
                out.extend(targets.iter().map(|t| (t, b.id)));
            }
        }
    }
    out
}

/// Each block's owner (the first one, should a broken ACF give it several): what scope,
/// isolation and delete read. See [`ownerships`].
pub fn owners<'a>(reg: &Registry, doc: &'a PwDocument) -> HashMap<&'a str, &'a str> {
    let mut out = HashMap::new();
    for (owned, owner) in ownerships(reg, doc) {
        out.entry(owned).or_insert(owner);
    }
    out
}

/// Crossings (ADR 0013): `block.crossing-two-sides` (a crossing joins exactly two different
/// blocks), `block.crossing-via-owned` (each item it goes through is owned by one of its two
/// sides) and `block.crossing-unique` (one crossing of a type per pair).
fn check_crossings(
    types: &Types,
    doc: &PwDocument,
    owned: &[(&str, &str)],
    d: &mut Vec<Diagnostic>,
) {
    let mut owner: HashMap<&str, &str> = HashMap::with_capacity(owned.len());
    for (x, o) in owned {
        owner.entry(*x).or_insert(*o);
    }
    let owns = |side: &str, item: &str| owner.get(item) == Some(&side);
    let mut pairs: HashMap<(&str, [&str; 2]), &str> = HashMap::new();
    for b in doc.blocks() {
        let Some((sides, via)) = types.info.get(b.ty).and_then(|i| i.crossing) else {
            continue;
        };
        let mut ends: Vec<&str> = b.links.get(&sides.label).into_iter().flatten().collect();
        ends.sort_unstable();
        ends.dedup();
        let [x, y] = ends[..] else {
            d.push(diag(
                "block.crossing-two-sides",
                b.id,
                format!("`{}` must name exactly two different blocks", sides.label),
            ));
            continue;
        };
        if let Some(prev) = pairs.insert((b.ty, [x, y]), b.id) {
            d.push(diag(
                "block.crossing-unique",
                b.id,
                format!("`{prev}` already joins `{x}` and `{y}`"),
            ));
        }
        for item in b.links.get(&via.label).into_iter().flatten() {
            if !owns(x, item) && !owns(y, item) {
                d.push(diag(
                    "block.crossing-via-owned",
                    b.id,
                    format!("`{item}` is owned by neither `{x}` nor `{y}`"),
                ));
            }
        }
    }
}

fn check_fields(types: &Types, b: BlockRef<'_>, d: &mut Vec<Diagnostic>) {
    let Some(info) = types.info.get(b.ty) else {
        return;
    };
    for f in &info.fields {
        match b.fields.get(&f.name) {
            None if f.required => d.push(diag(
                "block.required-field",
                b.id,
                format!("missing field `{}`", f.name),
            )),
            Some(v) if !matches_type(&v, f.ty) => d.push(diag(
                "block.field-type",
                b.id,
                format!("field `{}` is not a {:?}", f.name, f.ty),
            )),
            _ => {}
        }
    }
    if !info.open {
        for name in b
            .fields
            .keys()
            .filter(|n| !info.fields.iter().any(|f| f.name == *n))
        {
            d.push(diag(
                "block.field-declared",
                b.id,
                format!("`{}` declares no field `{name}`", b.ty),
            ));
        }
    }
}

fn matches_type(v: &ValueRef<'_>, ty: FieldType) -> bool {
    match ty {
        FieldType::String => v.is_string(),
        FieldType::Int => v.is_i64() || v.is_u64(),
        FieldType::Float => v.is_number(),
        FieldType::Bool => v.is_boolean(),
        FieldType::StringList => v
            .as_array()
            .is_some_and(|a| a.iter().all(ValueRef::is_string)),
        FieldType::Json => true,
    }
}

fn check_links(
    types: &Types,
    b: BlockRef<'_>,
    by_id: &HashMap<&str, BlockRef<'_>>,
    d: &mut Vec<Diagnostic>,
) {
    for (label, targets) in &b.links {
        let Some(decl) = types.link(b.ty, label) else {
            d.push(diag(
                "block.link-declared",
                b.id,
                format!("`{}` declares no link `{label}`", b.ty),
            ));
            continue;
        };
        if decl.cardinality == Cardinality::One && targets.len() > 1 {
            d.push(diag(
                "block.link-cardinality",
                b.id,
                format!("link `{label}` takes one target"),
            ));
        }
        for t in targets {
            match by_id.get(t) {
                None => d.push(diag(
                    "block.link-target-exists",
                    b.id,
                    format!("`{label}` → `{t}` does not exist"),
                )),
                // An unregistered target type is already reported as `block.type-registered`.
                Some(tb)
                    if types.known(tb.ty)
                        && !decl.targets.iter().any(|allowed| {
                            types.reg.matches_block(tb.ty, tb.template, allowed)
                        }) =>
                {
                    d.push(diag(
                        "block.link-target-type",
                        b.id,
                        format!(
                            "`{label}` → `{t}` is a `{}`, expected one of {:?}",
                            tb.ty, decl.targets
                        ),
                    ))
                }
                _ => {}
            }
        }
    }
}

/// `block.required-link` and `block.links-distinct`.
fn check_link_constraints(types: &Types, b: BlockRef<'_>, d: &mut Vec<Diagnostic>) {
    let set = |label: &str| b.links.get(label).filter(|ts| !ts.is_empty());
    for l in types.links(b.ty).into_iter().filter(|l| l.required) {
        if set(&l.label).is_none() {
            d.push(diag(
                "block.required-link",
                b.id,
                format!("`{}` requires link `{}`", b.ty, l.label),
            ));
        }
    }
    let Some(info) = types.info.get(b.ty) else {
        return;
    };
    for group in &info.distinct {
        let targets: Vec<&str> = group.iter().filter_map(|l| set(l)?.first()).collect();
        let unique: HashSet<&&str> = targets.iter().collect();
        if unique.len() < targets.len() {
            d.push(diag(
                "block.links-distinct",
                b.id,
                format!("links {group:?} must point at different blocks"),
            ));
        }
    }
}

/// Placement and ownership (`block-model.md`): `block.tree-acyclic` (forward links, which
/// place blocks in the tree, form no cycle), `block.single-owner` (one owner per block, from
/// its owner slot or an owned forward link), `block.owner-acyclic` (no block owns itself
/// through its owners) and `block.owner-placed` (a block shows somewhere under its owner, so
/// a reader of the tree finds it in its owner's scope).
fn check_ownership(
    types: &Types,
    doc: &PwDocument,
    owned: &[(&str, &str)],
    d: &mut Vec<Diagnostic>,
) {
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut edges: HashSet<(&str, &str)> = HashSet::new();
    for b in doc.blocks() {
        for (label, targets) in &b.links {
            if types.forward(b.ty, label) {
                let kids = children.entry(b.id).or_default();
                for t in targets {
                    kids.push(t);
                    edges.insert((b.id, t));
                }
            }
        }
    }
    let mut owner: BTreeMap<&str, &str> = BTreeMap::new();
    for (x, by) in owned {
        match owner.insert(*x, *by) {
            Some(prev) if prev != *by => d.push(diag(
                "block.single-owner",
                *x,
                format!("owned by both `{prev}` and `{by}`"),
            )),
            _ => {}
        }
    }
    // Forward links may share targets (multiple occurrences) but must not form a cycle.
    let mut state: HashMap<&str, Visit> = HashMap::with_capacity(doc.len());
    for b in doc.blocks() {
        if !state.contains_key(b.id) {
            if let Some(at) = find_cycle(b.id, &children, &mut state) {
                d.push(diag("block.tree-acyclic", at, "forward links form a cycle"));
                return;
            }
        }
    }
    // Owner chains: each block is walked once; a chain that returns to a block on the current
    // walk is a cycle, and every block on that cycle owns itself.
    let mut walked: HashMap<&str, Visit> = HashMap::with_capacity(doc.len());
    let mut cyclic: HashSet<&str> = HashSet::new();
    for b in doc.blocks() {
        let mut path: Vec<&str> = Vec::new();
        let mut cur = b.id;
        loop {
            match walked.get(cur) {
                Some(Visit::Done) => break,
                Some(Visit::OnPath) => {
                    if let Some(i) = path.iter().position(|x| *x == cur) {
                        cyclic.extend(&path[i..]);
                    }
                    break;
                }
                None => {
                    walked.insert(cur, Visit::OnPath);
                    path.push(cur);
                    match owner.get(cur) {
                        Some(&o) => cur = o,
                        None => break,
                    }
                }
            }
        }
        for x in path {
            walked.insert(x, Visit::Done);
        }
    }
    for b in doc.blocks().filter(|b| cyclic.contains(b.id)) {
        d.push(diag(
            "block.owner-acyclic",
            b.id,
            "owns itself through its owners",
        ));
    }
    // Placement: most owned blocks are placed directly by their owner (an owned link, or the
    // owner's placing link); only the others need a search, done once per owner.
    let mut indirect: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (&x, &by) in &owner {
        if !edges.contains(&(by, x)) {
            indirect.entry(by).or_default().push(x);
        }
    }
    let bound = doc.len();
    let mut unplaced: HashSet<&str> = HashSet::new();
    for (by, xs) in &indirect {
        let reached = reachable(&children, by, bound);
        unplaced.extend(xs.iter().filter(|x| !reached.contains(**x)));
    }
    for (&x, &by) in owner.iter().filter(|(x, _)| unplaced.contains(**x)) {
        d.push(diag(
            "block.owner-placed",
            x,
            format!("owned by `{by}` but not placed under it (no forward-link path)"),
        ));
    }
}

/// A block's state in a walk: on the current path, or finished.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Visit {
    OnPath,
    Done,
}

/// Blocks forward links lead to from `from` (bounded by `bound` blocks).
fn reachable<'a>(
    children: &HashMap<&'a str, Vec<&'a str>>,
    from: &'a str,
    bound: usize,
) -> HashSet<&'a str> {
    let mut seen = HashSet::new();
    let mut queue: Vec<&str> = vec![from];
    while let Some(x) = queue.pop() {
        if seen.len() > bound || !seen.insert(x) {
            continue;
        }
        queue.extend(children.get(x).into_iter().flatten().copied());
    }
    seen
}

/// A cycle of forward links reachable from `start`, by an iterative depth-first walk (no
/// recursion, so a deep tree cannot overflow the stack); `state` carries finished blocks over
/// from earlier starts.
fn find_cycle<'a>(
    start: &'a str,
    children: &HashMap<&'a str, Vec<&'a str>>,
    state: &mut HashMap<&'a str, Visit>,
) -> Option<&'a str> {
    let mut stack: Vec<(&'a str, usize)> = vec![(start, 0)];
    state.insert(start, Visit::OnPath);
    while let Some(&(node, i)) = stack.last() {
        let kids = children.get(node).map(Vec::as_slice).unwrap_or(&[]);
        if i < kids.len() {
            if let Some(top) = stack.last_mut() {
                top.1 += 1;
            }
            let c = kids[i];
            match state.get(c) {
                Some(Visit::OnPath) => return Some(c),
                Some(Visit::Done) => {}
                None => {
                    state.insert(c, Visit::OnPath);
                    stack.push((c, 0));
                }
            }
        } else {
            state.insert(node, Visit::Done);
            stack.pop();
        }
    }
    None
}

/// Separates a mount's qualifier from a block id in another ACF: `patchwork/sys.host` is block
/// `sys.host` of the ACF mounted as `patchwork` (ADR 0018, W1c).
pub const QUALIFIER: char = '/';

/// The mount a link target names, when it is qualified (`patchwork/sys.host` → `patchwork`).
pub fn qualifier(target: &str) -> Option<&str> {
    target.split_once(QUALIFIER).map(|(q, _)| q)
}

impl PwDocument {
    /// The mounts this file's links name, each once (in block, then link label order): the ACFs
    /// a check must load, and only those, since mounts are loaded lazily.
    pub fn qualifiers(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for b in self.blocks() {
            for q in b.links.values().flatten().filter_map(|t| qualifier(t)) {
                if !out.contains(&q) {
                    out.push(q);
                }
            }
        }
        out
    }

    /// [`ConceptFile::validate_mounted`] on rows.
    pub fn validate_mounted(
        &self,
        reg: &Registry,
        mounts: &BTreeMap<String, ConceptFile>,
    ) -> Vec<Diagnostic> {
        if self.read_only() {
            return self.locked_findings();
        }
        self.to_concept_file().validate_mounted(reg, mounts)
    }

    /// What a read-only file reports instead of validating: rules judged through a type that
    /// doesn't apply would only bury the cause (ADR 0034).
    fn locked_findings(&self) -> Vec<Diagnostic> {
        (self.locked_types())
            .map(|t| {
                diag(
                    "acf.read-only",
                    t,
                    format!("the installed plugins can't read `{t}`, so this file is read-only"),
                )
            })
            .collect()
    }
}

impl ConceptFile {
    /// This file with the blocks of each mounted ACF added under its qualifier: block `id` of
    /// the ACF mounted as `q` becomes `q/id`, and its links to blocks of its own file are
    /// qualified the same way (the Lean `SystemGraph.rename`, then `union`:
    /// `proofs/PatchWorkProofs/Mount.lean`). Roots are this file's. A mounted file's own
    /// qualified links are left as they are (mounts do not nest).
    pub fn compose(&self, mounts: &BTreeMap<String, ConceptFile>) -> ConceptFile {
        let mut blocks = self.blocks.clone();
        for (q, file) in mounts {
            let local: HashSet<&str> = file.blocks.iter().map(|b| b.id.as_str()).collect();
            let name = |id: &str| {
                if local.contains(id) {
                    format!("{q}{QUALIFIER}{id}")
                } else {
                    id.to_owned()
                }
            };
            blocks.extend(file.blocks.iter().map(|b| {
                Block {
                    id: name(&b.id),
                    links: b
                        .links
                        .iter()
                        .map(|(l, ts)| (l.clone(), ts.iter().map(|t| name(t)).collect()))
                        .collect(),
                    ..b.clone()
                }
            }));
        }
        ConceptFile {
            schema_version: self.schema_version,
            roots: self.roots.clone(),
            blocks,
        }
    }

    /// [`validate`](Self::validate) for a file whose links reach into mounted ACFs: the rules run
    /// on the composition, and report on this file's blocks only (each mounted ACF is checked on
    /// its own, which `union_wellFormed` says is enough). A link into a mount that is not given
    /// is `acf.mount-known`; local block ids may not contain the qualifier
    /// (`block.id-unqualified`).
    pub fn validate_mounted(
        &self,
        reg: &Registry,
        mounts: &BTreeMap<String, ConceptFile>,
    ) -> Vec<Diagnostic> {
        let mut d = Vec::new();
        for b in &self.blocks {
            if b.id.contains(QUALIFIER) {
                d.push(diag(
                    "block.id-unqualified",
                    &b.id,
                    format!("a block id may not contain `{QUALIFIER}`, which names a mounted ACF"),
                ));
            }
            for t in b.links.values().flatten() {
                if let Some(q) = qualifier(t).filter(|q| !mounts.contains_key(*q)) {
                    d.push(diag(
                        "acf.mount-known",
                        &b.id,
                        format!(
                            "`{t}` names the mount `{q}`, which this Work Space does not mount"
                        ),
                    ));
                }
            }
        }
        let unknown: HashSet<&str> = self
            .qualifiers()
            .into_iter()
            .filter(|q| !mounts.contains_key(*q))
            .collect();
        let local: HashSet<&str> = self.blocks.iter().map(|b| b.id.as_str()).collect();
        d.extend(
            self.compose(mounts)
                .validate(reg)
                .into_iter()
                .filter(|x| x.subject == "acf" || local.contains(x.subject.as_str()))
                // A link into an unknown mount is reported once, as `acf.mount-known`.
                .filter(|x| {
                    !(x.rule == "block.link-target-exists"
                        && unknown
                            .iter()
                            .any(|q| x.message.contains(&format!("`{q}{QUALIFIER}"))))
                }),
        );
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two Systems in each of two "repositories", and a Work Space file whose Stitch joins a
    /// System of one to a System of the other through an Endpoint the second owns.
    fn mounted() -> (Registry, BTreeMap<String, ConceptFile>) {
        let pack: crate::registry::BlockPack = serde_json::from_str(
            r#"{"namespace":"a","types":[
                {"id":"sys","title":"S","links":[
                  {"label":"endpoints","kind":"child","targets":["a.ep"],"role":"forward","delete":"owned"}]},
                {"id":"ep","title":"E"},
                {"id":"st","title":"T","links":[
                  {"label":"systems","kind":"side","targets":["a.sys"],"role":"back","delete":"back","required":true,"crossing":"sides"},
                  {"label":"endpoints","kind":"reference","targets":["a.ep"],"role":"back","delete":"back","crossing":"via"}]}]}"#,
        )
        .unwrap();
        let (reg, diags) = Registry::build([("p".to_owned(), pack)]);
        assert!(diags.is_empty(), "{diags:?}");
        let file = |json: &str| -> ConceptFile { serde_json::from_str(json).unwrap() };
        let mut mounts = BTreeMap::new();
        mounts.insert(
            "host".to_owned(),
            file(r#"{"schemaVersion":1,"roots":["h"],"blocks":[
                {"id":"h","type":"a.sys","links":{"endpoints":["h.api"]}},{"id":"h.api","type":"a.ep"}]}"#),
        );
        mounts.insert(
            "plug".to_owned(),
            file(r#"{"schemaVersion":1,"roots":["p"],"blocks":[{"id":"p","type":"a.sys"}]}"#),
        );
        (reg, mounts)
    }

    #[test]
    fn a_stitch_between_mounted_acfs_is_checked_like_one_inside_a_file() {
        let (reg, mounts) = mounted();
        let ws = |blocks: &str| -> ConceptFile {
            serde_json::from_str(&format!(r#"{{"schemaVersion":1,"blocks":[{blocks}]}}"#)).unwrap()
        };
        let good = ws(
            r#"{"id":"x","type":"a.st","links":{"systems":["plug/p","host/h"],"endpoints":["host/h.api"]}}"#,
        );
        assert_eq!(good.qualifiers(), ["host", "plug"]);
        let d = good.validate_mounted(&reg, &mounts);
        assert!(d.is_empty(), "{d:?}");
        let composed = good.compose(&mounts);
        assert!(composed
            .blocks
            .iter()
            .any(|b| b.id == "host/h" && b.links["endpoints"] == ["host/h.api"]));

        // The Endpoint must belong to one of the Stitch's two Systems, across files too.
        let wrong = ws(
            r#"{"id":"x","type":"a.st","links":{"systems":["plug/p","plug/p2"],"endpoints":["host/h.api"]}}"#,
        );
        let rules: Vec<_> = wrong
            .validate_mounted(&reg, &mounts)
            .into_iter()
            .map(|d| d.rule)
            .collect();
        assert!(rules.contains(&"block.link-target-exists"), "{rules:?}");
        assert!(rules.contains(&"block.crossing-via-owned"), "{rules:?}");

        // An unknown mount is named once; ids may not contain the qualifier.
        let unknown = ws(r#"{"id":"a/b","type":"a.st","links":{"systems":["nope/p","host/h"]}}"#);
        let d = unknown.validate_mounted(&reg, &mounts);
        let rules: Vec<_> = d.iter().map(|d| d.rule).collect();
        assert_eq!(
            rules.iter().filter(|r| **r == "acf.mount-known").count(),
            1,
            "{d:?}"
        );
        assert!(rules.contains(&"block.id-unqualified"));
        assert!(!rules.contains(&"block.link-target-exists"), "{d:?}");
    }

    fn doc(json: &str) -> ConceptFile {
        serde_json::from_str(json).unwrap()
    }

    fn rules(json: &str) -> Vec<&'static str> {
        doc(json)
            .validate(&Registry::with_core())
            .into_iter()
            .map(|d| d.rule)
            .collect()
    }

    #[test]
    fn abstract_blocks_map_free_form_concepts() {
        let r = rules(
            r#"{"schemaVersion":1,"roots":["a"],"blocks":[
                {"id":"a","type":"core.abstract","name":"Billing","fields":{"anything":[1,2]},"links":{"children":["b"]}},
                {"id":"b","type":"core.abstract","name":"Invoices"}]}"#,
        );
        assert!(r.is_empty(), "{r:?}");
    }

    #[test]
    fn closed_types_reject_undeclared_fields_and_missing_required() {
        let r = rules(
            r#"{"schemaVersion":1,"blocks":[{"id":"f","type":"core.file","fields":{"size":3}}]}"#,
        );
        assert!(r.contains(&"block.required-field"));
        assert!(r.contains(&"block.field-declared"));
    }

    #[test]
    fn link_target_types_are_enforced() {
        let r = rules(
            r#"{"schemaVersion":1,"blocks":[
                {"id":"w","type":"core.workspace","links":{"roots":["f"]}},
                {"id":"f","type":"core.file","fields":{"path":"x"}}]}"#,
        );
        assert_eq!(r, vec!["block.link-target-type"]);
    }

    fn stitch_registry() -> Registry {
        let pack: crate::registry::BlockPack = serde_json::from_str(
            r#"{"namespace":"a","types":[
                {"id":"sys","title":"S"},
                {"id":"st","title":"T","distinctLinks":[["owner","caller"]],"links":[
                  {"label":"owner","kind":"stitch","targets":["a.sys"],"role":"back","delete":"back","cardinality":"one","required":true},
                  {"label":"caller","kind":"stitch","targets":["a.sys"],"role":"back","delete":"back","cardinality":"one","required":true}]}]}"#,
        )
        .unwrap();
        let (reg, diags) = Registry::build([("p".to_owned(), pack)]);
        assert!(diags.is_empty(), "{diags:?}");
        reg
    }

    #[test]
    fn required_and_distinct_links_are_enforced() {
        let reg = stitch_registry();
        let rules = |json: &str| -> Vec<&'static str> {
            doc(json)
                .validate(&reg)
                .into_iter()
                .map(|d| d.rule)
                .collect()
        };
        let ok = rules(
            r#"{"schemaVersion":1,"blocks":[{"id":"x","type":"a.sys"},{"id":"y","type":"a.sys"},
                {"id":"s","type":"a.st","links":{"owner":["x"],"caller":["y"]}}]}"#,
        );
        assert!(ok.is_empty(), "{ok:?}");
        let missing = rules(
            r#"{"schemaVersion":1,"blocks":[{"id":"x","type":"a.sys"},
                {"id":"s","type":"a.st","links":{"owner":["x"]}}]}"#,
        );
        assert_eq!(missing, ["block.required-link"]);
        let same = rules(
            r#"{"schemaVersion":1,"blocks":[{"id":"x","type":"a.sys"},
                {"id":"s","type":"a.st","links":{"owner":["x"],"caller":["x"]}}]}"#,
        );
        assert_eq!(same, ["block.links-distinct"]);
    }

    #[test]
    fn crossings_join_two_sides_through_items_they_own_once_per_pair() {
        let pack: crate::registry::BlockPack = serde_json::from_str(
            r#"{"namespace":"a","types":[
                {"id":"ep","title":"E"},
                {"id":"sys","title":"S","links":[
                  {"label":"endpoints","kind":"child","targets":["a.ep"],"role":"forward","delete":"owned"}]},
                {"id":"st","title":"T","links":[
                  {"label":"systems","kind":"side","targets":["a.sys"],"role":"back","delete":"back","required":true,"crossing":"sides"},
                  {"label":"endpoints","kind":"reference","targets":["a.ep"],"role":"back","delete":"back","crossing":"via"}]}]}"#,
        )
        .unwrap();
        let (reg, diags) = Registry::build([("p".to_owned(), pack)]);
        assert!(diags.is_empty(), "{diags:?}");
        let rules = |blocks: &str| -> Vec<&'static str> {
            doc(&format!(
                r#"{{"schemaVersion":1,"blocks":[
                {{"id":"x","type":"a.sys","links":{{"endpoints":["ex"]}}}},{{"id":"ex","type":"a.ep"}},
                {{"id":"y","type":"a.sys","links":{{"endpoints":["ey"]}}}},{{"id":"ey","type":"a.ep"}},
                {{"id":"z","type":"a.sys","links":{{"endpoints":["ez"]}}}},{{"id":"ez","type":"a.ep"}},{blocks}]}}"#
            ))
            .validate(&reg)
            .into_iter()
            .map(|d| d.rule)
            .collect()
        };
        let ok = rules(
            r#"{"id":"s","type":"a.st","links":{"systems":["x","y"],"endpoints":["ex","ey"]}}"#,
        );
        assert!(ok.is_empty(), "{ok:?}");
        assert_eq!(
            rules(r#"{"id":"s","type":"a.st","links":{"systems":["x","x"]}}"#),
            ["block.crossing-two-sides"]
        );
        assert_eq!(
            rules(r#"{"id":"s","type":"a.st","links":{"systems":["x","y"],"endpoints":["ez"]}}"#),
            ["block.crossing-via-owned"]
        );
        assert_eq!(
            rules(
                r#"{"id":"s","type":"a.st","links":{"systems":["x","y"]}},
                   {"id":"t","type":"a.st","links":{"systems":["y","x"]}}"#
            ),
            ["block.crossing-unique"]
        );
    }

    #[test]
    fn ownership_must_be_a_forest() {
        let r = rules(
            r#"{"schemaVersion":1,"blocks":[
                {"id":"a","type":"core.abstract","links":{"children":["b"]}},
                {"id":"b","type":"core.abstract","links":{"children":["a"]}}]}"#,
        );
        assert!(r.contains(&"block.tree-acyclic"));

        let r = rules(
            r#"{"schemaVersion":1,"blocks":[
                {"id":"a","type":"core.abstract","links":{"children":["c"]}},
                {"id":"b","type":"core.abstract","links":{"children":["c"]}},
                {"id":"c","type":"core.abstract"}]}"#,
        );
        assert_eq!(r, vec!["block.single-owner"]);
    }

    #[test]
    fn owner_slots_own_without_placing() {
        // Nif Skope's Ref / Ptr: `subsystems` and `includes` place, `owner` owns.
        let pack: crate::registry::BlockPack = serde_json::from_str(
            r#"{"namespace":"a","types":[
                {"id":"sys","title":"S","links":[
                  {"label":"subsystems","kind":"child","targets":["a.sys","a.grp"],"role":"forward","delete":"back"},
                  {"label":"owner","kind":"owner","targets":["a.sys"],"role":"back","delete":"back","cardinality":"one","owner":true}]},
                {"id":"grp","title":"G","links":[
                  {"label":"includes","kind":"child","targets":["a.sys"],"role":"forward","delete":"back"},
                  {"label":"owner","kind":"owner","targets":["a.sys"],"role":"back","delete":"back","cardinality":"one","owner":true}]}]}"#,
        )
        .unwrap();
        let (reg, diags) = Registry::build([("p".to_owned(), pack)]);
        assert!(diags.is_empty(), "{diags:?}");
        let check = |blocks: &str| -> Vec<&'static str> {
            doc(&format!(r#"{{"schemaVersion":1,"blocks":[{blocks}]}}"#))
                .validate(&reg)
                .into_iter()
                .map(|d| d.rule)
                .collect()
        };
        // Root places a Group, the Group places `a`; the root owns both.
        let ok = r#"{"id":"r","type":"a.sys","links":{"subsystems":["g"]}},
                    {"id":"g","type":"a.grp","links":{"includes":["a"],"owner":["r"]}},
                    {"id":"a","type":"a.sys","links":{"owner":["r"]}}"#;
        assert!(check(ok).is_empty(), "{:?}", check(ok));
        let d = doc(&format!(r#"{{"schemaVersion":1,"blocks":[{ok}]}}"#))
            .document(&reg)
            .unwrap();
        let owners = owners(&reg, &d);
        assert_eq!(owners.get("a"), Some(&"r"), "placement in `g` owns nothing");
        assert_eq!(owners.get("g"), Some(&"r"));
        // Owned by a block it is not placed under.
        assert_eq!(
            check(
                r#"{"id":"r","type":"a.sys"},
                   {"id":"a","type":"a.sys","links":{"owner":["r"]}}"#
            ),
            ["block.owner-placed"]
        );
        // Owners in a loop.
        assert!(check(
            r#"{"id":"a","type":"a.sys","links":{"owner":["b"],"subsystems":["b"]}},
               {"id":"b","type":"a.sys","links":{"owner":["a"]}}"#
        )
        .contains(&"block.owner-acyclic"));
    }
}

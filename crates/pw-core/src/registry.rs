//! Block type registry — the data-driven successor of Nif Kit's static
//! `registry::KINDS`. Types come from block type packs (`schemas/block-pack.schema.json`)
//! shipped by plugins; the registry is still the single authority for walking links.
//!
//! Contract: `docs/contracts/block-model.md`. Diagnostic `rule` ids below are quoted there.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use schemars::JsonSchema;

use crate::document::PwDocument;
use crate::view::{BlockRef, ValueRef};
use serde::{Deserialize, Serialize};

/// Namespace reserved for the built-in base types.
pub const CORE_NAMESPACE: &str = "core";
/// The free-form type: open fields, for a concept nobody has modelled yet.
pub const ABSTRACT: &str = "core.abstract";
/// As a link target or a profile's type: any block.
pub const ANY: &str = "*";
/// The base of note blocks (Summary, Intent, Reason, a plugin's own kinds).
pub const NOTE: &str = "core.note";
/// A label applied by a block's `tags` link.
pub const TAG: &str = "core.tag";
/// The link a block holds its notes through (a common member).
pub const NOTES: &str = "notes";
/// The link a block applies tags through (a common member).
pub const TAGS: &str = "tags";

const CORE_PACK: &str = include_str!("core-blocks.json");

/// The exact bytes of the built-in block type pack, for its identity in binary ACFs (ADR 0019).
pub fn core_pack_bytes() -> &'static [u8] {
    CORE_PACK.as_bytes()
}

/// A set of block types declared by one plugin component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlockPack {
    /// Prefix of every type id in the pack: `<namespace>.<type id>`.
    pub namespace: String,
    #[serde(default)]
    pub types: Vec<BlockTypeDecl>,
    /// Registry-resolved presentation and classification for existing types (ADR 0024).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub templates: Vec<TemplateDecl>,
}

/// A **template** (ADR 0024): presentation and classification for an existing block type. A
/// block keeps its base `type` and the template's id, and nothing else is copied into the ACF,
/// so a changed label needs no rewrite. It can only set tags and labels on what its base has: a
/// new field or link slot is a real type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TemplateDecl {
    /// Local id; the registered id is `<namespace>.<id>`, shared with the pack's type ids.
    pub id: String,
    /// Permanent number within the pack's templates (ADR 0019): a binary ACF records it, so a
    /// fact carries a number instead of a tag link. Required for plugins' packs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    /// Qualified id of the existing type this classifies, in any pack.
    pub base: String,
    /// What it's called: replaces the base type's title wherever a block is shown.
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// What it means to a check: read by CLI, MCP, scripts and render plugins alike.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Label overrides for members its base already has (`template.label-member`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// How it reads on its block, on a template of a note kind (`type.show-note`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show: Option<NoteShow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BlockTypeDecl {
    /// Local id; the registered id is `<namespace>.<id>`.
    pub id: String,
    /// Permanent number within the pack (ADR 0019): a binary ACF names this type by it, so it
    /// keeps its meaning forever (`pw_core::ledger`). Required for plugins' packs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Block type tags (ADR 0031): compile-time names this type also counts as. A tag promises no
    /// fields. Every type also carries its own id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Accept fields that are not declared.
    #[serde(default, skip_serializing_if = "is_false")]
    pub open_fields: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldDecl>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkDecl>,
    /// Groups of `one`-cardinality links whose targets must all differ on a block.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub distinct_links: Vec<Vec<String>>,
    /// The Concept Tree's Simple mode abstracts blocks of this type away (Nif Kit's
    /// `concealSupporting`, as for material blocks): no row of their own, their forward-link
    /// children shown in their place. Full mode shows them.
    #[serde(default, skip_serializing_if = "is_false")]
    pub conceal_in_simple: bool,
    /// A **predicate** (ADR 0021): its blocks are facts an analysis derives and the fact
    /// catalogue publishes, never claims anyone authors. A claims file holding one is invalid
    /// (`block.predicate-authored`), so no edit authors one and no view of a claims file shows
    /// one; fact segments are checked by the same schema and link rules. It classifies, never
    /// authorizes: a fact is visible only once the publisher admits it. Part of the effective
    /// descriptor.
    #[serde(default, skip_serializing_if = "is_false")]
    pub predicate: bool,
    /// A predicate's key fields: with its type and its scope (root and tier) they are a fact's
    /// logical identity, which survives re-encoding and compaction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub key: Vec<String>,
    /// How a person's edit of this type's blocks lands (ADR 0022 D12): `direct`, written at once
    /// even in influence mode (context with no structural implication, such as notes), or
    /// `influence` (the default), held as a pending proposal. Behaviour, not interpretation: not part of the effective descriptor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<EditMode>,
    /// How a note kind reads on its block: only a note kind may declare it (`type.show-note`).
    /// Presentation, not interpretation: not part of the
    /// effective descriptor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show: Option<NoteShow>,
}

/// Whether a link's target order means anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum LinkOrdering {
    #[default]
    Sequence,
    Set,
}

impl LinkOrdering {
    fn is_sequence(&self) -> bool {
        *self == LinkOrdering::Sequence
    }
}

/// How a note kind reads on its block. Plugin data, so a new kind needs no change in any view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum NoteShow {
    /// Read first, at the top of its block.
    Glance,
    /// Work left to do: counted on its block and on what holds that block.
    Work,
    /// Points at something else, which is what it opens.
    Pointer,
    /// Listed on its block.
    #[default]
    Row,
}

/// How a field of a note reads on its row (`field.present-type`). A field with none shows as a
/// labelled line, so a new field of a new kind is never lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum FieldPresent {
    /// What the row says (`string`).
    Text,
    /// A short state on the row (`string`).
    Chip,
    /// Selectors of where to look: `root:path#item`, `path#item`, `rust:path` (`string` or
    /// `stringList`).
    Locators,
    /// A document the row opens, as `root:path#anchor` or `path#anchor` (`string`).
    Doc,
    /// Bookkeeping: only in the note's own details.
    Hidden,
}

/// How a person's edit lands (ADR 0022 D12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum EditMode {
    /// Written at once.
    Direct,
    /// Held as a pending influence proposal until applied.
    Influence,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FieldDecl {
    pub name: String,
    /// Permanent member number within the declaring type (ADR 0019), shared with its links.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    #[serde(rename = "type")]
    pub ty: FieldType,
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// What the code system reads this field as (phase C6 of `ide-canvas-and-acf-plugin.md`):
    /// core code finds claims, symbols, packages, lifecycle and contracts by role, never by
    /// field name. At most one field per role on a type (inherited included).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<FieldRole>,
    /// How the field reads on a note's row. Presentation, not interpretation: not part of the
    /// effective descriptor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub present: Option<FieldPresent>,
}

/// A field's role for the code system (mapping, membership, crossings, islands, isolation
/// builds, impact, contracts), declared by the block type pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum FieldRole {
    /// Globs of the code the block claims (`stringList`): code membership.
    Code,
    /// The code symbol the block names (`string`), e.g. an endpoint's function.
    Symbol,
    /// Ecosystem-qualified packages outside the Work Space the block stands for
    /// (`stringList`, e.g. `cargo:serde`): an external system.
    Packages,
    /// Lifecycle (`string`): the value `planned` means it is not built yet, so its code and
    /// symbol are not expected to exist.
    Lifecycle,
    /// Ids of architecture contracts on the block (`stringList`).
    Contracts,
}

impl FieldRole {
    pub const ALL: [FieldRole; 5] = [
        FieldRole::Code,
        FieldRole::Symbol,
        FieldRole::Packages,
        FieldRole::Lifecycle,
        FieldRole::Contracts,
    ];

    /// The field type a field of this role must have.
    pub fn field_type(self) -> FieldType {
        match self {
            FieldRole::Symbol | FieldRole::Lifecycle => FieldType::String,
            FieldRole::Code | FieldRole::Packages | FieldRole::Contracts => FieldType::StringList,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum FieldType {
    String,
    Int,
    Float,
    Bool,
    StringList,
    Json,
}

/// A link field (Nif Kit `LinkField`). Links are values on the source block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkDecl {
    pub label: String,
    /// Permanent member number within the declaring type (ADR 0019), shared with its fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u32>,
    /// Edge class for UI and walks: `child`, `stitch`, `call`, `reference`, `controlFlow`, `dataFlow`, ...
    pub kind: String,
    /// What it may target: block types or block type tags, matched by a block's type tags, or
    /// [`ANY`].
    pub targets: Vec<String>,
    pub role: Role,
    pub delete: DeletePolicy,
    #[serde(default)]
    pub cardinality: Cardinality,
    /// Whether target order means anything.
    #[serde(default, skip_serializing_if = "LinkOrdering::is_sequence")]
    pub ordering: LinkOrdering,
    /// Every block of the type must set this link to at least one target.
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
    /// Marks a crossing (ADR 0013): a block that connects two blocks (`sides`, e.g. a Stitch's
    /// two Systems) through items they own (`via`, e.g. its Endpoints). Each `via` item is owned
    /// by one side, its provider; the other side is its consumer. Isolation classifies each
    /// direction against an island (ADR 0005).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crossing: Option<CrossingRole>,
    /// Block Details shows this link's targets inline: each row expands in place to the
    /// target's values and its own Connections (Nif Kit's Extra Data).
    #[serde(default, skip_serializing_if = "is_false")]
    pub inline: bool,
    /// The name of this link seen from its targets: how Block Details titles the blocks that
    /// link to a block through it (`subsystems` → `Placed under`, `owner` → `Owns`, `includes` → `In groups`). Without
    /// one, Nif Kit's `Referenced by`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incoming: Option<String>,
    /// The **owner slot** (Nif Skope's `Ptr`): a back link to the one block that owns this
    /// one. Ownership without placement: where a block shows in the tree (its forward links,
    /// e.g. a Group's `includes`) is for people; who owns it (scope, isolation, delete) is
    /// this slot. Role `back`, cardinality `one`, at most one per type.
    #[serde(default, skip_serializing_if = "is_false")]
    pub owner: bool,
    /// `direct` on a reference link (`role: back`, not owned, not an owner slot, no crossing
    /// role) lets a person apply or remove it at once, as a tag is (ADR 0022 D12); every other
    /// link is structure and always an influence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<EditMode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum CrossingRole {
    /// The two blocks the crossing connects (cardinality `many`; a block names exactly two).
    Sides,
    /// The items the crossing goes through, each owned by one of the sides.
    Via,
}

/// Forward links build the tree; back links are navigational only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Forward,
    Back,
}

/// `owned`: target is deleted with the source. `back`: only the link is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum DeletePolicy {
    Owned,
    Back,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Cardinality {
    One,
    #[default]
    Many,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// A problem with one pack (`subject` = plugin id) or one document block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub rule: &'static str,
    pub subject: String,
    pub message: String,
}

pub(crate) fn diag(
    rule: &'static str,
    subject: impl Into<String>,
    message: impl Into<String>,
) -> Diagnostic {
    Diagnostic {
        rule,
        subject: subject.into(),
        message: message.into(),
    }
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredType {
    /// Qualified id.
    pub id: String,
    /// Plugin that declared it (`core` for built-ins).
    pub plugin: String,
    pub decl: BlockTypeDecl,
}

/// A template as registered: its qualified id and the plugin that declared it.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredTemplate {
    /// Qualified id.
    pub id: String,
    pub plugin: String,
    pub decl: TemplateDecl,
}

/// What a block's template says about it: read this, never the base type, to classify a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Classification<'r> {
    /// The block names no template: its type says what it is.
    Untemplated,
    /// The template's tags.
    Resolved(&'r [String]),
    /// The template isn't registered, so whether it carried semantics can't be said: never read
    /// as the base type, and never as "not a struct".
    Unresolved,
}

/// The common members (ADR 0031): the format's, on every block, in identity order.
pub fn common_links() -> &'static [LinkDecl] {
    static LINKS: std::sync::OnceLock<Vec<LinkDecl>> = std::sync::OnceLock::new();
    LINKS.get_or_init(|| serde_json::from_str(COMMON_LINKS).expect("the common members are valid"))
}

const COMMON_LINKS: &str = r#"[
    { "label": "children", "number": 1, "kind": "child", "targets": ["*"], "role": "forward", "delete": "owned", "incoming": "Parent" },
    { "label": "references", "number": 2, "kind": "reference", "targets": ["*"], "role": "back", "delete": "back", "incoming": "Referenced by" },
    { "label": "notes", "number": 3, "kind": "note", "targets": ["core.note"], "role": "forward", "delete": "owned", "inline": true, "incoming": "Note on" },
    { "label": "tags", "number": 4, "kind": "reference", "targets": ["core.tag"], "role": "back", "delete": "back", "edit": "direct", "incoming": "Tagged" }
]"#;

/// A registered type's place in the registry: found by reading an array, never by hashing. Good for
/// the process, since a plugin session starts only at boot, and never stored: files and script
/// headers name a type by its id.
pub type TypeIx = u32;

/// A block type tag's place in the registry, as good and as unstored as a [`TypeIx`].
pub type TagIx = u32;

#[derive(Debug, Clone)]
pub struct Registry {
    /// Sorted by id.
    types: Vec<RegisteredType>,
    by_id: HashMap<String, TypeIx>,
    tags: HashMap<String, TagIx>,
    /// `type_tags[ix]` is type `ix`'s tags, sorted.
    type_tags: Vec<Box<[TagIx]>>,
    /// See [`Registry::index_check`].
    index_check: u64,
    templates: BTreeMap<String, RegisteredTemplate>,
    namespaces: BTreeMap<String, String>,
}

impl Registry {
    /// A registry holding only the built-in `core.*` types.
    pub fn with_core() -> Self {
        let pack: BlockPack = serde_json::from_str(CORE_PACK).expect("core-blocks.json is valid");
        let mut reg = Registry {
            types: Vec::new(),
            by_id: HashMap::new(),
            tags: HashMap::new(),
            type_tags: Vec::new(),
            index_check: 0,
            templates: BTreeMap::new(),
            namespaces: BTreeMap::new(),
        };
        let diags = reg.try_add(CORE_NAMESPACE, &pack, true);
        assert!(diags.is_empty(), "core-blocks.json is invalid: {diags:?}");
        reg
    }

    /// A registry that holds nothing.
    pub fn empty() -> Self {
        Registry {
            types: Vec::new(),
            by_id: HashMap::new(),
            tags: HashMap::new(),
            type_tags: Vec::new(),
            index_check: 0,
            templates: BTreeMap::new(),
            namespaces: BTreeMap::new(),
        }
    }

    /// Core types plus every pack that validates. Packs may reference each other's types in
    /// any order; a pack whose references never resolve, or that is invalid, is rejected as a
    /// whole and reported, and the other packs still load (Nif Kit per-plugin diagnostics).
    pub fn build(packs: impl IntoIterator<Item = (String, BlockPack)>) -> (Self, Vec<Diagnostic>) {
        let mut reg = Self::with_core();
        let mut pending: Vec<(String, BlockPack)> = packs.into_iter().collect();
        let mut diags = Vec::new();
        loop {
            let before = pending.len();
            let mut still = Vec::new();
            for (plugin, pack) in pending {
                if reg.unresolved_refs(&pack).is_empty() {
                    diags.extend(reg.try_add(&plugin, &pack, false));
                } else {
                    still.push((plugin, pack));
                }
            }
            pending = still;
            if pending.is_empty() || pending.len() == before {
                break;
            }
        }
        for (plugin, pack) in pending {
            let missing: Vec<_> = reg.unresolved_refs(&pack).into_iter().collect();
            diags.push(diag(
                "pack.references-resolve",
                plugin,
                format!(
                    "pack `{}` references unknown types: {}",
                    pack.namespace,
                    missing.join(", ")
                ),
            ));
        }
        (reg, diags)
    }

    pub fn get(&self, id: &str) -> Option<&RegisteredType> {
        self.by_id.get(id).map(|i| &self.types[*i as usize])
    }

    pub fn types(&self) -> impl Iterator<Item = &RegisteredType> {
        self.types.iter()
    }

    /// Where the type `id` sits: resolve a name once, then keep the index.
    pub fn ix(&self, id: &str) -> Option<TypeIx> {
        self.by_id.get(id).copied()
    }

    /// The type at `ix`.
    pub fn at(&self, ix: TypeIx) -> &RegisteredType {
        &self.types[ix as usize]
    }

    /// Keep `types` sorted and `by_id` right after a change.
    fn reindex(&mut self) {
        self.types.sort_by(|a, b| a.id.cmp(&b.id));
        self.by_id = (self.types.iter().enumerate())
            .map(|(i, t)| (t.id.clone(), i as TypeIx))
            .collect();
        let names = self.types.iter().flat_map(|t| &t.decl.tags);
        let names: BTreeSet<&String> = names.collect();
        self.tags = (names.iter().enumerate())
            .map(|(i, n)| ((*n).clone(), i as TagIx))
            .collect();
        self.type_tags = (self.types.iter())
            .map(|t| {
                let mut of: Vec<TagIx> = t.decl.tags.iter().map(|n| self.tags[n]).collect();
                of.sort_unstable();
                of.into_boxed_slice()
            })
            .collect();
        let ids = self.types.iter().map(|t| t.id.as_str());
        let tags = names.iter().map(|n| n.as_str());
        self.index_check = ids.chain(tags).fold(0xcbf2_9ce4_8422_2325, |h, s| {
            (h ^ crate::strings::hash(s)).wrapping_mul(0x0000_0100_0000_01b3)
        });
    }

    /// A number for what every [`TypeIx`] and [`TagIx`] means: two registries with equal numbers
    /// agree on all of them, so a library's copy of the host's can be trusted with its indices.
    pub fn index_check(&self) -> u64 {
        self.index_check
    }

    /// Where the block type tag `name` sits: resolve a name once, then keep the index.
    pub fn tag_ix(&self, name: &str) -> Option<TagIx> {
        self.tags.get(name).copied()
    }

    /// Whether the type at `ix` carries the tag at `tag`.
    pub fn has_tag(&self, ix: TypeIx, tag: TagIx) -> bool {
        self.type_tags[ix as usize].binary_search(&tag).is_ok()
    }

    pub fn template(&self, id: &str) -> Option<&RegisteredTemplate> {
        self.templates.get(id)
    }

    pub fn templates(&self) -> impl Iterator<Item = &RegisteredTemplate> {
        self.templates.values()
    }

    /// What a block naming `template` is, by the registry alone.
    pub fn classification<'r>(&'r self, template: Option<&str>) -> Classification<'r> {
        match template {
            None => Classification::Untemplated,
            Some(t) => self.template(t).map_or(Classification::Unresolved, |r| {
                Classification::Resolved(&r.decl.tags)
            }),
        }
    }

    /// A template's base and member labels: what a document's label lists are laid out from.
    pub fn labels_of(&self, id: &str) -> Option<(&str, &BTreeMap<String, String>)> {
        let t = self.template(id)?;
        Some((t.decl.base.as_str(), &t.decl.labels))
    }

    /// How a block is shown: its template's label, else its type's title, else its type's id. A
    /// missing template falls back to the base type; presentation is never an error.
    pub fn label<'a>(&'a self, b: BlockRef<'a>) -> &'a str {
        b.template
            .and_then(|t| self.template(t))
            .map(|t| t.decl.label.as_str())
            .or_else(|| self.get(b.ty).map(|t| t.decl.title.as_str()))
            .unwrap_or(b.ty)
    }

    /// The block type tags `id` declares. Its own id counts too: see [`matches`](Self::matches).
    pub fn tags_of(&self, id: &str) -> &[String] {
        self.get(id).map_or(&[], |t| t.decl.tags.as_slice())
    }

    /// Whether type `id` matches `name`: `name` is [`ANY`], the type itself or one of its block
    /// type tags. A type no registry holds matches nothing. Classification only: a tag promises no
    /// fields (ADR 0031).
    pub fn matches(&self, id: &str, name: &str) -> bool {
        let Some(ix) = self.ix(id) else {
            return false;
        };
        name == ANY || id == name || self.tag_ix(name).is_some_and(|t| self.has_tag(ix, t))
    }

    /// Whether a block matches `name`: its type's tags plus its template's. A missing template
    /// adds nothing, so a false answer on such a block may mean unknown.
    pub fn matches_block(&self, ty: &str, template: Option<&str>, name: &str) -> bool {
        self.matches(ty, name)
            || template
                .and_then(|t| self.template(t))
                .is_some_and(|t| t.id == name || t.decl.tags.iter().any(|x| x == name))
    }

    /// Whether any type or template carries `name` as a block type tag.
    pub fn tag_exists(&self, name: &str) -> bool {
        self.types
            .iter()
            .any(|t| t.decl.tags.iter().any(|x| x == name))
            || self
                .templates
                .values()
                .any(|t| t.decl.tags.iter().any(|x| x == name))
    }

    /// Whether the Concept Tree's Simple mode conceals blocks of type `id`.
    pub fn conceals_in_simple(&self, id: &str) -> bool {
        self.get(id).is_some_and(|rt| rt.decl.conceal_in_simple)
    }

    /// Whether blocks of type `id` are context on other blocks (notes, tags): shown as rows on
    /// their block, never as nodes of a graph.
    pub fn is_context(&self, id: &str) -> bool {
        self.matches(id, NOTE) || self.matches(id, TAG)
    }

    /// How a block reads as a note: its template's `show`, else its type's, by default a row.
    /// `None` when it is not a note kind.
    pub fn note_show(&self, ty: &str, template: Option<&str>) -> Option<NoteShow> {
        if !self.matches(ty, NOTE) {
            return None;
        }
        let declared = template
            .and_then(|t| self.template(t))
            .and_then(|t| t.decl.show);
        Some(
            declared
                .or_else(|| self.get(ty).and_then(|t| t.decl.show))
                .unwrap_or_default(),
        )
    }

    /// The type and template a new note of qualified `kind` is made of: a template of a note type,
    /// or a note type itself. `None` when `kind` is neither.
    pub fn note_kind(&self, kind: &str) -> Option<(&str, Option<&str>)> {
        if let Some(t) = self.template(kind) {
            return self
                .matches(&t.decl.base, NOTE)
                .then_some((t.decl.base.as_str(), Some(t.id.as_str())));
        }
        let t = self.get(kind)?;
        self.matches(kind, NOTE).then_some((t.id.as_str(), None))
    }

    /// Whether `id` is a predicate: its blocks are facts.
    pub fn is_predicate(&self, id: &str) -> bool {
        self.get(id).is_some_and(|rt| rt.decl.predicate)
    }

    /// How a person's edit of a block of type `id` lands: its declaration, else influence. An
    /// unregistered type is an influence.
    pub fn edit_mode(&self, id: &str) -> EditMode {
        self.get(id)
            .and_then(|rt| rt.decl.edit)
            .unwrap_or(EditMode::Influence)
    }

    /// How a person's change of link `label` on a block of type `id` lands: direct only when
    /// the link declares it (a reference link, by the pack rules).
    pub fn link_edit_mode(&self, id: &str, label: &str) -> EditMode {
        self.link(id, label)
            .and_then(|l| l.edit)
            .unwrap_or(EditMode::Influence)
    }

    /// A predicate's key fields.
    pub fn predicate_key(&self, id: &str) -> &[String] {
        self.get(id).map_or(&[], |rt| rt.decl.key.as_slice())
    }

    /// The links of `id`: the common members, then its own. A type no registry holds has none.
    pub fn links(&self, id: &str) -> Vec<&LinkDecl> {
        self.get(id).map_or(vec![], |t| {
            common_links().iter().chain(&t.decl.links).collect()
        })
    }

    /// The links block `b` may have: only the common ones if its type is locked, since the
    /// installed definition doesn't apply (ADR 0034).
    pub fn links_of(&self, b: BlockRef<'_>) -> Vec<&LinkDecl> {
        if b.doc.is_locked(b.ix) {
            return common_links().iter().collect();
        }
        self.links(b.ty)
    }

    /// The owner slot of type `id`, if it has one.
    pub fn owner_slot(&self, id: &str) -> Option<&LinkDecl> {
        self.links(id).into_iter().find(|l| l.owner)
    }

    pub fn link(&self, id: &str, label: &str) -> Option<&LinkDecl> {
        self.links(id).into_iter().find(|l| l.label == label)
    }

    /// The `(sides, via)` links of `id`, if its type is a crossing.
    pub fn crossing(&self, id: &str) -> Option<(&LinkDecl, &LinkDecl)> {
        let links = self.links(id);
        let role = |r: CrossingRole| links.iter().copied().find(|l| l.crossing == Some(r));
        Some((role(CrossingRole::Sides)?, role(CrossingRole::Via)?))
    }

    /// Whether blocks of type `id` can be a side of some crossing type (a System can; a file
    /// usually cannot). Isolation only roots islands at such blocks.
    pub fn is_crossing_side(&self, id: &str) -> bool {
        self.types().any(|t| {
            self.links(&t.id).iter().any(|l| {
                l.crossing == Some(CrossingRole::Sides)
                    && l.targets.iter().any(|target| self.matches(id, target))
            })
        })
    }

    /// `distinctLinks` groups declared on `id`.
    pub fn distinct_links(&self, id: &str) -> Vec<&Vec<String>> {
        self.get(id)
            .map_or(vec![], |t| t.decl.distinct_links.iter().collect())
    }

    /// The field of type `ty` that has `role`, if it declares one.
    pub fn field_for(&self, ty: &str, role: FieldRole) -> Option<&str> {
        self.fields(ty)
            .into_iter()
            .find(|f| f.role == Some(role))
            .map(|f| f.name.as_str())
    }

    /// Whether any registered type declares a field with `role`.
    pub fn has_role(&self, role: FieldRole) -> bool {
        self.types
            .iter()
            .any(|t| t.decl.fields.iter().any(|f| f.role == Some(role)))
    }

    /// Block `b`'s value for the field its type gives `role`.
    pub fn role_value<'a>(&self, b: BlockRef<'a>, role: FieldRole) -> Option<ValueRef<'a>> {
        b.fields.get(self.field_for(b.ty, role)?)
    }

    /// Block `b`'s string value for `role` (a symbol, a lifecycle).
    pub fn role_str<'a>(&self, b: BlockRef<'a>, role: FieldRole) -> Option<&'a str> {
        self.role_value(b, role)?.as_str()
    }

    /// Block `b`'s string-list value for `role` (code globs, packages, contracts); empty when
    /// unset.
    pub fn role_strings(&self, b: BlockRef<'_>, role: FieldRole) -> Vec<String> {
        self.role_value(b, role)
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The blocks that aren't built yet: those carrying a tag whose lifecycle role is `planned`,
    /// whatever the tag is called (never by name). Their code and symbols aren't expected.
    pub fn planned(&self, acf: &PwDocument) -> std::collections::HashSet<String> {
        let tags: std::collections::HashSet<&str> = acf
            .blocks()
            .filter(|b| self.role_str(*b, FieldRole::Lifecycle) == Some("planned"))
            .map(|b| b.id)
            .collect();
        if tags.is_empty() {
            return Default::default();
        }
        acf.blocks()
            .filter(|b| {
                b.links
                    .get(TAGS)
                    .is_some_and(|t| t.iter().any(|t| tags.contains(t)))
            })
            .map(|b| b.id.to_owned())
            .collect()
    }

    /// The tags carrying a lifecycle role, each with how many blocks carry it: what `check`
    /// reports, because a tag with this role silences findings on every block it marks.
    pub fn lifecycle_tags(&self, acf: &PwDocument) -> Vec<(String, String, usize)> {
        acf.blocks()
            .filter_map(|t| {
                let role = self.role_str(t, FieldRole::Lifecycle)?;
                let n = acf
                    .blocks()
                    .filter(|b| b.links.get(TAGS).is_some_and(|l| l.contains(t.id)))
                    .count();
                Some((t.id.to_owned(), role.to_owned(), n))
            })
            .collect()
    }

    /// Whether a tag block carries a role: then applying it changes checks, so it isn't context.
    pub fn role_bearing(&self, b: BlockRef<'_>) -> bool {
        self.matches(b.ty, TAG) && self.role_str(b, FieldRole::Lifecycle).is_some()
    }

    /// [`role_bearing`](Self::role_bearing) on a draft block.
    pub fn draft_role_bearing(&self, b: &crate::acf::Block) -> bool {
        self.matches(&b.ty, TAG)
            && self
                .field_for(&b.ty, FieldRole::Lifecycle)
                .and_then(|f| b.fields.get(f))
                .is_some_and(serde_json::Value::is_string)
    }

    /// Whether `id` accepts fields it doesn't declare.
    pub fn open_fields(&self, id: &str) -> bool {
        self.get(id).is_some_and(|t| t.decl.open_fields)
    }

    /// Fields declared on `id`.
    pub fn fields(&self, id: &str) -> Vec<&FieldDecl> {
        self.get(id)
            .map_or(vec![], |t| t.decl.fields.iter().collect())
    }

    /// The fields block `b` declares: none if its type is locked, since the installed definition
    /// doesn't apply (ADR 0034).
    pub fn fields_of(&self, b: BlockRef<'_>) -> Vec<&FieldDecl> {
        if b.doc.is_locked(b.ix) {
            return vec![];
        }
        self.fields(b.ty)
    }

    /// Names a pack refers to that are neither registered, a block type tag, nor its own.
    fn unresolved_refs(&self, pack: &BlockPack) -> BTreeSet<String> {
        let own: HashSet<String> = pack
            .types
            .iter()
            .map(|t| format!("{}.{}", pack.namespace, t.id))
            .collect();
        let own_tags: HashSet<&String> = pack
            .types
            .iter()
            .flat_map(|t| &t.tags)
            .chain(pack.templates.iter().flat_map(|t| &t.tags))
            .collect();
        let targets = pack
            .types
            .iter()
            .flat_map(|t| t.links.iter().flat_map(|l| l.targets.iter()))
            .filter(|r| *r != ANY && !own_tags.contains(r) && !self.tag_exists(r));
        targets
            .chain(pack.templates.iter().map(|t| &t.base))
            .filter(|r| !own.contains(*r) && !self.by_id.contains_key(*r))
            .cloned()
            .collect()
    }

    /// Validate a pack whose references resolve, and register it if it is valid.
    fn try_add(&mut self, plugin: &str, pack: &BlockPack, core: bool) -> Vec<Diagnostic> {
        let mut d = Vec::new();
        let ns = pack.namespace.as_str();
        if !valid_ident(ns) {
            d.push(diag(
                "pack.namespace-valid",
                plugin,
                format!("namespace `{ns}` must match [a-z][a-z0-9-]*"),
            ));
        }
        if (ns == CORE_NAMESPACE) != core {
            d.push(diag(
                "pack.namespace-reserved",
                plugin,
                "namespace `core` is reserved for built-in types",
            ));
        }
        if let Some(owner) = self.namespaces.get(ns) {
            d.push(diag(
                "pack.namespace-unique",
                plugin,
                format!("namespace `{ns}` is already declared by `{owner}`"),
            ));
        }
        let mut local = HashSet::new();
        for t in &pack.types {
            if !valid_ident(&t.id) {
                d.push(diag(
                    "type.id-valid",
                    plugin,
                    format!("type id `{}` must match [a-z][a-z0-9-]*", t.id),
                ));
            }
            if !local.insert(t.id.as_str()) {
                d.push(diag(
                    "type.unique-id",
                    plugin,
                    format!("type `{ns}.{}` is declared twice", t.id),
                ));
            }
        }
        for t in &pack.templates {
            if !valid_ident(&t.id) {
                d.push(diag(
                    "template.id-valid",
                    plugin,
                    format!("template id `{}` must match [a-z][a-z0-9-]*", t.id),
                ));
            }
            if !local.insert(t.id.as_str()) {
                d.push(diag(
                    "template.unique-id",
                    plugin,
                    format!("`{ns}.{}` is declared twice", t.id),
                ));
            }
        }
        if !d.is_empty() {
            return d;
        }

        // Register tentatively so references inside the pack resolve, then roll back on error.
        let ids: Vec<String> = pack
            .types
            .iter()
            .map(|t| format!("{ns}.{}", t.id))
            .collect();
        for (t, id) in pack.types.iter().zip(&ids) {
            self.types.push(RegisteredType {
                id: id.clone(),
                plugin: plugin.to_owned(),
                decl: t.clone(),
            });
        }
        self.reindex();
        for id in &ids {
            d.extend(self.check_type(plugin, id));
        }
        for t in &pack.templates {
            if t.show.is_some() && !self.matches(&t.base, NOTE) {
                d.push(diag(
                    "type.show-note",
                    plugin,
                    format!(
                        "`{ns}.{}` declares `show`, but only a note kind reads as a row",
                        t.id
                    ),
                ));
            }
            for member in t.labels.keys() {
                let has = self.fields(&t.base).iter().any(|f| &f.name == member)
                    || self.link(&t.base, member).is_some();
                if !has {
                    d.push(diag(
                        "template.label-member",
                        plugin,
                        format!(
                            "`{ns}.{}` labels `{member}`, which `{}` doesn't have: a template adds no members",
                            t.id, t.base
                        ),
                    ));
                }
            }
        }
        if d.is_empty() {
            self.namespaces.insert(ns.to_owned(), plugin.to_owned());
            for t in &pack.templates {
                let id = format!("{ns}.{}", t.id);
                self.templates.insert(
                    id.clone(),
                    RegisteredTemplate {
                        id,
                        plugin: plugin.to_owned(),
                        decl: t.clone(),
                    },
                );
            }
        } else {
            self.types.retain(|t| !ids.contains(&t.id));
            self.reindex();
        }
        d
    }

    fn check_type(&self, plugin: &str, id: &str) -> Vec<Diagnostic> {
        let mut d = Vec::new();
        if let Some(rt) = self.get(id) {
            if !rt.decl.key.is_empty() && !self.is_predicate(id) {
                d.push(diag(
                    "type.key-predicate",
                    plugin,
                    format!("`{id}` declares key fields but is not a predicate"),
                ));
            }
            let fields: Vec<&str> = self.fields(id).iter().map(|f| f.name.as_str()).collect();
            for k in &rt.decl.key {
                if !fields.contains(&k.as_str()) {
                    d.push(diag(
                        "type.key-field",
                        plugin,
                        format!("`{id}`'s key field `{k}` is not one of its fields"),
                    ));
                }
            }
        }
        if let Some(rt) = self.get(id) {
            if self.edit_mode(id) == EditMode::Direct {
                let structural = self.fields(id).iter().any(|f| f.role.is_some());
                if structural || self.is_predicate(id) {
                    d.push(diag(
                        "type.edit-direct",
                        plugin,
                        format!(
                            "`{id}` cannot be edited directly: {}",
                            if structural {
                                "it has a field the code system reads (a code role)"
                            } else {
                                "it is a predicate (facts are never authored)"
                            }
                        ),
                    ));
                }
            }
            for l in &rt.decl.links {
                if l.edit == Some(EditMode::Direct)
                    && (l.role != Role::Back
                        || l.delete == DeletePolicy::Owned
                        || l.owner
                        || l.crossing.is_some())
                {
                    d.push(diag(
                        "link.edit-direct",
                        plugin,
                        format!(
                            "`{id}.{}` cannot be edited directly: only a reference link (back, not owned, not an owner slot, no crossing role) can",
                            l.label
                        ),
                    ));
                }
            }
        }
        let mut labels = HashSet::new();
        for l in self.links(id) {
            if !labels.insert(l.label.as_str()) {
                d.push(diag(
                    "type.link-label-unique",
                    plugin,
                    format!(
                        "`{id}` declares link `{}` twice, or a common member",
                        l.label
                    ),
                ));
            }
            if l.delete == DeletePolicy::Owned && l.role != Role::Forward {
                d.push(diag(
                    "link.owned-is-forward",
                    plugin,
                    format!("`{id}.{}` owns targets but is a back link", l.label),
                ));
            }
            if l.owner && (l.role != Role::Back || l.cardinality != Cardinality::One) {
                d.push(diag(
                    "link.owner-slot",
                    plugin,
                    format!(
                        "`{id}.{}` is an owner slot and must be a back link of cardinality `one`",
                        l.label
                    ),
                ));
            }
            if l.targets.is_empty() {
                d.push(diag(
                    "link.has-targets",
                    plugin,
                    format!("`{id}.{}` declares no target types", l.label),
                ));
            }
        }
        if self.links(id).iter().filter(|l| l.owner).count() > 1 {
            d.push(diag(
                "type.one-owner-slot",
                plugin,
                format!("`{id}` declares more than one owner slot"),
            ));
        }
        let crossing_links: Vec<&LinkDecl> = self
            .links(id)
            .into_iter()
            .filter(|l| l.crossing.is_some())
            .collect();
        for l in &crossing_links {
            if l.cardinality != Cardinality::Many {
                d.push(diag(
                    "link.crossing-many",
                    plugin,
                    format!(
                        "`{id}.{}` is a crossing link and must have cardinality `many`",
                        l.label
                    ),
                ));
            }
        }
        if !crossing_links.is_empty() {
            let count = |r| {
                crossing_links
                    .iter()
                    .filter(|l| l.crossing == Some(r))
                    .count()
            };
            if count(CrossingRole::Sides) != 1 || count(CrossingRole::Via) != 1 {
                d.push(diag(
                    "type.crossing-paired",
                    plugin,
                    format!("`{id}` must declare exactly one `sides` and one `via` crossing link"),
                ));
            }
        }
        for group in self.distinct_links(id) {
            if group.len() < 2 {
                d.push(diag(
                    "type.distinct-links-declared",
                    plugin,
                    format!("`{id}` has a distinctLinks group of fewer than two links"),
                ));
            }
            for label in group {
                match self.link(id, label) {
                    Some(l) if l.cardinality == Cardinality::One => {}
                    Some(_) => d.push(diag(
                        "type.distinct-links-single",
                        plugin,
                        format!("`{id}.{label}` in distinctLinks must have cardinality `one`"),
                    )),
                    None => d.push(diag(
                        "type.distinct-links-declared",
                        plugin,
                        format!("`{id}` lists unknown link `{label}` in distinctLinks"),
                    )),
                }
            }
        }
        // Roles (C6): one field per role per type, of the role's field type.
        for role in FieldRole::ALL {
            let with: Vec<&FieldDecl> = self
                .fields(id)
                .into_iter()
                .filter(|f| f.role == Some(role))
                .collect();
            if with.len() > 1 {
                d.push(diag(
                    "type.field-role-unique",
                    plugin,
                    format!("`{id}` gives role `{role:?}` to more than one field"),
                ));
            }
            for f in with {
                if f.ty != role.field_type() {
                    d.push(diag(
                        "field.role-type",
                        plugin,
                        format!(
                            "`{id}.{}` has role `{role:?}`, which needs type `{:?}`",
                            f.name,
                            role.field_type()
                        ),
                    ));
                }
            }
        }
        // Presentation: `show` only on a note kind, `present` on a field that can read that way.
        if let Some(rt) = self.get(id) {
            if rt.decl.show.is_some() && !self.matches(id, NOTE) {
                d.push(diag(
                    "type.show-note",
                    plugin,
                    format!("`{id}` declares `show`, but only a note kind reads as a row"),
                ));
            }
            for f in &rt.decl.fields {
                let fits = match f.present {
                    None | Some(FieldPresent::Hidden) => true,
                    Some(FieldPresent::Locators) => {
                        matches!(f.ty, FieldType::String | FieldType::StringList)
                    }
                    Some(_) => f.ty == FieldType::String,
                };
                if !fits {
                    d.push(diag(
                        "field.present-type",
                        plugin,
                        format!("`{id}.{}` can't read as `{:?}`", f.name, f.present),
                    ));
                }
            }
        }
        let mut names = HashSet::new();
        for f in self.fields(id) {
            if !names.insert(f.name.as_str()) || crate::layout::COMMON.contains(&f.name.as_str()) {
                d.push(diag(
                    "type.field-name-unique",
                    plugin,
                    format!(
                        "`{id}` declares field `{}` twice, or a common member",
                        f.name
                    ),
                ));
            }
        }
        d
    }
}

fn valid_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_direct_is_for_context_types_and_reference_links_only() {
        let ok = pack(
            r#"{"namespace":"n","types":[
            {"id":"note","number":1,"title":"Note","edit":"direct","fields":[{"name":"text","number":1,"type":"string"}]},
            {"id":"sub","number":2,"title":"Sub","tags": ["n.note"],"edit":"direct"},
            {"id":"tag","number":3,"title":"Tag"},
            {"id":"thing","number":4,"title":"Thing","links":[
              {"label":"labels","number":1,"kind":"reference","targets":["n.tag"],"role":"back","delete":"back","edit":"direct"},
              {"label":"parts","number":2,"kind":"child","targets":["n.tag"],"role":"forward","delete":"back"}]}]}"#,
        );
        let (reg, d) = Registry::build([("n".to_owned(), ok)]);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(reg.edit_mode("n.note"), EditMode::Direct);
        assert_eq!(reg.edit_mode("n.thing"), EditMode::Influence, "the default");
        assert_eq!(
            reg.edit_mode("n.missing"),
            EditMode::Influence,
            "unregistered: influence"
        );
        assert_eq!(reg.link_edit_mode("n.thing", "labels"), EditMode::Direct);
        assert_eq!(reg.link_edit_mode("n.thing", "parts"), EditMode::Influence);
        for bad in [
            r#"{"id":"s","number":1,"title":"S","edit":"direct","fields":[{"name":"paths","number":1,"type":"stringList","role":"code"}]}"#,
            r#"{"id":"s","number":1,"title":"S","links":[{"label":"subs","number":1,"kind":"child","targets":["*"],"role":"forward","delete":"back","edit":"direct"}]}"#,
            r#"{"id":"s","number":1,"title":"S","edit":"direct","predicate":true}"#,
        ] {
            let p = pack(&format!(r#"{{"namespace":"b","types":[{bad}]}}"#));
            let (_, d) = Registry::build([("b".to_owned(), p)]);
            assert!(
                d.iter()
                    .any(|x| x.rule == "type.edit-direct" || x.rule == "link.edit-direct"),
                "{bad}: {d:?}"
            );
        }
    }

    fn pack(json: &str) -> BlockPack {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn core_types_load() {
        let reg = Registry::with_core();
        assert!(reg.matches("core.file", ANY) && !reg.matches("core.file", ABSTRACT));
        assert!(reg.link("core.workspace", "roots").is_some());
        // A common member, on every type.
        assert!(reg.link("core.file", "children").is_some());
    }

    #[test]
    fn packs_resolve_in_any_order() {
        let a = pack(
            r#"{"namespace":"a","types":[{"id":"x","title":"X","links":[
                {"label":"l","kind":"use","targets":["b.y"],"role":"back","delete":"back"}]}]}"#,
        );
        let b = pack(r#"{"namespace":"b","types":[{"id":"y","title":"Y"}]}"#);
        let (reg, diags) = Registry::build([("pa".into(), a), ("pb".into(), b)]);
        assert!(diags.is_empty(), "{diags:?}");
        assert!(reg.link("a.x", "l").is_some());
    }

    #[test]
    fn invalid_pack_is_rejected_alone() {
        let bad = pack(
            r#"{"namespace":"bad","types":[{"id":"x","title":"X","links":[
                {"label":"l","kind":"child","targets":["*"],"role":"back","delete":"owned"}]}]}"#,
        );
        let good = pack(r#"{"namespace":"good","types":[{"id":"y","title":"Y"}]}"#);
        let (reg, diags) = Registry::build([("pbad".into(), bad), ("pgood".into(), good)]);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].rule, "link.owned-is-forward");
        assert!(reg.get("bad.x").is_none());
        assert!(reg.get("good.y").is_some());
    }

    #[test]
    fn owner_slots_are_single_back_links() {
        let build = |links: &str| {
            let pack: BlockPack = serde_json::from_str(&format!(
                r#"{{"namespace":"a","types":[{{"id":"t","title":"T","links":[{links}]}}]}}"#
            ))
            .unwrap();
            Registry::build([("p".to_owned(), pack)])
                .1
                .into_iter()
                .map(|d| d.rule)
                .collect::<Vec<_>>()
        };
        let slot = |label: &str, role: &str, card: &str| {
            format!(
                r#"{{"label":"{label}","kind":"owner","targets":["*"],"role":"{role}","delete":"back","cardinality":"{card}","owner":true}}"#
            )
        };
        assert!(build(&slot("o", "back", "one")).is_empty());
        assert_eq!(build(&slot("o", "forward", "one")), ["link.owner-slot"]);
        assert_eq!(build(&slot("o", "back", "many")), ["link.owner-slot"]);
        assert_eq!(
            build(&format!(
                "{},{}",
                slot("o", "back", "one"),
                slot("p", "back", "one")
            )),
            ["type.one-owner-slot"]
        );
    }

    #[test]
    fn crossing_links_must_be_many_and_paired() {
        let p = pack(
            r#"{"namespace":"e","types":[
                {"id":"s","title":"S"},
                {"id":"x","title":"X","links":[
                  {"label":"s","kind":"side","targets":["e.s"],"role":"back","delete":"back","cardinality":"one","crossing":"sides"}]}]}"#,
        );
        let (_, diags) = Registry::build([("p".into(), p)]);
        let rules: Vec<_> = diags.iter().map(|d| d.rule).collect();
        assert_eq!(rules, ["link.crossing-many", "type.crossing-paired"]);

        let ok = pack(
            r#"{"namespace":"e","types":[
                {"id":"s","title":"S"},
                {"id":"i","title":"I"},
                {"id":"y","title":"Y","links":[
                  {"label":"s","kind":"side","targets":["e.s"],"role":"back","delete":"back","crossing":"sides"},
                  {"label":"v","kind":"reference","targets":["e.i"],"role":"back","delete":"back","crossing":"via"}]}]}"#,
        );
        let (reg, diags) = Registry::build([("p".into(), ok)]);
        assert!(diags.is_empty(), "{diags:?}");
        let (s, v) = reg.crossing("e.y").unwrap();
        assert_eq!((s.label.as_str(), v.label.as_str()), ("s", "v"));
        assert!(reg.is_crossing_side("e.s") && !reg.is_crossing_side("e.y"));
    }

    #[test]
    fn distinct_links_must_name_single_links() {
        let p = pack(
            r#"{"namespace":"d","types":[{"id":"x","title":"X","distinctLinks":[["children","nope"]]}]}"#,
        );
        let (_, diags) = Registry::build([("p".into(), p)]);
        let rules: Vec<_> = diags.iter().map(|d| d.rule).collect();
        assert_eq!(
            rules,
            ["type.distinct-links-single", "type.distinct-links-declared"]
        );
    }

    #[test]
    fn unresolved_reference_is_reported() {
        let p = pack(
            r#"{"namespace":"a","types":[{"id":"x","title":"X","links":[
                {"label":"l","kind":"use","targets":["nope.y"],"role":"back","delete":"back"}]}]}"#,
        );
        let (_, diags) = Registry::build([("pa".into(), p)]);
        assert_eq!(diags[0].rule, "pack.references-resolve");
    }

    #[test]
    fn core_namespace_is_reserved_and_shadowing_inherited_links_fails() {
        let p = pack(r#"{"namespace":"core","types":[]}"#);
        let (_, diags) = Registry::build([("p".into(), p)]);
        assert!(diags.iter().any(|d| d.rule == "pack.namespace-reserved"));

        let shadow = pack(
            r#"{"namespace":"s","types":[{"id":"x","title":"X","links":[
                {"label":"children","kind":"child","targets":["*"],"role":"forward","delete":"owned"}]}]}"#,
        );
        let (_, diags) = Registry::build([("p".into(), shadow)]);
        assert_eq!(diags[0].rule, "type.link-label-unique");
    }

    #[test]
    fn fields_are_found_by_role_never_by_name() {
        let pack: BlockPack = serde_json::from_str(
            r#"{"namespace":"r","types":[
                {"id":"sys","title":"S","fields":[
                  {"name":"globs","type":"stringList","role":"code"},
                  {"name":"phase","type":"string","role":"lifecycle"}]},
                {"id":"sub","title":"Sub","tags": ["r.sys"],"fields":[
                  {"name":"globs","type":"stringList","role":"code"},
                  {"name":"phase","type":"string","role":"lifecycle"},
                  {"name":"fn","type":"string","role":"symbol"}]}]}"#,
        )
        .unwrap();
        let (reg, diags) = Registry::build([("p".into(), pack)]);
        assert!(diags.is_empty(), "{diags:?}");
        assert_eq!(reg.field_for("r.sub", FieldRole::Code), Some("globs"));
        assert_eq!(reg.field_for("r.sys", FieldRole::Symbol), None);
        let b: crate::acf::Block = serde_json::from_str(
            r#"{"id":"x","type":"r.sub","fields":{"globs":["a/**"],"phase":"planned","fn":"a::run","paths":["ignored"]}}"#,
        )
        .unwrap();
        let draft = crate::acf::ConceptFile {
            schema_version: 1,
            roots: vec![],
            blocks: vec![b],
        };
        let doc = draft.document(&reg).unwrap();
        let b = doc.get("x").unwrap();
        assert_eq!(reg.role_strings(b, FieldRole::Code), ["a/**"]);
        assert_eq!(reg.role_str(b, FieldRole::Symbol), Some("a::run"));
        assert!(reg.has_role(FieldRole::Code) && !reg.has_role(FieldRole::Packages));
    }

    #[test]
    fn planned_is_the_tags_role_never_its_name() {
        let reg = Registry::with_core();
        let acf: crate::acf::ConceptFile = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1,
            "blocks": [
                { "id": "tag.wip", "type": "core.tag", "name": "someday", "fields": { "lifecycle": "planned" } },
                { "id": "tag.named", "type": "core.tag", "name": "planned" },
                { "id": "a", "type": "core.group", "links": { "tags": ["tag.wip"] } },
                { "id": "b", "type": "core.group", "links": { "tags": ["tag.named"] } },
                { "id": "c", "type": "core.group" }
            ]
        }))
        .unwrap();
        let acf = acf.document(&reg).unwrap();
        let planned = reg.planned(&acf);
        assert!(planned.contains("a"), "any name, with the role");
        assert!(!planned.contains("b"), "the name alone means nothing");
        assert!(!planned.contains("c"));
        assert_eq!(
            reg.lifecycle_tags(&acf),
            [("tag.wip".to_owned(), "planned".to_owned(), 1)],
            "what it suppresses is reported"
        );
        assert!(reg.role_bearing(acf.get("tag.wip").unwrap()));
        assert!(!reg.role_bearing(acf.get("tag.named").unwrap()));
    }

    #[test]
    fn a_role_is_given_once_per_type_and_to_a_field_of_its_type() {
        let pack: BlockPack = serde_json::from_str(
            r#"{"namespace":"r","types":[
                {"id":"a","title":"A","fields":[
                  {"name":"x","type":"stringList","role":"code"},
                  {"name":"y","type":"stringList","role":"code"},
                  {"name":"z","type":"int","role":"symbol"}]}]}"#,
        )
        .unwrap();
        let (_, diags) = Registry::build([("p".into(), pack)]);
        let rules: Vec<&str> = diags.iter().map(|d| d.rule).collect();
        assert!(rules.contains(&"type.field-role-unique"), "{rules:?}");
        assert!(rules.contains(&"field.role-type"), "{rules:?}");
    }
}

//! Block and file handles over a run's candidate (contract "Handles: blocks and files over a
//! candidate"). Every member a script may use is in [`MEMBERS`], the one table the compiler
//! types against and the VM dispatches through; there is no other access to the document.
//! Nothing here names a concept type: `Is` asks the registry, `walk(root, "tree")` follows the
//! links the registry declares forward.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use pw_core::acf::{qualifier, Block, ConceptFile};
use pw_core::registry::{FieldType, Registry, Role, NOTE};
use pw_core::traversal;

use crate::parser::Type;
use crate::value::RuntimeValue;
use crate::{error, Diagnostic};

/// Entries a collection a member returns may hold, as every script array.
const MAX_ITEMS: usize = 10_000;
/// The longest block id or link label a script may write.
const MAX_ID_BYTES: usize = 1024;

/// What a member is read from or called on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Receiver {
    Block,
    File,
}

/// The value types members take and return.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    String,
    Bool,
    Int,
    Float,
    Json,
    Block,
    Blocks,
    Strings,
    /// `SetField`'s value: any scalar, array, struct or `json`; `null` removes the field.
    Value,
}

impl Kind {
    /// The script type, for every kind but [`Kind::Value`].
    pub fn ty(self) -> Option<Type> {
        Some(match self {
            Kind::String => Type::String,
            Kind::Bool => Type::Bool,
            Kind::Int => Type::Int,
            Kind::Float => Type::Float,
            Kind::Json => Type::Json,
            Kind::Block => Type::Block,
            Kind::Blocks => Type::Array(Box::new(Type::Block)),
            Kind::Strings => Type::Array(Box::new(Type::String)),
            Kind::Value => return None,
        })
    }
}

/// The operation a member runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Id,
    Name,
    SetName,
    Type,
    Is,
    Field,
    SetField,
    GetLinkFields,
    GetLinks,
    SetLinks,
    AddLink,
    Incoming,
    Rename,
    Path,
    Blocks,
    SelectedBlocks,
    Block,
    Has,
    NewBlock,
    Remove,
    HasField,
    Size,
    TypeOf,
    Get,
    GetString,
    GetInt,
    GetFloat,
    GetBool,
    Set,
    Append,
    RemoveAt,
    Clear,
    LinkCount,
    Link,
    Notes,
    Note,
    SetNote,
    Tagged,
    GetDiagnostics,
    GetScopeKind,
    GetBlock,
    GetIndex,
    Unresolved,
    /// `B.field` on a known type: the field as its declared type, null when absent.
    Read,
    /// `B.field` otherwise: the field as `json`, null when absent.
    ReadJson,
    IsEquivalent,
    ReplaceEquivalent,
}

/// How far an operation reaches, for the scheduler ([`crate::access`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Reads its receiver.
    Read,
    /// Reads beyond its receiver: every block's links, or another block's contents.
    Document,
    /// Changes its receiver.
    Write,
    /// Changes the document's structure: other blocks may change too.
    Structure,
}

impl Op {
    pub fn reach(self) -> Reach {
        match self {
            Op::Id
            | Op::Name
            | Op::Type
            | Op::Is
            | Op::Field
            | Op::GetLinkFields
            | Op::GetLinks
            | Op::Path
            | Op::Blocks
            | Op::SelectedBlocks
            | Op::Block
            | Op::Has
            | Op::HasField
            | Op::Size
            | Op::TypeOf
            | Op::Get
            | Op::GetString
            | Op::GetInt
            | Op::GetFloat
            | Op::GetBool
            | Op::LinkCount
            | Op::Link
            | Op::GetScopeKind
            | Op::GetBlock
            | Op::GetIndex
            | Op::Unresolved
            | Op::Read
            | Op::ReadJson => Reach::Read,
            Op::Incoming
            | Op::Notes
            | Op::Note
            | Op::Tagged
            | Op::IsEquivalent
            | Op::GetDiagnostics => Reach::Document,
            Op::SetName
            | Op::SetField
            | Op::SetLinks
            | Op::AddLink
            | Op::Set
            | Op::Append
            | Op::RemoveAt
            | Op::Clear => Reach::Write,
            Op::Rename | Op::NewBlock | Op::Remove | Op::SetNote | Op::ReplaceEquivalent => {
                Reach::Structure
            }
        }
    }
}

/// One member of a handle type.
#[derive(Debug)]
pub struct Member {
    pub receiver: Receiver,
    pub name: &'static str,
    pub op: Op,
    pub params: &'static [Kind],
    pub returns: Option<Kind>,
    /// Whether it changes the document; such a member may stand as a statement.
    pub writes: bool,
    /// A property, read as `x.Name` (or `x.Name()`).
    pub property: bool,
    /// The operation `x.Name = value` runs, for a writable property.
    pub setter: Option<Op>,
    /// Trailing parameters a call may leave out.
    pub optional: usize,
}

const fn member(
    receiver: Receiver,
    name: &'static str,
    op: Op,
    params: &'static [Kind],
    returns: Option<Kind>,
) -> Member {
    Member {
        receiver,
        name,
        op,
        params,
        returns,
        writes: returns.is_none(),
        property: false,
        setter: None,
        optional: 0,
    }
}
/// A member whose last parameter is an optional index.
const fn indexed(
    receiver: Receiver,
    name: &'static str,
    op: Op,
    params: &'static [Kind],
    returns: Option<Kind>,
) -> Member {
    Member {
        optional: 1,
        ..member(receiver, name, op, params, returns)
    }
}
const fn property(receiver: Receiver, name: &'static str, op: Op, returns: Kind) -> Member {
    Member {
        property: true,
        ..member(receiver, name, op, &[], Some(returns))
    }
}

use Kind as K;
use Receiver::{Block as B, File as F};

/// Every member of `block` and `file`, as the contract's table lists them.
pub const MEMBERS: &[Member] = &[
    property(B, "Id", Op::Id, K::String),
    Member {
        setter: Some(Op::SetName),
        ..property(B, "Name", Op::Name, K::String)
    },
    property(B, "Type", Op::Type, K::String),
    member(B, "Is", Op::Is, &[K::String], Some(K::Bool)),
    member(B, "Field", Op::Field, &[K::String], Some(K::Json)),
    member(B, "SetField", Op::SetField, &[K::String, K::Value], None),
    member(B, "GetLinkFields", Op::GetLinkFields, &[], Some(K::Strings)),
    member(B, "GetLinks", Op::GetLinks, &[K::String], Some(K::Blocks)),
    member(B, "SetLinks", Op::SetLinks, &[K::String, K::Blocks], None),
    member(B, "AddLink", Op::AddLink, &[K::String, K::Block], None),
    member(B, "Incoming", Op::Incoming, &[K::String], Some(K::Blocks)),
    member(B, "Rename", Op::Rename, &[K::String], None),
    member(B, "Has", Op::HasField, &[K::String], Some(K::Bool)),
    member(B, "Size", Op::Size, &[K::String], Some(K::Int)),
    indexed(
        B,
        "TypeOf",
        Op::TypeOf,
        &[K::String, K::Int],
        Some(K::String),
    ),
    indexed(B, "Get", Op::Get, &[K::String, K::Int], Some(K::Json)),
    indexed(
        B,
        "GetString",
        Op::GetString,
        &[K::String, K::Int],
        Some(K::String),
    ),
    indexed(B, "GetInt", Op::GetInt, &[K::String, K::Int], Some(K::Int)),
    indexed(
        B,
        "GetFloat",
        Op::GetFloat,
        &[K::String, K::Int],
        Some(K::Float),
    ),
    indexed(
        B,
        "GetBool",
        Op::GetBool,
        &[K::String, K::Int],
        Some(K::Bool),
    ),
    indexed(B, "Set", Op::Set, &[K::String, K::Value, K::Int], None),
    member(B, "Append", Op::Append, &[K::String, K::Value], None),
    member(B, "RemoveAt", Op::RemoveAt, &[K::String, K::Int], None),
    member(B, "Clear", Op::Clear, &[K::String], None),
    member(B, "LinkCount", Op::LinkCount, &[K::String], Some(K::Int)),
    member(B, "Link", Op::Link, &[K::String, K::Int], Some(K::Block)),
    member(B, "Notes", Op::Notes, &[K::String], Some(K::Strings)),
    member(B, "Note", Op::Note, &[K::String], Some(K::String)),
    member(B, "SetNote", Op::SetNote, &[K::String, K::String], None),
    member(B, "Tagged", Op::Tagged, &[K::String], Some(K::Bool)),
    member(B, "HasTag", Op::Tagged, &[K::String], Some(K::Bool)),
    member(B, "GetIndex", Op::GetIndex, &[], Some(K::Int)),
    property(B, "Unresolved", Op::Unresolved, K::Bool),
    member(
        B,
        "IsEquivalent",
        Op::IsEquivalent,
        &[K::Block],
        Some(K::Bool),
    ),
    member(
        B,
        "ReplaceEquivalent",
        Op::ReplaceEquivalent,
        &[K::Block],
        None,
    ),
    property(F, "Path", Op::Path, K::String),
    property(F, "Blocks", Op::Blocks, K::Blocks),
    property(F, "SelectedBlocks", Op::SelectedBlocks, K::Blocks),
    member(F, "Block", Op::Block, &[K::String], Some(K::Block)),
    member(F, "Has", Op::Has, &[K::String], Some(K::Bool)),
    Member {
        writes: true,
        ..member(
            F,
            "NewBlock",
            Op::NewBlock,
            &[K::String, K::String],
            Some(K::Block),
        )
    },
    member(F, "Remove", Op::Remove, &[K::Block], None),
    member(
        F,
        "GetDiagnostics",
        Op::GetDiagnostics,
        &[],
        Some(K::Strings),
    ),
    member(F, "GetScopeKind", Op::GetScopeKind, &[], Some(K::String)),
    member(F, "GetBlock", Op::GetBlock, &[K::Int], Some(K::Block)),
];

/// The receiver a script type names, if it is a handle.
pub fn receiver(ty: &Type) -> Option<Receiver> {
    match ty {
        Type::Block => Some(Receiver::Block),
        Type::File => Some(Receiver::File),
        _ => None,
    }
}

/// The member `name` of a handle type.
pub fn find(receiver: Receiver, name: &str) -> Option<&'static Member> {
    MEMBERS
        .iter()
        .find(|m| m.receiver == receiver && m.name == name)
}

fn failure(message: impl Into<String>) -> Diagnostic {
    error("script.document", message)
}

/// A captured document: a draft, or rows that become one only if something asks. Blocks a job reads
/// by name are built one at a time, and a compiled field reads the row itself.
pub(crate) struct Source {
    rows: Option<Arc<pw_core::document::Document>>,
    draft: std::sync::OnceLock<ConceptFile>,
    blocks: Vec<std::sync::OnceLock<Block>>,
}

impl Source {
    pub fn of_draft(acf: ConceptFile) -> Source {
        Source {
            rows: None,
            draft: std::sync::OnceLock::from(acf),
            blocks: Vec::new(),
        }
    }

    pub fn of_rows(rows: Arc<pw_core::document::Document>) -> Source {
        let blocks = (0..rows.len())
            .map(|_| std::sync::OnceLock::new())
            .collect();
        Source {
            rows: Some(rows),
            draft: std::sync::OnceLock::new(),
            blocks,
        }
    }

    pub fn len(&self) -> usize {
        match (&self.rows, self.draft.get()) {
            (Some(r), _) => r.len(),
            (None, Some(d)) => d.blocks.len(),
            (None, None) => 0,
        }
    }

    /// The block at `i`, built the first time something reads it by name.
    pub fn block(&self, i: usize) -> &Block {
        match (&self.rows, self.draft.get()) {
            (_, Some(d)) => &d.blocks[i],
            (Some(r), None) => self.blocks[i].get_or_init(|| r.block(i as u32)),
            (None, None) => unreachable!("a source is rows or a draft"),
        }
    }

    /// The whole document as a draft: what a registered function or a validation reads.
    pub fn document(&self) -> &ConceptFile {
        self.draft.get_or_init(|| match &self.rows {
            Some(r) => r.to_concept_file(),
            None => unreachable!("a source is rows or a draft"),
        })
    }

    pub fn rows(&self) -> Option<&pw_core::document::Document> {
        self.rows.as_deref()
    }

    /// Every block id, in document order.
    pub fn ids(&self) -> Vec<String> {
        match (&self.rows, self.draft.get()) {
            (Some(r), _) => r.blocks().map(|b| b.id.to_owned()).collect(),
            (None, Some(d)) => d.blocks.iter().map(|b| b.id.clone()).collect(),
            (None, None) => Vec::new(),
        }
    }

    /// The document as a draft, built if it must be.
    pub fn into_document(self: Arc<Self>) -> ConceptFile {
        match Arc::try_unwrap(self) {
            Ok(mut s) => s.draft.take().unwrap_or_else(|| s.document().clone()),
            Err(shared) => shared.document().clone(),
        }
    }

    /// Whether a result can leave its candidate unbuilt: the caller already holds these rows.
    pub fn is_rows(&self) -> bool {
        self.rows.is_some()
    }
}

/// A candidate's blocks. A sequence of jobs owns one whole copy; a job shown isolated shares the
/// captured document and copies only the blocks it changes, so a block job never costs a
/// document. Structure belongs to the owner: a shared candidate refuses it.
enum Store {
    Owned {
        acf: ConceptFile,
        journal: Option<Journal>,
    },
    Shared {
        base: Arc<Source>,
        changed: BTreeMap<usize, Block>,
    },
}

/// How to take one job's edits out of an owned candidate: what each edit replaced, newest last.
#[derive(Default)]
struct Journal {
    undo: Vec<Undo>,
    /// Blocks already saved at their positions; cleared when positions shift.
    touched: HashSet<usize>,
    written: usize,
    renames: usize,
    recreated: usize,
    structure: bool,
}

enum Undo {
    Block(usize, Block),
    /// A block was pushed last.
    Added,
    Removed(usize, Block),
    /// An entry of the roots (`true`) or the selection changed, or was removed.
    Entry(bool, usize, String),
    EntryRemoved(bool, usize, String),
    /// An id joined `removed`.
    Forget(String),
}

/// The document a job works on: a private candidate of one ACF, its Work Space path and the
/// blocks of the captured scope.
pub(crate) struct Document {
    store: Store,
    pub path: String,
    /// The captured scope's blocks, in document order.
    pub selected: Arc<Vec<String>>,
    /// Block id to its index in the candidate.
    index: Arc<HashMap<String, usize>>,
    /// Bytes the run's edits wrote, against `max_written`.
    written: usize,
    max_written: usize,
    /// Bumped by every edit: registered functions read the candidate at a generation (S0).
    pub generation: u64,
    /// Every rename, in order: `(from, to)`.
    pub renames: Vec<(String, String)>,
    /// Ids removed during the run.
    pub removed: HashSet<String>,
    /// Ids removed and then created again: new identities, never the removed blocks' (S0).
    pub recreated: Vec<String>,
    /// Whether the captured scope is the whole document, not a selection of it.
    pub whole: bool,
    /// A sequence of jobs that hasn't written yet: it reads the capture, and its first write takes
    /// the copy it owns, with the job in progress journalled from there.
    pending: Option<Option<Journal>>,
}

/// Breadth-first walk bounds: blocks visited, edges followed and depth.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WalkLimits {
    pub visits: usize,
    pub edges: usize,
    pub depth: usize,
}

/// Block id to its position in `acf`.
pub(crate) fn index_of_ids(ids: &[String]) -> HashMap<String, usize> {
    ids.iter()
        .cloned()
        .enumerate()
        .map(|(i, id)| (id, i))
        .collect()
}

/// Block id to its position in `acf`.
pub(crate) fn index_of(acf: &ConceptFile) -> HashMap<String, usize> {
    acf.blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id.clone(), i))
        .collect()
}

/// `selected`'s blocks of `acf`, deduplicated, in document order.
pub(crate) fn in_document_order(acf: &ConceptFile, selected: Vec<String>) -> Vec<String> {
    let wanted: HashSet<String> = selected.into_iter().collect();
    acf.blocks
        .iter()
        .filter(|b| wanted.contains(&b.id))
        .map(|b| b.id.clone())
        .collect()
}

impl Document {
    /// A candidate that owns its copy of `acf`.
    pub fn owned(
        acf: ConceptFile,
        path: String,
        selected: Vec<String>,
        max_written: usize,
    ) -> Self {
        let index = Arc::new(index_of(&acf));
        let selected = Arc::new(in_document_order(&acf, selected));
        Document {
            store: Store::Owned { acf, journal: None },
            path,
            selected,
            index,
            written: 0,
            max_written,
            generation: 0,
            renames: Vec::new(),
            removed: HashSet::new(),
            recreated: Vec::new(),
            whole: false,
            pending: None,
        }
    }
    /// A sequence of jobs over a capture, owning a copy only once one of them writes.
    pub fn sequence(
        base: Arc<Source>,
        index: Arc<HashMap<String, usize>>,
        path: String,
        selected: Arc<Vec<String>>,
        max_written: usize,
    ) -> Self {
        let mut doc = Document::shared(base, index, path, selected, max_written);
        doc.pending = Some(None);
        doc
    }
    /// A job's candidate over a captured document it shares with other jobs.
    pub fn shared(
        base: Arc<Source>,
        index: Arc<HashMap<String, usize>>,
        path: String,
        selected: Arc<Vec<String>>,
        max_written: usize,
    ) -> Self {
        Document {
            store: Store::Shared {
                base,
                changed: BTreeMap::new(),
            },
            path,
            selected,
            index,
            written: 0,
            max_written,
            generation: 0,
            renames: Vec::new(),
            removed: HashSet::new(),
            recreated: Vec::new(),
            whole: false,
            pending: None,
        }
    }
    /// Take the copy a sequence owns, at its first write.
    fn thaw(&mut self) {
        let Some(journal) = self.pending.take() else {
            return;
        };
        if let Store::Shared { base, .. } = &self.store {
            let acf = base.document().clone();
            self.store = Store::Owned { acf, journal };
        }
    }
    /// The candidate as a registered function reads it. A shared job that changed a block calls
    /// nothing ([`crate::access`]), so its candidate is the captured document.
    pub fn view(&self) -> Result<&ConceptFile, Diagnostic> {
        match &self.store {
            Store::Owned { acf, .. } => Ok(acf),
            Store::Shared { base, changed } if changed.is_empty() => Ok(base.document()),
            Store::Shared { .. } => Err(Self::not_shared()),
        }
    }
    /// The owned candidate, once its jobs are done.
    pub fn into_owned(self) -> Option<ConceptFile> {
        match self.store {
            Store::Owned { acf, .. } => Some(acf),
            Store::Shared { .. } => None,
        }
    }
    /// The blocks a shared job changed, by position.
    pub fn take_changes(&mut self) -> BTreeMap<usize, Block> {
        match &mut self.store {
            Store::Owned { .. } => BTreeMap::new(),
            Store::Shared { changed, .. } => std::mem::take(changed),
        }
    }
    /// Starts recording a job's edits, so [`Document::rollback`] can take them out.
    pub fn begin_job(&mut self) {
        let (written, renames, recreated) =
            (self.written, self.renames.len(), self.recreated.len());
        let started = Journal {
            written,
            renames,
            recreated,
            ..Journal::default()
        };
        if let Some(pending) = &mut self.pending {
            *pending = Some(started);
        } else if let Store::Owned { journal, .. } = &mut self.store {
            *journal = Some(started);
        }
    }
    /// Takes the current job's edits out of the candidate: later jobs see it as if the job had
    /// never run. The generation only moves on, so no read of it is taken for another's.
    pub fn rollback(&mut self) {
        let Store::Owned { acf, journal } = &mut self.store else {
            return;
        };
        let Some(j) = journal.take() else { return };
        let selected = Arc::make_mut(&mut self.selected);
        for undo in j.undo.into_iter().rev() {
            match undo {
                Undo::Block(i, block) => acf.blocks[i] = block,
                Undo::Added => {
                    acf.blocks.pop();
                }
                Undo::Removed(i, block) => acf.blocks.insert(i, block),
                Undo::Entry(roots, i, id) => {
                    let list = if roots {
                        &mut acf.roots
                    } else {
                        &mut *selected
                    };
                    list[i] = id;
                }
                Undo::EntryRemoved(roots, i, id) => {
                    let list = if roots {
                        &mut acf.roots
                    } else {
                        &mut *selected
                    };
                    list.insert(i, id);
                }
                Undo::Forget(id) => {
                    self.removed.remove(&id);
                }
            }
        }
        if j.structure {
            self.index = Arc::new(index_of(acf));
        }
        self.written = j.written;
        self.renames.truncate(j.renames);
        self.recreated.truncate(j.recreated);
        self.generation += 1;
    }
    fn not_shared() -> Diagnostic {
        error(
            "script.isolation",
            "A job shown isolated reached beyond its own block; this is a bug in the scheduler's proof",
        )
    }
    /// A compiled field, by offset: from the block's row, when it has one nothing has changed and
    /// the slot holds a value this path can read as it is. Anything else, a spilled value or an
    /// absent one included, takes the path that reads by name and diagnoses. The name check keeps
    /// a binding from reading another layout, a frozen block's or a reassigned variable's.
    fn bound(&self, this: &str, field: &str, slot: usize) -> Option<RuntimeValue> {
        let Store::Shared { base, changed } = &self.store else {
            return None;
        };
        let rows = base.rows()?;
        let i = *self.index.get(this)?;
        if changed.contains_key(&i) {
            return None;
        }
        let b = i as pw_core::document::BlockIx;
        let layout = rows.layout(b);
        let s = layout.slots().get(slot)?;
        if rows.strings.get(layout.names()[slot]) != field {
            return None;
        }
        use pw_core::layout::SlotKind as K;
        let value = rows.slot_ref(b, s)?;
        match s.kind() {
            K::Str => value.as_str().map(|v| RuntimeValue::Str(v.to_owned())),
            K::Int => value.as_i64().map(RuntimeValue::Int),
            K::Float => value.as_f64().map(RuntimeValue::Float),
            K::Bool => value.as_bool().map(RuntimeValue::Bool),
            _ => None,
        }
    }
    fn len(&self) -> usize {
        match &self.store {
            Store::Owned { acf, .. } => acf.blocks.len(),
            Store::Shared { base, .. } => base.len(),
        }
    }
    fn at(&self, i: usize) -> &Block {
        match &self.store {
            Store::Owned { acf, .. } => &acf.blocks[i],
            Store::Shared { base, changed } => changed.get(&i).unwrap_or_else(|| base.block(i)),
        }
    }
    fn position(&self, id: &str) -> Result<usize, Diagnostic> {
        self.index
            .get(id)
            .copied()
            .ok_or_else(|| failure(format!("This file has no block {id}")))
    }
    fn block(&self, id: &str) -> Result<&Block, Diagnostic> {
        Ok(self.at(self.position(id)?))
    }
    fn block_mut(&mut self, id: &str) -> Result<&mut Block, Diagnostic> {
        let i = self.position(id)?;
        Ok(self.at_mut(i))
    }
    fn at_mut(&mut self, i: usize) -> &mut Block {
        self.thaw();
        match &mut self.store {
            Store::Owned { acf, journal } => {
                if let Some(j) = journal {
                    if j.touched.insert(i) {
                        j.undo.push(Undo::Block(i, acf.blocks[i].clone()));
                    }
                }
                &mut acf.blocks[i]
            }
            Store::Shared { base, changed } => {
                changed.entry(i).or_insert_with(|| base.block(i).clone())
            }
        }
    }
    /// The whole candidate, for an edit of its structure. Positions may shift: the journal's
    /// record of what it saved no longer applies to later edits.
    fn structure(&mut self) -> Result<(&mut ConceptFile, Option<&mut Journal>), Diagnostic> {
        self.thaw();
        match &mut self.store {
            Store::Owned { acf, journal } => {
                let mut journal = journal.as_mut();
                if let Some(j) = &mut journal {
                    j.structure = true;
                }
                Ok((acf, journal))
            }
            Store::Shared { .. } => Err(Self::not_shared()),
        }
    }
    fn has(&self, id: &str) -> bool {
        self.index.contains_key(id)
    }
    /// Charges an edit's bytes against the run's edit budget.
    fn charge(&mut self, bytes: usize) -> Result<(), Diagnostic> {
        self.generation += 1;
        self.written = self.written.saturating_add(bytes);
        if self.written > self.max_written {
            return Err(error(
                "script.limit",
                format!("Edits exceed {} bytes", self.max_written),
            ));
        }
        Ok(())
    }
    /// A link target in this file: unqualified, and present.
    fn local(&self, target: &str) -> bool {
        qualifier(target).is_none() && self.has(target)
    }
    fn handles(ids: Vec<String>) -> Result<RuntimeValue, Diagnostic> {
        if ids.len() > MAX_ITEMS {
            return Err(error(
                "script.limit",
                format!("A block collection holds at most {MAX_ITEMS} blocks"),
            ));
        }
        Ok(RuntimeValue::Array(
            ids.into_iter().map(RuntimeValue::Block).collect(),
        ))
    }

    /// Runs a member. Returns its value (`Null` for statements) and, after `Rename`, the
    /// old and new id so the VM can update the handles it holds.
    pub fn call(
        &mut self,
        registry: &Registry,
        op: Op,
        receiver: &RuntimeValue,
        args: Vec<RuntimeValue>,
    ) -> Result<(RuntimeValue, Option<(String, String)>), Diagnostic> {
        let text = |i: usize| args[i].text().map(str::to_owned);
        let this = match receiver {
            RuntimeValue::Block(id) => id.as_str(),
            _ => "",
        };
        let value = match op {
            Op::Id => RuntimeValue::Str(self.block(this)?.id.clone()),
            Op::Name => RuntimeValue::Str(self.block(this)?.name.clone().unwrap_or_default()),
            Op::SetName => {
                let name = text(0)?;
                self.charge(name.len())?;
                self.block_mut(this)?.name = (!name.is_empty()).then_some(name);
                RuntimeValue::Null
            }
            Op::Type => RuntimeValue::Str(self.block(this)?.ty.clone()),
            Op::Is => {
                let b = self.block(this)?;
                RuntimeValue::Bool(registry.matches_block(&b.ty, b.template.as_deref(), &text(0)?))
            }
            Op::Field => {
                let field = self.block(this)?.fields.get(&text(0)?).cloned();
                crate::functions::json_value(field.unwrap_or(serde_json::Value::Null))?
            }
            Op::SetField => {
                let name = text(0)?;
                if name.is_empty() || name.len() > MAX_ID_BYTES {
                    return Err(failure("A field name is 1 to 1024 bytes"));
                }
                let value = args[1].to_json()?;
                self.charge(name.len() + value.to_string().len())?;
                let block = self.block_mut(this)?;
                if value.is_null() {
                    block.fields.remove(&name);
                } else {
                    block.fields.insert(name, value);
                }
                RuntimeValue::Null
            }
            Op::GetLinkFields => RuntimeValue::Array(
                self.block(this)?
                    .links
                    .keys()
                    .map(|l| RuntimeValue::Str(l.clone()))
                    .collect(),
            ),
            Op::GetLinks => {
                let label = text(0)?;
                let targets = self
                    .block(this)?
                    .links
                    .get(&label)
                    .cloned()
                    .unwrap_or_default();
                Self::handles(targets.into_iter().filter(|t| self.local(t)).collect())?
            }
            Op::SetLinks => {
                let label = Self::label(&text(0)?)?;
                let RuntimeValue::Array(items) = &args[1] else {
                    return Err(failure("SetLinks takes an array of blocks"));
                };
                let mut targets = Vec::with_capacity(items.len());
                for item in items {
                    let id = item.block()?;
                    self.position(id)?;
                    targets.push(id.to_owned());
                }
                self.charge(label.len() + targets.iter().map(String::len).sum::<usize>())?;
                let block = self.block_mut(this)?;
                if targets.is_empty() {
                    block.links.remove(&label);
                } else {
                    block.links.insert(label, targets);
                }
                RuntimeValue::Null
            }
            Op::AddLink => {
                let label = Self::label(&text(0)?)?;
                let target = args[1].block()?.to_owned();
                self.position(&target)?;
                self.charge(label.len() + target.len())?;
                let targets = self.block_mut(this)?.links.entry(label).or_default();
                if !targets.contains(&target) {
                    targets.push(target);
                }
                RuntimeValue::Null
            }
            Op::Incoming => {
                let label = text(0)?;
                self.position(this)?;
                let ids = (0..self.len())
                    .map(|i| self.at(i))
                    .filter(|b| {
                        b.links.iter().any(|(l, targets)| {
                            (label.is_empty() || *l == label) && targets.iter().any(|t| t == this)
                        })
                    })
                    .map(|b| b.id.clone())
                    .collect();
                Self::handles(ids)?
            }
            Op::Rename => {
                let to = text(0)?;
                self.position(this)?;
                self.new_id(&to)?;
                self.charge(to.len())?;
                let from = this.to_owned();
                self.rename(&from, &to)?;
                self.renames.push((from.clone(), to.clone()));
                return Ok((RuntimeValue::Null, Some((from, to))));
            }
            Op::HasField => RuntimeValue::Bool(self.block(this)?.fields.contains_key(&text(0)?)),
            Op::Size => RuntimeValue::Int(values(self.block(this)?, &text(0)?).len() as i64),
            Op::TypeOf => {
                let field = text(0)?;
                let i = index_of_arg(&args, 1)?;
                let block = self.block(this)?;
                let found = values(block, &field).get(i).copied().cloned();
                RuntimeValue::Str(tag(found.as_ref()).to_owned())
            }
            Op::Get | Op::GetString | Op::GetInt | Op::GetFloat | Op::GetBool => {
                let field = text(0)?;
                let i = index_of_arg(&args, 1)?;
                let block = self.block(this)?;
                let found = values(block, &field).get(i).copied().cloned();
                let Some(found) = found else {
                    return Err(failure(format!(
                        "{} has no value {i} of field {field}; test with Has or Size",
                        block.id
                    )));
                };
                typed(op, found, &field)?
            }
            Op::Read => {
                let field = text(0)?;
                let slot = match args.get(1) {
                    Some(RuntimeValue::Int(s)) => Some(*s as usize),
                    _ => None,
                };
                match slot.and_then(|s| self.bound(this, &field, s)) {
                    Some(value) => value,
                    None => read_field(registry, self.block(this)?, &field)?,
                }
            }
            Op::ReadJson => {
                let field = text(0)?;
                match self.block(this)?.fields.get(&field) {
                    Some(v) => crate::functions::json_value(v.clone())?,
                    None => RuntimeValue::Null,
                }
            }
            Op::Set if args[1] == RuntimeValue::Null => {
                let field = text(0)?;
                let ty = self.block(this)?.ty.clone();
                if (registry.fields(&ty).iter()).any(|f| f.name == field && f.required) {
                    return Err(error(
                        "script.field-type",
                        format!("{field} is required, so it can't be null"),
                    ));
                }
                self.charge(field.len())?;
                self.block_mut(this)?.fields.remove(&field);
                RuntimeValue::Null
            }
            Op::Set => {
                let field = text(0)?;
                let i = index_of_arg(&args, 2)?;
                let value = args[1].to_json()?;
                let ty = self.block(this)?.ty.clone();
                let declared = declared_field(registry, &ty, &field)?;
                // No index replaces the whole field, a list included.
                let whole = args.len() < 3 && declared == Some(FieldType::StringList);
                if whole {
                    let strings = value
                        .as_array()
                        .is_some_and(|a| a.iter().all(|v| v.is_string()));
                    if !strings {
                        return Err(error(
                            "script.field-type",
                            format!("{field} takes a whole list without an index"),
                        ));
                    }
                } else {
                    check_value(declared, &value, &field)?;
                }
                self.charge(field.len() + value.to_string().len())?;
                let block = self.block_mut(this)?;
                if whole {
                    block.fields.insert(field, value);
                } else if declared == Some(FieldType::StringList) {
                    let list = list_of(block, &field);
                    match i.cmp(&list.len()) {
                        std::cmp::Ordering::Less => list[i] = value,
                        std::cmp::Ordering::Equal => list.push(value),
                        std::cmp::Ordering::Greater => {
                            return Err(failure(format!("Index {i} is past the end of {field}")))
                        }
                    }
                } else if i == 0 {
                    block.fields.insert(field, value);
                } else {
                    return Err(failure(format!("{field} holds one value")));
                }
                RuntimeValue::Null
            }
            Op::Append => {
                let field = text(0)?;
                let value = args[1].to_json()?;
                let ty = self.block(this)?.ty.clone();
                let declared = declared_field(registry, &ty, &field)?;
                if !matches!(declared, Some(FieldType::StringList) | None) {
                    return Err(error("script.field-type", format!("{field} is not a list")));
                }
                check_value(declared, &value, &field)?;
                self.charge(field.len() + value.to_string().len())?;
                list_of(self.block_mut(this)?, &field).push(value);
                RuntimeValue::Null
            }
            Op::RemoveAt => {
                let field = text(0)?;
                let i = index_of_arg(&args, 1)?;
                self.charge(field.len())?;
                let list = list_of(self.block_mut(this)?, &field);
                if i >= list.len() {
                    return Err(failure(format!("Index {i} is past the end of {field}")));
                }
                list.remove(i);
                RuntimeValue::Null
            }
            Op::Clear => {
                let field = text(0)?;
                self.charge(field.len())?;
                self.block_mut(this)?.fields.remove(&field);
                RuntimeValue::Null
            }
            Op::LinkCount => {
                let label = text(0)?;
                let targets = self.block(this)?.links.get(&label);
                let count = targets
                    .into_iter()
                    .flatten()
                    .filter(|t| self.local(t))
                    .count();
                RuntimeValue::Int(count as i64)
            }
            Op::Link => {
                let label = text(0)?;
                let i = index_of_arg(&args, 1)?;
                let block = self.block(this)?;
                let target = block
                    .links
                    .get(&label)
                    .into_iter()
                    .flatten()
                    .filter(|t| self.local(t))
                    .nth(i);
                match target {
                    Some(t) => RuntimeValue::Block(t.clone()),
                    None => return Err(failure(format!("{} has no {label} link {i}", block.id))),
                }
            }
            Op::Notes | Op::Note => {
                let kind = note_kind(registry, &text(0)?)?;
                let block = self.block(this)?;
                let mut texts = Vec::new();
                for key in block.links.get(NOTES).into_iter().flatten() {
                    if let Some(n) = self.index.get(key).map(|i| self.at(*i)) {
                        if registry.matches_block(&n.ty, n.template.as_deref(), &kind) {
                            let text = n.fields.get("text").and_then(serde_json::Value::as_str);
                            texts.push(RuntimeValue::Str(text.unwrap_or_default().to_owned()));
                        }
                    }
                }
                if op == Op::Note {
                    texts
                        .into_iter()
                        .next()
                        .unwrap_or(RuntimeValue::Str(String::new()))
                } else {
                    RuntimeValue::Array(texts)
                }
            }
            Op::SetNote => {
                let kind = note_kind(registry, &text(0)?)?;
                let body = text(1)?;
                let (ty, template) = registry
                    .note_kind(&kind)
                    .ok_or_else(|| failure(format!("{kind} is not a kind of note")))?;
                self.set_note(this, ty, template, &body)?;
                RuntimeValue::Null
            }
            Op::Tagged => {
                let tag = text(0)?;
                let block = self.block(this)?;
                let found = block.links.get(TAGS).into_iter().flatten().any(|t| {
                    t == &tag
                        || self
                            .index
                            .get(t)
                            .is_some_and(|i| self.at(*i).name.as_deref() == Some(tag.as_str()))
                });
                RuntimeValue::Bool(found)
            }
            Op::GetDiagnostics => {
                let problems = self.view()?.validate(registry);
                let lines: Vec<RuntimeValue> = problems
                    .iter()
                    .take(MAX_ITEMS)
                    .map(|d| RuntimeValue::Str(format!("{} {}: {}", d.rule, d.subject, d.message)))
                    .collect();
                RuntimeValue::Array(lines)
            }
            Op::GetScopeKind => {
                RuntimeValue::Str(if self.whole { "document" } else { "blocks" }.to_owned())
            }
            Op::GetBlock => {
                let i = index_of_arg(&args, 0)?;
                if i >= self.len() {
                    return Err(failure(format!("This file has no block at {i}")));
                }
                RuntimeValue::Block(self.at(i).id.clone())
            }
            Op::GetIndex => RuntimeValue::Int(self.position(this)? as i64),
            // A false `Is` on such a block may mean unknown: its template could have added the tag.
            Op::Unresolved => {
                let template = self.block(this)?.template.as_deref();
                RuntimeValue::Bool(matches!(
                    registry.classification(template),
                    pw_core::registry::Classification::Unresolved
                ))
            }
            Op::IsEquivalent => {
                let other = args[0].block()?.to_owned();
                RuntimeValue::Bool(equivalent(self.block(this)?, self.block(&other)?))
            }
            Op::ReplaceEquivalent => {
                let retained = args[0].block()?.to_owned();
                if !self.whole {
                    return Err(failure(
                        "ReplaceEquivalent needs the whole document in scope",
                    ));
                }
                if this == retained {
                    return Err(failure("A block can't replace itself"));
                }
                if !equivalent(self.block(this)?, self.block(&retained)?) {
                    return Err(failure(format!("{this} isn't equivalent to {retained}")));
                }
                let (from, to) = (this.to_owned(), retained);
                self.redirect(&from, &to)?;
                self.remove(&from)?;
                RuntimeValue::Null
            }
            Op::Path => RuntimeValue::Str(self.path.clone()),
            Op::Blocks => Self::handles((0..self.len()).map(|i| self.at(i).id.clone()).collect())?,
            Op::SelectedBlocks => Self::handles(self.selected.to_vec())?,
            Op::Block => {
                let id = text(0)?;
                self.position(&id)?;
                RuntimeValue::Block(id)
            }
            Op::Has => RuntimeValue::Bool(self.has(&text(0)?)),
            Op::NewBlock => {
                let (ty, id) = (text(0)?, text(1)?);
                if registry.get(&ty).is_none() {
                    return Err(failure(format!("Block type {ty} is not registered")));
                }
                self.new_id(&id)?;
                self.charge(ty.len() + id.len())?;
                if self.removed.contains(&id) {
                    self.recreated.push(id.clone());
                }
                let (acf, journal) = self.structure()?;
                let at = acf.blocks.len();
                acf.blocks.push(Block {
                    id: id.clone(),
                    ty,
                    template: None,
                    name: None,
                    fields: Default::default(),
                    links: Default::default(),
                });
                if let Some(j) = journal {
                    j.undo.push(Undo::Added);
                }
                Arc::make_mut(&mut self.index).insert(id.clone(), at);
                RuntimeValue::Block(id)
            }
            Op::Remove => {
                let id = args[0].block()?.to_owned();
                self.remove(&id)?;
                RuntimeValue::Null
            }
        };
        Ok((value, None))
    }
    fn label(label: &str) -> Result<String, Diagnostic> {
        if label.is_empty() || label.len() > MAX_ID_BYTES {
            return Err(failure("A link label is 1 to 1024 bytes"));
        }
        Ok(label.to_owned())
    }
    /// Checks a new block id: 1 to 1024 bytes, unqualified, not taken.
    fn new_id(&self, id: &str) -> Result<(), Diagnostic> {
        if id.is_empty() || id.len() > MAX_ID_BYTES || qualifier(id).is_some() {
            return Err(failure(format!(
                "Block id {id:?} must be 1 to 1024 bytes without {:?}",
                pw_core::acf::QUALIFIER
            )));
        }
        if self.has(id) {
            return Err(failure(format!("This file already has a block {id}")));
        }
        Ok(())
    }
    /// Removes a block, its root entry and every link to it.
    fn remove(&mut self, id: &str) -> Result<(), Diagnostic> {
        let at = self.position(id)?;
        self.generation += 1;
        let selected_at = self.selected.iter().position(|s| s == id);
        let forget = self.removed.insert(id.to_owned());
        let (acf, mut journal) = self.structure()?;
        let block = acf.blocks.remove(at);
        if let Some(j) = &mut journal {
            // Saved positions shift here: anything edited next is saved again.
            j.touched.clear();
            if forget {
                j.undo.push(Undo::Forget(id.to_owned()));
            }
        }
        let mut undo = vec![Undo::Removed(at, block)];
        if let Some(i) = acf.roots.iter().position(|r| r == id) {
            undo.push(Undo::EntryRemoved(true, i, acf.roots.remove(i)));
        }
        for (i, b) in acf.blocks.iter_mut().enumerate() {
            if !b.links.values().flatten().any(|t| t == id) {
                continue;
            }
            if journal.is_some() {
                undo.push(Undo::Block(i, b.clone()));
            }
            for targets in b.links.values_mut() {
                targets.retain(|t| t != id);
            }
            b.links.retain(|_, targets| !targets.is_empty());
        }
        if let Some(j) = &mut journal {
            j.undo.extend(undo);
        }
        if let Some(i) = selected_at {
            let gone = Arc::make_mut(&mut self.selected).remove(i);
            self.journal_entry(Undo::EntryRemoved(false, i, gone));
        }
        self.index = Arc::new(index_of(self.view()?));
        Ok(())
    }
    /// Points every link and root at `from` to `to`, each target once in a list.
    fn redirect(&mut self, from: &str, to: &str) -> Result<(), Diagnostic> {
        let (acf, mut journal) = self.structure()?;
        for (i, b) in acf.blocks.iter_mut().enumerate() {
            if !b.links.values().flatten().any(|t| t == from) {
                continue;
            }
            if let Some(j) = &mut journal {
                j.undo.push(Undo::Block(i, b.clone()));
            }
            for targets in b.links.values_mut() {
                for t in targets.iter_mut().filter(|t| *t == from) {
                    *t = to.to_owned();
                }
                let mut seen = HashSet::new();
                targets.retain(|t| seen.insert(t.clone()));
            }
        }
        Ok(())
    }
    /// Writes a block's note of `kind`: its id comes from the owner, and the host stamps it at
    /// Apply, as `acf:note` does; a script never supplies a time.
    fn set_note(
        &mut self,
        owner: &str,
        ty: &str,
        template: Option<&str>,
        body: &str,
    ) -> Result<(), Diagnostic> {
        self.charge(body.len())?;
        let existing = self
            .block(owner)?
            .links
            .get(NOTES)
            .into_iter()
            .flatten()
            .find(|k| {
                self.index.get(*k).is_some_and(|i| {
                    let n = self.at(*i);
                    n.ty == ty && n.template.as_deref() == template
                })
            })
            .cloned();
        let key = match existing {
            Some(key) => key,
            None => {
                let kind = template.unwrap_or(ty);
                let word = kind.rsplit('.').next().unwrap_or(kind);
                let key = format!("{owner}.{word}");
                self.new_id(&key)?;
                let (acf, journal) = self.structure()?;
                let at = acf.blocks.len();
                acf.blocks.push(Block {
                    id: key.clone(),
                    ty: ty.to_owned(),
                    template: template.map(str::to_owned),
                    name: None,
                    fields: Default::default(),
                    links: Default::default(),
                });
                if let Some(j) = journal {
                    j.undo.push(Undo::Added);
                }
                Arc::make_mut(&mut self.index).insert(key.clone(), at);
                let notes = self
                    .block_mut(owner)?
                    .links
                    .entry(NOTES.into())
                    .or_default();
                notes.push(key.clone());
                key
            }
        };
        let note = self.block_mut(&key)?;
        note.fields
            .insert("text".to_owned(), serde_json::json!(body));
        Ok(())
    }
    fn journal_entry(&mut self, undo: Undo) {
        if let Store::Owned {
            journal: Some(j), ..
        } = &mut self.store
        {
            j.undo.push(undo);
        }
    }
    /// Changes a block's id and every link, root and selection entry naming it.
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Diagnostic> {
        let (acf, mut journal) = self.structure()?;
        for (i, b) in acf.blocks.iter_mut().enumerate() {
            if b.id != from && !b.links.values().flatten().any(|t| t == from) {
                continue;
            }
            if let Some(j) = &mut journal {
                j.undo.push(Undo::Block(i, b.clone()));
            }
            if b.id == from {
                b.id = to.to_owned();
            }
            for t in b.links.values_mut().flatten() {
                if t == from {
                    *t = to.to_owned();
                }
            }
        }
        for (i, id) in acf.roots.iter_mut().enumerate() {
            if id == from {
                if let Some(j) = &mut journal {
                    j.undo.push(Undo::Entry(true, i, id.clone()));
                }
                *id = to.to_owned();
            }
        }
        if let Some(i) = self.selected.iter().position(|id| id == from) {
            self.journal_entry(Undo::Entry(false, i, from.to_owned()));
            Arc::make_mut(&mut self.selected)[i] = to.to_owned();
        }
        let index = Arc::make_mut(&mut self.index);
        if let Some(i) = index.remove(from) {
            index.insert(to.to_owned(), i);
        }
        Ok(())
    }

    /// `walk(root, kind)`: blocks breadth-first from `root` (first), each once. `"tree"`
    /// follows the links the block's type declares forward (the links that place blocks in
    /// the tree), `"allReferences"` every link, any other kind the links with that label.
    /// Targets in other ACFs are skipped.
    pub fn walk(
        &self,
        registry: &Registry,
        root: &str,
        kind: &str,
        limits: WalkLimits,
    ) -> Result<Vec<String>, Diagnostic> {
        self.position(root)?;
        let follow = |key: &str, label: &str| match kind {
            "tree" => self.index.get(key).is_some_and(|i| {
                registry
                    .links(&self.at(*i).ty)
                    .iter()
                    .any(|l| l.role == Role::Forward && l.label == label)
            }),
            "allReferences" => true,
            wanted => wanted == label,
        };
        let walked = traversal::walk(
            [root],
            |key| {
                let links = &self.at(*self.index.get(key)?).links;
                Some(
                    links
                        .iter()
                        .map(|(l, ts)| (l.as_str(), ts.iter().map(String::as_str).collect()))
                        .collect(),
                )
            },
            follow,
            traversal::Bounds {
                visits: limits.visits,
                edges: limits.edges,
                depth: limits.depth,
            },
            false,
        );
        let over = |what: &str, limit: usize| {
            error("script.limit", format!("walk exceeds {limit} {what}"))
        };
        match walked.stopped {
            Some(traversal::Stop::Visits) => Err(over("blocks", limits.visits)),
            Some(traversal::Stop::Edges) => Err(over("edges", limits.edges)),
            Some(traversal::Stop::Depth) => Err(over("levels", limits.depth)),
            None => Ok(walked.visits.into_iter().map(|v| v.key).collect()),
        }
    }
}

/// The note link and tag link every block has (common members).
const NOTES: &str = "notes";
const TAGS: &str = "tags";

/// A note kind, a type or a template: qualified, or a core kind's word (`summary`); `""` is any
/// note.
fn note_kind(registry: &Registry, kind: &str) -> Result<String, Diagnostic> {
    let full = if kind.is_empty() {
        NOTE.to_owned()
    } else if kind.contains('.') {
        kind.to_owned()
    } else {
        format!("core.{kind}")
    };
    if registry.note_kind(&full).is_none() {
        return Err(failure(format!("{kind} is not a kind of note")));
    }
    Ok(full)
}

/// A field as a sequence (Plugins Plus's trait vector): a list's items, a set scalar alone,
/// nothing when it's absent or null.
fn values<'b>(block: &'b Block, field: &str) -> Vec<&'b serde_json::Value> {
    match block.fields.get(field) {
        None | Some(serde_json::Value::Null) => Vec::new(),
        Some(serde_json::Value::Array(items)) => items.iter().collect(),
        Some(one) => vec![one],
    }
}

/// A field's value tag: what `TypeOf` says.
fn tag(value: Option<&serde_json::Value>) -> &'static str {
    use serde_json::Value as V;
    match value {
        None => "none",
        Some(V::String(_)) => "string",
        Some(V::Bool(_)) => "bool",
        Some(V::Number(n)) if n.is_i64() || n.is_u64() => "int",
        Some(V::Number(_)) => "float",
        Some(_) => "json",
    }
}

/// An optional index argument, 0 when left out.
fn index_of_arg(args: &[RuntimeValue], at: usize) -> Result<usize, Diagnostic> {
    match args.get(at) {
        None => Ok(0),
        Some(v) => usize::try_from(v.integer()?).map_err(|_| failure("An index can't be negative")),
    }
}

/// A value as the getter asked for it; the wrong type fails with the field's name.
fn typed(op: Op, value: serde_json::Value, field: &str) -> Result<RuntimeValue, Diagnostic> {
    let wrong = |want: &str| {
        error(
            "script.field-type",
            format!("{field} holds {}, not {want}", tag(Some(&value))),
        )
    };
    Ok(match op {
        Op::GetString => {
            RuntimeValue::Str(value.as_str().ok_or_else(|| wrong("string"))?.to_owned())
        }
        Op::GetInt => RuntimeValue::Int(value.as_i64().ok_or_else(|| wrong("int"))?),
        Op::GetFloat => RuntimeValue::Float(value.as_f64().ok_or_else(|| wrong("float"))?),
        Op::GetBool => RuntimeValue::Bool(value.as_bool().ok_or_else(|| wrong("bool"))?),
        _ => crate::functions::json_value(value)?,
    })
}

/// A field's declared type on `ty`: `None` for an open field. A name neither declares nor
/// accepts is `script.unknown-field`.
pub(crate) fn declared_field(
    registry: &Registry,
    ty: &str,
    field: &str,
) -> Result<Option<FieldType>, Diagnostic> {
    if let Some(f) = registry.fields(ty).iter().find(|f| f.name == field) {
        return Ok(Some(f.ty));
    }
    if registry.open_fields(ty) {
        return Ok(None);
    }
    Err(error(
        "script.unknown-field",
        format!("{ty} has no field {field}"),
    ))
}

/// The slot a member of `ty` compiles to: its place in every layout of the type, common members
/// first. `None` when the type has no descriptor.
pub(crate) fn slot_of(registry: &Registry, ty: &str, field: &str) -> Option<usize> {
    let d = pw_core::encoding::descriptor(registry, ty).ok()?;
    let at = d.members.iter().position(|m| m.name == field)?;
    Some(pw_core::layout::COMMON.len() + at)
}

/// A field as its declared type: null when an optional one is absent, and a diagnostic when a
/// required one is, or the stored value isn't its kind. A value outside its slot still reads.
fn read_field(registry: &Registry, block: &Block, field: &str) -> Result<RuntimeValue, Diagnostic> {
    use serde_json::Value as V;
    let fields = registry.fields(&block.ty);
    let decl = fields.iter().find(|f| f.name == field);
    let invalid = |why: &str| {
        error(
            "script.invalid-value",
            format!("{} {field}: {why}", block.id),
        )
    };
    let Some(found) = block.fields.get(field) else {
        return match decl {
            Some(d) if d.required => Err(invalid("a required field is missing")),
            _ => Ok(RuntimeValue::Null),
        };
    };
    let Some(d) = decl else {
        return crate::functions::json_value(found.clone());
    };
    Ok(match (d.ty, found) {
        (FieldType::String, V::String(s)) => RuntimeValue::Str(s.clone()),
        (FieldType::Bool, V::Bool(b)) => RuntimeValue::Bool(*b),
        (FieldType::Int, V::Number(n)) if n.is_i64() => {
            RuntimeValue::Int(n.as_i64().unwrap_or_default())
        }
        (FieldType::Int, V::Number(n)) if n.is_u64() => {
            return Err(error(
                "script.int-range",
                format!("{} {field}: {n} doesn't fit an int", block.id),
            ))
        }
        // An integer in a `float` field reads as that float.
        (FieldType::Float, V::Number(n)) => RuntimeValue::Float(n.as_f64().unwrap_or_default()),
        (FieldType::StringList, V::Array(items)) if items.iter().all(V::is_string) => {
            RuntimeValue::Array(
                (items.iter().filter_map(V::as_str))
                    .map(|s| RuntimeValue::Str(s.to_owned()))
                    .collect(),
            )
        }
        (FieldType::Json, v) => crate::functions::json_value(v.clone())?,
        _ => return Err(invalid("the stored value isn't of its kind")),
    })
}

/// Whether `name` is a member of `block`: a built-in keeps its meaning, and any other name after a
/// dot is a field.
pub(crate) fn is_member(name: &str) -> bool {
    MEMBERS
        .iter()
        .any(|m| m.receiver == Receiver::Block && m.name == name)
}

/// Whether `value` is what a field of type `declared` holds, one item of it for a list.
fn check_value(
    declared: Option<FieldType>,
    value: &serde_json::Value,
    field: &str,
) -> Result<(), Diagnostic> {
    let fits = match declared {
        None | Some(FieldType::Json) => true,
        Some(FieldType::String | FieldType::StringList) => value.is_string(),
        Some(FieldType::Int) => value.is_i64() || value.is_u64(),
        Some(FieldType::Float) => value.is_number(),
        Some(FieldType::Bool) => value.is_boolean(),
    };
    if fits {
        Ok(())
    } else {
        Err(error(
            "script.field-type",
            format!("{field} doesn't take {}", tag(Some(value))),
        ))
    }
}

/// The field's list, made one if it's absent.
fn list_of<'b>(block: &'b mut Block, field: &str) -> &'b mut Vec<serde_json::Value> {
    let slot = block
        .fields
        .entry(field.to_owned())
        .or_insert_with(|| serde_json::Value::Array(Vec::new()));
    if !slot.is_array() {
        *slot = serde_json::Value::Array(vec![slot.take()]);
    }
    slot.as_array_mut().expect("just made a list")
}

/// Exact equality of what two blocks say, their identity aside.
fn equivalent(a: &Block, b: &Block) -> bool {
    a.ty == b.ty && a.name == b.name && a.fields == b.fields && a.links == b.links
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reg() -> Registry {
        let pack = r#"{"namespace":"p","types":[{"id":"t","number":1,"title":"T","fields":[
            {"name":"a","number":1,"type":"int"},
            {"name":"s","number":2,"type":"string"}]}]}"#;
        let (reg, d) = Registry::build([("p".to_owned(), serde_json::from_str(pack).unwrap())]);
        assert!(d.is_empty(), "{d:?}");
        reg
    }

    #[test]
    fn a_compiled_field_reads_its_row_and_leaves_the_rest_to_the_named_path() {
        let reg = reg();
        let cf: ConceptFile = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1,
            "blocks": [{ "id": "x", "type": "p.t", "fields": { "a": 7, "s": 1 } }]
        }))
        .unwrap();
        let rows = Arc::new(cf.document(&reg).unwrap());
        let source = Arc::new(Source::of_rows(rows));
        let doc = Document::shared(
            source.clone(),
            Arc::new(index_of_ids(&source.ids())),
            String::new(),
            Arc::new(vec![]),
            1024,
        );
        let a = slot_of(&reg, "p.t", "a").unwrap();
        assert_eq!(doc.bound("x", "a", a), Some(RuntimeValue::Int(7)));
        // Nothing asked for a block, so nothing built one.
        assert!(source.blocks.iter().all(|c| c.get().is_none()));
        // A spilled value and a binding for another layout go by name.
        let s = slot_of(&reg, "p.t", "s").unwrap();
        assert_eq!(doc.bound("x", "s", s), None);
        assert_eq!(doc.bound("x", "a", s), None);
    }
}

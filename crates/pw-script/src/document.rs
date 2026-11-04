//! Block and file handles over a run's candidate (contract "Handles: blocks and files over a
//! candidate"). Every member a script may use is in [`MEMBERS`], the one table the compiler
//! types against and the VM dispatches through; there is no other access to the document.
//! Nothing here names a concept type: `Is` asks the registry, `walk(root, "tree")` follows the
//! links the registry declares forward.
use std::collections::{HashMap, HashSet, VecDeque};

use pw_core::acf::{qualifier, Block, ConceptFile};
use pw_core::registry::{Registry, Role};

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

/// The document a run works on: a private candidate of one ACF, its Work Space path and the
/// blocks of the captured scope.
pub(crate) struct Document {
    pub acf: ConceptFile,
    pub path: String,
    /// The captured scope's blocks, in document order.
    pub selected: Vec<String>,
    /// Block id to its index in `acf.blocks`.
    index: HashMap<String, usize>,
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
}

/// Breadth-first walk bounds: blocks visited, edges followed and depth.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WalkLimits {
    pub visits: usize,
    pub edges: usize,
    pub depth: usize,
}

impl Document {
    pub fn new(acf: ConceptFile, path: String, selected: Vec<String>, max_written: usize) -> Self {
        let mut doc = Document {
            acf,
            path,
            selected: Vec::new(),
            index: HashMap::new(),
            written: 0,
            max_written,
            generation: 0,
            renames: Vec::new(),
            removed: HashSet::new(),
            recreated: Vec::new(),
        };
        doc.reindex();
        let wanted: HashSet<String> = selected.into_iter().collect();
        doc.selected = doc
            .acf
            .blocks
            .iter()
            .filter(|b| wanted.contains(&b.id))
            .map(|b| b.id.clone())
            .collect();
        doc
    }
    fn reindex(&mut self) {
        self.index = self
            .acf
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| (b.id.clone(), i))
            .collect();
    }
    fn position(&self, id: &str) -> Result<usize, Diagnostic> {
        self.index
            .get(id)
            .copied()
            .ok_or_else(|| failure(format!("This file has no block {id}")))
    }
    fn block(&self, id: &str) -> Result<&Block, Diagnostic> {
        Ok(&self.acf.blocks[self.position(id)?])
    }
    fn block_mut(&mut self, id: &str) -> Result<&mut Block, Diagnostic> {
        let i = self.position(id)?;
        Ok(&mut self.acf.blocks[i])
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
            Op::Is => RuntimeValue::Bool(registry.is_a(&self.block(this)?.ty, &text(0)?)),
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
                let ids = self
                    .acf
                    .blocks
                    .iter()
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
                self.rename(&from, &to);
                self.renames.push((from.clone(), to.clone()));
                return Ok((RuntimeValue::Null, Some((from, to))));
            }
            Op::Path => RuntimeValue::Str(self.path.clone()),
            Op::Blocks => Self::handles(self.acf.blocks.iter().map(|b| b.id.clone()).collect())?,
            Op::SelectedBlocks => Self::handles(self.selected.clone())?,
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
                self.index.insert(id.clone(), self.acf.blocks.len());
                self.acf.blocks.push(Block {
                    id: id.clone(),
                    ty,
                    template: None,
                    name: None,
                    fields: Default::default(),
                    links: Default::default(),
                });
                RuntimeValue::Block(id)
            }
            Op::Remove => {
                let id = args[0].block()?.to_owned();
                let at = self.position(&id)?;
                self.generation += 1;
                self.removed.insert(id.clone());
                self.acf.blocks.remove(at);
                self.acf.roots.retain(|r| *r != id);
                self.selected.retain(|s| *s != id);
                for b in &mut self.acf.blocks {
                    for targets in b.links.values_mut() {
                        targets.retain(|t| *t != id);
                    }
                    b.links.retain(|_, targets| !targets.is_empty());
                }
                self.reindex();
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
    /// Changes a block's id and every link, root and selection entry naming it.
    fn rename(&mut self, from: &str, to: &str) {
        for b in &mut self.acf.blocks {
            if b.id == from {
                b.id = to.to_owned();
            }
            for t in b.links.values_mut().flatten() {
                if t == from {
                    *t = to.to_owned();
                }
            }
        }
        for id in self.acf.roots.iter_mut().chain(self.selected.iter_mut()) {
            if id == from {
                *id = to.to_owned();
            }
        }
        if let Some(i) = self.index.remove(from) {
            self.index.insert(to.to_owned(), i);
        }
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
        let over = |what: &str, limit: usize| {
            error("script.limit", format!("walk exceeds {limit} {what}"))
        };
        let mut seen: HashSet<&str> = HashSet::from([root]);
        let mut out = vec![root.to_owned()];
        let mut queue = VecDeque::from([(root, 0usize)]);
        let mut edges = 0usize;
        while let Some((id, depth)) = queue.pop_front() {
            let block = self.block(id)?;
            let labels: Vec<&str> = match kind {
                "tree" => {
                    let mut labels = Vec::new();
                    for l in registry.links(&block.ty) {
                        if l.role == Role::Forward && !labels.contains(&l.label.as_str()) {
                            labels.push(l.label.as_str());
                        }
                    }
                    labels
                }
                "allReferences" => block.links.keys().map(String::as_str).collect(),
                label => vec![label],
            };
            for label in labels {
                for target in block.links.get(label).into_iter().flatten() {
                    edges += 1;
                    if edges > limits.edges {
                        return Err(over("edges", limits.edges));
                    }
                    if !self.local(target) || !seen.insert(target.as_str()) {
                        continue;
                    }
                    if depth + 1 > limits.depth {
                        return Err(over("levels", limits.depth));
                    }
                    if out.len() >= limits.visits {
                        return Err(over("blocks", limits.visits));
                    }
                    out.push(target.clone());
                    queue.push_back((target.as_str(), depth + 1));
                }
            }
        }
        Ok(out)
    }
}

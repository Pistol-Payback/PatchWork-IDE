//! An ACF in memory: blocks as real structs, one fixed-stride table per layout, strings as
//! handles (design `patchscript-acf-runtime.md` §5, `acf-binary-encoding.md` §2).
//!
//! A block is a row of its layout's table: a header, its members at the offsets
//! [`BlockLayout`] gives, and its present bits. Absent is a clear bit, so absent, empty and null
//! stay distinct. What a row can't hold goes to the block's **spill** rather than being refused,
//! so a file that doesn't match its descriptor still round-trips and validation reports it: an
//! undeclared member, a value of the wrong kind, a null. Variable data sits in arenas the rows
//! hold spans into.
//!
//! Rows are read by offset. Nothing here names a member by string except [`BlockLayout::slot`],
//! for callers that hold only a name.

use std::collections::HashSet;
use std::sync::Arc;

use serde_json::{Map, Number, Value};

use crate::acf::{Block, ConceptFile};
use crate::encoding::{Decoded, Descriptor, PackIdentity, PluginEntry, TemplateEntry, TypeEntry};
use crate::layout::{BlockLayout, MemberSlot, SlotKind};
use crate::registry::{Diagnostic, Registry, TypeIx};
use crate::strings::{FixedStringIdMap, FixedStringPool, FixedStringPtr};
use crate::view::{BlockRef, FieldsRef, LinksRef, Repr, TargetsRef, ValueRef};

/// A block of a document: its stable index.
pub type BlockIx = u32;

/// A run of an arena, as it sits in a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub at: u32,
    pub len: u32,
}

/// A link target: a block of this document, or a key it doesn't hold (a mounted block `q/key`, or
/// a dangling key of an invalid document).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Local(BlockIx),
    Key(FixedStringPtr),
}

/// A value outside a row (16 bytes, Plugins Plus's `AuxValue`): every wire value tag.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tagged {
    Null,
    Bool(bool),
    Int(i64),
    UInt(u64),
    /// Exact bits.
    Float(u64),
    Str(FixedStringPtr),
    Array(Span),
    Object(Span),
}

/// What a block's row couldn't hold.
#[derive(Debug, Clone, Default, PartialEq)]
struct Spill {
    fields: Vec<(FixedStringPtr, Tagged)>,
    links: Vec<(FixedStringPtr, Span)>,
}

/// A layout's rows.
#[derive(Debug, Clone, PartialEq)]
struct Table {
    /// The installed type, or `None` for a frozen block's recorded one or a type no registry holds.
    type_ix: Option<TypeIx>,
    layout: Arc<BlockLayout>,
    rows: Vec<u8>,
}

impl Table {
    fn row(&self, row: u32) -> &[u8] {
        let (stride, at) = (self.layout.stride as usize, row as usize);
        &self.rows[at * stride..(at + 1) * stride]
    }
}

/// A template's base and member labels, if it has any.
pub type Labels<'a> = Option<(&'a str, &'a std::collections::BTreeMap<String, String>)>;

/// An ACF in memory.
#[derive(Debug, Clone)]
pub struct Document {
    /// This snapshot's number, process-wide and never reused, so equal numbers mean the same input.
    pub generation: u64,
    pub strings: Arc<FixedStringPool>,
    pub schema_version: u32,
    pub plugins: Vec<PluginEntry>,
    pub types: Vec<TypeEntry>,
    pub templates: Vec<TemplateEntry>,
    /// Keys of frozen blocks.
    pub frozen: Vec<String>,
    pub notes: Vec<Diagnostic>,
    tables: Vec<Table>,
    /// Which type-table entry's table, and which row.
    blocks: Vec<(u32, u32)>,
    /// Template label lists: `(template entry, table, list)`, each list lined up with the table's
    /// layout names, 0 meaning the real name. Only templates that label anything.
    labels: Vec<(u32, u32, Box<[u32]>)>,
    keys: FixedStringIdMap<BlockIx>,
    roots: Vec<Target>,
    targets: Vec<Target>,
    lists: Vec<FixedStringPtr>,
    values: Vec<Tagged>,
    entries: Vec<(FixedStringPtr, Tagged)>,
    spills: Vec<Spill>,
}

fn write(row: &mut [u8], at: u32, bytes: &[u8]) {
    let at = at as usize;
    row[at..at + bytes.len()].copy_from_slice(bytes);
}

fn u32_at(row: &[u8], at: u32) -> u32 {
    let at = at as usize;
    u32::from_ne_bytes(row[at..at + 4].try_into().expect("four bytes"))
}

fn u64_at(row: &[u8], at: u32) -> u64 {
    let at = at as usize;
    u64::from_ne_bytes(row[at..at + 8].try_into().expect("eight bytes"))
}

/// The next snapshot's number: one counter for the process.
fn next_generation() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

const KEY_AT: u32 = 0;
const NAME_AT: u32 = 4;
const TEMPLATE_AT: u32 = 8;
/// Where a row holds its spill index: 0 is none.
pub const SPILL_AT: u32 = 12;

impl Document {
    /// A document with nothing in it.
    pub fn empty(schema_version: u32, strings: Arc<FixedStringPool>) -> Document {
        Document {
            generation: next_generation(),
            strings,
            schema_version,
            plugins: Vec::new(),
            types: Vec::new(),
            templates: Vec::new(),
            frozen: Vec::new(),
            labels: Vec::new(),
            notes: Vec::new(),
            tables: Vec::new(),
            blocks: Vec::new(),
            keys: FixedStringIdMap::new(),
            roots: Vec::new(),
            targets: Vec::new(),
            lists: Vec::new(),
            values: Vec::new(),
            entries: Vec::new(),
            spills: Vec::new(),
        }
    }

    /// A draft in rows, validated here. Layouts come from the registry; a type it doesn't hold, or
    /// can't number, has an empty layout, so all of its blocks' members are spill and validation
    /// can report them. Strings go into `pool`.
    pub fn of_draft(
        draft: &ConceptFile,
        reg: &Registry,
        pool: Arc<FixedStringPool>,
    ) -> Result<Document, String> {
        Document::lay_out(draft, reg, pool, None)
    }

    /// An edit's candidate in rows, over `previous`'s pool: its strings have the handles every
    /// other candidate of the session gets. A frozen block keeps the layout its file recorded,
    /// which the installed type may not share, and what the file recorded stays with the document.
    pub fn of_edit(
        draft: &ConceptFile,
        reg: &Registry,
        previous: &Document,
    ) -> Result<Document, String> {
        let pool = Arc::clone(&previous.strings);
        Document::lay_out(draft, reg, pool, Some(previous))
    }

    fn lay_out(
        draft: &ConceptFile,
        reg: &Registry,
        pool: Arc<FixedStringPool>,
        previous: Option<&Document>,
    ) -> Result<Document, String> {
        let mut doc = Document::empty(draft.schema_version, pool);
        if let Some(p) = previous {
            doc.plugins = p.plugins.clone();
            doc.frozen = p.frozen.clone();
            doc.notes = p.notes.clone();
        }
        let frozen: std::collections::HashSet<&str> = previous
            .iter()
            .flat_map(|p| &p.frozen)
            .map(String::as_str)
            .collect();
        // The type entry a frozen block keeps: a new block of that type takes the installed one.
        let kept = |b: &Block| {
            let p = previous.filter(|_| frozen.contains(b.id.as_str()))?;
            let (t, _) = p.blocks[p.find(&b.id)? as usize];
            (p.types[t as usize].qualified_name == b.ty).then_some(t)
        };
        let mut table_at: std::collections::HashMap<(&str, Option<u32>), u32> = Default::default();
        for b in &draft.blocks {
            let k = kept(b);
            if table_at.contains_key(&(b.ty.as_str(), k)) {
                continue;
            }
            let (layout, entry) = match k.zip(previous) {
                Some((t, p)) => (
                    Arc::clone(&p.tables[t as usize].layout),
                    p.types[t as usize].clone(),
                ),
                None => {
                    let d = crate::encoding::descriptor(reg, &b.ty)
                        .unwrap_or_else(|_| Descriptor::empty());
                    let bytes = d.to_bytes();
                    let hash: [u8; 32] = sha2::Digest::finalize(
                        <sha2::Sha256 as sha2::Digest>::new_with_prefix(&bytes),
                    )
                    .into();
                    let entry = TypeEntry {
                        local_type: 0,
                        qualified_name: b.ty.clone(),
                        descriptor: bytes,
                        descriptor_sha256: hash,
                    };
                    let rt = reg.get(&b.ty);
                    let plugin = rt.map_or("", |t| t.plugin.as_str());
                    let number = rt.and_then(|t| t.decl.number).unwrap_or_default();
                    let layout = BlockLayout::of(&d, hash, plugin, number, &doc.strings)?;
                    (Arc::new(layout), entry)
                }
            };
            table_at.insert((&b.ty, k), doc.tables.len() as u32);
            doc.tables.push(Table {
                type_ix: if k.is_some() { None } else { reg.ix(&b.ty) },
                layout,
                rows: Vec::new(),
            });
            doc.types.push(entry);
        }
        let mut templates: Vec<TemplateEntry> = Vec::new();
        for t in draft.blocks.iter().filter_map(|b| b.template.as_deref()) {
            if !templates.iter().any(|e| e.qualified_name == t) {
                let recorded = previous
                    .and_then(|p| p.templates.iter().find(|e| e.qualified_name == t))
                    .cloned();
                templates.push(recorded.unwrap_or_else(|| TemplateEntry {
                    local_template: 0,
                    qualified_name: t.to_owned(),
                }));
            }
        }
        for (ix, b) in draft.blocks.iter().enumerate() {
            let key = doc.strings.intern(&b.id)?;
            if doc.keys.get(key).is_none() {
                doc.keys.insert(key, ix as BlockIx);
            }
        }
        for b in &draft.blocks {
            doc.add_block(table_at[&(b.ty.as_str(), kept(b))], b, &templates)?;
        }
        doc.templates = templates;
        doc.roots = doc.targets_of(&draft.roots)?;
        doc.bind(reg)?;
        Ok(doc)
    }

    /// A draft in rows with no registry to hand: every member is spill, read the same way. For a
    /// run's candidate, which a read only looks at.
    pub fn of_candidate(draft: &ConceptFile) -> Result<Document, String> {
        Document::of_draft(draft, &Registry::empty(), Arc::new(FixedStringPool::new()))
    }

    /// The pack identities this document's file recorded.
    pub fn recorded_packs(&self) -> std::collections::BTreeMap<String, PackIdentity> {
        self.plugins
            .iter()
            .map(|p| (p.id.clone(), p.pack.clone()))
            .collect()
    }

    /// Every block, in stored order.
    pub fn blocks(&self) -> impl ExactSizeIterator<Item = BlockRef<'_>> + Clone + '_ {
        (0..self.len() as BlockIx).map(|b| self.at(b))
    }

    /// The block at `b`.
    pub fn at(&self, b: BlockIx) -> BlockRef<'_> {
        BlockRef {
            doc: self,
            ix: b,
            id: self.key(b),
            ty: self.type_name(b),
            template: self.template_of(b),
            name: self.name(b),
            fields: FieldsRef { doc: self, ix: b },
            links: LinksRef { doc: self, ix: b },
        }
    }

    /// The block with this key.
    pub fn get(&self, key: &str) -> Option<BlockRef<'_>> {
        self.find(key).map(|b| self.at(b))
    }

    /// The blocks shown at the top of the tree.
    pub fn roots(&self) -> Vec<&str> {
        self.roots.iter().map(|t| self.target_key(*t)).collect()
    }

    fn template_of(&self, b: BlockIx) -> Option<&str> {
        let at = u32_at(self.row(b), TEMPLATE_AT);
        (at != 0).then(|| self.templates[at as usize - 1].qualified_name.as_str())
    }

    pub(crate) fn lists_in(&self, s: Span) -> &[FixedStringPtr] {
        &self.lists[s.at as usize..(s.at + s.len) as usize]
    }

    pub(crate) fn values_in(&self, s: Span) -> &[Tagged] {
        &self.values[s.at as usize..(s.at + s.len) as usize]
    }

    pub(crate) fn entries_in(&self, s: Span) -> &[(FixedStringPtr, Tagged)] {
        &self.entries[s.at as usize..(s.at + s.len) as usize]
    }

    pub(crate) fn value_of(&self, t: Tagged) -> Value {
        self.value(t)
    }

    /// A member's value in its slot, read by offset. `None` isn't absence: see
    /// [`Document::spilled`].
    pub fn slot_ref(&self, b: BlockIx, s: &MemberSlot) -> Option<ValueRef<'_>> {
        if !self.present(b, s) {
            return None;
        }
        let row = self.row(b);
        let value = match s.kind {
            SlotKind::Links => return None,
            SlotKind::Str => Tagged::Str(FixedStringPtr::from_raw(u32_at(row, s.offset))?),
            SlotKind::Int => Tagged::Int(u64_at(row, s.offset) as i64),
            SlotKind::Float => Tagged::Float(u64_at(row, s.offset)),
            SlotKind::Bool => Tagged::Bool(row[s.offset as usize] != 0),
            SlotKind::Json => self.values[u32_at(row, s.offset) as usize - 1],
            SlotKind::StrList => {
                return Some(ValueRef {
                    doc: self,
                    value: Repr::List(self.span_at(b, s)),
                })
            }
        };
        Some(ValueRef {
            doc: self,
            value: Repr::Tagged(value),
        })
    }

    /// The field `name` of a block, in its row or its spill.
    pub(crate) fn field(&self, b: BlockIx, name: &str) -> Option<ValueRef<'_>> {
        let name = self.strings.find(name)?;
        let slot = self
            .layout(b)
            .slot_named(name, |s| s.kind != SlotKind::Links);
        if let Some(v) = slot.and_then(|s| self.slot_ref(b, s)) {
            return Some(v);
        }
        let spill = self.spill(b)?;
        let (_, t) = spill.fields.iter().find(|(k, _)| *k == name)?;
        Some(ValueRef {
            doc: self,
            value: Repr::Tagged(*t),
        })
    }

    pub(crate) fn fields_of(&self, b: BlockIx) -> Vec<(&str, ValueRef<'_>)> {
        let mut out: Vec<(&str, ValueRef<'_>)> = Vec::new();
        let layout = self.layout(b);
        for (s, n) in layout.slots.iter().zip(&layout.names) {
            if let Some(v) = self.slot_ref(b, s) {
                out.push((self.strings.get(*n), v));
            }
        }
        if let Some(spill) = self.spill(b) {
            for (k, t) in &spill.fields {
                let v = ValueRef {
                    doc: self,
                    value: Repr::Tagged(*t),
                };
                out.push((self.strings.get(*k), v));
            }
        }
        out.sort_by_key(|(k, _)| *k);
        out
    }

    /// The link `label` of a block, in its row or its spill.
    pub(crate) fn link(&self, b: BlockIx, label: &str) -> Option<TargetsRef<'_>> {
        let label = self.strings.find(label)?;
        let slot = self
            .layout(b)
            .slot_named(label, |s| s.kind == SlotKind::Links);
        if let Some(targets) = slot.and_then(|s| self.links_at(b, s)) {
            return Some(TargetsRef { doc: self, targets });
        }
        let spill = self.spill(b)?;
        let (_, s) = spill.links.iter().find(|(k, _)| *k == label)?;
        Some(TargetsRef {
            doc: self,
            targets: &self.targets[s.at as usize..(s.at + s.len) as usize],
        })
    }

    pub(crate) fn links_of(&self, b: BlockIx) -> Vec<(&str, TargetsRef<'_>)> {
        let mut out: Vec<(&str, TargetsRef<'_>)> = Vec::new();
        let layout = self.layout(b);
        for (s, n) in layout.slots.iter().zip(&layout.names) {
            if let Some(targets) = self.links_at(b, s) {
                out.push((self.strings.get(*n), TargetsRef { doc: self, targets }));
            }
        }
        if let Some(spill) = self.spill(b) {
            for (k, s) in &spill.links {
                let targets = &self.targets[s.at as usize..(s.at + s.len) as usize];
                out.push((self.strings.get(*k), TargetsRef { doc: self, targets }));
            }
        }
        out.sort_by_key(|(k, _)| *k);
        out
    }

    /// Lay a decoded file out in rows. `layout` comes from the file's own descriptors, so a block
    /// of a missing plugin has its struct too.
    pub fn of(d: &Decoded) -> Result<Document, String> {
        let mut doc = Document::empty(d.acf.schema_version, Arc::new(FixedStringPool::new()));
        doc.plugins = d.plugins.clone();
        doc.types = (d.types.iter().zip(&d.installed))
            .map(|(t, now)| now.as_ref().unwrap_or(t).clone())
            .collect();
        doc.templates = d.templates.clone();
        doc.frozen = d.frozen.clone();
        doc.notes = d.notes.clone();
        for (at, recorded) in d.types.iter().enumerate() {
            // A compatible change mounts in the installed layout, so no row changes stride later.
            let t = d
                .installed
                .get(at)
                .and_then(Option::as_ref)
                .unwrap_or(recorded);
            let descriptor = Descriptor::from_bytes(&t.descriptor).map_err(|e| e.message)?;
            let plugin = d.plugins.get((t.local_type >> 32) as usize);
            let plugin = plugin.map_or("", |p| p.id.as_str());
            let layout = BlockLayout::of(
                &descriptor,
                t.descriptor_sha256,
                plugin,
                t.local_type as u32,
                &doc.strings,
            )?;
            doc.tables.push(Table {
                type_ix: None,
                layout: Arc::new(layout),
                rows: Vec::new(),
            });
        }
        let table_of = |ty: &str| d.types.iter().position(|t| t.qualified_name == ty);
        // Keys first: a link names a block by its index whichever comes first.
        for (ix, b) in d.acf.blocks.iter().enumerate() {
            let key = doc.strings.intern(&b.id)?;
            if doc.keys.get(key).is_none() {
                doc.keys.insert(key, ix as BlockIx);
            }
        }
        for b in &d.acf.blocks {
            let t = table_of(&b.ty).ok_or_else(|| format!("no type entry for `{}`", b.ty))?;
            doc.add_block(t as u32, b, &d.templates)?;
        }
        let roots = d.acf.roots.clone();
        doc.roots = doc.targets_of(&roots)?;
        Ok(doc)
    }

    fn add_block(
        &mut self,
        table: u32,
        b: &Block,
        templates: &[TemplateEntry],
    ) -> Result<(), String> {
        let layout = Arc::clone(&self.tables[table as usize].layout);
        let mut row = vec![0u8; layout.stride as usize];
        let key = self.strings.intern(&b.id)?;
        write(&mut row, KEY_AT, &key.raw().to_ne_bytes());
        if let Some(name) = &b.name {
            write(
                &mut row,
                NAME_AT,
                &self.strings.intern(name)?.raw().to_ne_bytes(),
            );
        }
        if let Some(t) = &b.template {
            let at = templates.iter().position(|e| e.qualified_name == *t);
            let at = at.ok_or_else(|| format!("no template entry for `{t}`"))?;
            write(&mut row, TEMPLATE_AT, &(at as u32 + 1).to_ne_bytes());
        }
        let mut spill = Spill::default();
        for (name, value) in &b.fields {
            let slot = (self.strings.find(name))
                .and_then(|n| layout.slot_named(n, |s| s.kind != SlotKind::Links));
            if !slot.is_some_and(|s| self.put_field(&mut row, &layout, s, value).is_ok_and(|b| b)) {
                let k = self.strings.intern(name)?;
                let v = self.tagged(value)?;
                spill.fields.push((k, v));
            }
        }
        for (label, targets) in &b.links {
            let ts = self.targets_of(targets)?;
            let span = self.push_targets(ts);
            let slot = (self.strings.find(label))
                .and_then(|n| layout.slot_named(n, |s| s.kind == SlotKind::Links));
            match slot {
                Some(s) => {
                    write(&mut row, s.offset, &span_bytes(span));
                    mark(&mut row, &layout, s);
                }
                None => spill.links.push((self.strings.intern(label)?, span)),
            }
        }
        if spill != Spill::default() {
            self.spills.push(spill);
            write(
                &mut row,
                SPILL_AT,
                &(self.spills.len() as u32).to_ne_bytes(),
            );
        }
        let t = &mut self.tables[table as usize];
        let at = (t.rows.len() / layout.stride as usize) as u32;
        t.rows.extend_from_slice(&row);
        self.blocks.push((table, at));
        Ok(())
    }

    /// Put `value` in its slot; `false` if it doesn't fit the slot's kind.
    fn put_field(
        &mut self,
        row: &mut [u8],
        layout: &BlockLayout,
        s: &MemberSlot,
        value: &Value,
    ) -> Result<bool, String> {
        match (s.kind, value) {
            (SlotKind::Str, Value::String(x)) => {
                write(row, s.offset, &self.strings.intern(x)?.raw().to_ne_bytes());
            }
            (SlotKind::Int, Value::Number(n)) if n.is_i64() => {
                write(row, s.offset, &n.as_i64().unwrap_or(0).to_ne_bytes());
            }
            (SlotKind::Float, Value::Number(n)) if n.is_f64() => {
                let bits = n.as_f64().unwrap_or(0.0).to_bits();
                write(row, s.offset, &bits.to_ne_bytes());
            }
            (SlotKind::Bool, Value::Bool(x)) => write(row, s.offset, &[*x as u8]),
            (SlotKind::StrList, Value::Array(a)) if a.iter().all(Value::is_string) => {
                let at = self.lists.len() as u32;
                for x in a.iter().filter_map(Value::as_str) {
                    let p = self.strings.intern(x)?;
                    self.lists.push(p);
                }
                let span = Span {
                    at,
                    len: a.len() as u32,
                };
                write(row, s.offset, &span_bytes(span));
            }
            (SlotKind::Json, v) => {
                let tagged = self.tagged(v)?;
                self.values.push(tagged);
                write(row, s.offset, &(self.values.len() as u32).to_ne_bytes());
            }
            _ => return Ok(false),
        }
        mark(row, layout, s);
        Ok(true)
    }

    fn tagged(&mut self, v: &Value) -> Result<Tagged, String> {
        Ok(match v {
            Value::Null => Tagged::Null,
            Value::Bool(b) => Tagged::Bool(*b),
            Value::Number(n) => match (n.as_i64(), n.as_u64()) {
                (Some(i), _) => Tagged::Int(i),
                (_, Some(u)) => Tagged::UInt(u),
                _ => Tagged::Float(n.as_f64().unwrap_or(0.0).to_bits()),
            },
            Value::String(s) => Tagged::Str(self.strings.intern(s)?),
            Value::Array(a) => {
                let items = a
                    .iter()
                    .map(|x| self.tagged(x))
                    .collect::<Result<Vec<_>, _>>()?;
                let at = self.values.len() as u32;
                self.values.extend(items);
                Tagged::Array(Span {
                    at,
                    len: a.len() as u32,
                })
            }
            Value::Object(o) => {
                let mut items = Vec::with_capacity(o.len());
                for (k, x) in o {
                    items.push((self.strings.intern(k)?, self.tagged(x)?));
                }
                let at = self.entries.len() as u32;
                self.entries.extend(items);
                Tagged::Object(Span {
                    at,
                    len: o.len() as u32,
                })
            }
        })
    }

    fn targets_of(&self, targets: &[String]) -> Result<Vec<Target>, String> {
        targets
            .iter()
            .map(|t| {
                let key = self.strings.intern(t)?;
                Ok(match self.keys.get(key) {
                    Some(ix) => Target::Local(ix),
                    None => Target::Key(key),
                })
            })
            .collect()
    }

    fn push_targets(&mut self, ts: Vec<Target>) -> Span {
        let span = Span {
            at: self.targets.len() as u32,
            len: ts.len() as u32,
        };
        self.targets.extend(ts);
        span
    }

    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    fn table(&self, b: BlockIx) -> (&Table, u32) {
        let (t, row) = self.blocks[b as usize];
        (&self.tables[t as usize], row)
    }

    /// The block's struct, for reading by offset.
    pub fn row(&self, b: BlockIx) -> &[u8] {
        let (t, row) = self.table(b);
        t.row(row)
    }

    pub fn layout(&self, b: BlockIx) -> &Arc<BlockLayout> {
        &self.table(b).0.layout
    }

    /// A member's slot in the layout whose block type hash is `hash`, by its permanent identity.
    pub fn slot_by_ref(
        &self,
        hash: &[u8; 32],
        plugin: &str,
        declaring_type: u32,
        number: u32,
    ) -> Option<&MemberSlot> {
        let plugin = self.strings.find(plugin)?;
        // Two types with the same members share a hash, and a slot names its own type.
        let same = self.tables.iter().filter(|t| t.layout.hash == *hash);
        same.flat_map(|t| &t.layout.slots).find(|s| {
            s.declaring_plugin == plugin && s.declaring_type == declaring_type && s.number == number
        })
    }

    /// The name handles of the layout `hash` names, in slot order.
    pub fn names(&self, hash: &[u8; 32]) -> Option<&[FixedStringPtr]> {
        let t = self.tables.iter().find(|t| t.layout.hash == *hash)?;
        Some(&t.layout.names)
    }

    /// `template`'s labels for the layout `hash` names: a list lined up with its names, 0 meaning
    /// the real name. `None` when it labels nothing there.
    pub fn labels(&self, hash: &[u8; 32], template: &str) -> Option<&[u32]> {
        self.labels
            .iter()
            .find(|(t, table, _)| {
                self.templates[*t as usize].qualified_name == template
                    && self.tables[*table as usize].layout.hash == *hash
            })
            .map(|(_, _, list)| &**list)
    }

    /// Join this document to the plugin session: its tables to their installed types, unless their
    /// blocks are frozen, and its templates to their labels.
    pub fn bind(&mut self, reg: &Registry) -> Result<(), String> {
        let frozen: HashSet<u32> = (self.frozen.iter())
            .filter_map(|k| self.find(k))
            .map(|b| self.blocks[b as usize].0)
            .collect();
        for (at, table) in self.tables.iter_mut().enumerate() {
            if !frozen.contains(&(at as u32)) {
                table.type_ix = reg.ix(&self.types[at].qualified_name);
            }
        }
        self.bind_labels(&|t| reg.labels_of(t))
    }

    /// The installed type of block `b`, if it has one.
    pub fn type_ix(&self, b: BlockIx) -> Option<TypeIx> {
        self.table(b).0.type_ix
    }

    /// Lay out the label lists of this document's templates, each `find` answering a template's
    /// base and labels. A file holds no labels, so a document decoded alone has none until this.
    pub fn bind_labels<'a>(&mut self, find: &dyn Fn(&str) -> Labels<'a>) -> Result<(), String> {
        let mut out = Vec::new();
        for (ti, t) in self.templates.iter().enumerate() {
            let Some((base, labels)) = find(&t.qualified_name) else {
                continue;
            };
            if labels.is_empty() {
                continue;
            }
            for (at, table) in self.tables.iter().enumerate() {
                if self.types[at].qualified_name != base {
                    continue;
                }
                let list = (table.layout.names.iter())
                    .map(|n| match labels.get(self.strings.get(*n)) {
                        Some(l) => Ok(self.strings.intern(l)?.raw()),
                        None => Ok(0),
                    })
                    .collect::<Result<Box<[u32]>, String>>()?;
                out.push((ti as u32, at as u32, list));
            }
        }
        self.labels = out;
        Ok(())
    }

    /// Where the layout `hash` names keeps its present bits.
    pub fn present_offset(&self, hash: &[u8; 32]) -> Option<u32> {
        let t = self.tables.iter().find(|t| t.layout.hash == *hash)?;
        Some(t.layout.present_offset)
    }

    /// The block with this key: one handle lookup.
    pub fn find(&self, key: &str) -> Option<BlockIx> {
        self.keys.get(self.strings.find(key)?)
    }

    pub fn key(&self, b: BlockIx) -> &str {
        let raw = u32_at(self.row(b), KEY_AT);
        self.strings
            .get(FixedStringPtr::from_raw(raw).expect("every block has a key"))
    }

    pub fn name(&self, b: BlockIx) -> Option<&str> {
        let raw = u32_at(self.row(b), NAME_AT);
        FixedStringPtr::from_raw(raw).map(|p| self.strings.get(p))
    }

    /// The qualified name of the block's type.
    pub fn type_name(&self, b: BlockIx) -> &str {
        &self.types[self.blocks[b as usize].0 as usize].qualified_name
    }

    /// Whether the value is in the slot. A clear bit isn't absence: [`Document::spilled`] may hold
    /// it, so this and the `*_at` reads below are the row alone, for what also reads the spill.
    fn present(&self, b: BlockIx, s: &MemberSlot) -> bool {
        let (t, row) = self.table(b);
        let at = t.layout.present_offset as usize + (s.present / 8) as usize;
        t.row(row)[at] & (1 << (s.present % 8)) != 0
    }

    fn str_at(&self, b: BlockIx, s: &MemberSlot) -> Option<&str> {
        let set = self.present(b, s) && s.kind == SlotKind::Str;
        set.then(|| u32_at(self.row(b), s.offset))
            .and_then(FixedStringPtr::from_raw)
            .map(|p| self.strings.get(p))
    }

    fn int_at(&self, b: BlockIx, s: &MemberSlot) -> Option<i64> {
        (self.present(b, s) && s.kind == SlotKind::Int)
            .then(|| u64_at(self.row(b), s.offset) as i64)
    }

    fn float_at(&self, b: BlockIx, s: &MemberSlot) -> Option<f64> {
        (self.present(b, s) && s.kind == SlotKind::Float)
            .then(|| f64::from_bits(u64_at(self.row(b), s.offset)))
    }

    fn bool_at(&self, b: BlockIx, s: &MemberSlot) -> Option<bool> {
        (self.present(b, s) && s.kind == SlotKind::Bool)
            .then(|| self.row(b)[s.offset as usize] != 0)
    }

    fn span_at(&self, b: BlockIx, s: &MemberSlot) -> Span {
        let row = self.row(b);
        Span {
            at: u32_at(row, s.offset),
            len: u32_at(row, s.offset + 4),
        }
    }

    fn list_at(&self, b: BlockIx, s: &MemberSlot) -> Option<&[FixedStringPtr]> {
        (self.present(b, s) && s.kind == SlotKind::StrList).then(|| {
            let span = self.span_at(b, s);
            &self.lists[span.at as usize..(span.at + span.len) as usize]
        })
    }

    fn links_at(&self, b: BlockIx, s: &MemberSlot) -> Option<&[Target]> {
        (self.present(b, s) && s.kind == SlotKind::Links).then(|| {
            let span = self.span_at(b, s);
            &self.targets[span.at as usize..(span.at + span.len) as usize]
        })
    }

    /// A target as its key.
    pub fn target_key(&self, t: Target) -> &str {
        match t {
            Target::Local(b) => self.key(b),
            Target::Key(k) => self.strings.get(k),
        }
    }

    /// A member of block `b`'s own layout, by its permanent identity.
    pub fn slot_of(&self, b: BlockIx, plugin: &str, ty: u32, number: u32) -> Option<&MemberSlot> {
        let plugin = self.strings.find(plugin)?;
        let layout = self.layout(b);
        (layout.slots.iter())
            .find(|s| s.declaring_plugin == plugin && s.declaring_type == ty && s.number == number)
    }

    /// A member's value in the block's spill: what its slot couldn't hold.
    pub fn spilled(&self, b: BlockIx, s: &MemberSlot) -> Option<Tagged> {
        let name = self.layout(b).name_of(s);
        let spill = self.spill(b)?;
        spill.fields.iter().find(|(k, _)| *k == name).map(|f| f.1)
    }

    fn spill(&self, b: BlockIx) -> Option<&Spill> {
        let at = u32_at(self.row(b), SPILL_AT);
        (at != 0).then(|| &self.spills[at as usize - 1])
    }

    fn value(&self, t: Tagged) -> Value {
        match t {
            Tagged::Null => Value::Null,
            Tagged::Bool(b) => Value::Bool(b),
            Tagged::Int(i) => Value::Number(i.into()),
            Tagged::UInt(u) => Value::Number(u.into()),
            Tagged::Float(bits) => Number::from_f64(f64::from_bits(bits))
                .map(Value::Number)
                .unwrap_or(Value::Null),
            Tagged::Str(p) => Value::String(self.strings.get(p).to_owned()),
            Tagged::Array(s) => Value::Array(
                self.values[s.at as usize..(s.at + s.len) as usize]
                    .iter()
                    .map(|x| self.value(*x))
                    .collect(),
            ),
            Tagged::Object(s) => {
                let mut o = Map::new();
                for (k, x) in &self.entries[s.at as usize..(s.at + s.len) as usize] {
                    o.insert(self.strings.get(*k).to_owned(), self.value(*x));
                }
                Value::Object(o)
            }
        }
    }

    fn slot_value(&self, b: BlockIx, s: &MemberSlot) -> Option<Value> {
        if !self.present(b, s) {
            return None;
        }
        Some(match s.kind {
            SlotKind::Str => Value::String(self.str_at(b, s)?.to_owned()),
            SlotKind::Int => Value::Number(self.int_at(b, s)?.into()),
            SlotKind::Float => Value::Number(Number::from_f64(self.float_at(b, s)?)?),
            SlotKind::Bool => Value::Bool(self.bool_at(b, s)?),
            SlotKind::StrList => Value::Array(
                self.list_at(b, s)?
                    .iter()
                    .map(|p| Value::String(self.strings.get(*p).to_owned()))
                    .collect(),
            ),
            SlotKind::Json => {
                let at = u32_at(self.row(b), s.offset);
                self.value(self.values[at as usize - 1])
            }
            SlotKind::Links => return None,
        })
    }

    /// The block as the model's owned form.
    pub fn block(&self, b: BlockIx) -> Block {
        let mut fields = Map::new();
        let mut links = std::collections::BTreeMap::new();
        let layout = self.layout(b);
        for (s, n) in layout.slots.iter().zip(&layout.names) {
            let name = self.strings.get(*n).to_owned();
            if s.kind == SlotKind::Links {
                if let Some(ts) = self.links_at(b, s) {
                    let keys = ts.iter().map(|t| self.target_key(*t).to_owned());
                    links.insert(name, keys.collect());
                }
            } else if let Some(v) = self.slot_value(b, s) {
                fields.insert(name, v);
            }
        }
        if let Some(spill) = self.spill(b) {
            for (k, v) in &spill.fields {
                fields.insert(self.strings.get(*k).to_owned(), self.value(*v));
            }
            for (k, span) in &spill.links {
                let ts = &self.targets[span.at as usize..(span.at + span.len) as usize];
                let keys = ts.iter().map(|t| self.target_key(*t).to_owned());
                links.insert(self.strings.get(*k).to_owned(), keys.collect());
            }
        }
        let template = u32_at(self.row(b), TEMPLATE_AT);
        Block {
            id: self.key(b).to_owned(),
            ty: self.type_name(b).to_owned(),
            template: (template != 0)
                .then(|| self.templates[template as usize - 1].qualified_name.clone()),
            name: self.name(b).map(str::to_owned),
            fields,
            links,
        }
    }

    /// The whole document in the model's owned form.
    pub fn to_concept_file(&self) -> ConceptFile {
        ConceptFile {
            schema_version: self.schema_version,
            roots: self
                .roots
                .iter()
                .map(|t| self.target_key(*t).to_owned())
                .collect(),
            blocks: (0..self.len() as BlockIx).map(|b| self.block(b)).collect(),
        }
    }

    /// Slots a dense 16-byte array per block would hold: what rows are measured against.
    pub fn slot_count(&self) -> usize {
        (0..self.len() as BlockIx)
            .map(|b| self.layout(b).slots.len())
            .sum()
    }

    /// Bytes of rows, arenas excluded: what the blocks' structs cost.
    pub fn row_bytes(&self) -> usize {
        self.tables.iter().map(|t| t.rows.len()).sum()
    }
}

impl serde::Serialize for Document {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_concept_file().serialize(s)
    }
}

impl PartialEq for Document {
    fn eq(&self, other: &Self) -> bool {
        self.to_concept_file() == other.to_concept_file()
    }
}

fn span_bytes(s: Span) -> [u8; 8] {
    let mut out = [0; 8];
    out[..4].copy_from_slice(&s.at.to_ne_bytes());
    out[4..].copy_from_slice(&s.len.to_ne_bytes());
    out
}

fn mark(row: &mut [u8], layout: &BlockLayout, s: &MemberSlot) {
    row[layout.present_offset as usize + (s.present / 8) as usize] |= 1 << (s.present % 8);
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;
    use crate::encoding::{decode, encode};
    use crate::registry::{BlockPack, Registry};

    fn registry() -> Registry {
        let pack: BlockPack = serde_json::from_value(json!({
            "namespace": "p",
            "types": [
                { "id": "base", "number": 1, "title": "Base", "fields": [
                    { "name": "label", "number": 1, "type": "string" },
                    { "name": "weight", "number": 2, "type": "int" }
                ], "links": [{ "label": "to", "number": 3, "kind": "use", "targets": ["p.base"],
                                 "role": "back", "delete": "back" }] },
                { "id": "sub", "number": 2, "title": "Sub", "tags": ["p.base"], "fields": [
                    { "name": "label", "number": 5, "type": "string" },
                    { "name": "weight", "number": 6, "type": "int" },
                    { "name": "ok", "number": 1, "type": "bool" },
                    { "name": "rate", "number": 2, "type": "float" },
                    { "name": "labels", "number": 3, "type": "stringList" },
                    { "name": "extra", "number": 4, "type": "json" }
                ], "links": [{ "label": "to", "number": 7, "kind": "use", "targets": ["p.base"],
                                 "role": "back", "delete": "back" }] }
            ]
        }))
        .unwrap();
        let (reg, d) = Registry::build([("p".to_owned(), pack)]);
        assert!(d.is_empty(), "{d:?}");
        reg
    }

    fn acf(blocks: Value) -> ConceptFile {
        serde_json::from_value(json!({ "schemaVersion": 1, "roots": ["a"], "blocks": blocks }))
            .unwrap()
    }

    fn doc(cf: &ConceptFile, reg: &Registry) -> (Document, Vec<u8>) {
        let bytes = encode(cf, reg, &BTreeMap::new(), None).unwrap();
        (
            Document::of(&decode(&bytes, Some(reg)).unwrap()).unwrap(),
            bytes,
        )
    }

    #[test]
    fn a_block_is_a_struct_read_by_offset() {
        let reg = registry();
        let cf = acf(json!([
            { "id": "a", "type": "p.sub", "name": "A", "fields": {
                "label": "hi", "weight": -3, "ok": true, "rate": 1.5, "labels": ["x", "y"],
                "extra": { "deep": [1, "two", null] } }, "links": { "to": ["b", "gone"] } },
            { "id": "b", "type": "p.base" }
        ]));
        let (d, _) = doc(&cf, &reg);
        let a = d.find("a").unwrap();
        let l = Arc::clone(d.layout(a));
        let slot = |n: &str| l.slot(&d.strings, n).unwrap();
        assert_eq!(d.str_at(a, slot("label")), Some("hi"));
        assert_eq!(d.int_at(a, slot("weight")), Some(-3));
        assert_eq!(d.bool_at(a, slot("ok")), Some(true));
        assert_eq!(d.float_at(a, slot("rate")), Some(1.5));
        let tags: Vec<_> = d
            .list_at(a, slot("labels"))
            .unwrap()
            .iter()
            .map(|p| d.strings.get(*p))
            .collect();
        assert_eq!(tags, ["x", "y"]);
        let to = d.links_at(a, slot("to")).unwrap();
        assert_eq!(to[0], Target::Local(d.find("b").unwrap()));
        assert_eq!(d.target_key(to[1]), "gone");
        assert_eq!(d.block(a), cf.blocks[0]);
        // A string is held once, whichever fields use it.
        assert_eq!(
            d.strings.intern("hi").unwrap(),
            d.strings.find("hi").unwrap()
        );
    }

    #[test]
    fn absent_empty_and_null_stay_distinct_and_mismatches_round_trip() {
        let reg = registry();
        let cf = acf(json!([
            { "id": "a", "type": "p.sub", "fields": {
                "labels": [], "label": null, "weight": "not a number", "rate": 3,
                "ok": 1, "undeclared": true }, "links": { "to": [], "open": ["a"] } },
            { "id": "b", "type": "p.base" }
        ]));
        let (d, bytes) = doc(&cf, &reg);
        assert_eq!(d.to_concept_file(), cf);
        let a = d.find("a").unwrap();
        let l = d.layout(a);
        assert_eq!(
            d.list_at(a, l.slot(&d.strings, "labels").unwrap())
                .map(<[_]>::len),
            Some(0)
        );
        assert_eq!(
            d.links_at(a, l.slot(&d.strings, "to").unwrap())
                .map(<[_]>::len),
            Some(0)
        );
        assert_eq!(d.str_at(a, l.slot(&d.strings, "label").unwrap()), None);
        assert_eq!(d.int_at(a, l.slot(&d.strings, "weight").unwrap()), None);
        assert!(d.block(d.find("b").unwrap()).fields.is_empty());
        let again = encode(&d.to_concept_file(), &reg, &BTreeMap::new(), None).unwrap();
        assert_eq!(again, bytes, "rows lose nothing the file holds");
    }

    #[test]
    fn a_plugins_type_is_laid_out_with_the_plugin_gone() {
        let reg = registry();
        let cf = acf(json!([{ "id": "a", "type": "p.sub", "fields": { "weight": 4 } }]));
        let bytes = encode(&cf, &reg, &BTreeMap::new(), None).unwrap();
        let gone = decode(&bytes, Some(&Registry::with_core())).unwrap();
        assert_eq!(gone.frozen, ["a"]);
        let d = Document::of(&gone).unwrap();
        let a = d.find("a").unwrap();
        assert_eq!(
            d.int_at(a, d.layout(a).slot(&d.strings, "weight").unwrap()),
            Some(4)
        );
        assert_eq!(d.to_concept_file(), cf);
    }

    #[test]
    fn an_edit_keeps_what_the_file_recorded_for_a_frozen_block() {
        let reg = registry();
        let a = json!({ "id": "a", "type": "p.sub", "fields": { "weight": 4 } });
        let bytes = encode(&acf(json!([a])), &reg, &BTreeMap::new(), None).unwrap();
        let core = Registry::with_core();
        let before = Document::of(&decode(&bytes, Some(&core)).unwrap()).unwrap();
        let draft = acf(json!([a, { "id": "b", "type": "core.abstract" },
                               { "id": "c", "type": "p.sub", "fields": { "weight": 5 } }]));
        let after = Document::of_edit(&draft, &core, &before).unwrap();
        let ix = after.find("a").unwrap();
        assert_eq!(after.layout(ix).hash, before.layout(0).hash);
        assert_eq!(
            after.int_at(ix, after.layout(ix).slot(&after.strings, "weight").unwrap()),
            Some(4)
        );
        assert_eq!(
            (&after.frozen, &after.plugins),
            (&before.frozen, &before.plugins)
        );
        assert_eq!(after.to_concept_file(), draft);
        // A new block isn't frozen: it has the installed type, here none, so it's all spill.
        let c = after.find("c").unwrap();
        assert_ne!(after.layout(c).hash, after.layout(ix).hash);
        assert_eq!(
            after.at(c).fields.get("weight").and_then(|v| v.as_i64()),
            Some(5)
        );
    }

    fn packed(fields: serde_json::Value, extra: serde_json::Value) -> Registry {
        let mut ty = json!({ "id": "t", "number": 1, "title": "T", "openFields": true,
                             "fields": fields });
        ty.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let pack =
            json!({ "namespace": "p", "types": [ty, { "id": "o", "number": 2, "title": "O" }] });
        let (reg, d) = Registry::build([("p".to_owned(), serde_json::from_value(pack).unwrap())]);
        assert!(d.is_empty(), "{d:?}");
        reg
    }

    fn rules(d: &crate::encoding::Decoded) -> Vec<&'static str> {
        d.notes.iter().map(|n| n.rule).collect()
    }

    #[test]
    fn a_grown_type_mounts_as_installed_and_claims_open_data() {
        let old = packed(
            json!([{ "name": "a", "number": 1, "type": "int" }]),
            json!({}),
        );
        let cf = acf(json!([
            { "id": "x", "type": "p.t", "fields": { "a": 1, "b": "text", "c": 7, "r": 2 } },
            { "id": "y", "type": "p.t", "fields": { "a": 2 } }
        ]));
        let bytes = encode(&cf, &old, &BTreeMap::new(), None).unwrap();
        let new = packed(
            json!([{ "name": "a", "number": 1, "type": "int" },
                   { "name": "b", "number": 2, "type": "string" },
                   { "name": "c", "number": 3, "type": "string" },
                   { "name": "r", "number": 4, "type": "float" }]),
            json!({}),
        );
        let d = decode(&bytes, Some(&new)).unwrap();
        assert!(d.frozen.is_empty(), "{:?}", d.notes);
        assert_eq!(
            rules(&d),
            [
                "encoding.type-grown",
                "encoding.open-field-claimed",
                "encoding.open-field-conflict",
                "encoding.open-field-claimed"
            ]
        );
        let doc = Document::of(&d).unwrap();
        let x = doc.find("x").unwrap();
        let l = doc.layout(x);
        assert_eq!(l.hash, d.installed[0].as_ref().unwrap().descriptor_sha256);
        // Fits: in its slot. Valid, or not: in the spill, and neither is lost.
        assert_eq!(
            doc.str_at(x, l.slot(&doc.strings, "b").unwrap()),
            Some("text")
        );
        assert_eq!(doc.float_at(x, l.slot(&doc.strings, "r").unwrap()), None);
        assert_eq!(doc.to_concept_file(), cf);
        // A block with nothing there reads the new member as absent, in a slot already there.
        let y = doc.find("y").unwrap();
        assert_eq!(doc.str_at(y, l.slot(&doc.strings, "b").unwrap()), None);
        // Other bytes, the same document: a grown type doesn't lock the file.
        let recorded = BTreeMap::new();
        crate::encoding::check_fidelity(&bytes, &d, &new, &recorded).unwrap();
    }

    #[test]
    fn only_what_changes_how_a_block_reads_freezes_it() {
        let a = json!({ "name": "a", "number": 1, "type": "int" });
        let link = |targets: serde_json::Value| {
            json!({ "links": [{ "label": "to", "number": 2, "kind": "use", "targets": targets,
                                "role": "back", "delete": "back" }] })
        };
        let old = packed(json!([a]), link(json!(["p.o"])));
        let cf = acf(json!([{ "id": "x", "type": "p.t", "fields": { "a": 1 } }]));
        let bytes = encode(&cf, &old, &BTreeMap::new(), None).unwrap();
        // A wider target and a block type tag move the hash and freeze nothing.
        let mut revised = link(json!(["p.o", "p.t"]));
        revised["tags"] = json!(["some.tag"]);
        let reg = packed(json!([a]), revised);
        let d = decode(&bytes, Some(&reg)).unwrap();
        assert!(d.frozen.is_empty());
        assert_eq!(rules(&d), ["encoding.type-revised"]);
        // A new required member, a retype and a removal all do.
        for fields in [
            json!([a, { "name": "b", "number": 3, "type": "int", "required": true }]),
            json!([{ "name": "a", "number": 1, "type": "string" }]),
            json!([]),
        ] {
            let d = decode(&bytes, Some(&packed(fields, link(json!(["p.o"]))))).unwrap();
            assert_eq!(d.frozen, ["x"]);
            assert_eq!(rules(&d), ["encoding.type-changed"]);
        }
    }

    #[test]
    fn the_header_records_the_encoder_and_never_refuses_another() {
        let reg = registry();
        let cf = acf(json!([{ "id": "a", "type": "p.base" }]));
        let mut bytes = encode(&cf, &reg, &BTreeMap::new(), None).unwrap();
        assert_eq!(decode(&bytes, Some(&reg)).unwrap().encoder_revision, 1);
        bytes[6] = 9;
        // The header has its own checksum, which is recomputed here for the changed field.
        let crc = crate::encoding::crc32c(&bytes[..20]);
        bytes[20..24].copy_from_slice(&crc.to_le_bytes());
        assert_eq!(decode(&bytes, Some(&reg)).unwrap().encoder_revision, 9);
    }

    #[test]
    fn the_empty_string_is_a_value_and_not_absent() {
        let reg = registry();
        let cf = acf(json!([{ "id": "a", "type": "p.base", "name": "",
                              "fields": { "label": "" } }]));
        let (d, _) = doc(&cf, &reg);
        let a = d.find("a").unwrap();
        assert_eq!(d.name(a), Some(""));
        assert_eq!(
            d.str_at(a, d.layout(a).slot(&d.strings, "label").unwrap()),
            Some("")
        );
    }

    #[test]
    fn a_block_reaches_its_type_by_index_and_a_snapshot_has_its_own_number() {
        let reg = registry();
        let cf = acf(json!([{ "id": "a", "type": "p.sub" }]));
        let (one, two) = (cf.document(&reg).unwrap(), cf.document(&reg).unwrap());
        let ix = one.type_ix(0).unwrap();
        assert_eq!(reg.at(ix).id, "p.sub");
        assert_ne!(one.generation, two.generation);
        let tag = reg.tag_ix("p.base").unwrap();
        assert!(reg.has_tag(ix, tag) && reg.matches("p.sub", "p.base"));
        assert!(!reg.has_tag(reg.ix("p.base").unwrap(), tag));
    }

    #[test]
    fn a_tagged_value_is_16_bytes() {
        assert_eq!(std::mem::size_of::<Tagged>(), 16);
        assert_eq!(std::mem::size_of::<Target>(), 8);
    }
}

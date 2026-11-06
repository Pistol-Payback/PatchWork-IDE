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

use serde_json::Value;

use crate::acf::{Block, ConceptFile};
use crate::encoding::{Decoded, Descriptor, PackIdentity, PluginEntry, TemplateEntry, TypeEntry};
use crate::layout::{BlockLayout, MemberSlot, SlotKind};
use crate::registry::{Diagnostic, Registry, TypeIx};
use crate::shared::{
    BlockAt, PwEntry, PwLabels, PwSlice, PwSpill, PwSpillLink, PwTable, PwValue, NO_BLOCK, NO_TYPE,
};
pub use crate::shared::{BlockIx, PwDocument, Span, Tagged, Target};
use crate::strings::{FixedStringIdMap, FixedStringPool, FixedStringPtr};

/// A layout's rows, and what the view says of them.
#[derive(Debug, Clone)]
struct Table {
    /// The installed type, or `None` for a frozen block's recorded one or a type no registry holds.
    type_ix: Option<TypeIx>,
    name: FixedStringPtr,
    plugin: FixedStringPtr,
    number: u32,
    layout: Arc<BlockLayout>,
    rows: Vec<u8>,
}

/// What a snapshot's key and text lookups need, which the header points at. In an `Arc`, because a
/// `Box` is unique: moving one would invalidate that pointer.
#[derive(Debug, Clone)]
pub(crate) struct Lookup {
    pub(crate) keys: FixedStringIdMap<BlockIx>,
    pub(crate) strings: Arc<FixedStringPool>,
}

/// A template's base and member labels, if it has any.
pub type Labels<'a> = Option<(&'a str, &'a std::collections::BTreeMap<String, String>)>;

/// An ACF in memory.
///
/// It owns the arrays, and derefs to the [`PwDocument`] header that points at them, which is what
/// reads it. Building happens through `&mut self`, and `link` makes the header right at the end.
#[derive(Debug)]
pub struct Document {
    view: PwDocument,
    pub strings: Arc<FixedStringPool>,
    pub plugins: Vec<PluginEntry>,
    pub types: Vec<TypeEntry>,
    pub templates: Vec<TemplateEntry>,
    /// Keys of frozen blocks.
    pub frozen: Vec<String>,
    pub notes: Vec<Diagnostic>,
    tables: Vec<Table>,
    table_heads: Vec<PwTable>,
    /// Which type-table entry's table, and which row.
    blocks: Vec<BlockAt>,
    /// Template label lists: `(template entry, table, list)`, each list lined up with the table's
    /// layout names, 0 meaning the real name. Only templates that label anything.
    labels: Vec<(u32, u32, Box<[u32]>)>,
    label_heads: Vec<PwLabels>,
    template_names: Vec<FixedStringPtr>,
    lookup: Arc<Lookup>,
    roots: Vec<Target>,
    targets: Vec<Target>,
    lists: Vec<FixedStringPtr>,
    values: Vec<PwValue>,
    entries: Vec<PwEntry>,
    spills: Vec<PwSpill>,
    spill_fields: Vec<PwEntry>,
    spill_links: Vec<PwSpillLink>,
}

impl std::ops::Deref for Document {
    type Target = PwDocument;

    fn deref(&self) -> &PwDocument {
        &self.view
    }
}

impl Clone for Document {
    /// The same snapshot in arrays of its own, so its number stays.
    fn clone(&self) -> Document {
        let mut doc = Document {
            view: PwDocument::empty(self.generation, self.schema_version),
            strings: Arc::clone(&self.strings),
            plugins: self.plugins.clone(),
            types: self.types.clone(),
            templates: self.templates.clone(),
            frozen: self.frozen.clone(),
            notes: self.notes.clone(),
            tables: self.tables.clone(),
            table_heads: Vec::new(),
            blocks: self.blocks.clone(),
            labels: self.labels.clone(),
            label_heads: Vec::new(),
            template_names: self.template_names.clone(),
            lookup: Arc::clone(&self.lookup),
            roots: self.roots.clone(),
            targets: self.targets.clone(),
            lists: self.lists.clone(),
            values: self.values.clone(),
            entries: self.entries.clone(),
            spills: self.spills.clone(),
            spill_fields: self.spill_fields.clone(),
            spill_links: self.spill_links.clone(),
        };
        doc.link();
        doc
    }
}

fn write(row: &mut [u8], at: u32, bytes: &[u8]) {
    let at = at as usize;
    row[at..at + bytes.len()].copy_from_slice(bytes);
}

/// The next snapshot's number: one counter for the process.
fn next_generation() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub use crate::view::{KEY_AT, NAME_AT, SPILL_AT, TEMPLATE_AT};

impl Document {
    /// A document with nothing in it.
    pub fn empty(schema_version: u32, strings: Arc<FixedStringPool>) -> Document {
        let lookup = Arc::new(Lookup {
            keys: FixedStringIdMap::new(),
            strings: Arc::clone(&strings),
        });
        let mut doc = Document {
            view: PwDocument::empty(next_generation(), schema_version),
            strings,
            plugins: Vec::new(),
            types: Vec::new(),
            templates: Vec::new(),
            frozen: Vec::new(),
            labels: Vec::new(),
            label_heads: Vec::new(),
            template_names: Vec::new(),
            notes: Vec::new(),
            tables: Vec::new(),
            table_heads: Vec::new(),
            blocks: Vec::new(),
            lookup,
            roots: Vec::new(),
            targets: Vec::new(),
            lists: Vec::new(),
            values: Vec::new(),
            entries: Vec::new(),
            spills: Vec::new(),
            spill_fields: Vec::new(),
            spill_links: Vec::new(),
        };
        doc.link();
        doc
    }

    /// Make the header right: every array as it now stands, and a new directory of the pool. Rows
    /// and arenas don't change after this, so nothing the header points at moves.
    fn link(&mut self) {
        self.table_heads = (self.tables.iter())
            .map(|t| PwTable {
                layout: t.layout.view(),
                rows: PwSlice::of(&t.rows),
                type_ix: t.type_ix.unwrap_or(NO_TYPE),
                name: t.name,
                plugin: t.plugin,
                number: t.number,
            })
            .collect();
        self.label_heads = (self.labels.iter())
            .map(|(template, table, list)| PwLabels {
                template: *template,
                table: *table,
                list: PwSlice::of(list),
            })
            .collect();
        let view = &mut self.view;
        view.tables = PwSlice::of(&self.table_heads);
        view.blocks = PwSlice::of(&self.blocks);
        view.roots = PwSlice::of(&self.roots);
        view.targets = PwSlice::of(&self.targets);
        view.lists = PwSlice::of(&self.lists);
        view.values = PwSlice::of(&self.values);
        view.entries = PwSlice::of(&self.entries);
        view.spills = PwSlice::of(&self.spills);
        view.spill_fields = PwSlice::of(&self.spill_fields);
        view.spill_links = PwSlice::of(&self.spill_links);
        view.templates = PwSlice::of(&self.template_names);
        view.labels = PwSlice::of(&self.label_heads);
        self.strings.directory(&mut view.strings);
        view.strings.owner = Arc::as_ptr(&self.lookup) as *const std::ffi::c_void;
    }

    /// Finish a document: its templates' names as handles, then the header.
    fn finish(&mut self) -> Result<(), String> {
        self.template_names = (self.templates.iter())
            .map(|t| self.strings.intern(&t.qualified_name))
            .collect::<Result<_, _>>()?;
        self.link();
        Ok(())
    }

    /// A table for the type `name`, of `plugin` and `number`.
    fn new_table(
        &self,
        name: &str,
        plugin: &str,
        number: u32,
        layout: Arc<BlockLayout>,
        type_ix: Option<TypeIx>,
    ) -> Result<Table, String> {
        Ok(Table {
            type_ix,
            name: self.strings.intern(name)?,
            plugin: self.strings.intern(plugin)?,
            number,
            layout,
            rows: Vec::new(),
        })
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
            let t = p.blocks[p.find(&b.id)? as usize].table;
            (p.types[t as usize].qualified_name == b.ty).then_some(t)
        };
        let mut table_at: std::collections::HashMap<(&str, Option<u32>), u32> = Default::default();
        for b in &draft.blocks {
            let k = kept(b);
            if table_at.contains_key(&(b.ty.as_str(), k)) {
                continue;
            }
            let (table, entry) = match k.zip(previous) {
                Some((t, p)) => {
                    let was = &p.tables[t as usize];
                    let kept = Table {
                        type_ix: None,
                        layout: Arc::clone(&was.layout),
                        rows: Vec::new(),
                        ..*was
                    };
                    (kept, p.types[t as usize].clone())
                }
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
                    let ix = reg.ix(&b.ty);
                    let table = doc.new_table(&b.ty, plugin, number, Arc::new(layout), ix)?;
                    (table, entry)
                }
            };
            table_at.insert((&b.ty, k), doc.tables.len() as u32);
            doc.tables.push(table);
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
            let lookup = Arc::get_mut(&mut doc.lookup).expect("a document being built");
            if lookup.keys.get(key).is_none() {
                lookup.keys.insert(key, ix as BlockIx);
            }
        }
        for b in &draft.blocks {
            doc.add_block(table_at[&(b.ty.as_str(), kept(b))], b, &templates)?;
        }
        doc.templates = templates;
        doc.roots = doc.targets_of(&draft.roots)?;
        doc.finish()?;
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
            let number = t.local_type as u32;
            let layout = BlockLayout::of(
                &descriptor,
                t.descriptor_sha256,
                plugin,
                number,
                &doc.strings,
            )?;
            let table = doc.new_table(&t.qualified_name, plugin, number, Arc::new(layout), None)?;
            doc.tables.push(table);
        }
        let table_of = |ty: &str| d.types.iter().position(|t| t.qualified_name == ty);
        // Keys first: a link names a block by its index whichever comes first.
        for (ix, b) in d.acf.blocks.iter().enumerate() {
            let key = doc.strings.intern(&b.id)?;
            let lookup = Arc::get_mut(&mut doc.lookup).expect("a document being built");
            if lookup.keys.get(key).is_none() {
                lookup.keys.insert(key, ix as BlockIx);
            }
        }
        for b in &d.acf.blocks {
            let t = table_of(&b.ty).ok_or_else(|| format!("no type entry for `{}`", b.ty))?;
            doc.add_block(t as u32, b, &d.templates)?;
        }
        let roots = d.acf.roots.clone();
        doc.roots = doc.targets_of(&roots)?;
        doc.finish()?;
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
        let (field_at, link_at) = (self.spill_fields.len(), self.spill_links.len());
        let mut fields = Vec::new();
        let mut links = Vec::new();
        for (name, value) in &b.fields {
            let slot = (self.strings.find(name))
                .and_then(|n| layout.slot_named(n, |s| s.kind() != SlotKind::Links));
            if !slot.is_some_and(|s| self.put_field(&mut row, &layout, s, value).is_ok_and(|b| b)) {
                let key = self.strings.intern(name)?;
                let value = PwValue::of(self.tagged(value)?);
                fields.push(PwEntry { key, value });
            }
        }
        for (label, targets) in &b.links {
            let ts = self.targets_of(targets)?;
            let span = self.push_targets(ts);
            let slot = (self.strings.find(label))
                .and_then(|n| layout.slot_named(n, |s| s.kind() == SlotKind::Links));
            match slot {
                Some(s) => {
                    write(&mut row, s.offset, &span_bytes(span));
                    mark(&mut row, &layout, s);
                }
                None => links.push(PwSpillLink {
                    label: self.strings.intern(label)?,
                    targets: span,
                }),
            }
        }
        if !fields.is_empty() || !links.is_empty() {
            let spill = PwSpill {
                fields: Span {
                    at: field_at as u32,
                    len: fields.len() as u32,
                },
                links: Span {
                    at: link_at as u32,
                    len: links.len() as u32,
                },
            };
            self.spill_fields.extend(fields);
            self.spill_links.extend(links);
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
        self.blocks.push(BlockAt { table, row: at });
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
        match (s.kind(), value) {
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
                self.values.push(PwValue::of(tagged));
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
                self.values.extend(items.into_iter().map(PwValue::of));
                Tagged::Array(Span {
                    at,
                    len: a.len() as u32,
                })
            }
            Value::Object(o) => {
                let mut items = Vec::with_capacity(o.len());
                for (k, x) in o {
                    let (key, value) = (self.strings.intern(k)?, PwValue::of(self.tagged(x)?));
                    items.push(PwEntry { key, value });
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
                let block = self.lookup.keys.get(key).unwrap_or(NO_BLOCK);
                Ok(Target { key, block })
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

    /// Join this document to the plugin session: its tables to their installed types, unless their
    /// blocks are frozen, and its templates to their labels.
    pub fn bind(&mut self, reg: &Registry) -> Result<(), String> {
        let frozen: HashSet<u32> = (self.frozen.iter())
            .filter_map(|k| self.lookup.keys.get(self.strings.find(k)?))
            .map(|b| self.blocks[b as usize].table)
            .collect();
        for (at, table) in self.tables.iter_mut().enumerate() {
            if !frozen.contains(&(at as u32)) {
                table.type_ix = reg.ix(&self.types[at].qualified_name);
            }
        }
        self.bind_labels(&|t| reg.labels_of(t))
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
        self.link();
        Ok(())
    }
}

impl serde::Serialize for Document {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.view.serialize(s)
    }
}

impl PartialEq for Document {
    fn eq(&self, other: &Self) -> bool {
        self.view == other.view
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
        let l = d.layout(a);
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
        assert_eq!(to[0].block, d.find("b").unwrap());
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

        // The check covers what the indices mean: the same types with other tags differ.
        let pack = |tags: Value| {
            let pack = json!({ "namespace": "q", "types": [
                { "id": "t", "number": 1, "title": "T", "tags": tags }] });
            let pack: BlockPack = serde_json::from_value(pack).unwrap();
            Registry::build([("q".to_owned(), pack)]).0
        };
        let (one, two) = (pack(json!(["q.a"])), pack(json!(["q.b"])));
        assert_ne!(one.index_check(), two.index_check());
        assert_eq!(one.index_check(), pack(json!(["q.a"])).index_check());
    }

    #[test]
    fn a_clone_reads_its_own_arrays_and_keeps_its_number() {
        let reg = registry();
        let cf = acf(json!([{ "id": "a", "type": "p.sub", "fields": { "label": "hi" } }]));
        let one = cf.document(&reg).unwrap();
        let two = one.clone();
        let number = one.generation;
        drop(one);
        assert_eq!(two.generation, number);
        assert_eq!(
            two.blocks().next().unwrap().fields.get("label").unwrap(),
            json!("hi")
        );
        assert_eq!(two.get("a").unwrap().id, "a");
    }

    #[test]
    fn a_tagged_value_is_16_bytes() {
        assert_eq!(std::mem::size_of::<Tagged>(), 16);
        assert_eq!(std::mem::size_of::<Target>(), 8);
    }
}

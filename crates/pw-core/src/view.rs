//! Reading a document: [`PwDocument`], [`BlockRef`] and what hangs off it. All of it borrows the
//! document and is `Copy`, so a block is passed by value and nothing is cloned to read it. A value
//! keeps the row's form until something asks for JSON ([`ValueRef::to_json`]), which only the edges
//! do. The same code reads the same memory in the host and in a plugin.

use serde::{Serialize, Serializer};
use serde_json::{Map, Number, Value};

use crate::acf::{Block, ConceptFile};
use crate::layout::{MemberSlot, PwLayout, SlotKind};
use crate::registry::TypeIx;
use crate::shared::{
    BlockIx, PwDocument, PwEntry, PwSpill, PwSpillLink, PwTable, PwValue, Span, Tagged, Target,
    NO_TYPE,
};
use crate::strings::FixedStringPtr;

/// Where a row holds its key.
pub const KEY_AT: u32 = 0;
/// Where a row holds its name.
pub const NAME_AT: u32 = 4;
/// Where a row holds its template number: 0 is none.
pub const TEMPLATE_AT: u32 = 8;
/// Where a row holds its spill index: 0 is none.
pub const SPILL_AT: u32 = 12;

fn u32_at(row: &[u8], at: u32) -> u32 {
    let at = at as usize;
    u32::from_ne_bytes(row[at..at + 4].try_into().expect("four bytes"))
}

fn u64_at(row: &[u8], at: u32) -> u64 {
    let at = at as usize;
    u64::from_ne_bytes(row[at..at + 8].try_into().expect("eight bytes"))
}

/// A block of a document.
#[derive(Clone, Copy)]
pub struct BlockRef<'d> {
    pub doc: &'d PwDocument,
    pub ix: BlockIx,
    pub id: &'d str,
    /// The type's qualified name, to read and to look up. A locked type's resolves to nothing, as
    /// a missing plugin's does; [`PwDocument::type_name`] and [`Self::to_block`] keep the true one.
    pub ty: &'d str,
    pub template: Option<&'d str>,
    pub name: Option<&'d str>,
    pub fields: FieldsRef<'d>,
    pub links: LinksRef<'d>,
}

impl BlockRef<'_> {
    /// The block in its owned form: what an edit starts from, and JSON at the edges.
    pub fn to_block(&self) -> Block {
        self.doc.block(self.ix)
    }
}

impl std::fmt::Debug for BlockRef<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.to_block().fmt(f)
    }
}

impl PartialEq for BlockRef<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.to_block() == other.to_block()
    }
}

impl PartialEq<Block> for BlockRef<'_> {
    fn eq(&self, other: &Block) -> bool {
        self.to_block() == *other
    }
}

impl Serialize for BlockRef<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_block().serialize(s)
    }
}

/// A value of a block: what a row or the spill holds.
#[derive(Clone, Copy)]
pub struct ValueRef<'d> {
    pub(crate) doc: &'d PwDocument,
    pub(crate) value: Repr,
}

#[derive(Clone, Copy)]
pub(crate) enum Repr {
    Tagged(Tagged),
    List(Span),
}

impl<'d> ValueRef<'d> {
    pub fn as_str(&self) -> Option<&'d str> {
        match self.value {
            Repr::Tagged(Tagged::Str(p)) => Some(self.doc.strings.get(p)),
            _ => None,
        }
    }

    pub fn is_string(&self) -> bool {
        self.as_str().is_some()
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self.value {
            Repr::Tagged(Tagged::Int(i)) => Some(i),
            Repr::Tagged(Tagged::UInt(u)) => i64::try_from(u).ok(),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self.value {
            Repr::Tagged(Tagged::UInt(u)) => Some(u),
            Repr::Tagged(Tagged::Int(i)) => u64::try_from(i).ok(),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self.value {
            Repr::Tagged(Tagged::Float(bits)) => Some(f64::from_bits(bits)),
            Repr::Tagged(Tagged::Int(i)) => Some(i as f64),
            Repr::Tagged(Tagged::UInt(u)) => Some(u as f64),
            _ => None,
        }
    }

    pub fn is_i64(&self) -> bool {
        matches!(self.value, Repr::Tagged(Tagged::Int(_)))
    }

    pub fn is_u64(&self) -> bool {
        self.as_u64().is_some()
    }

    pub fn is_number(&self) -> bool {
        self.as_f64().is_some()
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self.value {
            Repr::Tagged(Tagged::Bool(b)) => Some(b),
            _ => None,
        }
    }

    pub fn is_boolean(&self) -> bool {
        self.as_bool().is_some()
    }

    pub fn is_null(&self) -> bool {
        matches!(self.value, Repr::Tagged(Tagged::Null))
    }

    pub fn is_array(&self) -> bool {
        self.as_array().is_some()
    }

    /// The items of an array or string list.
    pub fn as_array(&self) -> Option<Vec<ValueRef<'d>>> {
        let doc = self.doc;
        match self.value {
            Repr::List(s) => Some(
                doc.lists_in(s)
                    .iter()
                    .map(|p| ValueRef {
                        doc,
                        value: Repr::Tagged(Tagged::Str(*p)),
                    })
                    .collect(),
            ),
            Repr::Tagged(Tagged::Array(s)) => Some(
                doc.values_in(s)
                    .iter()
                    .map(|t| ValueRef {
                        doc,
                        value: Repr::Tagged(t.read()),
                    })
                    .collect(),
            ),
            _ => None,
        }
    }

    /// The entries of an object.
    pub fn as_object(&self) -> Option<Vec<(&'d str, ValueRef<'d>)>> {
        let doc = self.doc;
        match self.value {
            Repr::Tagged(Tagged::Object(s)) => Some(
                doc.entries_in(s)
                    .iter()
                    .map(|e| {
                        let v = ValueRef {
                            doc,
                            value: Repr::Tagged(e.value.read()),
                        };
                        (doc.strings.get(e.key), v)
                    })
                    .collect(),
            ),
            _ => None,
        }
    }

    /// An object's value at `key`.
    pub fn get(&self, key: &str) -> Option<ValueRef<'d>> {
        let found = self.as_object()?.into_iter().find(|(k, _)| *k == key)?;
        Some(found.1)
    }

    /// The value as JSON, at an edge.
    pub fn to_json(&self) -> Value {
        match self.value {
            Repr::Tagged(t) => self.doc.value_of(t),
            Repr::List(s) => Value::Array(
                self.doc
                    .lists_in(s)
                    .iter()
                    .map(|p| Value::String(self.doc.strings.get(*p).to_owned()))
                    .collect(),
            ),
        }
    }
}

impl std::fmt::Debug for ValueRef<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.to_json().fmt(f)
    }
}

impl PartialEq for ValueRef<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.to_json() == other.to_json()
    }
}

impl PartialEq<Value> for ValueRef<'_> {
    fn eq(&self, other: &Value) -> bool {
        self.to_json() == *other
    }
}

impl Serialize for ValueRef<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(s)
    }
}

/// A block's fields, sorted by name.
#[derive(Clone, Copy)]
pub struct FieldsRef<'d> {
    pub(crate) doc: &'d PwDocument,
    pub(crate) ix: BlockIx,
}

impl<'d> FieldsRef<'d> {
    pub fn get(&self, name: &str) -> Option<ValueRef<'d>> {
        self.doc.field(self.ix, name)
    }

    pub fn contains_key(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn iter(&self) -> std::vec::IntoIter<(&'d str, ValueRef<'d>)> {
        self.doc.fields_of(self.ix).into_iter()
    }

    pub fn keys(&self) -> impl Iterator<Item = &'d str> {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl Iterator<Item = ValueRef<'d>> {
        self.iter().map(|(_, v)| v)
    }

    pub fn len(&self) -> usize {
        self.iter().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<'d> IntoIterator for FieldsRef<'d> {
    type Item = (&'d str, ValueRef<'d>);
    type IntoIter = std::vec::IntoIter<Self::Item>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'d> IntoIterator for &FieldsRef<'d> {
    type Item = (&'d str, ValueRef<'d>);
    type IntoIter = std::vec::IntoIter<Self::Item>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl Serialize for FieldsRef<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(self.iter())
    }
}

impl Serialize for LinksRef<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(self.iter())
    }
}

/// A block's links, sorted by label.
#[derive(Clone, Copy)]
pub struct LinksRef<'d> {
    pub(crate) doc: &'d PwDocument,
    pub(crate) ix: BlockIx,
}

impl<'d> LinksRef<'d> {
    pub fn get(&self, label: &str) -> Option<TargetsRef<'d>> {
        self.doc.link(self.ix, label)
    }

    pub fn contains_key(&self, label: &str) -> bool {
        self.get(label).is_some()
    }

    pub fn iter(&self) -> std::vec::IntoIter<(&'d str, TargetsRef<'d>)> {
        self.doc.links_of(self.ix).into_iter()
    }

    pub fn keys(&self) -> impl Iterator<Item = &'d str> {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl Iterator<Item = TargetsRef<'d>> {
        self.iter().map(|(_, v)| v)
    }

    pub fn len(&self) -> usize {
        self.iter().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<'d> IntoIterator for LinksRef<'d> {
    type Item = (&'d str, TargetsRef<'d>);
    type IntoIter = std::vec::IntoIter<Self::Item>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'d> IntoIterator for &LinksRef<'d> {
    type Item = (&'d str, TargetsRef<'d>);
    type IntoIter = std::vec::IntoIter<Self::Item>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// A link's targets, as keys, in stored order.
#[derive(Clone, Copy)]
pub struct TargetsRef<'d> {
    pub(crate) doc: &'d PwDocument,
    pub(crate) targets: &'d [Target],
}

impl<'d> TargetsRef<'d> {
    pub fn len(&self) -> usize {
        self.targets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.targets.is_empty()
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &'d str> + Clone + use<'d> {
        let doc = self.doc;
        self.targets.iter().map(move |t| doc.target_key(*t))
    }

    pub fn first(&self) -> Option<&'d str> {
        self.iter().next()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.iter().any(|t| t == key)
    }

    pub fn to_vec(&self) -> Vec<String> {
        self.iter().map(str::to_owned).collect()
    }
}

impl<'d> IntoIterator for TargetsRef<'d> {
    type Item = &'d str;
    type IntoIter = std::vec::IntoIter<&'d str>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter().collect::<Vec<_>>().into_iter()
    }
}

impl<'d> IntoIterator for &TargetsRef<'d> {
    type Item = &'d str;
    type IntoIter = std::vec::IntoIter<&'d str>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter().collect::<Vec<_>>().into_iter()
    }
}

impl std::fmt::Debug for TargetsRef<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl PartialEq<[&str]> for TargetsRef<'_> {
    fn eq(&self, other: &[&str]) -> bool {
        self.iter().eq(other.iter().copied())
    }
}

impl<const N: usize> PartialEq<[&str; N]> for TargetsRef<'_> {
    fn eq(&self, other: &[&str; N]) -> bool {
        self.iter().eq(other.iter().copied())
    }
}

impl Serialize for TargetsRef<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.iter())
    }
}

/// A handle of this document's pool, for a caller comparing many keys.
pub fn handle(doc: &PwDocument, s: &str) -> Option<FixedStringPtr> {
    doc.strings.find(s)
}

impl PwDocument {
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
            ty: self.strings.get(self.table(b).0.shown),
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
        (at != 0).then(|| self.strings.get(self.templates[at as usize - 1]))
    }

    pub(crate) fn lists_in(&self, s: Span) -> &[FixedStringPtr] {
        &self.lists[s.at as usize..(s.at + s.len) as usize]
    }

    pub(crate) fn values_in(&self, s: Span) -> &[PwValue] {
        &self.values[s.at as usize..(s.at + s.len) as usize]
    }

    pub(crate) fn entries_in(&self, s: Span) -> &[PwEntry] {
        &self.entries[s.at as usize..(s.at + s.len) as usize]
    }

    pub(crate) fn value_of(&self, t: Tagged) -> Value {
        self.value(t)
    }

    /// A member's value in its slot, read by offset. `None` isn't absence: see
    /// [`PwDocument::spilled`].
    pub fn slot_ref(&self, b: BlockIx, s: &MemberSlot) -> Option<ValueRef<'_>> {
        if !self.present(b, s) {
            return None;
        }
        let row = self.row(b);
        let value = match s.kind() {
            SlotKind::Links => return None,
            SlotKind::Str => Tagged::Str(FixedStringPtr::from_raw(u32_at(row, s.offset))?),
            SlotKind::Int => Tagged::Int(u64_at(row, s.offset) as i64),
            SlotKind::Float => Tagged::Float(u64_at(row, s.offset)),
            SlotKind::Bool => Tagged::Bool(row[s.offset as usize] != 0),
            SlotKind::Json => self.values[u32_at(row, s.offset) as usize - 1].read(),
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
            .slot_named(name, |s| s.kind() != SlotKind::Links);
        if let Some(v) = slot.and_then(|s| self.slot_ref(b, s)) {
            return Some(v);
        }
        let spill = self.spill(b)?;
        let e = (self.spilled_fields(spill).iter()).find(|e| e.key == name)?;
        Some(ValueRef {
            doc: self,
            value: Repr::Tagged(e.value.read()),
        })
    }

    pub(crate) fn fields_of(&self, b: BlockIx) -> Vec<(&str, ValueRef<'_>)> {
        let mut out: Vec<(&str, ValueRef<'_>)> = Vec::new();
        let layout = self.layout(b);
        for (s, n) in layout.slots().iter().zip(layout.names()) {
            if let Some(v) = self.slot_ref(b, s) {
                out.push((self.strings.get(*n), v));
            }
        }
        if let Some(spill) = self.spill(b) {
            for e in self.spilled_fields(spill) {
                let v = ValueRef {
                    doc: self,
                    value: Repr::Tagged(e.value.read()),
                };
                out.push((self.strings.get(e.key), v));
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
            .slot_named(label, |s| s.kind() == SlotKind::Links);
        if let Some(targets) = slot.and_then(|s| self.links_at(b, s)) {
            return Some(TargetsRef { doc: self, targets });
        }
        let spill = self.spill(b)?;
        let l = (self.spilled_links(spill).iter()).find(|l| l.label == label)?;
        Some(TargetsRef {
            doc: self,
            targets: self.targets_in(l.targets),
        })
    }

    pub(crate) fn links_of(&self, b: BlockIx) -> Vec<(&str, TargetsRef<'_>)> {
        let mut out: Vec<(&str, TargetsRef<'_>)> = Vec::new();
        let layout = self.layout(b);
        for (s, n) in layout.slots().iter().zip(layout.names()) {
            if let Some(targets) = self.links_at(b, s) {
                out.push((self.strings.get(*n), TargetsRef { doc: self, targets }));
            }
        }
        if let Some(spill) = self.spill(b) {
            for l in self.spilled_links(spill) {
                let targets = self.targets_in(l.targets);
                out.push((self.strings.get(l.label), TargetsRef { doc: self, targets }));
            }
        }
        out.sort_by_key(|(k, _)| *k);
        out
    }

    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    fn table(&self, b: BlockIx) -> (&PwTable, u32) {
        let at = self.blocks[b as usize];
        (&self.tables[at.table as usize], at.row)
    }

    /// The block's struct, for reading by offset.
    pub fn row(&self, b: BlockIx) -> &[u8] {
        let (t, row) = self.table(b);
        t.row(row)
    }

    pub fn layout(&self, b: BlockIx) -> &PwLayout {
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
        same.flat_map(|t| t.layout.slots()).find(|s| {
            s.declaring_plugin == plugin && s.declaring_type == declaring_type && s.number == number
        })
    }

    /// The name handles of the layout `hash` names, in slot order.
    pub fn names(&self, hash: &[u8; 32]) -> Option<&[FixedStringPtr]> {
        let t = self.tables.iter().find(|t| t.layout.hash == *hash)?;
        Some(t.layout.names())
    }

    /// `template`'s labels for the layout `hash` names: a list lined up with its names, 0 meaning
    /// the real name. `None` when it labels nothing there.
    pub fn labels(&self, hash: &[u8; 32], template: &str) -> Option<&[u32]> {
        self.labels
            .iter()
            .find(|l| {
                self.strings.get(self.templates[l.template as usize]) == template
                    && self.tables[l.table as usize].layout.hash == *hash
            })
            .map(|l| &*l.list)
    }

    /// What block `b`'s template calls `member`, if it labels it.
    pub fn member_label(&self, b: BlockIx, member: &str) -> Option<&str> {
        let template = u32_at(self.row(b), TEMPLATE_AT).checked_sub(1)?;
        let table = self.blocks[b as usize].table;
        let labels = self
            .labels
            .iter()
            .find(|l| l.template == template && l.table == table)?;
        let names = self.layout(b).names();
        let at = names.iter().position(|n| self.strings.get(*n) == member)?;
        FixedStringPtr::from_raw(labels.list[at]).map(|l| self.strings.get(l))
    }

    /// Whether block `b`'s type is locked: `ty` is then a name no registry holds (ADR 0034).
    pub fn is_locked(&self, b: BlockIx) -> bool {
        let t = self.table(b).0;
        t.shown != t.name
    }

    /// The types that make this file read-only, each once.
    pub fn locked_types(&self) -> impl Iterator<Item = &str> + '_ {
        (self.tables.iter())
            .filter(|t| t.shown != t.name)
            .map(|t| self.strings.get(t.name))
    }

    /// Whether a locked type makes this file read-only.
    pub fn read_only(&self) -> bool {
        self.locked_types().next().is_some()
    }

    /// The installed type of block `b`, if it has one.
    pub fn type_ix(&self, b: BlockIx) -> Option<TypeIx> {
        let ix = self.table(b).0.type_ix;
        (ix != NO_TYPE).then_some(ix)
    }

    /// Where the layout `hash` names keeps its present bits.
    pub fn present_offset(&self, hash: &[u8; 32]) -> Option<u32> {
        let t = self.tables.iter().find(|t| t.layout.hash == *hash)?;
        Some(t.layout.present_offset)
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
        self.strings.get(self.table(b).0.name)
    }

    /// Whether the value is in the slot. A clear bit isn't absence: [`PwDocument::spilled`] may hold
    /// it, so this and the `*_at` reads below are the row alone, for what also reads the spill.
    fn present(&self, b: BlockIx, s: &MemberSlot) -> bool {
        let (t, row) = self.table(b);
        let at = t.layout.present_offset as usize + (s.present / 8) as usize;
        t.row(row)[at] & (1 << (s.present % 8)) != 0
    }

    pub(crate) fn str_at(&self, b: BlockIx, s: &MemberSlot) -> Option<&str> {
        let set = self.present(b, s) && s.kind() == SlotKind::Str;
        set.then(|| u32_at(self.row(b), s.offset))
            .and_then(FixedStringPtr::from_raw)
            .map(|p| self.strings.get(p))
    }

    pub(crate) fn int_at(&self, b: BlockIx, s: &MemberSlot) -> Option<i64> {
        (self.present(b, s) && s.kind() == SlotKind::Int)
            .then(|| u64_at(self.row(b), s.offset) as i64)
    }

    pub(crate) fn float_at(&self, b: BlockIx, s: &MemberSlot) -> Option<f64> {
        (self.present(b, s) && s.kind() == SlotKind::Float)
            .then(|| f64::from_bits(u64_at(self.row(b), s.offset)))
    }

    pub(crate) fn bool_at(&self, b: BlockIx, s: &MemberSlot) -> Option<bool> {
        (self.present(b, s) && s.kind() == SlotKind::Bool)
            .then(|| self.row(b)[s.offset as usize] != 0)
    }

    fn span_at(&self, b: BlockIx, s: &MemberSlot) -> Span {
        let row = self.row(b);
        Span {
            at: u32_at(row, s.offset),
            len: u32_at(row, s.offset + 4),
        }
    }

    pub(crate) fn list_at(&self, b: BlockIx, s: &MemberSlot) -> Option<&[FixedStringPtr]> {
        (self.present(b, s) && s.kind() == SlotKind::StrList).then(|| {
            let span = self.span_at(b, s);
            &self.lists[span.at as usize..(span.at + span.len) as usize]
        })
    }

    pub(crate) fn links_at(&self, b: BlockIx, s: &MemberSlot) -> Option<&[Target]> {
        (self.present(b, s) && s.kind() == SlotKind::Links)
            .then(|| self.targets_in(self.span_at(b, s)))
    }

    /// A target as its key.
    pub fn target_key(&self, t: Target) -> &str {
        self.strings.get(t.key)
    }

    /// A member of block `b`'s own layout, by its permanent identity.
    pub fn slot_of(&self, b: BlockIx, plugin: &str, ty: u32, number: u32) -> Option<&MemberSlot> {
        let plugin = self.strings.find(plugin)?;
        let layout = self.layout(b);
        (layout.slots().iter())
            .find(|s| s.declaring_plugin == plugin && s.declaring_type == ty && s.number == number)
    }

    /// A member's value in the block's spill: what its slot couldn't hold.
    pub fn spilled(&self, b: BlockIx, s: &MemberSlot) -> Option<Tagged> {
        let name = self.layout(b).name_of(s);
        let spill = self.spill(b)?;
        (self.spilled_fields(spill).iter())
            .find(|e| e.key == name)
            .map(|e| e.value.read())
    }

    fn spill(&self, b: BlockIx) -> Option<PwSpill> {
        let at = u32_at(self.row(b), SPILL_AT);
        (at != 0).then(|| self.spills[at as usize - 1])
    }

    fn spilled_fields(&self, s: PwSpill) -> &[PwEntry] {
        &self.spill_fields[s.fields.at as usize..(s.fields.at + s.fields.len) as usize]
    }

    fn spilled_links(&self, s: PwSpill) -> &[PwSpillLink] {
        &self.spill_links[s.links.at as usize..(s.links.at + s.links.len) as usize]
    }

    fn targets_in(&self, s: Span) -> &[Target] {
        &self.targets[s.at as usize..(s.at + s.len) as usize]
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
                self.values_in(s)
                    .iter()
                    .map(|x| self.value(x.read()))
                    .collect(),
            ),
            Tagged::Object(s) => {
                let mut o = Map::new();
                for e in self.entries_in(s) {
                    o.insert(
                        self.strings.get(e.key).to_owned(),
                        self.value(e.value.read()),
                    );
                }
                Value::Object(o)
            }
        }
    }

    fn slot_value(&self, b: BlockIx, s: &MemberSlot) -> Option<Value> {
        if !self.present(b, s) {
            return None;
        }
        Some(match s.kind() {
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
                self.value(self.values[at as usize - 1].read())
            }
            SlotKind::Links => return None,
        })
    }

    /// The block as the model's owned form.
    pub fn block(&self, b: BlockIx) -> Block {
        let mut fields = Map::new();
        let mut links = std::collections::BTreeMap::new();
        let layout = self.layout(b);
        for (s, n) in layout.slots().iter().zip(layout.names()) {
            let name = self.strings.get(*n).to_owned();
            if s.kind() == SlotKind::Links {
                if let Some(ts) = self.links_at(b, s) {
                    let keys = ts.iter().map(|t| self.target_key(*t).to_owned());
                    links.insert(name, keys.collect());
                }
            } else if let Some(v) = self.slot_value(b, s) {
                fields.insert(name, v);
            }
        }
        if let Some(spill) = self.spill(b) {
            for e in self.spilled_fields(spill) {
                fields.insert(
                    self.strings.get(e.key).to_owned(),
                    self.value(e.value.read()),
                );
            }
            for l in self.spilled_links(spill) {
                let keys =
                    (self.targets_in(l.targets).iter()).map(|t| self.target_key(*t).to_owned());
                links.insert(self.strings.get(l.label).to_owned(), keys.collect());
            }
        }
        let template = u32_at(self.row(b), TEMPLATE_AT);
        Block {
            id: self.key(b).to_owned(),
            ty: self.type_name(b).to_owned(),
            template: (template != 0).then(|| {
                self.strings
                    .get(self.templates[template as usize - 1])
                    .to_owned()
            }),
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
            .map(|b| self.layout(b).slots().len())
            .sum()
    }

    /// Bytes of rows, arenas excluded: what the blocks' structs cost.
    pub fn row_bytes(&self) -> usize {
        self.tables.iter().map(|t| t.rows.len()).sum()
    }
}

impl Serialize for PwDocument {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_concept_file().serialize(s)
    }
}

impl PartialEq for PwDocument {
    fn eq(&self, other: &Self) -> bool {
        self.to_concept_file() == other.to_concept_file()
    }
}

//! Reading a [`Document`]: [`BlockRef`] and what hangs off it. All of it borrows the document and is
//! `Copy`, so a block is passed by value and nothing is cloned to read it. A value keeps the row's
//! form until something asks for JSON ([`ValueRef::to_json`]), which only the edges do.

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::acf::Block;
use crate::document::{BlockIx, Document, Span, Tagged, Target};
use crate::strings::FixedStringPtr;

/// A block of a document.
#[derive(Clone, Copy)]
pub struct BlockRef<'d> {
    pub doc: &'d Document,
    pub ix: BlockIx,
    pub id: &'d str,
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
    pub(crate) doc: &'d Document,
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
                        value: Repr::Tagged(*t),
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
                    .map(|(k, t)| {
                        let v = ValueRef {
                            doc,
                            value: Repr::Tagged(*t),
                        };
                        (doc.strings.get(*k), v)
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
    pub(crate) doc: &'d Document,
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
    pub(crate) doc: &'d Document,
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
    pub(crate) doc: &'d Document,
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
pub fn handle(doc: &Document, s: &str) -> Option<FixedStringPtr> {
    doc.strings.find(s)
}

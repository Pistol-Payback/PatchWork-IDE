//! The abstract representation of a structured input: a layout tree over bytes. Fixed spans
//! are left alone, holes are generated and mutated, repeats and choices vary the structure,
//! and derived fields (lengths, counts, checksums) are recomputed from named spans so framing
//! stays valid unless a mutation breaks it on purpose.

use std::collections::BTreeMap;

/// How a derived or generated integer is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntEnc {
    /// ASCII decimal, e.g. `Content-Length: 42`.
    Decimal,
    U8,
    U16Le,
    U16Be,
    U32Le,
    U32Be,
}

impl IntEnc {
    pub fn encode(self, v: u64) -> Vec<u8> {
        match self {
            IntEnc::Decimal => v.to_string().into_bytes(),
            IntEnc::U8 => vec![v as u8],
            IntEnc::U16Le => (v as u16).to_le_bytes().to_vec(),
            IntEnc::U16Be => (v as u16).to_be_bytes().to_vec(),
            IntEnc::U32Le => (v as u32).to_le_bytes().to_vec(),
            IntEnc::U32Be => (v as u32).to_be_bytes().to_vec(),
        }
    }
}

/// What a derived field is computed from its named span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Derive {
    /// Byte length of the span.
    Length,
    /// Number of items in the span (the span must be a [`Node::Repeat`]).
    Count,
    /// CRC-32 (IEEE) of the span's bytes.
    Crc32,
}

/// How a hole's bytes are produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gen {
    /// Any bytes, length within `min..=max`.
    Bytes { min: usize, max: usize },
    /// Bytes drawn from `alphabet`, length within `min..=max`.
    Text {
        alphabet: Vec<u8>,
        min: usize,
        max: usize,
    },
    /// An integer within `min..=max`, encoded.
    Int { min: u64, max: u64, enc: IntEnc },
    /// One of these byte strings.
    OneOf(Vec<Vec<u8>>),
}

impl Gen {
    pub fn text(alphabet: &str, min: usize, max: usize) -> Gen {
        Gen::Text {
            alphabet: alphabet.as_bytes().to_vec(),
            min,
            max,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    /// Left alone: magic numbers, keywords, separators.
    Fixed(Vec<u8>),
    /// Generated and mutated.
    Hole {
        name: String,
        gen: Gen,
    },
    Seq(Vec<Node>),
    /// `min..=max` copies of `node`, with `sep` between them.
    Repeat {
        node: Box<Node>,
        min: usize,
        max: usize,
        sep: Vec<u8>,
    },
    /// Exactly one alternative.
    Choice(Vec<Node>),
    /// A span derived fields can refer to.
    Named {
        name: String,
        node: Box<Node>,
    },
    /// Computed from the named span `of` after generation and every mutation.
    Derived {
        of: String,
        derive: Derive,
        enc: IntEnc,
    },
}

/// Builders, so layouts read like the format they describe.
pub fn fixed(b: impl AsRef<[u8]>) -> Node {
    Node::Fixed(b.as_ref().to_vec())
}
pub fn hole(name: &str, gen: Gen) -> Node {
    Node::Hole {
        name: name.to_owned(),
        gen,
    }
}
pub fn seq(nodes: impl IntoIterator<Item = Node>) -> Node {
    Node::Seq(nodes.into_iter().collect())
}
pub fn repeat(node: Node, min: usize, max: usize, sep: impl AsRef<[u8]>) -> Node {
    Node::Repeat {
        node: Box::new(node),
        min,
        max,
        sep: sep.as_ref().to_vec(),
    }
}
pub fn choice(nodes: impl IntoIterator<Item = Node>) -> Node {
    Node::Choice(nodes.into_iter().collect())
}
pub fn named(name: &str, node: Node) -> Node {
    Node::Named {
        name: name.to_owned(),
        node: Box::new(node),
    }
}
pub fn derived(of: &str, derive: Derive, enc: IntEnc) -> Node {
    Node::Derived {
        of: of.to_owned(),
        derive,
        enc,
    }
}

/// A concrete input: the layout's choices, counts and hole bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Val {
    Fixed,
    Hole(Vec<u8>),
    Seq(Vec<Val>),
    Repeat(Vec<Val>),
    Choice(usize, Box<Val>),
    Named(Box<Val>),
    /// `Some(bytes)`: framing deliberately broken (the derived value is replaced).
    Derived(Option<Vec<u8>>),
}

impl Val {
    /// Whether any derived field was corrupted.
    pub fn framing_broken(&self) -> bool {
        match self {
            Val::Derived(c) => c.is_some(),
            Val::Seq(v) | Val::Repeat(v) => v.iter().any(Val::framing_broken),
            Val::Choice(_, v) | Val::Named(v) => v.framing_broken(),
            Val::Fixed | Val::Hole(_) => false,
        }
    }
}

/// Layout errors found by [`check`].
pub fn check(node: &Node) -> Result<(), String> {
    fn names(n: &Node, out: &mut Vec<String>) {
        match n {
            Node::Named { name, node } => {
                out.push(name.clone());
                names(node, out);
            }
            Node::Seq(v) | Node::Choice(v) => v.iter().for_each(|c| names(c, out)),
            Node::Repeat { node, .. } => names(node, out),
            _ => {}
        }
    }
    fn derived_inside(n: &Node) -> bool {
        match n {
            Node::Derived { .. } => true,
            Node::Seq(v) | Node::Choice(v) => v.iter().any(derived_inside),
            Node::Repeat { node, .. } | Node::Named { node, .. } => derived_inside(node),
            _ => false,
        }
    }
    fn walk(n: &Node, names: &[String]) -> Result<(), String> {
        match n {
            Node::Derived { of, .. } if !names.contains(of) => {
                Err(format!("derived field refers to unknown span `{of}`"))
            }
            Node::Named { name, node } if derived_inside(node) => Err(format!(
                "span `{name}` contains a derived field; derived fields measure finished bytes"
            )),
            Node::Choice(v) if v.is_empty() => Err("empty choice".into()),
            Node::Repeat { min, max, .. } if min > max => Err("repeat min > max".into()),
            Node::Seq(v) | Node::Choice(v) => v.iter().try_for_each(|c| walk(c, names)),
            Node::Repeat { node, .. } | Node::Named { node, .. } => walk(node, names),
            _ => Ok(()),
        }
    }
    let mut all = Vec::new();
    names(node, &mut all);
    let mut sorted = all.clone();
    sorted.sort();
    sorted.dedup();
    if sorted.len() != all.len() {
        return Err("span names must be unique".into());
    }
    walk(node, &all)
}

pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for b in bytes {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Spans measured in a first pass: name → (bytes, item count).
type Spans = BTreeMap<String, (Vec<u8>, usize)>;

fn emit(n: &Node, v: &Val, spans: &Spans, out: &mut Vec<u8>, record: &mut Spans) {
    match (n, v) {
        (Node::Fixed(b), _) => out.extend_from_slice(b),
        (Node::Hole { .. }, Val::Hole(b)) => out.extend_from_slice(b),
        (Node::Seq(ns), Val::Seq(vs)) => {
            for (n, v) in ns.iter().zip(vs) {
                emit(n, v, spans, out, record);
            }
        }
        (Node::Repeat { node, sep, .. }, Val::Repeat(vs)) => {
            for (i, v) in vs.iter().enumerate() {
                if i > 0 {
                    out.extend_from_slice(sep);
                }
                emit(node, v, spans, out, record);
            }
        }
        (Node::Choice(ns), Val::Choice(i, v)) => {
            if let Some(n) = ns.get(*i) {
                emit(n, v, spans, out, record);
            }
        }
        (Node::Named { name, node }, Val::Named(v)) => {
            let start = out.len();
            emit(node, v, spans, out, record);
            let count = match v.as_ref() {
                Val::Repeat(items) => items.len(),
                _ => 0,
            };
            record.insert(name.clone(), (out[start..].to_vec(), count));
        }
        (Node::Derived { of, derive, enc }, Val::Derived(corrupt)) => match corrupt {
            Some(b) => out.extend_from_slice(b),
            None => {
                let (bytes, count) = spans.get(of).cloned().unwrap_or_default();
                let value = match derive {
                    Derive::Length => bytes.len() as u64,
                    Derive::Count => count as u64,
                    Derive::Crc32 => u64::from(crc32(&bytes)),
                };
                out.extend_from_slice(&enc.encode(value));
            }
        },
        // A value that does not fit its node (only possible after a layout change) emits nothing.
        _ => {}
    }
}

/// The bytes of an input. Named spans are measured first, then derived fields filled in.
pub fn render(n: &Node, v: &Val) -> Vec<u8> {
    let mut spans = Spans::new();
    let mut scratch = Vec::new();
    emit(n, v, &Spans::new(), &mut scratch, &mut spans);
    let mut out = Vec::new();
    emit(n, v, &spans, &mut out, &mut Spans::new());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_fields_follow_their_spans() {
        let l = seq([
            fixed("LEN "),
            derived("body", Derive::Length, IntEnc::Decimal),
            fixed(" N"),
            derived("items", Derive::Count, IntEnc::U8),
            fixed("|"),
            named("items", repeat(hole("x", Gen::text("ab", 1, 1)), 0, 9, ",")),
            fixed("|"),
            named("body", hole("b", Gen::Bytes { min: 0, max: 9 })),
        ]);
        check(&l).unwrap();
        let v = Val::Seq(vec![
            Val::Fixed,
            Val::Derived(None),
            Val::Fixed,
            Val::Derived(None),
            Val::Fixed,
            Val::Named(Box::new(Val::Repeat(vec![
                Val::Hole(b"a".to_vec()),
                Val::Hole(b"b".to_vec()),
            ]))),
            Val::Fixed,
            Val::Named(Box::new(Val::Hole(b"hello".to_vec()))),
        ]);
        assert_eq!(render(&l, &v), b"LEN 5 N\x02|a,b|hello");
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn check_rejects_dangling_and_self_measuring_layouts() {
        assert!(check(&derived("nope", Derive::Length, IntEnc::U8)).is_err());
        let selfref = named("a", seq([derived("a", Derive::Length, IntEnc::U8)]));
        assert!(check(&selfref).unwrap_err().contains("contains a derived"));
        assert!(check(&seq([named("a", fixed("x")), named("a", fixed("y"))])).is_err());
    }
}

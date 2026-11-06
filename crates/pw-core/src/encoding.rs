//! The binary ACF encoding (ADR 0019): a self-describing, NIF-style file. Contract:
//! `docs/contracts/acf-encoding.md`.
//!
//! A block's type is the `u64` `(plugin index << 32) | permanent type number`, stored once in a
//! type table with its qualified name and **effective descriptor** (its members with their
//! declaring identities and everything that interprets them); blocks name their type-table entry
//! and their members by position in that descriptor. Every block carries its key (its ACF id).
//! Links inside the file are wire indices; a link into another repository's ACF is a mount and
//! a key (ADR 0018).
//!
//! Decoding reads member names from the embedded descriptors, so a file decodes without its
//! plugins; the registry only decides compatibility: a block whose type is not installed, or whose
//! installed descriptor differs, is **frozen** (shown, written back as it was, never edited).
//! Encoding is deterministic, so decoding and re-encoding a file reproduces its bytes.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};

use crate::acf::{qualifier, Block, ConceptFile, ACF_SCHEMA_VERSION, QUALIFIER};
use crate::layout::COMMON;
use crate::registry::{
    diag, Cardinality, CrossingRole, DeletePolicy, Diagnostic, FieldType, LinkOrdering, Registry,
    Role, CORE_NAMESPACE,
};

pub const MAGIC: [u8; 4] = *b"ACF\0";
pub const FORMAT_VERSION: u16 = 1;
/// Which encoder writes a file, in its header: reported, never refused. Bump it when the same
/// document would encode to other bytes, and regenerate the golden fixture.
pub const ENCODER_REVISION: u16 = 1;
pub const DESCRIPTOR_ENCODING_VERSION: u16 = 4;
const HEADER_BYTES: usize = 24;
const DIRECTORY_ENTRY_BYTES: usize = 28;

/// Limits checked before anything is allocated (contract "Conventions").
pub mod limits {
    pub const FILE_BYTES: usize = 256 * 1024 * 1024;
    pub const SECTIONS: usize = 32;
    pub const STRINGS: usize = 16 * 1024 * 1024;
    pub const STRING_BYTES: usize = 1024 * 1024;
    pub const TYPES: usize = 65_536;
    pub const BLOCKS: usize = 16 * 1024 * 1024;
    pub const MEMBERS: usize = 65_536;
    pub const TARGETS: usize = 1024 * 1024;
    pub const NESTING: usize = 64;
    pub const MOUNTS: usize = 65_536;
}

mod section {
    pub const STRINGS: u16 = 1;
    pub const PLUGINS: u16 = 2;
    pub const TYPES: u16 = 3;
    pub const MOUNTS: u16 = 4;
    pub const DIRECTORY: u16 = 5;
    pub const KEYS: u16 = 6;
    pub const BLOCKS: u16 = 7;
    pub const ROOTS: u16 = 8;
    pub const TEMPLATES: u16 = 9;
    pub const ALL: [u16; 9] = [
        STRINGS, PLUGINS, TYPES, MOUNTS, DIRECTORY, KEYS, BLOCKS, ROOTS, TEMPLATES,
    ];
}

/// Which exact pack a plugin's types came from: its version and the `(sha256, byteLength)` of
/// its block type pack file (ADR 0018's exact-byte identity).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PackIdentity {
    pub version: String,
    pub sha256: [u8; 32],
    pub byte_length: u64,
}

/// The identity of a pack file's bytes.
pub fn pack_identity(version: &str, bytes: &[u8]) -> PackIdentity {
    PackIdentity {
        version: version.to_owned(),
        sha256: Sha256::digest(bytes).into(),
        byte_length: bytes.len() as u64,
    }
}

/// A plugin as a file records it (the plugin table).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginEntry {
    pub id: String,
    pub pack: PackIdentity,
}

/// A type as a file records it (the type table).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeEntry {
    /// `(plugin index << 32) | permanent type number`.
    pub local_type: u64,
    pub qualified_name: String,
    pub descriptor: Vec<u8>,
    pub descriptor_sha256: [u8; 32],
}

/// A template as a file records it (the template table, ADR 0024). The name is what survives
/// the template's plugin being gone; `local_template` is `(plugin index << 32) | permanent
/// number`, 0 when the writer had no registered template of that name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateEntry {
    pub local_template: u64,
    pub qualified_name: String,
}

/// A decoded file: the ACF (keys as ids), the tables it was written with, and what could not be
/// interpreted by the installed plugins.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub acf: ConceptFile,
    pub plugins: Vec<PluginEntry>,
    pub types: Vec<TypeEntry>,
    pub templates: Vec<TemplateEntry>,
    /// By type entry: the installed entry of a type that differs compatibly. Its blocks mount in
    /// that layout, and the recorded entry only decoded them.
    pub installed: Vec<Option<TypeEntry>>,
    /// The encoder revision in the file's header.
    pub encoder_revision: u16,
    /// Keys of frozen blocks: their type is not installed, or differs incompatibly.
    /// In block order, each once (the decoder checks membership with a set, S4a).
    pub frozen: Vec<String>,
    /// Provenance and compatibility notes (`encoding.pack-differs`, `encoding.type-missing`, …).
    pub notes: Vec<Diagnostic>,
}

/// Whether `bytes` is a binary ACF (starts with the magic), as opposed to the JSON form.
pub fn is_binary(bytes: &[u8]) -> bool {
    bytes.starts_with(&MAGIC)
}

/// An ACF file's bytes as an ACF. An ACF is binary (ADR 0019): JSON comes in only through
/// [`import_json`].
pub fn read_acf(bytes: &[u8]) -> Result<ConceptFile, String> {
    decode(bytes, None).map(|d| d.acf).map_err(|d| {
        d.iter()
            .map(|x| format!("{}: {}", x.rule, x.message))
            .collect::<Vec<_>>()
            .join("; ")
    })
}

/// An ACF file's bytes in rows.
pub fn read_document(bytes: &[u8]) -> Result<crate::document::Document, String> {
    let d = decode(bytes, None).map_err(|d| {
        d.iter()
            .map(|x| format!("{}: {}", x.rule, x.message))
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    crate::document::Document::of(&d)
}

/// A JSON projection (`acf:pull`, `acf:convert`) as an ACF: import, never a stored form.
pub fn parse_json(text: &[u8]) -> Result<ConceptFile, String> {
    serde_json::from_slice(text).map_err(|e| e.to_string())
}

/// A JSON projection encoded as a new binary ACF.
pub fn import_json(
    text: &[u8],
    reg: &Registry,
    packs: &BTreeMap<String, PackIdentity>,
) -> Result<Vec<u8>, String> {
    let acf = parse_json(text)?;
    encode(&acf, reg, packs, None).map_err(|d| {
        d.iter()
            .map(|x| format!("{} {}: {}", x.rule, x.subject, x.message))
            .collect::<Vec<_>>()
            .join("; ")
    })
}

/// An ACF of `core.*` blocks only, as the IDE writes before any plugin loads: the Work Space's
/// empty ACFs and its view. The recorded pack is unstamped until a session saves the file.
pub fn encode_core(acf: &ConceptFile) -> Result<Vec<u8>, String> {
    encode(acf, &Registry::with_core(), &BTreeMap::new(), None).map_err(|d| {
        d.iter()
            .map(|x| format!("{} {}: {}", x.rule, x.subject, x.message))
            .collect::<Vec<_>>()
            .join("; ")
    })
}

/// A JSON projection of `core.*` blocks as a binary ACF.
pub fn import_core(text: &[u8]) -> Result<Vec<u8>, String> {
    encode_core(&parse_json(text)?)
}

/// An empty ACF: no roots, no blocks, valid under any plugins.
pub fn empty_acf() -> Vec<u8> {
    encode_core(&ConceptFile {
        schema_version: ACF_SCHEMA_VERSION,
        roots: vec![],
        blocks: vec![],
    })
    .expect("an ACF with no blocks encodes")
}

// ---------------------------------------------------------------------------------------------
// Bytes

/// CRC-32C (Castagnoli), as the section checksums use it.
pub(crate) fn crc32c(bytes: &[u8]) -> u32 {
    const fn table() -> [u32; 256] {
        let mut t = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = i as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 != 0 {
                    0x82F6_3B78 ^ (c >> 1)
                } else {
                    c >> 1
                };
                k += 1;
            }
            t[i] = c;
            i += 1;
        }
        t
    }
    const TABLE: [u32; 256] = table();
    let mut c = !0u32;
    for b in bytes {
        c = TABLE[((c ^ *b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn varuint(&mut self, mut v: u64) {
        loop {
            let byte = (v & 0x7F) as u8;
            v >>= 7;
            if v == 0 {
                self.0.push(byte);
                return;
            }
            self.0.push(byte | 0x80);
        }
    }
    fn varint(&mut self, v: i64) {
        self.varuint(((v << 1) ^ (v >> 63)) as u64);
    }
    /// A length-prefixed string inside a descriptor (descriptors do not use the file's table).
    fn inline_str(&mut self, s: &str) {
        self.varuint(s.len() as u64);
        self.0.extend_from_slice(s.as_bytes());
    }
}

type R<T> = Result<T, Diagnostic>;

fn bad(rule: &'static str, message: impl Into<String>) -> Diagnostic {
    diag(rule, "acf", message.into())
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Reader { bytes, pos: 0 }
    }
    fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        if n > self.remaining() {
            return Err(bad(
                "encoding.bounds",
                format!(
                    "{n} bytes wanted at {}, {} left",
                    self.pos,
                    self.remaining()
                ),
            ));
        }
        let s = &self.bytes[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    fn u8(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> R<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> R<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> R<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn hash(&mut self) -> R<[u8; 32]> {
        Ok(self.take(32)?.try_into().unwrap())
    }
    fn varuint(&mut self) -> R<u64> {
        let mut v = 0u64;
        for i in 0..10 {
            let b = self.u8()?;
            if i == 9 && b > 1 {
                return Err(bad("encoding.varint-invalid", "varint overflows 64 bits"));
            }
            v |= ((b & 0x7F) as u64) << (7 * i);
            if b & 0x80 == 0 {
                if i > 0 && b == 0 {
                    return Err(bad("encoding.varint-invalid", "non-canonical varint"));
                }
                return Ok(v);
            }
        }
        Err(bad(
            "encoding.varint-invalid",
            "varint longer than 10 bytes",
        ))
    }
    fn varint(&mut self) -> R<i64> {
        let u = self.varuint()?;
        Ok(((u >> 1) as i64) ^ -((u & 1) as i64))
    }
    /// A count of items each taking at least one byte, within `limit`.
    fn count(&mut self, limit: usize, what: &str) -> R<usize> {
        let n = self.varuint()?;
        if n > limit as u64 || n as usize > self.remaining() {
            return Err(bad(
                "encoding.bounds",
                format!(
                    "{n} {what} (limit {limit}, {} bytes left)",
                    self.remaining()
                ),
            ));
        }
        Ok(n as usize)
    }
    fn index(&mut self, len: usize, what: &str) -> R<usize> {
        let i = self.varuint()?;
        if i >= len as u64 {
            return Err(bad(
                "encoding.bounds",
                format!("{what} index {i} out of {len}"),
            ));
        }
        Ok(i as usize)
    }
    fn inline_str(&mut self) -> R<String> {
        let n = self.count(limits::STRING_BYTES, "string bytes")?;
        let b = self.take(n)?;
        String::from_utf8(b.to_vec()).map_err(|_| bad("encoding.utf8", "invalid UTF-8"))
    }
    fn done(&self, what: &str) -> R<()> {
        match self.remaining() {
            0 => Ok(()),
            n => Err(bad(
                "encoding.bounds",
                format!("{n} trailing bytes in {what}"),
            )),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Effective descriptors

/// What a member is: a field with its value kind, or a link with what interprets it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberShape {
    Field {
        value_kind: u8,
        required: bool,
    },
    Link {
        kind: String,
        role: u8,
        delete: u8,
        cardinality: u8,
        /// 0 sequence, 1 set (ADR 0019; packs cannot declare sets yet).
        ordering: u8,
        owner: bool,
        crossing: u8,
        required: bool,
        targets: Vec<String>,
    },
}

/// One member of an effective descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub number: u32,
    pub name: String,
    pub shape: MemberShape,
}

/// What a reader needs to interpret a type's blocks. Common members are the format's and aren't
/// listed, and a type's own id isn't here, so two types may share a hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Descriptor {
    /// Block type tags, sorted.
    pub tags: Vec<String>,
    /// By member number.
    pub members: Vec<Member>,
    pub open_fields: bool,
    pub distinct: Vec<Vec<String>>,
    /// A predicate's blocks are facts (ADR 0021): changing the flag is a descriptor change,
    /// never a reinterpretation of existing data.
    pub predicate: bool,
    /// A predicate's key fields.
    pub key: Vec<String>,
}

impl Descriptor {
    /// A type no registry describes: all of its blocks' members are spill.
    pub fn empty() -> Descriptor {
        Descriptor {
            tags: vec![],
            members: vec![],
            open_fields: true,
            distinct: vec![],
            predicate: false,
            key: vec![],
        }
    }

    /// Canonical bytes (`descriptorEncodingVersion` 4): strings inline, independent of any
    /// file. What the type entry's hash covers.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer::default();
        self.write_with(&mut w, &mut |w, x| w.inline_str(x));
        w.0
    }

    pub fn from_bytes(bytes: &[u8]) -> R<Descriptor> {
        let mut r = Reader::new(bytes);
        let d = Descriptor::read_with(&mut r, &mut |r| r.inline_str())?;
        r.done("descriptor")?;
        Ok(d)
    }

    /// The layout both forms share; `put` / `get` write and read a string (inline in the
    /// canonical form, a string-table index in a file).
    fn write_with(&self, w: &mut Writer, put: &mut dyn FnMut(&mut Writer, &str)) {
        w.varuint(self.tags.len() as u64);
        for t in &self.tags {
            put(w, t);
        }
        w.varuint(self.members.len() as u64);
        for m in &self.members {
            w.u32(m.number);
            put(w, &m.name);
            match &m.shape {
                MemberShape::Field {
                    value_kind,
                    required,
                } => {
                    w.u8(0);
                    w.u8(*value_kind);
                    w.u8(*required as u8);
                }
                MemberShape::Link {
                    kind,
                    role,
                    delete,
                    cardinality,
                    ordering,
                    owner,
                    crossing,
                    required,
                    targets,
                } => {
                    w.u8(1);
                    put(w, kind);
                    for b in [
                        *role,
                        *delete,
                        *cardinality,
                        *ordering,
                        *owner as u8,
                        *crossing,
                    ] {
                        w.u8(b);
                    }
                    w.u8(*required as u8);
                    w.varuint(targets.len() as u64);
                    for t in targets {
                        put(w, t);
                    }
                }
            }
        }
        w.u8(self.open_fields as u8);
        w.varuint(self.distinct.len() as u64);
        for g in &self.distinct {
            w.varuint(g.len() as u64);
            for l in g {
                put(w, l);
            }
        }
        w.u8(self.predicate as u8);
        w.varuint(self.key.len() as u64);
        for k in &self.key {
            put(w, k);
        }
    }

    fn read_with(r: &mut Reader, get: &mut dyn FnMut(&mut Reader) -> R<String>) -> R<Descriptor> {
        let n = r.count(limits::TYPES, "tags")?;
        let tags = (0..n).map(|_| get(r)).collect::<R<Vec<_>>>()?;
        let n = r.count(limits::MEMBERS, "members")?;
        let mut members = Vec::with_capacity(n);
        for _ in 0..n {
            let number = r.u32()?;
            let name = get(r)?;
            let shape = match r.u8()? {
                0 => MemberShape::Field {
                    value_kind: r.u8()?,
                    required: r.u8()? != 0,
                },
                1 => {
                    let kind = get(r)?;
                    let (role, delete, cardinality, ordering) =
                        (r.u8()?, r.u8()?, r.u8()?, r.u8()?);
                    let (owner, crossing, required) = (r.u8()? != 0, r.u8()?, r.u8()? != 0);
                    let t = r.count(limits::TYPES, "targets")?;
                    let targets = (0..t).map(|_| get(r)).collect::<R<Vec<_>>>()?;
                    MemberShape::Link {
                        kind,
                        role,
                        delete,
                        cardinality,
                        ordering,
                        owner,
                        crossing,
                        required,
                        targets,
                    }
                }
                k => return Err(bad("encoding.descriptor", format!("member kind {k}"))),
            };
            members.push(Member {
                number,
                name,
                shape,
            });
        }
        let open_fields = r.u8()? != 0;
        let n = r.count(limits::MEMBERS, "distinct groups")?;
        let mut distinct = Vec::with_capacity(n);
        for _ in 0..n {
            let g = r.count(limits::MEMBERS, "distinct links")?;
            distinct.push((0..g).map(|_| get(r)).collect::<R<Vec<_>>>()?);
        }
        let predicate = r.u8()? != 0;
        let n = r.count(limits::MEMBERS, "key fields")?;
        let key = (0..n).map(|_| get(r)).collect::<R<Vec<_>>>()?;
        Ok(Descriptor {
            tags,
            members,
            open_fields,
            distinct,
            predicate,
            key,
        })
    }
}

fn value_kind(t: FieldType) -> u8 {
    match t {
        FieldType::String => 0,
        FieldType::Int => 1,
        FieldType::Float => 2,
        FieldType::Bool => 3,
        FieldType::StringList => 4,
        FieldType::Json => 5,
    }
}

/// The effective descriptor of an installed type: its tags and every member it declares. Every
/// member needs its permanent number (ADR 0019). Lists a declaration's order means nothing in are
/// sorted, so reordering one moves no hash.
pub fn descriptor(reg: &Registry, ty: &str) -> Result<Descriptor, String> {
    let rt = reg
        .get(ty)
        .ok_or_else(|| format!("type `{ty}` is not registered"))?;
    rt.decl
        .number
        .ok_or_else(|| format!("type `{ty}` has no permanent number (ADR 0019)"))?;
    let member_number = |n: Option<u32>, name: &str| {
        n.ok_or_else(|| format!("member `{name}` of `{ty}` has no permanent number (ADR 0019)"))
    };
    let mut members = Vec::new();
    for f in &rt.decl.fields {
        members.push(Member {
            number: member_number(f.number, &f.name)?,
            name: f.name.clone(),
            shape: MemberShape::Field {
                value_kind: value_kind(f.ty),
                required: f.required,
            },
        });
    }
    for l in &rt.decl.links {
        let mut targets = l.targets.clone();
        targets.sort();
        members.push(Member {
            number: member_number(l.number, &l.label)?,
            name: l.label.clone(),
            shape: MemberShape::Link {
                kind: l.kind.clone(),
                role: match l.role {
                    Role::Forward => 0,
                    Role::Back => 1,
                },
                delete: match l.delete {
                    DeletePolicy::Owned => 0,
                    DeletePolicy::Back => 1,
                },
                cardinality: match l.cardinality {
                    Cardinality::One => 0,
                    Cardinality::Many => 1,
                },
                ordering: match l.ordering {
                    LinkOrdering::Sequence => 0,
                    LinkOrdering::Set => 1,
                },
                owner: l.owner,
                crossing: match l.crossing {
                    None => 0,
                    Some(CrossingRole::Sides) => 1,
                    Some(CrossingRole::Via) => 2,
                },
                required: l.required,
                targets,
            },
        });
    }
    members.sort_by_key(|m| m.number);
    let mut tags = rt.decl.tags.clone();
    tags.sort();
    let mut distinct: Vec<Vec<String>> = rt.decl.distinct_links.clone();
    for group in &mut distinct {
        group.sort();
    }
    distinct.sort();
    Ok(Descriptor {
        tags,
        members,
        open_fields: rt.decl.open_fields,
        distinct,
        predicate: rt.decl.predicate,
        key: rt.decl.key.clone(),
    })
}

// ---------------------------------------------------------------------------------------------
// Encoding

#[derive(Default)]
struct Strings {
    list: Vec<String>,
    index: HashMap<String, u64>,
}

impl Strings {
    fn new() -> Self {
        let mut s = Strings::default();
        s.intern("");
        s
    }
    fn intern(&mut self, v: &str) -> u64 {
        if let Some(i) = self.index.get(v) {
            return *i;
        }
        let i = self.list.len() as u64;
        self.list.push(v.to_owned());
        self.index.insert(v.to_owned(), i);
        i
    }
}

/// A type resolved for encoding: its table entry and parsed descriptor.
struct Resolved {
    entry_index: usize,
    descriptor: Descriptor,
}

fn tagged(w: &mut Writer, s: &mut Strings, v: &Value, depth: usize) -> Result<(), String> {
    if depth > limits::NESTING {
        return Err(format!("value nested deeper than {}", limits::NESTING));
    }
    match v {
        Value::Null => w.u8(0),
        Value::Bool(false) => w.u8(1),
        Value::Bool(true) => w.u8(2),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                w.u8(3);
                w.varint(i);
            } else if let Some(u) = n.as_u64() {
                w.u8(4);
                w.varuint(u);
            } else {
                w.u8(5);
                w.u64(n.as_f64().unwrap_or(0.0).to_bits());
            }
        }
        Value::String(x) => {
            w.u8(6);
            w.varuint(s.intern(x));
        }
        Value::Array(a) => {
            w.u8(8);
            w.varuint(a.len() as u64);
            for x in a {
                tagged(w, s, x, depth + 1)?;
            }
        }
        Value::Object(o) => {
            w.u8(9);
            w.varuint(o.len() as u64);
            for (k, x) in o {
                w.varuint(s.intern(k));
                tagged(w, s, x, depth + 1)?;
            }
        }
    }
    Ok(())
}

/// Encode an ACF. `packs` gives each plugin's exact pack identity (plugins without one are
/// recorded with an empty version and a zero hash); `previous`, the file this one was decoded
/// from, supplies the recorded types and plugins of its frozen blocks so they are written back as
/// they were. Refused: duplicate ids, types neither installed nor recorded, unnumbered types.
pub fn encode(
    acf: &ConceptFile,
    reg: &Registry,
    packs: &BTreeMap<String, PackIdentity>,
    previous: Option<&Decoded>,
) -> Result<Vec<u8>, Vec<Diagnostic>> {
    let fail = |rule: &'static str, subject: &str, m: String| vec![diag(rule, subject, m)];
    let mut wire: HashMap<&str, usize> = HashMap::new();
    for (i, b) in acf.blocks.iter().enumerate() {
        if wire.insert(b.id.as_str(), i).is_some() {
            return Err(fail("block.unique-id", &b.id, "duplicate block id".into()));
        }
        if b.id.contains(QUALIFIER) || b.id.is_empty() {
            return Err(fail(
                "block.id-unqualified",
                &b.id,
                format!("a key may not be empty or contain `{QUALIFIER}`"),
            ));
        }
    }
    let frozen_keys: HashSet<&str> = previous
        .map(|p| p.frozen.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let mut strings = Strings::new();
    // Plugins: `core` first, then by first use.
    let mut plugins: Vec<PluginEntry> = Vec::new();
    let plugin_entry = |id: &str| -> PluginEntry {
        let recorded = previous.and_then(|p| p.plugins.iter().find(|e| e.id == id));
        PluginEntry {
            id: id.to_owned(),
            pack: packs
                .get(id)
                .cloned()
                .or_else(|| recorded.map(|e| e.pack.clone()))
                .unwrap_or(PackIdentity {
                    version: String::new(),
                    sha256: [0; 32],
                    byte_length: 0,
                }),
        }
    };
    plugins.push(plugin_entry(CORE_NAMESPACE));
    let mut types: Vec<TypeEntry> = Vec::new();
    let mut resolved: HashMap<String, Resolved> = HashMap::new();
    for b in &acf.blocks {
        let freeze = frozen_keys.contains(b.id.as_str());
        let cache_key = format!("{}{}", if freeze { "!" } else { "" }, b.ty);
        if resolved.contains_key(&cache_key) {
            continue;
        }
        let recorded = previous.and_then(|p| p.types.iter().find(|t| t.qualified_name == b.ty));
        let installed = if freeze { None } else { reg.get(&b.ty) };
        let (plugin, number, descriptor) = match (installed, recorded) {
            (Some(rt), _) => {
                let d = descriptor(reg, &b.ty)
                    .map_err(|m| fail("encoding.type-unnumbered", &b.id, m))?;
                let n = rt.decl.number.unwrap_or_default();
                (rt.plugin.clone(), n, d)
            }
            (None, Some(t)) => {
                let plugin_index = (t.local_type >> 32) as usize;
                let p = previous
                    .and_then(|p| p.plugins.get(plugin_index))
                    .map(|e| e.id.clone())
                    .unwrap_or_default();
                let d = Descriptor::from_bytes(&t.descriptor).map_err(|e| vec![e])?;
                (p, t.local_type as u32, d)
            }
            (None, None) => {
                return Err(fail(
                    "encoding.type-unknown",
                    &b.id,
                    format!("type `{}` is neither installed nor recorded", b.ty),
                ))
            }
        };
        let plugin_index = match plugins.iter().position(|p| p.id == plugin) {
            Some(i) => i,
            None => {
                plugins.push(plugin_entry(&plugin));
                plugins.len() - 1
            }
        };
        let bytes = descriptor.to_bytes();
        types.push(TypeEntry {
            local_type: ((plugin_index as u64) << 32) | number as u64,
            qualified_name: b.ty.clone(),
            descriptor_sha256: Sha256::digest(&bytes).into(),
            descriptor: bytes,
        });
        resolved.insert(
            cache_key,
            Resolved {
                entry_index: types.len() - 1,
                descriptor,
            },
        );
    }
    // Templates, by first use: a record names an entry, so a fact costs one small number. One a
    // registry doesn't hold keeps its name, and the number the file it came from recorded.
    let mut template_at: HashMap<&str, usize> = HashMap::new();
    let mut templates: Vec<TemplateEntry> = Vec::new();
    for t in acf.blocks.iter().filter_map(|b| b.template.as_deref()) {
        if template_at.contains_key(t) {
            continue;
        }
        let local_template = match reg.template(t) {
            Some(r) => {
                let plugin_index = match plugins.iter().position(|p| p.id == r.plugin) {
                    Some(i) => i,
                    None => {
                        plugins.push(plugin_entry(&r.plugin));
                        plugins.len() - 1
                    }
                };
                ((plugin_index as u64) << 32) | u64::from(r.decl.number.unwrap_or_default())
            }
            None => previous
                .and_then(|p| {
                    let e = p.templates.iter().find(|e| e.qualified_name == t)?;
                    let plugin = &p.plugins.get((e.local_template >> 32) as usize)?.id;
                    let at = match plugins.iter().position(|x| x.id == *plugin) {
                        Some(i) => i,
                        None => {
                            plugins.push(plugin_entry(plugin));
                            plugins.len() - 1
                        }
                    };
                    Some(((at as u64) << 32) | (e.local_template & 0xFFFF_FFFF))
                })
                .unwrap_or(0),
        };
        template_at.insert(t, templates.len());
        templates.push(TemplateEntry {
            local_template,
            qualified_name: t.to_owned(),
        });
    }
    // Strings, in a fixed order: tables first, then blocks in wire order, then roots.
    for p in &plugins {
        strings.intern(&p.id);
        strings.intern(&p.pack.version);
    }
    for t in &types {
        strings.intern(&t.qualified_name);
    }
    for t in &templates {
        strings.intern(&t.qualified_name);
    }
    let mut mounts: Vec<String> = vec![String::new()];
    for q in acf.qualifiers() {
        if !mounts.iter().any(|m| m == q) {
            mounts.push(q.to_owned());
        }
    }
    for m in &mounts {
        strings.intern(m);
    }
    for b in &acf.blocks {
        strings.intern(&b.id);
    }
    // Links: a wire index, or (mount, key) — mount 0 is this file, for a key it lacks.
    let refs = |w: &mut Writer, s: &mut Strings, targets: &[String]| {
        w.varuint(targets.len() as u64);
        for t in targets {
            if let Some(i) = wire.get(t.as_str()) {
                w.varuint(2 * *i as u64);
                continue;
            }
            let (m, key) = match qualifier(t) {
                Some(q) => (
                    mounts.iter().position(|x| x == q).unwrap_or(0),
                    &t[q.len() + 1..],
                ),
                None => (0, t.as_str()),
            };
            let (m, key) = if m == 0 { (0, t.as_str()) } else { (m, key) };
            w.varuint(2 * (((m as u64) << 32) | s.intern(key)) + 1);
        }
    };
    let mut directory = Writer::default();
    let mut records = Writer::default();
    for b in &acf.blocks {
        let freeze = frozen_keys.contains(b.id.as_str());
        let cache_key = format!("{}{}", if freeze { "!" } else { "" }, b.ty);
        let r = &resolved[&cache_key];
        let d = &r.descriptor;
        let mut w = Writer::default();
        // The block's template: 0 for none, else 1 + its entry. Frozen is the reader's judgment,
        // never stored.
        w.varuint(
            b.template
                .as_deref()
                .map_or(0, |t| template_at[t] as u64 + 1),
        );
        w.varuint(b.name.as_deref().map_or(0, |n| strings.intern(n) + 1));
        // Wire indices: 0 to 3 are the common members, and a type's own start at 4.
        let mut members: Vec<(usize, &str, bool)> = Vec::new();
        let mut declared_fields = HashSet::new();
        let mut declared_links = HashSet::new();
        for (i, name) in COMMON.iter().enumerate() {
            if b.links.contains_key(*name) {
                declared_links.insert(*name);
                members.push((i, name, true));
            }
        }
        for (i, m) in d.members.iter().enumerate() {
            let at = COMMON.len() + i;
            match m.shape {
                MemberShape::Field { .. } if b.fields.contains_key(&m.name) => {
                    declared_fields.insert(m.name.as_str());
                    members.push((at, &m.name, false));
                }
                MemberShape::Link { .. } if b.links.contains_key(&m.name) => {
                    declared_links.insert(m.name.as_str());
                    members.push((at, &m.name, true));
                }
                _ => {}
            }
        }
        w.varuint(members.len() as u64);
        for (i, name, link) in members {
            w.varuint(i as u64);
            if link {
                refs(&mut w, &mut strings, &b.links[name]);
            } else {
                tagged(&mut w, &mut strings, &b.fields[name], 0)
                    .map_err(|m| fail("encoding.bounds", &b.id, m))?;
            }
        }
        let open_fields: Vec<_> = b
            .fields
            .iter()
            .filter(|(k, _)| !declared_fields.contains(k.as_str()))
            .collect();
        w.varuint(open_fields.len() as u64);
        for (k, v) in open_fields {
            w.varuint(strings.intern(k));
            tagged(&mut w, &mut strings, v, 0).map_err(|m| fail("encoding.bounds", &b.id, m))?;
        }
        let open_links: Vec<_> = b
            .links
            .iter()
            .filter(|(k, _)| !declared_links.contains(k.as_str()))
            .collect();
        w.varuint(open_links.len() as u64);
        for (k, ts) in open_links {
            w.varuint(strings.intern(k));
            refs(&mut w, &mut strings, ts);
        }
        directory.varuint(r.entry_index as u64);
        directory.u64(records.0.len() as u64);
        directory.varuint(w.0.len() as u64);
        records.0.extend_from_slice(&w.0);
    }
    let mut roots = Writer::default();
    refs(&mut roots, &mut strings, &acf.roots);
    let mut keys: Vec<(&str, usize)> = acf
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id.as_str(), i))
        .collect();
    keys.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut keys_w = Writer::default();
    for (k, i) in &keys {
        keys_w.varuint(strings.intern(k));
        keys_w.varuint(*i as u64);
    }
    // Descriptors are stored with their strings in the file's table (shared across types); the
    // hash covers their canonical, file-independent bytes.
    let mut types_w = Writer::default();
    for t in &types {
        types_w.u64(t.local_type);
        types_w.varuint(strings.index[&t.qualified_name]);
        types_w.u16(DESCRIPTOR_ENCODING_VERSION);
        let d = Descriptor::from_bytes(&t.descriptor).map_err(|e| vec![e])?;
        let mut compact = Writer::default();
        d.write_with(&mut compact, &mut |w, x| w.varuint(strings.intern(x)));
        types_w.varuint(compact.0.len() as u64);
        types_w.0.extend_from_slice(&compact.0);
        types_w.0.extend_from_slice(&t.descriptor_sha256);
    }
    // Tables.
    let mut strings_w = Writer::default();
    for s in &strings.list {
        strings_w.inline_str(s);
    }
    let mut plugins_w = Writer::default();
    for p in &plugins {
        plugins_w.varuint(strings.index[&p.id]);
        plugins_w.varuint(strings.index[&p.pack.version]);
        plugins_w.0.extend_from_slice(&p.pack.sha256);
        plugins_w.u64(p.pack.byte_length);
    }
    let mut mounts_w = Writer::default();
    for m in &mounts {
        mounts_w.varuint(strings.index[m.as_str()]);
    }
    let mut templates_w = Writer::default();
    for t in &templates {
        templates_w.u64(t.local_template);
        templates_w.varuint(strings.index[&t.qualified_name]);
    }
    let sections: [(u16, Vec<u8>, usize); 9] = [
        (section::STRINGS, strings_w.0, strings.list.len()),
        (section::PLUGINS, plugins_w.0, plugins.len()),
        (section::TYPES, types_w.0, types.len()),
        (section::MOUNTS, mounts_w.0, mounts.len()),
        (section::DIRECTORY, directory.0, acf.blocks.len()),
        (section::KEYS, keys_w.0, keys.len()),
        (section::BLOCKS, records.0, acf.blocks.len()),
        (section::ROOTS, roots.0, acf.roots.len()),
        (section::TEMPLATES, templates_w.0, templates.len()),
    ];
    let mut out = Writer::default();
    out.0.extend_from_slice(&MAGIC);
    out.u16(FORMAT_VERSION);
    out.u16(ENCODER_REVISION);
    out.u64(0);
    out.u32(sections.len() as u32);
    let crc = crc32c(&out.0);
    out.u32(crc);
    let mut offset = (HEADER_BYTES + DIRECTORY_ENTRY_BYTES * sections.len()) as u64;
    for (kind, bytes, count) in &sections {
        out.u16(*kind);
        out.u16(0);
        out.u64(offset);
        out.u64(bytes.len() as u64);
        out.u32(*count as u32);
        out.u32(crc32c(bytes));
        offset += bytes.len() as u64;
    }
    for (_, bytes, _) in &sections {
        out.0.extend_from_slice(bytes);
    }
    if out.0.len() > limits::FILE_BYTES {
        return Err(fail(
            "encoding.bounds",
            "acf",
            format!("{} bytes exceeds the file limit", out.0.len()),
        ));
    }
    Ok(out.0)
}

// ---------------------------------------------------------------------------------------------
// Decoding

fn untagged(r: &mut Reader, strings: &[String], depth: usize) -> R<Value> {
    if depth > limits::NESTING {
        return Err(bad("encoding.bounds", "value nested too deep"));
    }
    Ok(match r.u8()? {
        0 => Value::Null,
        1 => Value::Bool(false),
        2 => Value::Bool(true),
        3 => Value::Number(r.varint()?.into()),
        4 => Value::Number(r.varuint()?.into()),
        5 => Number::from_f64(f64::from_bits(r.u64()?))
            .map(Value::Number)
            .ok_or_else(|| bad("encoding.value", "a non-finite float"))?,
        6 => Value::String(strings[r.index(strings.len(), "string")?].clone()),
        7 => {
            let n = r.count(limits::FILE_BYTES, "bytes")?;
            let b = r.take(n)?;
            Value::Array(b.iter().map(|x| Value::Number((*x).into())).collect())
        }
        8 => {
            let n = r.count(limits::TARGETS, "array items")?;
            let mut a = Vec::with_capacity(n);
            for _ in 0..n {
                a.push(untagged(r, strings, depth + 1)?);
            }
            Value::Array(a)
        }
        9 => {
            let n = r.count(limits::MEMBERS, "object keys")?;
            let mut o = Map::new();
            for _ in 0..n {
                let k = strings[r.index(strings.len(), "string")?].clone();
                let v = untagged(r, strings, depth + 1)?;
                if o.insert(k, v).is_some() {
                    return Err(bad("encoding.value", "duplicate object key"));
                }
            }
            Value::Object(o)
        }
        t => return Err(bad("encoding.value", format!("unknown value tag {t}"))),
    })
}

/// `bytes`'s SHA-256 as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The block type hash of an installed type (`descriptorSha256`) as hex: the one check for a block
/// type. `None` for a type with no descriptor.
pub fn block_type_hash(reg: &Registry, ty: &str) -> Option<String> {
    Some(sha256_hex(&descriptor(reg, ty).ok()?.to_bytes()))
}

/// Whether a type's change leaves its blocks reading the same way, and the members it added. Only
/// what changes how a block reads is incompatible: a recorded member removed, renumbered, renamed
/// or of another kind, a new required member, or a change to `predicate` or `key`. Tags, targets
/// and other link properties, an existing member's `required` and `openFields` aren't.
fn compatible<'d>(recorded: &Descriptor, installed: &'d Descriptor) -> Option<Vec<&'d Member>> {
    if recorded.predicate != installed.predicate || recorded.key != installed.key {
        return None;
    }
    let same_kind = |a: &MemberShape, b: &MemberShape| match (a, b) {
        (MemberShape::Link { .. }, MemberShape::Link { .. }) => true,
        (MemberShape::Field { value_kind: x, .. }, MemberShape::Field { value_kind: y, .. }) => {
            x == y
        }
        _ => false,
    };
    for m in &recorded.members {
        let now = installed.members.iter().find(|x| x.number == m.number)?;
        if now.name != m.name || !same_kind(&now.shape, &m.shape) {
            return None;
        }
    }
    let added: Vec<&Member> = (installed.members.iter())
        .filter(|m| !recorded.members.iter().any(|r| r.number == m.number))
        .collect();
    let required = |m: &&Member| match m.shape {
        MemberShape::Field { required, .. } | MemberShape::Link { required, .. } => required,
    };
    (!added.iter().any(required)).then_some(added)
}

/// Whether a value is valid for a field of `kind`, in its slot or not: an integer in a `float` and
/// an `int` above `i64::MAX` are valid, a null only in `json`.
fn valid_for(kind: u8, v: &Value) -> bool {
    match (kind, v) {
        (5, _) => true,
        (0, Value::String(_)) | (3, Value::Bool(_)) => true,
        (1, Value::Number(n)) => n.is_i64() || n.is_u64(),
        (2, Value::Number(_)) => true,
        (4, Value::Array(a)) => a.iter().all(Value::is_string),
        _ => false,
    }
}

/// Report the open data a type's new members take over: never dropped, and a claim that doesn't
/// fit stays in the spill as a conflict. One note per member, with its count.
fn claims(
    ty: &str,
    entry: usize,
    added: &[&Member],
    directory: &[(usize, u64, u64)],
    blocks: &[Block],
    notes: &mut Vec<Diagnostic>,
) {
    for m in added {
        let (mut claimed, mut conflict) = (0, 0);
        for (b, _) in blocks.iter().zip(directory).filter(|(_, d)| d.0 == entry) {
            let (field, link) = (b.fields.get(&m.name), b.links.contains_key(&m.name));
            match (&m.shape, field) {
                (MemberShape::Field { value_kind, .. }, Some(v)) if valid_for(*value_kind, v) => {
                    claimed += 1
                }
                (MemberShape::Link { .. }, None) if link => claimed += 1,
                _ if field.is_some() || link => conflict += 1,
                _ => {}
            }
        }
        let subject = format!("{ty}.{}", m.name);
        if claimed > 0 {
            let message = format!(
                "{claimed} block(s) already held this as open data, and it's now the member"
            );
            notes.push(diag("encoding.open-field-claimed", &subject, message));
        }
        if conflict > 0 {
            let message = format!("{conflict} block(s) hold open data that doesn't fit this member: it stays in the spill");
            notes.push(diag("encoding.open-field-conflict", &subject, message));
        }
    }
}

/// Whether two documents are the same (`encoding.fidelity`): down to unsigned integers, float
/// bits, absent versus empty, ordered links and invalid data.
pub fn same_document(a: &ConceptFile, b: &ConceptFile) -> bool {
    a.roots == b.roots
        && a.blocks.len() == b.blocks.len()
        && a.blocks.iter().zip(&b.blocks).all(|(x, y)| {
            (&x.id, &x.ty, &x.template, &x.name, &x.links)
                == (&y.id, &y.ty, &y.template, &y.name, &y.links)
                && x.fields.len() == y.fields.len()
                && (x.fields.iter()).all(|(k, v)| y.fields.get(k).is_some_and(|w| same_value(v, w)))
        })
}

fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x.as_i64(), x.as_u64()) == (y.as_i64(), y.as_u64())
                && x.as_f64().map(f64::to_bits) == y.as_f64().map(f64::to_bits)
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(v, w)| same_value(v, w))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| same_value(v, w)))
        }
        _ => a == b,
    }
}

/// Check a file before it can be edited (`encoding.fidelity`): re-encoded under the pack identities
/// it recorded and decoded again, it's the same document. Equal bytes settle it without a second
/// decode; other bytes aren't a failure, so no pack update or encoder revision locks a file.
pub fn check_fidelity(
    bytes: &[u8],
    d: &Decoded,
    reg: &Registry,
    recorded: &BTreeMap<String, PackIdentity>,
) -> Result<(), Vec<Diagnostic>> {
    let again = encode(&d.acf, reg, recorded, Some(d))?;
    if again == bytes {
        return Ok(());
    }
    let back = decode(&again, Some(reg))?;
    if same_document(&d.acf, &back.acf) {
        return Ok(());
    }
    Err(vec![diag(
        "encoding.fidelity",
        "acf",
        "it doesn't round-trip to the same document; open it read-only",
    )])
}

/// Decode a binary ACF. Member names come from the embedded descriptors, so no plugin is needed
/// to read it; with `reg`, each type is checked against the installed one and blocks of missing
/// or changed types are reported frozen.
pub fn decode(bytes: &[u8], reg: Option<&Registry>) -> Result<Decoded, Vec<Diagnostic>> {
    decode_inner(bytes, reg).map_err(|d| vec![d])
}

/// What a file's tables hold, before any block: all a check of its types needs.
struct Tables<'b> {
    encoder_revision: u16,
    found: BTreeMap<u16, (&'b [u8], usize)>,
    strings: Vec<String>,
    plugins: Vec<PluginEntry>,
    types: Vec<TypeEntry>,
    descriptors: Vec<Descriptor>,
}

/// How a file's recorded types compare with the installed ones.
struct Compared {
    notes: Vec<Diagnostic>,
    /// By type entry.
    incompatible: HashSet<usize>,
    installed: Vec<Option<TypeEntry>>,
    /// Compatible types' added members, by type entry, from the installed descriptors.
    added: Vec<(usize, Vec<Member>)>,
}

fn compare_types(reg: &Registry, types: &[TypeEntry], descriptors: &[Descriptor]) -> Compared {
    let mut c = Compared {
        notes: Vec::new(),
        incompatible: HashSet::new(),
        installed: vec![None; types.len()],
        added: Vec::new(),
    };
    for (ti, t) in types.iter().enumerate() {
        let now = match descriptor(reg, &t.qualified_name) {
            Ok(d) => d,
            Err(m) => {
                c.notes
                    .push(diag("encoding.type-missing", &t.qualified_name, m));
                c.incompatible.insert(ti);
                continue;
            }
        };
        let bytes = now.to_bytes();
        let hash: [u8; 32] = Sha256::digest(&bytes).into();
        if hash == t.descriptor_sha256 {
            continue;
        }
        let number = reg.get(&t.qualified_name).and_then(|x| x.decl.number);
        let same_type = number == Some(t.local_type as u32);
        let change = compatible(&descriptors[ti], &now).filter(|_| same_type);
        let Some(added) = change else {
            c.notes.push(diag(
                "encoding.type-changed",
                &t.qualified_name,
                format!(
                    "the installed `{}` interprets blocks differently from the file's; its blocks are frozen",
                    t.qualified_name
                ),
            ));
            c.incompatible.insert(ti);
            continue;
        };
        c.notes.push(diag(
            if added.is_empty() {
                "encoding.type-revised"
            } else {
                "encoding.type-grown"
            },
            &t.qualified_name,
            format!(
                "the installed `{}` differs compatibly; nothing is frozen, and the next save records it",
                t.qualified_name
            ),
        ));
        c.added.push((ti, added.into_iter().cloned().collect()));
        c.installed[ti] = Some(TypeEntry {
            local_type: t.local_type,
            qualified_name: t.qualified_name.clone(),
            descriptor: bytes,
            descriptor_sha256: hash,
        });
    }
    c
}

/// How a file's types compare with the installed ones, reading its tables and no block: what
/// environment validation needs of every ACF in a Work Space. The names are the frozen types.
pub fn check_types(
    bytes: &[u8],
    reg: &Registry,
) -> Result<(Vec<Diagnostic>, Vec<String>), Vec<Diagnostic>> {
    let t = read_tables(bytes).map_err(|d| vec![d])?;
    let c = compare_types(reg, &t.types, &t.descriptors);
    let frozen = (t.types.iter().enumerate())
        .filter(|(i, _)| c.incompatible.contains(i))
        .map(|(_, e)| e.qualified_name.clone())
        .collect();
    Ok((c.notes, frozen))
}

fn decode_inner(bytes: &[u8], reg: Option<&Registry>) -> R<Decoded> {
    let Tables {
        encoder_revision,
        found,
        strings,
        plugins,
        types,
        descriptors,
    } = read_tables(bytes)?;
    let get = |kind: u16| {
        found
            .get(&kind)
            .copied()
            .ok_or_else(|| bad("encoding.bounds", format!("section {kind} missing")))
    };
    let str_at =
        |r: &mut Reader| -> R<String> { Ok(strings[r.index(strings.len(), "string")?].clone()) };
    // Templates.
    let (data, n) = get(section::TEMPLATES)?;
    if n > limits::TYPES {
        return Err(bad("encoding.bounds", format!("{n} templates")));
    }
    let mut ttr = Reader::new(data);
    let mut templates = Vec::with_capacity(n.min(data.len()));
    for _ in 0..n {
        let local_template = ttr.u64()?;
        if (local_template >> 32) as usize >= plugins.len() {
            return Err(bad(
                "encoding.bounds",
                "a template names a plugin the file lacks",
            ));
        }
        templates.push(TemplateEntry {
            local_template,
            qualified_name: str_at(&mut ttr)?,
        });
    }
    ttr.done("templates")?;
    // Mounts.
    let (data, n) = get(section::MOUNTS)?;
    let mut mr = Reader::new(data);
    let mut mounts = Vec::new();
    for _ in 0..n.min(limits::MOUNTS) {
        mounts.push(str_at(&mut mr)?);
    }
    mr.done("mounts")?;
    // Block directory and keys.
    let (data, n_blocks) = get(section::DIRECTORY)?;
    if n_blocks > limits::BLOCKS {
        return Err(bad("encoding.bounds", format!("{n_blocks} blocks")));
    }
    let mut dr = Reader::new(data);
    let mut directory = Vec::with_capacity(n_blocks.min(data.len()));
    for _ in 0..n_blocks {
        let t = dr.index(types.len(), "type")?;
        let offset = dr.u64()?;
        let len = dr.varuint()?;
        directory.push((t, offset, len));
    }
    dr.done("block directory")?;
    let (data, n) = get(section::KEYS)?;
    let mut kr = Reader::new(data);
    let mut keys: Vec<Option<String>> = vec![None; n_blocks];
    let mut last: Option<String> = None;
    for _ in 0..n.min(n_blocks) {
        let k = str_at(&mut kr)?;
        let i = kr.index(n_blocks, "block")?;
        if last.as_ref().is_some_and(|l| l.as_bytes() >= k.as_bytes()) || keys[i].is_some() {
            return Err(bad(
                "encoding.key-unique",
                format!("key `{k}` out of order or repeated"),
            ));
        }
        keys[i] = Some(k.clone());
        last = Some(k);
    }
    kr.done("keys")?;
    let key_of = |i: usize| keys[i].clone().unwrap_or_else(|| format!("b{i}"));
    let target = |r: &mut Reader| -> R<String> {
        let v = r.varuint()?;
        if v % 2 == 0 {
            let i = (v / 2) as usize;
            if i >= n_blocks {
                return Err(bad(
                    "encoding.bounds",
                    format!("link to block {i} of {n_blocks}"),
                ));
            }
            Ok(key_of(i))
        } else {
            let x = v / 2;
            let (m, k) = ((x >> 32) as usize, (x & 0xFFFF_FFFF) as usize);
            if m >= mounts.len() || k >= strings.len() {
                return Err(bad("encoding.bounds", "link to an unknown mount or string"));
            }
            Ok(match m {
                0 => strings[k].clone(),
                _ => format!("{}{QUALIFIER}{}", mounts[m], strings[k]),
            })
        }
    };
    let targets = |r: &mut Reader| -> R<Vec<String>> {
        let n = r.count(limits::TARGETS, "link targets")?;
        (0..n).map(|_| target(r)).collect()
    };
    // Blocks.
    let (data, _) = get(section::BLOCKS)?;
    let mut blocks = Vec::with_capacity(n_blocks.min(data.len()));
    let mut frozen = Vec::new();
    let mut frozen_set: HashSet<String> = HashSet::new();
    for (i, (t, offset, len)) in directory.iter().enumerate() {
        let start = usize::try_from(*offset).ok().filter(|s| *s <= data.len());
        let end = start
            .and_then(|s| s.checked_add(*len as usize))
            .filter(|e| *e <= data.len());
        let (Some(start), Some(end)) = (start, end) else {
            return Err(bad(
                "encoding.bounds",
                format!("block {i}'s record lies outside its section"),
            ));
        };
        let mut br = Reader::new(&data[start..end]);
        let d = &descriptors[*t];
        let template = match br.varuint()? {
            0 => None,
            k => Some(
                templates
                    .get(k as usize - 1)
                    .ok_or_else(|| bad("encoding.bounds", format!("block {i}'s template")))?
                    .qualified_name
                    .clone(),
            ),
        };
        let name = match br.varuint()? {
            0 => None,
            k if (k as usize) <= strings.len() => Some(strings[k as usize - 1].clone()),
            _ => return Err(bad("encoding.bounds", "display name string")),
        };
        let mut fields = Map::new();
        let mut links = BTreeMap::new();
        let n = br.count(limits::MEMBERS, "members")?;
        for _ in 0..n {
            let m = br.index(COMMON.len() + d.members.len(), "member")?;
            match m.checked_sub(COMMON.len()).map(|i| &d.members[i]) {
                None => {
                    links.insert(COMMON[m].to_owned(), targets(&mut br)?);
                }
                Some(member) if matches!(member.shape, MemberShape::Link { .. }) => {
                    links.insert(member.name.clone(), targets(&mut br)?);
                }
                Some(member) => {
                    fields.insert(member.name.clone(), untagged(&mut br, &strings, 0)?);
                }
            }
        }
        let n = br.count(limits::MEMBERS, "open fields")?;
        for _ in 0..n {
            let k = str_at(&mut br)?;
            fields.insert(k, untagged(&mut br, &strings, 0)?);
        }
        let n = br.count(limits::MEMBERS, "open links")?;
        for _ in 0..n {
            let k = str_at(&mut br)?;
            links.insert(k, targets(&mut br)?);
        }
        br.done("block record")?;
        blocks.push(Block {
            id: key_of(i),
            ty: types[*t].qualified_name.clone(),
            template,
            name,
            fields,
            links,
        });
    }
    let (data, _) = get(section::ROOTS)?;
    let mut rr = Reader::new(data);
    let roots = targets(&mut rr)?;
    rr.done("roots")?;
    // Compatibility with the installed plugins.
    let mut notes = Vec::new();
    let mut installed: Vec<Option<TypeEntry>> = vec![None; types.len()];
    if let Some(reg) = reg {
        let c = compare_types(reg, &types, &descriptors);
        notes = c.notes;
        installed = c.installed;
        for (ti, added) in &c.added {
            let added: Vec<&Member> = added.iter().collect();
            claims(
                &types[*ti].qualified_name,
                *ti,
                &added,
                &directory,
                &blocks,
                &mut notes,
            );
        }
        for (i, (t, _, _)) in directory.iter().enumerate() {
            let k = key_of(i);
            if c.incompatible.contains(t) && frozen_set.insert(k.clone()) {
                frozen.push(k);
            }
        }
    }
    Ok(Decoded {
        acf: ConceptFile {
            schema_version: ACF_SCHEMA_VERSION,
            roots,
            blocks,
        },
        plugins,
        types,
        templates,
        installed,
        encoder_revision,
        frozen,
        notes,
    })
}

fn read_tables(bytes: &[u8]) -> R<Tables<'_>> {
    if bytes.len() > limits::FILE_BYTES {
        return Err(bad("encoding.bounds", "file larger than the limit"));
    }
    let mut r = Reader::new(bytes);
    if r.take(4)? != MAGIC {
        return Err(bad(
            "encoding.version",
            "not a binary ACF (no `ACF\\0` magic)",
        ));
    }
    let version = r.u16()?;
    if version != FORMAT_VERSION {
        return Err(bad(
            "encoding.version",
            format!("format version {version} is not {FORMAT_VERSION}"),
        ));
    }
    let encoder_revision = r.u16()?;
    if r.u64()? != 0 {
        return Err(bad(
            "encoding.feature-unknown",
            "a required feature this reader does not know",
        ));
    }
    let count = r.u32()? as usize;
    let crc = r.u32()?;
    if crc32c(&bytes[..20]) != crc {
        return Err(bad("encoding.checksum", "header checksum"));
    }
    if count > limits::SECTIONS {
        return Err(bad("encoding.bounds", format!("{count} sections")));
    }
    let mut found: BTreeMap<u16, (&[u8], usize)> = BTreeMap::new();
    let mut spans: Vec<(u64, u64)> = Vec::new();
    for _ in 0..count {
        let kind = r.u16()?;
        let _ = r.u16()?;
        let (offset, len) = (r.u64()?, r.u64()?);
        let (n, crc) = (r.u32()? as usize, r.u32()?);
        let end = offset
            .checked_add(len)
            .filter(|e| *e <= bytes.len() as u64)
            .ok_or_else(|| {
                bad(
                    "encoding.bounds",
                    format!("section {kind} outside the file"),
                )
            })?;
        if spans.iter().any(|(a, b)| offset < *b && *a < end) {
            return Err(bad(
                "encoding.bounds",
                format!("section {kind} overlaps another"),
            ));
        }
        spans.push((offset, end));
        let data = &bytes[offset as usize..end as usize];
        if crc32c(data) != crc {
            return Err(bad("encoding.checksum", format!("section {kind} checksum")));
        }
        if kind < 0x8000 && !section::ALL.contains(&kind) {
            return Err(bad(
                "encoding.bounds",
                format!("unknown section kind {kind}"),
            ));
        }
        if found.insert(kind, (data, n)).is_some() {
            return Err(bad(
                "encoding.bounds",
                format!("section {kind} appears twice"),
            ));
        }
    }
    let get = |kind: u16| {
        found
            .get(&kind)
            .copied()
            .ok_or_else(|| bad("encoding.bounds", format!("section {kind} missing")))
    };
    // Strings.
    let (data, n) = get(section::STRINGS)?;
    if n > limits::STRINGS {
        return Err(bad("encoding.bounds", format!("{n} strings")));
    }
    let mut sr = Reader::new(data);
    let mut strings = Vec::with_capacity(n.min(data.len()));
    for _ in 0..n {
        strings.push(sr.inline_str()?);
    }
    sr.done("strings")?;
    let str_at =
        |r: &mut Reader| -> R<String> { Ok(strings[r.index(strings.len(), "string")?].clone()) };
    // Plugins.
    let (data, n) = get(section::PLUGINS)?;
    let mut pr = Reader::new(data);
    let mut plugins = Vec::new();
    for _ in 0..n.min(limits::TYPES) {
        let id = str_at(&mut pr)?;
        let version = str_at(&mut pr)?;
        let sha256 = pr.hash()?;
        let byte_length = pr.u64()?;
        plugins.push(PluginEntry {
            id,
            pack: PackIdentity {
                version,
                sha256,
                byte_length,
            },
        });
    }
    pr.done("plugins")?;
    // Types.
    let (data, n) = get(section::TYPES)?;
    if n > limits::TYPES {
        return Err(bad("encoding.bounds", format!("{n} types")));
    }
    let mut tr = Reader::new(data);
    let mut types = Vec::new();
    let mut descriptors = Vec::new();
    for _ in 0..n {
        let local_type = tr.u64()?;
        if (local_type >> 32) as usize >= plugins.len() {
            return Err(bad(
                "encoding.bounds",
                "a type names a plugin the file lacks",
            ));
        }
        let qualified_name = str_at(&mut tr)?;
        if tr.u16()? != DESCRIPTOR_ENCODING_VERSION {
            return Err(bad("encoding.version", "descriptor encoding version"));
        }
        let len = tr.count(limits::FILE_BYTES, "descriptor bytes")?;
        let mut cr = Reader::new(tr.take(len)?);
        let parsed = Descriptor::read_with(&mut cr, &mut |r| str_at(r))?;
        cr.done("descriptor")?;
        let descriptor = parsed.to_bytes();
        let descriptor_sha256 = tr.hash()?;
        if <[u8; 32]>::from(Sha256::digest(&descriptor)) != descriptor_sha256 {
            return Err(bad(
                "encoding.checksum",
                format!("descriptor of `{qualified_name}`"),
            ));
        }
        descriptors.push(parsed);
        types.push(TypeEntry {
            local_type,
            qualified_name,
            descriptor,
            descriptor_sha256,
        });
    }
    tr.done("types")?;
    Ok(Tables {
        encoder_revision,
        found,
        strings,
        plugins,
        types,
        descriptors,
    })
}

/// Pack provenance: a note for each plugin whose recorded pack differs from the installed one
/// (`encoding.pack-differs`); typed edits still proceed when the descriptors agree.
pub fn pack_notes(decoded: &Decoded, packs: &BTreeMap<String, PackIdentity>) -> Vec<Diagnostic> {
    decoded
        .plugins
        .iter()
        .filter_map(|p| {
            let installed = packs.get(&p.id)?;
            (installed != &p.pack).then(|| {
                diag(
                    "encoding.pack-differs",
                    &p.id,
                    format!(
                        "written with `{}` {} ({} bytes), installed {} ({} bytes)",
                        p.id,
                        p.pack.version,
                        p.pack.byte_length,
                        installed.version,
                        installed.byte_length
                    ),
                )
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::BlockPack;

    fn registry(extra: Option<&str>) -> Registry {
        let pack: BlockPack = serde_json::from_str(extra.unwrap_or(PACK)).unwrap();
        let (reg, d) = Registry::build([("arch".to_owned(), pack)]);
        assert!(d.is_empty(), "{d:?}");
        reg
    }

    const PACK: &str = r#"{"namespace":"a","types":[
        {"id":"sys","number":1,"title":"S","fields":[{"name":"kind","number":1,"type":"string"},{"name":"paths","number":2,"type":"stringList"}],
         "links":[{"label":"subs","number":3,"kind":"child","targets":["a.sys"],"role":"forward","delete":"back"},
                  {"label":"eps","number":4,"kind":"child","targets":["a.ep"],"role":"forward","delete":"owned"}]},
        {"id":"ep","number":2,"title":"E","fields":[{"name":"symbol","number":1,"type":"string"}]},
        {"id":"st","number":3,"title":"T","links":[
          {"label":"systems","number":1,"kind":"side","targets":["a.sys"],"role":"back","delete":"back","required":true,"crossing":"sides"},
          {"label":"endpoints","number":2,"kind":"reference","targets":["a.ep"],"role":"back","delete":"back","crossing":"via"}]}]}"#;

    fn doc() -> ConceptFile {
        serde_json::from_str(
            r#"{"schemaVersion":1,"roots":["top"],"blocks":[
            {"id":"top","type":"a.sys","name":"Top","fields":{"kind":"abstract","note":{"x":[1,2.5,-3,true,null,"s"]}},"links":{"subs":["s1","s2"]}},
            {"id":"s1","type":"a.sys","name":"One","fields":{"kind":"crate","paths":["a/**","b/**"]},"links":{"eps":["e1"]}},
            {"id":"e1","type":"a.ep","fields":{"symbol":"one::run","big":18446744073709551615}},
            {"id":"s2","type":"a.sys","links":{"subs":["missing"],"odd":["s1"]}},
            {"id":"x","type":"a.st","links":{"systems":["s2","other/sys.host"],"endpoints":["other/ep.y"]}},
            {"id":"w","type":"core.abstract","fields":{"anything":"goes"},"links":{"children":["top"]}}]}"#,
        )
        .unwrap()
    }

    #[test]
    fn an_acf_round_trips_exactly_and_re_encodes_to_the_same_bytes() {
        let reg = registry(None);
        let bytes = encode(&doc(), &reg, &BTreeMap::new(), None).unwrap();
        assert!(is_binary(&bytes));
        let d = decode(&bytes, Some(&reg)).unwrap();
        assert_eq!(d.acf, doc());
        assert!(d.frozen.is_empty() && d.notes.is_empty(), "{:?}", d.notes);
        // Fidelity: what was decoded encodes to the same bytes.
        assert_eq!(
            encode(&d.acf, &reg, &BTreeMap::new(), Some(&d)).unwrap(),
            bytes
        );
        assert_eq!(read_acf(&bytes).unwrap(), doc());
        // JSON is not an ACF: it comes in through `parse_json`.
        let json = serde_json::to_vec(&doc()).unwrap();
        assert!(read_acf(&json).is_err());
        assert_eq!(parse_json(&json).unwrap(), doc());
        // The type is the owner's u64: plugin index (core is 0, `arch` 1) << 32 | number.
        let sys = d
            .types
            .iter()
            .find(|t| t.qualified_name == "a.sys")
            .unwrap();
        assert_eq!(sys.local_type, (1 << 32) | 1);
    }

    #[test]
    fn a_file_decodes_without_its_plugin_and_its_blocks_come_back_frozen_and_unchanged() {
        let bytes = encode(&doc(), &registry(None), &BTreeMap::new(), None).unwrap();
        // Only the built-in types are installed: the plugin's blocks still read, frozen.
        let core = Registry::with_core();
        let d = decode(&bytes, Some(&core)).unwrap();
        assert_eq!(d.acf, doc());
        assert_eq!(d.frozen.len(), 5);
        assert!(!d.frozen.iter().any(|k| k == "w"));
        assert!(d.notes.iter().any(|n| n.rule == "encoding.type-missing"));
        // Written back as they were, even with nothing installed to interpret them.
        assert_eq!(
            encode(&d.acf, &core, &BTreeMap::new(), Some(&d)).unwrap(),
            bytes
        );
        // A changed installed type (a member retyped) freezes its blocks too.
        let changed = registry(Some(&PACK.replace(
            r#""name":"kind","number":1,"type":"string""#,
            r#""name":"kind","number":1,"type":"int""#,
        )));
        let d = decode(&bytes, Some(&changed)).unwrap();
        assert!(d.notes.iter().any(|n| n.rule == "encoding.type-changed"));
        assert!(d.frozen.iter().any(|k| k == "top") && !d.frozen.iter().any(|k| k == "e1"));
    }

    #[test]
    fn corrupt_or_foreign_input_is_refused_before_anything_is_trusted() {
        let bytes = encode(&doc(), &registry(None), &BTreeMap::new(), None).unwrap();
        let rule = |b: &[u8]| decode(b, None).unwrap_err()[0].rule;
        assert_eq!(rule(b"{\"schemaVersion\":1}"), "encoding.version");
        let mut v = bytes.clone();
        v[4] = 2;
        assert_eq!(rule(&v), "encoding.version");
        let mut f = bytes.clone();
        f[8] = 1;
        assert_eq!(rule(&f), "encoding.feature-unknown");
        let mut c = bytes.clone();
        let last = c.len() - 1;
        c[last] ^= 0xFF;
        assert_eq!(rule(&c), "encoding.checksum");
        assert_eq!(rule(&bytes[..bytes.len() - 3]), "encoding.bounds");
        for cut in [0, 3, 10, 23, 60] {
            assert!(decode(&bytes[..cut], None).is_err());
        }
        let mut r = Reader::new(&[0x80, 0x00]);
        assert_eq!(r.varuint().unwrap_err().rule, "encoding.varint-invalid");
        let mut r = Reader::new(&[0xFF; 11]);
        assert_eq!(r.varuint().unwrap_err().rule, "encoding.varint-invalid");
    }

    #[test]
    fn encoding_refuses_what_it_cannot_record() {
        let reg = registry(None);
        let mut dup = doc();
        dup.blocks.push(dup.blocks[0].clone());
        assert_eq!(
            encode(&dup, &reg, &BTreeMap::new(), None).unwrap_err()[0].rule,
            "block.unique-id"
        );
        let mut unknown = doc();
        unknown.blocks[0].ty = "nope.thing".into();
        assert_eq!(
            encode(&unknown, &reg, &BTreeMap::new(), None).unwrap_err()[0].rule,
            "encoding.type-unknown"
        );
        let unnumbered = Registry::build([(
            "p".to_owned(),
            serde_json::from_str::<BlockPack>(
                r#"{"namespace":"u","types":[{"id":"t","title":"T"}]}"#,
            )
            .unwrap(),
        )])
        .0;
        let one: ConceptFile =
            serde_json::from_str(r#"{"schemaVersion":1,"blocks":[{"id":"a","type":"u.t"}]}"#)
                .unwrap();
        assert_eq!(
            encode(&one, &unnumbered, &BTreeMap::new(), None).unwrap_err()[0].rule,
            "encoding.type-unnumbered"
        );
    }

    #[test]
    fn the_pack_identity_is_recorded_and_differences_are_noted() {
        let reg = registry(None);
        let mut packs = BTreeMap::new();
        packs.insert("arch".to_owned(), pack_identity("0.1.0", PACK.as_bytes()));
        let bytes = encode(&doc(), &reg, &packs, None).unwrap();
        let d = decode(&bytes, Some(&reg)).unwrap();
        assert_eq!(d.plugins[1].pack, packs["arch"]);
        assert!(pack_notes(&d, &packs).is_empty());
        packs.insert("arch".to_owned(), pack_identity("0.2.0", b"other"));
        assert_eq!(pack_notes(&d, &packs)[0].rule, "encoding.pack-differs");
    }
}

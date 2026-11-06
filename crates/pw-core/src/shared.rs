//! A document's shared memory (design `shared-document-memory.md`): what a plugin reads in the
//! host's memory, with no call per field and no copy. Every definition here is `#[repr(C)]`, and
//! enums never sit in this memory: a tag is a plain integer, converted with a check where it's
//! read, so a value a binary doesn't know can't be undefined behaviour.
//!
//! This is the one module of `pw_core` with `unsafe` (AGENTS.md rule 8), and it does three things:
//! a [`PwSlice`] borrows what its owner holds, a [`StringEntry`] owns its text, and a
//! [`PwDocument`] calls back for what stays a host lookup. Everything built on them is safe Rust,
//! so an index that's wrong panics on a bounds check and misreads nothing.
//!
//! Nothing outside this crate can make a [`PwDocument`]: the host hands out a reference, and only
//! [`crate::document::Document`] fills one in.

use std::ffi::c_void;
use std::marker::PhantomData;
use std::ops::Deref;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, Ordering};

use crate::document::Lookup;
use crate::strings::FixedStringPtr;

/// A block of a document: its stable index.
pub type BlockIx = u32;

/// What a [`Target`] or a key lookup holds for no block.
pub const NO_BLOCK: BlockIx = u32::MAX;
/// What a [`PwTable`] holds for no installed type.
pub const NO_TYPE: u32 = u32::MAX;

/// How many chunks a pool can hold.
pub const CHUNKS: usize = 15;

/// A pointer and a length into memory the document owns. Empty is a null pointer and 0.
#[repr(C)]
pub struct PwSlice<T> {
    ptr: *const T,
    len: usize,
    of: PhantomData<T>,
}

impl<T> PwSlice<T> {
    /// A slice of `s`. Whoever keeps this keeps `s` alive and unchanged: only
    /// [`crate::document::Document`] does, and its arrays don't change once it's published.
    pub(crate) fn of(s: &[T]) -> Self {
        let ptr = if s.is_empty() {
            std::ptr::null()
        } else {
            s.as_ptr()
        };
        PwSlice {
            ptr,
            len: s.len(),
            of: PhantomData,
        }
    }
}

impl<T> Deref for PwSlice<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        if self.len == 0 {
            return &[];
        }
        // SAFETY: `of` took this from a live slice, and the owner keeps it for as long as the
        // reference to this struct can last.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for PwSlice<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (**self).fmt(f)
    }
}

// SAFETY: what it points at is immutable, so it's as shareable as a `&[T]`.
unsafe impl<T: Sync> Send for PwSlice<T> {}
unsafe impl<T: Sync> Sync for PwSlice<T> {}

/// A run of an arena, as it sits in a row.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub at: u32,
    pub len: u32,
}

/// A link target: its key, always, and the block of this document holding it, or [`NO_BLOCK`] for
/// a mounted block `q/key` or a dangling key of an invalid document.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub key: FixedStringPtr,
    pub block: BlockIx,
}

/// A value outside a row (Plugins Plus's `AuxValue`), as Rust reads it.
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

/// A value outside a row, as it sits in memory (16 bytes): every wire value tag.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PwValue {
    tag: u32,
    small: u32,
    wide: u64,
}

impl PwValue {
    pub(crate) fn of(t: Tagged) -> PwValue {
        let (tag, small, wide) = match t {
            Tagged::Null => (0, 0, 0),
            Tagged::Bool(b) => (1, b as u32, 0),
            Tagged::Int(i) => (2, 0, i as u64),
            Tagged::UInt(u) => (3, 0, u),
            Tagged::Float(bits) => (4, 0, bits),
            Tagged::Str(p) => (5, p.raw(), 0),
            Tagged::Array(s) => (6, s.at, s.len as u64),
            Tagged::Object(s) => (7, s.at, s.len as u64),
        };
        PwValue { tag, small, wide }
    }

    /// The value. A tag this build doesn't know is a binary the load check should have refused,
    /// so it stops here.
    pub fn read(self) -> Tagged {
        let span = || Span {
            at: self.small,
            len: self.wide as u32,
        };
        match self.tag {
            0 => Tagged::Null,
            1 => Tagged::Bool(self.small != 0),
            2 => Tagged::Int(self.wide as i64),
            3 => Tagged::UInt(self.wide),
            4 => Tagged::Float(self.wide),
            5 => Tagged::Str(FixedStringPtr::from_raw(self.small).expect("a string's handle")),
            6 => Tagged::Array(span()),
            7 => Tagged::Object(span()),
            t => panic!("value tag {t} is not one this build knows"),
        }
    }
}

/// Where a block is.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockAt {
    pub table: u32,
    pub row: u32,
}

/// A key and its value: an object's entry, or a spilled field.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PwEntry {
    pub key: FixedStringPtr,
    pub value: PwValue,
}

/// A spilled link.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PwSpillLink {
    pub label: FixedStringPtr,
    pub targets: Span,
}

/// What a block's row couldn't hold: runs of the document's two spill arenas.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PwSpill {
    pub fields: Span,
    pub links: Span,
}

/// One pool entry. Written once, under the pool's lock, and read with no lock: `text` is stored
/// last, so a reader that sees it sees the rest.
#[repr(C)]
#[derive(Debug)]
pub struct StringEntry {
    text: AtomicPtr<u8>,
    hash: AtomicU64,
    len: AtomicU32,
}

impl Default for StringEntry {
    fn default() -> Self {
        StringEntry {
            text: AtomicPtr::new(std::ptr::null_mut()),
            hash: AtomicU64::new(0),
            len: AtomicU32::new(0),
        }
    }
}

impl StringEntry {
    /// Take `text`. An entry is written once.
    pub(crate) fn set(&self, text: Box<str>, hash: u64) {
        assert!(self.text.load(Ordering::Acquire).is_null(), "written once");
        self.hash.store(hash, Ordering::Relaxed);
        self.len.store(text.len() as u32, Ordering::Relaxed);
        self.text
            .store(Box::into_raw(text) as *mut u8, Ordering::Release);
    }

    /// The text. Panics on an entry not written yet.
    pub fn text(&self) -> &str {
        let ptr = self.text.load(Ordering::Acquire);
        assert!(!ptr.is_null(), "a handle of this pool");
        let len = self.len.load(Ordering::Relaxed) as usize;
        // SAFETY: `set` stored a live `Box<str>` of `len` bytes, and only `drop` frees it, so it
        // outlives any borrow of this entry.
        unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(ptr, len)) }
    }

    pub fn hash(&self) -> u64 {
        assert!(
            !self.text.load(Ordering::Acquire).is_null(),
            "a handle of this pool"
        );
        self.hash.load(Ordering::Relaxed)
    }
}

impl Drop for StringEntry {
    fn drop(&mut self) {
        let ptr = *self.text.get_mut();
        if !ptr.is_null() {
            let bytes = std::ptr::slice_from_raw_parts_mut(ptr, *self.len.get_mut() as usize);
            // SAFETY: `set` made this from a `Box<str>`, and this is the only place that frees it.
            drop(unsafe { Box::from_raw(bytes as *mut str) });
        }
    }
}

/// A snapshot's strings: an immutable directory of the pool's chunks and how many strings it
/// covers. The pool may grow; a handle past `limit` isn't this snapshot's.
#[repr(C)]
pub struct PwStrings {
    pub(crate) chunks: [*const StringEntry; CHUNKS],
    pub(crate) limit: u32,
    pub(crate) owner: *const c_void,
    pub(crate) find: unsafe extern "C" fn(*const c_void, *const u8, usize) -> u32,
}

// SAFETY: chunks never move or go away while the pool lives, the document holding this holds the
// pool, and entries are read through atomics.
unsafe impl Send for PwStrings {}
unsafe impl Sync for PwStrings {}

impl PwStrings {
    fn entry(&self, p: FixedStringPtr) -> &StringEntry {
        assert!(p.raw() <= self.limit, "a handle of this snapshot");
        let (chunk, at) = crate::strings::place(p.raw() as usize - 1);
        // SAFETY: a handle within `limit` was interned before the directory was taken, so its
        // chunk is in the directory and `at` is inside it.
        unsafe { &*self.chunks[chunk].add(at) }
    }

    /// The text of a handle of this snapshot.
    pub fn get(&self, p: FixedStringPtr) -> &str {
        self.entry(p).text()
    }

    /// The hash computed when it was interned.
    pub fn hash_of(&self, p: FixedStringPtr) -> u64 {
        self.entry(p).hash()
    }

    /// The handle of `s`, if the pool holds it: a host lookup, since the hash index stays private.
    pub fn find(&self, s: &str) -> Option<FixedStringPtr> {
        // SAFETY: `owner` is the `Lookup` this was built with, which lives as long as the document.
        FixedStringPtr::from_raw(unsafe { (self.find)(self.owner, s.as_ptr(), s.len()) })
    }

    pub(crate) fn empty() -> PwStrings {
        PwStrings {
            chunks: [std::ptr::null(); CHUNKS],
            limit: 0,
            owner: std::ptr::null(),
            find: find_text,
        }
    }
}

/// [`PwStrings::find`]'s host side.
unsafe extern "C" fn find_text(owner: *const c_void, text: *const u8, len: usize) -> u32 {
    // SAFETY: the caller passes the `Lookup` it was built with, and the bytes of a `&str`.
    let (lookup, text) = unsafe {
        (
            &*(owner as *const Lookup),
            std::str::from_utf8_unchecked(std::slice::from_raw_parts(text, len)),
        )
    };
    lookup.strings.find(text).map_or(0, FixedStringPtr::raw)
}

/// [`PwDocument::find`]'s host side: the key table stays private too.
unsafe extern "C" fn find_key(owner: *const c_void, key: u32) -> u32 {
    // SAFETY: the caller passes the `Lookup` it was built with.
    let lookup = unsafe { &*(owner as *const Lookup) };
    (FixedStringPtr::from_raw(key).and_then(|k| lookup.keys.get(k))).unwrap_or(NO_BLOCK)
}

/// A template's labels for one table: a list lined up with the layout's names, 0 meaning the real
/// name.
#[repr(C)]
#[derive(Debug)]
pub struct PwLabels {
    pub template: u32,
    pub table: u32,
    pub list: PwSlice<u32>,
}

/// A layout's rows, and what the rows are.
#[repr(C)]
#[derive(Debug)]
pub struct PwTable {
    pub layout: crate::layout::PwLayout,
    pub rows: PwSlice<u8>,
    /// The installed type's index, or [`NO_TYPE`] for a locked type or one no registry holds. Good
    /// for this process, and never stored.
    pub type_ix: u32,
    /// The type's qualified name.
    pub name: FixedStringPtr,
    /// The type's plugin, empty for an unregistered type, and its permanent number.
    pub plugin: FixedStringPtr,
    pub number: u32,
    /// The name readers see and look a block's type up by. A locked type's is a name no registry
    /// holds, so nothing installed can apply to it, and it makes the file read-only (ADR 0034).
    pub shown: FixedStringPtr,
}

impl PwTable {
    pub(crate) fn row(&self, row: u32) -> &[u8] {
        let (stride, at) = (self.layout.stride as usize, row as usize);
        &self.rows[at * stride..(at + 1) * stride]
    }
}

/// An immutable snapshot of a document: one header, and everything hanging off it as a pointer and
/// a length. This is the view: `&PwDocument` reads the same memory in the host and in a plugin.
#[repr(C)]
pub struct PwDocument {
    /// This snapshot's number, process-wide and never reused, so equal numbers mean the same input.
    pub generation: u64,
    pub schema_version: u32,
    pub(crate) tables: PwSlice<PwTable>,
    pub(crate) blocks: PwSlice<BlockAt>,
    pub(crate) roots: PwSlice<Target>,
    pub(crate) targets: PwSlice<Target>,
    pub(crate) lists: PwSlice<FixedStringPtr>,
    pub(crate) values: PwSlice<PwValue>,
    pub(crate) entries: PwSlice<PwEntry>,
    pub(crate) spills: PwSlice<PwSpill>,
    pub(crate) spill_fields: PwSlice<PwEntry>,
    pub(crate) spill_links: PwSlice<PwSpillLink>,
    /// Qualified template names: a row's template number, less 1, indexes this.
    pub(crate) templates: PwSlice<FixedStringPtr>,
    pub(crate) labels: PwSlice<PwLabels>,
    pub strings: PwStrings,
    find_key: unsafe extern "C" fn(*const c_void, u32) -> u32,
}

impl PwDocument {
    pub(crate) fn empty(generation: u64, schema_version: u32) -> PwDocument {
        PwDocument {
            generation,
            schema_version,
            tables: PwSlice::of(&[]),
            blocks: PwSlice::of(&[]),
            roots: PwSlice::of(&[]),
            targets: PwSlice::of(&[]),
            lists: PwSlice::of(&[]),
            values: PwSlice::of(&[]),
            entries: PwSlice::of(&[]),
            spills: PwSlice::of(&[]),
            spill_fields: PwSlice::of(&[]),
            spill_links: PwSlice::of(&[]),
            templates: PwSlice::of(&[]),
            labels: PwSlice::of(&[]),
            strings: PwStrings::empty(),
            find_key,
        }
    }

    /// The block with this key: one handle lookup, in the host.
    pub fn find(&self, key: &str) -> Option<BlockIx> {
        let key = self.strings.find(key)?;
        // SAFETY: `owner` is the `Lookup` this was built with, which lives as long as the document.
        let b = unsafe { (self.find_key)(self.strings.owner, key.raw()) };
        (b != NO_BLOCK).then_some(b)
    }
}

impl std::fmt::Debug for PwDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PwDocument")
            .field("generation", &self.generation)
            .field("blocks", &self.blocks.len())
            .finish()
    }
}

/// A number for everything a binary has to agree on about this memory: sizes, offsets, tags,
/// sentinels and the text of the definitions, so a swap that keeps every size still moves it. A
/// plugin compares it at load, so a change nobody bumped `ABI_VERSION` for is a refused load, and
/// not memory read wrongly.
pub const LAYOUT: u64 = {
    use std::mem::{offset_of as at, size_of as size};

    use crate::layout::{MemberSlot, PwLayout, SlotKind};
    use crate::view::{KEY_AT, NAME_AT, SPILL_AT, TEMPLATE_AT};

    let parts: [usize; 57] = [
        size::<PwSlice<u8>>(),
        size::<Span>(),
        size::<Target>(),
        size::<PwValue>(),
        at!(PwValue, small),
        at!(PwValue, wide),
        size::<BlockAt>(),
        size::<PwEntry>(),
        at!(PwEntry, value),
        size::<PwSpillLink>(),
        size::<PwSpill>(),
        size::<StringEntry>(),
        at!(StringEntry, hash),
        at!(StringEntry, len),
        size::<MemberSlot>(),
        at!(MemberSlot, raw_kind),
        at!(MemberSlot, offset),
        at!(MemberSlot, present),
        size::<PwLayout>(),
        at!(PwLayout, present_offset),
        size::<PwLabels>(),
        size::<PwTable>(),
        at!(PwTable, rows),
        at!(PwTable, type_ix),
        at!(PwTable, number),
        at!(PwTable, shown),
        size::<PwStrings>(),
        at!(PwStrings, limit),
        at!(PwStrings, find),
        size::<PwDocument>(),
        at!(PwDocument, tables),
        at!(PwDocument, blocks),
        at!(PwDocument, roots),
        at!(PwDocument, targets),
        at!(PwDocument, lists),
        at!(PwDocument, values),
        at!(PwDocument, entries),
        at!(PwDocument, spills),
        at!(PwDocument, spill_fields),
        at!(PwDocument, spill_links),
        at!(PwDocument, templates),
        at!(PwDocument, labels),
        at!(PwDocument, strings),
        at!(PwDocument, find_key),
        KEY_AT as usize,
        NAME_AT as usize,
        TEMPLATE_AT as usize,
        SPILL_AT as usize,
        NO_BLOCK as usize,
        NO_TYPE as usize,
        CHUNKS,
        crate::strings::FIRST_CHUNK,
        SlotKind::Links as usize,
        SlotKind::Json as usize,
        VALUE_TAGS,
        crate::layout::HEADER_BYTES as usize,
        crate::layout::ROW_ALIGN as usize,
    ];
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut i = 0;
    while i < parts.len() {
        hash = (hash ^ parts[i] as u64).wrapping_mul(0x0000_0100_0000_01b3);
        i += 1;
    }
    // Line endings differ between checkouts of the same text.
    let sources = [
        include_str!("shared.rs"),
        include_str!("layout.rs"),
        include_str!("../../pw-plugin-abi/src/lib.rs"),
    ];
    let mut s = 0;
    while s < sources.len() {
        let text = sources[s].as_bytes();
        let mut i = 0;
        while i < text.len() {
            if text[i] != b'\r' {
                hash = (hash ^ text[i] as u64).wrapping_mul(0x0000_0100_0000_01b3);
            }
            i += 1;
        }
        s += 1;
    }
    hash
};

/// Where a binary's snapshots get their numbers: this process's host, once a library is loaded.
static GENERATIONS: std::sync::OnceLock<extern "C" fn() -> u64> = std::sync::OnceLock::new();

/// The host's counter: one for the process, handed to each library, since a static here is one per
/// binary.
pub extern "C" fn host_generation() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Take numbers from the host's counter.
pub fn use_generations(next: extern "C" fn() -> u64) {
    let _ = GENERATIONS.set(next);
}

/// The next snapshot's number: one counter for the process, never reused.
pub(crate) fn next_generation() -> u64 {
    GENERATIONS
        .get()
        .map_or_else(|| host_generation(), |next| next())
}

/// How many value tags there are.
const VALUE_TAGS: usize = 8;

const _: () = {
    use std::mem::{offset_of, size_of};

    use crate::layout::{MemberSlot, PwLayout};

    assert!(size_of::<usize>() == 8);
    assert!(size_of::<PwSlice<u8>>() == 16);
    assert!(size_of::<FixedStringPtr>() == 4);
    assert!(size_of::<Span>() == 8);
    assert!(size_of::<Target>() == 8);
    assert!(size_of::<PwValue>() == 16);
    assert!(size_of::<BlockAt>() == 8);
    assert!(size_of::<PwEntry>() == 24 && offset_of!(PwEntry, value) == 8);
    assert!(size_of::<PwSpillLink>() == 12);
    assert!(size_of::<PwSpill>() == 16);
    assert!(size_of::<StringEntry>() == 24);
    assert!(size_of::<MemberSlot>() == 24);
    assert!(size_of::<PwLabels>() == 24);
    assert!(size_of::<PwLayout>() == 72);
    assert!(size_of::<PwTable>() == 112);
};

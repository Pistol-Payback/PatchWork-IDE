//! Interned strings: a session's `FixedStringPool` (Plugins Plus's `FixedString.hpp`). A session
//! interns every string once, so keys, names and field values are handles and equality is a handle
//! compare. Case-sensitive, unlike `FixedString`, and the empty string is a string.
//!
//! A handle is an index, not a pointer: it stays valid in every generation and candidate of the
//! session, whose pool is append-only and shared by all of them. Handles are comparable inside one
//! pool only. Across sessions compare the text, as `FixedStringTemp` does between pools.

use std::num::NonZeroU32;
use std::sync::{Mutex, OnceLock};

use crate::encoding::limits;
use crate::shared::{PwStrings, StringEntry, CHUNKS};

/// A string of one pool. 4 bytes, and `Option<FixedStringPtr>` is too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(transparent)]
pub struct FixedStringPtr(NonZeroU32);

impl FixedStringPtr {
    /// The handle as it sits in a row.
    pub fn raw(self) -> u32 {
        self.0.get()
    }

    /// A handle read back from a row; 0 is none.
    pub fn from_raw(raw: u32) -> Option<FixedStringPtr> {
        NonZeroU32::new(raw).map(FixedStringPtr)
    }

    fn index(self) -> usize {
        self.0.get() as usize - 1
    }
}

/// FNV-1a, as `FixedString` hashes, without its case folding.
pub fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

pub(crate) const FIRST_CHUNK: usize = 1 << 10;

type Chunk = Box<[StringEntry]>;

/// An append-only pool. Reading a string takes no lock, so a run's readers never wait on an
/// intern; interning takes one, so two writers can't give one string two handles.
#[derive(Debug)]
pub struct FixedStringPool {
    chunks: [OnceLock<Chunk>; CHUNKS],
    index: Mutex<Index>,
}

#[derive(Debug, Default)]
struct Index {
    len: usize,
    by_hash: std::collections::HashMap<u64, Vec<FixedStringPtr>>,
}

/// Where entry `i` lives: chunk `c` holds `FIRST_CHUNK << c` entries.
pub(crate) fn place(i: usize) -> (usize, usize) {
    let n = i / FIRST_CHUNK + 1;
    let chunk = n.ilog2() as usize;
    (chunk, i - (((1 << chunk) - 1) * FIRST_CHUNK))
}

impl Default for FixedStringPool {
    fn default() -> Self {
        FixedStringPool {
            chunks: std::array::from_fn(|_| OnceLock::new()),
            index: Mutex::new(Index::default()),
        }
    }
}

impl FixedStringPool {
    pub fn new() -> Self {
        Self::default()
    }

    fn entry(&self, p: FixedStringPtr) -> &StringEntry {
        let (chunk, at) = place(p.index());
        let chunk = self.chunks[chunk].get();
        &chunk.expect("a handle of this pool")[at]
    }

    /// The text of a handle of this pool.
    pub fn get(&self, p: FixedStringPtr) -> &str {
        self.entry(p).text()
    }

    /// The hash computed when it was interned.
    pub fn hash_of(&self, p: FixedStringPtr) -> u64 {
        self.entry(p).hash()
    }

    pub fn len(&self) -> usize {
        self.index.lock().map(|i| i.len).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The handle of `s`, if it was interned: a lookup never grows the pool.
    pub fn find(&self, s: &str) -> Option<FixedStringPtr> {
        let index = self.index.lock().ok()?;
        self.found(&index, s, hash(s))
    }

    fn found(&self, index: &Index, s: &str, h: u64) -> Option<FixedStringPtr> {
        let same = |p: &&FixedStringPtr| self.get(**p) == s;
        index.by_hash.get(&h)?.iter().find(same).copied()
    }

    /// The handle of `s`, interning it once. Refused past `limits::STRINGS` or
    /// `limits::STRING_BYTES` (`encoding.bounds`).
    pub fn intern(&self, s: &str) -> Result<FixedStringPtr, String> {
        if s.len() > limits::STRING_BYTES {
            return Err(format!("encoding.bounds: a string of {} bytes", s.len()));
        }
        let h = hash(s);
        let mut index = self
            .index
            .lock()
            .map_err(|_| "the string pool is poisoned")?;
        if let Some(p) = self.found(&index, s, h) {
            return Ok(p);
        }
        if index.len >= limits::STRINGS {
            return Err(format!("encoding.bounds: {} strings", index.len));
        }
        let (chunk, at) = place(index.len);
        let slots = self.chunks[chunk].get_or_init(|| {
            (0..FIRST_CHUNK << chunk)
                .map(|_| StringEntry::default())
                .collect::<Vec<_>>()
                .into_boxed_slice()
        });
        slots[at].set(s.into(), h);
        index.len += 1;
        let p = FixedStringPtr(NonZeroU32::new(index.len as u32).expect("past the first entry"));
        index.by_hash.entry(h).or_default().push(p);
        Ok(p)
    }
}

impl FixedStringPool {
    /// Point `out` at this pool as it stands: an immutable directory for one snapshot.
    pub(crate) fn directory(&self, out: &mut PwStrings) {
        // The limit first: every handle within it has a chunk by then, whatever an intern on
        // another thread adds after.
        out.limit = self.len() as u32;
        for (at, chunk) in self.chunks.iter().enumerate() {
            out.chunks[at] = chunk.get().map_or(std::ptr::null(), |c| c.as_ptr());
        }
    }
}

/// A small map from handles of one pool (`FixedStringIDMap`, non-owning): one per layout or per
/// document, never one per block. Open addressing on the handle itself, so a lookup hashes no text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FixedStringIdMap<V> {
    slots: Vec<Option<(FixedStringPtr, V)>>,
    len: usize,
}

impl<V: Copy> FixedStringIdMap<V> {
    pub fn new() -> Self {
        FixedStringIdMap {
            slots: Vec::new(),
            len: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn home(&self, k: FixedStringPtr) -> usize {
        (k.raw().wrapping_mul(0x9E37_79B1) as usize) & (self.slots.len() - 1)
    }

    pub fn get(&self, k: FixedStringPtr) -> Option<V> {
        if self.slots.is_empty() {
            return None;
        }
        let mut at = self.home(k);
        while let Some((key, v)) = self.slots[at] {
            if key == k {
                return Some(v);
            }
            at = (at + 1) & (self.slots.len() - 1);
        }
        None
    }

    /// Set `k`; returns what it held.
    pub fn insert(&mut self, k: FixedStringPtr, v: V) -> Option<V> {
        if (self.len + 1) * 4 > self.slots.len() * 3 {
            let cap = (self.slots.len() * 2).max(8);
            let old = std::mem::replace(&mut self.slots, vec![None; cap]);
            self.len = 0;
            for (key, value) in old.into_iter().flatten() {
                self.insert(key, value);
            }
        }
        let mut at = self.home(k);
        while let Some((key, v0)) = self.slots[at] {
            if key == k {
                self.slots[at] = Some((k, v));
                return Some(v0);
            }
            at = (at + 1) & (self.slots.len() - 1);
        }
        self.slots[at] = Some((k, v));
        self.len += 1;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_string_is_interned_once_and_equality_is_a_handle_compare() {
        let pool = FixedStringPool::new();
        let (a, b) = (pool.intern("sys.a").unwrap(), pool.intern("sys.b").unwrap());
        assert_eq!(pool.intern("sys.a").unwrap(), a);
        assert_ne!(a, b);
        assert_eq!((pool.get(a), pool.len()), ("sys.a", 2));
        assert_eq!(pool.hash_of(a), hash("sys.a"));
    }

    #[test]
    fn strings_are_case_sensitive_and_the_empty_string_is_one() {
        let pool = FixedStringPool::new();
        assert_ne!(pool.intern("Sys").unwrap(), pool.intern("sys").unwrap());
        assert_eq!(pool.get(pool.intern("").unwrap()), "");
        assert!(pool.find("SYS").is_none());
        assert_eq!(pool.len(), 3, "a find grows nothing");
    }

    #[test]
    fn handles_stay_good_across_chunks_and_threads() {
        let pool = FixedStringPool::new();
        let first = pool.intern("first").unwrap();
        std::thread::scope(|s| {
            for t in 0..4 {
                let pool = &pool;
                s.spawn(move || {
                    for i in 0..FIRST_CHUNK * 3 {
                        let text = format!("s{}", i + t % 2);
                        assert_eq!(pool.get(pool.intern(&text).unwrap()), text);
                    }
                });
            }
        });
        assert_eq!(pool.get(first), "first");
        assert_eq!(pool.len(), FIRST_CHUNK * 3 + 2, "two threads, one handle");
    }

    #[test]
    fn a_handle_fits_a_row_and_none_is_zero() {
        assert_eq!(std::mem::size_of::<Option<FixedStringPtr>>(), 4);
        assert_eq!(FixedStringPtr::from_raw(0), None);
    }

    #[test]
    fn an_oversized_string_is_refused() {
        let pool = FixedStringPool::new();
        let long = "x".repeat(limits::STRING_BYTES + 1);
        assert!(pool.intern(&long).unwrap_err().contains("encoding.bounds"));
    }

    #[test]
    fn the_id_map_finds_by_handle_and_grows() {
        let pool = FixedStringPool::new();
        let keys: Vec<_> = (0..100)
            .map(|i| pool.intern(&format!("k{i}")).unwrap())
            .collect();
        let mut map = FixedStringIdMap::new();
        for (i, k) in keys.iter().enumerate() {
            assert_eq!(map.insert(*k, i as u32), None);
        }
        assert_eq!(map.insert(keys[3], 300), Some(3));
        assert_eq!(
            (map.get(keys[3]), map.get(keys[99]), map.len()),
            (Some(300), Some(99), 100)
        );
        assert_eq!(FixedStringIdMap::<u32>::new().get(keys[0]), None);
    }
}

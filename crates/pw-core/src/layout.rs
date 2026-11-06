//! Block layouts: a block in memory is a real struct, and every member has a byte offset.
//!
//! A type's [`BlockLayout`] is computed by the host from its effective descriptor, so it exists
//! for a plugin's type at run time and for a frozen block whose plugin is gone. Plugins never pass
//! a layout: packs are data.
//!
//! Types are flat (ADR 0031): every struct starts with the common members, at one offset on every
//! type, then the type's own by member number. Any other offset belongs to its layout alone.
//!
//! ```text
//!  0  key: FixedStringPtr            8  template: u32
//!  4  name: Option<FixedStringPtr>  12  spill: u32
//! 16  the common members, then the type's own by number, naturally aligned
//!  …  present bits, one per member
//! ```
//!
//! Lean: `proofs/PatchWorkProofs/Layout.lean`.

use crate::encoding::{Descriptor, MemberShape};
use crate::shared::PwSlice;
use crate::strings::{FixedStringPool, FixedStringPtr};

/// The bytes before the first member.
pub const HEADER_BYTES: u32 = 16;
/// The common members, in identity and wire order: the format's, in every layout (ADR 0031).
pub const COMMON: [&str; 4] = ["children", "references", "notes", "tags"];
/// The type number common members are identified under, as `(core, 0, n)`.
pub const COMMON_TYPE: u32 = 0;
/// What a row is rounded up to.
pub const ROW_ALIGN: u32 = 8;

/// How a member is stored. A value that doesn't fit its slot goes to the block's spill.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SlotKind {
    /// A `FixedStringPtr` (4 bytes).
    Str = 0,
    /// An `i64`.
    Int = 1,
    /// Exact `f64` bits.
    Float = 2,
    /// One byte, 0 or 1.
    Bool = 3,
    /// A `Span` of string handles (`u32` start, `u32` count).
    StrList = 4,
    /// An index into the document's value arena.
    Json = 5,
    /// A `Span` of link targets.
    Links = 6,
}

impl TryFrom<u8> for SlotKind {
    type Error = u8;

    fn try_from(raw: u8) -> Result<SlotKind, u8> {
        Ok(match raw {
            0 => SlotKind::Str,
            1 => SlotKind::Int,
            2 => SlotKind::Float,
            3 => SlotKind::Bool,
            4 => SlotKind::StrList,
            5 => SlotKind::Json,
            6 => SlotKind::Links,
            _ => return Err(raw),
        })
    }
}

impl SlotKind {
    pub const fn size(self) -> u32 {
        match self {
            SlotKind::Bool => 1,
            SlotKind::Str | SlotKind::Json => 4,
            SlotKind::Int | SlotKind::Float | SlotKind::StrList | SlotKind::Links => 8,
        }
    }

    pub const fn align(self) -> u32 {
        match self {
            SlotKind::Bool => 1,
            SlotKind::Str | SlotKind::Json | SlotKind::StrList | SlotKind::Links => 4,
            SlotKind::Int | SlotKind::Float => 8,
        }
    }

    fn of(shape: &MemberShape) -> SlotKind {
        match shape {
            MemberShape::Link { .. } => SlotKind::Links,
            MemberShape::Field { value_kind, .. } => match value_kind {
                0 => SlotKind::Str,
                1 => SlotKind::Int,
                2 => SlotKind::Float,
                3 => SlotKind::Bool,
                4 => SlotKind::StrList,
                _ => SlotKind::Json,
            },
        }
    }
}

/// One member's place in the struct. It holds no strings: its name is in [`BlockLayout::names`].
/// Shared memory, so `kind` is the raw [`SlotKind`]: read it with [`MemberSlot::kind`].
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberSlot {
    /// The member's permanent identity: what an external resolves it by, never its name.
    pub declaring_plugin: FixedStringPtr,
    pub declaring_type: u32,
    pub number: u32,
    pub raw_kind: u8,
    pub offset: u32,
    /// Which bit of the present bits says this member is set, and where it is in `slots`.
    pub present: u32,
}

impl MemberSlot {
    /// How this member is stored. A kind this build doesn't know is a binary the load check should
    /// have refused, so it stops here.
    pub fn kind(&self) -> SlotKind {
        SlotKind::try_from(self.raw_kind).expect("a slot kind this build knows")
    }
}

/// A [`BlockLayout`] in shared memory, for as long as its owner lives.
#[repr(C)]
#[derive(Debug)]
pub struct PwLayout {
    /// The descriptor's SHA-256: what says a file's type still matches, and nothing finds by.
    pub hash: [u8; 32],
    slots: PwSlice<MemberSlot>,
    names: PwSlice<FixedStringPtr>,
    pub present_offset: u32,
    pub stride: u32,
}

fn slot_named<'a>(
    names: &'a [FixedStringPtr],
    slots: &'a [MemberSlot],
    name: FixedStringPtr,
    accepts: impl Fn(&MemberSlot) -> bool,
) -> Option<&'a MemberSlot> {
    (names.iter().zip(slots))
        .find(|(n, s)| **n == name && accepts(s))
        .map(|(_, s)| s)
}

impl PwLayout {
    /// In memory order, which is wire index order.
    pub fn slots(&self) -> &[MemberSlot] {
        &self.slots
    }

    /// `names()[i]` is the name of `slots()[i]`.
    pub fn names(&self) -> &[FixedStringPtr] {
        &self.names
    }

    /// The slot named `name` that `accepts`: a handle compare, so an unknown name can't cost text.
    pub fn slot_named(
        &self,
        name: FixedStringPtr,
        accepts: impl Fn(&MemberSlot) -> bool,
    ) -> Option<&MemberSlot> {
        slot_named(&self.names, &self.slots, name, accepts)
    }

    /// The name of `s`, one of this layout's slots.
    pub fn name_of(&self, s: &MemberSlot) -> FixedStringPtr {
        self.names[s.present as usize]
    }

    #[cfg(test)]
    pub(crate) fn slot(&self, pool: &FixedStringPool, name: &str) -> Option<&MemberSlot> {
        self.slot_named(pool.find(name)?, |_| true)
    }
}

/// A type's struct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockLayout {
    /// The descriptor's SHA-256: what an external checks an offset it holds against.
    pub hash: [u8; 32],
    /// In memory order, which is wire index order.
    pub slots: Vec<MemberSlot>,
    /// `names[i]` is the name of `slots[i]`. Names are an edge case for what displays or resolves
    /// them, so they stay out of the slots. Handles of the file session's pool.
    pub names: Box<[FixedStringPtr]>,
    pub present_offset: u32,
    pub stride: u32,
}

fn align_to(at: u32, align: u32) -> u32 {
    at.div_ceil(align) * align
}

/// Lay out `kinds` in order from `start`: their offsets, and the end.
pub fn place(start: u32, kinds: &[SlotKind]) -> (Vec<u32>, u32) {
    let mut at = start;
    let mut offsets = Vec::with_capacity(kinds.len());
    for k in kinds {
        at = align_to(at, k.align());
        offsets.push(at);
        at += k.size();
    }
    (offsets, at)
}

impl BlockLayout {
    /// The struct of `d`, whose descriptor hash is `hash`: each type of the lineage in turn, root
    /// first, each type's members in member-number order.
    pub fn of(
        d: &Descriptor,
        hash: [u8; 32],
        plugin: &str,
        ty: u32,
        pool: &FixedStringPool,
    ) -> Result<BlockLayout, String> {
        let common = COMMON.len();
        let kinds: Vec<SlotKind> = std::iter::repeat_n(SlotKind::Links, common)
            .chain(d.members.iter().map(|m| SlotKind::of(&m.shape)))
            .collect();
        let (offsets, end) = place(HEADER_BYTES, &kinds);
        let core = pool.intern(crate::registry::CORE_NAMESPACE)?;
        let own = pool.intern(plugin)?;
        let slot = |at: usize, declaring_plugin, declaring_type, number| MemberSlot {
            declaring_plugin,
            declaring_type,
            number,
            raw_kind: kinds[at] as u8,
            offset: offsets[at],
            present: at as u32,
        };
        let slots: Vec<MemberSlot> = (0..common)
            .map(|i| slot(i, core, COMMON_TYPE, i as u32 + 1))
            .chain((d.members.iter().enumerate()).map(|(i, m)| slot(common + i, own, ty, m.number)))
            .collect();
        let names = COMMON
            .iter()
            .copied()
            .chain(d.members.iter().map(|m| m.name.as_str()))
            .map(|n| pool.intern(n))
            .collect::<Result<Box<[_]>, _>>()?;
        Ok(BlockLayout {
            hash,
            present_offset: end,
            stride: align_to(end + (slots.len() as u32).div_ceil(8), ROW_ALIGN),
            slots,
            names,
        })
    }

    /// The slot named `name` that `accepts`: a handle compare, so an unknown name can't cost text.
    pub fn slot_named(
        &self,
        name: FixedStringPtr,
        accepts: impl Fn(&MemberSlot) -> bool,
    ) -> Option<&MemberSlot> {
        slot_named(&self.names, &self.slots, name, accepts)
    }

    /// The slot named `name`, for a caller holding only text. `find`, never `intern`: a name the
    /// pool doesn't know is on no block.
    pub fn slot(&self, pool: &FixedStringPool, name: &str) -> Option<&MemberSlot> {
        self.slot_named(pool.find(name)?, |_| true)
    }

    /// The name of `s`, one of this layout's slots.
    pub fn name_of(&self, s: &MemberSlot) -> FixedStringPtr {
        self.names[s.present as usize]
    }

    /// The header for this layout, which the caller keeps from outliving it.
    pub(crate) fn view(&self) -> PwLayout {
        PwLayout {
            hash: self.hash,
            slots: PwSlice::of(&self.slots),
            names: PwSlice::of(&self.names),
            present_offset: self.present_offset,
            stride: self.stride,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::Member;

    fn field(number: u32, name: &str, value_kind: u8) -> Member {
        Member {
            number,
            name: name.to_owned(),
            shape: MemberShape::Field {
                value_kind,
                required: false,
            },
        }
    }

    fn descriptor(members: Vec<Member>) -> Descriptor {
        Descriptor {
            members,
            ..Descriptor::empty()
        }
    }

    #[test]
    fn common_members_sit_at_one_offset_on_every_type() {
        let pool = FixedStringPool::new();
        let one = descriptor(vec![field(1, "a", 3)]);
        let (a, b) = (
            BlockLayout::of(&one, [0; 32], "p", 1, &pool).unwrap(),
            BlockLayout::of(&Descriptor::empty(), [1; 32], "", 0, &pool).unwrap(),
        );
        let core = pool.find("core").unwrap();
        for (i, name) in COMMON.iter().enumerate() {
            let (x, y) = (a.slot(&pool, name).unwrap(), b.slot(&pool, name).unwrap());
            assert_eq!((x.offset, x.number), (y.offset, y.number));
            assert_eq!(x.number, i as u32 + 1);
            assert_eq!((x.declaring_plugin, x.declaring_type), (core, 0));
        }
        let own = a.slot(&pool, "a").unwrap();
        assert_eq!(pool.get(own.declaring_plugin), "p");
        assert_eq!(own.declaring_type, 1);
    }

    #[test]
    fn names_line_up_with_slots_and_a_lookup_never_grows_the_pool() {
        let pool = FixedStringPool::new();
        let d = descriptor(vec![field(1, "a", 3), field(2, "b", 1)]);
        let l = BlockLayout::of(&d, [0; 32], "p", 1, &pool).unwrap();
        assert_eq!(l.names.len(), l.slots.len());
        let text: Vec<&str> = l.names.iter().map(|n| pool.get(*n)).collect();
        assert_eq!(text, ["children", "references", "notes", "tags", "a", "b"]);
        let s = l.slot(&pool, "b").unwrap();
        assert_eq!(pool.get(l.name_of(s)), "b");
        let before = pool.len();
        assert!(l.slot(&pool, "nothing-has-this-name").is_none());
        assert_eq!(pool.len(), before);
    }

    #[test]
    fn slots_are_aligned_and_never_overlap() {
        let d = descriptor(vec![
            field(1, "flag", 3),
            field(2, "n", 1),
            field(3, "s", 0),
            field(4, "list", 4),
            field(5, "other", 3),
            field(6, "x", 2),
        ]);
        let pool = FixedStringPool::new();
        let l = BlockLayout::of(&d, [0; 32], "p", 1, &pool).unwrap();
        let mut end = HEADER_BYTES;
        for s in &l.slots {
            assert_eq!(s.offset % s.kind().align(), 0, "{}", s.number);
            assert!(s.offset >= end, "{}", s.number);
            end = s.offset + s.kind().size();
        }
        assert!(end <= l.present_offset && l.stride.is_multiple_of(ROW_ALIGN));
        assert_eq!(l.slots.len(), COMMON.len() + d.members.len());
    }
}

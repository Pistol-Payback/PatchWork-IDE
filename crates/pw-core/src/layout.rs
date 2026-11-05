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

/// The bytes before the first member.
pub const HEADER_BYTES: u32 = 16;
/// The common members, in identity and wire order: the format's, in every layout (ADR 0031).
pub const COMMON: [&str; 4] = ["children", "references", "notes", "tags"];
/// The type number common members are identified under, as `(core, 0, n)`.
pub const COMMON_TYPE: u32 = 0;
/// What a row is rounded up to.
pub const ROW_ALIGN: u32 = 8;

/// How a member is stored. A value that doesn't fit its slot goes to the block's spill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SlotKind {
    /// A `FixedStringPtr` (4 bytes).
    Str,
    /// An `i64`.
    Int,
    /// Exact `f64` bits.
    Float,
    /// One byte, 0 or 1.
    Bool,
    /// A `Span` of string handles (`u32` start, `u32` count).
    StrList,
    /// An index into the document's value arena.
    Json,
    /// A `Span` of link targets.
    Links,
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

/// One member's place in the struct. `member` is its position in the descriptor (the wire index).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberSlot {
    pub member: u32,
    pub name: String,
    /// The member's permanent identity: what an external resolves it by, never its name.
    pub declaring_plugin: String,
    pub declaring_type: u32,
    pub number: u32,
    pub kind: SlotKind,
    pub offset: u32,
    /// Which bit of the present bits says this member is set.
    pub present: u32,
}

/// A type's struct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockLayout {
    /// The descriptor's SHA-256: what an external checks an offset it holds against.
    pub hash: [u8; 32],
    /// In memory order.
    pub slots: Vec<MemberSlot>,
    /// By wire index: where `slots` holds that member.
    pub by_member: Vec<u32>,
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
    pub fn of(d: &Descriptor, hash: [u8; 32], plugin: &str, ty: u32) -> BlockLayout {
        let common = COMMON.len();
        let kinds: Vec<SlotKind> = std::iter::repeat_n(SlotKind::Links, common)
            .chain(d.members.iter().map(|m| SlotKind::of(&m.shape)))
            .collect();
        let (offsets, end) = place(HEADER_BYTES, &kinds);
        let slot = |at: usize, name: &str, plugin: &str, ty: u32, number: u32| MemberSlot {
            member: at as u32,
            name: name.to_owned(),
            declaring_plugin: plugin.to_owned(),
            declaring_type: ty,
            number,
            kind: kinds[at],
            offset: offsets[at],
            present: at as u32,
        };
        let core = crate::registry::CORE_NAMESPACE;
        let slots: Vec<MemberSlot> = (COMMON.iter().enumerate())
            .map(|(i, name)| slot(i, name, core, COMMON_TYPE, i as u32 + 1))
            .chain(
                d.members
                    .iter()
                    .enumerate()
                    .map(|(i, m)| slot(common + i, &m.name, plugin, ty, m.number)),
            )
            .collect();
        BlockLayout {
            hash,
            by_member: (0..slots.len() as u32).collect(),
            present_offset: end,
            stride: align_to(end + (slots.len() as u32).div_ceil(8), ROW_ALIGN),
            slots,
        }
    }

    /// A member's slot by name, for a caller that holds only a name: display and dynamic access.
    pub fn slot(&self, name: &str) -> Option<&MemberSlot> {
        self.slots.iter().find(|s| s.name == name)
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
        let one = descriptor(vec![field(1, "a", 3)]);
        let (a, b) = (
            BlockLayout::of(&one, [0; 32], "p", 1),
            BlockLayout::of(&Descriptor::empty(), [1; 32], "", 0),
        );
        for (i, name) in COMMON.iter().enumerate() {
            let (x, y) = (a.slot(name).unwrap(), b.slot(name).unwrap());
            assert_eq!((x.offset, x.number), (y.offset, y.number));
            assert_eq!(x.number, i as u32 + 1);
            assert_eq!((x.declaring_plugin.as_str(), x.declaring_type), ("core", 0));
        }
        let own = a.slot("a").unwrap();
        assert_eq!(
            (own.declaring_plugin.as_str(), own.declaring_type),
            ("p", 1)
        );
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
        let l = BlockLayout::of(&d, [0; 32], "p", 1);
        let mut end = HEADER_BYTES;
        for s in &l.slots {
            assert_eq!(s.offset % s.kind.align(), 0, "{}", s.name);
            assert!(s.offset >= end, "{}", s.name);
            end = s.offset + s.kind.size();
        }
        assert!(end <= l.present_offset && l.stride.is_multiple_of(ROW_ALIGN));
        assert_eq!(l.by_member.len(), COMMON.len() + d.members.len());
    }
}

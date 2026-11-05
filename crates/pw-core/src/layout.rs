//! Block layouts: a block in memory is a real struct, and every member has a byte offset.
//!
//! A type's [`BlockLayout`] is computed by the host from its effective descriptor, so it exists
//! for a plugin's type at run time and for a frozen block whose plugin is gone. Plugins never pass
//! a layout: packs are data, and a subtype's members must sit after its parent's.
//!
//! The struct of a type is its parent's struct followed by its own members, as in C, so **a
//! member's offset is the same on every subtype of the type that declares it**. Wire order is not
//! memory order: a descriptor sorts members by declaring plugin, which would not keep that.
//!
//! ```text
//!  0  key: FixedStringPtr            8  template: u32
//!  4  name: Option<FixedStringPtr>  12  spill: u32
//! 16  core.abstract's members, then each subtype's in lineage order, naturally aligned
//!  …  present bits, one per member
//! ```
//!
//! Lean: `proofs/PatchWorkProofs/Layout.lean`.

use crate::encoding::{Descriptor, Member, MemberShape};

/// The bytes before the first member.
pub const HEADER_BYTES: u32 = 16;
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
    pub fn of(d: &Descriptor, hash: [u8; 32]) -> BlockLayout {
        let rank = |m: &Member| {
            d.lineage
                .iter()
                .position(|(p, t)| *p == m.declaring_plugin && *t == m.declaring_type)
                .unwrap_or(d.lineage.len())
        };
        let mut order: Vec<u32> = (0..d.members.len() as u32).collect();
        order.sort_by_key(|i| {
            let m = &d.members[*i as usize];
            (rank(m), m.number)
        });
        let kinds: Vec<SlotKind> = order
            .iter()
            .map(|i| SlotKind::of(&d.members[*i as usize].shape))
            .collect();
        let (offsets, end) = place(HEADER_BYTES, &kinds);
        let mut by_member = vec![0; d.members.len()];
        let slots = order
            .iter()
            .enumerate()
            .map(|(at, i)| {
                by_member[*i as usize] = at as u32;
                let m = &d.members[*i as usize];
                MemberSlot {
                    member: *i,
                    name: m.name.clone(),
                    declaring_plugin: m.declaring_plugin.clone(),
                    declaring_type: m.declaring_type,
                    number: m.number,
                    kind: kinds[at],
                    offset: offsets[at],
                    present: at as u32,
                }
            })
            .collect();
        BlockLayout {
            hash,
            slots,
            by_member,
            present_offset: end,
            stride: align_to(end + (d.members.len() as u32).div_ceil(8), ROW_ALIGN),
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

    fn field(plugin: &str, ty: u32, number: u32, name: &str, value_kind: u8) -> Member {
        Member {
            declaring_plugin: plugin.into(),
            declaring_type: ty,
            number,
            name: name.into(),
            shape: MemberShape::Field {
                value_kind,
                required: false,
            },
        }
    }

    fn descriptor(lineage: &[(&str, u32)], mut members: Vec<Member>) -> Descriptor {
        members.sort_by(|a, b| {
            (&a.declaring_plugin, a.declaring_type, a.number).cmp(&(
                &b.declaring_plugin,
                b.declaring_type,
                b.number,
            ))
        });
        Descriptor {
            ancestors: vec![],
            lineage: lineage.iter().map(|(p, t)| ((*p).into(), *t)).collect(),
            members,
            open_fields: false,
            distinct: vec![],
            predicate: false,
            key: vec![],
        }
    }

    #[test]
    fn a_group_is_a_struct_with_a_name_and_an_int() {
        let d = descriptor(&[("core", 1)], vec![field("core", 1, 1, "renderType", 1)]);
        let l = BlockLayout::of(&d, [0; 32]);
        let render = l.slot("renderType").unwrap();
        assert_eq!((render.kind, render.offset), (SlotKind::Int, 16));
        assert_eq!((l.present_offset, l.stride), (24, 32));
    }

    #[test]
    fn a_members_offset_holds_on_every_subtype_whichever_plugin_sorts_first() {
        let base = descriptor(
            &[("zeta", 1)],
            vec![field("zeta", 1, 1, "a", 0), field("zeta", 1, 2, "b", 1)],
        );
        // `alpha` sorts before `zeta` on the wire, and its member comes after theirs in memory.
        let sub = descriptor(
            &[("zeta", 1), ("alpha", 7)],
            vec![
                field("zeta", 1, 1, "a", 0),
                field("zeta", 1, 2, "b", 1),
                field("alpha", 7, 1, "c", 3),
            ],
        );
        assert_eq!(sub.members[0].name, "c", "first on the wire");
        let (b, s) = (
            BlockLayout::of(&base, [0; 32]),
            BlockLayout::of(&sub, [1; 32]),
        );
        for name in ["a", "b"] {
            assert_eq!(b.slot(name).unwrap().offset, s.slot(name).unwrap().offset);
        }
        assert_eq!(s.slot("c").unwrap().offset, b.present_offset);
    }

    #[test]
    fn slots_are_aligned_and_never_overlap() {
        let d = descriptor(
            &[("p", 1)],
            vec![
                field("p", 1, 1, "flag", 3),
                field("p", 1, 2, "n", 1),
                field("p", 1, 3, "s", 0),
                field("p", 1, 4, "list", 4),
                field("p", 1, 5, "other", 3),
                field("p", 1, 6, "x", 2),
            ],
        );
        let l = BlockLayout::of(&d, [0; 32]);
        let mut end = HEADER_BYTES;
        for s in &l.slots {
            assert_eq!(s.offset % s.kind.align(), 0, "{}", s.name);
            assert!(s.offset >= end, "{}", s.name);
            end = s.offset + s.kind.size();
        }
        assert!(end <= l.present_offset && l.stride.is_multiple_of(ROW_ALIGN));
        assert_eq!(l.by_member.len(), d.members.len());
    }
}

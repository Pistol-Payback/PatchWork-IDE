//! Isolation (ADR 0005, `docs/design/isolated-verification.md`): an **island** is a selection
//! closed under containment; every **crossing** is classified against it as inbound (an entry
//! point), outbound (a dependency), internal or external. A crossing is one direction of a
//! block whose type declares `sides` and `via` links (ADR 0013: a Stitch's two Systems and the
//! Endpoints it references): the items owned by one side (its provider) that the other side
//! (its consumer) uses.
//!
//! Lean model: `proofs/PatchWorkProofs/Isolation.lean` (`classify`, `inIsland`, partition and
//! duality theorems). Nothing here knows a concept type by name: endpoints and containment are
//! block-pack data.

pub mod code;
pub mod session;

use std::collections::{BTreeSet, HashMap, VecDeque};

use pw_core::acf::ConceptFile;
use pw_core::document::PwDocument;
use pw_core::registry::{Registry, Role};
use pw_core::view::BlockRef;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How a multi-selection becomes islands (ADR 0005 decision 2: `together` by default).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// One island: the union of the selection. Crossings between selected blocks stay live.
    #[default]
    Together,
    /// One island per selected block.
    Separately,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "together" => Some(Mode::Together),
            "separately" => Some(Mode::Separately),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    Inbound,
    Outbound,
    Internal,
    External,
}

/// Lean `Isolation.classify`.
pub fn classify(provider_in: bool, consumer_in: bool) -> Side {
    match (provider_in, consumer_in) {
        (true, false) => Side::Inbound,
        (false, true) => Side::Outbound,
        (true, true) => Side::Internal,
        (false, false) => Side::External,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Crossing {
    /// The crossing block (a Stitch).
    pub block: String,
    pub provider: String,
    pub consumer: String,
    /// The items this direction goes through (the Stitch's Endpoints owned by the provider).
    pub via: Vec<String>,
    pub side: Side,
}

impl Crossing {
    /// The key a policy on this direction is stored under ([`direction_key`]).
    pub fn key(&self) -> String {
        direction_key(&self.block, &self.consumer)
    }
}

/// The key of one direction of a crossing: `<stitch>@<calling System>`. Policies, blocked
/// sets and runs use it; a per-item override is keyed by [`item_key`].
pub fn direction_key(block: &str, consumer: &str) -> String {
    format!("{block}@{consumer}")
}

/// The key of one item (Endpoint) within a direction: `<stitch>@<calling System>#<endpoint>`.
pub fn item_key(block: &str, consumer: &str, item: &str) -> String {
    format!("{block}@{consumer}#{item}")
}

/// One direction of a crossing: `(block, provider, consumer, via items)`.
pub type Direction = (String, String, String, Vec<String>);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct IslandPlan {
    /// The selected blocks this island was closed from.
    pub roots: Vec<String>,
    /// Every block in the island (roots and their forward-link descendants), sorted.
    pub members: Vec<String>,
    /// Entry points: provider inside, consumer outside.
    pub inbound: Vec<Crossing>,
    /// Dependencies: consumer inside, provider outside. Policies apply here first (V2).
    pub outbound: Vec<Crossing>,
    pub internal: Vec<Crossing>,
    /// Crossings with neither end in the island (not listed).
    pub external: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub mode: Mode,
    /// The captured selection, in the order given (`isolate.selection-captured`).
    pub selection: Vec<String>,
    /// Selected ids that cannot root an island: unknown, or neither the end of a crossing type
    /// nor a group of such ends.
    pub ignored: Vec<String>,
    pub islands: Vec<IslandPlan>,
}

/// The island of `roots`: closed under **ownership** (ADR 0014; Lean `Isolation.inIsland`
/// over `parent`), bounded by the number of blocks. From each member it takes
/// - the blocks it owns (`acf::owners`: owner slots, owned links such as `endpoints`);
/// - the blocks it links to forwards that nobody owns and that are not crossing ends
///   themselves (its Stitches, its `members`): a System nobody owns, placed under another, is an
///   orphan (`island.owner-missing`), and placement alone never brings it in;
/// - and, for a group (not a crossing end, ADR 0011), everything it includes: a group owns
///   nothing, so what it places is what it stands for.
///
/// A System placing a System it does not own does not bring it in: placement is for people. Over
/// Systems this is exactly Lean's `Isolation.inIsland` (ownership only; an orphan enters only if
/// selected: `orphan_not_in_island`).
pub fn island(acf: &PwDocument, reg: &Registry, roots: &[&str]) -> BTreeSet<String> {
    let by_id: HashMap<&str, BlockRef<'_>> = acf.blocks().map(|b| (b.id, b)).collect();
    let owners = pw_core::acf::owners(reg, acf);
    let mut owned: HashMap<&str, Vec<&str>> = HashMap::new();
    for (x, o) in &owners {
        owned.entry(*o).or_default().push(*x);
    }
    let mut members = BTreeSet::new();
    let mut queue: VecDeque<&str> = roots
        .iter()
        .copied()
        .filter(|r| by_id.contains_key(r))
        .collect();
    while let Some(id) = queue.pop_front() {
        if members.len() > acf.len() || !members.insert(id.to_owned()) {
            continue;
        }
        let b = by_id[id];
        queue.extend(owned.get(id).into_iter().flatten().copied());
        let group = !reg.is_crossing_side(b.ty);
        for (label, targets) in &b.links {
            if reg
                .link(b.ty, label)
                .is_some_and(|l| l.role == Role::Forward)
            {
                queue.extend(
                    targets
                        .iter()
                        .filter(|t| by_id.contains_key(t))
                        .filter(|t| {
                            group || (!owners.contains_key(t) && !reg.is_crossing_side(by_id[t].ty))
                        }),
                );
            }
        }
    }
    members
}

/// The two sides of crossing block `b`, if it names exactly two (`block.crossing-two-sides`).
pub fn sides(reg: &Registry, b: BlockRef<'_>) -> Option<[String; 2]> {
    let (s, _) = reg.crossing(b.ty)?;
    let ends: Vec<&str> = b.links.get(&s.label)?.iter().collect();
    match ends[..] {
        [x, y] if x != y => Some([x.to_owned(), y.to_owned()]),
        _ => None,
    }
}

/// Which of `sides` owns `item` (`block.crossing-via-owned`; ownership as
/// [`pw_core::acf::owners`] reads it).
pub fn owning_side<'a>(
    acf: &PwDocument,
    reg: &Registry,
    sides: &'a [String; 2],
    item: &str,
) -> Option<&'a String> {
    let owner = pw_core::acf::ownerships(reg, acf)
        .into_iter()
        .find(|(owned, _)| *owned == item)
        .map(|(_, by)| by)?;
    sides.iter().find(|s| s.as_str() == owner)
}

/// Every direction of every crossing: per crossing block, one direction for each side that
/// owns items it references, from the other side to it. A crossing with no items yet has no
/// direction (nothing to call).
pub fn crossings(acf: &PwDocument, reg: &Registry) -> Vec<Direction> {
    let mut out = Vec::new();
    let owner = pw_core::acf::owners(reg, acf);
    for b in acf.blocks() {
        let (Some((_, via)), Some(sides)) = (reg.crossing(b.ty), sides(reg, b)) else {
            continue;
        };
        for (i, provider) in sides.iter().enumerate() {
            let items: Vec<String> = b
                .links
                .get(&via.label)
                .into_iter()
                .flatten()
                .filter(|item| owner.get(item) == Some(&provider.as_str()))
                .map(str::to_owned)
                .collect();
            if !items.is_empty() {
                out.push((
                    b.id.to_owned(),
                    provider.clone(),
                    sides[1 - i].clone(),
                    items,
                ));
            }
        }
    }
    out
}

fn island_plan(acf: &PwDocument, reg: &Registry, roots: &[&str], all: &[Direction]) -> IslandPlan {
    let members = island(acf, reg, roots);
    let (mut inbound, mut outbound, mut internal, mut external) = (vec![], vec![], vec![], 0);
    for (block, provider, consumer, via) in all {
        let side = classify(members.contains(provider), members.contains(consumer));
        let c = Crossing {
            block: block.clone(),
            provider: provider.clone(),
            consumer: consumer.clone(),
            via: via.clone(),
            side,
        };
        match side {
            Side::Inbound => inbound.push(c),
            Side::Outbound => outbound.push(c),
            Side::Internal => internal.push(c),
            Side::External => external += 1,
        }
    }
    IslandPlan {
        roots: roots.iter().map(|r| (*r).to_owned()).collect(),
        members: members.into_iter().collect(),
        inbound,
        outbound,
        internal,
        external,
    }
}

/// Plan the islands for a selection. Only blocks that can be the end of a crossing type (e.g.
/// Systems) root islands; anything else selected is reported in `ignored`.
/// A **group** (ADR 0011): a block that is not itself a crossing end (it owns no code and no
/// Stitch names it) but contains crossing ends through forward links — e.g. a container of
/// Systems owned elsewhere. Its code, crossings and evidence are those of what it contains.
pub fn is_group(acf: &PwDocument, reg: &Registry, id: &str) -> bool {
    let Some(b) = acf.blocks().find(|b| b.id == id) else {
        return false;
    };
    !reg.is_crossing_side(b.ty)
        && island(acf, reg, &[id]).iter().any(|m| {
            m != id
                && acf
                    .blocks()
                    .any(|x| x.id == m && reg.is_crossing_side(x.ty))
        })
}

/// Whether `id` can root an island: a crossing end (a System) or a group of them.
pub fn can_root(acf: &PwDocument, reg: &Registry, id: &str) -> bool {
    acf.blocks()
        .any(|b| b.id == id && reg.is_crossing_side(b.ty))
        || is_group(acf, reg, id)
}

/// An ACF cut down to an island (ADR 0026), with what crosses its edge kept as stubs.
#[derive(Debug, Clone, PartialEq)]
pub struct Cut {
    pub file: ConceptFile,
    /// Blocks standing for something past the edge: they claim no code, and never land.
    pub stubs: Vec<String>,
    /// What the kept blocks open (`root:path#anchor` or `path#anchor`), without a stub's.
    pub documents: Vec<String>,
}

/// `acf` cut to the island of `systems`: its members, every crossing touching them, and for one
/// leaving the island the far side and the items it goes through. A far side is a stub: it's
/// there to show a caller exists, so it claims no code and links only to what's kept. An owner
/// past the edge stays as a stub too, so nothing kept is an orphan.
pub fn cut(acf: &PwDocument, reg: &Registry, systems: &[String]) -> Cut {
    let roots: Vec<&str> = systems.iter().map(String::as_str).collect();
    let plan = island_plan(acf, reg, &roots, &crossings(acf, reg));
    let members: BTreeSet<&str> = plan.members.iter().map(String::as_str).collect();
    let mut kept = members.clone();
    let mut crossing = BTreeSet::new();
    for c in plan
        .internal
        .iter()
        .chain(&plan.inbound)
        .chain(&plan.outbound)
    {
        crossing.insert(c.block.as_str());
        kept.extend([c.block.as_str(), c.provider.as_str(), c.consumer.as_str()]);
        kept.extend(c.via.iter().map(String::as_str));
    }
    // Upward: an owner, and whatever places a block, so everything kept keeps its place.
    let owners = pw_core::acf::owners(reg, acf);
    let mut placed_by: HashMap<&str, Vec<&str>> = HashMap::new();
    for b in acf.blocks() {
        for (label, targets) in &b.links {
            if reg
                .link(b.ty, label)
                .is_some_and(|l| l.role == Role::Forward)
            {
                for t in targets {
                    placed_by.entry(t).or_default().push(b.id);
                }
            }
        }
    }
    let mut upward: Vec<&str> = kept.iter().copied().collect();
    while let Some(id) = upward.pop() {
        let above = placed_by.get(id).into_iter().flatten().copied();
        for up in above.chain(owners.get(id).copied()) {
            if kept.insert(up) {
                upward.push(up);
            }
        }
    }

    let mut stubs = Vec::new();
    let mut documents = BTreeSet::new();
    let mut blocks = Vec::new();
    for r in acf.blocks().filter(|b| kept.contains(b.id)) {
        let mut b = r.to_block();
        if reg.is_crossing_side(r.ty) && !members.contains(r.id) {
            stubs.push(r.id.to_owned());
            if let Some(code) = reg.field_for(r.ty, pw_core::registry::FieldRole::Code) {
                b.fields.remove(code);
            }
        } else if !crossing.contains(r.id) {
            for f in reg
                .fields(r.ty)
                .iter()
                .filter(|f| f.present == Some(pw_core::registry::FieldPresent::Doc))
            {
                documents.extend(
                    r.fields
                        .get(&f.name)
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                );
            }
        }
        for targets in b.links.values_mut() {
            targets.retain(|t| kept.contains(t.as_str()));
        }
        b.links.retain(|_, targets| !targets.is_empty());
        blocks.push(b);
    }
    Cut {
        file: ConceptFile {
            schema_version: acf.schema_version,
            roots: acf
                .roots()
                .into_iter()
                .filter(|r| kept.contains(r))
                .map(str::to_owned)
                .collect(),
            blocks,
        },
        stubs,
        documents: documents.into_iter().collect(),
    }
}

pub fn plan(acf: &PwDocument, reg: &Registry, selection: &[String], mode: Mode) -> Plan {
    let by_id: HashMap<&str, BlockRef<'_>> = acf.blocks().map(|b| (b.id, b)).collect();
    let mut roots = Vec::new();
    let mut ignored = Vec::new();
    for id in selection {
        match by_id.get(id.as_str()) {
            Some(_) if can_root(acf, reg, id) => {
                if !roots.contains(&id.as_str()) {
                    roots.push(id.as_str());
                }
            }
            _ => ignored.push(id.clone()),
        }
    }
    let all = crossings(acf, reg);
    let islands = if roots.is_empty() {
        vec![]
    } else {
        match mode {
            Mode::Together => vec![island_plan(acf, reg, &roots, &all)],
            Mode::Separately => roots
                .iter()
                .map(|r| island_plan(acf, reg, &[r], &all))
                .collect(),
        }
    };
    Plan {
        mode,
        selection: selection.to_vec(),
        ignored,
        islands,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_cut_keeps_its_island_and_stubs_what_crosses_the_edge() {
        let (acf, reg) = fixture("architecture/workspace.acf");
        let c = cut(&acf.document(&reg).unwrap(), &reg, &["sys.core".to_owned()]);
        let ids: BTreeSet<&str> = c.file.blocks.iter().map(|b| b.id.as_str()).collect();
        assert!(ids.contains("sys.core"));
        assert!(c.file.blocks.len() < acf.blocks.len());
        // Nothing kept points at something that isn't.
        for b in &c.file.blocks {
            assert!(b.links.values().flatten().all(|t| ids.contains(t.as_str())));
        }
        // A caller past the edge is there, says it's a stub, and claims no code.
        assert!(c.stubs.contains(&"sys.cli".to_owned()), "{:?}", c.stubs);
        for id in &c.stubs {
            let file = c.file.document(&reg).unwrap();
            let b = file.get(id).unwrap();
            assert!(reg
                .role_strings(b, pw_core::registry::FieldRole::Code)
                .is_empty());
        }
        // The island's own keeps its claims, and what it opens comes along.
        let file = c.file.document(&reg).unwrap();
        let core = file.get("sys.core").unwrap();
        assert!(!reg
            .role_strings(core, pw_core::registry::FieldRole::Code)
            .is_empty());
        assert!(
            c.documents.iter().any(|d| d.contains("block-model")),
            "{:?}",
            c.documents
        );
        // Everything owned or placed still has its place.
        for (owned, owner) in pw_core::acf::ownerships(&reg, &file) {
            assert!(ids.contains(owned) && ids.contains(owner));
        }
    }

    fn fixture(file: &str) -> (ConceptFile, Registry) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut dirs = pw_store::workspace::plugin_dirs_near(&root);
        dirs.push(root.join("examples/plugins"));
        let loaded = pw_plugins::load(&dirs);
        assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
        let path = root.ancestors().map(|a| a.join(file)).find(|p| p.is_file());
        let bytes = std::fs::read(path.unwrap()).unwrap();
        (
            pw_core::encoding::read_acf(&bytes).unwrap(),
            loaded.registry,
        )
    }

    fn ids(cs: &[Crossing]) -> Vec<&str> {
        cs.iter().map(|c| c.block.as_str()).collect()
    }

    #[test]
    fn a_group_roots_an_island_of_the_systems_it_includes() {
        let (acf, reg) = fixture("architecture/workspace.acf");
        assert!(
            is_group(&acf.document(&reg).unwrap(), &reg, "grp.evidence")
                && can_root(&acf.document(&reg).unwrap(), &reg, "grp.evidence")
        );
        assert!(
            !is_group(&acf.document(&reg).unwrap(), &reg, "sys.core")
                && can_root(&acf.document(&reg).unwrap(), &reg, "sys.core")
        );
        assert!(!can_root(
            &acf.document(&reg).unwrap(),
            &reg,
            "stitch.cli.isolate"
        ));
        let p = plan(
            &acf.document(&reg).unwrap(),
            &reg,
            &["grp.evidence".into()],
            Mode::Together,
        );
        assert!(p.ignored.is_empty());
        let members = &p.islands[0].members;
        for m in ["sys.verify", "sys.run", "sys.fuzz", "sys.fault"] {
            assert!(members.iter().any(|x| x == m), "{m} in {members:?}");
        }
        // The group's island equals the island of the Systems it includes.
        let direct = plan(
            &acf.document(&reg).unwrap(),
            &reg,
            &[
                "sys.run".into(),
                "sys.fuzz".into(),
                "sys.fault".into(),
                "sys.verify".into(),
            ],
            Mode::Together,
        );
        assert_eq!(ids(&p.islands[0].inbound), ids(&direct.islands[0].inbound));
        assert_eq!(
            ids(&p.islands[0].outbound),
            ids(&direct.islands[0].outbound)
        );
    }

    #[test]
    fn islands_follow_owners_not_placement() {
        let (mut acf, reg) = fixture("examples/aws-shop.acf");
        // Orders also places Fulfilment (a person's view), but Shop still owns it.
        let orders = acf
            .blocks
            .iter_mut()
            .find(|b| b.id == "sys.orders")
            .unwrap();
        orders
            .links
            .insert("subsystems".into(), vec!["sys.fulfilment".into()]);
        assert!(acf.validate(&reg).is_empty(), "{:?}", acf.validate(&reg));
        let of = |root: &str| island(&acf.document(&reg).unwrap(), &reg, &[root]);
        assert!(!of("sys.orders").contains("sys.fulfilment"));
        assert!(
            of("sys.orders").contains("ep.enqueue-order"),
            "owned Endpoints"
        );
        assert!(of("sys.shop").contains("sys.fulfilment"));
        assert!(of("sys.shop").contains("sys.orders"));
    }

    #[test]
    fn classify_matches_the_lean_table() {
        assert_eq!(classify(true, false), Side::Inbound);
        assert_eq!(classify(false, true), Side::Outbound);
        assert_eq!(classify(true, true), Side::Internal);
        assert_eq!(classify(false, false), Side::External);
    }

    #[test]
    fn owner_island_sees_an_entry_point_and_caller_island_a_dependency() {
        let (acf, reg) = fixture("examples/aws-shop.acf");
        let orders = plan(
            &acf.document(&reg).unwrap(),
            &reg,
            &["sys.orders".into()],
            Mode::Together,
        );
        assert_eq!(ids(&orders.islands[0].inbound), ["st.fulfilment-orders"]);
        assert!(orders.islands[0].outbound.is_empty());
        let fulfilment = plan(
            &acf.document(&reg).unwrap(),
            &reg,
            &["sys.fulfilment".into()],
            Mode::Together,
        );
        assert_eq!(
            ids(&fulfilment.islands[0].outbound),
            ["st.fulfilment-orders"]
        );
    }

    #[test]
    fn together_keeps_crossings_between_selected_blocks_internal_separately_splits() {
        let (acf, reg) = fixture("examples/aws-shop.acf");
        let sel = vec!["sys.orders".into(), "sys.fulfilment".into()];
        let t = plan(&acf.document(&reg).unwrap(), &reg, &sel, Mode::Together);
        assert_eq!(t.islands.len(), 1);
        assert_eq!(ids(&t.islands[0].internal), ["st.fulfilment-orders"]);
        let s = plan(&acf.document(&reg).unwrap(), &reg, &sel, Mode::Separately);
        assert_eq!(s.islands.len(), 2);
        assert_eq!(ids(&s.islands[0].inbound), ["st.fulfilment-orders"]);
        assert_eq!(ids(&s.islands[1].outbound), ["st.fulfilment-orders"]);
    }

    #[test]
    fn islands_close_over_containment_and_ignore_non_endpoints() {
        let (acf, reg) = fixture("examples/aws-shop.acf");
        // sys.shop contains both Systems, so the Stitch between them is internal.
        let p = plan(
            &acf.document(&reg).unwrap(),
            &reg,
            &["sys.shop".into(), "fn.place-order".into(), "nope".into()],
            Mode::Together,
        );
        assert_eq!(p.ignored, ["fn.place-order", "nope"]);
        let i = &p.islands[0];
        assert!(
            i.members.contains(&"sys.orders".to_owned())
                && i.members.contains(&"sys.fulfilment".to_owned())
        );
        assert_eq!(ids(&i.internal), ["st.fulfilment-orders"]);
        assert!(i.inbound.is_empty() && i.outbound.is_empty());
    }

    #[test]
    fn every_crossing_is_classified_exactly_once() {
        // Contract isolate.boundary-partition, checked on PatchWork's own architecture.
        let (acf, reg) = fixture("architecture/workspace.acf");
        let total = crossings(&acf.document(&reg).unwrap(), &reg).len();
        for sel in [
            vec!["sys.workspace"],
            vec!["sys.ui", "sys.cli"],
            vec!["sys.patchwork"],
        ] {
            let sel: Vec<String> = sel.into_iter().map(Into::into).collect();
            let i = &plan(&acf.document(&reg).unwrap(), &reg, &sel, Mode::Together).islands[0];
            assert_eq!(
                i.inbound.len() + i.outbound.len() + i.internal.len() + i.external,
                total
            );
        }
        let ws = &plan(
            &acf.document(&reg).unwrap(),
            &reg,
            &["sys.workspace".into()],
            Mode::Together,
        )
        .islands[0];
        assert_eq!(
            ws.inbound.len(),
            11,
            "eleven Systems call the Workspace Store's Endpoints (the ACF graph plugin, the Rust pack's qualification and Isolation among them), each through its own Stitch"
        );
        assert_eq!(
            ids(&ws.outbound),
            ["stitch.external.workspace", "stitch.core.workspace"],
            "outside the Work Space, and the block model (to read binary ACFs, ADR 0019)"
        );
        // PatchWork as a whole depends only on external Systems.
        let all = &plan(
            &acf.document(&reg).unwrap(),
            &reg,
            &["sys.patchwork".into()],
            Mode::Together,
        )
        .islands[0];
        assert_eq!(
            all.outbound.len(),
            13,
            "the Rust pack is a plugin now, so its use of External isn't PatchWork's"
        );
        assert!(all.outbound.iter().all(|c| c.provider == "sys.external"));
    }
}

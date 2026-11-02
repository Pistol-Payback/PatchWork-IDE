//! Scene projection: what the render window shows for an ACF at one level.
//!
//! Rules (`docs/contracts/renderer.md`, "Scenes"):
//! - Nodes are blocks matching a profile node rule. At the top level they are the matching
//!   blocks no `enter` link points at; with a focus they are the focus's `enter` targets.
//! - A block may have several parents through `enter` links: one through an owning link (its
//!   place in the tree) and any number through non-owning ones (groups that include it). At a
//!   level, a node drawn inside another node of the same level is hidden: a group stands in for
//!   the blocks it includes.
//! - Every edge end is **lifted** to its nearest visible ancestors through `enter` links (all
//!   of them, owning parents first). An edge whose ends lift to the same node is internal and
//!   hidden; one with an end outside the focus is omitted. Parallel edges between the same
//!   pair are merged, keeping every contributing block id (e.g. all Stitches between two
//!   Systems).
//! - A profile with no node rules (the fallback) shows every block, with forward links as edges.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use pw_core::acf::{Block, ConceptFile};
use pw_core::registry::{Registry, Role};
use pw_plugins::render::{EdgeRule, NodeIcon, NodeRule, NodeShape, RenderProfile};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Scene {
    pub profile: String,
    pub plugin: String,
    pub focus: Option<String>,
    /// Ancestors of the focus through `enter` links, outermost first, focus last.
    pub breadcrumb: Vec<String>,
    /// Outside neighbours left out past `OUTSIDE_MAX` (their edges are omitted too).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub outside_cut: usize,
    /// The level's nodes, then its outside neighbours.
    pub nodes: Vec<SceneNode>,
    pub edges: Vec<SceneEdge>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Outside neighbours an entered level shows at most.
pub const OUTSIDE_MAX: usize = 48;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SceneNode {
    pub id: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub label: String,
    pub shape: NodeShape,
    /// Type icon from the profile's node rule (drawn inside the node).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<NodeIcon>,
    /// Double-click enters it (it has an `enter` link with at least one target).
    pub enterable: bool,
    /// Not part of this level: the other end of an edge crossing the level's edge (drawn
    /// faded).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SceneEdge {
    pub from: String,
    pub to: String,
    /// Block and crossing edges: the blocks drawn on this edge (e.g. Stitch ids). Link edges:
    /// empty.
    pub blocks: Vec<String>,
    /// Crossing edges: the directions drawn on this edge, as `<stitch>@<calling System>` (the
    /// key isolation policies use). Empty otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
    /// Link edges: the link label. Block edges: `None`.
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SceneError {
    UnknownFocus(String),
    NotEnterable(String),
}

impl std::fmt::Display for SceneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SceneError::UnknownFocus(id) => write!(f, "focus `{id}` is not a block in this ACF"),
            SceneError::NotEnterable(id) => {
                write!(f, "focus `{id}` is not an enterable node for this profile")
            }
        }
    }
}

pub struct SceneInput<'a> {
    pub acf: &'a ConceptFile,
    pub registry: &'a Registry,
    /// Qualified profile id, for the output.
    pub profile_id: &'a str,
    pub profile: &'a RenderProfile,
    pub focus: Option<&'a str>,
    /// Outside neighbours the user exploded one level down (not persisted): an outside end
    /// does not lift into these, so their sub-Systems are drawn instead.
    pub exploded: &'a [String],
}

/// Containment through a profile's `enter` links. A block may have several parents: its owner
/// (if it places the block) is listed first, then the others (groups).
struct Containment<'a> {
    children: HashMap<&'a str, Vec<&'a str>>,
    parents: HashMap<&'a str, Vec<&'a str>>,
    /// The owner of each block that has one (`acf::owners`: its owner slot or owning link),
    /// whether or not the owner also places it.
    owner: HashMap<&'a str, &'a str>,
    bound: usize,
}

impl<'a> Containment<'a> {
    fn new(acf: &'a ConceptFile, reg: &Registry, profile: &RenderProfile) -> Self {
        let ids: HashSet<&str> = acf.blocks.iter().map(|b| b.id.as_str()).collect();
        let owners = pw_core::acf::owners(reg, acf);
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut parents: HashMap<&str, Vec<(&str, bool)>> = HashMap::new();
        for b in &acf.blocks {
            let Some(enter) = profile
                .nodes
                .iter()
                .find(|r| reg.is_a(&b.ty, &r.ty))
                .and_then(|r| r.enter.as_deref())
            else {
                continue;
            };
            for t in b.links.get(enter).into_iter().flatten() {
                if let Some(t) = ids.get(t.as_str()) {
                    // The parent that owns it (`acf::owners`) is its place in the tree.
                    let owned = owners.get(t) == Some(&b.id.as_str());
                    children.entry(b.id.as_str()).or_default().push(t);
                    parents.entry(t).or_default().push((b.id.as_str(), owned));
                }
            }
        }
        let owner = owners;
        let parents = parents
            .into_iter()
            .map(|(k, mut v)| {
                v.sort_by_key(|(_, owned)| !owned);
                (k, v.into_iter().map(|(p, _)| p).collect())
            })
            .collect();
        Containment {
            children,
            parents,
            owner,
            bound: acf.blocks.len(),
        }
    }

    /// Strict descendants of `id` through `enter` links (bounded by the number of blocks).
    fn inside(&self, id: &str) -> HashSet<&'a str> {
        let mut out = HashSet::new();
        let mut queue: VecDeque<&str> = self
            .children
            .get(id)
            .into_iter()
            .flatten()
            .copied()
            .collect();
        while let Some(c) = queue.pop_front() {
            if out.len() > self.bound || !out.insert(c) {
                continue;
            }
            queue.extend(self.children.get(c).into_iter().flatten().copied());
        }
        out
    }

    /// One level's nodes: `candidates` minus those drawn inside another candidate (a group
    /// at this level stands in for the blocks it includes).
    fn level(&self, candidates: Vec<&'a Block>) -> Vec<&'a Block> {
        let ids: HashSet<&str> = candidates.iter().map(|b| b.id.as_str()).collect();
        let mut hidden: HashSet<&str> = HashSet::new();
        for c in &ids {
            hidden.extend(
                self.inside(c)
                    .into_iter()
                    .filter(|x| ids.contains(x) && x != c),
            );
        }
        candidates
            .into_iter()
            .filter(|b| !hidden.contains(b.id.as_str()))
            .collect()
    }

    /// The parent at whose level `id` is drawn: the first parent (owning first) whose level
    /// does not hide it inside a sibling.
    fn level_parent(&self, id: &str) -> Option<&'a str> {
        let ps = self.parents.get(id)?;
        ps.iter()
            .copied()
            .find(|p| {
                !self
                    .children
                    .get(p)
                    .into_iter()
                    .flatten()
                    .any(|s| *s != id && self.inside(s).contains(id))
            })
            .or_else(|| ps.first().copied())
    }
}

pub fn project(input: &SceneInput) -> Result<Scene, SceneError> {
    let SceneInput {
        acf,
        registry: reg,
        profile,
        ..
    } = *input;
    let by_id: HashMap<&str, &Block> = acf.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let generic = profile.nodes.is_empty();
    let rule_for =
        |b: &Block| -> Option<&NodeRule> { profile.nodes.iter().find(|r| reg.is_a(&b.ty, &r.ty)) };
    let targets =
        |b: &Block, label: &str| -> Vec<String> { b.links.get(label).cloned().unwrap_or_default() };

    let tree = Containment::new(acf, reg, profile);

    let visible: Vec<&Block> = if generic {
        acf.blocks.iter().collect()
    } else if let Some(f) = input.focus {
        let fb = by_id
            .get(f)
            .ok_or_else(|| SceneError::UnknownFocus(f.to_owned()))?;
        let enter = rule_for(fb)
            .and_then(|r| r.enter.as_deref())
            .ok_or_else(|| SceneError::NotEnterable(f.to_owned()))?;
        tree.level(
            targets(fb, enter)
                .iter()
                .filter_map(|t| by_id.get(t.as_str()).copied())
                .filter(|b| rule_for(b).is_some())
                .collect(),
        )
    } else {
        tree.level(
            acf.blocks
                .iter()
                .filter(|b| rule_for(b).is_some() && !tree.parents.contains_key(b.id.as_str()))
                .collect(),
        )
    };
    // A node of this level the user exploded gives way to what it contains (its `enter`
    // targets), drawn at this level; repeated for exploded nodes inside, bounded by the file.
    // A hidden node always does (a Work Space's own block shows as its groups).
    let mut visible = visible;
    for _ in 0..acf.blocks.len() {
        let Some(at) = visible.iter().position(|b| {
            (input.exploded.iter().any(|x| x == &b.id)
                || rule_for(b).is_some_and(|r| r.shape == NodeShape::Hidden))
                && rule_for(b)
                    .and_then(|r| r.enter.as_deref())
                    .is_some_and(|l| !targets(b, l).is_empty())
        }) else {
            break;
        };
        let b = visible.remove(at);
        let enter = rule_for(b).and_then(|r| r.enter.as_deref()).unwrap_or("");
        for t in targets(b, enter) {
            if let Some(c) = by_id
                .get(t.as_str())
                .copied()
                .filter(|c| rule_for(c).is_some())
            {
                if !visible.iter().any(|v| v.id == c.id) {
                    visible.insert(at, c);
                }
            }
        }
    }
    let visible: Vec<&Block> = visible
        .into_iter()
        .filter(|b| rule_for(b).is_none_or(|r| r.shape != NodeShape::Hidden))
        .collect();
    let shown: HashSet<&str> = visible.iter().map(|b| b.id.as_str()).collect();

    // Every visible ancestor (owning parents first); none when the block is outside the focus.
    let lift = |id: &str| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        let mut queue = VecDeque::from([id]);
        while let Some(c) = queue.pop_front() {
            if seen.len() > acf.blocks.len() || !seen.insert(c) {
                continue;
            }
            if shown.contains(c) {
                if !out.iter().any(|o| o == c) {
                    out.push(c.to_owned());
                }
                continue;
            }
            queue.extend(tree.parents.get(c).into_iter().flatten().copied());
            // A block of a mounted ACF (`patchwork/sys.host`, ADR 0018) is drawn as the block
            // its qualifier names (the repository), and lifts on from there.
            if !tree.parents.contains_key(c) && !by_id.contains_key(c) {
                if let Some(q) = pw_core::acf::qualifier(c) {
                    queue.push_back(q);
                }
            }
        }
        out
    };

    let node = |b: &Block, outside: bool| {
        let rule = rule_for(b);
        SceneNode {
            id: b.id.clone(),
            ty: b.ty.clone(),
            label: b.name.clone().unwrap_or_else(|| b.id.clone()),
            shape: rule.map_or(NodeShape::Box, |r| r.shape),
            icon: rule.and_then(|r| r.icon),
            enterable: rule
                .and_then(|r| r.enter.as_deref())
                .is_some_and(|l| !targets(b, l).is_empty())
                || rule
                    .and_then(|r| r.open.as_deref())
                    .is_some_and(|f| b.fields.get(f).and_then(|v| v.as_str()).is_some()),
            outside,
        }
    };
    let mut nodes: Vec<SceneNode> = visible.iter().map(|b| node(b, false)).collect();

    // An entered level also shows its context: when an edge has one end inside the level and
    // the other outside, that other end is drawn as a faded outside node — at its highest
    // abstraction: the edge's own end (e.g. the Stitch's System) lifted through its owning
    // parents while they hold nothing of this level (Runs → Verification), so the context
    // reads at the same altitude as the level.
    let entered = input.focus.is_some() && !generic;
    let drawable = |id: &str| {
        input.focus != Some(id)
            && by_id
                .get(id)
                .and_then(|b| rule_for(b))
                .is_some_and(|r| r.shape != NodeShape::Hidden)
    };
    let abstract_end = |id: &str| -> String {
        let mut cur = id;
        for _ in 0..acf.blocks.len() {
            let Some(&p) = tree.owner.get(cur) else {
                break;
            };
            let holds_level = input.focus == Some(p)
                || tree
                    .inside(p)
                    .iter()
                    .any(|x| shown.contains(x) || input.focus == Some(*x));
            if holds_level || !drawable(p) || input.exploded.iter().any(|x| x == p) {
                break;
            }
            cur = p;
        }
        cur.to_owned()
    };
    let mut outside: Vec<String> = Vec::new();
    let mut outside_cut: Vec<String> = Vec::new();
    let mut ends = |a: Vec<String>, b: Vec<String>, a_id: &str, b_id: &str| {
        // An end in a mounted ACF stands for the block its qualifier names (the repository).
        let mount = |id: &str| -> String {
            match pw_core::acf::qualifier(id) {
                Some(q) if !by_id.contains_key(id) && by_id.contains_key(q) => q.to_owned(),
                _ => id.to_owned(),
            }
        };
        let (a_id, b_id) = (mount(a_id), mount(b_id));
        let (a_id, b_id) = (a_id.as_str(), b_id.as_str());
        let mut out = |id: &str| -> Vec<String> {
            if outside.iter().any(|o| o == id) {
                return vec![id.to_owned()];
            }
            if outside.len() >= OUTSIDE_MAX {
                if !outside_cut.iter().any(|o| o == id) {
                    outside_cut.push(id.to_owned());
                }
                return vec![];
            }
            outside.push(id.to_owned());
            vec![id.to_owned()]
        };
        match (entered, a.is_empty(), b.is_empty()) {
            (true, true, false) if drawable(a_id) && !shown.contains(a_id) => {
                (out(&abstract_end(a_id)), b)
            }
            (true, false, true) if drawable(b_id) && !shown.contains(b_id) => {
                (a, out(&abstract_end(b_id)))
            }
            _ => (a, b),
        }
    };

    type Drawn = (Vec<String>, Vec<String>);
    let mut merged: BTreeMap<(String, String, Option<String>), Drawn> = BTreeMap::new();
    let mut add = |from: Vec<String>,
                   to: Vec<String>,
                   link: Option<String>,
                   block: Option<&str>,
                   key: Option<String>| {
        for a in &from {
            for b in to.iter().filter(|b| *b != a) {
                let (blocks, keys) = merged
                    .entry((a.clone(), b.clone(), link.clone()))
                    .or_default();
                if let Some(x) = block {
                    if !blocks.iter().any(|y| y == x) {
                        blocks.push(x.to_owned());
                    }
                }
                keys.extend(key.clone());
            }
        }
    };
    if generic {
        for b in &acf.blocks {
            for (label, ts) in &b.links {
                if reg
                    .link(&b.ty, label)
                    .is_some_and(|l| l.role == Role::Forward)
                {
                    for t in ts {
                        add(lift(&b.id), lift(t), Some(label.clone()), None, None);
                    }
                }
            }
        }
    }
    for rule in &profile.edges {
        match rule {
            EdgeRule::Block { ty, from, to } => {
                for b in acf.blocks.iter().filter(|b| reg.is_a(&b.ty, ty)) {
                    let id = |label: &str| targets(b, label).first().cloned().unwrap_or_default();
                    let (f, t) = (id(from), id(to));
                    let (f, t) = ends(lift(&f), lift(&t), &f, &t);
                    add(f, t, None, Some(&b.id), None);
                }
            }
            EdgeRule::Crossing { ty } => {
                // A side owns an item (`acf::owners`).
                let owns = |side: &str, item: &str| tree.owner.get(item) == Some(&side);
                // Every crossing block of the rule's type or a subtype, each by its own type's
                // sides and via (so `core.abstract` draws every crossing in the file).
                for (b, (sides, via)) in acf
                    .blocks
                    .iter()
                    .filter(|b| reg.is_a(&b.ty, ty))
                    .filter_map(|b| Some((b, reg.crossing(&b.ty)?)))
                {
                    let ends_of = targets(b, &sides.label);
                    let [x, y] = &ends_of[..] else {
                        continue;
                    };
                    let (x, y) = (x.clone(), y.clone());
                    let items = targets(b, &via.label);
                    let mut drawn = false;
                    // One edge per direction: from the side that calls to the side whose
                    // items are called. `<stitch>@<caller>` is pw-isolate's direction key.
                    for (provider, consumer) in [(&x, &y), (&y, &x)] {
                        if items.iter().any(|i| owns(provider, i)) {
                            drawn = true;
                            let (f, t) = ends(lift(consumer), lift(provider), consumer, provider);
                            add(
                                f,
                                t,
                                None,
                                Some(&b.id),
                                Some(format!("{}@{consumer}", b.id)),
                            );
                        }
                    }
                    if !drawn {
                        // Nothing referenced yet (e.g. planned): an edge without a direction.
                        let (f, t) = ends(lift(&x), lift(&y), &x, &y);
                        add(f, t, None, Some(&b.id), None);
                    }
                }
            }
            EdgeRule::Link { source, link } => {
                for b in acf.blocks.iter().filter(|b| reg.is_a(&b.ty, source)) {
                    for t in targets(b, link) {
                        let (f, t) = ends(lift(&b.id), lift(&t), &b.id, &t);
                        add(f, t, Some(link.clone()), None, None);
                    }
                }
            }
        }
    }
    nodes.extend(
        outside
            .iter()
            .filter_map(|id| by_id.get(id.as_str()))
            .map(|b| node(b, true)),
    );
    let outside_cut = outside_cut.len();
    let edges = merged
        .into_iter()
        .map(|((from, to, link), (blocks, keys))| SceneEdge {
            from,
            to,
            blocks,
            keys,
            link,
        })
        .collect();

    let mut breadcrumb = Vec::new();
    let mut cur = input.focus;
    while let Some(c) = cur {
        if breadcrumb.len() > acf.blocks.len() {
            break;
        }
        breadcrumb.push(c.to_owned());
        cur = tree.level_parent(c);
    }
    breadcrumb.reverse();

    Ok(Scene {
        profile: input.profile_id.to_owned(),
        plugin: profile.plugin.clone(),
        focus: input.focus.map(str::to_owned),
        breadcrumb,
        outside_cut,
        nodes,
        edges,
    })
}

/// Blocks related to a node under a render profile: listed first in Block Details'
/// Connections.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Related {
    /// `(link label, target ids)` for the node rule's `related` links.
    pub outgoing: Vec<(String, Vec<String>)>,
    /// `(link label, source ids)` for the node rule's `relatedIncoming` links.
    pub incoming: Vec<(String, Vec<String>)>,
}

/// The related blocks of `id` if its type matches a node rule that declares any.
pub fn related(
    acf: &ConceptFile,
    reg: &Registry,
    profile: &RenderProfile,
    id: &str,
) -> Option<Related> {
    let b = acf.blocks.iter().find(|b| b.id == id)?;
    let rule = profile.nodes.iter().find(|r| reg.is_a(&b.ty, &r.ty))?;
    if rule.related.is_empty() && rule.related_incoming.is_empty() {
        return None;
    }
    let outgoing = rule
        .related
        .iter()
        .map(|l| (l.clone(), b.links.get(l).cloned().unwrap_or_default()))
        .collect();
    let incoming = rule
        .related_incoming
        .iter()
        .map(|l| {
            let from = acf
                .blocks
                .iter()
                .filter(|o| o.links.get(l).is_some_and(|ts| ts.iter().any(|t| t == id)))
                .map(|o| o.id.clone())
                .collect();
            (l.clone(), from)
        })
        .collect();
    Some(Related { outgoing, incoming })
}

/// The exploded block that `id` was drawn in place of: the first of `exploded` whose `enter`
/// targets include it (a group's `includes`, a System's `subsystems`). What it collapses back
/// into.
pub fn exploded_parent(
    acf: &ConceptFile,
    reg: &Registry,
    profile: &RenderProfile,
    exploded: &[String],
    id: &str,
) -> Option<String> {
    exploded
        .iter()
        .find(|x| {
            acf.blocks.iter().any(|b| {
                &b.id == *x
                    && profile
                        .nodes
                        .iter()
                        .find(|r| reg.is_a(&b.ty, &r.ty))
                        .and_then(|r| r.enter.as_deref())
                        .is_some_and(|l| b.links.get(l).is_some_and(|t| t.iter().any(|t| t == id)))
            })
        })
        .cloned()
}

/// The owner of `id` (`acf::owners`, never a group that only places it), if any: what an
/// exploded outside neighbour collapses back into.
pub fn owner_of(
    acf: &ConceptFile,
    reg: &Registry,
    profile: &RenderProfile,
    id: &str,
) -> Option<String> {
    Containment::new(acf, reg, profile)
        .owner
        .get(id)
        .map(|s| (*s).to_owned())
}

/// The block whose `enter` link contains `id` under `profile`: the level at which `id` is
/// drawn as a node. `None` for top-level nodes and for blocks that are never nodes.
pub fn enter_parent(
    acf: &ConceptFile,
    reg: &Registry,
    profile: &RenderProfile,
    id: &str,
) -> Option<String> {
    Containment::new(acf, reg, profile)
        .level_parent(id)
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// The Work Space's architecture profile, by id (other plugins' profiles may sort first).
    fn knowledge_graph(loaded: &pw_plugins::Loaded) -> &pw_plugins::RegisteredProfile {
        loaded
            .profiles
            .iter()
            .find(|p| p.id == "patchwork-architecture:knowledge-graph")
            .expect("the patchwork-architecture plugin's profile")
    }

    fn fixture() -> (ConceptFile, pw_plugins::Loaded) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut dirs = pw_store::workspace::plugin_dirs_near(&root);
        dirs.push(root.join("examples/plugins"));
        let loaded = pw_plugins::load(&dirs);
        let text = std::fs::read_to_string(root.join("examples/aws-shop.acf")).unwrap();
        (serde_json::from_str(&text).unwrap(), loaded)
    }

    fn scene(focus: Option<&str>) -> Scene {
        let (acf, loaded) = fixture();
        let kg = knowledge_graph(&loaded);
        assert_eq!(kg.id, "patchwork-architecture:knowledge-graph");
        project(&SceneInput {
            acf: &acf,
            registry: &loaded.registry,
            profile_id: &kg.id,
            profile: &kg.profile,
            focus,
            exploded: &[],
        })
        .unwrap()
    }

    /// `sys.top` owns (owner slots) and places a, b, c and the group `grp.ab` (a, b); the root
    /// group `grp.bc` includes b and c as well: b has one owner and two groups.
    fn grouped() -> ConceptFile {
        // A Stitch from `caller` into an Endpoint `endpoint` that A owns.
        let st = |id: &str, caller: &str, endpoint: &str| serde_json::json!({ "id": id, "type": "architecture.stitch", "name": id, "links": { "systems": [caller, "sys.a"], "endpoints": [endpoint] } });
        serde_json::from_value(serde_json::json!({ "schemaVersion": 1, "roots": ["sys.top", "grp.bc"], "blocks": [
            { "id": "sys.top", "type": "architecture.system", "name": "Top", "links": { "subsystems": ["sys.a", "sys.b", "sys.c", "grp.ab"], "stitches": ["st.a.c", "st.a.b"] } },
            { "id": "grp.ab", "type": "architecture.group", "name": "AB", "links": { "includes": ["sys.a", "sys.b"], "owner": ["sys.top"] } },
            { "id": "grp.bc", "type": "architecture.group", "name": "BC", "links": { "includes": ["sys.b", "sys.c"] } },
            { "id": "sys.a", "type": "architecture.system", "name": "A", "links": { "endpoints": ["ep.a.x", "ep.a.y"], "owner": ["sys.top"] } },
            { "id": "ep.a.x", "type": "architecture.endpoint", "name": "X" },
            { "id": "ep.a.y", "type": "architecture.endpoint", "name": "Y" },
            { "id": "sys.b", "type": "architecture.system", "name": "B", "links": { "owner": ["sys.top"] } },
            { "id": "sys.c", "type": "architecture.system", "name": "C", "links": { "owner": ["sys.top"] } },
            st("st.a.c", "sys.c", "ep.a.x"),
            st("st.a.b", "sys.b", "ep.a.y")
        ] }))
        .unwrap()
    }

    #[test]
    fn groups_stand_in_for_what_they_include_and_take_their_stitches() {
        let (_, loaded) = fixture();
        let acf = grouped();
        assert!(
            acf.validate(&loaded.registry).is_empty(),
            "{:?}",
            acf.validate(&loaded.registry)
        );
        let kg = knowledge_graph(&loaded);
        let at = |focus: Option<&str>| {
            project(&SceneInput {
                acf: &acf,
                registry: &loaded.registry,
                profile_id: &kg.id,
                profile: &kg.profile,
                focus,
                exploded: &[],
            })
            .unwrap()
        };
        let ids = |s: &Scene| s.nodes.iter().map(|n| n.id.clone()).collect::<Vec<_>>();
        let edges = |s: &Scene| {
            s.edges
                .iter()
                .map(|e| (e.from.clone(), e.to.clone(), e.blocks.clone()))
                .collect::<Vec<_>>()
        };
        // Inside Top, the group stands in for A and B; A's Stitch to C lifts onto the group.
        let s = at(Some("sys.top"));
        assert_eq!(ids(&s), ["sys.c", "grp.ab"]);
        assert_eq!(
            edges(&s),
            [("sys.c".into(), "grp.ab".into(), vec!["st.a.c".to_owned()])]
        );
        // Entering the group shows its Systems and the Stitch between them; C, which calls A
        // from outside, is shown faded as an outside neighbour with its arrow.
        let s = at(Some("grp.ab"));
        assert_eq!(ids(&s), ["sys.a", "sys.b", "sys.c"]);
        let outside: Vec<bool> = s.nodes.iter().map(|n| n.outside).collect();
        assert_eq!(outside, [false, false, true]);
        assert_eq!(
            edges(&s),
            [
                ("sys.b".into(), "sys.a".into(), vec!["st.a.b".to_owned()]),
                ("sys.c".into(), "sys.a".into(), vec!["st.a.c".to_owned()])
            ]
        );
        assert_eq!(s.breadcrumb, ["sys.top", "grp.ab"]);
        // A is drawn at the group's level, so that is where selecting it navigates.
        assert_eq!(
            enter_parent(&acf, &loaded.registry, &kg.profile, "sys.a").as_deref(),
            Some("grp.ab")
        );
        assert_eq!(at(Some("sys.a")).breadcrumb, ["sys.top", "grp.ab", "sys.a"]);
        // At the top, B and C are in Top and in BC: their ends lift to both, so both Stitches
        // from BC's Systems to A appear between BC and Top.
        let s = at(None);
        assert_eq!(ids(&s), ["sys.top", "grp.bc"]);
        assert_eq!(
            edges(&s),
            [(
                "grp.bc".into(),
                "sys.top".into(),
                vec!["st.a.c".to_owned(), "st.a.b".to_owned()]
            )]
        );
    }

    #[test]
    fn outside_neighbours_are_drawn_at_their_highest_abstraction() {
        let (_, loaded) = fixture();
        // Top also owns V, whose sub-Systems R and F both call A from outside group AB.
        let mut acf = grouped();
        let extra: ConceptFile = serde_json::from_value(serde_json::json!({ "schemaVersion": 1, "roots": [], "blocks": [
            { "id": "sys.v", "type": "architecture.system", "name": "V", "links": { "subsystems": ["sys.v.r", "sys.v.f"], "owner": ["sys.top"] } },
            { "id": "sys.v.r", "type": "architecture.system", "name": "R", "links": { "owner": ["sys.v"] } },
            { "id": "sys.v.f", "type": "architecture.system", "name": "F", "links": { "owner": ["sys.v"] } },
            { "id": "st.a.r", "type": "architecture.stitch", "name": "st.a.r", "links": { "systems": ["sys.v.r", "sys.a"], "endpoints": ["ep.a.x"] } },
            { "id": "st.a.f", "type": "architecture.stitch", "name": "st.a.f", "links": { "systems": ["sys.v.f", "sys.a"], "endpoints": ["ep.a.x"] } }
        ] }))
        .unwrap();
        acf.blocks.extend(extra.blocks);
        let top = acf.blocks.iter_mut().find(|b| b.id == "sys.top").unwrap();
        top.links
            .get_mut("subsystems")
            .unwrap()
            .push("sys.v".into());
        top.links
            .get_mut("stitches")
            .unwrap()
            .extend(["st.a.r".into(), "st.a.f".into()]);
        assert!(acf.validate(&loaded.registry).is_empty());
        let kg = knowledge_graph(&loaded);
        let s = project(&SceneInput {
            acf: &acf,
            registry: &loaded.registry,
            profile_id: &kg.id,
            profile: &kg.profile,
            focus: Some("grp.ab"),
            exploded: &[],
        })
        .unwrap();
        // R and F lift to V (V holds nothing of this level); Top holds A and B, so it stops
        // there. Both Stitches merge onto one edge from V.
        let outside: Vec<&str> = s
            .nodes
            .iter()
            .filter(|n| n.outside)
            .map(|n| n.id.as_str())
            .collect();
        assert_eq!(outside, ["sys.c", "sys.v"]);
        let e = s.edges.iter().find(|e| e.from == "sys.v").unwrap();
        assert_eq!((e.to.as_str(), e.blocks.len()), ("sys.a", 2));
        // Exploded one level down, V gives way to R and F, each with its own edge.
        let exploded = ["sys.v".to_owned()];
        let s = project(&SceneInput {
            acf: &acf,
            registry: &loaded.registry,
            profile_id: &kg.id,
            profile: &kg.profile,
            focus: Some("grp.ab"),
            exploded: &exploded,
        })
        .unwrap();
        let outside: Vec<&str> = s
            .nodes
            .iter()
            .filter(|n| n.outside)
            .map(|n| n.id.as_str())
            .collect();
        assert_eq!(outside, ["sys.c", "sys.v.r", "sys.v.f"]);
        assert_eq!(
            owner_of(&acf, &loaded.registry, &kg.profile, "sys.v.r").as_deref(),
            Some("sys.v")
        );
    }

    #[test]
    fn top_level_hides_internal_stitches() {
        let s = scene(None);
        let ids: Vec<_> = s.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["sys.shop"]);
        assert!(s.nodes[0].enterable);
        // The Stitch connects two sub-Systems of sys.shop: both ends lift to it, so it is internal.
        assert!(s.edges.is_empty());
    }

    #[test]
    fn entering_shows_subsystems_and_their_stitch() {
        let s = scene(Some("sys.shop"));
        let ids: Vec<_> = s.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["sys.orders", "sys.fulfilment"]);
        assert_eq!(s.breadcrumb, ["sys.shop"]);
        assert_eq!(s.edges.len(), 1);
        let e = &s.edges[0];
        assert_eq!(
            (e.from.as_str(), e.to.as_str()),
            ("sys.fulfilment", "sys.orders")
        );
        assert_eq!(e.blocks, ["st.fulfilment-orders"]);
        assert_eq!(
            e.keys,
            ["st.fulfilment-orders@sys.fulfilment"],
            "one direction: Fulfilment calls an Endpoint Orders owns"
        );
        let (acf, loaded) = fixture();
        let r = related(
            &acf,
            &loaded.registry,
            &knowledge_graph(&loaded).profile,
            "sys.fulfilment",
        )
        .unwrap();
        assert_eq!(
            r.incoming,
            [(
                "systems".to_owned(),
                vec!["st.fulfilment-orders".to_owned()]
            )]
        );
        assert!(related(
            &acf,
            &loaded.registry,
            &knowledge_graph(&loaded).profile,
            "st.fulfilment-orders"
        )
        .is_none());
    }
}

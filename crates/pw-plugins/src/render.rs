//! Render profiles: Nif Kit's renderer-plugin model with an ACF as the input instead of a NIF.
//!
//! Contract: `docs/contracts/renderer.md`. A profile names a built-in render plugin (the closed
//! registry implemented in `crates/pw-render`) and gives it data-only rules saying which block
//! types become nodes and edges. Rust validates profiles against the block registry and
//! decides admission; the TS plugin only draws.

use std::collections::HashSet;

use pw_core::acf::ConceptFile;
use pw_core::registry::{Cardinality, Diagnostic, Registry, Role};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Render plugin API the profiles in this build target (Nif Kit `RENDER_PLUGIN_API`).
pub const RENDER_PLUGIN_API: u32 = 1;

/// The render plugins this build has: the one registry (Nif Kit's closed registry). A profile
/// names one by id (`knowledge-graph@1`); `pw_render::plugin` gives each its implementation by
/// an exhaustive match, so a plugin listed here without one does not compile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderPluginId {
    /// Layered layout of any ACF: every block a box, forward links as edges.
    BlockGraph,
    /// Force-directed, live layout (Neo4j Browser's settings).
    KnowledgeGraph,
}

impl RenderPluginId {
    pub const ALL: [RenderPluginId; 2] =
        [RenderPluginId::BlockGraph, RenderPluginId::KnowledgeGraph];

    /// `<name>@<version>`, as profiles name it.
    pub fn id(self) -> &'static str {
        match self {
            RenderPluginId::BlockGraph => "block-graph@1",
            RenderPluginId::KnowledgeGraph => "knowledge-graph@1",
        }
    }

    pub fn parse(id: &str) -> Option<RenderPluginId> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }
}

/// The generic profile (Nif Kit's `flat`): it admits any ACF, so it is chosen when no other
/// profile does. It is plugin data like any other (the `core` plugin in PatchWork's plugins
/// repository); without it, an ACF no profile admits is shown as plain text.
pub const FALLBACK_PROFILE: &str = "core:block-graph";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenderProfile {
    /// Local id; the registered id is `<plugin id>:<id>`.
    pub id: String,
    pub label: String,
    /// Built-in render plugin that draws this profile, e.g. `knowledge-graph@1`.
    pub plugin: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The profile admits an ACF containing at least one block of one of these types
    /// (subtypes included). Empty admits every ACF.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub admits: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<NodeRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<EdgeRule>,
}

/// Blocks of `type` (and subtypes) are drawn as nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeRule {
    #[serde(rename = "type")]
    pub ty: String,
    pub shape: NodeShape,
    /// Forward link whose targets become the nodes when this node is entered (double-click).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enter: Option<String>,
    /// Links listed first in Block Details' Connections (e.g. a System's owned Stitches).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<String>,
    /// Link labels on *other* blocks that point at this node, listed first among Connections'
    /// incoming links (e.g. `caller`: the Stitches this System calls).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_incoming: Vec<String>,
    /// Icon drawn inside the node so its type reads at a glance (e.g. a System's box, a
    /// group's layers). None draws no type icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<NodeIcon>,
}

/// The type icons a render plugin can draw inside a node: Lucide shapes (ISC,
/// `docs/references/lucide-license.txt`), the same set as the app's HTML icons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum NodeIcon {
    /// Lucide `box`: a unit with code of its own (a System).
    Box,
    /// Lucide `layers`: a gathering of other nodes (a group).
    Layers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum NodeShape {
    Circle,
    Box,
    Pill,
    Hidden,
}

/// An edge drawn for each block of a type (`from`/`to` are its single-target links), for each
/// target of a link on a node type, or for each direction of a crossing type (ADR 0013: a
/// Stitch, from the System that calls to the System whose Endpoints it calls).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum EdgeRule {
    Block {
        #[serde(rename = "type")]
        ty: String,
        from: String,
        to: String,
    },
    Link {
        source: String,
        link: String,
    },
    Crossing {
        #[serde(rename = "type")]
        ty: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Admission {
    /// Qualified profile id.
    pub profile: String,
    pub plugin: String,
    /// `full` or `none` (Nif Kit `admits()`).
    pub admits: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Validate one profile against the registry. `subject` is the qualified profile id.
pub fn validate(subject: &str, p: &RenderProfile, reg: &Registry) -> Vec<Diagnostic> {
    let mut d = Vec::new();
    let mut err = |rule, message: String| {
        d.push(Diagnostic {
            rule,
            subject: subject.to_owned(),
            message,
        })
    };
    if RenderPluginId::parse(&p.plugin).is_none() {
        let known: Vec<&str> = RenderPluginId::ALL.iter().map(|r| r.id()).collect();
        err(
            "renderer.plugin-known",
            format!("render plugin `{}` is not built in ({known:?})", p.plugin),
        );
    }
    let mut types: Vec<&str> = p.admits.iter().map(String::as_str).collect();
    types.extend(p.nodes.iter().map(|n| n.ty.as_str()));
    for e in &p.edges {
        types.push(match e {
            EdgeRule::Block { ty, .. } | EdgeRule::Crossing { ty } => ty,
            EdgeRule::Link { source, .. } => source,
        });
    }
    let unknown: HashSet<&str> = types.into_iter().filter(|t| reg.get(t).is_none()).collect();
    for t in &unknown {
        err(
            "renderer.type-registered",
            format!("block type `{t}` is not registered"),
        );
    }
    let link = |ty: &str, label: &str| reg.link(ty, label).cloned();
    for n in p.nodes.iter().filter(|n| !unknown.contains(n.ty.as_str())) {
        if let Some(label) = &n.enter {
            match link(&n.ty, label) {
                None => err(
                    "renderer.link-declared",
                    format!("`{}` has no link `{label}`", n.ty),
                ),
                Some(l) if l.role != Role::Forward => err(
                    "renderer.enter-is-forward",
                    format!("`{}.{label}` must be a forward link to be entered", n.ty),
                ),
                _ => {}
            }
        }
        for label in n.related.iter().filter(|l| link(&n.ty, l).is_none()) {
            err(
                "renderer.link-declared",
                format!("`{}` has no link `{label}`", n.ty),
            );
        }
        for label in &n.related_incoming {
            let points_here = reg.types().any(|t| {
                reg.link(&t.id, label)
                    .is_some_and(|l| l.targets.iter().any(|target| reg.is_a(&n.ty, target)))
            });
            if !points_here {
                err(
                    "renderer.link-declared",
                    format!(
                        "no block type has a link `{label}` that can target `{}`",
                        n.ty
                    ),
                );
            }
        }
    }
    for e in &p.edges {
        match e {
            EdgeRule::Block { ty, from, to } if !unknown.contains(ty.as_str()) => {
                for label in [from, to] {
                    match link(ty, label) {
                        None => err(
                            "renderer.link-declared",
                            format!("`{ty}` has no link `{label}`"),
                        ),
                        Some(l) if l.cardinality != Cardinality::One => err(
                            "renderer.edge-ends-single",
                            format!("`{ty}.{label}` must have cardinality `one` to be an edge end"),
                        ),
                        _ => {}
                    }
                }
            }
            EdgeRule::Link {
                source,
                link: label,
            } if !unknown.contains(source.as_str()) => {
                if link(source, label).is_none() {
                    err(
                        "renderer.link-declared",
                        format!("`{source}` has no link `{label}`"),
                    );
                }
            }
            EdgeRule::Crossing { ty } if !unknown.contains(ty.as_str()) => {
                if reg.crossing(ty).is_none() {
                    err(
                        "renderer.edge-crossing",
                        format!("`{ty}` declares no `sides` and `via` crossing links"),
                    );
                }
            }
            _ => {}
        }
    }
    d
}

/// Nif Kit `admits(header, coverage)`: `full` when the ACF holds a block of an admitted type.
pub fn admits(qualified: &str, p: &RenderProfile, acf: &ConceptFile, reg: &Registry) -> Admission {
    let hit = p.admits.is_empty()
        || acf
            .blocks
            .iter()
            .any(|b| p.admits.iter().any(|t| reg.is_a(&b.ty, t)));
    Admission {
        profile: qualified.to_owned(),
        plugin: p.plugin.clone(),
        admits: if hit { "full" } else { "none" },
        reason: (!hit).then(|| format!("no block is one of {:?}", p.admits)),
    }
}

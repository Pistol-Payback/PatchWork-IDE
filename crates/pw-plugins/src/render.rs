//! Render profiles: Nif Kit's renderer-plugin model with an ACF as the input instead of a NIF.
//!
//! Contract: `docs/contracts/renderer.md`. A profile names a built-in render plugin (the closed
//! registry implemented in `crates/pw-render`) and gives it data-only rules saying which block
//! types become nodes and edges. Rust validates profiles against the block registry and
//! decides admission; the TS plugin only draws.

use std::collections::HashSet;

use pw_core::document::PwDocument;
use pw_core::registry::{Cardinality, Diagnostic, FieldRole, LinkDecl, Registry, Role, ANY};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Render plugin API the profiles in this build target (Nif Kit `RENDER_PLUGIN_API`).
pub const RENDER_PLUGIN_API: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenderProfile {
    /// Local id; the registered id is `<plugin id>:<id>`.
    pub id: String,
    pub label: String,
    /// The registered render plugin that draws this profile, e.g. `knowledge-graph@1`.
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
    /// How a node rule's `code` is drawn. None: no code is drawn, whatever a rule says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<CodeRules>,
}

/// How the code a block claims reads once it is entered: facts, not blocks (ADR 0024). Nothing
/// here names a language: a rule reads a template's tags, so any language pack's code draws.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeRules {
    /// The first rule whose `tag` the item's template carries; a rule with none takes the rest.
    pub nodes: Vec<CodeNodeRule>,
    /// The reference kinds drawn as edges (`call`, `type`, …).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<String>,
    /// Items with this tag read as what they are, and those no Endpoint names fold into what
    /// calls them (ADR 0038).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subroutine: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CodeNodeRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    pub shape: NodeShape,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<NodeIcon>,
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
    /// A field naming a file: entering the node opens that file instead (a `core.acf` reference
    /// opens the ACF it names; Back returns here). Relative to the root the block belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    /// A bool field: a block with it set is a container, and a view of it hides outside
    /// connections until a member is selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// Entering the node also draws the code it owns (the field with the `code` role says what
    /// it claims), under the profile's `code` rules (ADR 0024).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub code: bool,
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
    /// Why a `hidden` rule hides its type (`renderer.hidden-reason`): nothing vanishes unexplained.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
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
    /// A code item with its parts as rows inside it: a code rule's only.
    Table,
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
    // A code item is never hidden: a rule for one has nowhere to say why.
    for n in p.code.iter().flat_map(|c| &c.nodes) {
        if n.shape == NodeShape::Hidden {
            err(
                "renderer.hidden-reason",
                format!(
                    "code rule `{}` hides what it draws",
                    n.tag.as_deref().unwrap_or("*")
                ),
            );
        }
    }
    for n in p.nodes.iter().filter(|n| n.shape == NodeShape::Table) {
        err(
            "renderer.table-code-only",
            format!("`{}` is a table, and only a code rule draws one", n.ty),
        );
    }
    // Whether the render plugin it names is registered is the master registry's check
    // (`pw_host::Host::load_plugins`, `renderer.plugin-known`, ADR 0017).
    let mut types: Vec<&str> = p.admits.iter().map(String::as_str).collect();
    types.extend(p.nodes.iter().map(|n| n.ty.as_str()));
    for e in &p.edges {
        types.push(match e {
            EdgeRule::Block { ty, .. } | EdgeRule::Crossing { ty } => ty,
            EdgeRule::Link { source, .. } => source,
        });
    }
    // A rule's `type` is a type, a block type tag or `*`, so what it reaches is every type matching
    // it: a tag can span unrelated layouts, and each type answers for itself. A block's tags are
    // its type's plus its template's, so a template's tag reaches the template's base.
    let known = |t: &str| t == ANY || reg.get(t).is_some() || reg.tag_exists(t);
    let unknown: HashSet<&str> = types.into_iter().filter(|t| !known(t)).collect();
    for t in &unknown {
        err(
            "renderer.type-registered",
            format!("block type `{t}` is not registered"),
        );
    }
    let matching = |ty: &str| -> Vec<&str> {
        reg.types()
            .filter(|t| {
                reg.matches(&t.id, ty)
                    || reg
                        .templates()
                        .filter(|x| x.decl.base == t.id)
                        .any(|x| reg.matches_block(&t.id, Some(&x.id), ty))
            })
            .map(|t| t.id.as_str())
            .collect()
    };
    // The link `label` on every type `ty` reaches that declares it.
    let links = |ty: &str, label: &str| -> Vec<LinkDecl> {
        matching(ty)
            .into_iter()
            .filter_map(|t| reg.link(t, label).cloned())
            .collect()
    };
    for n in p.nodes.iter().filter(|n| !unknown.contains(n.ty.as_str())) {
        if let Some(label) = &n.enter {
            let found = links(&n.ty, label);
            if found.is_empty() {
                err(
                    "renderer.link-declared",
                    format!("`{}` has no link `{label}`", n.ty),
                );
            }
            if found.iter().any(|l| l.role != Role::Forward) {
                err(
                    "renderer.enter-is-forward",
                    format!("`{}.{label}` must be a forward link to be entered", n.ty),
                );
            }
        }
        if n.shape == NodeShape::Hidden && n.reason.as_deref().is_none_or(|r| r.trim().is_empty()) {
            err(
                "renderer.hidden-reason",
                format!("`{}` is hidden, and its rule doesn't say why", n.ty),
            );
        }
        if let Some(field) = &n.open {
            let declared = |t: &str| reg.fields(t).iter().any(|f| &f.name == field);
            if !matching(&n.ty).into_iter().any(declared) {
                err(
                    "renderer.open-field",
                    format!("`{}` has no field `{field}` naming a file to open", n.ty),
                );
            }
        }
        if let Some(field) = &n.container {
            let is_bool = |f: &&pw_core::registry::FieldDecl| {
                &f.name == field && f.ty == pw_core::registry::FieldType::Bool
            };
            if !matching(&n.ty)
                .into_iter()
                .any(|t| reg.fields(t).iter().any(is_bool))
            {
                err(
                    "renderer.container-field",
                    format!("`{}` has no bool field `{field}`", n.ty),
                );
            }
        }
        let has_code = |t: &str| reg.field_for(t, FieldRole::Code).is_some();
        if n.code && !matching(&n.ty).into_iter().any(has_code) {
            err(
                "renderer.code-claim",
                format!("`{}` has no field with the `code` role", n.ty),
            );
        }
        if n.code && p.code.is_none() {
            err(
                "renderer.code-claim",
                format!("`{}` draws code, and the profile has no `code` rules", n.ty),
            );
        }
        for label in n.related.iter().filter(|l| links(&n.ty, l).is_empty()) {
            err(
                "renderer.link-declared",
                format!("`{}` has no link `{label}`", n.ty),
            );
        }
        for label in &n.related_incoming {
            let points_here = reg.types().any(|t| {
                reg.link(&t.id, label).is_some_and(|l| {
                    matching(&n.ty)
                        .into_iter()
                        .any(|m| l.targets.iter().any(|target| reg.matches(m, target)))
                })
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
                    let found = links(ty, label);
                    if found.is_empty() {
                        err(
                            "renderer.link-declared",
                            format!("`{ty}` has no link `{label}`"),
                        );
                    }
                    if found.iter().any(|l| l.cardinality != Cardinality::One) {
                        err(
                            "renderer.edge-ends-single",
                            format!("`{ty}.{label}` must have cardinality `one` to be an edge end"),
                        );
                    }
                }
            }
            EdgeRule::Link {
                source,
                link: label,
            } if !unknown.contains(source.as_str()) => {
                if links(source, label).is_empty() {
                    err(
                        "renderer.link-declared",
                        format!("`{source}` has no link `{label}`"),
                    );
                }
            }
            EdgeRule::Crossing { ty } if !unknown.contains(ty.as_str()) => {
                // Something it reaches is a crossing (`*`: every crossing).
                if !reg
                    .types()
                    .any(|t| reg.matches(&t.id, ty) && reg.crossing(&t.id).is_some())
                {
                    err(
                        "renderer.edge-crossing",
                        format!("nothing `{ty}` matches declares `sides` and `via` crossing links"),
                    );
                }
            }
            _ => {}
        }
    }
    d
}

/// Nif Kit `admits(header, coverage)`: `full` when the ACF holds a block of an admitted type.
pub fn admits(qualified: &str, p: &RenderProfile, acf: &PwDocument, reg: &Registry) -> Admission {
    let hit = p.admits.is_empty()
        || acf.blocks().any(|b| {
            p.admits
                .iter()
                .any(|t| reg.matches_block(b.ty, b.template, t))
        });
    Admission {
        profile: qualified.to_owned(),
        plugin: p.plugin.clone(),
        admits: if hit { "full" } else { "none" },
        reason: (!hit).then(|| format!("no block is one of {:?}", p.admits)),
    }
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
    acf: &PwDocument,
    reg: &Registry,
    profile: &RenderProfile,
    id: &str,
) -> Option<Related> {
    let b = acf.blocks().find(|b| b.id == id)?;
    let rule = profile
        .nodes
        .iter()
        .find(|r| reg.matches_block(b.ty, b.template, &r.ty))?;
    if rule.related.is_empty() && rule.related_incoming.is_empty() {
        return None;
    }
    let outgoing = rule
        .related
        .iter()
        .map(|l| {
            (
                l.clone(),
                b.links.get(l).map(|t| t.to_vec()).unwrap_or_default(),
            )
        })
        .collect();
    let incoming = rule
        .related_incoming
        .iter()
        .map(|l| {
            let from = acf
                .blocks()
                .filter(|o| o.links.get(l).is_some_and(|ts| ts.iter().any(|t| t == id)))
                .map(|o| o.id.to_owned())
                .collect();
            (l.clone(), from)
        })
        .collect();
    Some(Related { outgoing, incoming })
}

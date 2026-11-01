//! The render plugins, one module each. Their ids form one registry,
//! [`pw_plugins::render::RenderPluginId`]; [`crate::plugin`] maps each to its implementation.

pub mod block_graph;
pub mod knowledge_graph;

/// Ideal distance between connected nodes (`k` in Fruchterman–Reingold).
pub(crate) const SPACING: f32 = 120.0;

//! The built-in render plugins, one module each, registered in the master registry by the
//! plugins that own them (`pw-host`, ADR 0017).

pub mod block_graph;
pub mod knowledge_graph;
pub mod text;

/// Ideal distance between connected nodes (`k` in Fruchterman–Reingold).
pub(crate) const SPACING: f32 = 120.0;

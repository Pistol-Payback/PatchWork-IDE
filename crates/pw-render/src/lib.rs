//! Render window core, native Rust (ADR 0004). Contract: `docs/contracts/renderer.md`.
//!
//! - [`scene`]: ACF + render profile + focus → the nodes, lifted edges and breadcrumb
//!   the window shows. Everything a TypeScript render plugin did in Nif Kit, minus drawing.
//! - [`RenderPlugin`]: a render plugin lays out a scene; [`plugins`] holds one module per
//!   plugin, and [`plugin`] maps each id of the one registry
//!   ([`pw_plugins::render::RenderPluginId`]) to its implementation.
//! - [`view`], [`sim`] and (feature `gpu`) [`gpu`]: drawing, the live simulation and wgpu.

#[cfg(feature = "gpu")]
pub mod gpu;
pub mod plugins;
pub mod scene;
pub mod sim;
pub mod view;

use pw_plugins::render::RenderPluginId;
use scene::{Point, Scene};

pub use plugins::block_graph::BlockGraph;
pub use plugins::knowledge_graph::KnowledgeGraph;

/// A built-in render plugin (Nif Kit `RenderPlugin`, API [`pw_plugins::render::RENDER_PLUGIN_API`]).
pub trait RenderPlugin {
    /// `<name>@<version>`, as named by render profiles.
    fn id(&self) -> &'static str;
    /// Node positions in scene units, one per `scene.nodes` entry, deterministic for a scene.
    fn layout(&self, scene: &Scene) -> Vec<Point>;
    /// Parameters of a live force simulation the render window keeps running (nodes move,
    /// settle and follow drags), or `None` for a fixed layout whose nodes can only be dragged.
    fn live(&self) -> Option<sim::Params> {
        None
    }
}

/// The implementation of each registered render plugin. Exhaustive: a plugin added to
/// [`RenderPluginId`] without an implementation here does not compile.
pub fn plugin(id: RenderPluginId) -> Box<dyn RenderPlugin> {
    match id {
        RenderPluginId::BlockGraph => Box::new(BlockGraph),
        RenderPluginId::KnowledgeGraph => Box::new(KnowledgeGraph::default()),
    }
}

/// The render plugin a profile names (`knowledge-graph@1`), if this build has it.
pub fn builtin(id: &str) -> Option<Box<dyn RenderPlugin>> {
    RenderPluginId::parse(id).map(plugin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registered_plugin_answers_to_its_id() {
        for id in RenderPluginId::ALL {
            assert_eq!(plugin(id).id(), id.id());
            assert_eq!(builtin(id.id()).map(|p| p.id()), Some(id.id()));
        }
        assert!(builtin("nope@1").is_none());
    }
}

//! Render window core, native Rust (ADR 0004). Contract: `docs/contracts/renderer.md`.
//!
//! - [`scene`]: ACF + render profile + focus → the nodes, lifted edges and breadcrumb
//!   the window shows. Everything a TypeScript render plugin did in Nif Kit, minus drawing.
//! - [`RenderPlugin`]: a render plugin lays out a scene; [`plugins`] holds one module per
//!   built-in plugin. They are registered — with the file types they open — in the master
//!   registry (`pw-host`, ADR 0017), which is where profiles find them.
//! - [`view`], [`sim`] and (feature `gpu`) [`gpu`]: drawing, the live simulation and wgpu.

#[cfg(feature = "gpu")]
pub mod gpu;
pub mod plugins;
pub mod scene;
pub mod sim;
pub mod view;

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

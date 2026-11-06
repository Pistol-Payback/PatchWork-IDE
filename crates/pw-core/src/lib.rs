//! PatchWork block engine.
//!
//! - [`registry`]: block types are data, declared by plugins in block type packs; the core only
//!   ships the abstract base types (`core-blocks.json`).
//! - [`acf`]: ACF files — any concept mapped into a block tree — validated against a
//!   registry.
//! - [`present`]: how a block reads, from the registry alone: the one answer the render plugins,
//!   the CLI, MCP and scripts all use.
//!
//! Nothing here knows a concept type by name. The architecture plugin's System/Stitch rules
//! are pack data (typed targets, required links, distinct links, forward-tree acyclicity) and
//! are modelled in `proofs/PatchWorkProofs/SystemGraph.lean`.

#![deny(unsafe_code)]

pub mod acf;
pub mod document;
pub mod edit;
pub mod encoding;
pub mod layout;
pub mod ledger;
pub mod present;
pub mod registry;
#[allow(unsafe_code)]
pub mod shared;
pub mod strings;
pub mod synthetic;
pub mod traversal;
pub mod view;

#[cfg(test)]
mod templates_tests;

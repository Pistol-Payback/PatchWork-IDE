//! PatchWork Rust language pack (ADR 0006): `cut` and `build` over the pack protocol.

pub mod build;
pub mod cargo;
pub mod cut;
#[cfg(test)]
mod primitives;
pub mod rpc;
pub mod scip;
pub mod templates;

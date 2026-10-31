//! Workspace store (`sys.workspace`, contract `docs/contracts/workspace-store.md`).
//!
//! - [`workspace`]: Work Space definitions (Nif Kit Work Spaces): named sets of folder roots from
//!   anywhere on disk, each **primary** (the code being built) or **reference** (read-only
//!   material, e.g. the cloned research projects). ADR 0007.
//! - [`search`]: bounded path and content search across a Work Space's roots — one query over a
//!   project and all its reference material, for people and agents.
//!
//! The revisioned, content-addressed source store (Phase 1) builds on these.

pub mod search;
pub mod workspace;

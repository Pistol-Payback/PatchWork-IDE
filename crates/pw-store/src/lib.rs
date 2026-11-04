//! Workspace store (`sys.workspace`, contract `docs/contracts/workspace-store.md`).
//!
//! - [`workspace`]: Work Space definitions (Nif Kit Work Spaces): named sets of folder roots from
//!   anywhere on disk, each **primary** (the code being built) or **reference** (read-only
//!   material, e.g. the cloned research projects). ADR 0007.
//! - [`search`]: bounded path and content search across a Work Space's roots — one query over a
//!   project and all its reference material, for people and agents.
//! - [`files`]: read and save text files for the editor, with a content base so a save never
//!   overwrites a change made elsewhere; reference roots are read-only.
//!
//! - [`prefs`], [`script_categories`], [`backups`]: this copy's data folder — preferences, the
//!   user's script categories and autosave backups.
//!
//! The revisioned, content-addressed source store (Phase 1) builds on these.

pub mod backups;
pub mod changes;
pub mod console;
pub mod files;
pub mod influence;
pub mod mount;
pub mod prefs;
pub mod script_categories;
pub mod search;
pub mod siblings;
pub mod transfer;
pub mod workspace;

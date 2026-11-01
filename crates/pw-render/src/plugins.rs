//! The render plugins built into PatchWork: only the text viewer (`text@1`), which every file
//! has. The others are plugins' own code in their plugin folders (ADR 0017), registered in the
//! master registry.

pub mod text;

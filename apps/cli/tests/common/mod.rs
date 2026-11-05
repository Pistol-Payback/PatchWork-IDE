//! The Rust pack for tests that run the CLI on real code: the program, built beside it from the
//! sibling patchwork-rust repository (ADR 0025: PatchWork's tests may run a plugin; production
//! code never links one). No store is involved: `PW_LANGUAGE_PACK` names it, as a developer running
//! a pack by hand would. A sibling that can't be reached fails the test, never passes it on less.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// The Rust plugin's folder: its templates say which items are tests.
#[allow(dead_code)] // Not every test binary needs it.
pub fn rust_plugin() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|d| d.join("Plugins/patchwork-rust"))
        .find(|p| p.join("plugin.json").is_file())
        .expect("the Work Space's patchwork-rust root is above this repository")
}

pub fn pack_program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        // From the nearest folder above, so a worktree beneath the repository finds it too.
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .map(|d| d.join("Plugins/patchwork-rust/Cargo.toml"))
            .find(|m| m.is_file())
            .expect("the Work Space's patchwork-rust root is above this repository");
        let debug = Path::new(env!("CARGO_BIN_EXE_patchwork"))
            .parent()
            .expect("a target folder");
        let target = debug.parent().expect("a target folder");
        let built = Command::new(env!("CARGO"))
            .args(["build", "-q", "--locked", "--offline", "-p", "pw-pack-rust"])
            .arg("--manifest-path")
            .arg(&manifest)
            .env("CARGO_TARGET_DIR", target)
            .status()
            .expect("cargo runs");
        assert!(built.success(), "the Rust pack builds");
        debug.join(format!("pw-pack-rust{}", std::env::consts::EXE_SUFFIX))
    })
}

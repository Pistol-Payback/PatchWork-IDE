//! The Rust pack for tests that run the CLI on real code: the program, built beside it from the
//! sibling patchwork-rust repository (ADR 0025: PatchWork's tests may run a plugin; production
//! code never links one). No store is involved: `PW_LANGUAGE_PACK` names it, as a developer running
//! a pack by hand would. A sibling that can't be reached fails the test, never passes it on less.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub fn pack_program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../Plugins/patchwork-rust/Cargo.toml");
        assert!(
            manifest.is_file(),
            "the Work Space's patchwork-rust root is beside this repository: {}",
            manifest.display()
        );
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

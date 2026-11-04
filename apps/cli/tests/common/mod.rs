//! The Rust pack for tests that run the CLI: the program, built beside it. No store is involved:
//! `PW_LANGUAGE_PACK` names it, as a developer running a pack by hand would.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub fn pack_program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let built = Command::new(env!("CARGO"))
            .args(["build", "-q", "--locked", "--offline", "-p", "pw-pack-rust"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .status()
            .expect("cargo runs");
        assert!(built.success(), "the Rust pack builds");
        Path::new(env!("CARGO_BIN_EXE_patchwork"))
            .with_file_name(format!("pw-pack-rust{}", std::env::consts::EXE_SUFFIX))
    })
}

//! The pack's source identity (ADR 0021 decision 3): a digest of its own sources, its manifest
//! and the workspace lock file (its dependencies' exact versions), reported by
//! `initialize`, so facts cut by an older build of the pack are never taken as current.

use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=blocks.json");
    // The workspace's lock file: a dependency bumped through it alone is another build.
    println!("cargo:rerun-if-changed=../../Cargo.lock");
    let mut files: Vec<_> = std::fs::read_dir(Path::new("src"))
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    files.push(Path::new("Cargo.toml").to_path_buf());
    files.push(Path::new("blocks.json").to_path_buf());
    files.push(Path::new("../../Cargo.lock").to_path_buf());
    files.sort();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for f in &files {
        let name = f.to_string_lossy().replace('\\', "/");
        let bytes = std::fs::read(f).unwrap_or_default();
        for b in name.bytes().chain([0]).chain(bytes).chain([0]) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    println!("cargo:rustc-env=PW_PACK_SOURCE={h:016x}");
}

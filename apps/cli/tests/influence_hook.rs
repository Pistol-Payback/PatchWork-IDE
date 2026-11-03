//! `patchwork influence-hook` (ADR 0022 D10 layer 3): it stops a write to a file with undecided
//! proposals from anywhere inside the Work Space, and fails closed when it can't tell.

use serde_json::json;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn patchwork(cwd: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_patchwork"))
        .args(args)
        .current_dir(cwd)
        .env("PW_CALLER", "user:pat")
        .env("PW_DATA_DIR", cwd.join("data"))
        .output()
        .unwrap()
}

fn hook(cwd: &Path, file: &Path) -> i32 {
    hook_with(cwd, json!({ "file_path": file }))
}

fn hook_with(cwd: &Path, tool: serde_json::Value) -> i32 {
    let mut c = Command::new(env!("CARGO_BIN_EXE_patchwork"))
        .arg("influence-hook")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let event = json!({ "cwd": cwd, "tool_input": tool });
    c.stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    c.wait().unwrap().code().unwrap()
}

#[test]
fn the_hook_holds_from_a_subfolder_and_fails_closed() {
    let dir = std::env::temp_dir().join(format!("pw-hook-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src/deep")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), "fn a() {}\n").unwrap();
    let out = patchwork(&dir, &["workspace", "--init", "--name", "Hook"]);
    assert!(out.status.success(), "{out:?}");
    let file = dir.join("src/lib.rs");
    let elsewhere = dir.join("src/other.rs");
    std::fs::write(&elsewhere, "\n").unwrap();
    assert_eq!(hook(&dir, &file), 0, "nothing pending");
    let out = patchwork(
        &dir,
        &[
            "call",
            "influence:propose",
            "--arg",
            "file=src/lib.rs",
            "--arg",
            "lines=1-1",
            "--arg",
            "text=fn b() {}",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(hook(&dir, &file), 2, "from the Work Space's own folder");
    assert_eq!(hook(&dir.join("src/deep"), &file), 2, "and from below it");
    assert_eq!(hook(&dir.join("src/deep"), &elsewhere), 0, "another file");
    // Codex reports an edit as an `apply_patch` in `command`, with paths from the cwd.
    let patch =
        |f: &str| format!("*** Begin Patch\n*** Update File: {f}\n@@\n-a\n+b\n*** End Patch\n");
    assert_eq!(
        hook_with(&dir, json!({ "command": patch("src/lib.rs") })),
        2
    );
    assert_eq!(
        hook_with(&dir, json!({ "command": patch("src/other.rs") })),
        0
    );
    assert_eq!(
        hook_with(&dir, json!({ "command": "ls -la" })),
        0,
        "a shell command"
    );
    // An ACF is never edited directly.
    let acf = dir.join("architecture/workspace.acf");
    assert_eq!(hook(&dir, &acf), 2);
    assert_eq!(
        hook_with(
            &dir,
            json!({ "command": patch("architecture/workspace.acf") })
        ),
        2
    );
    // An edits ACF that has gone missing, and a broken definition, say nothing about what is
    // pending: both stop the write.
    let edits = dir.join("architecture/workspace.edits.acf");
    std::fs::rename(&edits, dir.join("moved.acf")).unwrap();
    assert_eq!(
        hook(&dir.join("src/deep"), &elsewhere),
        2,
        "edits ACF missing"
    );
    std::fs::rename(dir.join("moved.acf"), &edits).unwrap();
    std::fs::write(dir.join("patchwork.workspace.json"), "{ not json").unwrap();
    assert_eq!(hook(&dir, &elsewhere), 2, "unreadable definition");
    let _ = std::fs::remove_dir_all(&dir);
}

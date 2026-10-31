//! Code graph indexer (`sys.index`, ADR 0006): hosts language packs over the pack protocol and
//! turns their output into **facts** about a primary root: build units, entities (items with
//! spans and fingerprints), references and the pack's declared limits. Nothing here knows Rust;
//! a pack does. Without a pack the facts are absent and callers fall back to the syntax tier
//! in `pw_isolate::code` (whole files, manifest lines), saying so.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub start_line: u32,
    pub end_line: u32,
    pub start_byte: usize,
    pub end_byte: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Entity {
    pub file: String,
    pub krate: String,
    pub path: String,
    pub name: String,
    pub kind: String,
    pub span: Span,
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    pub public: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub file: String,
    pub line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub kind: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UnitTarget {
    pub kind: Vec<String>,
    pub name: String,
    pub krate: String,
    pub src: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Dep {
    pub package: String,
    pub name: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub optional: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Unit {
    pub package: String,
    pub version: String,
    pub manifest: String,
    pub dir: String,
    pub workspace: String,
    pub targets: Vec<UnitTarget>,
    pub deps: Vec<Dep>,
}

/// What a pack reported about a primary root.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Facts {
    /// `rust 0.1.0 (syntax)`: which pack, version and analysis tier produced these.
    #[serde(default)]
    pub pack: String,
    pub units: Vec<Unit>,
    pub entities: Vec<Entity>,
    pub references: Vec<Reference>,
    pub files: Vec<String>,
    pub unsupported: Vec<String>,
    pub problems: Vec<String>,
}

impl Facts {
    /// The entity a qualified path names, following re-exports (bounded).
    pub fn entity(&self, path: &str) -> Option<&Entity> {
        let mut p = path.to_owned();
        for _ in 0..8 {
            let e = self.entities.iter().find(|e| e.path == p)?;
            match (&e.kind[..], &e.target) {
                ("reexport", Some(t)) => p = t.clone(),
                _ => return Some(e),
            }
        }
        None
    }
}

/// Where a persistent name (an item selector or a Stitch symbol) was bound in a snapshot:
/// remembered so the next snapshot can say a name was lost and suggest candidates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub path: String,
    pub file: String,
    pub line: u32,
    pub kind: String,
    pub fingerprint: String,
}

/// `.patchwork/index/bindings.json` under a primary root.
pub fn bindings_path(root: &Path) -> PathBuf {
    root.join(".patchwork/index/bindings.json")
}

/// The bindings saved by the last snapshot (empty when none).
pub fn load_bindings(root: &Path) -> std::collections::BTreeMap<String, Binding> {
    std::fs::read_to_string(bindings_path(root))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Remember this snapshot's bindings, keeping names that are lost now (so a later snapshot can
/// still offer candidates for them).
pub fn save_bindings(
    root: &Path,
    current: &std::collections::BTreeMap<String, Binding>,
    lost: &[String],
) -> Result<(), String> {
    let mut all = load_bindings(root);
    all.retain(|k, _| lost.contains(k));
    all.extend(current.iter().map(|(k, v)| (k.clone(), v.clone())));
    let path = bindings_path(root);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// A connection to a language pack.
pub trait Transport {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String>;
}

/// A pack running as a child process (the normal case: packs are native packages).
pub struct ProcessPack {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next: u64,
}

impl ProcessPack {
    pub fn spawn(exe: &Path) -> Result<ProcessPack, String> {
        let mut child = Command::new(exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{}: {e}", exe.display()))?;
        let stdin = child.stdin.take().ok_or("pack: no stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("pack: no stdout")?);
        Ok(ProcessPack {
            child,
            stdin,
            stdout,
            next: 1,
        })
    }
}

impl Drop for ProcessPack {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Transport for ProcessPack {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        let req = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(self.stdin, "{req}").map_err(|e| format!("pack: {e}"))?;
        self.stdin.flush().map_err(|e| format!("pack: {e}"))?;
        let mut line = String::new();
        self.stdout
            .read_line(&mut line)
            .map_err(|e| format!("pack: {e}"))?;
        let resp: Value = serde_json::from_str(&line).map_err(|e| format!("pack response: {e}"))?;
        if resp["id"] != json!(id) {
            return Err(format!("pack answered request {} for {id}", resp["id"]));
        }
        match resp.get("error") {
            Some(err) => Err(err["message"].as_str().unwrap_or("pack error").to_owned()),
            None => Ok(resp["result"].clone()),
        }
    }
}

/// Ask a pack for the facts of `root`, given its files (root-relative).
pub fn index(pack: &mut dyn Transport, root: &Path, files: &[String]) -> Result<Facts, String> {
    let info = pack.call("initialize", json!({}))?;
    let mut facts: Facts =
        serde_json::from_value(pack.call("cut", json!({ "root": root, "files": files }))?)
            .map_err(|e| format!("pack cut result: {e}"))?;
    facts.pack = format!(
        "{} {} ({})",
        info["name"].as_str().unwrap_or("?"),
        info["version"].as_str().unwrap_or("?"),
        info["capabilities"]["cut"]["tier"].as_str().unwrap_or("?")
    );
    Ok(facts)
}

/// A built-in pack: its protocol handler called in process (the same JSON requests and
/// responses as a pack process, without the process).
pub struct InProcess(pub fn(&Value) -> Value);

impl Transport for InProcess {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let r = (self.0)(&json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }));
        match r.get("error") {
            Some(e) => Err(e["message"].as_str().unwrap_or("pack error").to_owned()),
            None => Ok(r["result"].clone()),
        }
    }
}

/// Facts from the Rust pack: an external pack process when `PW_PACK_RUST` names one, else the
/// built-in pack in process.
pub fn rust_facts(root: &Path, files: &[String]) -> Result<Facts, String> {
    match std::env::var_os("PW_PACK_RUST").map(PathBuf::from) {
        Some(exe) => index(&mut ProcessPack::spawn(&exe)?, root, files),
        None => index(&mut InProcess(pw_pack_rust::rpc::handle), root, files),
    }
}

/// The Rust pack's `initialize` answer: name, version, protocol and declared capabilities.
pub fn rust_capabilities() -> Result<Value, String> {
    match std::env::var_os("PW_PACK_RUST").map(PathBuf::from) {
        Some(exe) => ProcessPack::spawn(&exe)?.call("initialize", json!({})),
        None => InProcess(pw_pack_rust::rpc::handle).call("initialize", json!({})),
    }
}

/// Ask the Rust pack to plan an isolated build (`build` method): it writes a projection and
/// returns the commands to run and every limit it met.
pub fn rust_build(root: &Path, files: &[String], plan: Value) -> Result<Value, String> {
    let params = json!({ "root": root, "files": files, "plan": plan });
    match std::env::var_os("PW_PACK_RUST").map(PathBuf::from) {
        Some(exe) => ProcessPack::spawn(&exe)?.call("build", params),
        None => InProcess(pw_pack_rust::rpc::handle).call("build", params),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_follow_reexports_and_carry_the_pack_tier() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let facts = index(
            &mut InProcess(pw_pack_rust::rpc::handle),
            &root,
            &["Cargo.toml".into()],
        )
        .unwrap();
        assert!(facts.pack.starts_with("rust ") && facts.pack.ends_with("(syntax)"));
        let parse = facts.entity("pw_serve::parse_request").unwrap();
        assert_eq!(
            (parse.path.as_str(), parse.kind.as_str()),
            ("pw_serve::http::parse_request", "fn")
        );
        assert_eq!(parse.file, "crates/pw-serve/src/http.rs");
        assert!(facts.entity("pw_isolate::plan").is_some());
        assert!(facts.units.iter().any(|u| u.package == "pw-index"));
    }
}

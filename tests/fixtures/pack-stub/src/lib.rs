//! A language pack that knows no language (see `README.md`): `cut` answers with the facts its
//! fixtures spell out. `handle` is the protocol, for a test to hand to `pw_index::pack`.

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::{json, Value};

const MANIFEST: &str = "stub.unit";

#[derive(Deserialize)]
struct Template {
    id: String,
    base: String,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
struct Pack {
    namespace: String,
    templates: Vec<Template>,
}

fn table() -> &'static (String, BTreeMap<String, Template>) {
    static TABLE: OnceLock<(String, BTreeMap<String, Template>)> = OnceLock::new();
    TABLE.get_or_init(|| {
        let p: Pack = serde_json::from_str(include_str!("../blocks.json")).expect("blocks.json");
        let by_id = p.templates.into_iter().map(|t| (t.id.clone(), t)).collect();
        (p.namespace, by_id)
    })
}

fn capabilities() -> Value {
    let (ns, by_id) = table();
    let entities: Vec<String> = by_id.keys().map(|id| format!("{ns}.{id}")).collect();
    json!({
        "name": "stub",
        "plugin": "pack-stub",
        "version": env!("CARGO_PKG_VERSION"),
        "protocol": 1,
        "source": "stub",
        "tools": [],
        "predicates": {
            "entity": "code.entity",
            "reference": "code.reference",
            "unit": "code.unit",
            "limit": "code.limit",
            "segment": "code.segment"
        },
        "inputs": { "names": [MANIFEST], "suffixes": [".stub"], "sources": [".stub"] },
        "languages": ["stub"],
        "capabilities": {
            "cut": {
                "tier": "syntax",
                "entities": entities,
                "references": ["call", "macro", "type", "path", "use"],
                "unresolved": ["what a fixture spells as `?kind:text`"],
                "buildUnits": "`stub.unit` files"
            }
        }
    })
}

/// `package`'s crate: what paths start with.
fn krate(package: &str) -> String {
    package.replace('-', "_")
}

/// The unit a manifest declares, if it declares one.
fn unit(manifest: &str, text: &str) -> Option<Value> {
    let package = text
        .lines()
        .find_map(|l| l.strip_prefix("package "))?
        .trim();
    let deps: Vec<Value> = text
        .lines()
        .filter_map(|l| l.strip_prefix("dep "))
        .map(|d| json!({ "package": d.trim(), "name": d.trim(), "kind": "normal", "optional": false }))
        .collect();
    let dir = manifest
        .strip_suffix(MANIFEST)
        .unwrap_or("")
        .trim_end_matches('/');
    let src = if dir.is_empty() {
        "src/lib.stub".to_owned()
    } else {
        format!("{dir}/src/lib.stub")
    };
    Some(json!({
        "package": package,
        "version": "0.1.0",
        "manifest": manifest,
        "dir": dir,
        "workspace": "",
        "targets": [{ "kind": ["lib"], "name": krate(package), "krate": krate(package), "src": src }],
        "deps": deps,
    }))
}

#[derive(Default)]
struct Cut {
    entities: Vec<Value>,
    references: Vec<Value>,
    files: Vec<String>,
    unsupported: Vec<String>,
    limits: Vec<Value>,
}

impl Cut {
    fn limit(&mut self, file: &str, problem: bool, text: String) {
        if !problem {
            self.unsupported.push(text.clone());
        }
        self.limits
            .push(json!({ "problem": problem, "file": file, "text": text }));
    }

    /// `word`s of the form `kind:path` and `?kind:text`; anything else is only fingerprint.
    fn references(&mut self, file: &str, line: usize, from: Option<&str>, words: &[&str]) {
        for w in words {
            let (resolved, w) = match w.strip_prefix('?') {
                Some(w) => (false, w),
                None => (true, *w),
            };
            let Some((kind, text)) = w.split_once(':') else {
                continue;
            };
            let mut r = json!({ "file": file, "line": line, "kind": kind, "text": text });
            if let Some(from) = from {
                r["from"] = json!(from);
            }
            if resolved {
                r["resolved"] = json!(text);
            }
            self.references.push(r);
        }
    }

    /// One file, and the files it reaches.
    fn walk(&mut self, root: &Path, krate: &str, start: &str) {
        let mut queue = VecDeque::from([start.to_owned()]);
        while let Some(file) = queue.pop_front() {
            if self.files.contains(&file) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(root.join(&file)) else {
                self.limit(&file, false, format!("{file}: unreadable"));
                continue;
            };
            self.files.push(file.clone());
            let mut byte = 0;
            for (i, line) in text.lines().enumerate() {
                let words: Vec<&str> = line.split_whitespace().collect();
                let end = byte + line.len();
                match words.as_slice() {
                    [] => {}
                    ["ref", rest @ ..] => self.references(&file, i + 1, None, rest),
                    ["reach", to] => queue.push_back((*to).to_owned()),
                    ["limit", rest @ ..] => {
                        self.limit(&file, false, format!("{file}: {}", rest.join(" ")))
                    }
                    [template, name, rest @ ..] => {
                        let path = format!("{krate}::{name}");
                        self.item(&file, krate, i + 1, (byte, end), template, name, rest);
                        self.references(&file, i + 1, Some(&path), rest);
                    }
                    _ => self.limit(&file, false, format!("{file}: line {}", i + 1)),
                }
                byte = end + 1;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn item(
        &mut self,
        file: &str,
        krate: &str,
        line: usize,
        bytes: (usize, usize),
        template: &str,
        name: &str,
        rest: &[&str],
    ) {
        let (ns, by_id) = table();
        let Some(t) = by_id.get(template) else {
            return self.limit(file, false, format!("{file}: no template `{template}`"));
        };
        let path = format!("{krate}::{name}");
        let mut e = json!({
            "file": file,
            "krate": krate,
            "path": path,
            "name": name.rsplit("::").next().unwrap_or(name),
            "template": format!("{ns}.{}", t.id),
            "base": t.base,
            "tags": t.tags,
            "span": { "startLine": line, "endLine": line, "startByte": bytes.0, "endByte": bytes.1 },
            "fingerprint": format!("{template} {}", rest.join(" ")),
            "public": true,
        });
        if t.tags.iter().any(|tag| tag == "code.method") {
            if let Some((parent, _)) = path.rsplit_once("::") {
                e["parent"] = json!(parent);
            }
        }
        self.entities.push(e);
    }
}

fn unit_owns(unit: &Value, file: &str) -> bool {
    let dir = unit["dir"].as_str().unwrap_or("");
    dir.is_empty() || file.strip_prefix(dir).is_some_and(|f| f.starts_with('/'))
}

fn cut(params: &Value) -> Result<Value, String> {
    let root = Path::new(params["root"].as_str().ok_or("cut: missing `root`")?);
    let mut problems = Vec::new();
    let mut out = Cut::default();
    let units: Vec<Value> = match params["units"].as_array() {
        Some(u) => u.clone(),
        None => params["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|f| *f == MANIFEST || f.ends_with("/stub.unit"))
            .filter_map(|m| match std::fs::read_to_string(root.join(m)) {
                Ok(text) => unit(m, &text),
                Err(e) => {
                    let text = format!("{m}: {e}");
                    out.limit(m, true, text.clone());
                    problems.push(text);
                    None
                }
            })
            .collect(),
    };
    let changed: Option<Vec<&str>> = params["changed"]
        .as_array()
        .map(|c| c.iter().filter_map(Value::as_str).collect());
    let selected: Vec<&Value> = units
        .iter()
        .filter(|u| {
            changed
                .as_ref()
                .is_none_or(|c| c.iter().any(|f| unit_owns(u, f)))
        })
        .collect();
    for u in &selected {
        let target = &u["targets"][0];
        let (krate, src) = (target["krate"].as_str(), target["src"].as_str());
        out.walk(root, krate.unwrap_or(""), src.unwrap_or(""));
    }
    out.files.sort();
    Ok(json!({
        "cutUnits": changed.map(|_| selected.iter().map(|u| u["dir"].clone()).collect::<Vec<_>>()),
        "units": units,
        "entities": out.entities,
        "references": out.references,
        "files": out.files,
        "unsupported": out.unsupported,
        "limits": out.limits,
        "problems": problems,
    }))
}

/// `tree`: the fixtures have nothing to rewrite. A `tree.fail` file at the top of a held root is a
/// tree that doesn't stand on its own, for a test of what the host does then.
fn tree(params: &Value) -> Result<Value, String> {
    let top = Path::new(params["top"].as_str().ok_or("tree: missing `top`")?);
    let dirs = params["roots"].as_array().cloned().unwrap_or_default();
    let problems: Vec<String> = dirs
        .iter()
        .filter_map(|r| {
            std::fs::read_to_string(top.join(r["dir"].as_str()?).join("tree.fail")).ok()
        })
        .collect();
    Ok(json!({ "rewritten": [], "dropped": [], "outside": [], "problems": problems }))
}

/// Answer one request.
pub fn handle(request: &Value) -> Value {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let result = match request["method"].as_str() {
        Some("initialize") => Ok(capabilities()),
        Some("cut") => cut(&params),
        Some("tree") => tree(&params),
        Some(m) => Err(format!("unknown method `{m}`")),
        None => Err("missing `method`".into()),
    };
    match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": e } }),
    }
}

//! The `symbols` capability (language-packs §3, phase L2): what `rust-analyzer scip` says calls
//! resolve to, at the semantic tier. Syntax can't name a receiver's type; rust-analyzer can.
//!
//! It reports and stores nothing: the caller decides what to do with the answer. Running it compiles
//! the Work Space's build scripts and proc macros, so a host treats it as executing code. The
//! `CARGO_TARGET_DIR` is the caller's, so it never contends with a build.
//!
//! SCIP is a protobuf file. Only three messages are read, so this decodes them directly rather than
//! taking a code generator for a format this small: `Index.documents` (2), `Document.relative_path`
//! (1) and `occurrences` (2), `Occurrence.range` (1), `symbol` (2) and `symbol_roles` (3).

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const TOOL: &str = "rust-analyzer";
/// How long one root may take.
const MAX_RUN: Duration = Duration::from_secs(30 * 60);
/// Largest index read.
const MAX_INDEX_BYTES: u64 = 1024 * 1024 * 1024;
/// Most references reported for one root.
const MAX_REFERENCES: usize = 1_000_000;
/// `SymbolRole.Definition`.
const DEFINITION: u64 = 1;
/// Crates that are never a Work Space's: said once, not listed row by row.
const LANGUAGE: &[&str] = &["std", "core", "alloc", "proc_macro", "test"];

/// One occurrence of a global symbol.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Occurrence {
    line: u32,
    column: u32,
    symbol: String,
    roles: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Document {
    path: String,
    occurrences: Vec<Occurrence>,
}

fn varint(b: &[u8], at: &mut usize) -> Result<u64, String> {
    let (mut v, mut shift) = (0u64, 0u32);
    loop {
        let c = *b.get(*at).ok_or("SCIP: a number runs off the end")?;
        *at += 1;
        v |= u64::from(c & 127).checked_shl(shift).unwrap_or(0);
        if c < 128 {
            return Ok(v);
        }
        shift += 7;
        if shift > 63 {
            return Err("SCIP: a number is too long".into());
        }
    }
}

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

/// Each field of a message: `(number, value)`.
fn fields(b: &[u8], mut each: impl FnMut(u64, Field) -> Result<(), String>) -> Result<(), String> {
    let mut at = 0;
    while at < b.len() {
        let key = varint(b, &mut at)?;
        let field = match key & 7 {
            0 => Field::Number(varint(b, &mut at)?),
            1 | 5 => {
                let n = if key & 7 == 1 { 8 } else { 4 };
                let end = at.checked_add(n).filter(|e| *e <= b.len());
                let end = end.ok_or("SCIP: a fixed field runs off the end")?;
                let v = Field::Bytes(&b[at..end]);
                at = end;
                v
            }
            2 => {
                let n = usize::try_from(varint(b, &mut at)?).map_err(|e| e.to_string())?;
                let end = at.checked_add(n).filter(|e| *e <= b.len());
                let end = end.ok_or("SCIP: a field runs off the end")?;
                let v = Field::Bytes(&b[at..end]);
                at = end;
                v
            }
            w => return Err(format!("SCIP: unknown wire type {w}")),
        };
        each(key >> 3, field)?;
    }
    Ok(())
}

fn occurrence(b: &[u8]) -> Result<Occurrence, String> {
    let mut range = Vec::new();
    let mut o = Occurrence {
        line: 0,
        column: 0,
        symbol: String::new(),
        roles: 0,
    };
    fields(b, |n, f| {
        match (n, f) {
            (1, Field::Number(v)) => range.push(v),
            (1, Field::Bytes(packed)) => {
                let mut at = 0;
                while at < packed.len() {
                    range.push(varint(packed, &mut at)?);
                }
            }
            (2, Field::Bytes(s)) => o.symbol = String::from_utf8_lossy(s).into_owned(),
            (3, Field::Number(v)) => o.roles = v,
            _ => {}
        }
        Ok(())
    })?;
    o.line = range.first().copied().unwrap_or(0) as u32 + 1;
    o.column = range.get(1).copied().unwrap_or(0) as u32 + 1;
    Ok(o)
}

fn document(b: &[u8]) -> Result<Document, String> {
    let mut d = Document {
        path: String::new(),
        occurrences: Vec::new(),
    };
    fields(b, |n, f| {
        match (n, f) {
            (1, Field::Bytes(s)) => {
                d.path = String::from_utf8_lossy(s).replace('\\', "/");
            }
            (2, Field::Bytes(o)) => d.occurrences.push(occurrence(o)?),
            _ => {}
        }
        Ok(())
    })?;
    Ok(d)
}

fn index(b: &[u8]) -> Result<Vec<Document>, String> {
    let mut docs = Vec::new();
    fields(b, |n, f| {
        if let (2, Field::Bytes(d)) = (n, f) {
            docs.push(document(d)?);
        }
        Ok(())
    })?;
    Ok(docs)
}

/// A symbol's crate and qualified path: `rust-analyzer cargo pw-core 0.1.0
/// registry/impl#[Registry]planned().` is `pw_core::registry::Registry::planned`. `None` for
/// anything but a function or method, or a form it doesn't know: those stay out of the answer and
/// are counted.
fn path_of(symbol: &str) -> Option<(String, String)> {
    let mut parts = symbol.splitn(5, ' ');
    let (_tool, _manager, krate, _version, rest) = (
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
    );
    let body = rest.strip_suffix("().")?;
    let body = body.strip_prefix("crate/").unwrap_or(body);
    let mut out = krate.replace('-', "_");
    let mut word = String::new();
    let mut chars = body.chars().peekable();
    let mut in_impl = false;
    let mut flush = |word: &mut String| {
        if !word.is_empty() && word != "crate" {
            out.push_str("::");
            out.push_str(word);
        }
        word.clear();
    };
    while let Some(c) = chars.next() {
        match c {
            '#' if word == "impl" => {
                word.clear();
                in_impl = true;
            }
            '/' | '#' => flush(&mut word),
            '`' => {
                // An escaped name, such as a generic type: its head is the name.
                let text: String = chars.by_ref().take_while(|c| *c != '`').collect();
                word.push_str(text.split(['<', ' ']).next().unwrap_or(&text));
            }
            '[' => {
                // `impl#[Type][Trait]`: the method hangs off the type.
                let text: String = chars.by_ref().take_while(|c| *c != ']').collect();
                let bare = text.trim_matches('`');
                if in_impl {
                    in_impl = false;
                    word.push_str(bare.split(['<', ' ']).next().unwrap_or(bare));
                    flush(&mut word);
                }
            }
            c => word.push(c),
        }
    }
    flush(&mut word);
    Some((krate.to_owned(), out))
}

/// What a set of documents says, as the protocol's answer.
fn answer(docs: &[Document]) -> Value {
    let mut definitions: HashMap<&str, (&str, u32)> = HashMap::new();
    for d in docs {
        for o in d.occurrences.iter().filter(|o| o.roles & DEFINITION != 0) {
            definitions.entry(&o.symbol).or_insert((&d.path, o.line));
        }
    }
    let (mut references, mut language, mut other, mut truncated) =
        (Vec::new(), 0usize, 0usize, false);
    for d in docs {
        for o in &d.occurrences {
            if o.roles & DEFINITION != 0 || o.symbol.starts_with("local ") {
                continue;
            }
            let Some((krate, path)) = path_of(&o.symbol) else {
                other += 1;
                continue;
            };
            if LANGUAGE.contains(&krate.as_str()) {
                language += 1;
                continue;
            }
            if references.len() >= MAX_REFERENCES {
                truncated = true;
                continue;
            }
            let at = definitions.get(o.symbol.as_str());
            references.push(json!({
                "file": d.path, "line": o.line, "column": o.column, "crate": krate, "path": path,
                "definedIn": at.map(|a| a.0), "definedAt": at.map(|a| a.1),
            }));
        }
    }
    json!({
        "tier": "semantic",
        "references": references,
        "documents": docs.len(),
        "files": docs.iter().map(|d| d.path.as_str()).collect::<Vec<_>>(),
        "language": language,
        "otherSymbols": other,
        "truncated": truncated,
        "unknowns": [
            "code behind a `cfg` that's off for the default features and this target",
            "the implementation behind a trait object or generic call: it resolves to the trait method",
            "code only a macro generates can resolve to the macro's own source",
        ],
    })
}

fn version() -> Option<String> {
    let out = Command::new(TOOL).arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && !text.is_empty()).then_some(text)
}

/// Run the tool on `root` and answer with what it resolved.
pub fn symbols(params: &Value) -> Result<Value, String> {
    let root = params["root"].as_str().ok_or("`symbols` needs `root`")?;
    let target = params["target"]
        .as_str()
        .ok_or("`symbols` needs `target`")?;
    let tool = version().ok_or_else(|| {
        format!("{TOOL} isn't available: `rustup component add rust-analyzer` installs it")
    })?;
    std::fs::create_dir_all(target).map_err(|e| format!("{target}: {e}"))?;
    let out = Path::new(target).join("index.scip");
    let err = Path::new(target).join("scip.log");
    let started = Instant::now();
    // Run from the root, not given its path: on Windows a canonical `\\\\?\\` root makes the tool
    // drop whole crates without a word.
    let mut child = Command::new(TOOL)
        .args(["scip", ".", "--output"])
        .arg(&out)
        .current_dir(root)
        .env("CARGO_TARGET_DIR", target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&err).map_err(|e| e.to_string())?)
        .spawn()
        .map_err(|e| format!("starting {TOOL}: {e}"))?;
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            if !status.success() {
                return Err(format!(
                    "{TOOL} scip failed: {status}; see {}",
                    err.display()
                ));
            }
            break;
        }
        if started.elapsed() > MAX_RUN {
            let _ = child.kill();
            return Err(format!("{TOOL} scip ran past {} s", MAX_RUN.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let size = std::fs::metadata(&out).map_err(|e| e.to_string())?.len();
    if size > MAX_INDEX_BYTES {
        return Err(format!(
            "the index is {size} bytes, past the {MAX_INDEX_BYTES} limit"
        ));
    }
    let bytes = std::fs::read(&out).map_err(|e| e.to_string())?;
    let mut v = answer(&index(&bytes)?);
    let log = std::fs::read_to_string(&err).unwrap_or_default();
    v["tool"] = json!(tool);
    v["seconds"] = json!(started.elapsed().as_secs());
    v["duplicateSymbols"] = json!(log.matches("Duplicate symbol").count());
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(field: u8, wire: u8) -> u8 {
        field << 3 | wire
    }

    fn bytes(field: u8, b: &[u8]) -> Vec<u8> {
        let mut out = vec![tag(field, 2)];
        let mut n = b.len();
        while n > 127 {
            out.push((n & 127) as u8 | 128);
            n >>= 7;
        }
        out.push(n as u8);
        out.extend_from_slice(b);
        out
    }

    fn occurrence_bytes(line: u8, column: u8, symbol: &str, roles: u8) -> Vec<u8> {
        let mut o = bytes(1, &[line, column, column + 1]);
        o.extend(bytes(2, symbol.as_bytes()));
        o.extend([tag(3, 0), roles]);
        o
    }

    #[test]
    fn reads_the_three_messages_it_needs() {
        let call = "rust-analyzer cargo pw-core 0.1.0 registry/impl#[Registry]planned().";
        let mut doc = bytes(1, b"src/a.rs");
        doc.extend(bytes(2, &occurrence_bytes(4, 8, call, 0)));
        doc.extend(bytes(2, &occurrence_bytes(9, 1, call, 1)));
        doc.extend(bytes(2, &occurrence_bytes(5, 1, "local 3", 0)));
        doc.extend(bytes(
            2,
            &occurrence_bytes(
                6,
                1,
                "rust-analyzer cargo std 1.94.0 vec/impl#[Vec]push().",
                0,
            ),
        ));
        let docs = index(&bytes(2, &doc)).unwrap();
        let v = answer(&docs);
        let r = v["references"].as_array().unwrap();
        assert_eq!(
            r.len(),
            1,
            "the definition, a local and std are not references: {r:?}"
        );
        assert_eq!(r[0]["path"], "pw_core::registry::Registry::planned");
        assert_eq!(
            (r[0]["line"].as_u64(), r[0]["column"].as_u64()),
            (Some(5), Some(9))
        );
        assert_eq!(r[0]["definedAt"], 10);
        assert_eq!(v["language"], 1);
        assert_eq!(v["tier"], "semantic");
    }

    #[test]
    fn a_cut_index_is_an_error_not_a_short_answer() {
        assert!(index(&[tag(2, 2), 200, 1]).is_err());
        assert!(index(&[tag(2, 0), 0x80]).is_err());
    }

    #[test]
    fn symbols_become_qualified_paths() {
        let path =
            |d: &str| path_of(&format!("rust-analyzer cargo pw-core 0.1.0 {d}")).map(|p| p.1);
        assert_eq!(
            path("store/search().").as_deref(),
            Some("pw_core::store::search")
        );
        assert_eq!(path("crate/start().").as_deref(), Some("pw_core::start"));
        assert_eq!(
            path("registry/impl#[Registry][Display]fmt().").as_deref(),
            Some("pw_core::registry::Registry::fmt")
        );
        assert_eq!(
            path("r/impl#[`Slot<T>`]get().").as_deref(),
            Some("pw_core::r::Slot::get")
        );
        assert_eq!(
            path("r/Walker#step().").as_deref(),
            Some("pw_core::r::Walker::step")
        );
        assert_eq!(path("r/Registry#").as_deref(), None, "a type is not a call");
    }
}

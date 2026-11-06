//! Text an ACF can be read as (ADR 0019): its JSON projection, for import and export only and
//! never a stored ACF, and the outline a code tab shows.

use serde_json::Value;

use crate::acf::{Block, ConceptFile};

/// JSON on one line with `", "` and `": "` separators — the style ACF files use.
pub fn spaced(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let parts: Vec<String> = m
                .iter()
                .map(|(k, v)| format!("{}: {}", Value::String(k.clone()), spaced(v)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(spaced).collect::<Vec<_>>().join(", ")),
        other => other.to_string(),
    }
}

/// One block as its line, keys in `id`, `type`, `template`, `name`, `fields`, `links` order.
pub fn block_line(b: &Block) -> String {
    let mut parts = vec![
        format!("\"id\": {}", Value::String(b.id.clone())),
        format!("\"type\": {}", Value::String(b.ty.clone())),
    ];
    if let Some(t) = &b.template {
        parts.push(format!("\"template\": {}", Value::String(t.clone())));
    }
    if let Some(n) = &b.name {
        parts.push(format!("\"name\": {}", Value::String(n.clone())));
    }
    if !b.fields.is_empty() {
        parts.push(format!(
            "\"fields\": {}",
            spaced(&Value::Object(b.fields.clone()))
        ));
    }
    if !b.links.is_empty() {
        let links = serde_json::to_value(&b.links).unwrap_or(Value::Null);
        parts.push(format!("\"links\": {}", spaced(&links)));
    }
    format!("{{{}}}", parts.join(", "))
}

/// A value as the outline shows it: bare words, no JSON punctuation.
fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(plain).collect::<Vec<_>>().join(", "),
        Value::Object(o) => o
            .iter()
            .map(|(k, x)| format!("{k}={}", plain(x)))
            .collect::<Vec<_>>()
            .join(" "),
        other => other.to_string(),
    }
}

/// The text a code tab shows for a binary ACF: read-only, one line per block and member, and the
/// way to read a file with no render plugin (ADR 0016). Bounded to `max` bytes.
pub fn outline(cf: &ConceptFile, max: usize) -> String {
    let mut out = format!(
        "# ACF: {} blocks, {} roots. Binary; this outline is read-only.\n",
        cf.blocks.len(),
        cf.roots.len()
    );
    for b in &cf.blocks {
        if out.len() >= max {
            out.push_str("# cut: the file goes on past what the editor shows\n");
            break;
        }
        out.push_str(&format!("{}  {}", b.id, b.ty));
        if let Some(name) = &b.name {
            out.push_str(&format!("  \"{name}\""));
        }
        out.push('\n');
        for (k, v) in &b.fields {
            out.push_str(&format!("    {k}: {}\n", plain(v)));
        }
        for (label, targets) in &b.links {
            out.push_str(&format!("    {label} → {}\n", targets.join(", ")));
        }
    }
    out
}

/// The JSON projection: the whole document, one block per line.
pub fn canonical(cf: &ConceptFile) -> String {
    let roots: Vec<Value> = cf.roots.iter().cloned().map(Value::String).collect();
    let lines: Vec<String> = cf
        .blocks
        .iter()
        .map(|b| format!("    {}", block_line(b)))
        .collect();
    format!(
        "{{\n  \"schemaVersion\": {},\n  \"roots\": {},\n  \"blocks\": [\n{}\n  ]\n}}\n",
        cf.schema_version,
        spaced(&Value::Array(roots)),
        lines.join(",\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outline_is_words_and_never_json() {
        let cf: ConceptFile = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1, "roots": ["a"],
            "blocks": [{ "id": "a", "type": "core.abstract", "name": "A",
                         "fields": { "kind": "x", "n": 2, "paths": ["p", "q"] },
                         "links": { "children": ["b", "c"] } }]
        }))
        .unwrap();
        let text = outline(&cf, 4096);
        assert!(text.contains("a  core.abstract  \"A\"\n"), "{text}");
        assert!(
            text.contains("    kind: x\n    n: 2\n    paths: p, q\n"),
            "{text}"
        );
        assert!(text.contains("    children → b, c\n"), "{text}");
        assert!(!text.contains('{') && !text.contains('['), "{text}");
        assert!(outline(&cf, 1).contains("# cut"));
    }

    /// Nothing a block holds is lost on the way through JSON: exporting and importing an ACF is
    /// how a file is rebuilt, and a dropped member still gives a valid file.
    #[test]
    fn the_json_projection_keeps_all_of_a_block() {
        let cf: ConceptFile = serde_json::from_value(serde_json::json!({
            "schemaVersion": 1, "roots": ["a"],
            "blocks": [
                { "id": "a", "type": "core.abstract", "template": "p.fn", "name": "A",
                  "fields": { "kind": "x", "n": 2 }, "links": { "children": ["b"] } },
                { "id": "b", "type": "core.note", "template": "core.summary" }
            ]
        }))
        .unwrap();
        let back: ConceptFile = serde_json::from_str(&canonical(&cf)).unwrap();
        assert_eq!(back.blocks, cf.blocks);
        assert_eq!(back.roots, cf.roots);
    }
}

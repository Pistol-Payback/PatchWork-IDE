//! Editing ACF files without reformatting them. ACF files keep one block per line inside
//! `"blocks": [ … ]`, so a change to a block is a change to one line and `git diff` shows exactly
//! what changed. Upserting replaces a block's line (or appends one), removing deletes it, and
//! `roots` is rewritten in place. A file not in that layout is rewritten into it once.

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

/// One block as its line, keys in `id`, `type`, `name`, `fields`, `links` order.
pub fn block_line(b: &Block) -> String {
    let mut parts = vec![
        format!("\"id\": {}", Value::String(b.id.clone())),
        format!("\"type\": {}", Value::String(b.ty.clone())),
    ];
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

/// The whole document in the one-block-per-line layout.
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

/// The layout's parts: lines before the first block, block lines (id, text without the
/// trailing comma), lines after the last block.
/// Lines before the blocks, (id, block line) pairs, lines after the blocks.
type Layout<'a> = (Vec<&'a str>, Vec<(String, String)>, Vec<&'a str>);

fn split(text: &str) -> Option<Layout<'_>> {
    let lines: Vec<&str> = text.lines().collect();
    let open = lines.iter().position(|l| l.trim() == "\"blocks\": [")?;
    let close = lines.iter().rposition(|l| l.trim() == "]")?;
    if close <= open {
        return None;
    }
    let mut blocks = Vec::new();
    for l in &lines[open + 1..close] {
        let body = l.trim().trim_end_matches(',');
        if body.is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(body).ok()?;
        blocks.push((v["id"].as_str()?.to_owned(), body.to_owned()));
    }
    Some((lines[..=open].to_vec(), blocks, lines[close..].to_vec()))
}

fn join(head: &[&str], blocks: &[(String, String)], tail: &[&str]) -> String {
    let body: Vec<String> = blocks.iter().map(|(_, b)| format!("    {b}")).collect();
    let mut out = head.join("\n");
    out.push('\n');
    if !body.is_empty() {
        out.push_str(&body.join(",\n"));
        out.push('\n');
    }
    out.push_str(&tail.join("\n"));
    out.push('\n');
    out
}

fn set_roots(head: &mut [String], roots: &[String]) {
    if let Some(l) = head
        .iter_mut()
        .find(|l| l.trim_start().starts_with("\"roots\":"))
    {
        let indent: String = l.chars().take_while(|c| c.is_whitespace()).collect();
        let arr = Value::Array(roots.iter().cloned().map(Value::String).collect());
        *l = format!("{indent}\"roots\": {},", spaced(&arr));
    }
}

/// Upsert `blocks` (by id) and add `roots`; keeps every other line as it is.
pub fn upsert(text: &str, blocks: &[Block], add_roots: &[String]) -> Result<String, String> {
    let cf: ConceptFile = serde_json::from_str(text).map_err(|e| format!("not an ACF: {e}"))?;
    let mut roots = cf.roots.clone();
    for r in add_roots {
        if !roots.contains(r) {
            roots.push(r.clone());
        }
    }
    let Some((head, mut lines, tail)) = split(text).filter(|(_, b, _)| b.len() == cf.blocks.len())
    else {
        // Not in the one-block-per-line layout: rewrite it into that layout.
        let mut cf = cf;
        for b in blocks {
            match cf.blocks.iter_mut().find(|x| x.id == b.id) {
                Some(x) => *x = b.clone(),
                None => cf.blocks.push(b.clone()),
            }
        }
        cf.roots = roots;
        return Ok(canonical(&cf));
    };
    for b in blocks {
        let line = block_line(b);
        match lines.iter_mut().find(|(id, _)| *id == b.id) {
            Some(x) => x.1 = line,
            None => lines.push((b.id.clone(), line)),
        }
    }
    let mut head: Vec<String> = head.iter().map(|s| (*s).to_owned()).collect();
    set_roots(&mut head, &roots);
    let head: Vec<&str> = head.iter().map(String::as_str).collect();
    let out = join(&head, &lines, &tail);
    serde_json::from_str::<ConceptFile>(&out)
        .map_err(|e| format!("edit produced an invalid ACF: {e}"))?;
    Ok(out)
}

/// Remove blocks (and their root entries) by id.
pub fn remove(text: &str, ids: &[String]) -> Result<String, String> {
    let cf: ConceptFile = serde_json::from_str(text).map_err(|e| format!("not an ACF: {e}"))?;
    let roots: Vec<String> = cf
        .roots
        .iter()
        .filter(|r| !ids.contains(r))
        .cloned()
        .collect();
    let Some((head, mut lines, tail)) = split(text).filter(|(_, b, _)| b.len() == cf.blocks.len())
    else {
        let mut cf = cf;
        cf.blocks.retain(|b| !ids.contains(&b.id));
        cf.roots = roots;
        return Ok(canonical(&cf));
    };
    lines.retain(|(id, _)| !ids.contains(id));
    let mut head: Vec<String> = head.iter().map(|s| (*s).to_owned()).collect();
    set_roots(&mut head, &roots);
    let head: Vec<&str> = head.iter().map(String::as_str).collect();
    Ok(join(&head, &lines, &tail))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "{\n  \"schemaVersion\": 1,\n  \"roots\": [\"a\"],\n  \"blocks\": [\n    {\"id\": \"a\", \"type\": \"core.abstract\", \"fields\": {\"kind\": \"x\", \"another\": 1}},\n    {\"id\": \"b\", \"type\": \"core.abstract\"}\n  ]\n}\n";

    fn block(id: &str) -> Block {
        serde_json::from_value(serde_json::json!({ "id": id, "type": "core.abstract", "name": "N", "links": { "children": ["b"] } })).unwrap()
    }

    #[test]
    fn upsert_and_remove_touch_only_their_lines() {
        let out = upsert(DOC, &[block("c")], &["c".into()]).unwrap();
        let before: Vec<&str> = DOC.lines().collect();
        let after: Vec<&str> = out.lines().collect();
        assert_eq!(after.len(), before.len() + 1);
        assert_eq!(after[2], "  \"roots\": [\"a\", \"c\"],");
        assert_eq!(
            after[4], before[4],
            "untouched block lines keep their key order"
        );
        assert_eq!(
            after[5],
            "    {\"id\": \"b\", \"type\": \"core.abstract\"},"
        );
        assert_eq!(after[6], "    {\"id\": \"c\", \"type\": \"core.abstract\", \"name\": \"N\", \"links\": {\"children\": [\"b\"]}}");
        // Replacing changes one line; removing restores the original document.
        let mut c2 = block("c");
        c2.name = Some("M".into());
        let replaced = upsert(&out, &[c2], &[]).unwrap();
        let diff: Vec<_> = out
            .lines()
            .zip(replaced.lines())
            .filter(|(x, y)| x != y)
            .collect();
        assert_eq!(diff.len(), 1);
        assert_eq!(remove(&replaced, &["c".into()]).unwrap(), DOC);
    }

    #[test]
    fn patchwork_acf_round_trips_byte_for_byte() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .map(|a| a.join("architecture/workspace.acf"))
            .find(|p| p.is_file());
        let text = std::fs::read_to_string(path.unwrap()).unwrap();
        assert_eq!(upsert(&text, &[], &[]).unwrap(), text);
    }

    #[test]
    fn other_layouts_are_rewritten_once_into_one_block_per_line() {
        let pretty =
            serde_json::to_string_pretty(&serde_json::from_str::<Value>(DOC).unwrap()).unwrap();
        let out = upsert(&pretty, &[block("c")], &[]).unwrap();
        assert_eq!(out.matches("{\"id\":").count(), 3);
        assert!(serde_json::from_str::<ConceptFile>(&out).is_ok());
    }
}

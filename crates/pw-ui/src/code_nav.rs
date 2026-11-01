//! Code navigation from blocks (View Definition): a Stitch's symbol is defined in its owner's
//! code and referenced from its caller's. Every location opens in a code tab at its line and is
//! revealed in the Explorer (`open_location`).

use std::path::Path;

use pw_isolate::code::Reference;
use serde_json::json;

use crate::{cmd, esc};

/// A button that opens `file` (root-relative) at `line` and reveals it in the Explorer.
pub fn location(root: &Path, file: &str, line: Option<u32>, label: &str) -> String {
    format!(
        r#"<button class="link inline mono" title="Open at this line and reveal in the Explorer" {}>{}</button>"#,
        cmd(
            "open_location",
            json!({ "path": root.join(file), "line": line })
        ),
        esc(label)
    )
}

/// What the Code section shows for a block that names a symbol.
pub struct CodeLinks<'a> {
    pub symbol: &'a str,
    /// `resolved`, `planned`, `elsewhere`, `missing` or `unknown` (code membership).
    pub status: &'a str,
    /// Where the symbol is defined, when known (root-relative file, line).
    pub definition: Option<(&'a str, u32)>,
    /// Display names of the owning and calling ends.
    pub owner: &'a str,
    pub caller: Option<&'a str>,
    pub references: &'a [Reference],
    pub truncated: bool,
}

pub fn section(c: &CodeLinks, root: &Path) -> String {
    let def = match (c.definition, c.status) {
        (Some((file, line)), _) => format!(
            r#"<div class="code-def"><span class="dim">Defined in {}</span> {} <button class="btn small-btn" {}>View Definition</button></div>"#,
            esc(c.owner),
            location(root, file, Some(line), &format!("{file}:{line}")),
            cmd("open_location", json!({ "path": root.join(file), "line": line })),
        ),
        (None, "planned") => r#"<div class="code-def dim">Planned: not built yet.</div>"#.to_owned(),
        (None, "missing") => format!(r#"<div class="code-def warn">Not defined in {}'s code.</div>"#, esc(c.owner)),
        (None, _) => r#"<div class="code-def dim">Definition not located (no readable code for the owner).</div>"#.to_owned(),
    };
    let mut refs = String::new();
    if let Some(caller) = c.caller {
        let rows: String = c
            .references
            .iter()
            .map(|r| {
                format!(
                    r#"<div class="code-ref">{}<div class="code-line mono">{}</div></div>"#,
                    location(
                        root,
                        &r.file,
                        Some(r.line),
                        &format!("{}:{}", r.file, r.line)
                    ),
                    esc(&r.text)
                )
            })
            .collect();
        refs = format!(
            r#"<div class="sec-h">Used in {}<span class="sec-n">{}{}</span></div>{}"#,
            esc(caller),
            c.references.len(),
            if c.truncated { "+" } else { "" },
            if rows.is_empty() {
                r#"<div class="rel-row"><span class="none">No mentions found in the caller's code.</span></div>"#.to_owned()
            } else {
                format!(
                    r#"{rows}<div class="panel-footer">Syntax tier: lines naming the symbol, not resolved calls.</div>"#
                )
            }
        );
    }
    format!(
        r#"<div class="sec code-nav"><div class="sec-h">Code<span class="sec-n mono">{}</span></div>{def}{refs}</div>"#,
        esc(c.symbol)
    )
}

/// One Stitch in the Calls tab: its id, name and Code section.
pub struct CallEntry {
    pub id: String,
    pub name: String,
    pub code: String,
}

/// The Calls tab of a Stitch: this Stitch, the other Stitches in the same direction between
/// the same two Systems (a boundary is often a group of functions), and the Stitches going
/// back the other way (two-way boundaries: callbacks, mutual calls).
pub fn calls_tab(
    this: &str,
    caller: &str,
    owner: &str,
    same: &[CallEntry],
    reverse: &[CallEntry],
) -> String {
    let entries = |es: &[CallEntry]| -> String {
        es.iter()
            .map(|e| {
                format!(
                    r#"<div class="call-entry"><button class="link call-name" {}><span class="link-ic">{}</span><span class="link-name">{}</span></button>{}</div>"#,
                    cmd("select_block", json!({ "id": e.id })),
                    crate::icons::icon(crate::icons::Icon::Call, 14),
                    esc(&e.name),
                    e.code
                )
            })
            .collect()
    };
    let dir = |from: &str, to: &str| format!("{} → {}", esc(from), esc(to));
    let mut html = format!(
        r#"<div class="calls-dir">{}<span class="dim"> · this Stitch</span></div>{this}"#,
        dir(caller, owner)
    );
    if !same.is_empty() {
        html.push_str(&format!(
            r#"<div class="calls-dir">{}<span class="dim"> · {} more in this direction</span></div>{}"#,
            dir(caller, owner),
            same.len(),
            entries(same)
        ));
    }
    html.push_str(&format!(
        r#"<div class="calls-dir">{}<span class="dim"> · the other direction</span></div>"#,
        dir(owner, caller)
    ));
    if reverse.is_empty() {
        html.push_str(&format!(
            r#"<div class="rel-row"><span class="none">No Stitch declared from {} back to {}.</span></div>"#,
            esc(owner),
            esc(caller)
        ));
    } else {
        html.push_str(&entries(reverse));
    }
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_links_definition_and_references_to_lines() {
        let refs = [Reference {
            file: "apps/cli/src/main.rs".into(),
            line: 42,
            text: "let p = pw_isolate::plan(&acf, ...);".into(),
        }];
        let c = CodeLinks {
            symbol: "pw_isolate::plan",
            status: "resolved",
            definition: Some(("crates/pw-isolate/src/lib.rs", 171)),
            owner: "Isolation",
            caller: Some("CLI"),
            references: &refs,
            truncated: false,
        };
        let html = section(&c, Path::new("/w"));
        assert!(
            html.contains("View Definition") && html.contains("crates/pw-isolate/src/lib.rs:171")
        );
        assert!(
            html.contains(r#"&quot;line&quot;:171"#) && html.contains(r#"&quot;line&quot;:42"#)
        );
        assert!(html.contains("Used in CLI") && html.contains("pw_isolate::plan(&amp;acf"));
        let entry = |id: &str| CallEntry {
            id: id.into(),
            name: id.into(),
            code: "<i>code</i>".into(),
        };
        let tab = calls_tab("<b>this</b>", "CLI", "Isolation", &[entry("s2")], &[]);
        assert!(tab.contains("CLI → Isolation") && tab.contains("1 more in this direction"));
        assert!(tab.contains("No Stitch declared from Isolation back to CLI."));
        let tab = calls_tab("x", "A", "B", &[], &[entry("back")]);
        assert!(tab.contains("B → A") && tab.contains(r#"&quot;id&quot;:&quot;back&quot;"#));
        let planned = CodeLinks {
            status: "planned",
            definition: None,
            caller: None,
            ..c
        };
        assert!(section(&planned, Path::new("/w")).contains("Planned"));
    }
}

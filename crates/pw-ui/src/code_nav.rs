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

/// One function of a Stitch, for its inline row: the Endpoint, its symbol and where it is
/// defined (root-relative file and line), or why not.
pub struct EndpointRow {
    pub id: String,
    pub name: String,
    pub symbol: String,
    pub definition: Option<(String, u32)>,
    /// `resolved`, `planned`, `missing`, `external` or `unknown`.
    pub status: &'static str,
    /// Hover action on the row (e.g. block just this function); may be empty.
    pub toggle: String,
}

/// One direction of a Stitch: who calls, whose functions, its hover action, its functions.
pub struct FunctionsDirection {
    pub from: String,
    pub to: String,
    pub toggle: String,
    pub rows: Vec<EndpointRow>,
}

/// A Stitch's functions: what an inline Stitch shows in a System's Connections. Each function's
/// name is a link to its definition (its qualified symbol in the tooltip); a function with no
/// definition to open is plain text with why. The row above already names the Stitch, so a
/// one-way Stitch lists its functions directly; a two-way one heads each direction (`A → B`: the
/// functions of B that A uses).
pub fn stitch_functions(root: &Path, directions: &[FunctionsDirection]) -> String {
    let mut html = String::new();
    let two_way = directions.len() > 1;
    for d in directions {
        if two_way {
            html.push_str(&format!(
                r#"<div class="fn-dir"><span>{} → {}</span>{}</div>"#,
                esc(&d.from),
                esc(&d.to),
                d.toggle
            ));
        }
        for r in &d.rows {
            let (name, note) = match (&r.definition, r.status) {
                (Some((file, line)), _) => (
                    format!(
                        r#"<button class="fn-name fn-def" title="{} — {}:{}" {}>{}</button>"#,
                        esc(&r.symbol),
                        esc(file),
                        line,
                        cmd(
                            "open_location",
                            json!({ "path": root.join(file), "line": line })
                        ),
                        esc(&r.name)
                    ),
                    "",
                ),
                (None, status) => (
                    format!(
                        r#"<span class="fn-name" title="{}">{}</span>"#,
                        esc(&r.symbol),
                        esc(&r.name)
                    ),
                    match status {
                        "planned" => r#"<span class="fn-note dim">Planned</span>"#,
                        "external" => r#"<span class="fn-note dim">External package</span>"#,
                        "missing" => r#"<span class="fn-note warn">Not defined</span>"#,
                        _ => r#"<span class="fn-note dim">Not located</span>"#,
                    },
                ),
            };
            html.push_str(&format!(
                r#"<div class="fn-row">{name}{note}{}</div>"#,
                r.toggle
            ));
        }
    }
    if html.is_empty() {
        html.push_str(
            r#"<div class="rel-row"><span class="none">No functions referenced yet.</span></div>"#,
        );
    }
    html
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

/// One Endpoint in the Calls tab: its id, name and Code section.
pub struct CallEntry {
    pub id: String,
    pub name: String,
    pub code: String,
}

/// One direction of a Stitch in the Calls tab: who calls, whose Endpoints, and those
/// Endpoints.
pub struct Direction {
    pub from: String,
    pub to: String,
    pub entries: Vec<CallEntry>,
}

/// The Calls tab (ADR 0013): per direction between the Stitch's two Systems, the Endpoints one
/// System uses of the other's, each with its definition and call sites. A direction with no
/// Endpoints says so: the Stitch is one-way.
pub fn calls_tab(directions: &[Direction]) -> String {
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
    let mut html = String::new();
    for d in directions {
        let n = d.entries.len();
        html.push_str(&format!(
            r#"<div class="calls-dir">{} → {}<span class="dim"> · {n} Endpoint{}</span></div>"#,
            esc(&d.from),
            esc(&d.to),
            if n == 1 { "" } else { "s" }
        ));
        if d.entries.is_empty() {
            html.push_str(&format!(
                r#"<div class="rel-row"><span class="none">{} uses no Endpoint of {} through this Stitch.</span></div>"#,
                esc(&d.from),
                esc(&d.to)
            ));
        } else {
            html.push_str(&entries(&d.entries));
        }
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
        let dir = |from: &str, to: &str, entries: Vec<CallEntry>| Direction {
            from: from.into(),
            to: to.into(),
            entries,
        };
        let tab = calls_tab(&[
            dir(
                "CLI",
                "Isolation",
                vec![entry("ep.plan"), entry("ep.island")],
            ),
            dir("Isolation", "CLI", vec![]),
        ]);
        assert!(tab.contains("CLI → Isolation") && tab.contains("2 Endpoints"));
        assert!(tab.contains(r#"&quot;id&quot;:&quot;ep.plan&quot;"#));
        assert!(tab.contains("Isolation uses no Endpoint of CLI through this Stitch."));
        let planned = CodeLinks {
            status: "planned",
            definition: None,
            caller: None,
            ..c
        };
        assert!(section(&planned, Path::new("/w")).contains("Planned"));
    }
}

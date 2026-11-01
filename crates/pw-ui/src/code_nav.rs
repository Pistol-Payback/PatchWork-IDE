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
    /// The function's declaration as the language pack read it (`pub fn load(dirs: &[PathBuf])
    /// -> Loaded`), when known.
    pub signature: Option<String>,
}

/// The functions of a Stitch that one of its Systems owns: who owns them, who uses them, the
/// hover action blocking that use, and the functions.
pub struct FunctionsDirection {
    /// The System that uses these functions.
    pub from: String,
    /// The System that owns them.
    pub to: String,
    pub toggle: String,
    pub rows: Vec<EndpointRow>,
}

/// A Rust declaration split for display: `(return type, name, arguments)`. `pub fn load(dirs:
/// &[PathBuf]) -> Loaded` → `("Loaded", "load", "dirs: &[PathBuf]")`; no `->` returns `()`.
/// Generic parameters stay with the name; a `where` clause is dropped. `None` when it is not a
/// function declaration.
pub fn split_signature(sig: &str) -> Option<(String, String, String)> {
    let at = sig.find("fn ")? + 3;
    let rest = &sig[at..];
    // The name runs to the opening parenthesis of the arguments, past generic brackets.
    let mut depth = 0i32;
    let open = rest.char_indices().find_map(|(i, c)| {
        match c {
            '<' => depth += 1,
            '>' => depth -= 1,
            '(' if depth == 0 => return Some(i),
            _ => {}
        }
        None
    })?;
    let name = rest[..open].trim().to_owned();
    let mut depth = 0i32;
    let close = rest[open..].char_indices().find_map(|(i, c)| {
        match c {
            '(' | '[' | '<' => depth += 1,
            ')' | ']' | '>' => {
                depth -= 1;
                if depth == 0 && c == ')' {
                    return Some(open + i);
                }
            }
            _ => {}
        }
        None
    })?;
    let args = rest[open + 1..close]
        .trim()
        .trim_end_matches(',')
        .to_owned();
    let tail = rest[close + 1..].trim();
    let tail = tail.split(" where ").next().unwrap_or(tail).trim();
    let ret = tail
        .strip_prefix("->")
        .map_or("()", str::trim)
        .trim_end_matches('{')
        .trim()
        .to_owned();
    Some((ret, name, args))
}

/// A Stitch's functions, as an inline Stitch shows them in a System's Connections: one list per
/// owning System (`Plugin Host`), so ownership reads at a glance. Each row is the function's
/// declaration — return type, name, arguments — with the name a link to its definition (its
/// qualified symbol and location in the tooltip); a function with no definition to open is plain
/// text with why.
pub fn stitch_functions(root: &Path, directions: &[FunctionsDirection]) -> String {
    let mut html = String::new();
    // One direction (a Calling or Callers row) needs no heading; several get one per owner.
    let headed = directions.len() > 1;
    for d in directions.iter() {
        if headed {
            html.push_str(&format!(
            r#"<div class="fn-dir" title="{} uses these"><span>{}</span><span class="fn-count">{}</span>{}</div>"#,
            esc(&d.from),
            esc(&d.to),
            d.rows.len(),
            d.toggle
        ));
        }
        if d.rows.is_empty() {
            html.push_str(r#"<div class="fn-row"><span class="none">None</span></div>"#);
        }
        for r in &d.rows {
            html.push_str(&function_row(root, r));
        }
    }
    if html.is_empty() {
        html.push_str(
            r#"<div class="rel-row"><span class="none">No functions referenced yet.</span></div>"#,
        );
    }
    html
}

/// One function (an Endpoint) in any list: its declaration — return type, name, arguments — with
/// the name in blue linking to its definition (symbol and location in the tooltip), or plain text
/// with why there is nothing to open; its hover action on the right. The one component wherever
/// an Endpoint is listed.
pub fn function_row(root: &Path, r: &EndpointRow) -> String {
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
                esc(&display_name(r))
            ),
            "",
        ),
        (None, status) => (
            format!(
                r#"<span class="fn-name" title="{}">{}</span>"#,
                esc(&r.symbol),
                esc(&display_name(r))
            ),
            match status {
                "planned" => r#"<span class="fn-note dim">Planned</span>"#,
                "external" => r#"<span class="fn-note dim">External package</span>"#,
                "missing" => r#"<span class="fn-note warn">Not defined</span>"#,
                _ => r#"<span class="fn-note dim">Not located</span>"#,
            },
        ),
    };
    let (ret, args) = match r.signature.as_deref().and_then(split_signature) {
        Some((ret, _, args)) => (
            format!(r#"<span class="fn-ret">{}</span>"#, esc(&ret)),
            format!(r#"<span class="fn-args">({})</span>"#, esc(&args)),
        ),
        None => (String::new(), String::new()),
    };
    format!(
        r#"<div class="fn-row"{}>{ret}{name}{args}{note}{}</div>"#,
        r.signature
            .as_deref()
            .map(|s| format!(r#" title="{}""#, esc(s)))
            .unwrap_or_default(),
        r.toggle
    )
}

/// The Calls tab of an Endpoint: every place it is called, one list across its callers (each
/// line tagged with the calling System, linking to the file at that line). The Stitches that
/// reference it are in Connections.
pub fn endpoint_calls(root: &Path, callers: &[(String, Vec<Reference>, bool)]) -> String {
    let mut html = String::new();
    let total: usize = callers.iter().map(|(_, r, _)| r.len()).sum();
    let cut = callers.iter().any(|(_, _, t)| *t);
    let sites: String = callers
        .iter()
        .flat_map(|(who, refs, _)| refs.iter().map(move |r| (who, r)))
        .map(|(who, r)| {
            format!(
                r#"<div class="call-site"><div class="call-site-h">{}<span class="rel-tag">{}</span></div><div class="code-line mono">{}</div></div>"#,
                location(root, &r.file, Some(r.line), &format!("{}:{}", r.file, r.line)),
                esc(who),
                esc(&r.text)
            )
        })
        .collect();
    html.push_str(&format!(
        r#"<div class="sec"><div class="sec-h">Callers<span class="sec-n">{total}{}</span></div>{}</div>"#,
        if cut { "+" } else { "" },
        if sites.is_empty() {
            r#"<div class="rel-row"><span class="none">No calls found.</span></div>"#.to_owned()
        } else {
            sites
        }
    ));
    html
}

/// The function's own name from its declaration (`load`), else its Endpoint name.
fn display_name(r: &EndpointRow) -> String {
    r.signature
        .as_deref()
        .and_then(split_signature)
        .map_or_else(|| r.name.clone(), |(_, name, _)| name)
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
    fn signatures_split_into_return_name_and_arguments() {
        let s = |x: &str| split_signature(x).unwrap();
        assert_eq!(
            s("pub fn load(dirs: &[PathBuf]) -> Loaded"),
            ("Loaded".into(), "load".into(), "dirs: &[PathBuf]".into())
        );
        assert_eq!(s("fn run()"), ("()".into(), "run".into(), String::new()));
        assert_eq!(
            s("pub fn get<'a, T: Into<String>>(&'a self, k: (u8, u8)) -> Option<&'a T> where T: Clone"),
            (
                "Option<&'a T>".into(),
                "get<'a, T: Into<String>>".into(),
                "&'a self, k: (u8, u8)".into()
            )
        );
        assert!(split_signature("pub struct S").is_none());
    }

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

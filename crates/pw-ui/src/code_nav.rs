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
        r#"<button class="link inline mono" title="Open at this line and reveal in the Explorer" {} {}>{}</button>"#,
        cmd(
            "open_location",
            json!({ "path": root.join(file), "line": line })
        ),
        crate::file_menu(&root.join(file)),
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
    /// `resolved`, `planned`, `missing`, `external`, `pending` (still mapping) or `unknown`.
    pub status: &'static str,
    /// Hover action on the row (e.g. block just this function); may be empty.
    pub toggle: String,
    /// The isolation policy key of this function in the Stitch direction it is listed under
    /// (`<stitch>@<caller>#<endpoint>`), for its context menu's Block item.
    pub policy_key: Option<String>,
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

/// One function (an Endpoint) in any list: its declaration — return type, name, arguments — as
/// one row; clicking anywhere on it selects the Endpoint (its Details hold the definition). A
/// function with nothing to open says why; its hover action sits on the right. The one component
/// wherever an Endpoint is listed.
pub fn function_row(root: &Path, r: &EndpointRow) -> String {
    let _ = root;
    fn_row(
        r,
        &cmd("select_block", json!({ "id": r.id })),
        &format!("Select {}", r.symbol),
    )
}

/// The same row in an Endpoint's own Details: clicking it opens the definition in a code tab
/// at its line (and reveals it in the Explorer), when there is one.
pub fn definition_row(root: &Path, r: &EndpointRow) -> String {
    match &r.definition {
        Some((file, line)) => fn_row(
            r,
            &cmd(
                "open_location",
                json!({ "path": root.join(file), "line": line }),
            ),
            &format!("Open {file}:{line}"),
        ),
        None => fn_row(r, "", &r.symbol),
    }
}

/// A function row whose whole surface runs `action` (a `data-cmd` attribute; empty: inert).
fn fn_row(r: &EndpointRow, action: &str, hint: &str) -> String {
    let note = match r.status {
        "resolved" => "",
        "planned" => r#"<span class="fn-note dim">Planned</span>"#,
        "external" => r#"<span class="fn-note dim">External package</span>"#,
        "missing" => r#"<span class="fn-note warn">Not defined</span>"#,
        // The code is still being mapped (F1): not yet known, never "not located".
        "pending" => r#"<span class="fn-note dim">Mapping code…</span>"#,
        _ => r#"<span class="fn-note dim">Not located</span>"#,
    };
    let (ret, args) = match r.signature.as_deref().and_then(split_signature) {
        Some((ret, _, args)) => (
            format!(r#"<span class="fn-ret">{}</span>"#, esc(&ret)),
            format!(r#"<span class="fn-args">({})</span>"#, esc(&args)),
        ),
        None => (String::new(), String::new()),
    };
    let title = match r.signature.as_deref() {
        Some(sig) => format!("{sig}\n{hint}"),
        None => hint.to_owned(),
    };
    // Right-click: the block's own menu, plus the Stitch direction this row sits in.
    let menu = crate::menu_attr(json!({ "block": r.id, "key": r.policy_key }));
    format!(
        r#"<div class="fn-row{}" title="{}" {menu} {action}>{ret}<span class="fn-name">{}</span>{args}{note}{}</div>"#,
        if action.is_empty() { "" } else { " fn-link" },
        esc(&title),
        esc(&display_name(r)),
        r.toggle
    )
}

/// The Calls tab while the code is still being mapped (F1): calls are not yet known.
pub fn calls_pending() -> String {
    r#"<div class="sec"><div class="sec-h">Calls</div><div class="rel-row"><span class="none">Mapping code…</span></div></div>"#.to_owned()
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

/// One function a Stitch direction uses, with where it is called from.
pub struct FunctionCalls {
    pub row: EndpointRow,
    pub sites: Vec<Reference>,
    /// More sites were found than listed.
    pub truncated: bool,
}

/// The Calls tab of a Stitch: per direction (`CLI → Isolation`), each function it uses as the
/// shared function row (its name opens the definition), with its call sites under it — each a
/// `file:line` link and the line. Directions with no functions are left out.
pub fn stitch_calls(root: &Path, directions: &[(String, Vec<FunctionCalls>)]) -> String {
    let mut html = String::new();
    for (title, fns) in directions.iter().filter(|(_, f)| !f.is_empty()) {
        let body: String = fns
            .iter()
            .map(|f| {
                let sites: String = f
                    .sites
                    .iter()
                    .map(|r| {
                        format!(
                            r#"<div class="call-site">{}<div class="code-line mono">{}</div></div>"#,
                            location(root, &r.file, Some(r.line), &format!("{}:{}", r.file, r.line)),
                            esc(&r.text)
                        )
                    })
                    .collect();
                format!(
                    r#"<div class="call-fn">{}<div class="call-sites">{}{}</div></div>"#,
                    function_row(root, &f.row),
                    if sites.is_empty() {
                        r#"<div class="call-site"><span class="none">No calls found.</span></div>"#
                            .to_owned()
                    } else {
                        sites
                    },
                    if f.truncated {
                        r#"<div class="call-site dim">More calls not listed.</div>"#
                    } else {
                        ""
                    }
                )
            })
            .collect();
        html.push_str(&format!(
            r#"<div class="sec"><div class="sec-h">{}<span class="sec-n">{}</span></div>{body}</div>"#,
            esc(title),
            fns.len()
        ));
    }
    if html.is_empty() {
        html.push_str(r#"<div class="panel-empty">No functions referenced yet.</div>"#);
    }
    html
}

/// The function's own name from its declaration (`load`), else its Endpoint name.
fn display_name(r: &EndpointRow) -> String {
    r.signature
        .as_deref()
        .and_then(split_signature)
        .map_or_else(|| r.name.clone(), |(_, name, _)| name)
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
    fn stitch_and_endpoint_calls_list_functions_and_their_call_sites() {
        let site = |line: u32| Reference {
            file: "apps/cli/src/main.rs".into(),
            line,
            text: "let p = pw_isolate::plan(&acf, ...);".into(),
        };
        let row = EndpointRow {
            id: "ep.plan".into(),
            name: "PlanIsland".into(),
            symbol: "pw_isolate::plan".into(),
            definition: Some(("crates/pw-isolate/src/lib.rs".into(), 171)),
            status: "resolved",
            toggle: String::new(),
            policy_key: None,
            signature: Some("pub fn plan(acf: &ConceptFile) -> Plan".into()),
        };
        let html = stitch_calls(
            Path::new("/w"),
            &[
                (
                    "CLI → Isolation".into(),
                    vec![FunctionCalls {
                        row,
                        sites: vec![site(42)],
                        truncated: false,
                    }],
                ),
                ("Isolation → CLI".into(), vec![]),
            ],
        );
        assert!(html.contains(">CLI → Isolation<") && !html.contains("Isolation → CLI"));
        assert!(html.contains(r#"<span class="fn-ret">Plan</span>"#));
        // The whole row selects the Endpoint; its Details row opens the definition.
        assert!(html.contains(r#"<div class="fn-row fn-link""#) && html.contains("select_block"));
        assert!(
            html.contains(r#"&quot;line&quot;:42"#) && html.contains("apps/cli/src/main.rs:42")
        );
        assert!(!html.contains("View Definition"));
        let calls = endpoint_calls(Path::new("/w"), &[("CLI".into(), vec![site(7)], true)]);
        assert!(
            calls.contains(">Callers<") && calls.contains(r#"<span class="rel-tag">CLI</span>"#)
        );
        assert!(calls.contains("1+"), "a cut list says so");
    }
}

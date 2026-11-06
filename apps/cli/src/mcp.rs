//! `patchwork mcp`: the registered functions as Model Context Protocol tools over stdio (ADR
//! 0021 decision 1). One JSON-RPC 2.0 message per line on stdin, one answer per line on stdout;
//! logs on stderr. Tools are built at run time from the registry's declarations, the newest
//! version of each function, named `<plugin>__<function>` (MCP tool names take no `:`). Read and
//! derive functions (those writing only local derived data, such as the fact catalogue) and
//! intent functions (proposals, comments, decisions) are offered by default; canonical writes and
//! execution only when the client's configuration names `edit` or `execute` in `--capabilities`.
//!
//! The protocol surface is the part agents use: `initialize`, `tools/list`, `tools/call` and
//! `ping`; notifications are accepted and not answered. rmcp stays the candidate if more of the
//! protocol is needed (streamable HTTP, resources, progress).

use std::collections::BTreeSet;
use std::io::{BufRead, Read, Write};

use pw_host::Capability;
use serde_json::{json, Value};

/// The protocol revisions this server implements, newest first. `initialize` echoes the client's
/// when it is one of these, and otherwise answers the newest, for the client to accept or
/// disconnect (the MCP lifecycle's version negotiation).
pub const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// What a client tells its model about this server. Clients may read only the start, so the
/// first 512 characters stand alone.
pub const INSTRUCTIONS: &str = "PatchWork is this Work Space's code database: query it before reading across files. Orient: acf__info and acf__find on architecture/workspace.acf show the Systems. Locate: patchwork__search, patchwork__entities, patchwork__references. Understand: acf__get and acf__links follow how Systems connect. Before editing a file or block, run influence__list for it: a person's pending edits are proposals you must read and decide on. Empty results over incomplete coverage are not evidence of absence.

Code facts: find a symbol with patchwork__entities `name`; each answer gives its owner and `ask`, the next questions as exact calls; limit reads and search with `system` or `reach`; read `answer` first (proven `rows`, name matches in `possible`); follow `next` cursors; every page names its generation, coverage and unknowns. The `acf` skill has the full workflow.";

/// [`INSTRUCTIONS`], with what this server can't do first: a degraded Work Space still serves, and
/// its limits must reach the model before its answers do.
fn instructions(ctx: &pw_host::Context) -> String {
    let h = pw_host::health(ctx.workspace, ctx.plugins);
    let limits: Vec<&str> = h["limits"]
        .as_array()
        .map(|l| l.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if limits.is_empty() {
        return INSTRUCTIONS.to_owned();
    }
    format!("DEGRADED: {}\n\n{INSTRUCTIONS}", limits.join(" "))
}

/// The revision to answer a client asking for `asked`.
fn negotiate(asked: Option<&str>) -> &'static str {
    PROTOCOLS
        .iter()
        .find(|p| Some(**p) == asked)
        .unwrap_or(&PROTOCOLS[0])
}
/// Longest request line read (rule 6).
pub const MAX_LINE: usize = 4 << 20;

pub fn tool_name(function: &str) -> String {
    function.replacen(':', "__", 1)
}

fn function_name(tool: &str) -> String {
    tool.replacen("__", ":", 1)
}

fn schema(params: &[pw_host::Param]) -> Value {
    let mut props = serde_json::Map::new();
    let mut required = Vec::new();
    for p in params {
        let ty = match p.ty {
            pw_host::ParamType::Int => json!({ "type": "integer" }),
            pw_host::ParamType::Bool => json!({ "type": "boolean" }),
            pw_host::ParamType::List => json!({ "type": "array", "items": { "type": "string" } }),
            _ => json!({ "type": "string" }),
        };
        let mut ty = ty;
        ty["description"] = json!(p.description);
        if !p.values.is_empty() {
            ty["enum"] = json!(p.values);
        }
        props.insert(p.name.clone(), ty);
        if p.required {
            required.push(p.name.clone());
        }
    }
    json!({ "type": "object", "properties": props, "required": required })
}

/// Decoded segments one server keeps. One server peaks near 150 MB on PatchWork itself
/// (2026-11-03), and every AI session runs its own beside the desktop.
pub const MAX_CACHED_BYTES: u64 = 128 << 20;

/// The profile a server without `--capabilities` runs with.
pub const DEFAULT_CAPABILITIES: &[Capability] = &[Capability::Navigation, Capability::Intent];

/// The tools: each registered function's newest version the profile allows.
pub fn tools(host: &pw_host::Host, caps: &[Capability]) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for f in host.functions() {
        if !seen.insert(f.decl.name.clone()) {
            continue;
        }
        if !caps.contains(&f.decl.effects.capability()) {
            continue;
        }
        let mut tool = json!({
            "name": tool_name(&f.decl.name),
            "title": f.decl.name,
            "description": format!("{} Returns {}.", f.decl.description, f.decl.returns),
            "inputSchema": schema(&f.decl.params),
            // A derive function writes local derived data only: not read-only, but it changes
            // nothing anyone authored.
            "annotations": { "readOnlyHint": f.decl.effects == pw_host::Effects::Read },
        });
        if let Some(o) = &f.decl.output {
            tool["outputSchema"] = o.clone();
        }
        out.push(tool);
    }
    out
}

fn reply(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// The answer to one message; none for a notification.
pub fn handle(
    msg: &Value,
    host: &pw_host::Host,
    ctx: &pw_host::Context,
    caps: &[Capability],
) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg["method"].as_str().unwrap_or("");
    let params = &msg["params"];
    Some(match method {
        "initialize" => reply(
            &id,
            json!({
                "protocolVersion": negotiate(params["protocolVersion"].as_str()),
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "patchwork", "version": env!("CARGO_PKG_VERSION") },
                "instructions": instructions(ctx),
            }),
        ),
        "ping" => reply(&id, json!({})),
        "tools/list" => reply(&id, json!({ "tools": tools(host, caps) })),
        "tools/call" => {
            let tool = params["name"].as_str().unwrap_or("");
            let name = function_name(tool);
            let allowed = tools(host, caps)
                .iter()
                .any(|t| t["name"].as_str() == Some(tool));
            let args = params["arguments"].as_object().cloned().unwrap_or_default();
            let declared = host
                .functions()
                .iter()
                .any(|f| f.decl.name == name && f.decl.output.is_some());
            let mut structured = None;
            let (text, is_error) = if !allowed {
                let needs = host
                    .functions()
                    .iter()
                    .find(|f| f.decl.name == name)
                    .map(|f| f.decl.effects.capability().name());
                (
                    match needs {
                        Some(c) => pw_host::Failure::new(
                            "capability.missing",
                            format!(
                            "`{tool}` needs the `{c}` capability, which this server wasn't given"
                        ),
                        )
                        .recovery("start the server with `patchwork mcp --capabilities`")
                        .text(),
                        None => {
                            pw_host::Failure::new("function.unknown", format!("no tool `{tool}`"))
                                .text()
                        }
                    },
                    true,
                )
            } else {
                let t = std::time::Instant::now();
                // What this client was given goes with the call, through anything it starts.
                let scoped = pw_host::Context {
                    workspace: ctx.workspace,
                    plugins: ctx.plugins,
                    plugin_dirs: ctx.plugin_dirs,
                    cwd: ctx.cwd,
                    invocation: ctx.invocation.with_capabilities(caps),
                };
                let r = match host.attempt(&name, &args, &scoped) {
                    Ok(mut v) => {
                        // Only the server knows its own profile.
                        if name == "patchwork:context" {
                            v["capabilities"] =
                                json!(caps.iter().map(|c| c.name()).collect::<Vec<_>>());
                        }
                        let text = v.to_string();
                        if declared {
                            structured = Some(v);
                        }
                        (text, false)
                    }
                    Err(f) => (f.text(), true),
                };
                eprintln!("[mcp] {name}: {} ms", t.elapsed().as_millis());
                r
            };
            let mut result =
                json!({ "content": [{ "type": "text", "text": text }], "isError": is_error });
            if let Some(v) = structured {
                result["structuredContent"] = v;
            }
            reply(&id, result)
        }
        _ => error(&id, -32601, &format!("method `{method}` is not served")),
    })
}

/// Serve until `input` ends (or a request line over [`MAX_LINE`] closes it, an error).
pub fn serve(
    host: &pw_host::Host,
    ctx: &pw_host::Context,
    caps: &[Capability],
    mut input: impl BufRead,
    mut output: impl Write,
) -> Result<(), String> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = input
            .by_ref()
            .take(MAX_LINE as u64 + 1)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(());
        }
        if line.len() > MAX_LINE {
            // Its end is never read (that would buffer it): the input is closed with an answer.
            let e = error(
                &Value::Null,
                -32600,
                "request line over the 4 MiB bound: the input is closed",
            );
            writeln!(output, "{e}").map_err(|e| e.to_string())?;
            output.flush().map_err(|e| e.to_string())?;
            return Err("a request line over the 4 MiB bound closed the input".into());
        }
        let answer = if line.trim().is_empty() {
            None
        } else {
            match serde_json::from_str::<Value>(&line) {
                Ok(msg) => handle(&msg, host, ctx, caps),
                Err(e) => Some(error(&Value::Null, -32700, &format!("parse error: {e}"))),
            }
        };
        if let Some(a) = answer {
            writeln!(output, "{a}").map_err(|e| e.to_string())?;
            output.flush().map_err(|e| e.to_string())?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_offers_only_what_it_names() {
        let host = pw_host::Host::with_plugins(&[]);
        let names = |caps: &[Capability]| -> Vec<String> {
            tools(&host, caps)
                .iter()
                .map(|t| t["name"].as_str().unwrap().to_owned())
                .collect()
        };
        let default = names(DEFAULT_CAPABILITIES);
        assert!(
            default.contains(&"influence__comment".to_owned()),
            "intent is in by default"
        );
        assert!(!default.contains(&"acf__set".to_owned()));
        assert!(!default.contains(&"patchwork__rebuild".to_owned()));
        let edit = names(&[Capability::Navigation, Capability::Edit]);
        assert!(edit.contains(&"acf__set".to_owned()));
        assert!(
            !edit.contains(&"influence__comment".to_owned()),
            "only what it names"
        );
        assert!(
            !edit.contains(&"patchwork__preferences".to_owned()),
            "edit isn't execute"
        );
        let run = names(&[Capability::Execute]);
        assert!(run.contains(&"patchwork__rebuild".to_owned()));
        assert!(!run.contains(&"acf__set".to_owned()));
    }

    #[test]
    fn a_version_this_server_does_not_implement_is_answered_with_its_own() {
        assert_eq!(negotiate(Some("2025-03-26")), "2025-03-26");
        assert_eq!(negotiate(Some("2099-01-01")), PROTOCOLS[0]);
        assert_eq!(negotiate(None), PROTOCOLS[0]);
    }

    #[test]
    fn lists_read_tools_and_calls_them_over_json_rpc() {
        let dir = std::env::temp_dir().join(format!("pw-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("a.acf"),
            pw_core::encoding::import_core(
                br#"{"schemaVersion":1,"roots":["g"],"blocks":[{"id":"g","type":"core.group","name":"G"}]}"#,
            )
            .unwrap(),
        )
        .unwrap();
        let host = pw_host::Host::with_plugins(&[]);
        let loaded = host.load_plugins(&[]);
        let ws = pw_store::workspace::Workspace::discover(&dir);
        let ctx = pw_host::Context {
            workspace: &ws,
            plugins: &loaded,
            plugin_dirs: &[],
            cwd: &dir,
            invocation: pw_host::Invocation::top(),
        };
        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"acf__info","arguments":{"file":"a.acf"}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"acf__set","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":5,"method":"nope"}),
        ]
        .iter()
        .map(|v| v.to_string() + "\n")
        .collect::<String>()
            + "not json\n";
        let mut out = Vec::new();
        serve(
            &host,
            &ctx,
            DEFAULT_CAPABILITIES,
            input.as_bytes(),
            &mut out,
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let answers: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(answers.len(), 6, "the notification is not answered");
        assert_eq!(answers[0]["result"]["protocolVersion"], "2025-03-26");
        assert!(
            INSTRUCTIONS.is_char_boundary(512) && INSTRUCTIONS[..512].contains("influence__list")
        );
        let names: Vec<&str> = answers[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"patchwork__entities"), "{names:?}");
        assert!(names.contains(&"acf__info"));
        assert!(
            !names.contains(&"acf__set"),
            "a write needs the `edit` capability"
        );
        assert_eq!(answers[2]["result"]["isError"], false, "{}", answers[2]);
        let info: Value =
            serde_json::from_str(answers[2]["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(info["blocks"], 1);
        assert_eq!(answers[3]["result"]["isError"], true);
        let failure: Value =
            serde_json::from_str(answers[3]["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(failure["code"], "capability.missing");
        let tools = answers[1]["result"]["tools"].as_array().unwrap();
        let search = tools
            .iter()
            .find(|t| t["name"] == "patchwork__search")
            .unwrap();
        assert_eq!(search["outputSchema"]["type"], "object");
        assert_eq!(answers[4]["error"]["code"], -32601);
        assert_eq!(answers[5]["error"]["code"], -32700);
    }
}

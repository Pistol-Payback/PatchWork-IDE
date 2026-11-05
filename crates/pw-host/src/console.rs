//! The built-in `console` plugin (contract `docs/contracts/console.md`, phase K1): the record of
//! every process PatchWork ran for the user — console lines, context-menu jobs — as registered
//! functions, so the CLI, PatchScript, other plugins and agents read what the user's window
//! shows: `console:list`, `console:read`, `console:follow`. Built in, like the console itself:
//! the IDE owns the processes it starts.

use serde_json::{json, Value};

use crate::{
    list, text, Args, Context, Effects, FunctionDecl, Param, ParamType, Plugin, PluginInfo,
    Registrar, HOST_API,
};
use pw_store::console::{self, Query};

pub struct Console;

fn decl(name: &str, description: &str, params: Vec<Param>, returns: &str) -> FunctionDecl {
    FunctionDecl {
        name: name.to_owned(),
        version: 1,
        description: description.to_owned(),
        params,
        returns: returns.to_owned(),
        effects: Effects::Read,
        actions: vec![],
        shares: None,
        handle: None,
        highlights: vec![],
        output: None,
    }
}

fn int(a: &Args, name: &str) -> Option<u64> {
    a.get(name).and_then(Value::as_u64)
}

/// The filters `read` and `follow` share.
fn filters() -> Vec<Param> {
    vec![
        Param::required("id", ParamType::Text, "The session (`console:list`)."),
        Param::optional(
            "since",
            ParamType::Int,
            "Only lines numbered above this: the last read's `next`, to follow.",
        ),
        Param::optional("tail", ParamType::Int, "Only the last n matching lines."),
        Param::optional("stream", ParamType::Text, "`out` or `err`."),
        Param::optional(
            "levels",
            ParamType::List,
            "Levels to keep: `error`, `warning`, `output`, `command`, `info`, `success`.",
        ),
        Param::optional(
            "text",
            ParamType::Text,
            "Text a line contains (case-insensitive).",
        ),
        Param::optional(
            "max",
            ParamType::Int,
            "At most this many lines (at most 5000).",
        ),
    ]
}

fn query(a: &Args) -> Query {
    Query {
        since: int(a, "since"),
        tail: int(a, "tail").map(|n| n as usize),
        stream: text(a, "stream").map(str::to_owned),
        levels: list(a, "levels"),
        text: text(a, "text").map(str::to_owned),
        max: int(a, "max").map(|n| n as usize),
    }
}

fn root(ctx: &Context) -> Result<std::path::PathBuf, String> {
    console::dir_for(ctx.workspace).ok_or_else(|| "the Work Space has no folder".to_owned())
}

impl Plugin for Console {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            id: "console".into(),
            version: crate::host_version(),
            api: HOST_API,
            links: Default::default(),
        }
    }

    fn load(&self, r: &mut Registrar) -> Result<(), String> {
        r.function(
            decl(
                "console:list",
                "Console sessions of this Work Space (every process PatchWork ran for the user: console lines, context-menu jobs), newest first: id, context, line, state (running, exited, failed, stopped), exit code, pid, times, line counts.",
                vec![
                    Param::optional("state", ParamType::Text, "Only sessions in this state."),
                    Param::optional("text", ParamType::Text, "Only sessions whose line or context contains this."),
                    Param::optional("max", ParamType::Int, "At most this many (default 50, at most 200)."),
                ],
                "{ sessions: List<Session>, truncated }",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let needle = text(a, "text").map(str::to_lowercase);
                let max = int(a, "max").unwrap_or(50).min(console::MAX_SESSIONS as u64) as usize;
                let mut sessions: Vec<console::Session> = console::list(&root(ctx)?)
                    .into_iter()
                    .filter(|s| text(a, "state").is_none_or(|st| s.state == st))
                    .filter(|s| {
                        needle.as_ref().is_none_or(|n| {
                            s.line.to_lowercase().contains(n) || s.context.to_lowercase().contains(n)
                        })
                    })
                    .collect();
                let truncated = sessions.len() > max;
                sessions.truncate(max);
                Ok(json!({ "sessions": sessions, "truncated": truncated }))
            }),
        )?;
        r.function(
            decl(
                "console:read",
                "A console session's output (redacted): its record and the matching lines with their numbers, stream, level and time; `next` to pass as `since` to read on; `truncated` when a bound cut it.",
                filters(),
                "{ session, lines: List<{ n, t, stream, level, text }>, next, truncated, dropped }",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let id = text(a, "id").unwrap_or_default();
                let r = console::read(&root(ctx)?, id, &query(a))?;
                serde_json::to_value(r).map_err(|e| e.to_string())
            }),
        )?;
        let mut follow = filters();
        follow.push(Param::optional(
            "wait",
            ParamType::Int,
            "Seconds to wait for new lines or the end (default 30, at most 60).",
        ));
        r.function(
            decl(
                "console:follow",
                "Like console:read from `since`, but waits (bounded) until new lines arrive or the session ends: follow a dev server or a build without polling tightly.",
                follow,
                "{ session, lines, next, truncated, dropped }",
            ),
            Box::new(|ctx: &Context, a: &Args| {
                let id = text(a, "id").unwrap_or_default();
                let wait = int(a, "wait").unwrap_or(30);
                let r = console::follow(&root(ctx)?, id, &query(a), wait)?;
                serde_json::to_value(r).map_err(|e| e.to_string())
            }),
        )?;
        Ok(())
    }
}

//! Events (ADR 0017, `docs/design/master-registry.md` §4b; Plugins Plus and NVSE's event handlers).
//! An event is declared with typed parameters before anyone dispatches or listens to it. A
//! handler is a plugin's registered function or a `Scope Function`, declared in the plugin's
//! `scripts` component, with a priority and per-parameter filters. Dispatch calls the matching
//! handlers in priority order, each bounded; a handler that fails is reported and the others
//! still run; one returning `true` stops the dispatch. A script handler runs on a scratch
//! document: it reads, and changes nothing.
use pw_script::catalogue::HandlerDecl;
use serde::Serialize;
use serde_json::{json, Value};

use crate::scripts::{self, HostFunctions, Scripts};
use crate::{Args, Context, Host, Param};

/// A declared event. Names are namespaced like functions: the core's use `core:`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventDecl {
    pub name: String,
    pub description: String,
    pub params: Vec<Param>,
    /// Whether `patchwork:event_dispatch` may raise it.
    pub allow_script_dispatch: bool,
    /// Whether handlers are dropped when plugins reload. Script handlers always are, since
    /// they come from the catalogue.
    pub flush_on_reload: bool,
}

/// What one handler did: its value and its whole console. A handler that reported an error
/// failed, whatever it returned.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HandlerRun {
    pub function: String,
    pub plugin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub messages: Vec<pw_script::Message>,
    pub reports_dropped: usize,
    pub counts: pw_script::Counts,
}

impl HandlerRun {
    pub fn failed(&self) -> bool {
        self.error.is_some() || self.counts.errors > 0
    }
}

/// One dispatch: its handlers in the order they ran, and whether one stopped it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dispatch {
    pub handlers: Vec<HandlerRun>,
    pub stopped: bool,
}

/// Whether `filters` accept `args`: each named parameter equals its filter, or a list holds it.
fn matches(filters: &serde_json::Map<String, Value>, args: &Args) -> bool {
    filters.iter().all(|(param, wanted)| match args.get(param) {
        Some(Value::Array(items)) => items.contains(wanted),
        Some(value) => value == wanted,
        None => false,
    })
}

/// The handlers listening to `event` for `args`, highest priority first; ties in plugin and
/// function order, so a dispatch never depends on load order.
fn listening<'a>(scripts: &'a Scripts, event: &str, args: &Args) -> Vec<&'a HandlerDecl> {
    let mut found: Vec<&HandlerDecl> = scripts
        .catalogue
        .handlers
        .iter()
        .filter(|h| h.event == event && matches(&h.filters, args))
        .collect();
    found.sort_by(|a, b| {
        (b.priority, &a.plugin, &a.function).cmp(&(a.priority, &b.plugin, &b.function))
    });
    found
}

/// How long one dispatch may take, handlers and anything they nest included.
const DISPATCH_TIME: std::time::Duration = std::time::Duration::from_secs(10);

/// Calls `event`'s handlers. An undeclared event is refused: one is declared before it's
/// dispatched. Handlers read and change nothing: they run with the navigation capability only,
/// under the caller's Cancel and deadline, and a nested dispatch spends what's left of the same
/// budget rather than starting another. Only a handler that didn't fail can stop the dispatch.
pub fn dispatch(
    host: &Host,
    scripts: &Scripts,
    event: &str,
    args: &Args,
    ctx: &Context,
) -> Result<Dispatch, String> {
    let decl = host
        .event(event)
        .ok_or_else(|| format!("no event `{event}` (see `patchwork events`)"))?;
    if let Some(p) = decl
        .params
        .iter()
        .find(|p| p.required && !args.contains_key(&p.name))
    {
        return Err(format!("`{event}` needs `{}`", p.name));
    }
    let invocation = ctx.invocation.handlers(DISPATCH_TIME)?;
    let nested = Context {
        workspace: ctx.workspace,
        plugins: ctx.plugins,
        plugin_dirs: ctx.plugin_dirs,
        cwd: ctx.cwd,
        invocation,
    };
    let functions = HostFunctions {
        host,
        ctx: Some(&nested),
    };
    let env = pw_script::Env {
        registry: &ctx.plugins.registry,
        functions: &functions,
        namespace: &scripts.namespace,
        execute: false,
    };
    let mut out = Dispatch::default();
    for h in listening(scripts, event, args) {
        let invocation = &nested.invocation;
        let left = invocation.handler_steps();
        let mut run = HandlerRun {
            function: h.function.clone(),
            plugin: h.plugin.clone(),
            result: None,
            error: None,
            messages: Vec::new(),
            reports_dropped: 0,
            counts: Default::default(),
        };
        if left == 0 || invocation.time_left().is_some_and(|t| t.is_zero()) {
            run.error = Some("this call's handler budget ran out".to_owned());
            out.handlers.push(run);
            break;
        }
        if h.function.contains(':') {
            invocation.spend_handler_steps(1000);
            match host.call(&h.function, args, &nested) {
                Ok(value) => run.result = Some(value),
                Err(e) => run.error = Some(e),
            }
        } else {
            let mut limits = pw_script::Limits {
                steps: u32::try_from(left).unwrap_or(u32::MAX).min(100_000),
                time: Some(std::time::Duration::from_secs(2)),
                ..pw_script::Limits::default()
            };
            limits.run.wall_clock = invocation.time_left();
            let finished =
                pw_script::run_function(&h.function, args, &env, &limits, &invocation.cancel);
            invocation.spend_handler_steps(u64::from(finished.steps));
            run.result = finished.value;
            run.error = finished.error.as_ref().map(scripts::describe);
            run.messages = finished.messages;
            run.reports_dropped = finished.reports_dropped;
            run.counts = finished.counts;
        }
        let stop = run.result == Some(Value::Bool(true)) && !run.failed();
        out.handlers.push(run);
        if stop {
            out.stopped = true;
            break;
        }
    }
    Ok(out)
}

/// `patchwork events`: every event and who listens, as NVSE can dump them.
pub fn list(host: &Host, scripts: &Scripts) -> Value {
    json!({
        "events": host.events(),
        "handlers": scripts.catalogue.handlers,
    })
}

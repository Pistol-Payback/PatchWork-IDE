//! The master registry (ADR 0017, `docs/design/master-registry.md`): the one place every
//! capability PatchWork has is registered — script functions and render plugins today; events
//! next. Plugins register through a [`Registrar`] handed to them at load, as NVSE plugins
//! register through `NVSEInterface`; built-in plugins ([`builtin`]) use the same calls.
//!
//! A registered function is exposed twice: to PatchScript (when its runtime lands) and to the
//! CLI (`patchwork functions`, `patchwork call <plugin>:<function>`), so an agent can write a
//! script or call the CLI. A render plugin registers for the file types it opens.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use pw_core::document::Document;
use pw_core::registry::Diagnostic;
pub use pw_plugins::info::{PluginLinks, PluginVersion};
use pw_plugins::Loaded;
use pw_store::workspace::Workspace;
use serde::Serialize;
use serde_json::{Map, Value};

pub mod acf;
pub mod admission;
pub mod architecture;
pub mod builtin;
pub mod console;
pub mod context;
pub mod docs;
pub mod environment;
pub mod events;
pub mod facts;
pub mod influence;
pub mod make;
pub mod native;
pub mod scripts;
pub mod trail;

/// The host interface version plugins are built against (NVSE `nvseVersion`); a plugin built
/// for another refuses to load at query.
pub const HOST_API: u32 = pw_plugin_abi::ABI_VERSION;
/// Functions one plugin may register (bounded, as every registry is).
pub const MAX_FUNCTIONS_PER_PLUGIN: usize = 256;
/// The largest ACF a function reads.
pub const MAX_ACF_BYTES: u64 = 16 * 1024 * 1024;

/// What a plugin says about itself at query (NVSE `PluginInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    /// Its id: the namespace of everything it registers (`<id>:<name>`).
    pub id: String,
    pub version: pw_plugins::info::PluginVersion,
    /// The [`HOST_API`] it was built against.
    pub api: u32,
    /// What it needs of other plugins (ADR 0032).
    pub links: pw_plugins::info::PluginLinks,
}

/// This build's version, as the built-in plugins report it.
pub(crate) fn host_version() -> pw_plugins::info::PluginVersion {
    pw_plugins::info::PluginVersion::parse(env!("CARGO_PKG_VERSION")).unwrap_or_default()
}

/// A plugin that brings code (ADR 0017: a plugin that is not scripts-only owns its code).
pub trait Plugin {
    fn info(&self) -> PluginInfo;
    /// Register everything it brings. Called once, after its query passed.
    fn load(&self, r: &mut Registrar) -> Result<(), String>;
}

/// A parameter's type, as scripts and the CLI pass it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ParamType {
    Text,
    /// A file path, relative to the caller's folder.
    Path,
    /// A block id in the ACF the call names.
    Block,
    Int,
    Bool,
    /// A list of text (`a,b,c` on the CLI).
    List,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Param {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: ParamType,
    pub required: bool,
    pub description: String,
    /// The only values it takes, when they're a closed set: published in its schema, so a client
    /// offers them instead of guessing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
}

impl Param {
    /// Close it to `values`.
    pub fn one_of(mut self, values: &[&str]) -> Param {
        self.values = values.iter().map(|v| (*v).to_owned()).collect();
        self
    }

    pub fn required(name: &str, ty: ParamType, description: &str) -> Param {
        Param {
            name: name.to_owned(),
            ty,
            required: true,
            description: description.to_owned(),
            values: vec![],
        }
    }
    pub fn optional(name: &str, ty: ParamType, description: &str) -> Param {
        Param {
            name: name.to_owned(),
            ty,
            required: false,
            description: description.to_owned(),
            values: vec![],
        }
    }
}

/// Whether a function changes anything. Every phase-1 function only reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Effects {
    Read,
    /// Reads, and may write local derived data only (the fact catalogue under `.patchwork`):
    /// never sources, claims or settings. Read-only callers (scripts' reads, `patchwork mcp`
    /// in its default profile) may call it; it is declared so they can tell.
    Derive,
    /// Writes intent only (ADR 0022): proposals, comments and decisions in the edits ACF, never
    /// a canonical file, so no analysis changes. `patchwork mcp` serves it in read mode, so an
    /// agent can answer and decide; scripts count it as a write.
    Intent,
    Write,
    /// Runs something, or changes this PatchWork itself: builds, launches, preferences. Never
    /// offered to a server that wasn't granted `execute`.
    Execute,
}

/// What this process can and can't do for its Work Space: a degraded Work Space still answers,
/// so an agent can read the problems and help repair them, and every answer can say what it
/// lacks. `problems` are the definition's and the plugins'; `limits` say what follows from them.
pub fn health(
    ws: &pw_store::workspace::Workspace,
    loaded: &pw_plugins::Loaded,
) -> serde_json::Value {
    let mut limits = Vec::new();
    let missing: Vec<&str> = ws
        .roots
        .iter()
        .filter(|r| !r.exists && r.role == pw_store::workspace::Role::Primary)
        .map(|r| r.id.as_str())
        .collect();
    if !missing.is_empty() {
        limits.push(format!(
            "primary roots missing ({}): their code and plugins are not here. In a worktree, name them with --root-path <id>=<path> or PW_ROOTS",
            missing.join(", ")
        ));
    }
    let acf = ws.acf.as_ref().filter(|a| a.is_file());
    if ws.acf.is_some() && acf.is_none() {
        limits.push(
            "the Work Space's dedicated ACF is missing: no Systems to answer from".to_owned(),
        );
    }
    // A block type no pack defines: it's locked, and what reads the file can't use it.
    if let Some(Ok(view)) = acf.map(|a| pw_store::mount::View::open(a, &loaded.registry)) {
        let unknown: std::collections::BTreeSet<&str> = view
            .acf
            .blocks()
            .map(|b| b.ty)
            .filter(|t| loaded.registry.get(t).is_none())
            .collect();
        if !unknown.is_empty() {
            limits.push(format!(
                "block types with no loaded block type pack ({}): functions over them are unavailable",
                unknown.into_iter().take(8).collect::<Vec<_>>().join(", ")
            ));
        }
    }
    if let Some(e) = ws.edits.as_ref().filter(|e| !e.is_file()) {
        limits.push(format!(
            "the edits ACF {} is missing: influence state is unavailable, so writes are refused",
            e.display()
        ));
    }
    let problems: Vec<String> = ws
        .problems
        .iter()
        .cloned()
        .chain(
            loaded
                .diagnostics
                .iter()
                .map(|d| format!("{} {}: {}", d.rule, d.subject, d.message)),
        )
        .take(32)
        .collect();
    serde_json::json!({ "degraded": !limits.is_empty(), "limits": limits, "problems": problems })
}

/// What a client of `patchwork mcp` may do: a server-side profile named in the client's
/// configuration, because MCP carries no client-side grant. It bounds the MCP surface only: an
/// agent with a shell can still run `patchwork call` (agent-workflow).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Capability {
    /// Reads, and local derived data.
    Navigation,
    /// Proposals, comments and decisions: never a canonical file.
    Intent,
    /// Canonical documents.
    Edit,
    /// Builds, launches, settings.
    Execute,
}

impl Capability {
    pub fn parse(s: &str) -> Option<Capability> {
        Some(match s {
            "navigation" => Capability::Navigation,
            "intent" => Capability::Intent,
            "edit" => Capability::Edit,
            "execute" => Capability::Execute,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Capability::Navigation => "navigation",
            Capability::Intent => "intent",
            Capability::Edit => "edit",
            Capability::Execute => "execute",
        }
    }
}

impl Effects {
    /// The capability a function with these effects needs.
    pub fn capability(self) -> Capability {
        match self {
            Effects::Read | Effects::Derive => Capability::Navigation,
            Effects::Intent => Capability::Intent,
            Effects::Write => Capability::Edit,
            Effects::Execute => Capability::Execute,
        }
    }
}

/// A function as declared (NVSE `CommandInfo`): `name` is `<plugin>:<function>`; several
/// versions of one name may be registered, and a caller may name the one it was written for
/// (NVSE `RegisterTypedCommandVersion`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionDecl {
    pub name: String,
    pub version: u32,
    pub description: String,
    pub params: Vec<Param>,
    /// What it returns, in words (`List<Diagnostic>`).
    pub returns: String,
    /// The same as a JSON Schema, when it's declared: an object, open to more properties.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
    pub effects: Effects,
    /// What two jobs calling it would share (a port, a database, a file: ADR 0025 decision 14):
    /// `None` declares nothing, so a script calling it can't be shown isolated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shares: Option<Vec<String>>,
    /// Its part in a handle's life, for `run:start`, `run:wait` and `run:expect`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handle: Option<pw_script::HandleRole>,
    /// Right-click actions it offers on blocks (ADR 0018: Rebuild on a repository). Any render
    /// plugin's context menu lists the actions that apply to the clicked block.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    /// The text viewer API (design `ide-canvas-and-acf-plugin.md` §4, phase C4): file patterns
    /// (`*.acf`) whose text this function highlights. Such a function takes `text` and returns
    /// `{ spans: [[from, to, kind]…], truncated }` (byte offsets into the text; kinds such as
    /// `key`, `string`, `number`, `literal`, `type`, `id`, `ref`, `comment`), which the IDE maps
    /// to its theme.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub highlights: Vec<String>,
}

/// Why a call failed, for a client to act on: `code` is stable, `message` is for reading, and
/// `recovery` says what to do instead. A handler raises one with [`Failure::text`]; any other
/// error is `function.failed`. The codes are listed in `docs/contracts/cli.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct Failure {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<String>,
    /// The values or arguments it would have accepted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed: Vec<String>,
    /// What it did before failing, when that's worth reading: a script's console and outcome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Box<Value>>,
}

impl Failure {
    pub fn new(code: &str, message: impl Into<String>) -> Failure {
        Failure {
            code: code.to_owned(),
            message: message.into(),
            recovery: None,
            allowed: vec![],
            result: None,
        }
    }

    pub fn result(mut self, result: Value) -> Failure {
        self.result = Some(Box::new(result));
        self
    }

    pub fn recovery(mut self, how: impl Into<String>) -> Failure {
        self.recovery = Some(how.into());
        self
    }

    pub fn allowed(mut self, values: Vec<String>) -> Failure {
        self.allowed = values;
        self
    }

    /// As a handler's error text. This crosses the plugin ABI, whose errors are strings.
    pub fn text(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| self.message.clone())
    }

    /// Back from an error's text.
    pub fn read(text: &str) -> Failure {
        serde_json::from_str::<Failure>(text)
            .unwrap_or_else(|_| Failure::new("function.failed", text))
    }
}

impl FunctionDecl {
    pub fn with_output(mut self, schema: Value) -> Self {
        self.output = Some(schema);
        self
    }
    pub fn with_actions(mut self, actions: Vec<Action>) -> Self {
        self.actions = actions;
        self
    }
    pub fn with_highlights(mut self, files: &[&str]) -> Self {
        self.highlights = files.iter().map(|f| (*f).to_owned()).collect();
        self
    }
}

/// Whether file name `name` (lowercase) matches pattern `p` (`*`, `*.ext`, or a full name).
fn file_matches(name: &str, pattern: &str) -> bool {
    let p = pattern.to_lowercase();
    match p.strip_prefix('*') {
        Some("") => true,
        Some(suffix) => name.ends_with(suffix),
        None => name == p,
    }
}

/// A context-menu action a function offers: its label, the block types it applies to (subtypes
/// included), the arguments it passes as they are, and the parameter that receives the keys of
/// the blocks it was invoked on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    pub label: String,
    pub applies_to: Vec<String>,
    pub args: Map<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<String>,
}

/// Events one call may nest, and the handler steps all of them may spend.
pub const MAX_DISPATCH_DEPTH: u32 = 4;
pub const MAX_HANDLER_STEPS: u64 = 1_000_000;

/// What a call runs under, carried through nested host calls so nothing starts another
/// allowance: what its caller may do, its Cancel and deadline, the handler work left, and how
/// deep it is. A nested call can only narrow these.
#[derive(Debug, Clone)]
pub struct Invocation {
    capabilities: Vec<Capability>,
    pub cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub deadline: Option<std::time::Instant>,
    handler_steps: std::sync::Arc<std::sync::atomic::AtomicU64>,
    depth: u32,
}

impl Invocation {
    /// A call from the user's own process: every capability, a fresh Cancel, no deadline.
    pub fn top() -> Invocation {
        Invocation {
            capabilities: vec![
                Capability::Navigation,
                Capability::Intent,
                Capability::Edit,
                Capability::Execute,
            ],
            cancel: Default::default(),
            deadline: None,
            handler_steps: std::sync::Arc::new(MAX_HANDLER_STEPS.into()),
            depth: 0,
        }
    }

    /// This invocation with a Cancel someone else holds.
    pub fn with_cancel(mut self, cancel: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Self {
        self.cancel = cancel;
        self
    }

    /// This invocation limited to `capabilities`: never more than it had.
    pub fn with_capabilities(&self, capabilities: &[Capability]) -> Invocation {
        let mut narrowed = self.clone();
        narrowed.capabilities.retain(|c| capabilities.contains(c));
        narrowed
    }

    pub fn allows(&self, capability: Capability) -> bool {
        self.capabilities.contains(&capability)
    }

    /// What an event's handlers run under: read-only, one level deeper, and within `time`.
    pub fn handlers(&self, time: std::time::Duration) -> Result<Invocation, String> {
        if self.depth >= MAX_DISPATCH_DEPTH {
            return Err(format!(
                "events nest deeper than {MAX_DISPATCH_DEPTH} dispatches"
            ));
        }
        let mut nested = self.with_capabilities(&[Capability::Navigation]);
        nested.depth += 1;
        let until = std::time::Instant::now() + time;
        nested.deadline = Some(self.deadline.map_or(until, |d| d.min(until)));
        Ok(nested)
    }

    /// Handler steps left in this whole call.
    pub fn handler_steps(&self) -> u64 {
        self.handler_steps
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Charges `steps` against the handler steps left.
    pub fn spend_handler_steps(&self, steps: u64) {
        let left = &self.handler_steps;
        let _ = left.fetch_update(
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
            |n| Some(n.saturating_sub(steps)),
        );
    }

    /// The time left, for a limit that takes one.
    pub fn time_left(&self) -> Option<std::time::Duration> {
        self.deadline
            .map(|d| d.saturating_duration_since(std::time::Instant::now()))
    }
}

/// A document a function reads: a snapshot this process holds, or, in a library, one its host does.
#[derive(Clone)]
pub enum Snapshot<'a> {
    Owned(std::sync::Arc<Document>),
    Shared(&'a pw_core::document::PwDocument),
}

impl std::ops::Deref for Snapshot<'_> {
    type Target = pw_core::document::PwDocument;

    fn deref(&self) -> &pw_core::document::PwDocument {
        match self {
            Snapshot::Owned(d) => d,
            Snapshot::Shared(d) => d,
        }
    }
}

/// What a function runs with: the Work Space, the loaded plugin data (and the folders it came
/// from), the caller's folder, and what this call runs under.
pub struct Context<'a> {
    pub workspace: &'a Workspace,
    pub plugins: &'a Loaded,
    pub plugin_dirs: &'a [PathBuf],
    pub cwd: &'a Path,
    pub invocation: Invocation,
}

impl Context<'_> {
    /// `rel` against the caller's folder. A path that isn't there and starts with a root's id
    /// is a Work Space path (`<root id>/<path in the root>`), as a script's `this.Path` is.
    pub fn path(&self, rel: &str) -> PathBuf {
        let p = Path::new(rel);
        if p.is_absolute() {
            return p.to_path_buf();
        }
        let joined = self.cwd.join(p);
        if joined.exists() {
            return joined;
        }
        rel.split_once('/')
            .and_then(|(id, rest)| {
                let root = self.workspace.roots.iter().find(|r| r.id == id)?;
                Some(root.path.join(rest))
            })
            .unwrap_or(joined)
    }

    /// The ACF at `rel`, bounded by [`MAX_ACF_BYTES`]. During a script's call of a registered
    /// function, the run's own document reads as the run's candidate (S0), never the saved
    /// file.
    pub fn acf(&self, rel: &str) -> Result<Snapshot<'_>, String> {
        let path = self.path(rel);
        if let Some(doc) = native::shared(&path) {
            return doc.map(Snapshot::Shared);
        }
        if let Some(doc) = candidate::of(&path) {
            return doc.map(Snapshot::Owned);
        }
        // An edit through this process's session is what it reads next (H1).
        if let Some(v) = acf::sessions().open_view(&path) {
            return Ok(Snapshot::Owned(v.acf));
        }
        let len = std::fs::metadata(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .len();
        if len > MAX_ACF_BYTES {
            return Err(format!(
                "{}: {len} bytes exceeds the {MAX_ACF_BYTES}-byte limit",
                path.display()
            ));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        pw_core::encoding::read_document(&bytes, &self.plugins.registry)
            .map(|d| Snapshot::Owned(std::sync::Arc::new(d)))
            .map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// A function's arguments, checked against its declaration.
pub type Args = Map<String, Value>;
pub type Handler = Box<dyn Fn(&Context, &Args) -> Result<Value, String> + Send + Sync>;

struct Function {
    plugin: String,
    decl: FunctionDecl,
    handler: Handler,
}

/// What a render plugin opens: ACFs through the render profiles that admit them, or any file of
/// its types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Accepts {
    Profiles,
    Any,
}

/// Makes a fresh instance of a render plugin.
pub type MakeRenderPlugin =
    std::sync::Arc<dyn Fn() -> Box<dyn pw_render::RenderPlugin> + Send + Sync>;

/// A render plugin as registered (ADR 0017): its id (`knowledge-graph@1`, as profiles name
/// it), the file types it opens, and how it is made.
#[derive(Clone)]
pub struct RenderPluginDecl {
    pub id: String,
    pub label: String,
    /// Globs or extensions it opens (`*.acf`, `*.json`).
    pub files: Vec<String>,
    pub accepts: Accepts,
    /// Higher is preferred among those that open a file.
    pub priority: i32,
    pub make: MakeRenderPlugin,
}

impl RenderPluginDecl {
    /// A render plugin declaration whose instances `make` builds.
    pub fn new(
        id: &str,
        label: &str,
        files: &[&str],
        accepts: Accepts,
        priority: i32,
        make: impl Fn() -> Box<dyn pw_render::RenderPlugin> + Send + Sync + 'static,
    ) -> RenderPluginDecl {
        RenderPluginDecl {
            id: id.to_owned(),
            label: label.to_owned(),
            files: files.iter().map(|f| (*f).to_owned()).collect(),
            accepts,
            priority,
            make: std::sync::Arc::new(make),
        }
    }
}

struct RenderEntry {
    plugin: String,
    decl: RenderPluginDecl,
}

/// One registered render plugin, as listed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderPluginInfo {
    pub id: String,
    pub label: String,
    pub plugin: String,
    pub files: Vec<String>,
    pub accepts: Accepts,
    pub priority: i32,
}

/// One registered function, as listed (`patchwork functions`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionInfo {
    pub plugin: String,
    #[serde(flatten)]
    pub decl: FunctionDecl,
}

/// The master registry.
#[derive(Default)]
pub struct Host {
    plugins: Vec<PluginInfo>,
    functions: BTreeMap<String, Vec<Function>>,
    renderers: Vec<RenderEntry>,
    natives: Vec<native::NativeStatus>,
    events: BTreeMap<String, events::EventDecl>,
    pub diagnostics: Vec<Diagnostic>,
}

/// What a plugin registers through while it loads (NVSE `NVSEInterface`): everything is
/// namespaced to the plugin.
pub struct Registrar<'a> {
    host: &'a mut Host,
    plugin: String,
    functions: usize,
}

fn diag(rule: &'static str, subject: &str, message: String) -> Diagnostic {
    Diagnostic {
        rule,
        subject: subject.to_owned(),
        message,
    }
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '.'))
}

impl Registrar<'_> {
    /// The plugin registering (NVSE `GetPluginHandle`).
    pub fn plugin(&self) -> &str {
        &self.plugin
    }

    /// Declare an event (ADR 0017), before anything dispatches or listens to it. Its name is
    /// `<this plugin>:<name>`; `core:` is the IDE's.
    pub fn event(&mut self, decl: events::EventDecl) -> Result<(), String> {
        let (space, _) = decl
            .name
            .split_once(':')
            .ok_or_else(|| format!("`{}` is not `<plugin>:<name>`", decl.name))?;
        if space != self.plugin && !(space == "core" && self.plugin == "patchwork") {
            return Err(format!("`{}` isn't this plugin's event", decl.name));
        }
        if self.host.events.contains_key(&decl.name) {
            return Err(format!("`{}` is declared twice", decl.name));
        }
        self.host.events.insert(decl.name.clone(), decl);
        Ok(())
    }

    /// Register a function. Its name must be `<this plugin>:<name>`; a name and version may be
    /// registered once.
    pub fn function(&mut self, decl: FunctionDecl, handler: Handler) -> Result<(), String> {
        // The ACF foundation functions are the IDE's (H1): the built-in plugin registers them;
        // another plugin's registration of one is reported and skipped, never fatal, so the
        // rest of what it registers (an `acf` plugin's renderers) still loads.
        let reserved = acf::RESERVED.contains(&decl.name.as_str());
        if reserved && self.plugin != builtin::PLUGIN {
            self.host.diagnostics.push(diag(
                "plugin.function-reserved",
                &self.plugin,
                format!(
                    "`{}` is the IDE's own function; this registration is ignored",
                    decl.name
                ),
            ));
            return Ok(());
        }
        let local = match decl.name.strip_prefix(&format!("{}:", self.plugin)) {
            Some(l) => l,
            None if reserved => decl.name.split_once(':').map_or("", |(_, l)| l),
            None => {
                return Err(format!(
                    "`{}` is not in the namespace `{}:`",
                    decl.name, self.plugin
                ))
            }
        };
        if !valid_name(local) {
            return Err(format!(
                "`{}`: names are lowercase letters, digits, `_`, `-`, `.`",
                decl.name
            ));
        }
        if decl.version == 0 {
            return Err(format!("`{}`: versions start at 1", decl.name));
        }
        if self.functions >= MAX_FUNCTIONS_PER_PLUGIN {
            return Err(format!(
                "`{}` registers more than {MAX_FUNCTIONS_PER_PLUGIN} functions",
                self.plugin
            ));
        }
        let versions = self.host.functions.entry(decl.name.clone()).or_default();
        if versions.iter().any(|f| f.decl.version == decl.version) {
            return Err(format!(
                "`{}@{}` is already registered",
                decl.name, decl.version
            ));
        }
        versions.push(Function {
            plugin: self.plugin.clone(),
            decl,
            handler,
        });
        versions.sort_by_key(|f| f.decl.version);
        self.functions += 1;
        Ok(())
    }

    /// Register a render plugin for its file types. Its id must be unique.
    pub fn render_plugin(&mut self, decl: RenderPluginDecl) -> Result<(), String> {
        if self.host.renderers.iter().any(|r| r.decl.id == decl.id) {
            return Err(format!("render plugin `{}` is already registered", decl.id));
        }
        if decl.files.is_empty() {
            return Err(format!("render plugin `{}` names no file types", decl.id));
        }
        self.host.renderers.push(RenderEntry {
            plugin: self.plugin.clone(),
            decl,
        });
        Ok(())
    }
}

/// The plugins in `dirs`, queried and put through plugin info (ADR 0032), in the user's order.
fn ordered(dirs: &[PathBuf]) -> Loaded {
    let store = admission::Store::load();
    let order = pw_store::prefs::load().plugin_order;
    pw_plugins::load_queried(dirs, &order, &|p| native::query(p, &store))
}

/// Keep an order plugin info corrected, as Plugins Plus writes its back. An order nobody set
/// stays unset: it's corrected the same way every time.
fn save_corrected(loaded: &Loaded) {
    let mut prefs = pw_store::prefs::load();
    if !loaded.corrected || prefs.plugin_order.is_empty() {
        return;
    }
    prefs.plugin_order = loaded
        .plugins
        .iter()
        .map(|p| p.manifest.id.clone())
        .collect();
    let _ = pw_store::prefs::save(&prefs);
}

/// A parse of `name@version`.
fn split_version(name: &str) -> Result<(&str, Option<u32>), String> {
    match name.split_once('@') {
        None => Ok((name, None)),
        Some((n, v)) => v
            .parse()
            .map(|v| (n, Some(v)))
            .map_err(|_| format!("`{name}`: the version after `@` is a number")),
    }
}

/// `value` as `ty`. Text from the CLI is converted (`3` → 3, `true`, `a,b` → a list).
fn coerce(name: &str, ty: ParamType, value: &Value) -> Result<Value, String> {
    let bad = || format!("`{name}` is not a {ty:?}");
    Ok(match (ty, value) {
        (ParamType::Text | ParamType::Path | ParamType::Block, Value::String(_)) => value.clone(),
        (ParamType::Int, Value::Number(n)) if n.is_i64() => value.clone(),
        (ParamType::Int, Value::String(s)) => {
            Value::from(s.trim().parse::<i64>().map_err(|_| bad())?)
        }
        (ParamType::Bool, Value::Bool(_)) => value.clone(),
        (ParamType::Bool, Value::String(s)) => match s.as_str() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => return Err(bad()),
        },
        (ParamType::List, Value::Array(a)) if a.iter().all(Value::is_string) => value.clone(),
        (ParamType::List, Value::String(s)) => Value::Array(
            s.split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(|x| Value::String(x.to_owned()))
                .collect(),
        ),
        _ => return Err(bad()),
    })
}

impl Host {
    /// A host with PatchWork's built-in plugins loaded ([`builtin::plugins`]).
    pub fn builtin() -> Host {
        let mut host = Host::default();
        for p in builtin::plugins() {
            host.load(p.as_ref());
        }
        host
    }

    /// The built-in plugins, then every native component of the plugins in `dirs` whose library
    /// the user allowed ([`admission`]). Components not yet decided are listed as `pending`
    /// with a `plugin.native-unconfirmed` diagnostic; nothing loads without consent.
    pub fn with_plugins(dirs: &[PathBuf]) -> Host {
        let mut host = Host::builtin();
        host.load_natives(dirs);
        host
    }

    /// Admit and load the native components of the plugins in `dirs`.
    pub fn load_natives(&mut self, dirs: &[PathBuf]) {
        // In the load order: a later plugin's render plugins rank first (`views_for`).
        let data = ordered(dirs);
        let store = admission::Store::load();
        for p in &data.plugins {
            for c in &p.natives {
                let s = native::admit_and_load(self, &p.manifest.id, c, &store);
                let say = |rule, message: String| diag(rule, &p.manifest.id, message);
                match s.state {
                    "pending" => self.diagnostics.push(say(
                        "plugin.native-unconfirmed",
                        format!(
                            "`{}` wants to load native code ({}); allow it in the Warnings dropdown or with `patchwork plugins allow {}`",
                            c.title,
                            c.library.display(),
                            p.manifest.id
                        ),
                    )),
                    "missing" => self.diagnostics.push(say(
                        "plugin.native-missing",
                        format!("`{}` is not built: {}", c.title, c.library.display()),
                    )),
                    "failed" => self.diagnostics.push(say(
                        "plugin.native-failed",
                        format!(
                            "`{}`: {}",
                            c.title,
                            s.message.clone().unwrap_or_default()
                        ),
                    )),
                    _ => {}
                }
                self.natives.push(s);
            }
            for c in &p.language_packs {
                let s = native::admit_pack(&p.manifest.id, c, &store);
                let say = |rule, message: String| diag(rule, &p.manifest.id, message);
                match s.state {
                    "pending" => self.diagnostics.push(say(
                        "plugin.native-unconfirmed",
                        format!(
                            "`{}` wants to run a program ({}); allow it in the Warnings dropdown or with `patchwork plugins allow {}`",
                            c.title,
                            c.program.display(),
                            p.manifest.id
                        ),
                    )),
                    "missing" => self.diagnostics.push(say(
                        "plugin.native-missing",
                        format!("`{}` is not built: {}", c.title, c.program.display()),
                    )),
                    "failed" => self.diagnostics.push(say(
                        "plugin.native-failed",
                        format!(
                            "`{}`: {}",
                            c.title,
                            s.message.clone().unwrap_or_default()
                        ),
                    )),
                    _ => {}
                }
                self.natives.push(s);
            }
        }
    }

    /// Admit the language packs of the plugins in `dirs` and nothing else: what a command that
    /// reads code needs, without loading a host.
    pub fn load_language_packs(dirs: &[PathBuf]) {
        let data = ordered(dirs);
        let store = admission::Store::load();
        for p in &data.plugins {
            for c in &p.language_packs {
                native::admit_pack(&p.manifest.id, c, &store);
            }
        }
    }

    /// Native components seen by [`Host::load_natives`], with their state.
    pub fn natives(&self) -> &[native::NativeStatus] {
        &self.natives
    }

    /// Record the user's decision for every library and program of `plugin` in `dirs`, as its bytes
    /// are now. Only the user's own command or click calls this.
    pub fn decide(
        plugin: &str,
        allow: bool,
        dirs: &[PathBuf],
    ) -> Result<Vec<admission::Entry>, String> {
        let data = pw_plugins::load(dirs);
        let p = data
            .plugins
            .iter()
            .find(|p| p.manifest.id == plugin)
            .ok_or_else(|| format!("no plugin `{plugin}`"))?;
        let files = p
            .natives
            .iter()
            .map(|c| &c.library)
            .chain(p.language_packs.iter().map(|c| &c.program));
        if files.clone().next().is_none() {
            return Err(format!("`{plugin}` has no native code to decide on"));
        }
        let mut store = admission::Store::load();
        let decision = if allow {
            admission::Decision::Allow
        } else {
            admission::Decision::Deny
        };
        let entries = files
            .map(|f| store.decide(plugin, f, decision))
            .collect::<Result<Vec<_>, _>>()?;
        store.save()?;
        Ok(entries)
    }

    /// Query then load one plugin (NVSE `NVSEPlugin_Query` / `NVSEPlugin_Load`). A plugin built
    /// for another host API, or one already loaded, is refused with a diagnostic; a plugin that
    /// fails while loading is reported, and what it registered before failing stays.
    pub fn load(&mut self, p: &dyn Plugin) {
        let info = p.info();
        if info.api != HOST_API {
            self.diagnostics.push(diag(
                "host.api-version",
                &info.id,
                format!("built for host API {}, this is {HOST_API}", info.api),
            ));
            return;
        }
        if !valid_name(&info.id) || self.plugins.iter().any(|x| x.id == info.id) {
            self.diagnostics.push(diag(
                "host.plugin-unique",
                &info.id,
                "plugin id is invalid or already loaded".into(),
            ));
            return;
        }
        let mut r = Registrar {
            host: self,
            plugin: info.id.to_owned(),
            functions: 0,
        };
        if let Err(e) = p.load(&mut r) {
            self.diagnostics.push(diag("host.plugin-load", &info.id, e));
        }
        self.plugins.push(info);
    }

    pub fn plugins(&self) -> &[PluginInfo] {
        &self.plugins
    }

    /// A declared event.
    pub fn event(&self, name: &str) -> Option<&events::EventDecl> {
        self.events.get(name)
    }

    /// Every declared event, in name order.
    pub fn events(&self) -> Vec<&events::EventDecl> {
        self.events.values().collect()
    }

    /// Every function, newest version of each name first within its name, names in order.
    pub fn functions(&self) -> Vec<FunctionInfo> {
        self.functions
            .values()
            .flat_map(|vs| vs.iter().rev())
            .map(|f| FunctionInfo {
                plugin: f.plugin.clone(),
                decl: f.decl.clone(),
            })
            .collect()
    }

    /// Why `base` is not registered, said plainly: when its plugin's native code is waiting for
    /// the user's decision, was denied, is not built or failed to load, the function would come
    /// from that code (ADR 0017).
    fn why_missing(&self, base: &str) -> String {
        let plugin = base.split(':').next().unwrap_or(base);
        let reason = self
            .natives()
            .iter()
            .filter(|n| n.plugin == plugin)
            .find_map(|n| match n.state {
                "pending" => Some(format!(
                    "`{plugin}`'s native code is waiting for your decision (it was never allowed, or its bytes changed since): allow it in the Warnings dropdown, or run `patchwork plugins allow {plugin}` yourself"
                )),
                "denied" => Some(format!(
                    "you denied `{plugin}`'s native code as it is now; `patchwork plugins allow {plugin}` changes that"
                )),
                "missing" => Some(format!(
                    "`{plugin}`'s native library is not built ({}); build its plugins repository",
                    n.library.display()
                )),
                "failed" => Some(format!(
                    "`{plugin}`'s native library failed to load: {}",
                    n.message.clone().unwrap_or_default()
                )),
                _ => None,
            });
        match reason {
            Some(r) => format!("no function `{base}`: {r}"),
            None => format!("no function `{base}` (see `patchwork functions`)"),
        }
    }

    /// The context-menu actions that apply to a block of type `ty`: `(function, action)`, in
    /// function-name order (each function's newest version).
    pub fn actions_for(
        &self,
        ty: &str,
        reg: &pw_core::registry::Registry,
    ) -> Vec<(String, Action)> {
        let mut out = Vec::new();
        for (name, versions) in &self.functions {
            let Some(f) = versions.last() else { continue };
            for a in &f.decl.actions {
                if a.applies_to.iter().any(|t| reg.matches(ty, t)) {
                    out.push((name.clone(), a.clone()));
                }
            }
        }
        out
    }

    /// Call `name` (or `name@version`; the newest when none is named) with `args`, checked
    /// against its declaration: unknown and missing arguments are refused, text is converted to
    /// the declared types.
    pub fn call(&self, name: &str, args: &Args, ctx: &Context) -> Result<Value, String> {
        self.attempt(name, args, ctx).map_err(|f| f.message)
    }

    /// [`Host::call`], with the failure a client can act on.
    pub fn attempt(&self, name: &str, args: &Args, ctx: &Context) -> Result<Value, Failure> {
        let invalid = |e: String| Failure::new("argument.invalid", e);
        let (base, version) = split_version(name).map_err(invalid)?;
        let versions = self
            .functions
            .get(base)
            .ok_or_else(|| self.unknown_function(base))?;
        let f = match version {
            Some(v) => versions
                .iter()
                .find(|f| f.decl.version == v)
                .ok_or_else(|| {
                    Failure::new("function.version", format!("`{base}` has no version {v}"))
                        .allowed(
                            versions
                                .iter()
                                .map(|f| f.decl.version.to_string())
                                .collect(),
                        )
                })?,
            None => versions.last().ok_or_else(|| self.unknown_function(base))?,
        };
        let needs = f.decl.effects.capability();
        if !ctx.invocation.allows(needs) {
            return Err(Failure::new(
                "capability.missing",
                format!("`{base}` needs the `{}` capability", needs.name()),
            ));
        }
        let names = || f.decl.params.iter().map(|p| p.name.clone()).collect();
        let mut checked = Args::new();
        for (k, v) in args {
            let p = f.decl.params.iter().find(|p| p.name == *k).ok_or_else(|| {
                Failure::new(
                    "argument.unknown",
                    format!("`{base}` takes no argument `{k}`"),
                )
                .allowed(names())
            })?;
            let value = coerce(k, p.ty, v).map_err(invalid)?;
            if !p.values.is_empty()
                && !value
                    .as_str()
                    .is_some_and(|s| p.values.iter().any(|x| x == s))
            {
                return Err(invalid(format!("`{k}` can't be {value}")).allowed(p.values.clone()));
            }
            checked.insert(k.clone(), value);
        }
        if let Some(p) = f
            .decl
            .params
            .iter()
            .find(|p| p.required && !checked.contains_key(&p.name))
        {
            return Err(Failure::new(
                "argument.missing",
                format!("`{base}` needs `{}` ({:?})", p.name, p.ty),
            )
            .recovery(p.description.clone())
            .allowed(names()));
        }
        (f.handler)(ctx, &checked).map_err(|e| Failure::read(&e))
    }

    /// Why `base` isn't callable, with the nearest names when it's a guess.
    fn unknown_function(&self, base: &str) -> Failure {
        let why = self.why_missing(base);
        if !why.ends_with("(see `patchwork functions`)") {
            return Failure::new("plugin.unavailable", why);
        }
        let word = base.rsplit(':').next().unwrap_or(base);
        let near: Vec<String> = self
            .functions
            .keys()
            .filter(|n| {
                let tail = n.rsplit(':').next().unwrap_or(n);
                tail.contains(word) || word.contains(tail)
            })
            .take(8)
            .cloned()
            .collect();
        Failure::new("function.unknown", why)
            .recovery("`patchwork functions` lists every function")
            .allowed(near)
    }

    pub fn render_plugins(&self) -> Vec<RenderPluginInfo> {
        self.renderers
            .iter()
            .map(|r| RenderPluginInfo {
                id: r.decl.id.to_owned(),
                label: r.decl.label.clone(),
                plugin: r.plugin.clone(),
                files: r.decl.files.clone(),
                accepts: r.decl.accepts,
                priority: r.decl.priority,
            })
            .collect()
    }

    /// The render plugins registered for `path`'s type, the winner first: a plugin later in the
    /// load order before an earlier one, then by priority. The built-in text viewer (`*`, the
    /// first plugin) is last.
    /// The function that highlights `path`'s text (phase C4), if one declares its type: the
    /// latest-loaded plugin's wins, as for views.
    pub fn highlighter_for(&self, path: &Path) -> Option<String> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())?;
        let rank = |f: &str| {
            let plugin = f.split(':').next().unwrap_or_default();
            self.plugins.iter().position(|p| p.id == plugin)
        };
        self.functions()
            .into_iter()
            .filter(|f| f.decl.highlights.iter().any(|p| file_matches(&name, p)))
            .max_by_key(|f| rank(&f.decl.name))
            .map(|f| f.decl.name)
    }

    pub fn views_for(&self, path: &Path) -> Vec<RenderPluginInfo> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let matches = |pattern: &str| file_matches(&name, pattern);
        let mut out: Vec<RenderPluginInfo> = self
            .render_plugins()
            .into_iter()
            .filter(|r| r.files.iter().any(|f| matches(f)))
            .collect();
        let rank = |plugin: &str| self.plugins.iter().position(|p| p.id == plugin);
        out.sort_by_key(|r| {
            (
                std::cmp::Reverse(rank(&r.plugin)),
                std::cmp::Reverse(r.priority),
            )
        });
        out
    }

    /// The render plugin a profile names, made fresh.
    pub fn render_plugin(&self, id: &str) -> Option<Box<dyn pw_render::RenderPlugin>> {
        self.renderers
            .iter()
            .find(|r| r.decl.id == id)
            .map(|r| (r.decl.make)())
    }

    /// Plugin data from `dirs` ([`pw_plugins::load`]) with every render profile checked against
    /// the registered render plugins: a profile naming one this host does not have is left out
    /// (`renderer.plugin-known`).
    pub fn load_plugins(&self, dirs: &[PathBuf]) -> Loaded {
        let mut loaded = ordered(dirs);
        crate::acf::documents().set_registry(&loaded.registry);
        save_corrected(&loaded);
        let known: Vec<&str> = self.renderers.iter().map(|r| r.decl.id.as_str()).collect();
        let mut kept = Vec::new();
        for p in std::mem::take(&mut loaded.profiles) {
            if known.contains(&p.profile.plugin.as_str()) {
                kept.push(p);
            } else {
                loaded.diagnostics.push(diag(
                    "renderer.plugin-known",
                    &p.id,
                    format!(
                        "render plugin `{}` is not registered ({known:?})",
                        p.profile.plugin
                    ),
                ));
            }
        }
        loaded.profiles = kept;
        loaded
    }
}

/// An argument the declaration says is there (required, or optional and given).
pub fn text<'a>(args: &'a Args, name: &str) -> Option<&'a str> {
    args.get(name).and_then(|v| v.as_str())
}

pub fn list(args: &Args, name: &str) -> Vec<String> {
    args.get(name)
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;

/// The run's candidate for registered functions a script calls (S0): set only around one call
/// on the calling thread, keyed by the document's path and edit generation, so `Context::acf`
/// reads the candidate a script sees. Native plugin functions read files themselves and do not
/// see it (their ACF functions move into the IDE, design §1).
#[doc(hidden)]
pub mod candidate {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use pw_core::acf::ConceptFile;
    use pw_core::document::Document;

    struct Current {
        path: PathBuf,
        generation: u64,
        /// Laid out when it's published, so reading it costs nothing and a reader sees one snapshot.
        doc: Result<Arc<Document>, String>,
        active: bool,
    }

    thread_local! {
        static CURRENT: RefCell<Option<Current>> = const { RefCell::new(None) };
    }

    fn same(a: &Path, b: &Path) -> bool {
        a == b
            || match (a.canonicalize(), b.canonicalize()) {
                (Ok(x), Ok(y)) => x == y,
                _ => false,
            }
    }

    /// Forget the last run's candidate: every run starts and ends with this, so a copy is never
    /// reused by a later run whose generation happens to match.
    pub fn clear() {
        CURRENT.with(|c| *c.borrow_mut() = None);
    }

    /// `f` with `acf` (at `generation`) standing in for the file at `path`. The copy is reused
    /// within one run while the generation does not change.
    pub fn with<R>(
        path: PathBuf,
        generation: u64,
        acf: &ConceptFile,
        reg: &pw_core::registry::Registry,
        f: impl FnOnce() -> R,
    ) -> R {
        CURRENT.with(|c| {
            let mut c = c.borrow_mut();
            let fresh = !matches!(&*c, Some(x) if x.generation == generation && x.path == path);
            if fresh {
                *c = Some(Current {
                    path,
                    generation,
                    doc: acf.document(reg).map(Arc::new),
                    active: true,
                });
            } else if let Some(x) = c.as_mut() {
                x.active = true;
            }
        });
        let out = f();
        CURRENT.with(|c| {
            if let Some(x) = c.borrow_mut().as_mut() {
                x.active = false;
            }
        });
        out
    }

    /// The candidate standing in for `path`, during a call.
    pub fn of(path: &Path) -> Option<Result<Arc<Document>, String>> {
        CURRENT.with(|c| {
            c.borrow()
                .as_ref()
                .filter(|x| x.active && same(&x.path, path))
                .map(|x| x.doc.clone())
        })
    }
}

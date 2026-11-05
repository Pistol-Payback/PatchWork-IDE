//! `patchwork` — the agent-first CLI.
//!
//! Contract: `docs/contracts/cli.md`. Every command writes exactly one JSON envelope
//! (`schemas/cli-envelope.schema.json`) to stdout; human-oriented logs go to stderr.
//! Exit codes: 0 ok, 1 command ran and found violations, 2 usage or I/O error.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

mod islands;
mod mcp;
mod selection;
mod symbols;

use clap::{Parser, Subcommand};
use pw_core::acf::Block;
use pw_core::acf::ConceptFile;
use pw_core::registry::{BlockPack, Diagnostic, Registry, Role};
use pw_plugins::render::RenderProfile;
use pw_plugins::Manifest;
use serde_json::{json, Value};

/// PatchWork's Work Space ACF (ADR 0018 amendment 2): its whole architecture, every repository.
const DEFAULT_ARCHITECTURE: &str = "architecture/workspace.acf";

/// The Work Space ACF of the Work Space this folder is in, else the usual place in this folder.
fn default_architecture() -> PathBuf {
    static ACF: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ACF.get_or_init(|| {
        std::env::current_dir()
            .ok()
            .and_then(|dir| pw_store::workspace::Workspace::discover(&dir).acf)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_ARCHITECTURE))
    })
    .clone()
}
const SCHEMAS: &str =
    "`block-pack`, `acf`, `render-profile`, `plugin-manifest`, `language-pack` or `workspace`";

#[derive(Parser)]
#[command(
    name = "patchwork",
    version,
    about = "PatchWork CLI (agent-first, JSON on stdout)"
)]
struct Cli {
    /// More folders of plugin folders, loaded after the Work Space's own (its primary roots'
    /// plugin folders, e.g. the Plugins group). Repeatable.
    #[arg(long = "plugins", global = true)]
    plugin_dirs: Vec<PathBuf>,
    /// Work Space definition file, or a folder holding `patchwork.workspace.json` (default: the
    /// current folder; without a definition it is one primary root).
    #[arg(long, global = true)]
    workspace: Option<PathBuf>,
    /// Put a root somewhere else for this run, `id=path`: for a worktree, whose sibling
    /// repositories aren't beside it. Repeatable; the same as `PW_ROOTS`.
    #[arg(long = "root-path", global = true)]
    root_paths: Vec<String>,
    #[command(subcommand)]
    command: Command,
}

/// Files of the primary root that owns the ACF (`acf_path`: a repository's own ACF describes
/// that repository) mapped onto the ACF's Systems, refined by the Rust language pack's facts
/// (function-level ownership, exact symbols, call crossings). `save` remembers this snapshot's
/// bindings for the next one.
fn code_membership(
    acf: &ConceptFile,
    acf_path: &Path,
    reg: &pw_core::registry::Registry,
    ws_arg: &Option<PathBuf>,
    save: bool,
) -> Result<(pw_isolate::code::Membership, Value), String> {
    code_facts(acf, acf_path, reg, ws_arg, save).map(|(m, _, _, h)| (m, h))
}

/// The roots a mapping indexes, as the language pack takes them.
fn root_files(parts: &[pw_store::search::CodeRoot]) -> Vec<pw_index::RootFiles> {
    parts
        .iter()
        .map(|p| pw_index::RootFiles {
            prefix: p.prefix.clone(),
            root: p.path.clone(),
            files: p.rels.clone(),
        })
        .collect()
}

/// Code membership plus the language pack's facts, the primary root they were read from, and
/// what the ACF's binding history said (`code.bindingHistory`).
fn code_facts(
    acf: &ConceptFile,
    acf_path: &Path,
    reg: &pw_core::registry::Registry,
    ws_arg: &Option<PathBuf>,
    save: bool,
) -> Result<
    (
        pw_isolate::code::Membership,
        Option<pw_index::Facts>,
        PathBuf,
        Value,
    ),
    String,
> {
    code_facts_in(&workspace(ws_arg)?, acf, acf_path, reg, save)
}

/// [`code_facts`] in a Work Space already loaded, which keeps a worktree standing in for its root.
fn code_facts_in(
    ws: &pw_store::workspace::Workspace,
    acf: &ConceptFile,
    acf_path: &Path,
    reg: &pw_core::registry::Registry,
    save: bool,
) -> Result<
    (
        pw_isolate::code::Membership,
        Option<pw_index::Facts>,
        PathBuf,
        Value,
    ),
    String,
> {
    let owner = ws
        .code_root(acf_path)
        .ok_or("the Work Space has no primary root")?;
    let root = owner.path.clone();
    // Its home root and every root its claims name; the Work Space ACF, every primary root
    // (ADR 0018 amendment 2).
    let (files, truncated, parts) = pw_store::search::code_files_for(
        ws,
        acf_path,
        &pw_store::search::claimed_roots(acf, reg),
        pw_store::search::MAX_FILES_PER_ROOT,
    );
    let files: Vec<_> = files
        .into_iter()
        .map(|f| pw_isolate::code::SourceFile {
            rel: f.rel,
            abs: f.abs,
        })
        .collect();
    let mut facts = pw_index::workspace_facts(&root_files(&parts));
    if let Ok(f) = &mut facts {
        f.resolve_templates(reg);
    }
    // This ACF's own binding history (H3), observed with this pack against these claims.
    let identity = ws.acf_identity(acf_path);
    let pack = facts.as_ref().map(|f| f.pack.clone()).unwrap_or_default();
    let claims = pw_store::search::claims_digest(acf);
    let history = pw_store::siblings::binding_history(&root, &identity);
    let previous = pw_index::load_bindings(&history, &identity, &pack, &claims);
    let m = pw_isolate::code::membership(
        acf,
        reg,
        &files,
        truncated,
        facts.as_ref().ok(),
        &previous.bindings,
    );
    if let Err(e) = &facts {
        eprintln!("[check] no language-pack facts: {e}");
    }
    let mut notes = previous.notes.clone();
    if save && facts.is_ok() {
        let lost: Vec<String> = m.lost.iter().map(|l| l.key.clone()).collect();
        if let Err(e) = pw_index::save_bindings(
            &history,
            &identity,
            &pack,
            &claims,
            previous.generation,
            &m.bindings,
            &lost,
        ) {
            notes.push(e);
        }
    }
    let report = json!({ "identity": identity, "file": previous.file, "notes": notes });
    Ok((m, facts.ok(), root, report))
}

/// What `patchwork impact` is about: a qualified path, `file:line`, or the lines changed
/// against a git revision. Returns the report's target label and the items it names.
fn impact_start(
    facts: &pw_index::Facts,
    root: &Path,
    target: Option<&str>,
    diff: Option<&str>,
) -> Result<(String, Vec<String>), String> {
    if let Some(rev) = diff {
        let o = std::process::Command::new("git")
            .args(["diff", "-U0", rev, "--"])
            .current_dir(root)
            .output()
            .map_err(|e| format!("git: {e}"))?;
        if !o.status.success() {
            return Err(format!(
                "git diff {rev}: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ));
        }
        let lines = pw_impact::parse_diff(&String::from_utf8_lossy(&o.stdout));
        return Ok((
            format!("diff {rev}"),
            pw_impact::items_for_lines(facts, &lines),
        ));
    }
    let t = target.ok_or("give a symbol, a file:line or --diff [rev]")?;
    if let Some((file, line)) = t.rsplit_once(':').filter(|(f, l)| {
        !f.is_empty() && !f.ends_with(':') && l.chars().all(|c| c.is_ascii_digit()) && !l.is_empty()
    }) {
        let line: u32 = line.parse().map_err(|_| format!("bad line in `{t}`"))?;
        let abs = Path::new(file);
        let rel = abs
            .strip_prefix(root)
            .unwrap_or(abs)
            .to_string_lossy()
            .replace('\\', "/");
        let item = pw_impact::item_at(facts, &rel, line)
            .ok_or_else(|| format!("no item spans {rel}:{line}"))?;
        return Ok((t.to_owned(), vec![item]));
    }
    Ok((t.to_owned(), pw_impact::items_for_symbol(facts, t)))
}

fn workspace(arg: &Option<PathBuf>) -> Result<pw_store::workspace::Workspace, String> {
    use pw_store::workspace::Workspace;
    match arg {
        Some(p) if p.is_file() => {
            let here = std::env::current_dir().map_err(|e| e.to_string())?;
            Workspace::load(p).map(|ws| ws.stand_in_for(&here))
        }
        Some(p) => Ok(Workspace::discover(p)),
        None => Ok(Workspace::discover(
            &std::env::current_dir().map_err(|e| e.to_string())?,
        )),
    }
}

#[derive(Subcommand)]
enum ScriptsAction {
    /// Allow this action's execution, as its script and every function it loads are now
    /// (ADR 0025). Yours to run: an agent never decides.
    Allow { action: String },
    /// Refuse this action's execution, as it is now.
    Deny { action: String },
    /// Add this action, as it is now, to the Work Space's approval record for you to review and
    /// commit, which a headless host honours. PW_CALLER must be `user:<name>`.
    Approve { action: String },
}

#[derive(Subcommand)]
enum PluginsAction {
    /// Allow this plugin's native libraries, as their bytes are now, to load.
    Allow { plugin: String },
    /// Refuse this plugin's native libraries, as their bytes are now.
    Deny { plugin: String },
    /// Check this plugin's block type packs against their published allocation ledgers (ADR 0019):
    /// numbering problems, broken published numbers, and allocations not published yet.
    /// `--publish` records the packs' current allocations (new numbers added, numbers no longer
    /// declared retired) in each ledger file.
    Ledger {
        plugin: String,
        #[arg(long)]
        publish: bool,
    },
}

#[derive(Subcommand)]
enum Command {
    /// Validate an architecture ACF (PatchWork's own by default): every block rule, plus each
    /// `contracts` field id resolving to a file in the sibling `contracts/` folder.
    /// `--write-baseline` records today's `stitch.endpoint-missing` findings beside the ACF
    /// (`<name>.endpoint-baseline.json`); review its diff like any other change. It refuses to
    /// add findings to an existing baseline unless `--allow-new`, and refuses without the
    /// language pack's facts or while the pack reports problems.
    Check {
        #[arg(default_value_os_t = default_architecture())]
        path: PathBuf,
        #[arg(long)]
        write_baseline: bool,
        #[arg(long, requires = "write_baseline")]
        allow_new: bool,
        /// Fail (`baseline.skipped`) when the language pack produced no facts, so Endpoint
        /// enforcement cannot silently stop on a machine without the pack (the gate uses it).
        #[arg(long)]
        require_pack: bool,
    },
    /// Print a JSON Schema: block-pack, acf, render-profile or plugin-manifest.
    Schema { name: String },
    /// Decide whether an action that declares `execute: true` may run: `allow <action>`,
    /// `deny <action>`.
    Scripts {
        #[command(subcommand)]
        action: ScriptsAction,
    },
    /// Load plugins and report each one with its block types, render profiles and native code
    /// (with its admission state) and any diagnostics. `allow <plugin>` / `deny <plugin>`
    /// record YOUR decision on a plugin's native libraries as their bytes are now (ADR 0017):
    /// run them yourself — an agent never decides for you.
    Plugins {
        #[command(subcommand)]
        action: Option<PluginsAction>,
    },
    /// List registered block types, or describe one with inherited fields and links.
    Blocks { r#type: Option<String> },
    /// Validate an ACF file against the registered block types.
    Validate { path: PathBuf },
    /// List render profiles; with an ACF, each profile's admission and the default profile.
    RenderProfiles { acf: Option<PathBuf> },
    /// Open an ACF headless in the renderer its profile names (the canvas protocol) and report
    /// what the view shows: its nodes with positions, connectors with the blocks they stand
    /// for, and breadcrumb.
    Scene {
        acf: PathBuf,
        /// Qualified render profile id; defaults to the admission default.
        #[arg(long)]
        profile: Option<String>,
        /// Block whose `enter` targets are shown (top level when omitted).
        #[arg(long)]
        focus: Option<String>,
    },
    /// List a block's tree children (forward links), or the ACF's roots.
    Children {
        block: Option<String>,
        #[arg(long, default_value_os_t = default_architecture())]
        file: PathBuf,
    },
    /// A block's outgoing links and its derived incoming links, grouped by label
    /// (for a System: sub-Systems, owned Stitches, and Stitches naming it owner or caller).
    Links {
        block: String,
        #[arg(long, default_value_os_t = default_architecture())]
        file: PathBuf,
    },
    /// Isolation sessions (ADR 0005): islands of selected blocks and their boundary.
    Session {
        #[command(subcommand)]
        action: SessionCommand,
    },
    /// Potential reach of a symbol, `file:line` or diff through calls and Stitches: an impact
    /// report (`schemas/impact-report.schema.json`) that always lists its unknowns.
    Impact {
        /// A qualified path (`pw_isolate::plan`) or `file:line`; omit with `--diff`.
        target: Option<String>,
        /// The lines changed against this git revision (`git diff -U0 <rev>`; default HEAD).
        #[arg(long, num_args = 0..=1, default_missing_value = "HEAD")]
        diff: Option<String>,
        #[arg(long, default_value_t = pw_impact::MAX_DEPTH)]
        depth: u32,
        #[arg(long, default_value_t = pw_impact::MAX_ITEMS)]
        max: usize,
        #[arg(long, default_value_os_t = default_architecture())]
        file: PathBuf,
    },
    /// Edit the ACF one block per line (line-preserving; refuses edits that make it invalid).
    /// For agents: change Systems, Stitches and groups this way, then `patchwork check`.
    Acf {
        #[command(subcommand)]
        action: AcfCommand,
    },
    /// Every function in the master registry (ADR 0017), with its plugin, version, parameters,
    /// return value and effects; and the render plugins with the file types they open.
    Functions,
    /// Call a registered function: `patchwork call patchwork:validate --arg file=x.acf`. `name@2`
    /// calls version 2 (else the newest). Arguments: repeated `--arg name=value` (text is
    /// converted to the declared type; lists as `a,b`) and/or `--args '{"name": value}'`.
    Call {
        name: String,
        #[arg(long = "arg")]
        args: Vec<String>,
        /// Arguments as one JSON object.
        #[arg(long = "args")]
        json: Option<String>,
    },
    /// A pre-tool hook for agents that edit with their own tools (ADR 0022 D10): reads the tool
    /// event as JSON on stdin (Claude Code's PreToolUse: `tool_input.file_path`, or `path`), and
    /// when pending proposals nobody has decided on anchor that file, exits 2 with them listed
    /// on stderr, so the agent decides on them first (`influence:decide`). Exit 0 otherwise.
    /// Speaks the hook protocol, not an envelope.
    InfluenceHook,
    /// Serve the registered functions as Model Context Protocol tools over stdio (ADR 0021):
    /// JSON-RPC on stdin and stdout (no envelope), logs on stderr, until stdin closes. Read
    /// and intent functions unless `--capabilities` adds more.
    Mcp {
        /// What this server's client may do, comma-separated: `navigation`, `intent` (the default
        /// profile), `edit` (canonical documents), `execute` (builds, launches, settings).
        #[arg(long, value_delimiter = ',')]
        capabilities: Vec<String>,
    },
    /// Serve a localhost-only, read-only HTTP JSON API over these commands (for agents, and as
    /// the target of security and reliability runs). Prints one envelope with the URL, then
    /// serves until stopped; request logs go to stderr. Honours `PW_FAULTS` (fault points).
    Serve {
        /// Port on 127.0.0.1 (0 = any free port).
        #[arg(long, default_value_t = 0)]
        port: u16,
        #[arg(long, default_value_os_t = default_architecture())]
        file: PathBuf,
    },
    /// Run suites against Systems and store the evidence (ADR 0008): tests (repeated, for
    /// reliability), structured fuzzing, ZAP against `patchwork serve`, and fault injection at
    /// its Stitches. Findings land on the System (and Stitch) they belong to; statistics roll
    /// up the System tree. Progress on stderr; exit 1 when any finding is an error.
    Run {
        /// Systems to run, with their sub-Systems (default: every System with code).
        #[arg(long, value_delimiter = ',')]
        select: Vec<String>,
        /// Suites: tests, fuzz, zap, faults.
        #[arg(long, value_delimiter = ',', default_value = "tests,fuzz,zap,faults")]
        suites: Vec<String>,
        /// Test repetitions.
        #[arg(long, default_value_t = 5)]
        repeat: usize,
        /// Seconds per fuzz target.
        #[arg(long, default_value_t = 10.0)]
        fuzz_seconds: f64,
        /// Maximum minutes of ZAP active scanning.
        #[arg(long, default_value_t = 3)]
        zap_minutes: u32,
        /// zap.bat / zap.sh (default: PW_ZAP, then the standard install location).
        #[arg(long)]
        zap: Option<PathBuf>,
        #[arg(long, default_value_os_t = default_architecture())]
        file: PathBuf,
    },
    /// Build one System in isolation (E1, ADR 0009): its crate against facades of the crates its
    /// outbound Stitches reach, exposing only the declared Stitches under their policies; run its
    /// unit tests. Reports bypasses blocked at build time (with locations), stubs reached, and
    /// limits. Exit 1 when a bypass is blocked or a test fails other than at a stub.
    Island {
        /// The System to isolate (it must own exactly one crate).
        #[arg(long)]
        select: String,
        /// Policy on one direction or Endpoint, `<stitch>@<calling System>[#<endpoint>]=
        /// pass|stub|block` (repeatable).
        #[arg(long = "policy")]
        policies: Vec<String>,
        /// Policy for outbound Endpoints not named by `--policy`.
        #[arg(long, default_value = "pass")]
        default: String,
        #[arg(long, default_value_os_t = default_architecture())]
        file: PathBuf,
    },
    /// Language packs and their declared capabilities: what each resolves, and what it does
    /// not (read before trusting a mapping, a call crossing or an isolated build).
    Packs,
    /// Stored runs, newest first; with an id, that run's findings and statistics.
    Runs { id: Option<String> },
    /// The Work Space: its roots (primary: the code being built; reference: read-only material
    /// such as the reference library), with paths, roles and whether each exists.
    Workspace {
        /// Convert a retired `patchwork.workspace.acf` into `patchwork.workspace.json` and its
        /// Stitches ACF (`architecture/workspace.acf`); never overwrites either.
        #[arg(long)]
        migrate: bool,
        /// Write the Work Space view (an ACF of `core.*` blocks built from the definition) to
        /// `.patchwork/workspace.view.acf` beside it, for the ACF tools (`scene`, `acf:*`).
        #[arg(long, conflicts_with = "migrate")]
        view: bool,
        /// Create a Work Space in the folder (`--workspace`, else the current one): its
        /// definition and its one dedicated ACF (`architecture/workspace.acf`, adopted if it
        /// exists). Refused where a definition already is.
        #[arg(long, conflicts_with_all = ["migrate", "view"])]
        init: bool,
        /// The new Work Space's name (default: the folder's).
        #[arg(long, requires = "init")]
        name: Option<String>,
    },
    /// Search file paths and contents across the Work Space's roots — the project and its
    /// reference material in one query. Smart case; bounded; reports truncation.
    Search {
        /// Text to find (path: every word must appear; content: the whole text per line).
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
        /// Only `primary` or `reference` roots.
        #[arg(long)]
        role: Option<String>,
        /// Only these root ids (repeatable or comma-separated).
        #[arg(long, value_delimiter = ',')]
        root: Vec<String>,
        /// Match file paths only.
        #[arg(long, conflicts_with = "content_only")]
        paths_only: bool,
        /// Match file contents only.
        #[arg(long)]
        content_only: bool,
        #[arg(long, default_value_t = pw_store::search::DEFAULT_MAX_HITS)]
        max: usize,
    },
}

#[derive(Subcommand)]
enum SessionCommand {
    /// Plan islands for a selection: members and inbound / outbound / internal crossings.
    Plan {
        /// Comma-separated block ids (e.g. `sys.workspace,sys.index`).
        #[arg(long, value_delimiter = ',', required = true)]
        select: Vec<String>,
        /// `together` (one island, default) or `separately` (one per selected block).
        #[arg(long, default_value = "together")]
        mode: String,
        #[arg(long, default_value_os_t = default_architecture())]
        file: PathBuf,
    },
    /// Sessions in the ACF: selection, mode, suites and Stitch policies (ADR 0010).
    List {
        #[arg(long, default_value_os_t = default_architecture())]
        file: PathBuf,
    },
    /// Create or update a session (a `testing.session` block, one line in the ACF).
    New {
        id: String,
        /// Comma-separated Systems.
        #[arg(long, value_delimiter = ',', required = true)]
        select: Vec<String>,
        #[arg(long, default_value = "together")]
        mode: String,
        /// tests, fuzz, faults, proofs, zap (default: tests,proofs).
        #[arg(long, value_delimiter = ',', default_value = "tests,proofs")]
        suites: Vec<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, default_value_os_t = default_architecture())]
        file: PathBuf,
    },
    /// Set the policy on one direction of a Stitch (`<stitch>@<calling System>`) or one
    /// Endpoint in it (`…#<endpoint>`): pass, stub, block or fault (`--fault error@0.5`).
    Policy {
        session: String,
        key: String,
        policy: String,
        /// For `fault`: error | panic | delay:<ms>, optionally @<rate>.
        #[arg(long)]
        fault: Option<String>,
        #[arg(long, default_value_os_t = default_architecture())]
        file: PathBuf,
    },
    /// Run a session: each suite inside its islands (tests in E1 projections, faults by
    /// policy, proofs from contracts). Stores the run; exit 1 when a finding is an error.
    Run {
        session: String,
        #[arg(long, default_value_os_t = default_architecture())]
        file: PathBuf,
    },
}

/// Load the ACF at `file` and the registry, apply `blocks` (and roots) with the line-preserving
/// editor, validate, and write it back.
#[derive(Subcommand)]
enum AcfCommand {
    /// Create or replace blocks: a JSON block, an array of blocks, or `@file` holding either.
    Set {
        blocks: String,
        /// Also make these block ids roots of the ACF.
        #[arg(long, value_delimiter = ',')]
        root: Vec<String>,
        #[arg(long, default_value_os_t = default_architecture())]
        file: PathBuf,
    },
    /// Remove blocks (and their roots entries). Refused while other blocks still link to them.
    Remove {
        #[arg(required = true)]
        ids: Vec<String>,
        #[arg(long, default_value_os_t = default_architecture())]
        file: PathBuf,
    },
    /// Convert between the JSON and binary ACF encodings (ADR 0019). With `--check`, round-trip
    /// each file through the binary encoding (exact decode, byte-identical re-encode) and report
    /// both sizes, writing nothing. Otherwise convert one file to `--out` (never in place until
    /// the cutover).
    Convert {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// `binary` or `json`; default: the other encoding than the file's.
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        check: bool,
    },
}

/// `blocks` as given to `acf set`: one block or an array, inline or from `@file`.
fn parse_blocks(arg: &str) -> Result<Vec<pw_core::acf::Block>, String> {
    let text = match arg.strip_prefix('@') {
        Some(path) => std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?,
        None => arg.to_owned(),
    };
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("blocks: {e}"))?;
    let list = match v {
        Value::Array(a) => a,
        one => vec![one],
    };
    list.into_iter()
        .map(|b| serde_json::from_value(b).map_err(|e| format!("block: {e}")))
        .collect()
}

/// `acf set` / `acf remove` (H1): forwards to the IDE's own `acf:set` / `acf:remove`, which edit
/// through the process's one session per file, validate with the repositories the file's links
/// reach, and save two-phase (a JSON file stays one block per line). No native plugin is needed.
fn acf_edit(
    file: &Path,
    plugin_dirs: &[PathBuf],
    ws_arg: &Option<PathBuf>,
    edit: pw_store::mount::Edit,
) -> Result<Value, String> {
    let ws = workspace(ws_arg)?;
    let loaded = pw_host::Host::with_plugins(plugin_dirs).load_plugins(plugin_dirs);
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let ctx = pw_host::Context {
        workspace: &ws,
        plugins: &loaded,
        plugin_dirs,
        cwd: &cwd,
        invocation: pw_host::Invocation::top(),
    };
    pw_host::acf::edit(
        &ctx,
        &file.to_string_lossy(),
        None,
        pw_store::changes::Actor::Call("patchwork acf".into()),
        None,
        edit,
        &[],
    )
}

fn remove_acf(
    file: &Path,
    plugin_dirs: &[PathBuf],
    ws_arg: &Option<PathBuf>,
    ids: &[String],
) -> Result<Value, String> {
    let view = pw_store::mount::View::open(file)?;
    if let Some(missing) = ids.iter().find(|id| view.get(id).is_none()) {
        return Err(format!("no block `{missing}`"));
    }
    acf_edit(
        file,
        plugin_dirs,
        ws_arg,
        pw_store::mount::Edit::Remove { keys: ids.to_vec() },
    )?;
    Ok(json!({ "file": file, "removed": ids }))
}

fn edit_acf(
    file: &Path,
    plugin_dirs: &[PathBuf],
    ws_arg: &Option<PathBuf>,
    blocks: &[pw_core::acf::Block],
    roots: &[String],
) -> Result<Value, String> {
    acf_edit(
        file,
        plugin_dirs,
        ws_arg,
        pw_store::mount::Edit::Upsert {
            blocks: blocks.to_vec(),
            roots: roots.to_vec(),
        },
    )?;
    Ok(json!({ "file": file, "blocks": blocks.iter().map(|b| b.id.clone()).collect::<Vec<_>>() }))
}

/// [`Command::InfluenceHook`]: block a tool's write to a file pending proposals anchor.
/// The files a tool call writes: a file tool's path, or every file an `apply_patch` names in its
/// `command` (`*** Update File: <path>`), which is how Codex reports edits.
fn hook_files(tool: &Value) -> Vec<String> {
    if let Some(f) = ["file_path", "path", "notebook_path"]
        .iter()
        .find_map(|k| tool[*k].as_str())
    {
        return vec![f.to_owned()];
    }
    const HEADERS: [&str; 4] = [
        "*** Update File: ",
        "*** Add File: ",
        "*** Delete File: ",
        "*** Move to: ",
    ];
    tool["command"]
        .as_str()
        .unwrap_or_default()
        .lines()
        .filter_map(|l| HEADERS.iter().find_map(|h| l.trim().strip_prefix(h)))
        .map(|f| f.trim().to_owned())
        .collect()
}

fn influence_hook(ws_arg: &Option<PathBuf>) -> ExitCode {
    use std::io::Read as _;
    let mut input = String::new();
    if std::io::stdin()
        .take(1 << 20)
        .read_to_string(&mut input)
        .is_err()
    {
        return ExitCode::SUCCESS;
    }
    let Ok(event) = serde_json::from_str::<Value>(&input) else {
        return ExitCode::SUCCESS;
    };
    let files = hook_files(&event["tool_input"]);
    if files.is_empty() {
        return ExitCode::SUCCESS;
    }
    let ws = match ws_arg {
        Some(_) => workspace(ws_arg),
        None => event["cwd"]
            .as_str()
            .map(|c| Ok(pw_store::workspace::Workspace::discover(Path::new(c))))
            .unwrap_or_else(|| workspace(ws_arg)),
    };
    // A definition that can't be read says nothing about what is pending: fail closed too.
    let ws = match ws {
        Ok(ws) if ws.definition.is_none() && !ws.problems.is_empty() => {
            eprintln!(
                "the Work Space definition cannot be read, so pending proposals cannot be checked: {}",
                ws.problems.join("; ")
            );
            return ExitCode::from(2);
        }
        Ok(ws) => ws,
        Err(e) => {
            eprintln!("the Work Space cannot be read, so pending proposals cannot be checked: {e}");
            return ExitCode::from(2);
        }
    };
    // Fails closed: a Work Space with influence state whose edits ACF cannot be read cannot say
    // what is pending, so the write waits (a Work Space without one has nothing to hold).
    let all = match pw_store::influence::proposals(&ws) {
        Ok(all) => all,
        Err(e) => {
            eprintln!(
                "influence state is unavailable, so pending proposals cannot be checked; fix it before writing (`patchwork call influence:init` recreates a missing edits ACF): {e}"
            );
            return ExitCode::from(2);
        }
    };
    // An ACF is written through PatchWork: a direct edit skips validation, the change log and
    // admission, and lands as an outside change.
    if ws.definition.is_some() {
        if let Some(f) = files
            .iter()
            .find(|f| f.to_ascii_lowercase().ends_with(".acf"))
        {
            eprintln!(
                "{f} is an ACF: write it with `patchwork acf set` or the acf__set tool, which validate it and log the change. Editing it directly skips both."
            );
            return ExitCode::from(2);
        }
    }
    let cwd = event["cwd"].as_str().map(PathBuf::from).unwrap_or_default();
    let fids: Vec<String> = files
        .iter()
        .map(|f| ws.acf_identity(&cwd.join(f)))
        .collect();
    let fid = fids.join(", ");
    let pending: Vec<String> = all
        .iter()
        // Undecided ones: once the agent has accepted or declined one, its decision record is
        // what D10 asks for, and the write goes ahead.
        .filter(|p| {
            let st = p.state();
            st.lifecycle == "pending"
                && !matches!(st.discussion, "accepted" | "declined")
                && fids.contains(&p.current().anchor.file)
        })
        .map(|p| {
            format!(
                "{}@{} by {} ({})",
                p.id,
                p.current().digest,
                p.author,
                p.current().kind
            )
        })
        .collect();
    if pending.is_empty() {
        return ExitCode::SUCCESS;
    }
    eprintln!(
        "{fid} has {} pending influence proposal(s) from the person (ADR 0022): read each (`patchwork call influence:get --arg id=<id>`), decide on it (`influence:decide` accept or decline with a reason, or `influence:comment`), and write through PatchWork naming it as `considered` (proposal@revision:decision). Pending: {}",
        pending.len(),
        pending.join(", ")
    );
    ExitCode::from(2)
}

/// Each tag with a lifecycle role, and how many blocks it suppresses checks on.
fn reg_lifecycle(acf: &pw_core::acf::ConceptFile, reg: &pw_core::registry::Registry) -> Vec<Value> {
    reg.lifecycle_tags(acf)
        .into_iter()
        .map(|(tag, role, blocks)| json!({ "tag": tag, "role": role, "blocks": blocks }))
        .collect()
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if !cli.root_paths.is_empty() {
        std::env::set_var("PW_ROOTS", cli.root_paths.join(";"));
    }
    // Plugins come from the Work Space (ADR 0007), then any extra `--plugins` folders.
    let plugin_dirs = match workspace(&cli.workspace) {
        Ok(ws) => ws
            .plugin_dirs()
            .into_iter()
            .chain(cli.plugin_dirs)
            .collect(),
        Err(_) => cli.plugin_dirs,
    };
    // A pack is a program the user allowed; every command that reads code reaches it.
    pw_host::Host::load_language_packs(&plugin_dirs);
    // The hook speaks the hook protocol: exit 2 and stderr block the tool, exit 0 lets it run.
    if let Command::InfluenceHook = cli.command {
        return influence_hook(&cli.workspace);
    }
    // The MCP server speaks the protocol on stdout: no envelope (a failure to start is one).
    if let Command::Mcp { capabilities } = cli.command {
        let served = (|| {
            // An agent's server never speaks as a person: a declared `user:` caller is a claim.
            let who = pw_host::influence::author();
            if pw_host::influence::is_person(&who.name) && who.established != "desktop" {
                return Err(format!(
                    "`patchwork mcp` refuses the declared person `{}`: give it an agent identity in PW_CALLER",
                    who.name
                ));
            }
            // One server per AI session: its share of the machine, not the desktop's.
            pw_index::generations::limit_cache(mcp::MAX_CACHED_BYTES);
            let caps: Vec<pw_host::Capability> = if capabilities.is_empty() {
                mcp::DEFAULT_CAPABILITIES.to_vec()
            } else {
                capabilities
                    .iter()
                    .map(|c| {
                        pw_host::Capability::parse(c)
                            .ok_or_else(|| format!("`{c}` is not a capability"))
                    })
                    .collect::<Result<_, _>>()?
            };
            let mut host = pw_host::Host::with_plugins(&plugin_dirs);
            host.load(&islands::IslandPlugin);
            host.load(&symbols::SymbolsPlugin);
            host.load(&selection::SelectionPlugin);
            let ws = workspace(&cli.workspace)?;
            let loaded = host.load_plugins(&plugin_dirs);
            let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
            let ctx = pw_host::Context {
                workspace: &ws,
                plugins: &loaded,
                plugin_dirs: &plugin_dirs,
                cwd: &cwd,
                invocation: pw_host::Invocation::top(),
            };
            eprintln!(
                "[mcp] serving {} tool(s) on stdio",
                mcp::tools(&host, &caps).len()
            );
            mcp::serve(
                &host,
                &ctx,
                &caps,
                std::io::stdin().lock(),
                std::io::stdout().lock(),
            )
        })();
        return match served {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                emit("error", json!({ "message": message }));
                ExitCode::from(2)
            }
        };
    }
    match run(cli.command, &plugin_dirs, &cli.workspace) {
        Ok((true, data)) => {
            emit("ok", data);
            ExitCode::SUCCESS
        }
        Ok((false, data)) => {
            emit("violations", data);
            ExitCode::from(1)
        }
        Err(message) => {
            emit("error", json!(pw_host::Failure::read(&message)));
            ExitCode::from(2)
        }
    }
}

fn emit(status: &str, data: Value) {
    let envelope =
        json!({ "patchwork": env!("CARGO_PKG_VERSION"), "status": status, "data": data });
    println!("{envelope}");
}

/// An ACF in either encoding (ADR 0019's dual reader, until the cutover).
fn load_acf(path: &Path) -> Result<ConceptFile, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    pw_core::encoding::read_acf(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// `patchwork acf convert`: JSON ⇄ binary ACF (ADR 0019), or a round-trip check of many files.
fn convert_acf(
    files: &[PathBuf],
    to: Option<&str>,
    out: Option<&Path>,
    check: bool,
    plugin_dirs: &[PathBuf],
) -> Result<(bool, Value), String> {
    use pw_core::encoding;
    let loaded = pw_host::Host::with_plugins(plugin_dirs).load_plugins(plugin_dirs);
    let packs = loaded.pack_identities();
    let read = |f: &Path| -> Result<(Vec<u8>, ConceptFile, Option<encoding::Decoded>), String> {
        let bytes = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
        if encoding::is_binary(&bytes) {
            let d = encoding::decode(&bytes, Some(&loaded.registry)).map_err(|d| {
                format!(
                    "{}: {}",
                    f.display(),
                    d.iter()
                        .map(|x| x.message.clone())
                        .collect::<Vec<_>>()
                        .join("; ")
                )
            })?;
            Ok((bytes, d.acf.clone(), Some(d)))
        } else {
            let acf =
                serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", f.display()))?;
            Ok((bytes, acf, None))
        }
    };
    let encode = |acf: &ConceptFile, prev: Option<&encoding::Decoded>| {
        encoding::encode(acf, &loaded.registry, &packs, prev).map_err(|d| {
            d.iter()
                .map(|x| format!("{} {}: {}", x.rule, x.subject, x.message))
                .collect::<Vec<_>>()
                .join("; ")
        })
    };
    if check {
        let mut ok = true;
        let mut results = Vec::new();
        for f in files {
            let (bytes, acf, prev) = read(f)?;
            let report = match encode(&acf, prev.as_ref()) {
                Err(e) => json!({ "file": f, "ok": false, "error": e }),
                Ok(bin) => {
                    let back = encoding::decode(&bin, Some(&loaded.registry));
                    let (exact, fidelity, frozen) = match &back {
                        Ok(d) => (
                            d.acf == acf,
                            encode(&d.acf, Some(d)).as_ref() == Ok(&bin),
                            d.frozen.len(),
                        ),
                        Err(_) => (false, false, 0),
                    };
                    let json_bytes = pw_core::edit::canonical(&acf).len();
                    json!({
                        "file": f, "ok": exact && fidelity, "exact": exact, "fidelity": fidelity,
                        "frozen": frozen, "blocks": acf.blocks.len(),
                        "jsonBytes": json_bytes, "binaryBytes": bin.len(),
                        "ratio": (bin.len() as f64 / json_bytes.max(1) as f64 * 1000.0).round() / 1000.0,
                        "input": if prev.is_some() { "binary" } else { "json" }, "inputBytes": bytes.len(),
                    })
                }
            };
            ok &= report["ok"] == json!(true);
            results.push(report);
        }
        return Ok((ok, json!({ "files": results })));
    }
    let [file] = files else {
        return Err("convert one file at a time (or use --check for many)".into());
    };
    let out =
        out.ok_or("give --out: ACFs are not converted in place until the cutover (ADR 0019)")?;
    let (_, _, prev) = read(file)?;
    // The write is the IDE's own `acf:convert` (H1); this command only reports.
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let ws = pw_store::workspace::Workspace::discover(&cwd);
    let ctx = pw_host::Context {
        workspace: &ws,
        plugins: &loaded,
        plugin_dirs,
        cwd: &cwd,
        invocation: pw_host::Invocation::top(),
    };
    let (to, bytes) = pw_host::acf::convert(&ctx, file, out, to)?;
    Ok((
        true,
        json!({ "file": file, "out": out, "to": to, "bytes": bytes.len(),
                "frozen": prev.map(|d| d.frozen).unwrap_or_default() }),
    ))
}

/// `patchwork plugins ledger`: each block type pack of `plugin` against its ledger; with `publish`,
/// write each ledger (named by the component's `ledger`, else `<pack>.ledger.json` beside it,
/// which the manifest must then name).
fn ledger_command(
    plugin: &str,
    publish: bool,
    plugin_dirs: &[PathBuf],
) -> Result<(bool, Value), String> {
    let loaded = pw_plugins::load(plugin_dirs);
    let p = loaded
        .plugins
        .iter()
        .find(|p| p.manifest.id == plugin)
        .ok_or_else(|| format!("no plugin `{plugin}` in the Work Space's plugin folders"))?;
    let components = p.manifest.components.iter().filter_map(|c| match c {
        pw_plugins::Component::Blocks {
            id, source, ledger, ..
        } => Some((id, source, ledger)),
        _ => None,
    });
    let mut ok = true;
    let mut packs = Vec::new();
    for (((id, source, ledger_rel), pack), ledger) in components.zip(&p.packs).zip(&p.ledgers) {
        let mut problems = pw_core::ledger::check_numbers(plugin, pack);
        if let Some(l) = ledger {
            problems.extend(pw_core::ledger::check(pack, l));
        }
        let unpublished = pw_core::ledger::unpublished(pack, ledger.as_ref());
        let mut written = None;
        if publish {
            match pw_core::ledger::publish(plugin, pack, ledger.as_ref()) {
                Ok(next) => {
                    let rel = ledger_rel.clone().unwrap_or_else(|| {
                        let stem = Path::new(source)
                            .file_stem()
                            .map_or_else(|| "blocks".into(), |s| s.to_string_lossy().into_owned());
                        format!("{stem}.ledger.json")
                    });
                    let path = p.path.join(&rel);
                    let text = serde_json::to_string_pretty(&next).map_err(|e| e.to_string())?;
                    std::fs::write(&path, format!("{text}\n"))
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    written = Some(json!({ "path": path, "nameInManifest": ledger_rel.is_some() }));
                    problems.clear();
                }
                Err(d) => problems = d,
            }
        }
        ok &= problems.is_empty() && (written.is_some() || !publish);
        packs.push(json!({
            "component": id, "namespace": pack.namespace,
            "ledger": ledger_rel, "published": ledger.is_some(),
            "unpublished": unpublished, "violations": problems, "written": written,
        }));
    }
    Ok((ok, json!({ "plugin": plugin, "packs": packs })))
}

/// A root's own ACFs (its `architecture` in the Work Space definition) as one file: what mounting the
/// root names `root/<id>` (ADR 0018). `None` when the root declares none.
fn root_acf(root: &pw_store::workspace::Root) -> Result<Option<ConceptFile>, String> {
    let mut out: Option<ConceptFile> = None;
    for path in &root.architecture {
        let file: ConceptFile = load_acf(path)?;
        match &mut out {
            None => out = Some(file),
            Some(acc) => {
                acc.roots.extend(file.roots);
                acc.blocks.extend(file.blocks);
            }
        }
    }
    Ok(out)
}

/// `patchwork workspace --migrate`: a retired `patchwork.workspace.acf` (the `--workspace` file,
/// or the one in the `--workspace` / current folder) written as `patchwork.workspace.json` beside
/// it, with its Stitches in `architecture/workspace.acf`. Refuses to overwrite either file.
fn migrate_workspace(ws_arg: &Option<PathBuf>) -> Result<(bool, Value), String> {
    use pw_store::workspace::{migrate, FILE_NAME, RETIRED_ACF_NAME, STITCHES_FILE};
    let at = match ws_arg {
        Some(p) => p.clone(),
        None => std::env::current_dir().map_err(|e| e.to_string())?,
    };
    let acf = if at.is_dir() {
        at.join(RETIRED_ACF_NAME)
    } else {
        at
    };
    if !acf.is_file() {
        return Err(format!("{}: no Work Space ACF to migrate", acf.display()));
    }
    let dir = acf.parent().unwrap_or(Path::new("."));
    let m = migrate(&acf)?;
    let def_path = dir.join(FILE_NAME);
    let st_path = dir.join(STITCHES_FILE);
    for p in std::iter::once(&def_path).chain(m.stitches.as_ref().map(|_| &st_path)) {
        if p.exists() {
            return Err(format!("{} already exists; not overwritten", p.display()));
        }
    }
    if let Some(st) = &m.stitches {
        if let Some(parent) = st_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&st_path, pw_core::edit::canonical(st))
            .map_err(|e| format!("{}: {e}", st_path.display()))?;
    }
    let text = serde_json::to_string_pretty(&m.definition).map_err(|e| e.to_string())?;
    std::fs::write(&def_path, format!("{text}\n"))
        .map_err(|e| format!("{}: {e}", def_path.display()))?;
    Ok((
        m.problems.is_empty(),
        json!({
            "from": acf, "definition": def_path,
            "stitches": m.stitches.as_ref().map(|_| &st_path),
            "violations": m.problems,
            "next": format!("check the result with `patchwork check`, then delete {RETIRED_ACF_NAME}"),
        }),
    ))
}

/// What checking the Work Space found: its violations, the crate names each primary root
/// provides (so a repository's check knows which of its dependencies are crossings between
/// repositories, not externals), and a summary for the envelope.
struct WorkspaceCheck {
    violations: Vec<Diagnostic>,
    provided: BTreeMap<String, BTreeSet<String>>,
    summary: Value,
}

/// The Work Space (ADR 0018 amendment 1): its view, built from `patchwork.workspace.json` and the
/// Stitches ACF it names, checked against the block model with the repository ACFs its links
/// reach composed under their qualifiers (loaded only when named: mounts are lazy), what its
/// loader could not place or read (`workspace.definition`), and
/// every dependency of one repository on a crate of another declared by one of its Stitches
/// (`workspace.crossing-declared`; repositories mapped onto their own files by `paths`).
fn check_workspace(
    ws: &pw_store::workspace::Workspace,
    reg: &Registry,
) -> Result<WorkspaceCheck, String> {
    let file = ws.file.clone();
    let subject = file
        .as_deref()
        .and_then(Path::file_name)
        .map_or_else(|| "Work Space".into(), |n| n.to_string_lossy().into_owned());
    let mut violations: Vec<Diagnostic> = ws
        .problems
        .iter()
        .map(|p| Diagnostic {
            rule: "workspace.definition",
            subject: subject.clone(),
            message: p.clone(),
        })
        .collect();
    // Each primary root with an architecture, mapped onto its own files (globs; no facts).
    let mut repos: Vec<(String, ConceptFile, pw_isolate::code::Membership)> = Vec::new();
    for root in ws.primary() {
        let Some(acf) = root_acf(root)? else { continue };
        let (files, truncated) =
            pw_store::search::code_files_in(ws, &root.id, pw_store::search::MAX_FILES_PER_ROOT);
        let files: Vec<_> = files
            .into_iter()
            .map(|f| pw_isolate::code::SourceFile {
                rel: f.rel,
                abs: f.abs,
            })
            .collect();
        let m = pw_isolate::code::membership(&acf, reg, &files, truncated, None, &BTreeMap::new());
        repos.push((root.id.clone(), acf, m));
    }
    let provided: BTreeMap<String, BTreeSet<String>> = repos
        .iter()
        .map(|(q, _, m)| (q.clone(), m.crates.iter().map(|c| c.name.clone()).collect()))
        .collect();
    if file.is_none() {
        let summary = json!({ "file": file, "roots": ws.roots.len() });
        return Ok(WorkspaceCheck {
            violations,
            provided,
            summary,
        });
    }
    let (acf, unread) = ws.view();
    violations.extend(unread.into_iter().map(|p| Diagnostic {
        rule: "workspace.definition",
        subject: subject.clone(),
        message: p,
    }));
    // Lazy: only the mounts the view names (its Stitches' qualifiers) are composed.
    let all: BTreeMap<String, ConceptFile> = repos
        .iter()
        .map(|(q, a, _)| (q.clone(), a.clone()))
        .collect();
    let mut named = BTreeMap::new();
    for q in acf.qualifiers() {
        let mounted = match all.get(q) {
            Some(a) => Some(a.clone()),
            None => ws.root(q).map(root_acf).transpose()?.flatten(),
        };
        if let Some(a) = mounted {
            named.insert(q.to_owned(), a);
        }
    }
    violations.extend(acf.validate_mounted(reg, &named));
    let mut taken = Vec::new();
    for (q, _, m) in &mut repos {
        let others: BTreeSet<String> = provided
            .iter()
            .filter(|(p, _)| *p != q)
            .flat_map(|(_, c)| c.iter().cloned())
            .collect();
        taken.push(pw_isolate::code::take_workspace_crates(m, &others));
    }
    let inputs: Vec<_> = repos
        .iter()
        .zip(taken)
        .map(|((q, _, m), t)| (q.clone(), m, t))
        .collect();
    let crossings = pw_isolate::code::repo_crossings(&inputs, &acf.compose(&all), reg);
    violations.extend(pw_isolate::code::repo_crossing_diagnostics(&crossings));
    let summary = json!({
        "file": file, "stitches": ws.stitches, "acf": ws.acf, "roots": ws.roots.len(),
        "mounts": named.keys().collect::<Vec<_>>(),
        "repoCrossings": crossings,
    });
    Ok(WorkspaceCheck {
        violations,
        provided,
        summary,
    })
}

/// Ids of the architecture contracts in `dir` (`docs/contracts/evidence.md`). A missing
/// directory means no contracts; an unreadable contract file is an error.
fn contract_ids(dir: &Path) -> Result<HashSet<String>, String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(HashSet::new());
    };
    let mut ids = HashSet::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().is_some_and(|e| e == "json") {
            let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            let v: Value =
                serde_json::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))?;
            let id = v["id"]
                .as_str()
                .ok_or_else(|| format!("{}: missing string `id`", p.display()))?;
            ids.insert(id.to_owned());
        }
    }
    Ok(ids)
}

fn find<'a>(acf: &'a ConceptFile, id: &str) -> Result<&'a Block, String> {
    acf.blocks
        .iter()
        .find(|b| b.id == id)
        .ok_or_else(|| format!("unknown block `{id}`"))
}

fn summary(acf: &ConceptFile, id: &str) -> Value {
    match acf.blocks.iter().find(|b| b.id == id) {
        Some(b) => json!({ "id": b.id, "type": b.ty, "name": b.name }),
        None => json!({ "id": id, "missing": true }),
    }
}

fn is_forward(reg: &Registry, ty: &str, label: &str) -> bool {
    reg.link(ty, label).is_some_and(|l| l.role == Role::Forward)
}

fn run(
    cmd: Command,
    plugin_dirs: &[PathBuf],
    ws_arg: &Option<PathBuf>,
) -> Result<(bool, Value), String> {
    match cmd {
        Command::Functions => {
            let mut host = pw_host::Host::with_plugins(plugin_dirs);
            host.load(&islands::IslandPlugin);
            host.load(&symbols::SymbolsPlugin);
            host.load(&selection::SelectionPlugin);
            Ok((
                host.diagnostics.is_empty(),
                json!({ "functions": host.functions(), "renderPlugins": host.render_plugins(),
                        "plugins": host.plugins(), "diagnostics": host.diagnostics }),
            ))
        }
        Command::Call { name, args, json } => {
            let mut host = pw_host::Host::with_plugins(plugin_dirs);
            host.load(&islands::IslandPlugin);
            host.load(&symbols::SymbolsPlugin);
            host.load(&selection::SelectionPlugin);
            let mut a = match json {
                Some(j) => {
                    match serde_json::from_str::<Value>(&j).map_err(|e| format!("--args: {e}"))? {
                        Value::Object(m) => m,
                        _ => return Err("--args must be a JSON object".into()),
                    }
                }
                None => serde_json::Map::new(),
            };
            for kv in args {
                let (k, v) = kv
                    .split_once('=')
                    .ok_or_else(|| format!("--arg `{kv}`: expected name=value"))?;
                a.insert(k.to_owned(), Value::String(v.to_owned()));
            }
            let ws = workspace(ws_arg)?;
            let loaded = host.load_plugins(plugin_dirs);
            let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
            let ctx = pw_host::Context {
                workspace: &ws,
                plugins: &loaded,
                plugin_dirs,
                cwd: &cwd,
                invocation: pw_host::Invocation::top(),
            };
            let result = host.attempt(&name, &a, &ctx).map_err(|f| f.text())?;
            Ok((true, json!({ "function": name, "result": result })))
        }
        Command::Check {
            path,
            write_baseline,
            allow_new,
            require_pack,
        } => {
            let file: ConceptFile = load_acf(&path)?;
            let loaded = pw_host::Host::with_plugins(plugin_dirs).load_plugins(plugin_dirs);
            // Whether a profile's render plugin is loaded depends on what the user allowed (ADR
            // 0017), not on the document: it is reported by `plugins` and the Warnings dropdown.
            let mut violations: Vec<_> = loaded
                .diagnostics
                .iter()
                .filter(|d| d.rule != "renderer.plugin-known")
                .cloned()
                .collect();
            violations.extend(file.validate(&loaded.registry));
            let contracts_dir = path.parent().unwrap_or(Path::new(".")).join("contracts");
            let known = contract_ids(&contracts_dir)?;
            for b in &file.blocks {
                let ids = loaded
                    .registry
                    .role_value(b, pw_core::registry::FieldRole::Contracts)
                    .and_then(Value::as_array);
                for c in ids.into_iter().flatten().filter_map(Value::as_str) {
                    if !known.contains(c) {
                        violations.push(Diagnostic {
                            rule: "block.contract-exists",
                            subject: b.id.clone(),
                            message: format!(
                                "contract `{c}` has no file in {}",
                                contracts_dir.display()
                            ),
                        });
                    }
                }
            }
            // The Work Space it belongs to (ADR 0018): its ACF, mounts and the crossings between
            // its repositories.
            let ws = workspace(ws_arg)?;
            let ws_check = check_workspace(&ws, &loaded.registry)?;
            violations.extend(ws_check.violations.iter().cloned());
            let mut types: BTreeMap<&str, usize> = BTreeMap::new();
            for b in &file.blocks {
                *types.entry(b.ty.as_str()).or_default() += 1;
            }
            // Templates no plugin registers (ADR 0024): kept, and listed here with their counts.
            let mut unresolved_templates = file.unresolved_templates(&loaded.registry);
            // Code membership, when the ACF maps blocks to code (`paths`).
            let code = if file.blocks.iter().any(|b| {
                loaded
                    .registry
                    .role_value(b, pw_core::registry::FieldRole::Code)
                    .is_some()
            }) {
                let (mut m, binding_history) =
                    code_membership(&file, &path, &loaded.registry, ws_arg, true)?;
                // Crates of the Work Space's other repositories are crossings between
                // repositories (checked above), not externals.
                let own = ws
                    .code_root(&path)
                    .map(|r| r.id.clone())
                    .unwrap_or_default();
                let others: BTreeSet<String> = ws_check
                    .provided
                    .iter()
                    .filter(|(q, _)| **q != own)
                    .flat_map(|(_, c)| c.iter().cloned())
                    .collect();
                pw_isolate::code::take_workspace_crates(&mut m, &others);
                violations.extend(pw_isolate::code::diagnostics(&m));
                let mut written = Value::Null;
                if write_baseline {
                    let (b, added, removed) =
                        pw_isolate::code::baseline_write(&m, &path, allow_new)?;
                    let text = serde_json::to_string_pretty(&b).map_err(|e| e.to_string())? + "\n";
                    let out = pw_isolate::code::baseline_path(&path);
                    std::fs::write(&out, text).map_err(|e| format!("{}: {e}", out.display()))?;
                    eprintln!(
                        "wrote {} ({} findings: {} added, {} removed)",
                        out.display(),
                        b.findings.len(),
                        added.len(),
                        removed.len()
                    );
                    written =
                        json!({ "findings": b.findings.len(), "added": added, "removed": removed });
                }
                let report = pw_isolate::code::baseline_report(&m, &path);
                violations.extend(report.diagnostics.iter().cloned());
                if require_pack {
                    if let Some(why) = report.skipped {
                        violations.push(Diagnostic {
                            rule: "baseline.skipped",
                            subject: path.display().to_string(),
                            message: format!("--require-pack: {why}"),
                        });
                    }
                }
                unresolved_templates
                    .extend(m.unresolved_templates.iter().map(|(t, n)| (t.clone(), *n)));
                Some(json!({
                    "templates": m.templates,
                    "analysis": m.analysis,
                    "pack": m.pack,
                    "entities": m.entity_owner.len(),
                    "carved": m.carved,
                    "calls": m.calls.len(),
                    "callsReachingEndpoints": m.calls.iter().filter(|c| c.endpoint.is_some()).count(),
                    "endpointMissing": pw_isolate::code::endpoint_missing(&m),
                    "endpointFindings": pw_isolate::code::endpoint_findings(&m).len(),
                    "dangling": {
                        "broken": m.dangling.iter().filter(|d| d.status == "broken").count(),
                        "unknown": m.dangling.iter().filter(|d| d.status == "unknown").count(),
                        "first": m.dangling.iter().take(50).collect::<Vec<_>>(),
                    },
                    "unattributed": {
                        "count": m.unattributed.iter().map(|u| u.count).sum::<usize>(),
                        "systems": m.unattributed,
                    },
                    "memberRefs": m.member_refs,
                    "multiBound": m.multi_bound,
                    "duplicatePaths": {
                        "count": m.duplicate_paths.len(),
                        "first": m.duplicate_paths.iter().take(50).collect::<Vec<_>>(),
                    },
                    "baseline": report,
                    "baselineWritten": written,
                    "endpointUse": {
                        "called": m.endpoint_use.iter().filter(|u| u.status == "called").count(),
                        "unverified": m.endpoint_use.iter().filter(|u| u.status == "unverified").map(|u| &u.block).collect::<Vec<_>>(),
                        "uncalled": m.endpoint_use.iter().filter(|u| u.status == "uncalled").map(|u| &u.block).collect::<Vec<_>>(),
                    },
                    "unresolved": {
                        "count": m.unresolved.iter().map(|u| u.count).sum::<usize>(),
                        "systems": m.unresolved,
                    },
                    "bindingHistory": binding_history,
                    "packLimits": {
                        "unsupported": m.pack_limit_counts.0,
                        "problems": m.pack_limit_counts.1,
                        "first": m.pack_limits,
                    },
                    "lost": m.lost,
                    "plannedSystems": m.planned_systems,
                    "files": m.files.values().map(Vec::len).sum::<usize>(),
                    "unowned": m.unowned.len(),
                    "crates": m.crates.len(),
                    "crossings": m.crossings.len(),
                    "undeclared": m.crossings.iter().filter(|c| c.declared_by.is_empty()).count(),
                    "symbols": m.symbols.len(),
                    "externals": m.externals.len(),
                    "unmappedExternals": m.externals.iter().filter(|e| e.mapped_by.is_none()).count(),
                    "planned": m.symbols.iter().filter(|s| s.status == pw_isolate::code::SymbolStatus::Planned).count(),
                    "emptyGlobs": m.empty_globs,
                    "truncated": m.truncated,
                    "orphans": m.orphans,
                    "unverifiableStitches": m.unverifiable_stitches,
                    "unclaimedSystems": m.unclaimed,
                }))
            } else {
                None
            };
            // Say why there is no code report rather than leaving it silently absent.
            let code_mapping = if code.is_some() {
                Value::Null
            } else {
                json!("none: no block type of this ACF declares a `code` role, so no code is mapped to it")
            };
            // A tag with a lifecycle role silences findings on what it marks: always say so.
            let lifecycle_tags: Vec<Value> = reg_lifecycle(&file, &loaded.registry);
            let data = json!({ "blocks": types, "contracts": known.len(), "code": code, "lifecycleTags": lifecycle_tags, "unresolvedTemplates": unresolved_templates,
                               "codeMapping": code_mapping,
                               "workspace": ws_check.summary,
                               "violations": violations });
            Ok((violations.is_empty(), data))
        }
        Command::Schema { name } => match name.as_str() {
            "block-pack" => Ok((true, json!(schemars::schema_for!(BlockPack)))),
            "acf" => Ok((true, json!(schemars::schema_for!(ConceptFile)))),
            "plugin-manifest" => Ok((true, json!(schemars::schema_for!(Manifest)))),
            "language-pack" => Ok((true, json!(schemars::schema_for!(pw_index::Facts)))),
            "render-profile" => Ok((true, json!(schemars::schema_for!(RenderProfile)))),
            "workspace" => Ok((
                true,
                json!(schemars::schema_for!(pw_store::workspace::Definition)),
            )),
            other => Err(format!("unknown schema `{other}` (expected {SCHEMAS})")),
        },
        Command::Plugins {
            action: Some(PluginsAction::Ledger { plugin, publish }),
        } => ledger_command(&plugin, publish, plugin_dirs),
        Command::Plugins { action: Some(a) } => {
            let (plugin, allow) = match a {
                PluginsAction::Allow { plugin } => (plugin, true),
                PluginsAction::Deny { plugin } => (plugin, false),
                PluginsAction::Ledger { .. } => unreachable!("handled above"),
            };
            let entries = pw_host::Host::decide(&plugin, allow, plugin_dirs)?;
            Ok((true, json!({ "plugin": plugin, "decisions": entries })))
        }
        Command::Scripts { action } => {
            let host = pw_host::Host::with_plugins(plugin_dirs);
            let loaded = host.load_plugins(plugin_dirs);
            let (id, allow) = match action {
                ScriptsAction::Allow { action } => (action, true),
                ScriptsAction::Deny { action } => (action, false),
                ScriptsAction::Approve { action } => {
                    let by = pw_host::influence::author().name;
                    let path = pw_host::scripts::record_approval(
                        &loaded,
                        &host,
                        &workspace(ws_arg)?,
                        &action,
                        &by,
                    )?;
                    return Ok((true, json!({ "action": action, "record": path, "by": by })));
                }
            };
            let by = pw_host::influence::caller();
            let digest = pw_host::scripts::decide(&loaded, &host, &id, allow, &by)?;
            Ok((
                true,
                json!({ "action": id, "allow": allow, "sha256": digest }),
            ))
        }
        Command::Plugins { action: None } => {
            let host = pw_host::Host::with_plugins(plugin_dirs);
            let mut loaded = host.load_plugins(plugin_dirs);
            loaded.diagnostics.extend(host.diagnostics.iter().cloned());
            let plugins: Vec<_> = loaded
                .plugins
                .iter()
                .map(|p| {
                    let types: Vec<_> = loaded
                        .registry
                        .types()
                        .filter(|t| t.plugin == p.manifest.id)
                        .map(|t| &t.id)
                        .collect();
                    let renderers: Vec<_> = loaded
                        .profiles
                        .iter()
                        .filter(|r| r.plugin == p.manifest.id)
                        .map(|r| &r.id)
                        .collect();
                    let natives: Vec<_> = host
                        .natives()
                        .iter()
                        .filter(|n| n.plugin == p.manifest.id)
                        .collect();
                    json!({ "id": p.manifest.id, "title": p.manifest.title, "version": p.manifest.version,
                            "path": p.path, "context": p.manifest.context, "blockTypes": types,
                            "renderProfiles": renderers, "native": natives })
                })
                .collect();
            let data = json!({ "plugins": plugins, "violations": loaded.diagnostics });
            Ok((loaded.diagnostics.is_empty(), data))
        }
        Command::Blocks { r#type } => {
            let reg = pw_host::Host::with_plugins(plugin_dirs)
                .load_plugins(plugin_dirs)
                .registry;
            let Some(id) = r#type else {
                let types: Vec<_> = reg
                    .types()
                    .map(|t| {
                        json!({ "id": t.id, "title": t.decl.title, "plugin": t.plugin,
                                     "extends": reg.ancestry(&t.id).get(1) })
                    })
                    .collect();
                return Ok((true, json!({ "types": types })));
            };
            let t = reg
                .get(&id)
                .ok_or_else(|| format!("unknown block type `{id}`"))?;
            Ok((
                true,
                json!({ "id": t.id, "title": t.decl.title, "description": t.decl.description,
                        "plugin": t.plugin, "ancestry": reg.ancestry(&id), "openFields": t.decl.open_fields,
                        "fields": reg.fields(&id), "links": reg.links(&id) }),
            ))
        }
        Command::Validate { path } => {
            let doc: ConceptFile = load_acf(&path)?;
            let loaded = pw_host::Host::with_plugins(plugin_dirs).load_plugins(plugin_dirs);
            let violations = doc.validate(&loaded.registry);
            let data = json!({ "blocks": doc.blocks.len(), "pluginDiagnostics": loaded.diagnostics,
                               "violations": violations });
            Ok((violations.is_empty(), data))
        }
        Command::RenderProfiles { acf } => {
            let loaded = pw_host::Host::with_plugins(plugin_dirs).load_plugins(plugin_dirs);
            let Some(path) = acf else {
                return Ok((true, json!({ "profiles": loaded.profiles })));
            };
            let file: ConceptFile = load_acf(&path)?;
            let (admissions, default) = loaded.admissions(&file);
            Ok((
                true,
                json!({ "acf": path, "default": default, "profiles": admissions }),
            ))
        }
        Command::Scene {
            acf,
            profile,
            focus,
        } => {
            let host = pw_host::Host::with_plugins(plugin_dirs);
            let loaded = host.load_plugins(plugin_dirs);
            let ws = workspace(ws_arg)?;
            let file: ConceptFile = load_acf(&acf)?;
            let id = match profile {
                Some(id) => id,
                None => loaded.admissions(&file).1.ok_or(
                    "no loaded render profile admits this ACF (the desktop shows it as plain text)",
                )?,
            };
            let reg = loaded
                .profiles
                .iter()
                .find(|p| p.id == id)
                .ok_or_else(|| format!("unknown render profile `{id}`"))?;
            let mut view = host.render_plugin(&reg.profile.plugin).ok_or_else(|| {
                format!("render plugin `{}` is not registered", reg.profile.plugin)
            })?;
            let mut core = HeadlessCore {
                profile: reg.id.clone(),
                plugin_dirs: plugin_dirs.to_vec(),
                status: None,
                host: &host,
                workspace: &ws,
                plugins: &loaded,
            };
            let path = std::path::absolute(&acf).map_err(|e| e.to_string())?;
            view.push(&pw_render::Push::Open { path: &path }, &mut core);
            if focus.is_some() {
                view.push(
                    &pw_render::Push::Place {
                        focus: focus.as_deref(),
                        expanded: &[],
                    },
                    &mut core,
                );
            }
            // What the view sent, retained as the desktop's canvas does (bounded drain).
            let mut canvas: pw_render::canvas::Canvas = Default::default();
            for _ in 0..64 {
                match view.canvas(None)? {
                    Some(u) => canvas.apply(u)?,
                    None => break,
                }
            }
            let Some(info) = canvas.info.take() else {
                return Err(core
                    .status
                    .unwrap_or_else(|| format!("`{}` drew nothing", reg.profile.plugin)));
            };
            if focus.is_some() && info.focus != focus {
                return Err(format!(
                    "`{}` is not a level of profile `{}`",
                    focus.unwrap_or_default(),
                    reg.id
                ));
            }
            let positions: Vec<_> = canvas.positions().to_vec();
            let (anchors, groups, items) = canvas.counts();
            Ok((
                true,
                json!({
                    "profile": reg.id,
                    "plugin": reg.profile.plugin,
                    "view": info,
                    "positions": positions,
                    "canvas": { "anchors": anchors, "groups": groups, "items": items },
                }),
            ))
        }
        Command::Children { block, file } => {
            let acf: ConceptFile = load_acf(&file)?;
            let reg = pw_host::Host::with_plugins(plugin_dirs)
                .load_plugins(plugin_dirs)
                .registry;
            let Some(id) = block else {
                let roots: Vec<_> = acf.roots.iter().map(|r| summary(&acf, r)).collect();
                return Ok((true, json!({ "block": null, "children": roots })));
            };
            let b = find(&acf, &id)?;
            let mut children = Vec::new();
            for (label, targets) in &b.links {
                if is_forward(&reg, &b.ty, label) {
                    for t in targets {
                        children.push(json!({ "via": label, "block": summary(&acf, t) }));
                    }
                }
            }
            Ok((true, json!({ "block": id, "children": children })))
        }
        // Served by `main` before any envelope (the protocol owns stdout).
        Command::Mcp { .. } => Err("`mcp` is served directly".into()),
        Command::InfluenceHook => Err("`influence-hook` is served directly".into()),
        Command::Serve { port, file } => {
            pw_fault::install_from_env()?;
            let state = pw_serve::State::load(workspace(ws_arg)?, plugin_dirs, &file)?;
            let listener =
                pw_serve::bind(port).map_err(|e| format!("bind 127.0.0.1:{port}: {e}"))?;
            let addr = listener.local_addr().map_err(|e| e.to_string())?;
            emit(
                "ok",
                json!({ "url": format!("http://{addr}"), "routes": pw_serve::ROUTES.iter().map(|r| r.path).collect::<Vec<_>>() }),
            );
            pw_serve::serve(listener, std::sync::Arc::new(state)).map_err(|e| e.to_string())?;
            Ok((true, json!({})))
        }
        Command::Run {
            select,
            suites,
            repeat,
            fuzz_seconds,
            zap_minutes,
            zap,
            file,
        } => {
            let ws = workspace(ws_arg)?;
            let root = ws
                .primary()
                .next()
                .ok_or("the Work Space has no primary root")?
                .path
                .clone();
            let mut opts = pw_run::Options::new(
                &root,
                &file.canonicalize().unwrap_or(file.clone()),
                plugin_dirs.to_vec(),
            );
            opts.systems = select;
            opts.suites = suites
                .iter()
                .map(|s| {
                    pw_run::Suite::parse(s)
                        .ok_or_else(|| format!("unknown suite `{s}` (tests, fuzz, zap, faults)"))
                })
                .collect::<Result<_, _>>()?;
            opts.repeat = repeat;
            opts.fuzz_seconds = fuzz_seconds;
            opts.zap_minutes = zap_minutes;
            opts.zap = zap;
            let run = pw_run::run(&opts, &ws, &mut |line| eprintln!("[run] {line}"))?;
            let ok = !run
                .findings
                .iter()
                .any(|f| f.severity == pw_run::Severity::Error);
            Ok((ok, json!(run)))
        }
        Command::Island {
            select,
            policies,
            default,
            file,
        } => {
            let check = |p: &str| match p {
                "pass" | "stub" | "block" => Ok(()),
                other => Err(format!("unknown policy `{other}` (pass, stub, block)")),
            };
            check(&default)?;
            let mut map = std::collections::BTreeMap::new();
            for p in &policies {
                let (id, policy) = p.split_once('=').ok_or_else(|| {
                    format!("`{p}`: expected <stitch>@<caller>[#<endpoint>]=policy")
                })?;
                check(policy)?;
                map.insert(id.to_owned(), policy.to_owned());
            }
            let ws = workspace(ws_arg)?;
            let root = ws
                .primary()
                .next()
                .ok_or("the Work Space has no primary root")?
                .path
                .clone();
            let opts = pw_run::Options::new(
                &root,
                &file.canonicalize().unwrap_or(file.clone()),
                plugin_dirs.to_vec(),
            );
            let ctx = pw_run::Context::load(&opts, &ws)?;
            let (files, _) =
                pw_store::search::code_files(&ws, pw_store::search::MAX_FILES_PER_ROOT);
            let rels: Vec<String> = files.into_iter().map(|f| f.rel).collect();
            eprintln!("[island] building {select} in isolation");
            let r = pw_run::island::run(
                &opts,
                &ctx,
                &rels,
                &select,
                &map,
                &default,
                &Default::default(),
            )?;
            let ok =
                r.blocked.is_empty() && r.built && r.failed == r.stub_failures + r.blocked_failures;
            Ok((
                ok,
                json!({ "island": r, "findings": pw_run::island::findings(&r) }),
            ))
        }
        Command::Packs => Ok((
            true,
            json!({
                "packs": [pw_index::pack_capabilities()?],
                "qualification": "patchwork-rust:QUALIFICATION.md",
            }),
        )),
        Command::Runs { id } => {
            let ws = workspace(ws_arg)?;
            let root = ws
                .primary()
                .next()
                .ok_or("the Work Space has no primary root")?
                .path
                .clone();
            let dir = root.join(".patchwork/runs");
            match id {
                Some(id) => Ok((true, json!(pw_run::load(&dir, &id)?))),
                None => Ok((true, json!({ "runs": pw_run::list(&dir) }))),
            }
        }
        Command::Workspace { migrate: true, .. } => migrate_workspace(ws_arg),
        Command::Workspace {
            init: true, name, ..
        } => {
            let dir = match ws_arg {
                Some(p) => p.clone(),
                None => std::env::current_dir().map_err(|e| e.to_string())?,
            };
            let c = pw_store::workspace::create(&dir, name.as_deref())?;
            Ok((
                c.workspace.problems.is_empty(),
                json!({ "definition": c.definition, "acf": c.acf, "adopted": c.adopted,
                        "name": c.workspace.name, "violations": c.workspace.problems }),
            ))
        }
        Command::Workspace { view: true, .. } => {
            let ws = workspace(ws_arg)?;
            let (file, unread) = ws.write_view()?;
            Ok((
                unread.is_empty(),
                json!({ "view": file, "violations": unread }),
            ))
        }
        Command::Workspace { .. } => {
            let ws = workspace(ws_arg)?;
            let ok = ws.problems.is_empty();
            let data = json!({
                "name": ws.name,
                "file": ws.file,
                "primary": ws.primary().count(),
                "references": ws.references().count(),
                "roots": ws.roots,
                "violations": ws.problems,
            });
            Ok((ok, data))
        }
        Command::Search {
            text,
            role,
            root,
            paths_only,
            content_only,
            max,
        } => {
            use pw_store::workspace::Role;
            let ws = workspace(ws_arg)?;
            let mut q = pw_store::search::Query::new(&text.join(" "));
            q.paths = !content_only;
            q.content = !paths_only;
            q.roots = root;
            q.max_hits = max;
            q.role = match role.as_deref() {
                None => None,
                Some("primary") => Some(Role::Primary),
                Some("reference") => Some(Role::Reference),
                Some(other) => {
                    return Err(format!(
                        "unknown role `{other}` (expected `primary` or `reference`)"
                    ))
                }
            };
            if let Some(unknown) = q.roots.iter().find(|r| ws.root(r).is_none()) {
                return Err(format!(
                    "unknown root `{unknown}`; see `patchwork workspace`"
                ));
            }
            Ok((true, json!(pw_store::search::search(&ws, &q))))
        }
        Command::Impact {
            target,
            diff,
            depth,
            max,
            file,
        } => {
            let acf: ConceptFile = load_acf(&file)?;
            let reg = pw_host::Host::with_plugins(plugin_dirs)
                .load_plugins(plugin_dirs)
                .registry;
            let (m, facts, root, _) = code_facts(&acf, &file, &reg, ws_arg, false)?;
            let facts = facts.ok_or("impact needs the Rust language pack's facts")?;
            let (label, start) = impact_start(&facts, &root, target.as_deref(), diff.as_deref())?;
            if start.is_empty() && diff.is_none() {
                return Err(format!("`{label}` names no item in the code"));
            }
            let contracts = file.parent().unwrap_or(Path::new(".")).join("contracts");
            let input = pw_impact::Input {
                acf: &acf,
                membership: &m,
                facts: &facts,
                contracts_dir: Some(&contracts),
            };
            let r = pw_impact::report(&input, &label, &start, depth, max);
            Ok((true, json!(r)))
        }
        Command::Acf {
            action: AcfCommand::Set { blocks, root, file },
        } => {
            let blocks = parse_blocks(&blocks)?;
            Ok((true, edit_acf(&file, plugin_dirs, ws_arg, &blocks, &root)?))
        }
        Command::Acf {
            action: AcfCommand::Remove { ids, file },
        } => Ok((true, remove_acf(&file, plugin_dirs, ws_arg, &ids)?)),
        Command::Acf {
            action:
                AcfCommand::Convert {
                    files,
                    to,
                    out,
                    check,
                },
        } => convert_acf(&files, to.as_deref(), out.as_deref(), check, plugin_dirs),
        Command::Session {
            action: SessionCommand::List { file },
        } => {
            let acf: ConceptFile = load_acf(&file)?;
            Ok((
                true,
                json!({ "sessions": pw_isolate::session::sessions(&acf) }),
            ))
        }
        Command::Session {
            action:
                SessionCommand::New {
                    id,
                    select,
                    mode,
                    suites,
                    name,
                    file,
                },
        } => {
            let acf: ConceptFile = load_acf(&file)?;
            let reg = pw_host::Host::with_plugins(plugin_dirs)
                .load_plugins(plugin_dirs)
                .registry;
            let mode =
                pw_isolate::Mode::parse(&mode).ok_or_else(|| format!("unknown mode `{mode}`"))?;
            let block = pw_isolate::session::session_block(
                &acf,
                &reg,
                &id,
                name.as_deref(),
                &select,
                mode,
                &suites,
            )?;
            Ok((
                true,
                edit_acf(
                    &file,
                    plugin_dirs,
                    ws_arg,
                    &[block],
                    std::slice::from_ref(&id),
                )?,
            ))
        }
        Command::Session {
            action:
                SessionCommand::Policy {
                    session,
                    key,
                    policy,
                    fault,
                    file,
                },
        } => {
            let acf: ConceptFile = load_acf(&file)?;
            let reg = pw_host::Host::with_plugins(plugin_dirs)
                .load_plugins(plugin_dirs)
                .registry;
            let blocks = pw_isolate::session::policy_blocks(
                &acf,
                &reg,
                &session,
                &key,
                &policy,
                fault.as_deref(),
            )?;
            Ok((true, edit_acf(&file, plugin_dirs, ws_arg, &blocks, &[])?))
        }
        Command::Session {
            action: SessionCommand::Run { session, file },
        } => {
            let ws = workspace(ws_arg)?;
            let root = ws
                .primary()
                .next()
                .ok_or("the Work Space has no primary root")?
                .path
                .clone();
            let opts = pw_run::Options::new(
                &root,
                &file.canonicalize().unwrap_or(file.clone()),
                plugin_dirs.to_vec(),
            );
            let run = pw_run::run_session(&opts, &ws, &session, &mut |line| {
                eprintln!("[session] {line}")
            })?;
            let ok = !run
                .findings
                .iter()
                .any(|f| f.severity == pw_run::Severity::Error);
            Ok((ok, json!(run)))
        }
        Command::Session {
            action: SessionCommand::Plan { select, mode, file },
        } => {
            let mode = pw_isolate::Mode::parse(&mode).ok_or_else(|| {
                format!("unknown mode `{mode}` (expected `together` or `separately`)")
            })?;
            let acf: ConceptFile = load_acf(&file)?;
            let reg = pw_host::Host::with_plugins(plugin_dirs)
                .load_plugins(plugin_dirs)
                .registry;
            let plan = pw_isolate::plan(&acf, &reg, &select, mode);
            if plan.islands.is_empty() {
                return Err(format!(
                    "no selected block can root an island (ignored: {})",
                    plan.ignored.join(", ")
                ));
            }
            // What each island stands for in code; undeclared crossings are its unknowns.
            let (m, _) = code_membership(&acf, &file, &reg, ws_arg, false)?;
            let code: Vec<_> = plan
                .islands
                .iter()
                .map(|i| pw_isolate::code::island_code(&m, &i.members))
                .collect();
            let mut data = json!(plan);
            data["code"] = json!(code);
            data["analysis"] = json!(m.analysis);
            Ok((true, data))
        }
        Command::Links { block, file } => {
            let acf: ConceptFile = load_acf(&file)?;
            let b = find(&acf, &block)?;
            let mut outgoing: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
            for (label, targets) in &b.links {
                outgoing.insert(label, targets.iter().map(|t| summary(&acf, t)).collect());
            }
            let mut incoming: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
            for o in &acf.blocks {
                for (label, targets) in &o.links {
                    if targets.contains(&block) {
                        incoming
                            .entry(label)
                            .or_default()
                            .push(summary(&acf, &o.id));
                    }
                }
            }
            let data = json!({ "block": summary(&acf, &block), "outgoing": outgoing, "incoming": incoming });
            Ok((true, data))
        }
    }
}

/// The core a renderer talks to when the CLI opens a file headless (`patchwork scene`): it
/// names the profile and plugin folders and keeps the last status; nothing is selected or opened.
struct HeadlessCore<'a> {
    profile: String,
    plugin_dirs: Vec<PathBuf>,
    status: Option<String>,
    host: &'a pw_host::Host,
    workspace: &'a pw_store::workspace::Workspace,
    plugins: &'a pw_plugins::Loaded,
}

impl pw_render::RenderCore for HeadlessCore<'_> {
    fn select(&mut self, _id: &str) {}
    fn open(&mut self, _path: &Path) {}
    fn request_redraw(&mut self) {}
    fn set_status(&mut self, text: &str) {
        self.status = Some(text.to_owned());
    }
    fn report(&mut self, problem: pw_render::Problem) {
        eprintln!("{}: {}", problem.rule, problem.message);
    }
    fn file_facts(&self, _path: &Path) -> Option<pw_render::FileFacts> {
        None
    }
    fn view_context(&self) -> pw_render::ViewContext {
        pw_render::ViewContext {
            profile: Some(self.profile.clone()),
            plugin_dirs: self.plugin_dirs.clone(),
        }
    }
    fn call(&self, name: &str, args: &Value) -> Result<Value, String> {
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        self.host.call(
            name,
            &args.as_object().cloned().unwrap_or_default(),
            &pw_host::Context {
                workspace: self.workspace,
                plugins: self.plugins,
                plugin_dirs: &self.plugin_dirs,
                cwd: &cwd,
                invocation: pw_host::Invocation::top()
                    .with_capabilities(&[pw_host::Capability::Navigation]),
            },
        )
    }
}

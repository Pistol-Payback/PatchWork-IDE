//! All desktop state, owned by Rust (ADR 0004): Work Space, open ACF, selection, focus, tree
//! expansion, view. Every user action is a method here that returns the [`Patch`] of HTML
//! fragments to swap; the render thread reads the same state to draw.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pw_core::document::Document;
use pw_core::registry::Diagnostic;
use pw_plugins::Loaded;
use pw_render::canvas::{self, Canvas, Rect};
use pw_store::workspace::{Role, Workspace};
use pw_ui::details::Tab;
use pw_ui::files::FileEntry;
use pw_ui::icons::{icon, Icon};
use pw_ui::{cmd, esc, Patch};
use serde_json::json;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftPanel {
    /// The whole Work Space as a file tree.
    Explorer,
    /// The Work Space's ACF files, one click from the render window.
    Concepts,
    Types,
    Profiles,
    /// The island planned from the selection and its boundary (ADR 0005).
    Isolation,
    /// Runs: tests, fuzzing, ZAP, fault injection; findings per System (ADR 0008).
    Runs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainTab {
    /// The main IDE workspace: explorer, render window, Concept Tree, Block Details.
    Workspace,
    Scripts,
    Plugins,
    Settings,
}

pub struct Doc {
    pub path: PathBuf,
    pub acf: Arc<Document>,
    pub problems: Vec<Diagnostic>,
    pub profile: String,
    pub focus: Option<String>,
    pub selected: Option<String>,
    /// Every selected block (Nif Kit multi-selection); `selected` is the primary (last clicked).
    pub selection: Vec<String>,
    pub expanded: HashSet<String>,
    /// Outside neighbours exploded one level down on this level (not persisted; forgotten on
    /// changing level or profile).
    pub exploded: Vec<String>,
    /// What the graph's renderer retains in the canvas (its display list, positions, camera,
    /// and what it says it shows), applied from its updates (the canvas protocol, phase C2).
    pub canvas: Canvas,
    /// The file as last read, to notice edits made elsewhere (hot reload).
    pub stamp: Stamp,
    /// The Work Space definition this view was written from (`path` is then its view ACF,
    /// read-only, rewritten when the definition changes), and the definition as last seen.
    pub source: Option<PathBuf>,
    pub source_seen: Option<FileMeta>,
    /// Where Back returns to: the places (level and selection) this document was at before each
    /// jump, newest last, at most [`MAX_BACK`].
    pub back: Vec<Place>,
}

/// A place in a document: the render window's level and the selection (Back restores it).
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub focus: Option<String>,
    pub selected: Option<String>,
    pub selection: Vec<String>,
}

/// Places Back remembers per document.
const MAX_BACK: usize = 100;

/// What a context menu was opened on: the object, never the panel listing it, so the same file
/// or block offers the same things everywhere ([`MenuPlace`] says what a place adds).
#[derive(Debug, Clone, PartialEq)]
pub enum MenuTarget {
    /// A block, by id, with its isolation policy key when the row sits in a Stitch direction.
    Block { id: String, key: Option<String> },
    /// A connector of the render window: its pick (`edge:<k>`, resolved through what the view
    /// shows).
    Connector(String),
    /// A file.
    File(PathBuf),
}

impl MenuTarget {
    /// The target a row names in its `data-menu` (`pw_ui::block_menu`, `pw_ui::file_menu`).
    pub fn parse(target: &serde_json::Value) -> Option<MenuTarget> {
        if let Some(id) = target.get("block").and_then(|v| v.as_str()) {
            let key = target.get("key").and_then(|v| v.as_str());
            return Some(MenuTarget::Block {
                id: id.to_owned(),
                key: key.map(str::to_owned),
            });
        }
        let file = target.get("file").and_then(|v| v.as_str())?;
        Some(MenuTarget::File(PathBuf::from(file)))
    }
}

/// Where a context menu opened, for what only that place can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuPlace {
    /// Any list of the page.
    Panel,
    /// The render window: adds what acts on the level drawn (Enter, Explode, Collapse).
    Render,
}

/// What inline rows of a block's Connections show, by target id: bodies (a Stitch's
/// functions), hover actions, and titles (`CLI → Isolation`).
type InlineViews = (
    BTreeMap<String, String>,
    BTreeMap<String, String>,
    BTreeMap<String, String>,
);

/// One change's blast radius: when, and the Systems and Stitches reached with their call
/// distances.
pub type Blast = (
    std::time::Instant,
    BTreeMap<String, u32>,
    BTreeMap<String, u32>,
);

/// A code change the watcher attributed (live activity).
#[derive(Debug, Clone)]
pub struct ActivityEvent {
    pub at: std::time::Instant,
    pub touch: pw_isolate::code::Touch,
}

/// Events kept for the session (oldest dropped first).
const ACTIVITY_MAX: usize = 500;

/// The code an ACF describes (ADR 0018 amendment 2): its home root and every root its claims
/// name (read from `doc` by role), every primary root for the Work Space ACF (the Work Space
/// ACF, else the first primary root, when no ACF is open). Bounded; `true` when cut. The home
/// root first.
pub fn code_files(
    ws: &Workspace,
    acf: Option<&Path>,
    doc: Option<(&Document, &pw_core::registry::Registry)>,
) -> (
    Vec<pw_store::search::FileRef>,
    bool,
    Vec<pw_store::search::CodeRoot>,
) {
    let claimed = doc
        .map(|(d, reg)| pw_store::search::claimed_roots(d, reg))
        .unwrap_or_default();
    let at = acf
        .map(Path::to_path_buf)
        .or_else(|| ws.acf.clone())
        .or_else(|| ws.primary().next().map(|r| r.path.clone()));
    match at {
        Some(p) => {
            pw_store::search::code_files_for(ws, &p, &claimed, pw_store::search::MAX_FILES_PER_ROOT)
        }
        None => (Vec::new(), false, Vec::new()),
    }
}

/// The roots a mapping indexes, as the language pack takes them.
pub fn root_files(parts: &[pw_store::search::CodeRoot]) -> Vec<pw_index::RootFiles> {
    parts
        .iter()
        .map(|p| pw_index::RootFiles {
            prefix: p.prefix.clone(),
            root: pw_run::plain(&p.path),
            files: p.rels.clone(),
        })
        .collect()
}

/// Map `acf` onto the primary root's files with `facts` (or a fresh cut when `None`), and save
/// the bindings. Free of session state so the watcher can run it outside the session lock.
/// A path's file name, for labels.
fn file_name(p: &Path) -> String {
    p.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

pub fn map_code(
    ws: &Workspace,
    reg: &pw_core::registry::Registry,
    acf: &Document,
    acf_path: Option<&Path>,
    facts: Option<&pw_index::Facts>,
) -> Option<(pw_isolate::code::Membership, Option<pw_index::Facts>)> {
    if !acf.blocks().any(|b| {
        reg.role_value(b, pw_core::registry::FieldRole::Code)
            .is_some()
    }) {
        return None;
    }
    let (files, truncated, parts) = code_files(ws, acf_path, Some((acf, reg)));
    let files: Vec<_> = files
        .into_iter()
        .map(|f| pw_isolate::code::SourceFile {
            rel: f.rel,
            abs: f.abs,
        })
        .collect();
    let roots = root_files(&parts);
    let root = roots.first()?.root.clone();
    // A fresh cut goes through the Work Space's fact catalogue (ADR 0021): the current
    // generation when no input's bytes changed, else only the changed roots re-cut, published.
    // The generation it is, to record the mapping's resolution in.
    let mut opened: Option<(pw_index::generations::Store, u64)> = None;
    let fresh = match facts {
        Some(_) => None,
        None => {
            // The open ACF and every file its mounts read (decision 5).
            let claims: Vec<_> = acf_path
                .map(Path::to_path_buf)
                .into_iter()
                .chain(pw_store::mount::mounted_files(ws, acf))
                .map(|p| pw_index::generations::ClaimFile {
                    path: ws.acf_identity(&p),
                    file: p,
                })
                .collect();
            // Facts are written as the code plugin's predicate blocks: without its types the
            // catalogue cannot publish, and the fresh facts are not had either (said on stderr).
            match pw_index::blocks::Codec::for_active_pack(reg, Default::default())
                .and_then(|c| Ok(pw_index::generations::Store::for_home(&root)?.with_codec(c)))
                .and_then(|s| {
                    let found = pw_index::generations::Discovery {
                        parts: roots.clone(),
                        truncated,
                    };
                    // Discovery again under the catalogue lock (a file added meanwhile refuses).
                    let rediscover = || {
                        let (_, truncated, parts) = code_files(ws, acf_path, Some((acf, reg)));
                        pw_index::generations::Discovery {
                            parts: root_files(&parts),
                            truncated,
                        }
                    };
                    Ok((
                        pw_index::generations::open(&s, &found, &claims, &rediscover)?,
                        s,
                    ))
                }) {
                Ok((o, store)) => {
                    for n in &o.notes {
                        eprintln!("[facts] {n}");
                    }
                    opened = o.pinned.as_ref().map(|p| (store, p.generation()));
                    Some(o.facts)
                }
                Err(e) => {
                    eprintln!("[facts] {e}");
                    None
                }
            }
        }
    };
    let facts = facts.or(fresh.as_ref());
    // The open ACF's own binding history (H3); with no file, nothing to remember it by.
    let identity = acf_path.map(|p| ws.acf_identity(p));
    let pack = facts.map(|f| f.pack.clone()).unwrap_or_default();
    let claims = pw_store::search::claims_digest(acf);
    let previous = identity
        .as_deref()
        .map(|id| {
            pw_index::load_bindings(
                &pw_store::siblings::binding_history(&root, id),
                id,
                &pack,
                &claims,
            )
        })
        .unwrap_or_default();
    for n in &previous.notes {
        eprintln!("[bindings] {n}");
    }
    let m = pw_isolate::code::membership(acf, reg, &files, truncated, facts, &previous.bindings);
    if let (Some(id), Some(_)) = (&identity, facts) {
        let lost: Vec<String> = m.lost.iter().map(|l| l.key.clone()).collect();
        if let Err(e) = pw_index::save_bindings(
            &pw_store::siblings::binding_history(&root, id),
            id,
            &pack,
            &claims,
            previous.generation,
            &m.bindings,
            &lost,
        ) {
            eprintln!("[bindings] {e}");
        }
        // This generation's claim-to-fact resolution (ADR 0021 decision 3); the history beside
        // the ACF stays the memory across generations.
        if let Some((store, g)) = &opened {
            let record = serde_json::json!({
                "pack": pack, "claims": claims, "bindings": m.bindings, "lost": lost,
            });
            match store.record_resolution(*g, id, &record) {
                Ok(pw_index::generations::Outcome::Refused { reason }) => {
                    eprintln!("[facts] resolution not recorded: {reason}");
                }
                Err(e) => eprintln!("[facts] resolution not recorded: {e}"),
                Ok(_) => {}
            }
        }
    }
    Some((m, fresh))
}

/// Modification time and length of a file, as last handled.
pub type FileMeta = (Option<std::time::SystemTime>, u64);

/// What the desktop last read from the open ACF. An edit is reloaded once the file has stopped
/// changing for one poll, and only when its text differs from what was read (so the desktop's
/// own writes do not reload).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stamp {
    pub seen: Option<FileMeta>,
    pub pending: Option<FileMeta>,
    pub hash: u64,
}

fn file_meta(path: &Path) -> Option<FileMeta> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok(), m.len()))
}

fn text_hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// A file open in a code tab (the shared text editor). The text lives in the editor; Rust keeps
/// what a save needs.
#[derive(Debug, Clone)]
pub struct CodeTab {
    pub path: PathBuf,
    pub root: String,
    pub rel: String,
    pub read_only: bool,
    /// Fingerprint of the content the editor was loaded from or last saved as.
    pub base: u64,
    /// The text the editor holds as saved: the file, or the file with the person's own pending
    /// proposals laid over it (ADR 0022). A Save is diffed against this.
    pub shown: String,
    pub dirty: bool,
}

/// One of the person's own pending code proposals as a code tab shows it: its span in the file
/// (`s..e`) and in the text shown (`cs..ce`).
#[derive(Debug, Clone)]
struct Overlay {
    id: String,
    revision: String,
    s: usize,
    e: usize,
    cs: usize,
    ce: usize,
    text: String,
}

/// `old` with `ov` (ascending, not overlapping) laid over it; fills each one's shown span.
fn compose(old: &str, ov: &mut [Overlay]) -> String {
    let mut out = String::with_capacity(old.len());
    let mut at = 0;
    for o in ov.iter_mut() {
        out.push_str(&old[at..o.s]);
        o.cs = out.len();
        out.push_str(&o.text);
        o.ce = out.len();
        at = o.e;
    }
    out.push_str(&old[at..]);
    out
}

impl CodeTab {
    fn view(&self, ws: &Workspace) -> pw_ui::editor::TabView {
        let name = self
            .path
            .file_name()
            .map_or_else(|| self.rel.clone(), |n| n.to_string_lossy().into_owned());
        let primary = ws.root(&self.root).is_some_and(|r| r.role == Role::Primary);
        pw_ui::editor::TabView {
            path: self.path.clone(),
            name,
            title: if primary {
                self.rel.clone()
            } else {
                format!("{}/{}", self.root, self.rel)
            },
            dirty: self.dirty,
            read_only: self.read_only,
        }
    }
}

/// A `patchwork` command running in the background (a context-menu action, or a line typed
/// in the console): its output reaches the console line by line as it comes.
pub struct Job {
    key: String,
    /// What the console calls it: the function (`patchwork:rebuild`) or `console`.
    pub label: String,
    child: std::process::Child,
    /// Lines from its stdout (`true`) and stderr; disconnected once both ended.
    lines: std::sync::mpsc::Receiver<(bool, String)>,
    ended: bool,
    /// Its stdout so far (the CLI's JSON envelope), bounded.
    stdout: String,
    /// Show stdout in the console too (a typed command), not only its outcome.
    echo: bool,
    /// Its record on disk, which the CLI and agents read (`console:read`; contract
    /// `console.md`), when the Work Space has a folder to keep it in.
    record: Option<pw_store::console::Recorder>,
}

/// Stdout a job keeps for its envelope.
const MAX_JOB_STDOUT: usize = 4 * 1024 * 1024;

/// What a job runs: the CLI beside this app with arguments, or a line in the system shell.
enum Run {
    Cli(Vec<String>),
    Shell(String),
}

/// Which pane the bottom panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bottom {
    Info,
    Console,
}

/// A mapping of the open ACF's code waiting for the watcher (F1): opening draws at once, the
/// code is mapped off the session lock, and the result is adopted only while the same document
/// (`generation`) is still open.
#[derive(Debug, Clone)]
pub struct MapRequest {
    pub path: PathBuf,
    pub acf: Arc<Document>,
    pub generation: u64,
}

pub struct Session {
    /// Map an opened ACF's code in the background (F1: the app) instead of before it is drawn
    /// (tests and the self-test, which read the mapping right after opening).
    pub map_in_background: bool,
    /// The opened ACF's code is being mapped: what depends on it shows pending, never a default.
    pub code_pending: bool,
    /// The mapping the watcher should do next.
    pub map_request: Option<MapRequest>,
    /// A script run captured and waiting for the command to start it off the UI thread.
    pub script_request: Option<crate::scripts::ScriptJob>,
    /// The open file with its unapplied edits, while it has any (ADR 0035).
    shown: Option<pw_core::acf::ConceptFile>,
    /// Bumped by every open, so a late mapping never lands on another document.
    pub open_generation: u64,
    /// The Work Space (ADR 0007): primary roots hold the code being built; reference roots are
    /// read-only material shown in the Explorer's References group.
    pub ws: Workspace,
    /// Primary root folders (ACF and plugin discovery happen only here).
    pub roots: Vec<PathBuf>,
    pub explorer_roots: Vec<pw_ui::explorer::ExplorerRoot>,
    pub plugin_dirs: Vec<PathBuf>,
    /// The master registry (ADR 0017): render plugins and functions, by the plugins that own them.
    pub host: std::sync::Arc<pw_host::Host>,
    /// The render plugin drawing the open ACF, and the text viewer for code tabs: the views
    /// the render plugin core talks to (ADR 0017 §3). The active one owns the right rail.
    pub graph_view: Option<Box<dyn pw_render::RenderPlugin>>,
    pub text_view: Option<Box<dyn pw_render::RenderPlugin>>,
    /// Problems render plugins reported (`RenderCore::report`), newest last, bounded.
    pub view_problems: Vec<Diagnostic>,
    /// The Endpoint baseline's notes for the open ACF (not compared, staleness suppressed):
    /// warnings, so a skipped baseline is visible, not only its violations.
    pub baseline_notes: Vec<Diagnostic>,
    /// Mounted ACFs read for checks, kept until their files change.
    pub mount_cache: std::cell::RefCell<pw_store::mount::MountCache>,
    /// Applying a view's calls: pushes are not sent again meanwhile (no re-entry).
    pushing: bool,
    pub loaded: std::sync::Arc<Loaded>,
    pub files: Vec<FileEntry>,
    pub files_truncated: bool,
    /// Concepts panel filter.
    pub query: String,
    /// Explorer: expanded folders, search, and the selected non-ACF file.
    pub explorer_open: HashSet<PathBuf>,
    pub explorer_query: String,
    pub explorer_selected: Option<PathBuf>,
    /// Transient status-bar message (not an error).
    pub notice: Option<String>,
    /// The documents opened from a node of another (a `core.acf` reference in the Work Space view,
    /// ADR 0018), newest last: Back at the top of the current one returns to the last.
    pub doc_back: Vec<PathBuf>,
    /// Concept Tree search (UniQuery terms) and Simple/Full row mode.
    pub tree_query: String,
    /// The tag the tree and the graph are filtered by.
    pub tree_tag: Option<String>,
    pub tree_full: bool,
    pub doc: Option<Doc>,
    pub left: LeftPanel,
    pub tab: MainTab,
    pub details_tab: Tab,
    /// Connections groups and inline rows whose open state was flipped (Nif Kit keeps these
    /// per inspector), and each group's filter.
    pub link_toggled: HashSet<String>,
    /// Background work in progress, by key (Nif Kit's activity indicator): the header's
    /// activity line shows while any is active.
    pub work: BTreeMap<String, String>,
    pub link_filters: BTreeMap<String, String>,
    /// Render surface rectangle in its own pixels (`[0, 0, w, h]`).
    pub region: Rect,
    /// The render lane's top-left on the window surface (physical px) and the surface's size:
    /// overlay mode (ADR 0015) draws the graph there, under the transparent page.
    pub region_at: [f32; 2],
    pub surface: (u32, u32),
    /// The canvas clock's start: animations and overlay times are seconds since.
    pub clock: std::time::Instant,
    /// The overlays the graph's renderer last got (pushed again only when they change).
    overlays_sent: Option<canvas::Overlays>,
    /// The selection the graph's renderer last got.
    selection_pushed: Vec<String>,
    /// Overlay layers other plugins and agents wrote for the open file (`.patchwork/overlays`
    /// beside it), and the layer folder's files as last seen.
    layers: Vec<canvas::Layer>,
    layers_seen: Vec<(PathBuf, Option<FileMeta>)>,
    /// Isolation: how a multi-selection becomes islands, the plan for the current selection,
    /// and its render view (members, inbound, outbound).
    pub iso_mode: pw_isolate::Mode,
    pub island_plan: Option<pw_isolate::Plan>,
    pub island_view: Option<canvas::Island>,
    /// The open ACF's Systems mapped onto the primary roots' files (when it declares `paths`).
    pub membership: Option<pw_isolate::code::Membership>,
    /// The Rust language pack's facts for the open ACF's Work Space (exact call sites).
    pub facts: std::cell::RefCell<Option<pw_index::Facts>>,
    /// Per island of `island_plan`: its files, crates and undeclared crossings.
    pub island_code: Vec<pw_isolate::code::IslandCode>,
    /// Sessions (ADR 0010): the session loaded in the Isolation panel and the policy drafted
    /// for each boundary Stitch (stitch → pass / stub / block / fault), saved with the session.
    pub active_session: Option<String>,
    pub draft_policies: BTreeMap<String, String>,
    /// Live activity: code changes the watcher attributed this session, oldest first (the
    /// renderer lifts them onto what it draws).
    pub activity: Vec<ActivityEvent>,
    /// Blast radius of recent changes (pw-impact): when, the Systems and the Stitches reached;
    /// and the latest one's System names for the status bar.
    pub blast: Vec<Blast>,
    blast_names: Vec<String>,
    /// Tab tear-out (Nif Kit's windows): tickets this window wrote and waits on, and a ticket
    /// to adopt once the page is ready (this window was started by a tear-out).
    pub outgoing: Vec<(PathBuf, crate::transfer::Ticket, std::time::Instant)>,
    pub incoming: Option<PathBuf>,
    /// Systems whose code changed after the shown run: its evidence for them is stale.
    pub stale: BTreeSet<String>,
    /// Code tabs in the center lane, and the active one (`None`: the render window).
    pub code_tabs: Vec<CodeTab>,
    pub active_code: Option<PathBuf>,
    /// A dirty tab whose close was asked once; asking again discards its changes.
    pub close_pending: Option<PathBuf>,
    /// The latest run (loaded from `.patchwork/runs` at start) and its per-block status for
    /// the render window.
    pub run: Option<pw_run::Run>,
    pub status_view: BTreeMap<String, canvas::Status>,
    /// Suites the next run includes, and a run in progress with its log.
    pub run_suites: Vec<pw_run::Suite>,
    pub running: bool,
    /// The drawer over the left panel (ADR 0040) is open, and what its search says.
    pub drawer: bool,
    pub drawer_query: String,
    pub run_log: Vec<String>,
    /// A run started elsewhere (the CLI, an agent) that this window is following: its id and
    /// the last progress line shown.
    pub cli_run: Option<(String, String)>,
    /// Registered functions running in the background through the CLI (context-menu actions
    /// such as Rebuild, ADR 0018), oldest first, and how many were ever started.
    pub jobs: Vec<Job>,
    jobs_started: u64,
    /// The console under the render window, the bottom panel's pane, and the last notice the
    /// console recorded.
    pub console: pw_ui::console::Console,
    pub bottom: Bottom,
    logged_notice: Option<String>,
    /// The note in the Ready panel.
    ready_note: String,
    /// The edits ACF's length and modified time when the Ready button last looked.
    ready_seen: Option<(u64, std::time::SystemTime)>,
    pub last_error: Option<String>,
    /// Warnings groups the user dismissed, by key, with the fingerprint they had: a group stays
    /// hidden until its content changes (Nif Kit `notifications.ts`).
    pub dismissed_warnings: HashMap<String, u64>,
    /// Environment validation's report (ADR 0032), filled in from the background when it finishes.
    pub environment: std::sync::Arc<std::sync::Mutex<Option<pw_host::environment::Report>>>,
    /// Errors the status line reported, newest first, kept until dismissed (at most
    /// [`MAX_REPORTS`]), and the last one recorded.
    pub reports: std::cell::RefCell<Vec<(std::time::Instant, String)>>,
    pub last_reported: std::cell::RefCell<Option<String>>,
    /// The Settings, Plugins and Scripts pages' state (`settings.rs`).
    pub settings: crate::settings::SettingsUi,
}

/// Which view the render plugin core is talking to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewSlot {
    /// The render plugin drawing the open ACF.
    Graph,
    /// The text viewer showing the active code tab.
    Text,
}

/// Problems render plugins may report and the session keeps.
const MAX_VIEW_PROBLEMS: usize = 100;
/// Canvas updates applied per pull; a renderer sending more waits for the next frame.
const MAX_CANVAS_UPDATES: usize = 64;

/// The render plugin core's side of a render plugin's calls (ADR 0017 §3): reads answer from
/// the session; actions are buffered and applied after the plugin returns.
struct ViewCore<'a> {
    s: &'a Session,
    calls: ViewCalls,
}

#[derive(Default)]
struct ViewCalls {
    /// Ids to select, and whether additively (Ctrl+click); `""` clears the selection.
    select: Vec<(String, bool)>,
    open: Vec<PathBuf>,
    status: Option<String>,
    problems: Vec<Diagnostic>,
}

impl pw_render::RenderCore for ViewCore<'_> {
    fn select(&mut self, id: &str) {
        self.calls.select.push((id.to_owned(), false));
    }
    fn toggle_select(&mut self, id: &str) {
        self.calls.select.push((id.to_owned(), true));
    }
    fn open(&mut self, path: &Path) {
        self.calls.open.push(path.to_path_buf());
    }
    fn request_redraw(&mut self) {
        // The render thread draws every frame while the graph is shown.
    }
    fn set_status(&mut self, text: &str) {
        self.calls.status = Some(text.to_owned());
    }
    fn report(&mut self, problem: pw_render::Problem) {
        self.calls.problems.push(Diagnostic {
            rule: "plugin.report",
            subject: problem.subject,
            message: format!("{}: {}", problem.rule, problem.message),
        });
    }
    fn file_facts(&self, path: &Path) -> Option<pw_render::FileFacts> {
        self.s.file_facts(path)
    }
    fn session(&self) -> Result<Arc<pw_plugins::Loaded>, String> {
        Ok(Arc::clone(&self.s.loaded))
    }
    fn view_context(&self) -> pw_render::ViewContext {
        pw_render::ViewContext {
            profile: self.s.doc.as_ref().map(|d| d.profile.clone()),
        }
    }
    fn call(&self, name: &str, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        let s = self.s;
        let cwd = s.ws.primary().next().map(|r| r.path.clone());
        s.host.call(
            name,
            &args.as_object().cloned().unwrap_or_default(),
            &pw_host::Context {
                workspace: &s.ws,
                plugins: &s.loaded,
                plugin_dirs: &s.plugin_dirs,
                cwd: cwd.as_deref().unwrap_or(Path::new(".")),
                invocation: pw_host::Invocation::top()
                    .with_capabilities(&[pw_host::Capability::Navigation]),
            },
        )
    }
}

/// Problems that mean data in the ACF is not found in the Work Space: code a System names, a
/// type no loaded plugin defines, a block a link names, a function an Endpoint names.
const MISSING_RULES: &[&str] = &[
    "system.code-present",
    "block.type-registered",
    "block.link-target-exists",
    "endpoint.symbol-resolves",
];

/// Recent errors the Warnings dropdown keeps.
const MAX_REPORTS: usize = 50;

/// The Explorer's Work Space groups, in definition order (ADR 0007).
fn explorer_groups(ws: &Workspace) -> Vec<pw_ui::explorer::ExplorerGroup> {
    let top = work_space_top(ws).map(|_| pw_ui::explorer::ExplorerGroup {
        name: WORK_SPACE_GROUP.to_owned(),
        description: "The Work Space root (ADR 0028).".to_owned(),
    });
    let groups = ws.groups.iter().map(|g| pw_ui::explorer::ExplorerGroup {
        name: g.name.clone(),
        description: g.description.clone(),
    });
    top.into_iter().chain(groups).collect()
}

/// Groups open at start: those holding a primary root (the code being worked on); groups of
/// read-only material start closed.
fn open_groups(ws: &Workspace) -> impl Iterator<Item = PathBuf> + '_ {
    let top = work_space_top(ws).map(|_| pw_ui::explorer::group_key(WORK_SPACE_GROUP));
    let groups = ws
        .groups
        .iter()
        .filter(|g| ws.primary().any(|r| r.group == g.name))
        .map(|g| pw_ui::explorer::group_key(&g.name));
    top.into_iter().chain(groups)
}

/// The line an anchor names: a document's heading by its slug, else the first line naming a code
/// item. 1-based, as the editor reveals it.
fn anchor_line(text: &str, anchor: &str) -> Option<u32> {
    let slug = |h: &str| -> String {
        h.trim()
            .to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            .map(|c| if c == ' ' { '-' } else { c })
            .collect()
    };
    if let Ok(line) = anchor.parse() {
        return Some(line);
    }
    let at = |want: &dyn Fn(&str) -> bool| text.lines().position(want).map(|i| i as u32 + 1);
    at(&|l: &str| l.starts_with('#') && slug(l.trim_start_matches('#')) == anchor)
        .or_else(|| at(&|l: &str| l.contains(anchor)))
}

#[cfg(test)]
mod anchor_tests {
    use super::anchor_line;

    #[test]
    fn an_anchor_finds_a_heading_by_its_slug_or_an_item_by_name() {
        let doc = "# Top\n\n## The canvas (`pw_render::canvas`, phase C2)\nfn open() {}\n";
        assert_eq!(anchor_line(doc, "top"), Some(1));
        assert_eq!(
            anchor_line(doc, "the-canvas-pw_rendercanvas-phase-c2"),
            Some(3)
        );
        assert_eq!(anchor_line(doc, "open"), Some(4));
        assert_eq!(anchor_line(doc, "nothing"), None);
        assert_eq!(anchor_line(doc, "4"), Some(4), "a number is a line");
    }
}

/// The group the Work Space root's own files are listed under.
const WORK_SPACE_GROUP: &str = "Work Space";

/// The Work Space root, when it isn't itself in a primary root: its own files (ADR 0028) are then
/// in no root, so the panels list them on their own.
fn work_space_top(ws: &Workspace) -> Option<&pw_store::workspace::Root> {
    let top = ws.top.as_ref()?;
    ws.primary()
        .all(|r| !top.path.starts_with(&r.path))
        .then_some(top)
}

/// The Explorer's view of every Work Space root, each under its group, with the Work Space root
/// first: only its own files, since everything else below it is a repository listed already.
fn explorer_roots(ws: &Workspace) -> Vec<pw_ui::explorer::ExplorerRoot> {
    let top = work_space_top(ws).map(|t| {
        let own = |name: &str| ws.top_of(&t.path.join(name)).is_some();
        pw_ui::explorer::ExplorerRoot {
            path: t.path.clone(),
            label: t.name.clone(),
            group: WORK_SPACE_GROUP.to_owned(),
            reference: false,
            description: "The Work Space's own files: its definition, ACF, contracts and gate."
                .to_owned(),
            exclude: std::fs::read_dir(&t.path)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !own(n))
                .collect(),
        }
    });
    let roots = ws
        .roots
        .iter()
        .filter(|r| r.exists)
        .map(|r| pw_ui::explorer::ExplorerRoot {
            path: r.path.clone(),
            label: r.name.clone(),
            group: r.group.clone(),
            reference: r.role == Role::Reference,
            description: r.description.clone(),
            exclude: r
                .exclude
                .iter()
                .cloned()
                .chain(edits_in(ws, &r.path))
                .collect(),
        });
    top.into_iter().chain(roots).collect()
}

/// The person's own pending edits on the ACF at `path`, in order.
fn own_edits(ws: &Workspace, path: &Path) -> Vec<pw_store::influence::AcfChange> {
    use pw_store::influence as inf;
    let all = inf::proposals(ws).unwrap_or_default();
    let file = ws.acf_identity(path);
    let me = pw_host::influence::caller();
    (all.iter())
        .filter(|p| p.author == me && p.state().lifecycle == "pending")
        .filter(|p| p.current().kind == "acf" && p.current().anchor.file == file)
        .filter_map(|p| inf::AcfChange::from_value(&p.current().change).ok())
        .collect()
}

/// The edits ACF's path in `root`: storage, which the IDE never lists (ADR 0035).
fn edits_in(ws: &Workspace, root: &Path) -> Option<String> {
    let rel = ws.edits.as_deref()?.strip_prefix(root).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

/// Where the Concepts panel finds ACFs: the primary roots, and the Work Space root's own folder.
fn acf_roots(ws: &Workspace) -> Vec<PathBuf> {
    let top = work_space_top(ws).map(|t| t.path.join("architecture"));
    ws.primary().map(|r| r.path.clone()).chain(top).collect()
}

/// What's never scanned for ACF files, as absolute paths: primary roots' excluded folders and the
/// edits ACF.
fn hidden_paths(ws: &Workspace) -> Vec<PathBuf> {
    ws.primary()
        .flat_map(|r| r.exclude.iter().map(|e| r.path.join(e)))
        .chain(ws.edits.clone())
        .collect()
}

impl Session {
    /// A session on `ws`: the built-in plugin and every native plugin of the Work Space the user
    /// allowed (ADR 0017).
    pub fn new(ws: Workspace) -> Self {
        pw_index::pack::request(ws.language_pack.clone());
        let host = pw_host::Host::with_plugins(&ws.plugin_dirs());
        Session::with_host(ws, host)
    }

    /// A session on `ws` with `host` as its master registry (tests link the first-party plugins
    /// into one directly).
    pub fn with_host(ws: Workspace, host: pw_host::Host) -> Self {
        let roots: Vec<PathBuf> = ws.primary().map(|r| r.path.clone()).collect();
        let plugin_dirs = ws.plugin_dirs();
        let loaded = std::sync::Arc::new(host.load_plugins(&plugin_dirs));
        let (files, files_truncated) = pw_ui::files::discover(&acf_roots(&ws), &hidden_paths(&ws));
        let mut problems = ws.problems.clone();
        let last_error = (!problems.is_empty()).then(|| problems.remove(0));
        let explorer_open: HashSet<PathBuf> =
            roots.iter().cloned().chain(open_groups(&ws)).collect();
        let mut s = Session {
            explorer_roots: explorer_roots(&ws),
            ws,
            roots: roots.clone(),
            plugin_dirs,
            text_view: host.render_plugin("text@1"),
            graph_view: None,
            view_problems: Vec::new(),
            baseline_notes: Vec::new(),
            mount_cache: Default::default(),
            map_in_background: false,
            code_pending: false,
            map_request: None,
            script_request: None,
            shown: None,
            open_generation: 0,
            pushing: false,
            host: std::sync::Arc::new(host),
            loaded,
            files,
            files_truncated,
            query: String::new(),
            explorer_open,
            explorer_query: String::new(),
            explorer_selected: None,
            notice: None,
            doc_back: Vec::new(),
            doc: None,
            left: LeftPanel::Explorer,
            tab: MainTab::Workspace,
            details_tab: Tab::Details,
            link_toggled: HashSet::new(),
            work: BTreeMap::new(),
            link_filters: BTreeMap::new(),
            tree_query: String::new(),
            tree_tag: None,
            tree_full: false,
            region: [0.0, 0.0, 1.0, 1.0],
            region_at: [0.0, 0.0],
            surface: (1, 1),
            clock: std::time::Instant::now(),
            overlays_sent: None,
            selection_pushed: vec![],
            layers: vec![],
            layers_seen: vec![],
            iso_mode: pw_isolate::Mode::Together,
            active_session: None,
            draft_policies: BTreeMap::new(),
            activity: vec![],
            blast: vec![],
            blast_names: vec![],
            outgoing: vec![],
            incoming: None,
            stale: BTreeSet::new(),
            island_plan: None,
            island_view: None,
            membership: None,
            facts: Default::default(),
            island_code: vec![],
            code_tabs: vec![],
            active_code: None,
            close_pending: None,
            run: None,
            status_view: Default::default(),
            run_suites: pw_run::Suite::ALL.to_vec(),
            running: false,
            drawer: false,
            drawer_query: String::new(),
            run_log: vec![],
            cli_run: None,
            jobs: vec![],
            jobs_started: 0,
            console: Default::default(),
            bottom: Bottom::Info,
            logged_notice: None,
            ready_note: String::new(),
            ready_seen: None,
            last_error,
            dismissed_warnings: HashMap::new(),
            environment: Default::default(),
            reports: Default::default(),
            last_reported: Default::default(),
            settings: Default::default(),
        };
        let latest = s.runs_dir().and_then(|d| pw_run::latest(&d));
        s.set_run(latest);
        s
    }

    /// Where code `caller` (or a sub-System) owns uses `symbol`: exact resolved references with
    /// the language pack, else lines naming it. At most 30, and whether more were cut.
    fn call_sites(
        &self,
        acf: &Document,
        symbol: &str,
        caller: &str,
    ) -> (Vec<pw_isolate::code::Reference>, bool) {
        let (Some(m), Some(root)) = (self.membership.as_ref(), self.roots.first()) else {
            return (vec![], false);
        };
        let ids: std::collections::BTreeSet<String> =
            pw_isolate::island(acf, &self.loaded.registry, &[caller])
                .into_iter()
                .collect();
        match self.facts.borrow().as_ref() {
            // Exact: references resolved to this item, from the caller's functions.
            Some(f) => {
                let mut sites = pw_isolate::code::call_sites(m, f, &ids, symbol);
                let cut = sites.len() > 30;
                sites.truncate(30);
                (sites, cut)
            }
            None => {
                let short = symbol.rsplit("::").next().unwrap_or(symbol);
                pw_isolate::code::references(m, root, &ids, short, 30)
            }
        }
    }

    /// Block Details for an Endpoint: its definition, as the function row that opens it, and
    /// where that is.
    fn definition_html(&self, acf: &Document, id: &str) -> String {
        let Some(b) = acf.blocks().find(|b| {
            b.id == id
                && self
                    .loaded
                    .registry
                    .role_value(*b, pw_core::registry::FieldRole::Symbol)
                    .is_some()
        }) else {
            return String::new();
        };
        let Some(root) = self.roots.first() else {
            return String::new();
        };
        let root = pw_run::plain(root);
        let row = self.endpoint_row(b, String::new(), None);
        let at = row
            .definition
            .as_ref()
            .map(|(file, line)| {
                pw_ui::code_nav::location(&root, file, Some(*line), &format!("{file}:{line}"))
            })
            .unwrap_or_default();
        format!(
            r#"<div class="sec"><div class="sec-h">Definition</div><div class="def-row">{}{}</div></div>"#,
            pw_ui::code_nav::definition_row(&root, &row),
            if at.is_empty() {
                String::new()
            } else {
                format!(r#"<div class="def-at">{at}</div>"#)
            }
        )
    }

    /// The Calls tab (ADR 0013). For a Stitch: each direction between its two Systems with the
    /// Endpoints it uses. For an Endpoint: each Stitch direction that reaches it.
    fn calls_html(&self, acf: &Document, id: &str) -> Option<String> {
        let reg = &self.loaded.registry;
        let b = acf.blocks().find(|b| b.id == id)?;
        let name = |i: &str| {
            acf.blocks()
                .find(|b| b.id == i)
                .map_or(i, pw_ui::label)
                .to_owned()
        };
        // The code is still being mapped (F1): calls are not yet known, never "none".
        if self.code_pending
            && (reg.crossing(b.ty).is_some()
                || reg
                    .role_str(b, pw_core::registry::FieldRole::Symbol)
                    .is_some())
        {
            return Some(pw_ui::code_nav::calls_pending());
        }
        let dirs = pw_isolate::crossings(acf, reg);
        if reg.crossing(b.ty).is_some() {
            // A Stitch: per direction, each function as the shared row with its call sites.
            let root = pw_run::plain(self.roots.first()?);
            let directions: Vec<(String, Vec<pw_ui::code_nav::FunctionCalls>)> = dirs
                .iter()
                .filter(|(s, _, _, _)| s == id)
                .map(|(_, p, c, via)| {
                    let fns = via
                        .iter()
                        .filter_map(|e| acf.blocks().find(|x| x.id == e))
                        .map(|e| {
                            let planned = reg.planned(acf).contains(e.id);
                            let (sites, truncated) =
                                match reg.role_str(e, pw_core::registry::FieldRole::Symbol) {
                                    Some(sym) if !planned => self.call_sites(acf, sym, c),
                                    _ => (vec![], false),
                                };
                            pw_ui::code_nav::FunctionCalls {
                                row: self.endpoint_row(
                                    e,
                                    String::new(),
                                    Some(pw_isolate::item_key(id, c, e.id)),
                                ),
                                sites,
                                truncated,
                            }
                        })
                        .collect();
                    (format!("{} → {}", name(c), name(p)), fns)
                })
                .collect();
            return Some(pw_ui::code_nav::stitch_calls(&root, &directions));
        }
        if let Some(symbol) = reg.role_str(b, pw_core::registry::FieldRole::Symbol) {
            // An Endpoint: every place it is called (its Stitches are in Connections).
            let root = pw_run::plain(self.roots.first()?);
            let used: Vec<(&String, &String, &String)> = dirs
                .iter()
                .filter(|(_, _, _, via)| via.iter().any(|e| e == id))
                .map(|(s, p, c, _)| (s, p, c))
                .collect();
            let planned = reg.planned(acf).contains(b.id);
            let callers: Vec<(String, Vec<pw_isolate::code::Reference>, bool)> = used
                .iter()
                .filter(|_| !planned)
                .map(|(_, _, c)| {
                    let (refs, cut) = self.call_sites(acf, symbol, c);
                    (name(c), refs, cut)
                })
                .collect();
            return Some(pw_ui::code_nav::endpoint_calls(&root, &callers));
        }
        None
    }

    /// View Definition: open `path` (a code tab, or the render window for an ACF), jump to
    /// `line`, and reveal the file in the Explorer.
    pub fn open_location(&mut self, path: &Path, line: Option<u32>) -> Patch {
        let mut p = self.open_path(path);
        if let Some(line) = line.filter(|_| self.code_tabs.iter().any(|t| t.path == path)) {
            let mut msgs: Vec<serde_json::Value> = p
                .get("@editor")
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_default();
            msgs.push(json!({ "action": "reveal", "id": path, "line": line }));
            p.insert("@editor", serde_json::Value::Array(msgs).to_string());
        }
        // Reveal: the Explorer, its tree (not search results), every folder above the file.
        for root in &self.explorer_roots {
            if !path.starts_with(&root.path) {
                continue;
            }
            self.explorer_open
                .insert(pw_ui::explorer::group_key(&root.group));
            for a in path.ancestors().skip(1) {
                if !a.starts_with(&root.path) {
                    break;
                }
                self.explorer_open.insert(a.to_path_buf());
            }
        }
        self.explorer_selected = Some(path.to_path_buf());
        self.explorer_query.clear();
        self.left = LeftPanel::Explorer;
        p.insert("rail", self.rail_html());
        p.insert("left-head", self.left_head());
        p.insert("left", self.left_body());
        p.insert("@reveal", "1".into());
        p
    }

    /// Where runs are stored: `.patchwork/runs` in the first primary root.
    pub fn runs_dir(&self) -> Option<PathBuf> {
        self.roots
            .first()
            .map(|r| pw_run::plain(r).join(".patchwork/runs"))
    }

    /// Show a run: its roll-up becomes the render window's halos and the Errors tabs. Groups
    /// of the open ACF get their totals here too, so runs stored before a group existed show
    /// on it (ADR 0011).
    pub fn set_run(&mut self, mut run: Option<pw_run::Run>) {
        use canvas::Status;
        if let (Some(r), Some(d)) = (run.as_mut(), &self.doc) {
            r.rollup
                .retain(|x| !pw_isolate::is_group(&d.acf, &self.loaded.registry, &x.system));
            let groups = pw_run::stats::group_rollups(&d.acf, &self.loaded.registry, &r.stats);
            r.rollup.extend(groups);
        }
        self.status_view = run
            .iter()
            .flat_map(|r| &r.rollup)
            .filter_map(|r| {
                let s = match r.status() {
                    "error" => Status::Error(r.errors),
                    "warning" => Status::Warning(r.warnings),
                    "ok" => Status::Ok,
                    _ => return None,
                };
                Some((r.system.clone(), s))
            })
            .collect();
        self.run = run;
        self.refresh_stale();
    }

    /// Recompute which Systems' evidence in the shown run is stale (`evidence.stale-visible`).
    pub fn refresh_stale(&mut self) {
        self.stale = match (&self.run, &self.membership, self.roots.first()) {
            (Some(run), Some(m), Some(root)) => pw_run::stale(run, &pw_run::plain(root), &m.files),
            _ => BTreeSet::new(),
        };
    }

    /// Policy keys blocked for isolated testing — Stitch directions (`<stitch>@<caller>`) and
    /// single Endpoints in them (`…#<endpoint>`). Their edges are red; session runs compile a
    /// failing stand-in in their place and set aside the tests that reach it.
    pub fn blocked_keys(&self) -> HashSet<String> {
        let ext = |s: &str| {
            self.doc.as_ref().is_some_and(|d| {
                pw_isolate::session::external_direction(&d.acf, &self.loaded.registry, s)
            })
        };
        self.draft_policies
            .iter()
            .filter(|(s, p)| p.as_str() == "block" && !ext(s))
            .map(|(s, _)| s.clone())
            .collect()
    }

    /// Block Details for a selected Stitch: per direction (`A → B`), whether it is blocked for
    /// isolated testing, and the control that toggles it — the session's `block` policy on that
    /// direction.
    fn testing_html(&self, acf: &Document, id: &str) -> String {
        let reg = &self.loaded.registry;
        let Some(b) = acf.blocks().find(|b| b.id == id) else {
            return String::new();
        };
        // Only a Stitch offers it here: one Endpoint is blocked from its row inside a Stitch
        // (Connections), not from the Endpoint itself.
        if reg.crossing(b.ty).is_none() {
            return String::new();
        }
        let name = |i: &str| {
            acf.blocks()
                .find(|b| b.id == i)
                .map_or(i, pw_ui::label)
                .to_owned()
        };
        // (key, from, to) per direction of this Stitch.
        let rows: Vec<(String, String, String)> = pw_isolate::crossings(acf, reg)
            .into_iter()
            .filter(|(s, _, _, _)| s == id)
            .map(|(s, p, c, _)| (pw_isolate::direction_key(&s, &c), c, p))
            .collect();
        if rows.is_empty() {
            return String::new();
        }
        let mut body = String::new();
        for (key, from, to) in rows {
            let dir = format!("{} → {}", name(&from), name(&to));
            if pw_isolate::session::external_direction(acf, reg, &key) {
                body.push_str(&format!(
                    r#"<div class="test-row"><span class="test-dir">{}</span><span class="test-state">External: stays real</span></div>"#,
                    pw_ui::esc(&dir)
                ));
                continue;
            }
            let blocked = self.draft_policies.get(&key).is_some_and(|p| p == "block");
            body.push_str(&format!(
                r#"<div class="test-row{}"><span class="test-dir">{}</span><span class="test-state">{}</span><button class="btn{}" title="{} {}" {}>{}</button></div>"#,
                if blocked { " blocked" } else { "" },
                pw_ui::esc(&dir),
                if blocked { "Blocked" } else { "Live" },
                if blocked { "" } else { " danger" },
                if blocked { "Unblock" } else { "Block" },
                pw_ui::esc(&dir),
                cmd(
                    "iso_policy",
                    json!({ "stitch": key, "policy": if blocked { "pass" } else { "block" } })
                ),
                if blocked { "Unblock" } else { "Block" },
            ));
        }
        format!(
            r#"<div class="sec stitch-testing"><div class="sec-h">Isolated testing</div>{body}<div class="test-note">A blocked direction's real code is not built into the caller's isolated build: a stand-in fails at once, and tests that reach it are set aside.</div></div>"#
        )
    }

    /// Scene nodes that contain a stale System (their halos are greyed).
    /// Options for the next run: the selected Systems (all when none), the open ACF.
    pub fn run_options(&self) -> Option<pw_run::Options> {
        let root = self.roots.first()?;
        let acf = self
            .doc
            .as_ref()
            .map(|d| d.path.clone())
            .or_else(|| Workspace::discover(root).acf)
            .unwrap_or_else(|| root.join("architecture/workspace.acf"));
        let mut opts = pw_run::Options::new(root, &acf, self.plugin_dirs.clone());
        opts.suites = self.run_suites.clone();
        opts.systems = self.run_scope();
        Some(opts)
    }

    /// Selected Systems and groups of Systems (ADR 0011); empty = everything.
    pub fn run_scope(&self) -> Vec<String> {
        let Some(d) = &self.doc else { return vec![] };
        d.selection
            .iter()
            .filter(|id| pw_isolate::can_root(&d.acf, &self.loaded.registry, id))
            .cloned()
            .collect()
    }

    pub fn toggle_suite(&mut self, suite: pw_run::Suite) -> Patch {
        if let Some(i) = self.run_suites.iter().position(|s| *s == suite) {
            self.run_suites.remove(i);
        } else {
            self.run_suites.push(suite);
            self.run_suites
                .sort_by_key(|s| pw_run::Suite::ALL.iter().position(|a| a == s));
        }
        let mut p = Patch::new();
        p.insert("left", self.left_body());
        p
    }

    fn runs_html(&self) -> String {
        let root = self
            .roots
            .first()
            .map(|r| pw_run::plain(r))
            .unwrap_or_default();
        let scope = self.run_scope();
        let state = pw_ui::runs::PanelState {
            suites: &self.run_suites,
            running: self.running,
            log: &self.run_log,
            scope: &scope,
            repeat: 5,
            fuzz_seconds: 10.0,
            zap_minutes: 3,
        };
        let stale: Vec<String> = self.stale.iter().cloned().collect();
        let notice = self
            .doc
            .as_ref()
            .map(|d| pw_ui::runs::stale_notice(&d.acf, &stale))
            .unwrap_or_default();
        notice
            + &pw_ui::runs::panel(
                self.doc.as_ref().map(|d| &**d.acf),
                self.run.as_ref(),
                &state,
                &root,
            )
    }

    /// Follow runs started elsewhere (`patchwork run` from the CLI, an agent): while one writes
    /// progress, show it as work with its log in the Runs panel; when its `run.json` lands,
    /// adopt it like an in-app run (halos, Errors tabs, Runs panel). Polled with the ACF.
    pub fn poll_runs(&mut self) -> Option<Patch> {
        if self.running {
            return None;
        }
        let dir = self.runs_dir()?;
        let current = self.run.as_ref().map(|r| r.id.to_owned());
        // Run ids are sortable timestamps: a newer finished run than the one shown.
        if let Some(id) = pw_run::list(&dir)
            .into_iter()
            .next()
            .filter(|id| Some(id) > current.as_ref())
        {
            let run = pw_run::load(&dir, &id).ok()?;
            self.cli_run = None;
            self.work.remove("cli-run");
            self.notice = Some(format!(
                "Run {} finished: {} findings",
                run.id,
                run.findings.len()
            ));
            self.set_run(Some(run));
            return Some(self.patch_all());
        }
        match pw_run::in_progress(&dir) {
            Some((id, lines)) => {
                let key = (id.clone(), lines.last().cloned().unwrap_or_default());
                if self.cli_run.as_ref() == Some(&key) {
                    return None;
                }
                self.cli_run = Some(key);
                self.work
                    .insert("cli-run".into(), format!("Running suites (run {id})"));
                self.run_log = lines;
                let mut p = self.patch_run_progress();
                p.extend(self.patch_activity());
                Some(p)
            }
            // It stopped without finishing (or its log went stale).
            None if self.cli_run.take().is_some() => {
                self.work.remove("cli-run");
                Some(self.patch_activity())
            }
            None => None,
        }
    }

    /// Patch after run progress: the Runs panel (when shown) and the status bar.
    pub fn patch_run_progress(&self) -> Patch {
        let mut p = Patch::new();
        if self.left == LeftPanel::Runs {
            p.insert("left", self.left_body());
        }
        p.insert("status", self.status_html());
        p
    }

    /// The user's Allow or Deny on a plugin's native code (the Warnings dropdown's buttons, ADR
    /// 0017): recorded for its libraries as they are now. Like every plugin change it applies on
    /// restart, so nothing changes under a running plugin session (ADR 0032).
    pub fn admit_plugin(&mut self, plugin: &str, allow: bool) -> Patch {
        match pw_host::Host::decide(plugin, allow, &self.plugin_dirs) {
            Ok(_) => {
                self.notice = Some(format!(
                    "{} native code of `{plugin}`: restart to apply it",
                    if allow { "Allowed" } else { "Refused" }
                ));
                let mut p = Patch::new();
                p.insert("status", self.status_html());
                p
            }
            Err(e) => {
                self.last_error = Some(e);
                let mut p = Patch::new();
                p.insert("status", self.status_html());
                p
            }
        }
    }

    /// Validate the environment in the background (ADR 0032): nothing waits on it, and what it
    /// finds joins the Warnings.
    pub fn validate_environment(&self) {
        let (host, loaded, ws) = (
            std::sync::Arc::clone(&self.host),
            std::sync::Arc::clone(&self.loaded),
            self.ws.clone(),
        );
        let out = std::sync::Arc::clone(&self.environment);
        std::thread::spawn(move || {
            let report = pw_host::environment::validate(&host, &loaded, &ws);
            if let Ok(mut slot) = out.lock() {
                *slot = Some(report);
            }
        });
    }

    /// Rescan files and read the open ACF again (header refresh button). Plugins stay as they are:
    /// a plugin session starts only at boot (ADR 0032), so a plugin change applies on restart.
    pub fn refresh(&mut self) -> Patch {
        let (files, truncated) =
            pw_ui::files::discover(&acf_roots(&self.ws), &hidden_paths(&self.ws));
        self.files = files;
        self.files_truncated = truncated;
        if let Some(path) = self.doc.as_ref().map(|d| d.path.clone()) {
            let _ = self.open(&path);
        }
        self.patch_all()
    }

    /// The repository ACFs `acf`'s links reach by qualifier (ADR 0018): each named root's own
    /// ACFs as one file. Only those named are read (mounts are lazy); unreadable ones are left
    /// out, so the links into them are reported (`acf.mount-known`).
    /// The repository ACFs `acf` links into, from the session's cache: a mounted file is read
    /// again only when it changed (S4a), not on every check.
    fn mounts(&self, acf: &Document) -> BTreeMap<String, pw_core::acf::ConceptFile> {
        self.mount_cache
            .borrow_mut()
            .mounts_for(&self.ws, acf, &self.loaded.registry)
    }

    /// The open file with what's waiting to be applied (ADR 0035): a run's candidate, then the
    /// person's own pending edits in order. `None` when nothing is.
    fn unapplied(&self) -> Option<pw_core::acf::ConceptFile> {
        let d = self.doc.as_ref().filter(|d| !d.acf.read_only())?;
        let run = (self.settings.scripts.pending.iter())
            .find(|r| r.path == d.path && r.result.changed && r.refused.is_empty());
        let edits = own_edits(&self.ws, &d.path);
        if run.is_none() && edits.is_empty() {
            return None;
        }
        let base = run.map_or_else(|| d.acf.to_concept_file(), |r| r.result.candidate.clone());
        Some(edits.iter().fold(base, |acf, e| e.applied_to(&acf)))
    }

    /// Put [`Self::unapplied`] on show for renderers. Whether the picture changed.
    fn update_shown(&mut self) -> bool {
        let draft = self.unapplied();
        if draft == self.shown {
            return false;
        }
        match draft.as_ref().zip(self.doc.as_ref()) {
            Some((draft, d)) => match Document::of_edit(draft, &self.loaded.registry, &d.acf) {
                Ok(rows) => pw_host::preview::show(&d.path, Arc::new(rows)),
                Err(_) => pw_host::preview::clear(),
            },
            None => pw_host::preview::clear(),
        }
        self.shown = draft;
        true
    }

    /// [`Self::update_shown`], telling the graph when the picture changed.
    pub(crate) fn refresh_shown(&mut self) -> Patch {
        let path = self.doc.as_ref().map(|d| d.path.clone());
        match path.filter(|_| self.update_shown()) {
            Some(path) => {
                (self.push_view(ViewSlot::Graph, pw_render::Push::Changed { path: &path })).1
            }
            None => Patch::new(),
        }
    }

    /// The snapshot of `path` every library reads too: one copy, whoever asks.
    fn shared_document(&self, path: &Path) -> Result<Arc<Document>, String> {
        pw_host::acf::shared(path, &self.loaded.registry, self.loaded.session_id())
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The file node `id` opens when entered: its profile rule's `open` field (a `core.acf`
    /// reference's `path`), relative to the root that links to it (a repository's
    /// `architecture`), else to the open file's folder.
    fn open_target(&self, id: &str) -> Option<PathBuf> {
        let d = self.doc.as_ref()?;
        let b = d.acf.blocks().find(|b| b.id == id)?;
        let reg = &self.loaded.registry;
        let profile = &self
            .loaded
            .profiles
            .iter()
            .find(|p| p.id == d.profile)?
            .profile;
        let field = profile
            .nodes
            .iter()
            .find(|r| reg.matches_block(b.ty, b.template, &r.ty))?
            .open
            .as_deref()?;
        let rel = b.fields.get(field)?.as_str()?;
        let base = d
            .acf
            .blocks()
            .filter(|r| r.links.values().flatten().any(|t| t == id))
            .find_map(|r| self.ws.root(r.id))
            .map(|r| r.path.clone())
            .unwrap_or_else(|| d.path.parent().unwrap_or(Path::new(".")).to_path_buf());
        Some(base.join(rel))
    }

    pub fn open(&mut self, path: &Path) -> Result<Patch, String> {
        self.open_in(path, None, false)
    }

    /// Open an ACF in the render window with a profile of render plugin `view` when one admits
    /// it (`strict`: only then), else the best profile that does (later plugins first).
    pub fn open_in(
        &mut self,
        path: &Path,
        view: Option<&str>,
        strict: bool,
    ) -> Result<Patch, String> {
        // A Work Space definition shows as its view (ADR 0018 amendment 1), which the Work Space
        // writes as a plain ACF beside it: the ACF tools and renderers read only ACF files.
        let (source, path, unread) = if pw_store::workspace::is_definition(path) {
            let ws = Workspace::load(path)?;
            let (view, unread) = ws.write_view()?;
            (Some(path.to_path_buf()), view, unread)
        } else {
            (None, path.to_path_buf(), vec![])
        };
        let path = path.as_path();
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let acf = self.shared_document(path)?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let mut problems = acf.validate_mounted(&self.loaded.registry, &self.mounts(&acf));
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        problems.extend(unread.into_iter().map(|message| Diagnostic {
            rule: "workspace.definition",
            subject: name.clone(),
            message,
        }));
        self.open_generation += 1;
        self.baseline_notes.clear();
        let has_code = acf.blocks().any(|b| {
            self.loaded
                .registry
                .role_value(b, pw_core::registry::FieldRole::Code)
                .is_some()
        });
        // F1: draw first; the code is mapped in the background and adopted when ready.
        if self.map_in_background && has_code {
            self.membership = None;
            self.code_pending = true;
            self.map_request = Some(MapRequest {
                path: path.to_path_buf(),
                acf: acf.clone(),
                generation: self.open_generation,
            });
            self.work.insert("code".into(), "Mapping code".into());
        } else {
            self.code_pending = false;
            self.membership = self.code_membership(&acf);
        }
        if let Some(m) = &self.membership {
            problems.extend(pw_isolate::code::diagnostics(m));
            let r = pw_isolate::code::baseline_report(m, path);
            problems.extend(r.diagnostics.iter().cloned());
            self.baseline_notes = pw_isolate::code::baseline_notes(&r, &name);
        }
        let (admissions, best) = self.loaded.admissions(&acf);
        let of_view = view.and_then(|v| {
            admissions
                .iter()
                .find(|a| a.admits == "full" && a.plugin == v)
                .map(|a| a.profile.clone())
        });
        if strict && of_view.is_none() {
            return Err(format!(
                "{} has no render profile that admits {}",
                view.unwrap_or_default(),
                path.display()
            ));
        }
        let Some(profile) = of_view.or(best) else {
            // No render plugin draws it: it is shown as what it is, plain text.
            let p = self.open_code(path);
            self.notice = Some(format!(
                "No loaded render profile admits {}: shown as plain text. Add the plugin that renders it to the Work Space.",
                path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
            ));
            let mut p = p;
            p.insert("status", self.status_html());
            return Ok(p);
        };
        let stamp = Stamp {
            seen: file_meta(path),
            pending: None,
            hash: text_hash(&text),
        };
        let doc = Doc {
            source_seen: source.as_deref().and_then(file_meta),
            source,
            stamp,
            path: path.to_path_buf(),
            acf,
            problems,
            profile,
            focus: None,
            selected: None,
            selection: vec![],
            expanded: HashSet::new(),
            exploded: vec![],
            canvas: Canvas::default(),
            back: Vec::new(),
        };
        self.doc = Some(doc);
        self.tree_tag = None;
        self.active_code = None;
        let run = self.run.take();
        self.set_run(run);
        self.graph_view = self
            .profile()
            .and_then(|p| self.host.render_plugin(&p.profile.plugin));
        self.overlays_sent = None;
        self.replan();
        self.last_error = None;
        self.notice = None;
        self.update_shown();
        let mut p = self
            .push_view(ViewSlot::Graph, pw_render::Push::Open { path })
            .1;
        // Expand the roots so the tree is not a single collapsed line.
        let roots = self.panel_keys(pw_render::panel::PanelRequest::Roots);
        if let Some(d) = self.doc.as_mut() {
            d.expanded.extend(roots);
        }
        p.extend(self.patch_all());
        Ok(p)
    }

    /// Map the ACF's Systems onto the primary roots' files (the same check as `patchwork check`).
    fn code_membership(&self, acf: &Document) -> Option<pw_isolate::code::Membership> {
        self.code_membership_with(acf, false)
    }

    /// `reuse_facts`: map with the Rust pack's facts from the last read instead of re-reading
    /// the code (an ACF edit does not change the code).
    fn code_membership_with(
        &self,
        acf: &Document,
        reuse_facts: bool,
    ) -> Option<pw_isolate::code::Membership> {
        let cached = if reuse_facts {
            self.facts.borrow_mut().take()
        } else {
            None
        };
        let path = self.doc.as_ref().map(|d| d.path.clone());
        let (m, fresh) = map_code(
            &self.ws,
            &self.loaded.registry,
            acf,
            path.as_deref(),
            cached.as_ref(),
        )?;
        self.facts.replace(fresh.or(cached));
        Some(m)
    }

    fn profile(&self) -> Option<&pw_plugins::RegisteredProfile> {
        let d = self.doc.as_ref()?;
        self.loaded.profiles.iter().find(|p| p.id == d.profile)
    }

    /// Send the graph's renderer the current place (level and expanded nodes); it projects, lays
    /// out and draws, and says what it shows.
    pub fn reproject(&mut self) {
        let Some(d) = self.doc.as_ref() else { return };
        let (focus, expanded) = (d.focus.clone(), d.exploded.clone());
        self.push_view(
            ViewSlot::Graph,
            pw_render::Push::Place {
                focus: focus.as_deref(),
                expanded: &expanded,
            },
        );
    }

    /// Drain what the graph's renderer sent into the canvas (bounded), mirroring what it says it
    /// shows; a refused update is reported in Warnings. `tick`: a frame went by while it is live.
    pub fn pull_canvas(&mut self, tick: Option<f32>) {
        let Some(view) = self.graph_view.as_mut() else {
            return;
        };
        let Some(d) = self.doc.as_mut() else { return };
        let mut tick = tick;
        let mut refused = Vec::new();
        for _ in 0..MAX_CANVAS_UPDATES {
            let u = match view.canvas(tick.take()) {
                Ok(Some(u)) => u,
                Ok(None) => break,
                Err(e) => {
                    refused.push(("canvas.update", e));
                    break;
                }
            };
            self.drawer = u.drawer.unwrap_or(self.drawer);
            if let Err(e) = d.canvas.apply(u) {
                refused.push(("canvas.bounded", e));
            }
        }
        if let Some(info) = &d.canvas.info {
            d.focus.clone_from(&info.focus);
            d.exploded.clone_from(&info.expanded);
        }
        let subject = view.id().to_owned();
        for (rule, message) in refused {
            self.view_problem(rule, &subject, message);
        }
    }

    /// Re-read the open file's overlay layers when their folder changed (the renderer gets them
    /// with the next overlays). What cannot be read is reported in Warnings.
    pub fn refresh_layers(&mut self) {
        let Some(path) = self.doc.as_ref().map(|d| d.path.clone()) else {
            self.layers.clear();
            self.layers_seen.clear();
            return;
        };
        let dir = path
            .parent()
            .unwrap_or(Path::new("."))
            .join(canvas::LAYER_DIR);
        let mut seen: Vec<(PathBuf, Option<FileMeta>)> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .take(canvas::MAX_LAYERS + 1)
            .map(|p| {
                let m = file_meta(&p);
                (p, m)
            })
            .collect();
        seen.sort();
        if seen == self.layers_seen {
            return;
        }
        self.layers_seen = seen;
        let (layers, problems) = canvas::read_layers(&path);
        self.layers = layers;
        for message in problems {
            self.view_problem("canvas.layer", "overlays", message);
        }
    }

    /// The text viewer API (phase C4): spans from the highlighter a plugin registered for
    /// `path`'s type, as `[from, to, kind]` in the editor's UTF-16 offsets. Read-only and in
    /// process; `None` when no plugin highlights the file or the call fails (plain text).
    fn highlight(&self, path: &Path, text: &str) -> Option<serde_json::Value> {
        let name = self.host.highlighter_for(path)?;
        let mut args = pw_host::Args::new();
        args.insert("text".into(), json!(text));
        let cwd = path.parent().unwrap_or(Path::new("."));
        let out = self
            .host
            .call(
                &name,
                &args,
                &pw_host::Context {
                    workspace: &self.ws,
                    plugins: &self.loaded,
                    plugin_dirs: &self.plugin_dirs,
                    cwd,
                    invocation: pw_host::Invocation::top(),
                },
            )
            .ok()?;
        // Byte offsets → UTF-16 code units (CodeMirror's positions).
        let mut utf16 = vec![0u32; text.len() + 1];
        let mut at = 0u32;
        for (i, c) in text.char_indices() {
            utf16[i..i + c.len_utf8()].fill(at);
            at += c.len_utf16() as u32;
        }
        utf16[text.len()] = at;
        let spans: Vec<serde_json::Value> = out["spans"]
            .as_array()?
            .iter()
            .filter_map(|s| {
                let (f, t, k) = (
                    s[0].as_u64()? as usize,
                    s[1].as_u64()? as usize,
                    s[2].as_str()?,
                );
                (f <= t && t <= text.len()).then(|| json!([utf16[f], utf16[t], k]))
            })
            .collect();
        Some(json!(spans))
    }

    /// A problem a renderer caused: it appears in the Warnings dropdown under the view.
    fn view_problem(&mut self, rule: &'static str, subject: &str, message: String) {
        self.view_problems.push(Diagnostic {
            rule,
            subject: subject.to_owned(),
            message,
        });
        let extra = self.view_problems.len().saturating_sub(MAX_VIEW_PROBLEMS);
        self.view_problems.drain(..extra);
    }

    /// A rail panel from the graph's renderer (phase C3): the tree's rows, Block Details' own
    /// sections, occurrence keys.
    fn panel(&self, req: &pw_render::panel::PanelRequest) -> Option<pw_render::panel::Panel> {
        let core = ViewCore {
            s: self,
            calls: ViewCalls::default(),
        };
        self.graph_view.as_ref()?.panel(req, &core)
    }

    /// Occurrence keys the renderer says to expand (to reveal `id`, or a file's roots).
    fn panel_keys(&self, req: pw_render::panel::PanelRequest) -> Vec<String> {
        match self.panel(&req) {
            Some(pw_render::panel::Panel::Keys { keys }) => keys,
            _ => vec![],
        }
    }

    /// Block Details' own sections for `id`, from the renderer, with the groups' filters.
    fn details_panel(&self, id: &str) -> Option<pw_render::panel::DetailsPanel> {
        match self.panel(&pw_render::panel::PanelRequest::Details {
            id: id.to_owned(),
            filters: self.link_filters.clone(),
        }) {
            Some(pw_render::panel::Panel::Details(d)) => Some(*d),
            _ => None,
        }
    }

    /// Whether the graph's renderer draws `id` here (`Some(container)`), and what it says
    /// about it.
    fn shown(&self, id: &str) -> Option<&canvas::ViewNode> {
        self.doc
            .as_ref()?
            .canvas
            .info
            .as_ref()?
            .nodes
            .iter()
            .find(|n| n.id == id)
    }

    /// The overlays for the graph's renderer: the IDE's data about blocks (run status, stale
    /// evidence, blocked crossings, missing data, the island, live activity), in canvas time.
    /// The renderer lifts them onto what it draws.
    pub fn overlays(&self, now: std::time::Instant) -> canvas::Overlays {
        let at = |t: std::time::Instant| t.saturating_duration_since(self.clock).as_secs_f32();
        let mut o = canvas::Overlays {
            now: at(now),
            status: self.status_view.clone(),
            stale: self.stale.iter().cloned().collect(),
            blocked: self.blocked_keys().into_iter().collect(),
            island: self.island_view.clone(),
            layers: self.layers.clone(),
            ..Default::default()
        };
        o.blocked.sort();
        if let Some(d) = &self.doc {
            for p in d
                .problems
                .iter()
                .filter(|p| MISSING_RULES.contains(&p.rule))
            {
                let note = match p.rule {
                    "system.code-present" => "code missing",
                    "block.type-registered" => "type unknown",
                    "block.link-target-exists" => "link target missing",
                    _ => "symbol missing",
                };
                o.missing
                    .entry(p.subject.clone())
                    .or_default()
                    .push(note.to_owned());
            }
        }
        // The blast radius ripples outward: a System at call distance d lights after d steps; a
        // Stitch carries the wave during the step before its caller lights. Newest first.
        const HEAT_SECONDS: f32 = 120.0;
        const RIPPLE_STEP: f32 = 0.6;
        for (when, systems, stitches) in self.blast.iter().rev() {
            if now.saturating_duration_since(*when).as_secs_f32() > HEAT_SECONDS {
                break;
            }
            let t = at(*when);
            for (s, d) in systems {
                let delay = *d as f32 * RIPPLE_STEP;
                let e = o.activity.reach.entry(s.clone()).or_insert((t, delay));
                if e.0 == t {
                    e.1 = e.1.min(delay);
                }
            }
            for (s, d) in stitches {
                let delay = d.saturating_sub(1) as f32 * RIPPLE_STEP;
                o.activity
                    .reach_crossed
                    .entry(s.clone())
                    .or_insert((t, delay));
            }
        }
        for e in self.activity.iter().rev() {
            if now.saturating_duration_since(e.at).as_secs_f32() > HEAT_SECONDS {
                break;
            }
            let touch = &e.touch;
            if touch.block.is_empty() {
                continue;
            }
            let pulse = if touch.kind == "boundary" {
                canvas::Pulse::Boundary
            } else {
                canvas::Pulse::Change
            };
            let map = if touch.kind == "stitch" || touch.kind == "boundary" {
                &mut o.activity.crossed
            } else {
                &mut o.activity.changed
            };
            map.entry(touch.block.clone()).or_insert((at(e.at), pulse));
        }
        o
    }

    /// Push the overlays to the graph's renderer when they changed (the render thread asks
    /// every frame; building them is cheap, pushing only on change).
    pub fn push_overlays(&mut self) {
        if self.doc.is_none() || self.graph_view.is_none() {
            return;
        }
        let mut o = self.overlays(std::time::Instant::now());
        // The clock moves every frame; what matters is whether the data changed.
        let now = o.now;
        if let Some(sent) = &self.overlays_sent {
            o.now = sent.now;
            if *sent == o {
                return;
            }
        }
        o.now = now;
        self.push_view(ViewSlot::Graph, pw_render::Push::Overlays(&o));
        self.overlays_sent = Some(o);
    }

    /// Hot reload (`docs/contracts/ui-workspace.md`): when the open ACF changed on disk and has
    /// settled, adopt it in place. Text that does not parse keeps the last valid version and says
    /// so. Returns the patch to apply, or `None` when nothing changed.
    pub fn poll_acf(&mut self) -> Option<Patch> {
        self.refresh_layers();
        let d = self.doc.as_mut()?;
        // A Work Space view follows its definition: rewritten when it changes, then reloaded
        // like any ACF that changed on disk.
        if let Some(src) = d.source.clone() {
            let seen = file_meta(&src);
            if seen != d.source_seen {
                d.source_seen = seen;
                if let Err(e) = Workspace::load(&src).and_then(|ws| ws.write_view()) {
                    self.last_error = Some(e);
                }
            }
        }
        let d = self.doc.as_mut()?;
        let meta = file_meta(&d.path)?;
        if d.stamp.seen == Some(meta) {
            d.stamp.pending = None;
            return None;
        }
        if d.stamp.pending != Some(meta) {
            d.stamp.pending = Some(meta);
            return None;
        }
        d.stamp.pending = None;
        d.stamp.seen = Some(meta);
        let bytes = std::fs::read(&d.path).ok()?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let hash = text_hash(&text);
        if hash == d.stamp.hash {
            return None;
        }
        d.stamp.hash = hash;
        let name = d
            .path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let path = d.path.clone();
        match self.shared_document(&path) {
            Ok(acf) => {
                self.adopt(acf);
                self.last_error = None;
                self.notice = Some(format!("Reloaded {name}"));
            }
            Err(e) => {
                self.last_error = Some(format!(
                    "{name} does not parse ({e}); showing the last valid version"
                ));
            }
        }
        self.update_shown();
        let mut p = self
            .push_view(ViewSlot::Graph, pw_render::Push::Changed { path: &path })
            .1;
        p.extend(self.patch_all());
        Some(p)
    }

    /// Replace the open ACF in place: problems and code mapping are recomputed; selection, focus
    /// and expansion keep every block that still exists; nodes that stay on screen keep their
    /// place and the layout settles from there.
    fn adopt(&mut self, acf: Arc<Document>) {
        let membership = self.code_membership_with(&acf, true);
        let mut problems = acf.validate_mounted(&self.loaded.registry, &self.mounts(&acf));
        let mut notes = Vec::new();
        if let Some(m) = &membership {
            problems.extend(pw_isolate::code::diagnostics(m));
            if let Some(d) = &self.doc {
                let r = pw_isolate::code::baseline_report(m, &d.path);
                problems.extend(r.diagnostics.iter().cloned());
                notes = pw_isolate::code::baseline_notes(&r, &file_name(&d.path));
            }
        }
        self.baseline_notes = notes;
        // What the renderer holds beyond the file's blocks stays until it says otherwise.
        let drawn: BTreeSet<String> = self
            .doc
            .iter()
            .flat_map(|d| d.selection.iter().chain(&d.focus))
            .filter(|id| self.selectable(id))
            .cloned()
            .collect();
        let Some(d) = self.doc.as_mut() else { return };
        let exists = |id: &str| acf.blocks().any(|b| b.id == id) || drawn.contains(id);
        d.selection.retain(|id| exists(id));
        d.selected = d.selected.take().filter(|id| exists(id));
        d.focus = d.focus.take().filter(|id| exists(id));
        d.expanded.retain(|id| exists(id));
        d.problems = problems;
        d.acf = acf;
        self.membership = membership;
        if self.active_session.as_deref().is_some_and(|s| {
            !self
                .doc
                .as_ref()
                .is_some_and(|d| d.acf.blocks().any(|b| b.id == s))
        }) {
            self.active_session = None;
        }
        let run = self.run.take();
        self.set_run(run);
        self.replan();
    }

    /// Adopt what the watcher computed after code changed: the new facts and code mapping
    /// (problems follow), and the touches as activity. Returns the patch to apply.
    /// Adopt a background mapping of the open ACF (F1), if it is still the document that asked.
    pub fn adopt_mapping(
        &mut self,
        generation: u64,
        mapped: Option<(pw_isolate::code::Membership, Option<pw_index::Facts>)>,
    ) -> Option<Patch> {
        if generation != self.open_generation {
            return None;
        }
        self.code_pending = false;
        let mut p = match mapped {
            Some((m, Some(facts))) => self.adopt_code(facts, Some(m), vec![], Default::default()),
            Some((m, None)) => {
                let facts = self.facts.borrow_mut().take().unwrap_or_default();
                self.adopt_code(facts, Some(m), vec![], Default::default())
            }
            None => self.patch_all(),
        };
        p.extend(self.end_work("code"));
        Some(p)
    }

    pub fn adopt_code(
        &mut self,
        facts: pw_index::Facts,
        membership: Option<pw_isolate::code::Membership>,
        touches: Vec<pw_isolate::code::Touch>,
        blast: (BTreeMap<String, u32>, BTreeMap<String, u32>),
    ) -> Patch {
        self.facts.replace(Some(facts));
        if !blast.0.is_empty() || !blast.1.is_empty() {
            let names: Vec<String> = blast
                .0
                .keys()
                .map(|id| {
                    self.doc
                        .as_ref()
                        .and_then(|d| d.acf.blocks().find(|b| b.id == id))
                        .map_or(id.clone(), |b| pw_ui::label(b).to_owned())
                })
                .collect();
            self.blast
                .push((std::time::Instant::now(), blast.0.clone(), blast.1));
            let extra = self.blast.len().saturating_sub(64);
            self.blast.drain(..extra);
            self.blast_names = names;
        }
        let mounts = self
            .doc
            .as_ref()
            .map(|d| self.mounts(&d.acf))
            .unwrap_or_default();
        if let (Some(m), Some(d)) = (&membership, self.doc.as_mut()) {
            let mut problems = d.acf.validate_mounted(&self.loaded.registry, &mounts);
            problems.extend(pw_isolate::code::diagnostics(m));
            let r = pw_isolate::code::baseline_report(m, &d.path);
            problems.extend(r.diagnostics.iter().cloned());
            self.baseline_notes = pw_isolate::code::baseline_notes(&r, &file_name(&d.path));
            d.problems = problems;
        }
        if membership.is_some() {
            self.membership = membership;
        }
        self.refresh_stale();
        self.replan();
        self.record_activity(touches);
        let mut p = self.patch_selection();
        p.insert("status", self.status_html());
        p
    }

    /// Record touches as activity and say what changed in the status bar.
    pub fn record_activity(&mut self, touches: Vec<pw_isolate::code::Touch>) {
        if touches.is_empty() {
            return;
        }
        let now = std::time::Instant::now();
        let systems: std::collections::BTreeSet<String> = touches
            .iter()
            .filter(|t| matches!(t.kind.as_str(), "item" | "call" | "text"))
            .map(|t| t.block.clone())
            .collect();
        let stitches = touches
            .iter()
            .filter(|t| t.kind == "stitch" || t.kind == "boundary")
            .map(|t| &t.block)
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        let unowned = touches.iter().filter(|t| t.kind == "unowned").count();
        let names: Vec<String> = systems
            .iter()
            .map(|id| {
                self.doc
                    .as_ref()
                    .and_then(|d| d.acf.blocks().find(|b| b.id == id))
                    .map_or(id.clone(), |b| pw_ui::label(b).to_owned())
            })
            .collect();
        let mut msg = format!("Changed: {}", names.join(", "));
        if !self.blast_names.is_empty() {
            msg.push_str(&format!(" · could affect {}", self.blast_names.join(", ")));
            self.blast_names.clear();
        }
        if stitches > 0 {
            msg.push_str(&format!(
                " · {stitches} Stitch{}",
                if stitches == 1 { "" } else { "es" }
            ));
        }
        if unowned > 0 {
            msg.push_str(&format!(" · {unowned} change(s) no System owns"));
        }
        self.notice = Some(msg);
        self.activity.extend(
            touches
                .into_iter()
                .map(|touch| ActivityEvent { at: now, touch }),
        );
        let extra = self.activity.len().saturating_sub(ACTIVITY_MAX);
        self.activity.drain(..extra);
    }

    // ---- actions -------------------------------------------------------------------------

    #[cfg(test)]
    pub fn select(&mut self, id: &str) -> Patch {
        self.select_with(id, false)
    }

    /// Select `id`; with `additive` (Ctrl-click) toggle it in the multi-selection instead of
    /// replacing it (Nif Kit selection). The island is re-planned from the new selection.
    pub fn select_with(&mut self, id: &str, additive: bool) -> Patch {
        let p = self.select_blocks(id, additive);
        self.selection_changed();
        p
    }

    /// `core:selection.changed`, for what listens to it.
    fn selection_changed(&mut self) {
        let Some(d) = self.doc.as_ref() else { return };
        let types: BTreeSet<&str> = d
            .acf
            .blocks()
            .filter(|b| d.selection.iter().any(|s| s == b.id))
            .map(|b| b.ty)
            .collect();
        let args = serde_json::json!({
            "file": d.path, "blocks": d.selection, "types": types,
        });
        if let Some(args) = args.as_object().cloned() {
            self.dispatch_event("core:selection.changed", args);
        }
    }

    /// Whether `id` can be selected: a block of the file, or what its renderer has details for
    /// (code items are facts, not blocks).
    fn selectable(&self, id: &str) -> bool {
        let block = |d: &Doc| d.acf.blocks().any(|b| b.id == id);
        self.doc.as_ref().is_some_and(block) || self.details_panel(id).is_some()
    }

    fn select_blocks(&mut self, id: &str, additive: bool) -> Patch {
        // A jump, unless it selects exactly what is selected already.
        let same = self
            .doc
            .as_ref()
            .is_some_and(|d| d.selection.len() == 1 && d.selection[0] == id);
        if !additive && !same {
            self.remember();
        }
        if let Some(d) = self.doc.as_mut() {
            if additive && d.selection.iter().any(|s| s == id) {
                d.selection.retain(|s| s != id);
                d.selected = d.selection.last().cloned();
                self.replan();
                let p = self.patch_selection();
                return self.push_selection(p);
            }
        }
        if !self.selectable(id) {
            return Patch::new();
        }
        let reg = &self.loaded.registry;
        let Some(d) = self.doc.as_mut() else {
            return Patch::new();
        };
        d.selected = Some(id.to_owned());
        // A Stitch or an Endpoint opens on its Calls (its functions in code).
        if d.acf.blocks().any(|b| {
            b.id == id
                && (reg
                    .role_value(b, pw_core::registry::FieldRole::Symbol)
                    .is_some()
                    || reg.crossing(b.ty).is_some())
        }) {
            self.details_tab = Tab::Calls;
        }
        if additive {
            d.selection.push(id.to_owned());
        } else {
            d.selection = vec![id.to_owned()];
        }
        // The tree opens down to it.
        let keys = self.panel_keys(pw_render::panel::PanelRequest::Reveal { id: id.to_owned() });
        if let Some(d) = self.doc.as_mut() {
            d.expanded.extend(keys);
        }
        // The graph goes to the level where this block is a node, if it is one not drawn here.
        self.push_view(
            ViewSlot::Graph,
            pw_render::Push::Command {
                name: "reveal",
                id: Some(id),
            },
        );
        self.replan();
        let p = self.patch_selection();
        self.push_selection(p)
    }

    /// Re-plan the isolation island(s) for the current selection.
    pub fn replan(&mut self) {
        let plan = self
            .doc
            .as_ref()
            .map(|d| pw_isolate::plan(&d.acf, &self.loaded.registry, &d.selection, self.iso_mode));
        self.island_plan = plan.filter(|p| !p.islands.is_empty());
        self.island_code = match (&self.island_plan, &self.membership) {
            (Some(p), Some(m)) => p
                .islands
                .iter()
                .map(|i| pw_isolate::code::island_code(m, &i.members))
                .collect(),
            _ => vec![],
        };
        self.island_view = self.island_plan.as_ref().map(|p| {
            let mut v = canvas::Island::default();
            for i in &p.islands {
                v.members.extend(i.members.iter().cloned());
                v.inbound.extend(i.inbound.iter().map(|c| c.key()));
                v.outbound.extend(i.outbound.iter().map(|c| c.key()));
            }
            for set in [&mut v.members, &mut v.inbound, &mut v.outbound] {
                set.sort();
                set.dedup();
            }
            v
        });
    }

    /// Draft `stitch`'s policy for the session (saved with "Save session").
    pub fn set_policy(&mut self, stitch: &str, policy: &str) -> Result<Patch, String> {
        if !pw_isolate::session::POLICIES.contains(&policy) {
            return Err(format!("unknown policy `{policy}`"));
        }
        if policy != "pass"
            && self.doc.as_ref().is_some_and(|d| {
                pw_isolate::session::external_direction(&d.acf, &self.loaded.registry, stitch)
            })
        {
            return Err(pw_isolate::session::EXTERNAL_STAYS_REAL.replace("{key}", stitch));
        }
        self.draft_policies
            .insert(stitch.to_owned(), policy.to_owned());
        Ok(self.patch_selection())
    }

    /// Load a session: its Systems become the selection, its mode, suites and policies the
    /// panel's. `None` detaches (the next save makes a new session).
    pub fn load_session(&mut self, id: Option<&str>) -> Patch {
        let Some(id) = id else {
            self.active_session = None;
            self.draft_policies.clear();
            return self.patch_selection();
        };
        let Some(s) = self
            .doc
            .as_ref()
            .and_then(|d| pw_isolate::session::session(&d.acf, id))
        else {
            self.last_error = Some(format!("no session `{id}`"));
            return self.patch_selection();
        };
        self.draft_policies = s
            .policies
            .iter()
            .map(|p| (p.key(), p.policy.clone()))
            .collect();
        self.iso_mode = s.mode;
        let suites: Vec<pw_run::Suite> = s
            .suites
            .iter()
            .filter_map(|x| pw_run::Suite::parse(x))
            .collect();
        self.run_suites = if suites.is_empty() {
            vec![pw_run::Suite::Tests, pw_run::Suite::Proofs]
        } else {
            suites
        };
        if let Some(d) = self.doc.as_mut() {
            d.selection = s.selects.clone();
            d.selected = s.selects.last().cloned();
        }
        self.active_session = Some(s.id);
        self.reproject();
        self.replan();
        self.patch_selection()
    }

    /// A free session id for the selection: `session.<last id segment>[-<n>]`.
    fn new_session_id(&self, acf: &Document, selects: &[String]) -> String {
        let base = format!(
            "session.{}",
            selects
                .iter()
                .map(|s| s.rsplit('.').next().unwrap_or(s))
                .collect::<Vec<_>>()
                .join("-")
        );
        (1..)
            .map(|n| {
                if n == 1 {
                    base.clone()
                } else {
                    format!("{base}-{n}")
                }
            })
            .find(|id| !acf.blocks().any(|b| b.id == id))
            .unwrap_or(base)
    }

    /// Write the selection, mode, suites and drafted policies as a session into the open ACF
    /// (through the file's session, line-preserving, logged as the user's change), then reload
    /// the ACF. Returns the session id.
    pub fn save_session(&mut self) -> Result<String, String> {
        use pw_isolate::session::{policy_blocks, session_block};
        let selects = self.run_scope();
        let d = self.doc.as_ref().ok_or("no ACF is open")?;
        if d.source.is_some() {
            return Err("the Work Space view is read-only: edit patchwork.workspace.json, or the Stitches ACF it names".into());
        }
        if selects.is_empty() {
            return Err("select one or more Systems to save a session".into());
        }
        let reg = &self.loaded.registry;
        let id = self
            .active_session
            .clone()
            .unwrap_or_else(|| self.new_session_id(&d.acf, &selects));
        let names: Vec<&str> = selects
            .iter()
            .filter_map(|s| d.acf.blocks().find(|b| b.id == s))
            .map(pw_ui::label)
            .collect();
        let name = pw_isolate::session::session(&d.acf, &id)
            .map(|s| s.name)
            .unwrap_or_else(|| names.join(" + "));
        let suites: Vec<String> = self
            .run_suites
            .iter()
            .map(|s| s.name().to_owned())
            .collect();
        let path = d.path.clone();
        // Through the process's session for the file (H1b), logged as the user's change (L1):
        // the session block, then each drafted policy, admitted and saved as one change.
        let packs = self.loaded.pack_identities();
        let ws = &self.ws;
        let mode = self.iso_mode;
        let drafts = &self.draft_policies;
        let (acf, unlogged) = pw_host::acf::sessions().edit(
            &path,
            reg,
            pw_store::changes::Actor::User,
            Some(&format!("save isolation session {id}")),
            |m| {
                let check = |acf: &Document| {
                    acf.validate_mounted(reg, &pw_store::mount::mounts_for(ws, acf, reg))
                };
                let refused = |d: Vec<pw_core::registry::Diagnostic>| {
                    format!(
                        "the session would make the ACF invalid: {}",
                        d.first().map(|p| p.message.as_str()).unwrap_or_default()
                    )
                };
                let block = session_block(&m.acf, reg, &id, Some(&name), &selects, mode, &suites)?;
                let roots = if m.acf.roots().contains(&id.as_str()) {
                    vec![]
                } else {
                    vec![id.clone()]
                };
                let edit = pw_store::mount::Edit::Upsert {
                    blocks: vec![block],
                    roots,
                };
                m.apply(m.revision, edit, reg, check).map_err(refused)?;
                for (stitch, policy) in drafts {
                    let blocks = policy_blocks(&m.acf, reg, &id, stitch, policy, None)?;
                    let edit = pw_store::mount::Edit::Upsert {
                        blocks,
                        roots: vec![],
                    };
                    m.apply(m.revision, edit, reg, check).map_err(refused)?;
                }
                m.save(ws, reg, &packs)?;
                Ok(m.acf.clone())
            },
        )?;
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let text = String::from_utf8_lossy(&bytes);
        // Our own write: recorded so hot reload does not read it back.
        if let Some(d) = self.doc.as_mut() {
            d.stamp = Stamp {
                seen: file_meta(&path),
                pending: None,
                hash: text_hash(&text),
            };
        }
        // Reload in place: the selection, focus and layout stay.
        self.adopt(acf);
        self.active_session = Some(id.clone());
        // Saved, but the change log could not record it: said, not hidden.
        if let Some(e) = unlogged {
            self.last_error = Some(e);
        }
        Ok(id)
    }

    pub fn save_session_patch(&mut self) -> Patch {
        // Cleared first: a save that succeeded but could not be logged sets it again.
        self.last_error = None;
        match self.save_session() {
            Ok(id) => self.notice = Some(format!("Saved session {id}")),
            Err(e) => self.last_error = Some(e),
        }
        self.patch_all()
    }

    pub fn set_iso_mode(&mut self, mode: pw_isolate::Mode) -> Patch {
        self.iso_mode = mode;
        self.replan();
        self.patch_selection()
    }

    pub fn enter(&mut self, id: &str) -> Patch {
        // A node that names a file opens it (a Work Space's ACF reference); Back returns here.
        if let Some(path) = self.open_target(id) {
            // What the user opened: a Work Space view returns to its definition.
            let here = self
                .doc
                .as_ref()
                .map(|d| d.source.clone().unwrap_or_else(|| d.path.clone()));
            let Some(view) = self
                .view_for(&path)
                .filter(|v| v.accepts == pw_host::Accepts::Profiles)
            else {
                return self.open_code(&path);
            };
            return match self.open_in(&path, Some(&view.id), false) {
                Ok(p) => {
                    self.doc_back.extend(here);
                    p
                }
                Err(e) => {
                    self.notice = Some(e);
                    let mut p = Patch::new();
                    p.insert("status", self.status_html());
                    p
                }
            };
        }
        if !self.enterable(id) {
            return Patch::new();
        }
        self.set_focus(Some(id.to_owned()))
    }

    /// Whether entering `id` shows anything: what the view says of what it draws, else what the
    /// profile's node rule says of the block, wherever it sits. The renderer asks the same of
    /// a node: an `enter` link with targets, a field naming a file, or code it claims.
    fn enterable(&self, id: &str) -> bool {
        if self.shown(id).is_some_and(|n| n.container) {
            return true;
        }
        let (Some(d), Some(profile)) = (self.doc.as_ref(), self.profile()) else {
            return false;
        };
        let reg = &self.loaded.registry;
        let Some(b) = d.acf.blocks().find(|b| b.id == id) else {
            return false;
        };
        let rule = profile
            .profile
            .nodes
            .iter()
            .find(|r| reg.matches_block(b.ty, b.template, &r.ty));
        rule.is_some_and(|r| {
            r.enter
                .as_ref()
                .is_some_and(|l| b.links.get(l).is_some_and(|t| !t.is_empty()))
                || r.open
                    .as_ref()
                    .is_some_and(|f| b.fields.get(f).and_then(|v| v.as_str()).is_some())
                || (r.code
                    && !reg
                        .role_strings(b, pw_core::registry::FieldRole::Code)
                        .is_empty())
        })
    }

    pub fn set_focus(&mut self, id: Option<String>) -> Patch {
        if self.doc.as_ref().is_some_and(|d| d.focus != id) {
            self.remember();
        }
        let Some(d) = self.doc.as_mut() else {
            return Patch::new();
        };
        d.focus = id;
        d.exploded.clear();
        self.reproject();
        self.patch_selection()
    }

    /// Show what node `id` contains (its sub-Systems, a group's Systems) in its place, one level
    /// down — an outside neighbour or a node of this level — until the level changes.
    pub fn explode(&mut self, id: &str) -> Patch {
        if !self.shown(id).is_some_and(|n| n.container) {
            return Patch::new();
        }
        let Some(d) = self.doc.as_mut() else {
            return Patch::new();
        };
        d.exploded.push(id.to_owned());
        self.reproject();
        self.patch_selection()
    }

    /// Fold an exploded node back into `id`, the node it was drawn in place of (and anything
    /// exploded inside it).
    pub fn collapse(&mut self, id: &str) -> Patch {
        self.push_view(
            ViewSlot::Graph,
            pw_render::Push::Command {
                name: "collapse",
                id: Some(id),
            },
        );
        // A selection folded away moves to what it folded into.
        let gone = self
            .doc
            .as_ref()
            .and_then(|d| d.selected.clone())
            .is_some_and(|s| s != id && self.shown(&s).is_none());
        if let (true, Some(d)) = (gone, self.doc.as_mut()) {
            d.selected = Some(id.to_owned());
            d.selection = vec![id.to_owned()];
        }
        self.patch_selection()
    }

    /// Block Details for a selected outside neighbour: explode it one level down, or fold it
    /// back into the abstraction it was exploded from.
    fn context_html(&self, id: &str) -> String {
        let Some(d) = self.doc.as_ref() else {
            return String::new();
        };
        let Some(n) = self.shown(id).filter(|n| n.context) else {
            return String::new();
        };
        let owner = n.parent.clone().filter(|o| d.exploded.contains(o));
        let name = |i: &str| {
            d.acf
                .blocks()
                .find(|b| b.id == i)
                .map_or(i, pw_ui::label)
                .to_owned()
        };
        let mut rows = String::new();
        if n.container {
            rows.push_str(&format!(
                r#"<button class="btn" {}>Expand one level</button>"#,
                pw_ui::cmd("scene_explode", serde_json::json!({ "id": id }))
            ));
        }
        if let Some(o) = owner {
            rows.push_str(&format!(
                r#"<button class="btn" {}>Collapse to {}</button>"#,
                pw_ui::cmd("scene_collapse", serde_json::json!({ "id": o })),
                pw_ui::esc(&name(&o))
            ));
        }
        if rows.is_empty() {
            return String::new();
        }
        format!(
            r#"<div class="sec stitch-testing"><div class="sec-h">Outside this level</div><div class="rel-row"><span class="end">Drawn at its highest abstraction; expanding shows its sub-Systems here until you change level.</span></div><div class="rel-row">{rows}</div></div>"#
        )
    }

    /// Remember the current place before a jump (a selection, a level change, a deselect), so
    /// Back can return to it. Repeating the place already on top is not remembered twice.
    fn remember(&mut self) {
        let Some(d) = self.doc.as_mut() else {
            return;
        };
        let here = Place {
            focus: d.focus.clone(),
            selected: d.selected.clone(),
            selection: d.selection.clone(),
        };
        if d.back.last() != Some(&here) {
            d.back.push(here);
            if d.back.len() > MAX_BACK {
                d.back.remove(0);
            }
        }
    }

    /// Back: return to the place before the last jump — its level and its selection, as
    /// browsers go back. Blocks removed since are dropped from it. The current place is
    /// skipped when it equals the remembered one (nothing would change).
    pub fn back(&mut self) -> Patch {
        let Some(d) = self.doc.as_mut() else {
            return Patch::new();
        };
        let here = Place {
            focus: d.focus.clone(),
            selected: d.selected.clone(),
            selection: d.selection.clone(),
        };
        let place = loop {
            match d.back.pop() {
                Some(p) if p == here => continue,
                Some(p) => break Some(p),
                None => break None,
            }
        };
        // At the top of a document opened from another: back to that one.
        let Some(place) = place else {
            return match self.doc_back.pop() {
                Some(prev) => self.open(&prev).unwrap_or_else(|e| {
                    self.notice = Some(e);
                    let mut p = Patch::new();
                    p.insert("status", self.status_html());
                    p
                }),
                None => Patch::new(),
            };
        };
        // The renderer says whether a focus is still a level, and answers with the level it
        // lands on (`pull_canvas`); what's selected is checked once it stands there.
        if place.focus != d.focus {
            d.focus = place.focus;
            d.exploded.clear();
        }
        self.reproject();
        let selection: Vec<String> = place
            .selection
            .into_iter()
            .filter(|id| self.selectable(id))
            .collect();
        let Some(d) = self.doc.as_mut() else {
            return Patch::new();
        };
        d.selection = selection;
        d.selected = place
            .selected
            .filter(|s| d.selection.contains(s))
            .or_else(|| d.selection.last().cloned());
        let reveal = d.selected.clone();
        if let Some(id) = reveal {
            let keys = self.panel_keys(pw_render::panel::PanelRequest::Reveal { id });
            if let Some(d) = self.doc.as_mut() {
                d.expanded.extend(keys);
            }
        }
        self.replan();
        let p = self.patch_selection();
        self.push_selection(p)
    }

    /// The view the user is looking at: the text viewer while a code tab is active, else the
    /// open ACF's render plugin.
    pub fn active_slot(&self) -> Option<ViewSlot> {
        if self.active_code.is_some() {
            Some(ViewSlot::Text)
        } else if self.doc.is_some() {
            Some(ViewSlot::Graph)
        } else {
            None
        }
    }

    /// Push to a view (ADR 0017 §3). Returns whether it took the push (the core then does not
    /// handle it itself) and the patch from applying what it asked the core to do.
    pub fn push_view(&mut self, slot: ViewSlot, push: pw_render::Push) -> (bool, Patch) {
        if self.pushing {
            return (false, Patch::new());
        }
        let mut view = match slot {
            ViewSlot::Graph => self.graph_view.take(),
            ViewSlot::Text => self.text_view.take(),
        };
        let (taken, calls) = match view.as_mut() {
            Some(v) => {
                let mut core = ViewCore {
                    s: self,
                    calls: ViewCalls::default(),
                };
                let taken = v.push(&push, &mut core);
                (taken, core.calls)
            }
            None => (false, ViewCalls::default()),
        };
        match slot {
            ViewSlot::Graph => self.graph_view = view,
            ViewSlot::Text => self.text_view = view,
        }
        let p = self.apply_view_calls(calls);
        if slot == ViewSlot::Graph {
            self.pull_canvas(None);
            // A selection the view's calls changed reaches it once they are applied.
            let ids = self.doc.as_ref().map(|d| d.selection.clone());
            if ids.as_ref().is_some_and(|i| *i != self.selection_pushed) {
                let ids = ids.unwrap_or_default();
                self.selection_pushed.clone_from(&ids);
                self.push_view(ViewSlot::Graph, pw_render::Push::Selection { ids: &ids });
            }
        }
        (taken, p)
    }

    fn apply_view_calls(&mut self, c: ViewCalls) -> Patch {
        self.pushing = true;
        let mut p = Patch::new();
        for (id, additive) in c.select {
            if id.is_empty() {
                p.extend(self.click_with(None, false));
            } else {
                p.extend(self.select_with(&id, additive));
            }
        }
        for path in c.open {
            p.extend(self.open_path(&path));
        }
        if let Some(s) = c.status {
            self.notice = Some(s);
            p.insert("status", self.status_html());
        }
        if !c.problems.is_empty() {
            self.view_problems.extend(c.problems);
            let extra = self.view_problems.len().saturating_sub(MAX_VIEW_PROBLEMS);
            self.view_problems.drain(..extra);
            p.insert("problems", self.problems_html());
            p.insert("problem-count", self.problem_count());
        }
        self.pushing = false;
        p
    }

    /// Tell the open ACF's view about the selection.
    fn push_selection(&mut self, mut p: Patch) -> Patch {
        let ids = self
            .doc
            .as_ref()
            .map(|d| d.selection.clone())
            .unwrap_or_default();
        self.selection_pushed.clone_from(&ids);
        p.extend(
            self.push_view(ViewSlot::Graph, pw_render::Push::Selection { ids: &ids })
                .1,
        );
        p
    }

    /// Facts about a file for a view's rail: where it lives, the System whose code it is, its
    /// size, and the views registered for its type.
    pub fn file_facts(&self, path: &Path) -> Option<pw_render::FileFacts> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let lines = (meta.len() <= 4 * 1024 * 1024)
            .then(|| std::fs::read_to_string(path).ok())
            .flatten()
            .map(|t| t.lines().count());
        let root = self.ws.owner_of(path);
        let rel = root.and_then(|r| {
            path.strip_prefix(&r.path)
                .ok()
                .map(|x| x.to_string_lossy().replace('\\', "/"))
        });
        let primary_rel = self
            .roots
            .first()
            .and_then(|r| path.strip_prefix(r).ok())
            .map(|x| x.to_string_lossy().replace('\\', "/"));
        let owner = primary_rel.as_deref().and_then(|rel| {
            let m = self.membership.as_ref()?;
            let (id, _) = m.files.iter().find(|(_, fs)| fs.iter().any(|f| f == rel))?;
            let name = self
                .doc
                .as_ref()
                .and_then(|d| d.acf.blocks().find(|b| b.id == id))
                .map_or_else(|| id.clone(), |b| pw_ui::label(b).to_owned());
            Some((id.clone(), name))
        });
        let active_view = if self.active_code.as_deref() == Some(path) {
            "text@1".to_owned()
        } else {
            self.profile()
                .filter(|_| self.doc.as_ref().is_some_and(|d| d.path == path))
                .map(|p| p.profile.plugin.clone())
                .unwrap_or_else(|| "text@1".to_owned())
        };
        Some(pw_render::FileFacts {
            path: path.to_path_buf(),
            group: root.map(|r| r.group.clone()),
            root: root.map(|r| r.name.clone()),
            rel,
            read_only: root.is_some_and(|r| r.read_only),
            owner,
            bytes: meta.len(),
            lines,
            views: self
                .host
                .views_for(path)
                .into_iter()
                .map(|v| (v.id.to_owned(), v.label.to_owned()))
                .collect(),
            active_view,
        })
    }

    /// The right rail as the active view says (ADR 0017: it owns the slot): `@rail` names the
    /// mode for the page (`acf`: Concept Tree over Block Details; `file`: the view's own rail).
    fn rail_patch(&self) -> Patch {
        let core = ViewCore {
            s: self,
            calls: ViewCalls::default(),
        };
        let view = match self.active_slot() {
            Some(ViewSlot::Graph) => self.graph_view.as_deref(),
            Some(ViewSlot::Text) => self.text_view.as_deref(),
            None => None,
        };
        let rail = view.map_or(pw_render::Rail::Acf, |v| v.rail(&core));
        let mut p = Patch::new();
        match rail {
            pw_render::Rail::Acf => {
                p.insert("@rail", "acf".into());
            }
            pw_render::Rail::File(f) => {
                p.insert("@rail", "file".into());
                p.insert("rail-file", pw_ui::panels::file_rail(&f));
            }
            pw_render::Rail::Empty => {
                p.insert("@rail", "file".into());
                p.insert(
                    "rail-file",
                    r#"<div class="panel-empty">Nothing to show for this view.</div>"#.into(),
                );
            }
        }
        p
    }

    /// Open a file in one of the views registered for its type (the rail's "Open with").
    pub fn open_with(&mut self, path: &Path, view: &str) -> Patch {
        let accepts = self
            .host
            .views_for(path)
            .into_iter()
            .find(|v| v.id == view)
            .map(|v| v.accepts);
        match accepts {
            Some(pw_host::Accepts::Profiles) => match self.open_in(path, Some(view), true) {
                Ok(p) => p,
                Err(e) => {
                    self.notice = Some(e);
                    let mut p = self.patch_selection();
                    p.insert("status", self.status_html());
                    p
                }
            },
            Some(pw_host::Accepts::Any) => self.open_code(path),
            None => Patch::new(),
        }
    }

    /// The view a file opens in: the default set for its type when it can, else the winner of
    /// the load order (`Host::views_for`).
    pub fn view_for(&self, path: &Path) -> Option<pw_host::RenderPluginInfo> {
        let views = self.host.views_for(path);
        let prefs = pw_store::prefs::load();
        prefs
            .default_view(path)
            .and_then(|d| views.iter().find(|v| v.id == d))
            .or(views.first())
            .cloned()
    }

    /// The context menu on a file: open it, with each view that can (the default marked), and
    /// make one the default for its type.
    fn file_menu(&self, path: &Path) -> String {
        use pw_ui::icons::Icon;
        use pw_ui::MenuItem;
        let views = self.host.views_for(path);
        let prefs = pw_store::prefs::load();
        let chosen = self.view_for(path).map(|v| v.id);
        let mut items = vec![MenuItem::new(
            "Open",
            Icon::Graph,
            cmd("open_path", json!({ "path": path })),
        )];
        items.push(MenuItem::separator());
        for v in &views {
            items.push(MenuItem::new(
                format!(
                    "Open with {} · {}{}",
                    v.label,
                    v.plugin,
                    if chosen.as_deref() == Some(&v.id) {
                        " (default)"
                    } else {
                        ""
                    }
                ),
                if v.accepts == pw_host::Accepts::Any {
                    Icon::Code
                } else {
                    Icon::Layers
                },
                cmd("open_with", json!({ "path": path, "view": v.id })),
            ));
        }
        if let Some(pattern) = pw_store::prefs::view_pattern(path) {
            let set = prefs.default_view(path);
            items.push(MenuItem::separator());
            for v in views.iter().filter(|v| Some(v.id.as_str()) != set) {
                items.push(MenuItem::new(
                    format!("Always open {pattern} with {}", v.label),
                    Icon::Link,
                    cmd(
                        "set_default_view",
                        json!({ "pattern": pattern, "view": v.id }),
                    ),
                ));
            }
            if set.is_some() {
                items.push(MenuItem::new(
                    format!("Open {pattern} by the load order"),
                    Icon::Refresh,
                    cmd(
                        "set_default_view",
                        json!({ "pattern": pattern, "view": null }),
                    ),
                ));
            }
        }
        pw_ui::context_menu("Open with", &items)
    }

    #[cfg(test)]
    pub fn up(&mut self) -> Patch {
        let Some(d) = self.doc.as_ref() else {
            return Patch::new();
        };
        let crumbs = d
            .canvas
            .info
            .as_ref()
            .map(|i| i.breadcrumb.as_slice())
            .unwrap_or_default();
        let parent = if crumbs.len() >= 2 {
            Some(crumbs[crumbs.len() - 2].clone())
        } else {
            None
        };
        if d.focus.is_none() {
            return Patch::new();
        }
        self.set_focus(parent)
    }

    pub fn fit(&mut self) {
        if let Some(d) = self.doc.as_mut() {
            d.canvas.fit();
        }
    }

    pub fn toggle_row(&mut self, key: &str) -> Patch {
        let Some(d) = self.doc.as_mut() else {
            return Patch::new();
        };
        if !d.expanded.remove(key) {
            d.expanded.insert(key.to_owned());
        }
        let mut p = Patch::new();
        p.insert("tree", self.tree_html());
        p
    }

    /// Concept Tree search box: only the tree is re-rendered, so the input keeps focus.
    pub fn tree_search(&mut self, query: &str) -> Patch {
        self.tree_query = query.to_owned();
        let mut p = Patch::new();
        p.insert("tree", self.tree_html());
        p
    }

    /// A click on a tool the view added: it hears, and the IDE toggles the drawer for one that
    /// opens it (ADR 0040).
    pub fn view_tool(&mut self, id: &str) -> Patch {
        let tool = self
            .doc
            .as_ref()
            .and_then(|d| d.canvas.info.as_ref())
            .and_then(|i| i.tools.iter().find(|t| t.id == id))
            .cloned();
        if tool.as_ref().is_some_and(|t| t.drawer) {
            self.drawer = !self.drawer;
        }
        if let Some(place) = tool.and_then(|t| t.place) {
            let mut p = self.set_focus(Some(place).filter(|f| !f.is_empty()));
            p.extend(self.patch_drawer());
            return p;
        }
        let name = "tool";
        let id = Some(id);
        let mut p = self
            .push_view(ViewSlot::Graph, pw_render::Push::Command { name, id })
            .1;
        p.extend(self.patch_drawer());
        p
    }

    /// Jump To (ADR 0041): `id` alone, as a level of its own, so Back retraces the way here.
    pub fn jump_to(&mut self, id: &str) -> Patch {
        let mut p = self.set_focus(Some(format!("jump:{id}")));
        p.extend(self.patch_drawer());
        p
    }

    /// A click on a drawer row: the view that filled it says what it means.
    pub fn drawer_row(&mut self, id: &str) -> Patch {
        let jump = self
            .drawer_panel()
            .is_some_and(|d| d.rows.iter().any(|r| r.id == id && r.jump));
        if jump {
            return self.jump_to(id);
        }
        let name = "drawer-row";
        let id = Some(id);
        let mut p = self
            .push_view(ViewSlot::Graph, pw_render::Push::Command { name, id })
            .1;
        p.extend(self.patch_selection());
        p.extend(self.patch_drawer());
        p
    }

    /// The drawer's search box: only its rows change, so the input keeps focus.
    pub fn drawer_search(&mut self, query: &str) -> Patch {
        self.drawer_query = query.to_owned();
        let mut p = Patch::new();
        p.insert("drawer-rows", self.drawer_rows_html());
        p
    }

    /// Close the drawer: the X, or a change of rail tab.
    pub fn drawer_close(&mut self) -> Patch {
        if !self.drawer {
            return Patch::new();
        }
        self.drawer = false;
        let name = "drawer-closed";
        let mut p = self
            .push_view(ViewSlot::Graph, pw_render::Push::Command { name, id: None })
            .1;
        p.extend(self.patch_drawer());
        p
    }

    fn patch_drawer(&self) -> Patch {
        let mut p = Patch::new();
        p.insert("toolbar", self.toolbar_html());
        p.insert("drawer", self.drawer_html());
        p
    }

    fn drawer_panel(&self) -> Option<pw_render::panel::DrawerPanel> {
        let req = pw_render::panel::PanelRequest::Drawer {
            search: self.drawer_query.clone(),
        };
        match self.panel(&req) {
            Some(pw_render::panel::Panel::Drawer(d)) => Some(d),
            _ => None,
        }
    }

    fn drawer_html(&self) -> String {
        if !self.drawer {
            return String::new();
        }
        let title = self.drawer_panel().map(|d| d.title).unwrap_or_default();
        format!(
            r#"<div class="drawer"><div class="drawer-head"><span class="lane-title">{}</span><button class="tool" title="Close" {}>{}</button></div><input class="search" placeholder="Search" value="{}" data-input-cmd="drawer_search"><div class="drawer-rows" id="drawer-rows">{}</div></div>"#,
            esc(&title),
            cmd("drawer_close", json!({})),
            "&times;",
            esc(&self.drawer_query),
            self.drawer_rows_html(),
        )
    }

    fn drawer_rows_html(&self) -> String {
        let Some(d) = self.drawer_panel() else {
            return String::new();
        };
        let mut html = String::new();
        for r in &d.rows {
            html.push_str(&format!(
                r#"<button class="drawer-row{}" {}><span>{}</span><small>{}</small></button>"#,
                if r.active { " active" } else { "" },
                cmd("drawer_row", json!({ "id": r.id })),
                esc(&r.label),
                esc(r.detail.as_deref().unwrap_or_default()),
            ));
        }
        if let Some(n) = &d.note {
            html.push_str(&format!(r#"<p class="drawer-note">{}</p>"#, esc(n)));
        }
        html
    }

    /// Filter the tree and the graph by a tag; the same tag again clears it.
    pub fn tag_filter(&mut self, id: &str) -> Patch {
        self.tree_tag = (self.tree_tag.as_deref() != Some(id)).then(|| id.to_owned());
        let tag = self.tree_tag.clone();
        let mut p = self
            .push_view(
                ViewSlot::Graph,
                pw_render::Push::Command {
                    name: "tag-filter",
                    id: tag.as_deref(),
                },
            )
            .1;
        p.insert("tree", self.tree_html());
        p.insert("details", self.details_html());
        p
    }

    /// Open what a selector names: `root:path#anchor`, or `path#anchor` in the root holding the
    /// open file. One that names no file (a symbol) says so.
    pub fn open_ref(&mut self, selector: &str) -> Patch {
        let (place, anchor) = match selector.split_once('#') {
            Some((p, a)) => (p, Some(a)),
            None => (selector, None),
        };
        let (root, rel) = match place.split_once(':') {
            Some((r, rel)) => (self.ws.root(r).map(|r| r.path.clone()), rel),
            None => {
                let home = self.doc.as_ref().and_then(|d| self.ws.owner_of(&d.path));
                let home = home.map(|r| r.path.clone());
                (home.or_else(|| self.roots.first().cloned()), place)
            }
        };
        let file = root.map(|r| r.join(rel)).filter(|f| f.is_file());
        let Some(file) = file else {
            self.notice = Some(format!("`{selector}` names no file in this Work Space"));
            return self.patch_selection();
        };
        let line = anchor.and_then(|a| anchor_line(&std::fs::read_to_string(&file).ok()?, a));
        self.open_location(&file, line)
    }

    pub fn set_tree_full(&mut self, full: bool) -> Patch {
        self.tree_full = full;
        let mut p = Patch::new();
        p.insert("tree-head", pw_ui::tree::header(&self.tree_query, full));
        p.insert("tree", self.tree_html());
        p
    }

    pub fn set_details_tab(&mut self, tab: Tab) -> Patch {
        self.details_tab = tab;
        let mut p = Patch::new();
        p.insert("details", self.details_html());
        p
    }

    /// Start (or relabel) one piece of background work; the header's activity line shows.
    pub fn begin_work(&mut self, key: &str, label: &str) -> Patch {
        self.work.insert(key.to_owned(), label.to_owned());
        self.patch_activity()
    }

    /// End one piece of background work.
    pub fn end_work(&mut self, key: &str) -> Patch {
        self.work.remove(key);
        self.patch_activity()
    }

    pub fn patch_activity(&self) -> Patch {
        let labels: Vec<&str> = self.work.values().map(String::as_str).collect();
        let mut p = Patch::new();
        p.insert("activity", pw_ui::activity_line(&labels));
        p
    }

    /// An Endpoint (a block naming a `symbol`) as a function row: its declaration from the
    /// language pack's facts and where it is defined, from code membership.
    fn endpoint_row(
        &self,
        e: pw_core::view::BlockRef<'_>,
        toggle: String,
        policy_key: Option<String>,
    ) -> pw_ui::code_nav::EndpointRow {
        use pw_isolate::code::SymbolStatus;
        let status = self.membership.as_ref().and_then(|m| {
            m.symbols
                .iter()
                .find(|s| s.block == e.id)
                .map(|s| &s.status)
        });
        let (definition, status) = match status {
            Some(SymbolStatus::Resolved { file, line }) => {
                (Some((file.clone(), *line as u32)), "resolved")
            }
            Some(SymbolStatus::Planned) => (None, "planned"),
            Some(SymbolStatus::Package { .. }) => (None, "external"),
            Some(SymbolStatus::Missing) => (None, "missing"),
            // Mapping in the background (F1): not yet known, said as such.
            None if self.code_pending => (None, "pending"),
            _ => (None, "unknown"),
        };
        let symbol = self
            .loaded
            .registry
            .role_str(e, pw_core::registry::FieldRole::Symbol)
            .unwrap_or("")
            .to_owned();
        pw_ui::code_nav::EndpointRow {
            toggle,
            policy_key,
            id: e.id.to_owned(),
            name: pw_ui::label(e).to_owned(),
            signature: self
                .facts
                .borrow()
                .as_ref()
                .and_then(|f| f.entity(&symbol))
                .and_then(|x| x.signature.clone()),
            symbol,
            definition,
            status,
        }
    }

    /// Every block listed as a function wherever it appears in Connections (Endpoints: blocks
    /// naming a `symbol`), by id: one component for an Endpoint in any list.
    fn function_rows(&self, acf: &Document) -> BTreeMap<String, String> {
        let Some(root) = self.roots.first() else {
            return BTreeMap::new();
        };
        let root = pw_run::plain(root);
        acf.blocks()
            .filter(|b| {
                self.loaded
                    .registry
                    .role_value(*b, pw_core::registry::FieldRole::Symbol)
                    .is_some()
            })
            .map(|b| {
                (
                    b.id.to_owned(),
                    pw_ui::code_nav::function_row(
                        &root,
                        &self.endpoint_row(b, String::new(), None),
                    ),
                )
            })
            .collect()
    }

    /// What each inline Stitch of block `id` shows in Connections, per direction as Calling and
    /// Callers list it (ADR 0013): its title (the other System: the group gives the direction), the
    /// functions used that way, and hover block actions for the direction and each function.
    /// Directions into an External System get none.
    fn inline_bodies(&self, acf: &Document, id: &str) -> InlineViews {
        let reg = &self.loaded.registry;
        let (Some(b), Some(root)) = (acf.blocks().find(|b| b.id == id), self.roots.first()) else {
            return Default::default();
        };
        let toggle = |key: &str, what: &str| {
            if pw_isolate::session::external_direction(acf, reg, key) {
                String::new()
            } else {
                let blocked = self.draft_policies.get(key).is_some_and(|p| p == "block");
                pw_ui::block_toggle(key, blocked, what)
            }
        };
        let name = |i: &str| {
            acf.blocks()
                .find(|b| b.id == i)
                .map_or(i, pw_ui::label)
                .to_owned()
        };
        let targets: Vec<&str> = reg
            .links(b.ty)
            .into_iter()
            .filter(|l| l.inline)
            .flat_map(|l| b.links.get(&l.label).into_iter().flatten())
            .collect();
        let dirs = pw_isolate::crossings(acf, reg);
        let mut out = BTreeMap::new();
        let mut actions = BTreeMap::new();
        let mut titles = BTreeMap::new();
        for t in targets {
            let other = acf
                .blocks()
                .find(|x| x.id == t)
                .and_then(|x| pw_isolate::sides(reg, x))
                .and_then(|s| s.into_iter().find(|x| x != id));
            let mut directed = false;
            // One view per direction, keyed `<stitch>@<calling System>` as Connections lists
            // it: under Calling `Isolation` (the functions of Isolation the CLI uses), under
            // Callers `Desktop UI` (the CLI's functions Desktop UI uses).
            for (_, p, c, via) in dirs.iter().filter(|(s, _, _, _)| s == t) {
                directed = true;
                let key = pw_isolate::direction_key(t, c);
                // Calling and Callers already say which way: the row names the other System.
                let title = if c == id { name(p) } else { name(c) };
                let rows = via
                    .iter()
                    .filter_map(|e| acf.blocks().find(|x| x.id == e))
                    .map(|e| {
                        self.endpoint_row(
                            e,
                            toggle(
                                &pw_isolate::item_key(t, c, e.id),
                                &format!("{} → {}", name(c), pw_ui::label(e)),
                            ),
                            Some(pw_isolate::item_key(t, c, e.id)),
                        )
                    })
                    .collect();
                let direction = pw_ui::code_nav::FunctionsDirection {
                    from: name(c),
                    to: name(p),
                    toggle: String::new(),
                    rows,
                };
                out.insert(
                    key.clone(),
                    pw_ui::code_nav::stitch_functions(&pw_run::plain(root), &[direction]),
                );
                actions.insert(
                    key.clone(),
                    toggle(&key, &format!("{} → {}", name(c), name(p))),
                );
                titles.insert(key, title);
            }
            if let (false, Some(other)) = (directed, &other) {
                titles.insert(t.to_owned(), name(other));
            }
        }
        (out, actions, titles)
    }

    /// The context menu for what was right-clicked (Nif Kit's context menu; Rust decides what
    /// it offers). An object's menu is its own wherever it is listed: `place` only adds to it.
    /// Empty when there is nothing to offer.
    pub fn context_menu(&self, target: &MenuTarget, place: MenuPlace) -> String {
        let items = match target {
            MenuTarget::File(path) => return self.file_menu(path),
            MenuTarget::Block { id, key } => self.block_items(id, key.as_deref(), None, place),
            MenuTarget::Connector(pick) => match self.link(pick) {
                // A connector of one Stitch is that Stitch, narrowed to the directions drawn.
                Some(edge) => match edge.ids.as_slice() {
                    [stitch] => self.block_items(stitch, None, Some(&edge.keys), place),
                    _ => self.direction_items(|_, key| edge.keys.iter().any(|k| k == key)),
                },
                None => Vec::new(),
            },
        };
        pw_ui::context_menu("Actions", &items)
    }

    /// The menu of what the canvas picked at a point of the render window.
    pub fn render_menu(&self, pick: &str) -> String {
        let target = if self.link(pick).is_some() {
            MenuTarget::Connector(pick.to_owned())
        } else {
            MenuTarget::Block {
                id: pick.to_owned(),
                key: None,
            }
        };
        self.context_menu(&target, MenuPlace::Render)
    }

    /// Block or unblock isolation policy `key`.
    fn block_item(&self, key: &str, what: &str) -> pw_ui::MenuItem {
        let on = self.draft_policies.get(key).is_some_and(|p| p == "block");
        pw_ui::MenuItem::new(
            format!("{} {what}", if on { "Unblock" } else { "Block" }),
            pw_ui::icons::Icon::Isolate,
            cmd(
                "iso_policy",
                json!({ "stitch": key, "policy": if on { "pass" } else { "block" } }),
            ),
        )
        .danger()
    }

    /// Blocking the directions `wanted` keeps (by Stitch and direction key), never into an
    /// External System.
    fn direction_items(&self, wanted: impl Fn(&str, &str) -> bool) -> Vec<pw_ui::MenuItem> {
        let Some(d) = self.doc.as_ref() else {
            return Vec::new();
        };
        let acf = &d.acf;
        let reg = &self.loaded.registry;
        let name = |id: &str| {
            acf.blocks()
                .find(|b| b.id == id)
                .map_or(id, pw_ui::label)
                .to_owned()
        };
        pw_isolate::crossings(acf, reg)
            .iter()
            .map(|(s, p, c, _)| (s, p, c, pw_isolate::direction_key(s, c)))
            .filter(|(s, _, _, key)| wanted(s, key))
            .filter(|(_, _, _, key)| !pw_isolate::session::external_direction(acf, reg, key))
            .map(|(_, p, c, key)| self.block_item(&key, &format!("{} → {}", name(c), name(p))))
            .collect()
    }

    /// What block `id` offers. What it is decides: naming a symbol it is a function, of a
    /// crossing type a Stitch, and registered functions add their actions. `key`: the Stitch
    /// direction of the row it was opened on. `directions`: only these of a Stitch's directions.
    /// A node the canvas draws that is no block (code items are facts) offers what its details
    /// can show.
    fn block_items(
        &self,
        id: &str,
        key: Option<&str>,
        directions: Option<&[String]>,
        place: MenuPlace,
    ) -> Vec<pw_ui::MenuItem> {
        use pw_ui::icons::Icon;
        use pw_ui::MenuItem;
        let Some(d) = self.doc.as_ref() else {
            return Vec::new();
        };
        let acf = &d.acf;
        let reg = &self.loaded.registry;
        let block = acf.blocks().find(|b| b.id == id);
        let node = self.shown(id);
        if block.is_none() && node.is_none() && !self.selectable(id) {
            return Vec::new();
        }
        let label = node
            .map(|n| n.label.as_str())
            .or(block.map(pw_ui::label))
            .unwrap_or(id);
        let function = block.filter(|b| {
            reg.role_value(*b, pw_core::registry::FieldRole::Symbol)
                .is_some()
        });
        let mut items = vec![MenuItem::new(
            if function.is_some() {
                "Go to Endpoint".to_owned()
            } else {
                format!("Select {label}")
            },
            Icon::Link,
            cmd("select_block", json!({ "id": id })),
        )];
        let jumps = d.canvas.info.as_ref().and_then(|i| i.jumps.as_deref());
        if jumps.is_some_and(|p| id.starts_with(p)) {
            items.push(MenuItem::new(
                "Jump To",
                Icon::Link,
                cmd("jump_to", json!({ "id": id })),
            ));
        }
        if let Some(e) = function {
            items.extend(self.function_items(e));
        }
        if block.is_some_and(|b| reg.crossing(b.ty).is_some()) {
            items.push(MenuItem::new(
                "Show Calls",
                Icon::Call,
                cmd("show_block", json!({ "id": id, "tab": "calls" })),
            ));
        }
        let enter = match block {
            Some(_) => self.enterable(id),
            None => node.is_some_and(|n| n.container && !n.context),
        };
        if enter {
            items.push(MenuItem::new(
                "Enter",
                Icon::Graph,
                cmd("enter_block", json!({ "id": id })),
            ));
        }
        // The canvas's own: these act on what this level draws.
        if let (MenuPlace::Render, Some(n)) = (place, node) {
            if n.container {
                items.push(MenuItem::new(
                    "Explode",
                    Icon::Explode,
                    cmd("scene_explode", json!({ "id": n.id })),
                ));
            }
            if let Some(o) = n.parent.as_ref().filter(|o| d.exploded.contains(o)) {
                let name = acf
                    .blocks()
                    .find(|b| b.id == o)
                    .map_or(o.as_str(), pw_ui::label);
                items.push(MenuItem::new(
                    format!("Collapse to {name}"),
                    Icon::Collapse,
                    cmd("scene_collapse", json!({ "id": o })),
                ));
            }
        }
        // Actions registered functions offer on this block's type (Rebuild on a repository, ADR
        // 0018). The selection parameter gets the selected blocks the action applies to when
        // this block is among them, else just this one.
        if let Some(b) = block {
            let actions = self.host.actions_for(b.ty, reg);
            if !actions.is_empty() {
                items.push(MenuItem::separator());
            }
            for (function, a) in actions {
                let mut args = a.args.clone();
                if let Some(param) = &a.selection {
                    let applies = |id: &String| {
                        acf.blocks().any(|x| {
                            x.id == id && a.applies_to.iter().any(|t| reg.matches(x.ty, t))
                        })
                    };
                    let keys: Vec<&str> = if d.selection.iter().any(|s| s == id) {
                        d.selection
                            .iter()
                            .filter(|id| applies(id))
                            .map(String::as_str)
                            .collect()
                    } else {
                        vec![id]
                    };
                    args.insert(param.clone(), json!(keys));
                }
                let busy = self.jobs.iter().any(|j| j.label == function);
                items.push(MenuItem::new(
                    if busy {
                        format!("{} (running)", a.label)
                    } else {
                        a.label.clone()
                    },
                    Icon::Play,
                    cmd("run_action", json!({ "function": function, "args": args })),
                ));
            }
        }
        let mut blocking = Vec::new();
        if let Some(key) = key.filter(|k| !pw_isolate::session::external_direction(acf, reg, k)) {
            blocking.push(self.block_item(key, &format!("calls to {label}")));
        }
        // A Stitch's own directions.
        blocking.extend(self.direction_items(|stitch, key| {
            stitch == id && directions.is_none_or(|ds| ds.iter().any(|k| k == key))
        }));
        // Block every caller of this System (the directions into it), for isolated testing of
        // everything that depends on it.
        let callers: Vec<String> = pw_isolate::crossings(acf, reg)
            .iter()
            .filter(|(_, p, _, _)| p == id)
            .map(|(s, _, c, _)| pw_isolate::direction_key(s, c))
            .filter(|k| !pw_isolate::session::external_direction(acf, reg, k))
            .collect();
        if !callers.is_empty() {
            let all = callers
                .iter()
                .all(|k| self.draft_policies.get(k).is_some_and(|p| p == "block"));
            blocking.push(
                MenuItem::new(
                    format!(
                        "{} all callers of {label} ({})",
                        if all { "Unblock" } else { "Block" },
                        callers.len()
                    ),
                    Icon::Isolate,
                    cmd("block_callers", json!({ "id": id, "block": !all })),
                )
                .danger(),
            );
        }
        if !blocking.is_empty() {
            items.push(MenuItem::separator());
            items.append(&mut blocking);
        }
        items
    }

    /// What a function offers (a block naming a `symbol`): its definition, its declaration, its
    /// callers, its symbol.
    fn function_items(&self, e: pw_core::view::BlockRef<'_>) -> Vec<pw_ui::MenuItem> {
        use pw_ui::icons::Icon;
        use pw_ui::MenuItem;
        let row = self.endpoint_row(e, String::new(), None);
        let root = self.roots.first().map(|r| pw_run::plain(r));
        let open = |file: &str, line: u32| match &root {
            Some(r) => cmd(
                "open_location",
                json!({ "path": r.join(file), "line": line }),
            ),
            None => String::new(),
        };
        let mut items = Vec::new();
        if let Some((file, line)) = &row.definition {
            items.push(MenuItem::new(
                "Open Definition",
                Icon::Code,
                open(file, *line),
            ));
        }
        // Rust: a public name re-exported elsewhere is declared at its `pub use`.
        let declaration = self.facts.borrow().as_ref().and_then(|f| {
            f.entities
                .iter()
                .find(|x| x.path == row.symbol && x.is(pw_index::class::REEXPORT))
                .map(|x| (x.file.clone(), x.span.start_line))
        });
        if let Some((file, line)) = declaration {
            items.push(MenuItem::new(
                "Go to Declaration",
                Icon::Code,
                open(&file, line),
            ));
        }
        items.push(MenuItem::new(
            "Show Callers",
            Icon::Inbound,
            cmd("show_block", json!({ "id": e.id, "tab": "calls" })),
        ));
        if !row.symbol.is_empty() {
            items.push(MenuItem::new(
                "Copy Symbol",
                Icon::Copy,
                format!(r#"data-copy="{}""#, pw_ui::esc(&row.symbol)),
            ));
        }
        items
    }

    /// Run registered function `function` with `args` in the background through the CLI
    /// (`patchwork call`, from the Work Space folder): a context-menu action. Its progress
    /// streams into the console, which comes forward.
    pub fn run_action(&mut self, function: &str, args: serde_json::Value) -> Patch {
        let started = if self.jobs.iter().any(|j| j.label == function) {
            Err(format!("`{function}` is already running"))
        } else {
            let cli = vec![
                "call".to_owned(),
                function.to_owned(),
                "--args".to_owned(),
                args.to_string(),
            ];
            self.start_job(function, Run::Cli(cli), false)
        };
        self.after_start(started)
    }

    /// A line typed in the console, run in the system shell (PowerShell on Windows, `sh`
    /// elsewhere) from the Work Space folder, with this copy's own `patchwork` CLI first on
    /// `PATH`: `patchwork call patchwork:rebuild` and `.\scripts\promote.ps1` alike. `clear`
    /// empties the console.
    pub fn console_run(&mut self, line: &str) -> Patch {
        let line = line.trim();
        if line.is_empty() {
            return Patch::new();
        }
        if matches!(line, "clear" | "cls") {
            self.console.clear();
            return self.patch_console();
        }
        self.console.push(
            pw_ui::console::Level::Command,
            "console",
            &format!("> {line}"),
        );
        let started = self.start_job("console", Run::Shell(line.to_owned()), true);
        self.after_start(started)
    }

    /// Show the console (a job started) or the error that kept it from starting.
    fn after_start(&mut self, started: Result<(), String>) -> Patch {
        if let Err(e) = started {
            self.console
                .push(pw_ui::console::Level::Error, "console", &e);
            self.notice = Some(e);
        }
        self.bottom = Bottom::Console;
        let mut p = self.patch_activity();
        p.insert("status", self.status_html());
        p.extend(self.patch_console());
        p
    }

    fn start_job(&mut self, label: &str, run: Run, echo: bool) -> Result<(), String> {
        use std::io::BufRead;
        use std::process::{Command, Stdio};
        // The CLI built beside this app (a test copy has both; so does a cargo build).
        let exe = std::env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name(format!("patchwork{}", std::env::consts::EXE_SUFFIX));
        if matches!(run, Run::Cli(_)) && !exe.is_file() {
            return Err(format!(
                "{} is missing: build patchwork-cli beside the app",
                exe.display()
            ));
        }
        let dir = self
            .ws
            .file
            .as_ref()
            .and_then(|f| f.parent())
            .map(Path::to_path_buf)
            .or_else(|| self.roots.first().cloned())
            .ok_or("no Work Space folder")?;
        let mut c = match &run {
            Run::Cli(args) => {
                let mut c = Command::new(&exe);
                c.args(args);
                c
            }
            Run::Shell(line) if cfg!(windows) => {
                let mut c = Command::new("powershell");
                // UTF-8 out, so the console reads what the shell prints.
                c.args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-ExecutionPolicy",
                    "Bypass",
                ])
                .arg("-Command")
                // On a line of its own: the user's line is line 2 in any error, and the setup
                // never shows in it.
                .arg(format!(
                    "[Console]::OutputEncoding = [Text.Encoding]::UTF8
{line}"
                ));
                c
            }
            Run::Shell(line) => {
                let mut c = Command::new("sh");
                c.arg("-c").arg(line);
                c
            }
        };
        // Every job acts for the person at the desktop (ADR 0022), shell lines included: its
        // caller, and the desktop's token, which establishes it.
        for (k, v) in pw_host::influence::job_env() {
            c.env(k, v);
        }
        // `patchwork` in a shell line is this copy's own CLI.
        if let Some(bin) = exe.parent() {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let dirs = std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(&path));
            if let Ok(joined) = std::env::join_paths(dirs) {
                c.env("PATH", joined);
            }
        }
        c.current_dir(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        // Recorded before it starts (`console.recorded`); a start that fails is recorded too.
        let shown = match &run {
            Run::Cli(args) => format!("patchwork {}", args.join(" ")),
            Run::Shell(line) => line.clone(),
        };
        let mut record = pw_store::console::dir_for(&self.ws)
            .and_then(|root| pw_store::console::Recorder::start(&root, label, &shown, &dir).ok());
        let mut child = match c.spawn() {
            Ok(child) => child,
            Err(e) => {
                let e = format!("{label}: {e}");
                if let Some(r) = record.as_mut() {
                    r.line(true, "error", &e);
                    r.finish("failed", None);
                }
                return Err(e);
            }
        };
        if let Some(r) = record.as_mut() {
            r.set_pid(child.id());
        }
        let (tx, lines) = std::sync::mpsc::channel();
        let readers: [(bool, Option<Box<dyn std::io::Read + Send>>); 2] = [
            (true, child.stdout.take().map(|o| Box::new(o) as _)),
            (false, child.stderr.take().map(|e| Box::new(e) as _)),
        ];
        for (is_stdout, r) in readers {
            let Some(r) = r else { continue };
            let tx = tx.clone();
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(r)
                    .split(b'\n')
                    .map_while(Result::ok)
                {
                    let line = String::from_utf8_lossy(&line)
                        .trim_end_matches('\r')
                        .to_owned();
                    if tx.send((is_stdout, line)).is_err() {
                        break;
                    }
                }
            });
        }
        self.jobs_started += 1;
        let key = format!("job-{}", self.jobs_started);
        self.work.insert(key.clone(), format!("Running {label}"));
        self.jobs.push(Job {
            key,
            label: label.to_owned(),
            child,
            lines,
            ended: false,
            stdout: String::new(),
            echo,
            record,
        });
        Ok(())
    }

    /// New output from background jobs into the console, and finished jobs: each leaves its
    /// outcome there and as a notice (the CLI envelope's `message` on error). Notices set
    /// elsewhere are recorded too. Polled with the ACF.
    pub fn poll_jobs(&mut self) -> Option<Patch> {
        use pw_ui::console::Level;
        let mut done = vec![];
        for (i, j) in self.jobs.iter_mut().enumerate() {
            loop {
                match j.lines.try_recv() {
                    Ok((true, line)) => {
                        if let Some(r) = j.record.as_mut() {
                            r.line(false, Level::Output.name(), &line);
                        }
                        if j.stdout.len() + line.len() < MAX_JOB_STDOUT {
                            j.stdout.push_str(&line);
                            j.stdout.push('\n');
                        }
                        if j.echo {
                            self.console.push(Level::Output, &j.label, &line);
                        }
                    }
                    Ok((false, line)) => {
                        let level = Level::of_output(&line);
                        if let Some(r) = j.record.as_mut() {
                            r.line(true, level.name(), &line);
                        }
                        self.console.push(level, &j.label, &line)
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        j.ended = true;
                        break;
                    }
                }
            }
            if j.ended {
                if let Ok(Some(status)) = j.child.try_wait() {
                    done.push((i, status));
                }
            }
        }
        let finished = !done.is_empty();
        for (i, status) in done.into_iter().rev() {
            let mut j = self.jobs.remove(i);
            self.work.remove(&j.key);
            let envelope: Option<serde_json::Value> = serde_json::from_str(j.stdout.trim()).ok();
            let message = envelope
                .as_ref()
                .and_then(|e| e["data"]["message"].as_str())
                .map(str::to_owned);
            let (level, line) = match (status.success(), message) {
                (true, _) => (Level::Success, format!("{} finished", j.label)),
                (false, Some(m)) => (Level::Error, format!("{} failed: {m}", j.label)),
                (false, None) => (Level::Error, format!("{} failed ({status})", j.label)),
            };
            self.console.push(level, &j.label, &line);
            if let Some(r) = j.record.as_mut() {
                r.line(false, level.name(), &line);
                r.finish(
                    if status.success() { "exited" } else { "failed" },
                    status.code(),
                );
            }
            self.notice = Some(line.clone());
            self.logged_notice = Some(line);
        }
        if self.notice != self.logged_notice {
            if let Some(n) = &self.notice {
                self.console.push(Level::Info, "notice", n);
            }
            self.logged_notice = self.notice.clone();
        }
        let mut p = self.patch_console();
        if finished {
            p.extend(self.patch_activity());
            p.insert("status", self.status_html());
        }
        (!p.is_empty()).then_some(p)
    }

    /// What changed in the bottom panel: its tabs, the pane shown, new console rows.
    pub fn patch_console(&mut self) -> Patch {
        let mut p = Patch::new();
        if let Some(c) = self.console.patch() {
            p.insert("@console", c);
            p.insert("bottom-tabs", self.bottom_tabs());
            p.insert(
                "@bottom",
                match self.bottom {
                    Bottom::Info => "info",
                    Bottom::Console => "console",
                }
                .into(),
            );
        }
        p
    }

    fn bottom_tabs(&self) -> String {
        pw_ui::console::tabs(
            self.bottom == Bottom::Console,
            self.console.errors(),
            !self.jobs.is_empty(),
        )
    }

    /// Switch the bottom panel to Information or Console.
    pub fn set_bottom(&mut self, tab: &str) -> Patch {
        self.bottom = if tab == "console" {
            Bottom::Console
        } else {
            Bottom::Info
        };
        let mut p = Patch::new();
        p.insert("bottom-tabs", self.bottom_tabs());
        p.insert(
            "@bottom",
            if self.bottom == Bottom::Console {
                "console"
            } else {
                "info"
            }
            .into(),
        );
        p
    }

    /// The whole bottom panel (a page load).
    pub fn patch_console_all(&mut self) -> Patch {
        self.console.redraw();
        let mut p = self.patch_console();
        p.extend(self.set_bottom(if self.bottom == Bottom::Console {
            "console"
        } else {
            "info"
        }));
        p
    }

    /// Whether a code tab holds unsaved changes (switching Work Space would lose them).
    pub fn unsaved(&self) -> Option<&Path> {
        self.code_tabs
            .iter()
            .find(|t| t.dirty)
            .map(|t| t.path.as_path())
    }

    /// Block (or unblock) every direction into System `id`: no other System calls it in their
    /// isolated builds. Directions into an External System are left alone.
    pub fn block_callers(&mut self, id: &str, block: bool) -> Patch {
        let keys: Vec<String> = match self.doc.as_ref() {
            Some(d) => pw_isolate::crossings(&d.acf, &self.loaded.registry)
                .iter()
                .filter(|(_, p, _, _)| p == id)
                .map(|(s, _, c, _)| pw_isolate::direction_key(s, c))
                .filter(|k| {
                    !pw_isolate::session::external_direction(&d.acf, &self.loaded.registry, k)
                })
                .collect(),
            None => vec![],
        };
        for k in keys {
            self.draft_policies
                .insert(k, if block { "block" } else { "pass" }.to_owned());
        }
        self.patch_selection()
    }

    /// The page patch that shows `html` as a context menu at `(x, y)`: page CSS px for
    /// `space` `page`, the render window's client px for `render` (`@menu`, read by the glue).
    pub fn menu_patch(html: &str, x: f32, y: f32, space: &str) -> Patch {
        let mut p = Patch::new();
        p.insert(
            "@menu",
            json!({ "html": html, "x": x, "y": y, "space": space }).to_string(),
        );
        p
    }

    /// Select `id` and show one of its Block Details tabs.
    pub fn show_block(&mut self, id: &str, tab: Tab) -> Patch {
        let mut p = self.select_with(id, false);
        self.details_tab = tab;
        p.insert("details", self.details_html());
        p
    }

    /// Open or close a Connections group or an inline row.
    pub fn toggle_link(&mut self, key: &str) -> Patch {
        if !self.link_toggled.remove(key) {
            self.link_toggled.insert(key.to_owned());
        }
        let mut p = Patch::new();
        p.insert("details", self.details_html());
        p
    }

    /// Filter one Connections group: patches only its rows, so the filter keeps focus.
    pub fn filter_links(&mut self, key: &str, query: &str) -> Patch {
        if query.trim().is_empty() {
            self.link_filters.remove(key);
        } else {
            self.link_filters.insert(key.to_owned(), query.to_owned());
        }
        let mut p = Patch::new();
        let Some(d) = self.doc.as_ref() else {
            return p;
        };
        let Some(id) = d.selected.as_deref() else {
            return p;
        };
        let Some(panel) = self.details_panel(id) else {
            return p;
        };
        let (bodies, row_actions, titles) = self.inline_bodies(&d.acf, id);
        let rows = self.function_rows(&d.acf);
        let links = pw_ui::details::LinkState {
            toggled: Some(&self.link_toggled),
            filters: Some(&self.link_filters),
            bodies: Some(&bodies),
            actions: Some(&row_actions),
            titles: Some(&titles),
            rows: Some(&rows),
        };
        if let Some((dom, html)) = pw_ui::details::group_body(&panel, &links, key) {
            // One element of the page (`@fragment`): the group's rows, not its filter box.
            p.insert(
                "@fragment",
                serde_json::json!({ "id": dom, "html": html }).to_string(),
            );
        }
        p
    }

    pub fn set_profile(&mut self, id: &str) -> Patch {
        if !self.loaded.profiles.iter().any(|p| p.id == id) {
            return Patch::new();
        }
        if let Some(d) = self.doc.as_mut() {
            d.profile = id.to_owned();
            d.focus = None;
            d.exploded.clear();
            d.canvas.clear();
        }
        self.graph_view = self
            .profile()
            .and_then(|p| self.host.render_plugin(&p.profile.plugin));
        self.overlays_sent = None;
        let path = self.doc.as_ref().map(|d| d.path.clone());
        let mut p = match path {
            Some(path) => {
                self.push_view(ViewSlot::Graph, pw_render::Push::Open { path: &path })
                    .1
            }
            None => Patch::new(),
        };
        p.extend(self.patch_all());
        p
    }

    pub fn search(&mut self, query: &str) -> Patch {
        self.query = query.to_owned();
        let mut p = Patch::new();
        p.insert("left", self.left_body());
        p
    }

    pub fn explorer_search(&mut self, query: &str) -> Patch {
        self.explorer_query = query.to_owned();
        let mut p = Patch::new();
        p.insert("left", self.left_body());
        p
    }

    pub fn toggle_dir(&mut self, path: &Path) -> Patch {
        if !self.explorer_open.remove(path) {
            self.explorer_open.insert(path.to_path_buf());
        }
        let mut p = Patch::new();
        p.insert("left", self.left_body());
        p
    }

    /// Open a file from the Explorer or Concepts: ACF files render; anything else opens in a
    /// code tab (Nif Kit's shared text editor).
    pub fn open_path(&mut self, path: &Path) -> Patch {
        // The Work Space definition opens as its view (ADR 0018 amendment 1) unless a default
        // view is set for it (Open with → Text edits the file itself).
        if pw_store::workspace::is_definition(path)
            && pw_store::prefs::load().default_view(path).is_none()
        {
            self.explorer_selected = None;
            self.notice = None;
            return match self.open_in(path, None, false) {
                Ok(p) => p,
                Err(e) => {
                    self.last_error = Some(e);
                    self.patch_selection()
                }
            };
        }
        // The best view registered for the file's type: one drawing through render profiles
        // (ACFs) opens in the render window — as plain text when no profile admits it — and
        // anything else in the text viewer (ADR 0017).
        let view = self
            .view_for(path)
            .filter(|v| v.accepts == pw_host::Accepts::Profiles);
        if let Some(v) = view {
            self.explorer_selected = None;
            self.notice = None;
            return match self.open_in(path, Some(&v.id), false) {
                Ok(p) => p,
                Err(e) => {
                    self.last_error = Some(e);
                    self.patch_selection()
                }
            };
        }
        self.open_code(path)
    }

    /// Open (or switch to) a code tab for a non-ACF file.
    pub fn open_code(&mut self, path: &Path) -> Patch {
        self.open_code_with(path, None)
    }

    /// Open a code tab; `draft`: unsaved text carried from another window, shown over the
    /// file's text (the tab opens dirty).
    pub fn open_code_with(&mut self, path: &Path, draft: Option<String>) -> Patch {
        self.explorer_selected = Some(path.to_path_buf());
        if self.code_tabs.iter().any(|t| t.path == path) {
            return self.activate_tab(Some(path));
        }
        let file = match pw_store::files::read_file(&self.ws, path) {
            Ok(f) => f,
            Err(e) => {
                self.last_error = Some(e);
                let mut p = Patch::new();
                p.insert("left", self.left_body());
                p.insert("status", self.status_html());
                return p;
            }
        };
        let mut open = json!({
            "action": "open",
            "id": path,
            "source": file.text,
            "language": pw_ui::editor::language(path),
            "readOnly": file.read_only,
        });
        // Pending influence proposals on this file (ADR 0022): the person's own are shown as the
        // tab's draft over the real text (their projection; the file is unchanged until applied),
        // and every one is counted in the status line.
        let (own, pending) = self.pending_on(path, &file.text);
        // A local unsaved draft is over the file itself; the person's proposals are over it
        // only when shown.
        let shown = match (&draft, &own) {
            (None, Some(o)) if !file.read_only => o.clone(),
            _ => file.text.clone(),
        };
        // Others' pending proposals, marked over the text shown (a local draft has moved it).
        if draft.is_none() {
            open["pending"] = json!(self.others_on(path, &file.text));
        }
        let draft = draft.or(own);
        if let Some(d) = draft.filter(|_| !file.read_only) {
            open["draft"] = json!(d);
        }
        if let Some(tokens) = self.highlight(path, &file.text) {
            open["tokens"] = tokens;
        }
        self.code_tabs.push(CodeTab {
            path: path.to_path_buf(),
            root: file.root,
            rel: file.rel,
            read_only: file.read_only,
            base: file.base,
            shown,
            dirty: false,
        });
        self.active_code = Some(path.to_path_buf());
        self.last_error = None;
        self.notice = (pending > 0).then(|| {
            format!(
                "{pending} pending influence proposal(s) on this file: the AI reads them; apply them to write the file"
            )
        });
        let mut p = self
            .push_view(ViewSlot::Text, pw_render::Push::Open { path })
            .1;
        p.extend(self.patch_center(vec![open, json!({ "action": "show", "id": path })]));
        p.insert("left", self.left_body());
        p
    }

    /// Tear a tab out (`None`: the render window's ACF): write its ticket and wait for the new
    /// window to acknowledge it. The caller starts the window. The tab stays until then.
    pub fn tear_out(
        &mut self,
        path: Option<&Path>,
        draft: Option<String>,
        to: Option<u32>,
    ) -> Result<PathBuf, String> {
        use crate::transfer::{self, Ticket};
        if self.outgoing.len() >= transfer::MAX_PENDING {
            return Err("too many tabs are moving to new windows; try again shortly".into());
        }
        if self
            .outgoing
            .iter()
            .any(|(_, t, _)| (t.kind == "acf" && path.is_none()) || Some(t.path.as_path()) == path)
        {
            return Err("this tab is already moving to a new window".into());
        }
        let root = self.roots.first().ok_or("no primary root")?.clone();
        let ticket = match path {
            None => {
                let d = self.doc.as_ref().ok_or("no ACF is open")?;
                Ticket {
                    id: transfer::new_id(),
                    kind: "acf".into(),
                    path: d.path.clone(),
                    focus: d.focus.clone(),
                    selection: d.selection.clone(),
                    draft: None,
                    to,
                    note: None,
                }
            }
            Some(p) => {
                let tab = self
                    .code_tabs
                    .iter()
                    .find(|t| t.path == p)
                    .ok_or("no such tab")?;
                Ticket {
                    id: transfer::new_id(),
                    kind: "code".into(),
                    path: p.to_path_buf(),
                    focus: None,
                    selection: vec![],
                    draft: draft.filter(|_| tab.dirty),
                    to,
                    note: None,
                }
            }
        };
        let file = transfer::write(&pw_run::plain(&root), &ticket)?;
        let name = ticket
            .path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        self.notice = Some(match to {
            Some(_) => format!("Moving {name} to the other window…"),
            None => format!("Opening {name} in a new window…"),
        });
        self.outgoing
            .push((file.clone(), ticket, std::time::Instant::now()));
        Ok(file)
    }

    /// The new window could not be started: forget the ticket; the tab stays.
    pub fn cancel_transfer(&mut self, ticket: &Path, why: String) -> Patch {
        crate::transfer::discard(ticket);
        self.outgoing.retain(|(t, _, _)| t != ticket);
        self.last_error = Some(why);
        let mut p = Patch::new();
        p.insert("status", self.status_html());
        p
    }

    /// Settle outgoing tickets: an acknowledged one closes its tab here (the document now lives
    /// in the other window); an expired one is withdrawn and the tab stays. `None`: no change.
    pub fn finish_transfers(&mut self) -> Option<Patch> {
        use crate::transfer;
        let mut done = vec![];
        let mut expired = vec![];
        for (file, t, at) in &self.outgoing {
            if transfer::ack_path(file).exists() {
                done.push((file.clone(), t.clone()));
            } else if at.elapsed() > transfer::EXPIRES {
                expired.push(file.clone());
            }
        }
        if done.is_empty() && expired.is_empty() {
            return None;
        }
        let mut editor = vec![];
        for (file, t) in &done {
            transfer::discard(file);
            if t.kind == "acf" {
                if self.doc.as_ref().is_some_and(|d| d.path == t.path) {
                    self.doc = None;
                    self.island_plan = None;
                    self.island_view = None;
                    self.island_code.clear();
                    self.membership = None;
                }
            } else if let Some(i) = self.code_tabs.iter().position(|c| c.path == t.path) {
                self.code_tabs.remove(i);
                editor.push(json!({ "action": "close", "id": t.path }));
                if self.active_code.as_deref() == Some(t.path.as_path()) {
                    self.active_code = None;
                }
            }
        }
        for file in &expired {
            transfer::discard(file);
            self.last_error =
                Some("The new window did not start in time; the tab stays here.".into());
        }
        self.outgoing
            .retain(|(f, _, _)| !done.iter().any(|(d, _)| d == f) && !expired.contains(f));
        if !done.is_empty() {
            self.notice = Some(format!(
                "Moved {} tab{} to a new window",
                done.len(),
                if done.len() == 1 { "" } else { "s" }
            ));
        }
        let mut p = self.patch_all();
        if !editor.is_empty() {
            p.insert("@editor", serde_json::Value::Array(editor).to_string());
            if self.active_code.is_none() {
                p.insert("@center", "render".into());
            }
        }
        Some(p)
    }

    /// This window was started by a tear-out: show what the ticket carries (an ACF at its level
    /// with its selection, or a code tab with its unsaved text), then acknowledge it so the
    /// source closes its tab.
    pub fn adopt_transfer(&mut self, ticket: &Path) -> Patch {
        let t = match crate::transfer::read(ticket) {
            Ok(t) => t,
            Err(e) => {
                self.last_error = Some(format!("could not adopt the moved tab: {e}"));
                return self.patch_all();
            }
        };
        let mut p = if t.kind == "acf" {
            match self.open(&t.path) {
                Ok(_) => {
                    if let Some(f) = t.focus.as_deref() {
                        self.set_focus(Some(f.to_owned()));
                    }
                    for (i, id) in t.selection.iter().enumerate() {
                        self.select_with(id, i > 0);
                    }
                    self.patch_all()
                }
                Err(e) => {
                    self.last_error = Some(e);
                    return self.patch_all();
                }
            }
        } else {
            self.open_code_with(&t.path, t.draft.clone())
        };
        match crate::transfer::acknowledge(ticket) {
            Ok(()) => {
                self.notice = Some(
                    t.note
                        .clone()
                        .unwrap_or_else(|| "Moved here from another window".into()),
                )
            }
            Err(e) => self.last_error = Some(format!("could not acknowledge the move: {e}")),
        }
        p.insert("status", self.status_html());
        p
    }

    /// Adopt the tabs other windows dropped on this one. `None`: nothing arrived.
    /// What the Ready button shows (ADR 0023 decision 9).
    fn ready_into(&self, p: &mut Patch) {
        use pw_store::influence as inf;
        let Ok((all, reviews)) = inf::stream(&self.ws) else {
            return;
        };
        let pending = inf::ready_count(&all, &reviews);
        let states = inf::review_states(&reviews);
        let last = states.last();
        p.insert(
            "ready",
            pw_ui::panels::ready_trigger(pending, last.map(|s| s.state)),
        );
        p.insert(
            "ready-status",
            pw_ui::panels::ready_status(pending, last.map(|s| (s.state, s.taken_by.as_deref()))),
        );
    }

    /// The Ready button follows the edits ACF, whichever process wrote it.
    pub fn poll_ready(&mut self) -> Option<Patch> {
        let path = pw_store::influence::edits_path(&self.ws).ok()??;
        let m = std::fs::metadata(path).ok()?;
        let seen = (m.len(), m.modified().ok()?);
        if self.ready_seen == Some(seen) {
            return None;
        }
        self.ready_seen = Some(seen);
        let mut p = Patch::new();
        self.ready_into(&mut p);
        p.extend(self.refresh_shown());
        Some(p)
    }

    pub fn set_ready_note(&mut self, note: String) -> Patch {
        self.ready_note = note;
        Patch::new()
    }

    /// Send what's pending for review: a durable request, there whether or not a session is
    /// waiting.
    pub fn ready_send(&mut self) -> Patch {
        let note = std::mem::take(&mut self.ready_note);
        let mut p = Patch::new();
        match pw_host::influence::request_review(&self.ws, Some(&note), None, &|_| true) {
            Ok(r) => {
                self.last_error = None;
                self.notice = Some(match r.covers.len() {
                    0 => "Your note is with the AI".to_owned(),
                    1 => "1 proposal sent for review".to_owned(),
                    n => format!("{n} proposals sent for review"),
                });
                p.insert("ready-form", pw_ui::panels::ready_form());
            }
            Err(e) => {
                self.ready_note = note;
                self.last_error = Some(e);
            }
        }
        self.ready_into(&mut p);
        p.insert("status", self.status_html());
        p
    }

    pub fn poll_inbox(&mut self) -> Option<Patch> {
        let root = pw_run::plain(self.roots.first()?);
        let tickets = crate::transfer::inbox(&root, std::process::id());
        if tickets.is_empty() {
            return None;
        }
        let mut p = Patch::new();
        for t in &tickets {
            let q = self.adopt_transfer(t);
            // Editor messages accumulate; fragments take the newest.
            match (p.remove("@editor"), q.get("@editor")) {
                (Some(a), Some(b)) => {
                    let mut all: Vec<serde_json::Value> =
                        serde_json::from_str(&a).unwrap_or_default();
                    all.extend(
                        serde_json::from_str::<Vec<serde_json::Value>>(b).unwrap_or_default(),
                    );
                    p.extend(q);
                    p.insert("@editor", serde_json::Value::Array(all).to_string());
                }
                (Some(a), None) => {
                    p.extend(q);
                    p.insert("@editor", a);
                }
                _ => p.extend(q),
            }
        }
        Some(p)
    }

    /// Move code tab `from` before `to` (`None`: to the front). The render tab stays first.
    pub fn reorder_tab(&mut self, from: &Path, to: Option<&Path>) -> Patch {
        if let Some(i) = self.code_tabs.iter().position(|t| t.path == from) {
            let tab = self.code_tabs.remove(i);
            let at = to
                .and_then(|to| self.code_tabs.iter().position(|t| t.path == to))
                .unwrap_or(0);
            self.code_tabs.insert(at, tab);
        }
        self.patch_center(vec![])
    }

    /// Switch the center lane to a code tab, or to the render window (`None`).
    pub fn activate_tab(&mut self, path: Option<&Path>) -> Patch {
        let path = path.filter(|p| self.code_tabs.iter().any(|t| t.path == *p));
        self.active_code = path.map(Path::to_path_buf);
        self.close_pending = None;
        if let Some(p) = path {
            self.explorer_selected = Some(p.to_path_buf());
        }
        let msg = match path {
            Some(p) => json!({ "action": "show", "id": p }),
            None => json!({ "action": "hide" }),
        };
        let mut p = match path {
            Some(file) => {
                self.push_view(ViewSlot::Text, pw_render::Push::Open { path: file })
                    .1
            }
            None => Patch::new(),
        };
        p.extend(self.patch_center(vec![msg]));
        p.insert("left", self.left_body());
        p
    }

    /// Close a code tab. A tab with unsaved changes needs a second close to discard them.
    pub fn close_tab(&mut self, path: &Path) -> Patch {
        let Some(i) = self.code_tabs.iter().position(|t| t.path == path) else {
            return Patch::new();
        };
        if self.code_tabs[i].dirty && self.close_pending.as_deref() != Some(path) {
            self.close_pending = Some(path.to_path_buf());
            self.notice = Some(format!(
                "{} has unsaved changes: save it, or close it again to discard them.",
                self.code_tabs[i].rel
            ));
            let mut p = Patch::new();
            p.insert("status", self.status_html());
            return p;
        }
        self.close_pending = None;
        self.notice = None;
        self.code_tabs.remove(i);
        let mut msgs = vec![json!({ "action": "close", "id": path })];
        if self.active_code.as_deref() == Some(path) {
            // Nif Kit tab behaviour: the neighbour to the left takes over, else the render window.
            self.active_code = i
                .checked_sub(1)
                .or((!self.code_tabs.is_empty()).then_some(0))
                .map(|j| self.code_tabs[j].path.clone());
            msgs.push(match &self.active_code {
                Some(a) => json!({ "action": "show", "id": a }),
                None => json!({ "action": "hide" }),
            });
            self.explorer_selected = self.active_code.clone();
        }
        let mut p = self.patch_center(msgs);
        p.insert("left", self.left_body());
        p
    }

    /// The editor's text changed relative to the last load or save (or changed back).
    pub fn editor_dirty(&mut self, path: &Path, dirty: bool) -> Patch {
        if crate::scripts::is_script_doc(path) {
            return self.script_doc_dirty(path, dirty);
        }
        match self.code_tabs.iter_mut().find(|t| t.path == path) {
            Some(t) if t.dirty != dirty => {
                t.dirty = dirty;
                self.patch_center(vec![])
            }
            _ => Patch::new(),
        }
    }

    /// The person's own pending code proposals on `path` that locate in `old` (the file),
    /// ascending and not overlapping (overlapping ones are left to the status line, never
    /// composed silently), and how many proposals are pending there in all.
    fn own_overlays(&self, path: &Path, old: &str) -> Result<(Vec<Overlay>, usize), String> {
        use pw_store::influence as inf;
        let all = inf::proposals(&self.ws)?;
        let fid = self.ws.acf_identity(path);
        let me = pw_host::influence::caller();
        let here: Vec<&inf::Proposal> = all
            .iter()
            .filter(|p| p.state().lifecycle == "pending" && p.current().anchor.file == fid)
            .collect();
        let mut ov: Vec<Overlay> = here
            .iter()
            .filter(|p| p.author == me && p.current().kind == "code")
            .filter_map(|p| {
                let r = p.current();
                let (s, e) = inf::assess(&r.anchor, old).located()?;
                Some(Overlay {
                    id: p.id.to_owned(),
                    revision: r.digest.clone(),
                    s,
                    e,
                    cs: s,
                    ce: e,
                    text: r.change["text"].as_str()?.to_owned(),
                })
            })
            .collect();
        ov.sort_by_key(|o| o.s);
        let mut last = 0;
        ov.retain(|o| {
            let keep = o.s >= last;
            if keep {
                last = o.e.max(o.s + 1);
            }
            keep
        });
        Ok((ov, here.len()))
    }

    /// Other people's pending code proposals on `path` that locate in `old` (the file), as spans
    /// of the text a tab shows (`old` with the person's own laid over it) in the editor's UTF-16
    /// offsets, each with who proposed what: a mark, never part of the text (ADR 0022 Editor). One
    /// that overlaps the person's own is left to the status line.
    fn others_on(&self, path: &Path, old: &str) -> Vec<serde_json::Value> {
        use pw_store::influence as inf;
        let (Ok(all), Ok((mut ov, _))) = (inf::proposals(&self.ws), self.own_overlays(path, old))
        else {
            return Vec::new();
        };
        let shown = compose(old, &mut ov);
        let fid = self.ws.acf_identity(path);
        let me = pw_host::influence::caller();
        let mut out = Vec::new();
        for p in all.iter().filter(|p| {
            p.author != me && p.state().lifecycle == "pending" && p.current().anchor.file == fid
        }) {
            let r = p.current();
            let Some((s, e)) = inf::assess(&r.anchor, old).located() else {
                continue;
            };
            if r.kind == "acf"
                || ov
                    .iter()
                    .any(|o| o.s < e.max(s + 1) && s < o.e.max(o.s + 1))
            {
                continue;
            }
            let shift: isize = ov
                .iter()
                .filter(|o| o.e <= s)
                .map(|o| (o.ce - o.cs) as isize - (o.e - o.s) as isize)
                .sum();
            let (a, b) = ((s as isize + shift) as usize, (e as isize + shift) as usize);
            let utf16 = |x: usize| shown[..x].encode_utf16().count();
            let text: String = r.change["text"]
                .as_str()
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect();
            out.push(json!({
                "from": utf16(a), "to": utf16(b), "id": p.id, "author": p.author, "text": text,
            }));
        }
        out
    }

    /// The person's own pending code proposals on `path` laid over `text` (none when none
    /// locate), and how many proposals are pending there in all.
    fn pending_on(&self, path: &Path, text: &str) -> (Option<String>, usize) {
        let Ok((mut ov, n)) = self.own_overlays(path, text) else {
            return (None, 0);
        };
        ((!ov.is_empty()).then(|| compose(text, &mut ov)), n)
    }

    /// A code tab's Save as an influence proposal, diffed against what the editor was given
    /// (`shown`). Under the file's save lock (lock order: the file, then the edits ACF), and
    /// only while the file is the one the tab opened. An edit inside or touching one of the
    /// person's shown proposals is a new revision of it (or withdraws it, when it returns the
    /// span to the file's text); an edit elsewhere is a new proposal; one spanning several is
    /// refused.
    fn propose_code_save(&mut self, i: usize, path: &Path, source: &str) -> Result<String, String> {
        use pw_store::influence as inf;
        let _lock = pw_store::mount::SaveLock::take(path)?;
        let old = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if pw_store::files::fingerprint(old.as_bytes()) != self.code_tabs[i].base {
            return Err(format!(
                "conflict: {} changed on disk since it was opened; reopen it to see the change",
                path.display()
            ));
        }
        let (mut ov, _) = self.own_overlays(path, &old)?;
        let shown = self.code_tabs[i].shown.clone();
        if !ov.is_empty() && compose(&old, &mut ov) != shown {
            if shown != old {
                return Err(format!(
                    "your pending proposals on {} changed since the tab was opened (a revision, a decision or an Apply elsewhere): reopen it",
                    path.display()
                ));
            }
            // The tab shows the file itself: the proposals sit where they are in it.
            for o in &mut ov {
                (o.cs, o.ce) = (o.s, o.e);
            }
        }
        if shown == source {
            return Ok("Nothing changed".into());
        }
        let (mut a, mut b) = inf::changed_region(shown.as_bytes(), source.as_bytes());
        while !shown.is_char_boundary(a) {
            a -= 1;
        }
        while !shown.is_char_boundary(b) {
            b += 1;
        }
        let fid = self.ws.acf_identity(path);
        let who = pw_host::influence::author();
        let sessions = pw_host::acf::sessions();
        let replacement = |x: usize, y: usize| &source[x..source.len() - (shown.len() - y)];
        let hit: Vec<&Overlay> = ov.iter().filter(|o| o.cs <= b && a <= o.ce).collect();
        let note = match hit.as_slice() {
            [] => {
                // Shown positions after a proposal laid over the file are shifted by it.
                let shift: isize = ov
                    .iter()
                    .filter(|o| o.ce < a)
                    .map(|o| (o.ce - o.cs) as isize - (o.e - o.s) as isize)
                    .sum();
                let (sa, sb) = ((a as isize - shift) as usize, (b as isize - shift) as usize);
                let anchor = inf::Anchor::code(&fid, &old, sa, sb)?;
                let (id, _) = inf::propose(
                    sessions,
                    &self.ws,
                    pw_store::changes::Actor::User,
                    &who,
                    "code",
                    anchor,
                    json!({ "text": replacement(a, b) }),
                    vec![],
                    None,
                    vec![],
                )?;
                format!("Saved as influence proposal {id} on {fid}: apply it to write the file")
            }
            [o] => {
                let (ua, ub) = (a.min(o.cs), b.max(o.ce));
                let (sa, sb) = (o.s - (o.cs - ua), o.e + (ub - o.ce));
                let text = replacement(ua, ub);
                if text == &old[sa..sb] {
                    inf::record(
                        sessions,
                        &self.ws,
                        pw_store::changes::Actor::User,
                        &o.id,
                        "supersede",
                        &who,
                        &o.revision,
                        Some("the person returned the span to the file's text"),
                        None,
                    )?;
                    format!(
                        "Back to the file's text: influence proposal {} is withdrawn",
                        o.id
                    )
                } else {
                    let anchor = inf::Anchor::code(&fid, &old, sa, sb)?;
                    inf::revise(
                        sessions,
                        &self.ws,
                        pw_store::changes::Actor::User,
                        &o.id,
                        &who,
                        &o.revision,
                        anchor,
                        json!({ "text": text }),
                    )?;
                    format!(
                        "Saved as a new revision of influence proposal {} on {fid}: apply it to write the file",
                        o.id
                    )
                }
            }
            several => {
                return Err(format!(
                    "this edit spans several of your pending proposals ({}): edit one at a time",
                    several
                        .iter()
                        .map(|o| o.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            }
        };
        self.code_tabs[i].shown = source.to_owned();
        Ok(note)
    }

    /// Save a code tab's text (the shared editor's `getSource()`, line endings preserved).
    pub fn save_file(&mut self, path: &Path, source: &str) -> Patch {
        if crate::scripts::is_script_doc(path) {
            return self.script_doc_save(path, source);
        }
        let Some(i) = self.code_tabs.iter().position(|t| t.path == path) else {
            self.last_error = Some(format!("{} is not open", path.display()));
            let mut p = Patch::new();
            p.insert("status", self.status_html());
            return p;
        };
        // Influence editing (ADR 0022 D1): the person's Save records a proposal the AI reads;
        // the file is written only when the proposal is applied.
        // A configured edits ACF that is missing is reported by the proposal path, never turned
        // into a direct write.
        if pw_store::prefs::load().influence_edits
            && self.ws.edits.is_some()
            && !self.ws.is_edits_acf(path)
        {
            let r = self.propose_code_save(i, path, source);
            let mut p = Patch::new();
            match r {
                Ok(note) => {
                    let t = &mut self.code_tabs[i];
                    t.dirty = false;
                    self.last_error = None;
                    self.notice = Some(note);
                    let pending = std::fs::read_to_string(path)
                        .map(|old| self.others_on(path, &old))
                        .unwrap_or_default();
                    p.extend(self.patch_center(vec![
                        json!({ "action": "saved", "id": path }),
                        json!({ "action": "pending", "id": path, "pending": pending }),
                    ]));
                }
                Err(e) => self.last_error = Some(e),
            }
            p.insert("status", self.status_html());
            return p;
        }
        let actor = pw_host::influence::caller();
        match pw_store::files::write_file(
            &self.ws,
            path,
            source,
            self.code_tabs[i].base,
            &[],
            &actor,
        ) {
            Ok(saved) => {
                // The person's own pending proposals on the file are not touched by a direct
                // save: say so, for them to withdraw (influence:supersede) or keep.
                let own = self
                    .own_overlays(path, source)
                    .map(|(o, _)| o.len())
                    .unwrap_or(0);
                let t = &mut self.code_tabs[i];
                t.base = saved.fingerprint;
                t.shown = source.to_owned();
                t.dirty = false;
                self.last_error = None;
                let mut notice = format!("Saved {}", t.rel);
                if own > 0 {
                    notice.push_str(&format!(
                        "; {own} pending proposal(s) of yours remain on it: withdraw them (influence:supersede) if this save replaces them"
                    ));
                }
                for n in &saved.notes {
                    notice.push_str(&format!("; {n}"));
                }
                self.notice = Some(notice);
                if self.close_pending.as_deref() == Some(path) {
                    self.close_pending = None;
                }
                let mut p = self
                    .push_view(ViewSlot::Text, pw_render::Push::Changed { path })
                    .1;
                let mut editor = vec![
                    json!({ "action": "saved", "id": path }),
                    json!({ "action": "pending", "id": path, "pending": self.others_on(path, source) }),
                ];
                if let Some(tokens) = self.highlight(path, source) {
                    editor.push(json!({ "action": "tokens", "id": path, "tokens": tokens }));
                }
                p.extend(self.patch_center(editor));
                p
            }
            Err(e) => {
                self.last_error = Some(e);
                let mut p = Patch::new();
                p.insert("status", self.status_html());
                p
            }
        }
    }

    /// Tab strip, editor bar and center mode, plus editor messages for the DOM glue.
    pub(crate) fn patch_center(&self, editor: Vec<serde_json::Value>) -> Patch {
        let mut p = Patch::new();
        let views: Vec<_> = self.code_tabs.iter().map(|t| t.view(&self.ws)).collect();
        let render = self
            .doc
            .as_ref()
            .and_then(|d| d.path.file_name())
            .map(|n| n.to_string_lossy().into_owned());
        p.insert(
            "doc-tabs",
            pw_ui::editor::tabs(
                render.as_deref(),
                self.doc.as_ref().map(|d| d.path.as_path()),
                &views,
                self.active_code.as_deref(),
            ),
        );
        let active = views
            .iter()
            .find(|v| Some(v.path.as_path()) == self.active_code.as_deref());
        p.insert(
            "editor-bar",
            active.map(pw_ui::editor::bar).unwrap_or_default(),
        );
        p.insert(
            "@center",
            if active.is_some() { "code" } else { "render" }.into(),
        );
        p.extend(self.rail_patch());
        if !editor.is_empty() {
            p.insert("@editor", serde_json::Value::Array(editor).to_string());
        }
        p.insert("status", self.status_html());
        p
    }

    pub fn set_left(&mut self, panel: LeftPanel) -> Patch {
        self.left = panel;
        let mut p = self.drawer_close();
        p.insert("rail", self.rail_html());
        p.insert("left-head", self.left_head());
        p.insert("left", self.left_body());
        p
    }

    pub fn set_tab(&mut self, tab: MainTab) -> Patch {
        let leaving = self.tab == MainTab::Scripts && tab != MainTab::Scripts;
        self.tab = tab;
        let mut p = Patch::new();
        // The Scripts tab lends itself the shared editor: give it back to the code tabs.
        if leaving {
            let msgs = self.scripts_leave();
            p.extend(self.patch_center(msgs));
        }
        p.insert("tabs", self.tabs_html());
        p.insert("tab-page", self.tab_page());
        p.insert("@tab", self.tab_kind().into());
        if tab == MainTab::Scripts {
            p.extend(self.scripts_enter());
        }
        p
    }

    /// What the page shows for the active tab: the Workspace lanes, the Scripts lanes or a page.
    fn tab_kind(&self) -> &'static str {
        match self.tab {
            MainTab::Workspace => "workspace",
            MainTab::Scripts => "scripts",
            _ => "page",
        }
    }

    /// Render-window click (already hit-tested).
    pub fn click(&mut self, picked: Option<&str>) -> Patch {
        self.click_with(picked, false)
    }

    /// What a connector pick (`edge:<k>`) stands for, as the view says.
    fn link(&self, pick: &str) -> Option<&canvas::ViewLink> {
        self.doc
            .as_ref()?
            .canvas
            .info
            .as_ref()?
            .links
            .iter()
            .find(|l| l.pick == pick)
    }

    /// Canvas click on what was picked; `additive` is Ctrl-click (toggle in the
    /// multi-selection). A node selects its block, a connector its first block, nothing clears.
    pub fn click_with(&mut self, picked: Option<&str>, additive: bool) -> Patch {
        if self.doc.is_none() {
            return Patch::new();
        }
        let id = match picked {
            Some(p) => match self.link(p) {
                Some(l) => l.ids.first().cloned(),
                None => Some(p.to_owned()),
            },
            None => None,
        };
        match id {
            Some(id) => self.select_with(&id, additive),
            None if picked.is_some() || additive => Patch::new(),
            None => {
                self.remember();
                let Some(d) = self.doc.as_mut() else {
                    return Patch::new();
                };
                d.selected = None;
                d.selection.clear();
                self.replan();
                let p = self.patch_selection();
                self.push_selection(p)
            }
        }
    }

    pub fn double_click(&mut self, picked: Option<&str>) -> Patch {
        match picked {
            Some(id) if self.shown(id).is_some() => {
                let id = id.to_owned();
                self.enter(&id)
            }
            _ => Patch::new(),
        }
    }

    // ---- canvas geometry -----------------------------------------------------------------

    pub fn camera(&self) -> Option<canvas::Camera> {
        Some(self.doc.as_ref()?.canvas.camera(self.region))
    }

    /// What the canvas picks at lane pixel `px`.
    pub fn pick(&self, px: [f32; 2]) -> Option<String> {
        let d = self.doc.as_ref()?;
        let t = self.clock.elapsed().as_secs_f32();
        d.canvas.pick(self.region, px, t).map(str::to_owned)
    }

    // ---- fragments ------------------------------------------------------------------------

    pub fn patch_all(&self) -> Patch {
        let mut p = self.patch_selection();
        p.extend(self.patch_activity());
        p.extend(self.patch_center(vec![]));
        p.insert("workspace", self.workspace_html());
        p.insert("tabs", self.tabs_html());
        p.insert("rail", self.rail_html());
        p.insert("left-head", self.left_head());
        p.insert("left", self.left_body());
        p.insert(
            "tree-head",
            pw_ui::tree::header(&self.tree_query, self.tree_full),
        );
        p.insert("tab-page", self.tab_page());
        p.insert("@tab", self.tab_kind().into());
        p.extend(self.patch_prefs());
        if self.tab == MainTab::Scripts {
            p.extend(self.patch_scripts());
        }
        p
    }

    /// Everything that depends on selection or focus.
    pub fn patch_selection(&self) -> Patch {
        let mut p = Patch::new();
        p.insert("tree", self.tree_html());
        p.insert("details", self.details_html());
        p.insert("info", self.info_html());
        p.insert("toolbar", self.toolbar_html());
        if self.drawer {
            p.insert("drawer-rows", self.drawer_rows_html());
        }
        p.insert("status", self.status_html());
        p.insert("problems", self.problems_html());
        p.insert("problem-count", self.problem_count());
        self.ready_into(&mut p);
        p.insert("ready-form", pw_ui::panels::ready_form());
        if matches!(self.left, LeftPanel::Profiles | LeftPanel::Isolation) {
            p.insert("left", self.left_body());
        }
        p
    }

    fn workspace_html(&self) -> String {
        let name = &self.ws.name;
        let roots: Vec<_> = self
            .ws
            .roots
            .iter()
            .map(|r| esc(&format!("{} ({:?}) {}", r.name, r.role, r.path.display())))
            .collect();
        format!(
            r#"<span class="ws-name" title="{}">{}</span>"#,
            roots.join("\n"),
            esc(name)
        )
    }

    fn tabs_html(&self) -> String {
        [
            (MainTab::Workspace, "Workspace", "workspace"),
            (MainTab::Scripts, "Scripts", "scripts"),
            (MainTab::Plugins, "Plugins", "plugins"),
            (MainTab::Settings, "Settings", "settings"),
        ]
        .iter()
        .map(|(t, label, id)| {
            let badge = if *t == MainTab::Plugins {
                format!(
                    r#"<span class="tab-count">{}</span>"#,
                    self.loaded.plugins.len()
                )
            } else {
                String::new()
            };
            format!(
                r#"<button class="tab{}" role="tab" aria-selected="{}" {}>{label}{badge}</button>"#,
                if *t == self.tab { " active" } else { "" },
                *t == self.tab,
                cmd("main_tab", json!({ "tab": id }))
            )
        })
        .collect()
    }

    fn rail_html(&self) -> String {
        [
            (LeftPanel::Explorer, Icon::Folder, "Explorer", "explorer"),
            (
                LeftPanel::Concepts,
                Icon::Graph,
                "Concepts (ACF files)",
                "concepts",
            ),
            (LeftPanel::Types, Icon::Blocks, "Block types", "types"),
            (
                LeftPanel::Profiles,
                Icon::Layers,
                "Render profiles",
                "profiles",
            ),
            (
                LeftPanel::Isolation,
                Icon::Isolate,
                "Isolation",
                "isolation",
            ),
            (
                LeftPanel::Runs,
                Icon::Play,
                "Runs: tests, fuzzing, ZAP, faults",
                "runs",
            ),
        ]
        .iter()
        .map(|(p, ic, title, id)| {
            format!(
                r#"<button class="rail-btn{}" title="{title}" {}>{}</button>"#,
                if *p == self.left { " active" } else { "" },
                cmd("left_panel", json!({ "panel": id })),
                icon(*ic, 20),
            )
        })
        .collect()
    }

    fn left_head(&self) -> String {
        match self.left {
            LeftPanel::Explorer => format!(
                r#"<input class="search" placeholder="Search files and folders" value="{}" data-input-cmd="explorer_search">"#,
                esc(&self.explorer_query)
            ),
            LeftPanel::Concepts => format!(
                r#"<input class="search" placeholder="Filter ACF files" value="{}" data-input-cmd="search_files">"#,
                esc(&self.query)
            ),
            LeftPanel::Types => r#"<div class="lane-title">Block types</div>"#.into(),
            LeftPanel::Profiles => r#"<div class="lane-title">Render profiles</div>"#.into(),
            LeftPanel::Isolation => r#"<div class="lane-title">Isolation</div>"#.into(),
            LeftPanel::Runs => r#"<div class="lane-title">Runs</div>"#.into(),
        }
    }

    pub fn left_body(&self) -> String {
        match self.left {
            LeftPanel::Explorer => {
                let active = self
                    .explorer_selected
                    .as_deref()
                    .or(self.doc.as_ref().map(|d| d.path.as_path()));
                if self.explorer_query.trim().is_empty() {
                    pw_ui::explorer::render(
                        &explorer_groups(&self.ws),
                        &self.explorer_roots,
                        &self.explorer_open,
                        active,
                    )
                } else {
                    // The same bounded Work Space search as `patchwork search --paths-only`.
                    let mut q = pw_store::search::Query::new(&self.explorer_query);
                    q.content = false;
                    q.max_hits = pw_ui::explorer::MAX_HITS;
                    let r = pw_store::search::search(&self.ws, &q);
                    let hits: Vec<(PathBuf, String)> = r
                        .hits
                        .iter()
                        .filter_map(|h| {
                            let root = self.ws.root(&h.root)?;
                            let label = match root.role {
                                Role::Primary => h.path.clone(),
                                Role::Reference => format!("{}/{}", root.id, h.path),
                            };
                            Some((root.path.join(&h.path), label))
                        })
                        .collect();
                    pw_ui::explorer::render_search(&hits, r.truncated, active)
                }
            }
            LeftPanel::Runs => self.runs_html(),
            LeftPanel::Isolation => {
                let sessions = self
                    .doc
                    .as_ref()
                    .map(|d| pw_isolate::session::sessions(&d.acf))
                    .unwrap_or_default();
                pw_ui::isolation::render(
                    self.doc.as_ref().map(|d| &**d.acf),
                    &self.loaded.registry,
                    self.island_plan.as_ref(),
                    self.iso_mode,
                    &self.island_code,
                    &pw_ui::isolation::SessionPanel {
                        sessions: &sessions,
                        active: self.active_session.as_deref(),
                        policies: &self.draft_policies,
                        running: self.running,
                    },
                )
            }
            LeftPanel::Concepts => pw_ui::files::render(
                &self.files,
                self.files_truncated,
                &self.query,
                self.doc.as_ref().map(|d| d.path.as_path()),
            ),
            LeftPanel::Types => pw_ui::panels::block_types(&self.loaded),
            LeftPanel::Profiles => match &self.doc {
                Some(d) => pw_ui::panels::render_profiles(
                    &self.loaded.admissions(&d.acf).0,
                    Some(&d.profile),
                ),
                None => pw_ui::panels::render_profiles(&[], None),
            },
        }
    }

    /// The Plugins, Scripts and Settings pages (`settings.rs`).
    pub(crate) fn tab_page(&self) -> String {
        match self.tab {
            MainTab::Workspace => String::new(),
            MainTab::Plugins => self.plugins_page(),
            // The Scripts tab has its own lanes (`patch_scripts`).
            MainTab::Scripts => String::new(),
            MainTab::Settings => self.settings_page(),
        }
    }

    fn tree_html(&self) -> String {
        match &self.doc {
            None => format!(
                r#"<div class="import-zone"><div class="import-icon">{}</div><div class="import-title">Open an ACF</div><div class="import-text">Pick an <code>.acf</code> file in the explorer.</div></div>"#,
                icon(Icon::Folder, 32)
            ),
            Some(d) => {
                // A tag filter is a search term, so it narrows a search already typed.
                let search = match &self.tree_tag {
                    Some(tag) => format!("{} tag:={tag}", self.tree_query),
                    None => self.tree_query.clone(),
                };
                let req = pw_render::panel::PanelRequest::Tree {
                    expanded: d.expanded.iter().cloned().collect(),
                    search,
                    full: self.tree_full,
                };
                match self.panel(&req) {
                    Some(pw_render::panel::Panel::Tree(t)) => pw_ui::tree::render(
                        &t,
                        d.selected.as_deref(),
                        self.tree_full,
                        self.tree_tag.as_deref(),
                    ),
                    _ => r#"<div class="panel-empty">The view of this file fills no tree.</div>"#
                        .into(),
                }
            }
        }
    }

    fn details_html(&self) -> String {
        match &self.doc {
            None => {
                r#"<div class="panel-empty">Select a block to inspect its details.</div>"#.into()
            }
            Some(d) => {
                let panel = d.selected.as_deref().and_then(|id| self.details_panel(id));
                let here = d.selected.as_deref().and_then(|id| {
                    let ids = pw_isolate::island(&d.acf, &self.loaded.registry, &[id]);
                    let mine: Vec<&Diagnostic> = d
                        .problems
                        .iter()
                        .filter(|p| p.subject == id || ids.contains(&p.subject))
                        .collect();
                    (!mine.is_empty())
                        .then(|| (mine.len(), pw_ui::runs::workspace_problems(&d.acf, &mine)))
                });
                let errors = d
                    .selected
                    .as_deref()
                    .zip(self.run.as_ref())
                    .and_then(|(id, run)| {
                        let ids: std::collections::BTreeSet<String> =
                            pw_isolate::island(&d.acf, &self.loaded.registry, &[id])
                                .into_iter()
                                .collect();
                        let root = self
                            .roots
                            .first()
                            .map(|r| pw_run::plain(r))
                            .unwrap_or_default();
                        let stale: Vec<String> = self
                            .stale
                            .iter()
                            .filter(|s| ids.contains(*s))
                            .cloned()
                            .collect();
                        pw_ui::runs::errors_tab(&d.acf, run, id, &ids, &root)
                            .map(|(n, html)| (n, pw_ui::runs::stale_notice(&d.acf, &stale) + &html))
                    });
                let errors = match (here, errors) {
                    (None, e) => e,
                    (Some(h), None) => Some(h),
                    (Some((a, h)), Some((b, e))) => Some((a + b, h + &e)),
                };
                let calls = d
                    .selected
                    .as_deref()
                    .and_then(|id| self.calls_html(&d.acf, id));
                let testing = d
                    .selected
                    .as_deref()
                    .map(|id| self.testing_html(&d.acf, id))
                    .unwrap_or_default();
                let changes = d
                    .selected
                    .as_deref()
                    .map(|id| {
                        let inside = pw_isolate::island(&d.acf, &self.loaded.registry, &[id]);
                        let now = std::time::Instant::now();
                        let events: Vec<(f32, &pw_isolate::code::Touch)> = self
                            .activity
                            .iter()
                            .rev()
                            .filter(|e| inside.contains(&e.touch.block))
                            .map(|e| (now.saturating_duration_since(e.at).as_secs_f32(), &e.touch))
                            .collect();
                        let root = self
                            .roots
                            .first()
                            .map(|r| pw_run::plain(r))
                            .unwrap_or_default();
                        let html = pw_ui::activity::changes(&d.acf, &events, &root, 30);
                        (events.len().min(30), html)
                    })
                    .filter(|(n, _)| *n > 0);
                let context = d
                    .selected
                    .as_deref()
                    .map(|id| self.context_html(id))
                    .unwrap_or_default();
                let definition = d
                    .selected
                    .as_deref()
                    .map(|id| self.definition_html(&d.acf, id))
                    .unwrap_or_default();
                let actions = definition + &context + &testing;
                let (bodies, row_actions, titles) = d
                    .selected
                    .as_deref()
                    .map(|id| self.inline_bodies(&d.acf, id))
                    .unwrap_or_default();
                let rows = self.function_rows(&d.acf);
                let scripts = self.block_scripts_html();
                pw_ui::details::render(
                    panel.as_ref(),
                    self.details_tab,
                    &pw_ui::details::Extras {
                        actions: &actions,
                        scripts: &scripts,
                        calls: calls.as_deref(),
                        changes: changes.as_ref().map(|(n, h)| (*n, h.as_str())),
                        errors: errors.as_ref().map(|(n, h)| (*n, h.as_str())),
                        links: pw_ui::details::LinkState {
                            toggled: Some(&self.link_toggled),
                            filters: Some(&self.link_filters),
                            bodies: Some(&bodies),
                            actions: Some(&row_actions),
                            titles: Some(&titles),
                            rows: Some(&rows),
                        },
                    },
                )
            }
        }
    }

    fn info_html(&self) -> String {
        let d = self.doc.as_ref();
        let mut html = pw_ui::panels::info(
            d.map(|d| &**d.acf),
            &self.loaded.registry,
            d.and_then(|d| d.canvas.info.as_ref()),
            d.map_or("", |d| d.profile.as_str()),
            d.and_then(|d| d.selected.as_deref()),
        );
        if let Some(p) = &self.island_plan {
            let sum =
                |f: fn(&pw_isolate::IslandPlan) -> usize| p.islands.iter().map(f).sum::<usize>();
            html.push_str(&format!(
                r#" · <span class="iso-sum">{} island{} · <span class="iso-in-t">{} inbound</span> · <span class="iso-out-t">{} outbound</span></span>"#,
                p.islands.len(),
                if p.islands.len() == 1 { "" } else { "s" },
                sum(|i| i.inbound.len()),
                sum(|i| i.outbound.len()),
            ));
        }
        html
    }

    fn toolbar_html(&self) -> String {
        let back = self.doc.as_ref().is_some_and(|d| !d.back.is_empty());
        let tools: String = self
            .doc
            .as_ref()
            .and_then(|d| d.canvas.info.as_ref())
            .map(|i| i.tools.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|t| {
                format!(
                    r#"<button class="tool tool-text{}" {}>{}</button>"#,
                    if t.active || (t.drawer && self.drawer) {
                        " active"
                    } else {
                        ""
                    },
                    cmd("view_tool", json!({ "id": t.id })),
                    esc(&t.label),
                )
            })
            .collect();
        let tools = if tools.is_empty() {
            tools
        } else {
            format!(r#"<span class="tool-sep"></span>{tools}"#)
        };
        format!(
            r#"<button class="tool" title="Back (Backspace)" {}{}>{}</button><button class="tool" title="Fit view (Home)" {}>{}</button><span class="tool-sep"></span><span class="tool-label">{}</span>{tools}"#,
            cmd("go_back", json!({})),
            if back { "" } else { " disabled" },
            icon(Icon::Back, 16),
            cmd("fit_view", json!({})),
            icon(Icon::Fit, 16),
            self.doc
                .as_ref()
                .map(|d| esc(&d.profile))
                .unwrap_or_default()
        )
    }

    pub fn status_html(&self) -> String {
        if self.running {
            return format!(
                r#"<span class="run-live">{} {}</span>"#,
                icon(Icon::Play, 12),
                esc(self.run_log.last().map_or("Running…", String::as_str))
            );
        }
        if let Some(e) = &self.last_error {
            return format!(r#"<span class="warn">{}</span>"#, esc(e));
        }
        if let Some(n) = &self.notice {
            return esc(n);
        }
        let d = self.doc.as_ref();
        pw_ui::panels::status(
            d.map(|d| d.path.as_path()),
            d.map_or(0, |d| d.problems.len()),
        )
    }

    /// The Warnings dropdown's sources: plugin packs, the open ACF's own rules, and its code
    /// mapping. `(key, label, diagnostics)`.
    fn warning_groups(&self) -> Vec<(&'static str, String, Vec<Diagnostic>)> {
        let mut out = vec![
            // Plugin data, and the host's: native code waiting for the user, not built, failed.
            (
                "plugins",
                "Plugins".to_owned(),
                self.loaded
                    .diagnostics
                    .iter()
                    .chain(&self.host.diagnostics)
                    .cloned()
                    .collect(),
            ),
            (
                "views",
                "Render plugins".to_owned(),
                self.view_problems.clone(),
            ),
            (
                "environment",
                "Environment".to_owned(),
                (self.environment.lock().ok())
                    .and_then(|r| r.as_ref().map(|r| r.findings.clone()))
                    .unwrap_or_default(),
            ),
        ];
        if let Some(d) = &self.doc {
            let file = d
                .path
                .file_name()
                .map_or_else(String::new, |f| f.to_string_lossy().into_owned());
            let (acf, code): (Vec<Diagnostic>, Vec<Diagnostic>) = d
                .problems
                .iter()
                .cloned()
                .partition(|p| p.rule.starts_with("acf.") || p.rule.starts_with("block."));
            out.push(("acf", format!("Active ACF · {file}"), acf));
            out.push(("code", format!("Code mapping · {file}"), code));
            out.push((
                "baseline",
                format!("Endpoint baseline · {file}"),
                self.baseline_notes.clone(),
            ));
        }
        out
    }

    fn fingerprint(label: &str, items: &[Diagnostic]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        label.hash(&mut h);
        for d in items {
            (d.rule, &d.subject, &d.message).hash(&mut h);
        }
        h.finish()
    }

    /// Groups with content the user has not dismissed.
    fn shown_warning_groups(&self) -> Vec<(&'static str, String, Vec<Diagnostic>)> {
        self.warning_groups()
            .into_iter()
            .filter(|(key, label, items)| {
                !items.is_empty()
                    && self.dismissed_warnings.get(*key) != Some(&Self::fingerprint(label, items))
            })
            .collect()
    }

    /// Keep the status line's latest error as a recent error until dismissed.
    fn sync_reports(&self) {
        let Some(e) = &self.last_error else {
            return;
        };
        if self.last_reported.borrow().as_ref() == Some(e) {
            return;
        }
        *self.last_reported.borrow_mut() = Some(e.clone());
        let mut r = self.reports.borrow_mut();
        r.insert(0, (std::time::Instant::now(), e.clone()));
        r.truncate(MAX_REPORTS);
    }

    fn problems_html(&self) -> String {
        self.sync_reports();
        let shown = self.shown_warning_groups();
        let groups: Vec<pw_ui::panels::WarningGroup> = shown
            .iter()
            .map(|(key, label, items)| pw_ui::panels::WarningGroup {
                key,
                label: label.clone(),
                items,
            })
            .collect();
        let reports = self.reports.borrow();
        let reports: Vec<pw_ui::panels::Report> = reports
            .iter()
            .map(|(at, text)| pw_ui::panels::Report {
                text,
                when: match at.elapsed().as_secs() {
                    s if s < 60 => "just now".to_owned(),
                    s if s < 3600 => format!("{} min ago", s / 60),
                    s => format!("{} h ago", s / 3600),
                },
            })
            .collect();
        pw_ui::panels::warnings(&groups, &reports)
    }

    fn problem_count(&self) -> String {
        self.sync_reports();
        let warnings = self
            .shown_warning_groups()
            .iter()
            .map(|(_, _, items)| items.len())
            .sum();
        pw_ui::panels::warnings_trigger(warnings, self.reports.borrow().len())
    }

    /// Dismiss a Warnings group (`@all`, `@reports` or a group key) until its content changes.
    pub fn dismiss_warnings(&mut self, group: &str) -> Patch {
        if group == "@all" || group == "@reports" {
            self.reports.borrow_mut().clear();
        }
        for (key, label, items) in self.warning_groups() {
            if group == "@all" || group == key {
                self.dismissed_warnings
                    .insert(key.to_owned(), Self::fingerprint(&label, &items));
            }
        }
        let mut p = Patch::new();
        p.insert("problems", self.problems_html());
        p.insert("problem-count", self.problem_count());
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pw_render::panel::{
        DetailsPanel, Entry, Field, GroupRow, LinkGroup, Panel, PanelRequest, TreePanel, TreeRow,
    };

    /// A stand-in for a render plugin the Work Space's profiles name. PatchWork never links a
    /// plugin's code (the plugins test themselves in their own repository: the `acf` plugin's
    /// graph engine projects, lays out and draws); its tests register stand-ins under the same
    /// ids that speak the canvas protocol with the least projection the session needs: a
    /// level's nodes are the blocks of the profile's node rules under the focus's `enter` link
    /// (the top: those no `enter` link reaches), on a grid, one picking disc each, no edges.
    struct StandIn {
        id: &'static str,
        acf: Option<Document>,
        profile: Option<pw_plugins::render::RenderProfile>,
        registry: Option<pw_core::registry::Registry>,
        focus: Option<String>,
        expanded: Vec<String>,
        pending: Option<canvas::Update>,
    }

    impl StandIn {
        fn new(id: &'static str) -> StandIn {
            StandIn {
                id,
                acf: None,
                profile: None,
                registry: None,
                focus: None,
                expanded: vec![],
                pending: None,
            }
        }

        /// The `enter` targets of `id` under the profile, if it is a node.
        fn enter(&self, id: &str) -> Option<Vec<String>> {
            let (acf, profile, reg) = (
                self.acf.as_ref()?,
                self.profile.as_ref()?,
                self.registry.as_ref()?,
            );
            let b = acf.blocks().find(|b| b.id == id)?;
            let rule = profile
                .nodes
                .iter()
                .find(|r| reg.matches_block(b.ty, b.template, &r.ty))?;
            Some(
                rule.enter
                    .as_ref()
                    .and_then(|l| b.links.get(l))
                    .map(|t| t.to_vec())
                    .unwrap_or_default(),
            )
        }

        fn level(&self) -> Vec<String> {
            let Some(acf) = &self.acf else { return vec![] };
            match &self.focus {
                Some(f) => self.enter(f).unwrap_or_default(),
                None => {
                    let reached: HashSet<String> = acf
                        .blocks()
                        .flat_map(|b| self.enter(b.id).unwrap_or_default())
                        .collect();
                    acf.blocks()
                        .filter(|b| self.enter(b.id).is_some() && !reached.contains(b.id))
                        .map(|b| b.id.to_owned())
                        .collect()
                }
            }
        }

        fn draw(&mut self) {
            let Some(acf) = &self.acf else { return };
            let ids = self.level();
            let label = |id: &str| {
                acf.blocks()
                    .find(|b| b.id == id)
                    .map_or(id, pw_ui::label)
                    .to_owned()
            };
            let nodes: Vec<canvas::ViewNode> = ids
                .iter()
                .map(|id| canvas::ViewNode {
                    id: id.clone(),
                    label: label(id),
                    container: self.enter(id).is_some_and(|t| !t.is_empty()),
                    context: false,
                    parent: None,
                })
                .collect();
            let groups = ids
                .iter()
                .enumerate()
                .map(|(i, id)| canvas::Group {
                    id: id.clone(),
                    z: 0,
                    items: vec![canvas::Item::from(canvas::Shape::Disc {
                        at: i as u32,
                        r: canvas::Len::px(20.0),
                        color: [1.0; 4],
                    })
                    .pick(id.clone())],
                })
                .collect();
            let mut breadcrumb = vec![];
            let mut cur = self.focus.clone();
            while let Some(c) = cur.take() {
                if breadcrumb.len() > acf.len() {
                    break;
                }
                breadcrumb.insert(0, c.clone());
                cur = acf
                    .blocks()
                    .find(|b| self.enter(b.id).is_some_and(|t| t.contains(&c)))
                    .map(|b| b.id.to_owned());
            }
            self.pending = Some(canvas::Update {
                list: Some(canvas::List {
                    anchors: vec![canvas::Radius::default(); ids.len()],
                    groups,
                }),
                positions: Some(
                    (0..ids.len())
                        .map(|i| [(i % 8) as f32 * 120.0, (i / 8) as f32 * 120.0])
                        .collect(),
                ),
                fit: true,
                live: Some(false),
                view: Some(canvas::ViewInfo {
                    focus: self.focus.clone(),
                    expanded: self.expanded.clone(),
                    breadcrumb,
                    labels: vec![],
                    nodes,
                    links: vec![],
                    cut: 0,
                    tools: vec![],
                    jumps: None,
                }),
                ..Default::default()
            });
        }
    }

    impl pw_render::RenderPlugin for StandIn {
        fn id(&self) -> &'static str {
            self.id
        }

        fn push(&mut self, push: &pw_render::Push, core: &mut dyn pw_render::RenderCore) -> bool {
            match push {
                pw_render::Push::Open { path } | pw_render::Push::Changed { path } => {
                    let ctx = core.view_context();
                    let Ok(loaded) = core.session() else {
                        return false;
                    };
                    let Ok(acf) = std::fs::read(path)
                        .map_err(|e| e.to_string())
                        .and_then(|b| {
                            pw_core::encoding::read_document(&b, &loaded.registry)
                                .map_err(|e| e.to_string())
                        })
                    else {
                        return false;
                    };
                    self.profile = loaded
                        .profiles
                        .iter()
                        .find(|p| Some(&p.id) == ctx.profile.as_ref())
                        .map(|p| p.profile.clone());
                    self.registry = Some(loaded.registry.clone());
                    if matches!(push, pw_render::Push::Open { .. }) {
                        self.focus = None;
                        self.expanded.clear();
                    }
                    self.acf = Some(acf);
                    self.draw();
                }
                pw_render::Push::Place { focus, expanded } => {
                    // A focus that is not a level of this profile is the top.
                    self.focus = focus
                        .map(str::to_owned)
                        .filter(|f| self.enter(f).is_some_and(|t| !t.is_empty()));
                    self.expanded = expanded.to_vec();
                    self.draw();
                }
                pw_render::Push::Command {
                    name: "reveal",
                    id: Some(id),
                } => {
                    let is_node = self.enter(id).is_some();
                    if is_node && !self.level().iter().any(|x| x == id) {
                        self.focus = self.acf.as_ref().and_then(|acf| {
                            acf.blocks()
                                .find(|b| {
                                    self.enter(b.id).is_some_and(|t| t.iter().any(|t| t == id))
                                })
                                .map(|b| b.id.to_owned())
                        });
                        self.draw();
                    }
                }
                pw_render::Push::Command {
                    name: "collapse",
                    id: Some(id),
                } => {
                    self.expanded.retain(|x| x != id);
                    self.draw();
                }
                _ => {}
            }
            false
        }

        fn canvas(&mut self, _tick: Option<f32>) -> Result<Option<canvas::Update>, String> {
            Ok(self.pending.take())
        }

        /// The least panels the session needs: every block as a flat row (search: text in id,
        /// name or type), and a block's identity, fields and outgoing links as one group. The
        /// real Concept Tree and Block Details are the `acf` plugin's (its tests).
        fn panel(&self, req: &PanelRequest, _core: &dyn pw_render::RenderCore) -> Option<Panel> {
            let (acf, reg) = (self.acf.as_ref()?, self.registry.as_ref()?);
            let entry = |id: &str| {
                let b = acf.blocks().find(|b| b.id == id);
                Entry {
                    id: id.to_owned(),
                    label: b.map_or(id, pw_ui::label).to_owned(),
                    kind: b.map_or("missing".into(), |b| b.ty.to_owned()),
                    missing: b.is_none(),
                    ends: vec![],
                    values: vec![],
                    chips: vec![],
                }
            };
            let row = |b: pw_core::view::BlockRef<'_>| TreeRow {
                key: b.id.to_owned(),
                depth: 0,
                id: b.id.to_owned(),
                label: pw_ui::label(b).to_owned(),
                kind: reg.label(b).to_owned(),
                kind_id: b.ty.to_owned(),
                via: None,
                expandable: false,
                expanded: false,
                cycle: false,
                chips: vec![],
                count: 0,
                count_hint: String::new(),
                hint: String::new(),
            };
            Some(match req {
                PanelRequest::Tree { search, .. } => {
                    let q = search.trim().to_lowercase();
                    let rows: Vec<TreeRow> = acf
                        .blocks()
                        .filter(|b| {
                            q.is_empty()
                                || q.split_whitespace().all(|t| {
                                    let t = t.split_once(':').map_or(t, |(_, v)| v);
                                    b.id.to_lowercase().contains(t)
                                        || pw_ui::label(*b).to_lowercase().contains(t)
                                        || b.ty.to_lowercase().contains(t)
                                })
                        })
                        .map(row)
                        .collect();
                    Panel::Tree(TreePanel {
                        legend: vec![],
                        title: "stand-in".into(),
                        count: rows.len(),
                        rows,
                        truncated: false,
                        results: !q.is_empty(),
                    })
                }
                PanelRequest::Drawer { .. } => return None,
                PanelRequest::Reveal { .. } | PanelRequest::Roots => Panel::Keys { keys: vec![] },
                // What a renderer holds beyond the file (code items) has details all the same.
                PanelRequest::Details { id, .. } if id.starts_with("fact:") => {
                    Panel::Details(Box::new(DetailsPanel {
                        id: id.clone(),
                        label: "a fact".into(),
                        kind: "Struct".into(),
                        kind_id: "code.entity".into(),
                        fields: vec![],
                        field_count: 0,
                        slots: vec![],
                        groups: vec![],
                        template: None,
                        chips: vec![],
                        count: 0,
                        count_hint: String::new(),
                        context: vec![],
                    }))
                }
                PanelRequest::Details { id, .. } => {
                    let b = acf.blocks().find(|b| b.id == id)?;
                    let row = |t: &str, view: String| GroupRow {
                        entry: entry(t),
                        tag: None,
                        view,
                    };
                    // One group per outgoing link; an inline link to crossings splits into
                    // Calling / Callers by direction, as the `acf` plugin does.
                    let dirs = pw_isolate::crossings(acf, reg);
                    let mut groups = vec![];
                    for (label, targets) in &b.links {
                        let inline = reg.link(b.ty, label).is_some_and(|l| l.inline);
                        let crossing = targets.iter().any(|t| {
                            acf.blocks()
                                .any(|x| x.id == t && reg.crossing(x.ty).is_some())
                        });
                        if inline && crossing {
                            for (part, title, mine) in
                                [("calling", "Calling", true), ("callers", "Callers", false)]
                            {
                                let rows: Vec<GroupRow> = targets
                                    .iter()
                                    .filter_map(|t| {
                                        dirs.iter()
                                            .find(|(s, p, c, _)| {
                                                s == t && (if mine { c } else { p }) == b.id
                                            })
                                            .map(|(s, _, c, _)| {
                                                row(t, pw_isolate::direction_key(s, c))
                                            })
                                    })
                                    .collect();
                                groups.push(LinkGroup {
                                    key: format!("out:{label}:{part}"),
                                    title: title.into(),
                                    open: true,
                                    inline: true,
                                    total: rows.len(),
                                    rows,
                                });
                            }
                            continue;
                        }
                        let mut title = label.to_owned();
                        title[..1].make_ascii_uppercase();
                        groups.push(LinkGroup {
                            key: format!("out:{label}"),
                            title: title.to_string(),
                            open: true,
                            inline,
                            total: targets.len(),
                            rows: targets.iter().map(|t| row(t, t.to_string())).collect(),
                        });
                    }
                    Panel::Details(Box::new(DetailsPanel {
                        template: None,
                        chips: vec![],
                        count: 0,
                        count_hint: String::new(),
                        context: vec![],
                        id: b.id.to_owned(),
                        label: pw_ui::label(b).to_owned(),
                        kind: b.ty.to_owned(),
                        kind_id: b.ty.to_owned(),
                        fields: b
                            .fields
                            .iter()
                            .map(|(k, v)| Field {
                                name: k.to_owned(),
                                hint: String::new(),
                                value: Some(v.to_json()),
                            })
                            .collect(),
                        field_count: b.fields.len(),
                        slots: vec![],
                        groups,
                    }))
                }
            })
        }
    }

    struct StandIns;

    impl pw_host::Plugin for StandIns {
        fn info(&self) -> pw_host::PluginInfo {
            pw_host::PluginInfo {
                id: "test-stand-ins".into(),
                version: pw_plugins::info::PluginVersion::new(1, 0, 0),
                links: Default::default(),
                api: pw_host::HOST_API,
            }
        }

        fn load(&self, r: &mut pw_host::Registrar) -> Result<(), String> {
            for (id, label, priority) in [
                ("knowledge-graph@1", "Knowledge graph", 10),
                ("block-graph@1", "Block graph", 0),
            ] {
                r.render_plugin(pw_host::RenderPluginDecl::new(
                    id,
                    label,
                    &["*.acf"],
                    pw_host::Accepts::Profiles,
                    priority,
                    move || Box::new(StandIn::new(id)),
                ))?;
            }
            // A highlighter for ACF text (the text viewer API): the first key's quotes.
            r.function(
                pw_host::FunctionDecl {
                    name: "test-stand-ins:highlight".into(),
                    version: 1,
                    description: "Stand-in highlighter".into(),
                    params: vec![pw_host::Param::required(
                        "text",
                        pw_host::ParamType::Text,
                        "Text.",
                    )],
                    returns: "{ spans }".into(),
                    effects: pw_host::Effects::Read,
                    shares: None,
                    handle: None,
                    actions: vec![],
                    highlights: vec![],
                    output: None,
                }
                .with_highlights(&["*.acf"]),
                Box::new(|_, a| {
                    let text = pw_host::text(a, "text").unwrap_or_default();
                    let from = text.find('"').unwrap_or(0);
                    let to = text[from + 1..].find('"').map_or(from, |i| from + i + 2);
                    Ok(json!({ "spans": [[from, to, "key"]], "truncated": false }))
                }),
            )?;
            Ok(())
        }
    }

    /// Say, as a renderer would, that the view shows `nodes` and `links` (what the IDE's menus
    /// and details read; the stand-in draws no context nodes or connectors).
    fn shows(
        s: &mut Session,
        nodes: &[(&str, bool, bool, Option<&str>)],
        links: Vec<canvas::ViewLink>,
    ) {
        let d = s.doc.as_mut().unwrap();
        let info = d.canvas.info.get_or_insert_with(Default::default);
        for &(id, container, context, parent) in nodes {
            info.nodes.retain(|n| n.id != id);
            info.nodes.push(canvas::ViewNode {
                id: id.into(),
                label: id.into(),
                container,
                context,
                parent: parent.map(str::to_owned),
            });
        }
        info.links.extend(links);
    }

    /// The ids of what the graph's renderer says it shows, sorted.
    fn shown_ids(s: &Session) -> Vec<String> {
        let mut v: Vec<String> = s
            .doc
            .as_ref()
            .and_then(|d| d.canvas.info.as_ref())
            .map(|i| i.nodes.iter().map(|n| n.id.to_owned()).collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    /// The Rust pack, built from the sibling patchwork-rust repository: these tests read
    /// PatchWork's own code. A sibling that can't be reached fails them (ADR 0025).
    fn rust_pack() -> &'static Path {
        static PROGRAM: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        PROGRAM.get_or_init(|| {
            let manifest = Path::new(env!("CARGO_MANIFEST_DIR"))
                .ancestors()
                .map(|d| d.join("Plugins/patchwork-rust/Cargo.toml"))
                .find(|m| m.is_file())
                .expect("the Work Space's patchwork-rust root is above this repository");
            let exe = std::env::current_exe().unwrap();
            let debug = exe.parent().and_then(Path::parent).unwrap();
            let built = std::process::Command::new(env!("CARGO"))
                .args(["build", "-q", "--locked", "--offline", "-p", "pw-pack-rust"])
                .arg("--manifest-path")
                .arg(&manifest)
                .env("CARGO_TARGET_DIR", debug.parent().unwrap())
                .status()
                .unwrap();
            assert!(built.success(), "the Rust pack builds");
            debug.join(format!("pw-pack-rust{}", std::env::consts::EXE_SUFFIX))
        })
    }

    /// PatchWork's own Work Space and its plugins' data, with stand-ins for their render
    /// plugins and no consent step (the Rust pack is the only plugin code that runs).
    fn session() -> Session {
        std::env::set_var(pw_index::pack::PACK_ENV, rust_pack());
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let mut host = pw_host::Host::builtin();
        host.load(&StandIns);
        Session::with_host(Workspace::discover(&root), host)
    }

    /// A session with one action tagged for `tags`, selected, and the first ACF open.
    fn scripted(source: &str, scope: pw_script::catalogue::ActionScope, tags: &[&str]) -> Session {
        let mut s = session();
        s.ensure_scripts();
        let scripts = s.settings.scripts.scripts.as_mut().unwrap();
        scripts
            .catalogue
            .actions
            .push(pw_script::catalogue::Action {
                id: "test:action".into(),
                plugin: "test".into(),
                pack: "Test".into(),
                title: "Action".into(),
                description: String::new(),
                scope,
                block_types: tags.iter().map(|t| (*t).to_owned()).collect(),
                execute: false,
                requires: Vec::new(),
                limits: Default::default(),
                structural: false,
                source_path: PathBuf::new(),
                source: source.to_owned(),
                form_path: None,
                form: None,
                read_only: true,
                origin: None,
            });
        let functions = pw_host::scripts::HostFunctions {
            host: &s.host,
            ctx: None,
        };
        let env = pw_script::Env {
            registry: &s.loaded.registry,
            functions: &functions,
            namespace: &s.settings.scripts.scripts.as_ref().unwrap().namespace,
            execute: false,
        };
        let metadata = pw_script::validate(source, &env).metadata.unwrap();
        let scripts = s.settings.scripts.scripts.as_mut().unwrap();
        scripts.metadata.insert("test:action".into(), metadata);
        s.script_select("test:action");
        s
    }

    #[test]
    fn a_script_run_leaves_the_ui_thread_and_comes_back_through_the_session() {
        use pw_script::catalogue::ActionScope;
        let source = "Scope Run\nreport(\"ran\")\npass()\nend";
        let mut s = scripted(source, ActionScope::Run, &["All"]);
        s.script_run();
        assert!(s.settings.scripts.running.is_some());
        let job = s.script_request.take().expect("a job to start");
        // One run at a time.
        s.script_run();
        assert!(s.script_request.is_none());
        assert!(s.last_error.take().unwrap().contains("running"));
        let done = std::thread::spawn(move || job.run(&|_| {})).join().unwrap();
        let p = s.script_finished(done);
        assert!(s.settings.scripts.running.is_none());
        let console = p["@console"].clone();
        assert!(
            console.contains("ran") && console.contains("passed"),
            "{console}"
        );
    }

    #[test]
    fn the_persons_pending_edits_compose_and_the_edits_file_stays_out_of_sight() {
        let dir = std::env::temp_dir().join(format!("pw-desktop-shown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let created = pw_store::workspace::create(&dir.join("shop"), Some("Shop")).unwrap();
        pw_host::influence::set_caller("user:pat");
        let s = Session::new(created.workspace);
        let edits = s.ws.edits.clone().unwrap();
        assert!(!s.files.iter().any(|f| f.abs == edits), "not in Concepts");
        assert!(s
            .explorer_roots
            .iter()
            .any(|r| r.exclude.iter().any(|e| e.ends_with("workspace.edits.acf"))));

        let acf = s.ws.acf.clone().unwrap();
        assert!(own_edits(&s.ws, &acf).is_empty());
        let cwd = s.roots[0].clone();
        let ctx = pw_host::Context {
            workspace: &s.ws,
            plugins: &s.loaded,
            plugin_dirs: &[],
            cwd: &cwd,
            invocation: pw_host::Invocation::top(),
        };
        let call = |name: &str, args: serde_json::Value| {
            s.host.call(name, args.as_object().unwrap(), &ctx)
        };
        // A person's edit is a proposal: the file is untouched, and the edit composes over it.
        let before = std::fs::read(&acf).unwrap();
        let group = json!({ "id": "grp.pay", "type": "core.group", "name": "Payments" });
        let held = call(
            "acf:set",
            json!({ "file": acf, "blocks": group.to_string() }),
        )
        .unwrap();
        assert_eq!(std::fs::read(&acf).unwrap(), before, "only Apply writes");
        let mine = own_edits(&s.ws, &acf);
        let empty: pw_core::acf::ConceptFile =
            serde_json::from_value(json!({ "schemaVersion": 1, "blocks": [] })).unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].applied_to(&empty).blocks[0].id, "grp.pay");
        // Another author's isn't the person's own.
        pw_host::influence::set_caller("user:sam");
        assert!(own_edits(&s.ws, &acf).is_empty());
        pw_host::influence::set_caller("user:pat");
        // Rejected, it's gone.
        let id = held["proposal"]["id"].clone();
        call("influence:reject", json!({ "id": id })).unwrap();
        assert!(own_edits(&s.ws, &acf).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_with_a_locked_type_opens_read_only_and_says_why() {
        let pack = r#"{"namespace":"gone","types":[{"id":"t","number":1,"title":"T"}]}"#;
        let (reg, d) = pw_core::registry::Registry::build([(
            "gone".to_owned(),
            serde_json::from_str(pack).unwrap(),
        )]);
        assert!(d.is_empty(), "{d:?}");
        let cf: pw_core::acf::ConceptFile = serde_json::from_str(
            r#"{"schemaVersion":1,"roots":["x"],"blocks":[{"id":"x","type":"gone.t"}]}"#,
        )
        .unwrap();
        let bytes = pw_core::encoding::encode(&cf, &reg, &Default::default(), None).unwrap();
        let dir = std::env::temp_dir().join(format!("pw-desktop-locked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("locked.acf");
        std::fs::write(&path, bytes).unwrap();

        let mut s = session();
        s.open(&path).unwrap();
        let doc = s.doc.as_ref().unwrap();
        assert!(doc.acf.read_only());
        let rules: Vec<_> = doc.problems.iter().map(|p| p.rule).collect();
        assert_eq!(rules, ["acf.read-only"]);
        assert_eq!(doc.problems[0].subject, "gone.t");
        assert_eq!(doc.acf.get("x").unwrap().ty, "gone.t (locked)");
        let shared = pw_host::acf::shared(&path, &s.loaded.registry, s.loaded.session_id());
        assert!(
            Arc::ptr_eq(&doc.acf, &shared.unwrap()),
            "one copy of the data"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancelling_a_run_offers_nothing_for_apply() {
        use pw_script::catalogue::ActionScope;
        let edit = "Scope Run\nFor (int i : range(100000))\nloop\npass()\nend";
        let mut s = scripted(edit, ActionScope::Run, &["All"]);
        s.script_run();
        s.script_cancel();
        let job = s.script_request.take().unwrap();
        let done = job.run(&|_| {});
        let p = s.script_finished(done);
        assert!(s.settings.scripts.pending.is_empty());
        assert!(p["@console"].contains("cancelled"));
    }

    #[test]
    fn block_details_lists_the_actions_tagged_for_its_type_and_runs_on_exactly_it() {
        use pw_script::catalogue::ActionScope;
        let source = "Scope Block\nreport(this.Id)\npass()\nend";
        let mut s = scripted(source, ActionScope::Block, &["*"]);
        let root = s.roots[0].clone();
        s.open(&pw_store::workspace::Workspace::discover(&root).acf.unwrap())
            .unwrap();
        let id = s.doc.as_ref().unwrap().acf.roots()[0].to_owned();
        s.select(&id);
        let html = s.block_scripts_html();
        assert!(
            html.contains("script_run_block") && html.contains("Action"),
            "{html}"
        );
        s.script_run_block("test:action", &id);
        let done = s.script_request.take().unwrap().run(&|_| {});
        let console = s.script_finished(done)["@console"].clone();
        assert!(console.contains("1 job,"), "{console}");
        // A stale target refuses: it never falls back to another selection.
        s.script_run_block("test:action", "no-such-block");
        assert!(s.script_request.is_none());
        assert!(s.last_error.take().is_some());
        // `All` alone never lists an action here.
        let tagged = s.settings.scripts.scripts.as_mut().unwrap();
        tagged.catalogue.actions.last_mut().unwrap().block_types = vec!["All".into()];
        assert!(!s.block_scripts_html().contains("test:action"));
    }

    #[test]
    fn the_console_runs_lines_in_the_shell_with_this_copys_cli_on_path() {
        let mut s = session();
        assert!(s.console_run("   ").is_empty());
        // `patchwork` in a shell line is the CLI beside the app: its output streams in and its
        // outcome closes it.
        let p = s.console_run("patchwork functions");
        assert_eq!(s.bottom, Bottom::Console);
        assert_eq!(p["@bottom"], "console");
        assert!(p["@console"].contains("&gt; patchwork functions"));
        let mut shown = p["@console"].clone();
        for _ in 0..1200 {
            if s.jobs.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            if let Some(p) = s.poll_jobs() {
                shown.push_str(p.get("@console").map_or("", String::as_str));
            }
        }
        assert!(s.jobs.is_empty(), "the job ended");
        // Finished or failed (`functions` exits 1 while plugins wait for consent), its stdout
        // (the envelope) shown.
        assert!(
            shown.contains("console finished") || shown.contains("console failed"),
            "{shown}"
        );
        assert!(shown.contains("&quot;data&quot;"), "stdout shown: {shown}");
        // Any shell line: a script, an echo.
        let p = s.console_run("echo pw-console-ok");
        let mut out = p["@console"].clone();
        for _ in 0..1200 {
            if s.jobs.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            if let Some(p) = s.poll_jobs() {
                out.push_str(p.get("@console").map_or("", String::as_str));
            }
        }
        assert!(
            out.contains("pw-console-ok") && out.contains("console finished"),
            "{out}"
        );
        // Recorded on disk for the CLI and agents (`console:read`).
        let root = pw_store::console::dir_for(&s.ws).unwrap();
        let rec = pw_store::console::list(&root)
            .into_iter()
            .find(|r| r.line == "echo pw-console-ok")
            .expect("recorded");
        assert_eq!((rec.state.as_str(), rec.exit_code), ("exited", Some(0)));
        let read = pw_store::console::read(&root, &rec.id, &Default::default()).unwrap();
        assert_eq!(read.lines[0].text, "pw-console-ok");
        let p = s.console_run("clear");
        assert!(p["@console"].contains("No output."));
        assert!(s.console.is_empty() && s.poll_jobs().is_none());
    }

    #[test]
    fn a_binary_acf_opens_like_its_json_form() {
        let mut s = session();
        let root = s.roots[0].clone();
        let json = pw_store::workspace::Workspace::discover(&root).acf.unwrap();
        s.open(&json).unwrap();
        let (acf, profile) = {
            let d = s.doc.as_ref().unwrap();
            (d.acf.to_concept_file(), d.profile.clone())
        };
        let bytes =
            pw_core::encoding::encode(&acf, &s.loaded.registry, &s.loaded.pack_identities(), None)
                .unwrap();
        let bin = json.with_file_name(format!(".bin-{}.acf", std::process::id()));
        std::fs::write(&bin, &bytes).unwrap();
        let opened = s
            .open(&bin)
            .map(|_| s.doc.as_ref().map(|d| (d.acf.clone(), d.profile.clone())));
        let _ = std::fs::remove_file(&bin);
        let (bin_acf, bin_profile) = opened.unwrap().unwrap();
        assert_eq!(bin_acf.to_concept_file(), acf);
        assert_eq!(bin_profile, profile);
    }

    #[test]
    fn the_workspace_opens_as_groups_and_repositories_down_to_their_acfs_and_back() {
        let mut s = session();
        let root = s.roots[0].clone();
        // The config file opens as its view, built in memory (ADR 0018 amendment 1).
        let ws = pw_store::workspace::Workspace::discover(&root)
            .file
            .unwrap();
        let p = s.open_path(&ws);
        assert!(s.last_error.is_none(), "{:?}", s.last_error);
        drop(p);
        let d = s.doc.as_ref().unwrap();
        assert_eq!(d.profile, "acf-graph:workspace");
        assert!(d.problems.is_empty(), "{:?}", d.problems);
        // Read-only: nothing is written into the config.
        assert!(s.save_session().is_err_and(|e| e.contains("read-only")));
        // (What each level draws is the `acf` plugin's, tested in its repository; the stand-in
        // shows a level's `enter` targets.) A group shows its repository.
        s.set_focus(Some("grp.plugins".into()));
        assert!(shown_ids(&s).contains(&"acf-graph".to_owned()));
        // Right-click on a repository offers the actions registered functions declare for
        // `core.repo`: Rebuild gets the selected repositories, else the clicked one.
        let m = s.render_menu("acf-graph");
        for label in ["Rebuild", "Rebuild and Launch", "Launch"] {
            assert!(m.contains(&format!(">{label}<")), "{label}: {m}");
        }
        assert!(m.contains(&esc(r#""repos":["acf-graph"]"#)), "{m}");
        s.doc.as_mut().unwrap().selection = vec!["patchwork".into(), "acf-graph".into()];
        let m = s.render_menu("acf-graph");
        assert!(
            m.contains(&esc(r#""repos":["patchwork","acf-graph"]"#)),
            "{m}"
        );
        // Settings opens another Work Space and shows its groups and repositories read-only;
        // its Plugins section chooses the plugin folders, the load order and default views.
        s.tab = MainTab::Settings;
        let page = s.tab_page();
        for want in [
            "open_workspace_dialog",
            "Edit the Work Space definition",
            "Repositories",
            r#"data-settings="workspace" aria-current="page""#,
        ] {
            assert!(page.contains(want), "{want}: {page}");
        }
        s.set_settings_section("plugins");
        let page = s.tab_page();
        for want in [
            "plugin_dir_add",
            "plugin_dirs_discover",
            "Load order",
            "Default views",
            "*.acf",
            "Built-in",
        ] {
            assert!(page.contains(want), "{want}: {page}");
        }
        s.set_settings_section("general");
        assert!(s.tab_page().contains("Autosave backups"));
        s.set_settings_section("scripts");
        assert!(s.tab_page().contains("Open the Scripts tab"));
        // The Scripts tab has its own lanes: the browser and Batch Configuration, with the
        // shared editor lent to it.
        let p = s.set_tab(MainTab::Scripts);
        assert_eq!(p["@tab"], "scripts");
        for want in ["Recommended Scripts", "All Scripts", "Uncategorized"] {
            assert!(
                p["script-browser"].contains(want),
                "{want}: {}",
                p["script-browser"]
            );
        }
        assert!(p["script-form"].contains("No script chosen"));
        // With the plugins repository's `patchwork-default-scripts`: a script with an HTML form
        // configures.
        if s.ensure_scripts_has("patchwork-default-scripts:replace-name-prefix") {
            let p = s.script_select("patchwork-default-scripts:replace-name-prefix");
            assert!(
                p["script-form"].contains("Replace name prefix"),
                "{}",
                p["script-form"]
            );
            assert!(
                p["script-form"].contains("data-pw-input"),
                "the form is bound"
            );
            assert!(p["@editor"].contains("script:patchwork-default-scripts:replace-name-prefix"));
        }
        // Leaving gives the editor back to the code tabs.
        let p = s.set_tab(MainTab::Workspace);
        assert!(p["@editor"].contains("hide"), "{p:?}");
        // Right-click a file: every view that can open it, and making one the default. An ACF
        // opens through render profiles, anything else in the text viewer.
        let stitches = pw_store::workspace::Workspace::discover(&root).acf.unwrap();
        let m = s.context_menu(&MenuTarget::File(stitches.clone()), MenuPlace::Panel);
        for want in ["Open with", "text@1", "Always open *.acf with"] {
            assert!(m.contains(want), "{want}: {m}");
        }
        assert_eq!(
            s.view_for(&stitches).map(|v| v.accepts),
            Some(pw_host::Accepts::Profiles)
        );
        assert_eq!(
            s.view_for(&root.join("Cargo.toml")).map(|v| v.id),
            Some("text@1".to_owned())
        );
        s.tab = MainTab::Plugins;
        assert!(s.tab_page().contains("Load order"));
        // A repository shows its ACFs; entering one opens it. PatchWork holds the Work Space
        // ACF, which describes both repositories (ADR 0018 amendment 2).
        s.set_focus(Some("grp.patchwork".into()));
        s.enter("patchwork");
        assert_eq!(shown_ids(&s), ["patchwork.architecture"]);
        s.enter("patchwork.architecture");
        let d = s.doc.as_ref().unwrap();
        assert!(
            d.path.ends_with("architecture/workspace.acf"),
            "{}",
            d.path.display()
        );
        assert_eq!(d.profile, "acf-graph:knowledge-graph");
        // Back at its top returns to the Work Space (reopened at its top level).
        s.back();
        let d = s.doc.as_ref().unwrap();
        assert!(
            d.path.ends_with(".patchwork/workspace.view.acf"),
            "{}",
            d.path.display()
        );
        let source = d
            .source
            .as_ref()
            .map(|p| p.canonicalize().unwrap_or(p.clone()));
        assert_eq!(source, Some(ws.canonicalize().unwrap_or(ws.clone())));
    }

    #[test]
    fn an_acf_opens_at_once_and_its_code_is_adopted_when_mapped() {
        // F1: opening draws from the ACF alone; what depends on the code says it is pending.
        let mut s = session();
        s.map_in_background = true;
        let root = s.roots[0].clone();
        s.open(&pw_store::workspace::Workspace::discover(&root).acf.unwrap())
            .unwrap();
        assert!(s.code_pending && s.membership.is_none());
        let request = s.map_request.take().expect("a mapping is asked for");
        assert!(
            s.work.contains_key("code"),
            "the activity line says it is mapping"
        );
        s.enter("sys.patchwork");
        let p = s.select("ep.isolate.plan");
        assert!(p["details"].contains("Mapping code…"), "{}", p["details"]);
        // The watcher's half: mapped off the lock, adopted while the same document is open.
        let mapped = map_code(
            &s.ws,
            &s.loaded.registry,
            &request.acf,
            Some(&request.path),
            None,
        );
        assert!(s.adopt_mapping(request.generation, mapped).is_some());
        assert!(!s.code_pending && s.membership.is_some() && !s.work.contains_key("code"));
        let p = s.select("ep.isolate.plan");
        assert!(!p["details"].contains("Mapping code…"));
        // A mapping that finishes after another document was opened is dropped.
        s.open(&pw_store::workspace::Workspace::discover(&root).acf.unwrap())
            .unwrap();
        let stale = request.generation;
        assert!(s.adopt_mapping(stale, None).is_none());
        assert!(
            s.code_pending,
            "the newer document is still waiting for its own"
        );
    }

    #[test]
    fn view_definition_opens_the_stitch_symbol_at_its_line_and_reveals_it() {
        let mut s = session();
        let root = s.roots[0].clone();
        s.open(&pw_store::workspace::Workspace::discover(&root).acf.unwrap())
            .unwrap();
        s.enter("sys.patchwork");
        // A Stitch opens on its Calls: each function the CLI uses of Isolation's as the shared
        // row (its name opens the definition), its call sites under it.
        let p = s.select("stitch.cli.isolate");
        let details = &p["details"];
        assert!(details.contains(">CLI → Isolation<"), "{details}");
        assert!(
            details.contains(r#"data-cmd="select_block" data-args="{&quot;id&quot;:&quot;ep.isolate.plan&quot;}""#)
                && details.contains("apps/cli/src/main.rs:")
        );
        assert!(details.contains("apps/cli/src/main.rs:"));
        assert!(!details.contains("View Definition"));

        // Follow the definition: a code tab at the line, revealed in the Explorer.
        let def = root.join("crates/pw-isolate/src/lib.rs");
        let p = s.open_location(&def, Some(171));
        assert_eq!(p["@center"], "code");
        assert!(
            p["@editor"].contains(r#""action":"reveal""#) && p["@editor"].contains(r#""line":171"#)
        );
        assert_eq!(p["@reveal"], "1");
        assert!(p["left"].contains("ex-row active") && p["left"].contains(">lib.rs<"));
        assert!(s
            .explorer_open
            .contains(&root.join("crates/pw-isolate/src")));
        // Again on the open tab: switch and jump, no second tab.
        let p = s.open_location(&def, Some(12));
        assert_eq!(s.code_tabs.len(), 1);
        assert!(p["@editor"].contains(r#""line":12"#));
        // An Endpoint's Calls: one list of call sites (its Stitches are in Connections).
        let p = s.select("ep.isolate.plan");
        assert_eq!(s.details_tab, Tab::Calls);
        let d = &p["details"];
        assert!(!d.contains(">Stitches<"), "{d}");
        assert!(d.contains(">Callers<") && d.contains("apps/cli/src/main.rs:"));
        assert!(d.contains(r#"<span class="rel-tag">CLI</span>"#));
        assert!(
            !d.contains("View Definition"),
            "the definition is in Details"
        );
        // Its definition is in Details: the function row, and where it is.
        let p = s.set_details_tab(Tab::Details);
        let d = &p["details"];
        assert!(
            d.contains(">Definition<")
                && d.contains(r#"fn-row fn-link" title="pub fn plan"#)
                && d.contains("open_location"),
            "{d}"
        );
        assert!(d.contains("crates/pw-isolate/src/lib.rs:"));
        // A planned Endpoint: its Stitches, no calls, and nothing to open.
        let p = s.select("ep.index.query");
        assert_eq!(s.details_tab, Tab::Calls);
        assert!(p["details"].contains("No calls found."));
        let p = s.set_details_tab(Tab::Details);
        assert!(p["details"].contains(">Definition<") && p["details"].contains("Planned"));
    }

    #[test]
    fn calls_tab_shows_both_directions_between_two_systems() {
        let mut s = session();
        let root = s.roots[0].clone();
        s.open(&pw_store::workspace::Workspace::discover(&root).acf.unwrap())
            .unwrap();
        // Selecting a Stitch opens its Calls: each direction with the functions it uses; a
        // direction with none is left out.
        let p = s.select("stitch.cli.workspace");
        assert_eq!(s.details_tab, Tab::Calls);
        let d = &p["details"];
        assert!(d.contains(r#"details-tab active" data-cmd="details_tab" data-args="{&quot;tab&quot;:&quot;calls&quot;}"#), "{d}");
        assert!(
            d.contains(">CLI → Workspace Store<")
                && d.contains(r#"<span class="fn-name">discover</span>"#),
            "{d}"
        );
        assert!(!d.contains("Workspace Store → CLI"));
        // A System has no Calls tab; the panel falls back to Details.
        let p = s.select("sys.cli");
        assert!(!p["details"].contains(">Calls<"));

        // A two-way boundary: the same Stitch also references an Endpoint the CLI owns.
        let bytes =
            std::fs::read(pw_store::workspace::Workspace::discover(&root).acf.unwrap()).unwrap();
        let mut acf: pw_core::acf::ConceptFile = pw_core::encoding::read_acf(&bytes).unwrap();
        acf.blocks.push(
            serde_json::from_value(serde_json::json!({ "id": "ep.cli.callback", "type": "architecture.endpoint", "name": "Callback", "fields": { "symbol": "main" } })).unwrap(),
        );
        for (owner, label) in [
            ("sys.cli", "endpoints"),
            ("stitch.cli.workspace", "endpoints"),
        ] {
            let b = acf.blocks.iter_mut().find(|b| b.id == owner).unwrap();
            b.links
                .entry(label.into())
                .or_default()
                .push("ep.cli.callback".into());
        }
        let two_way =
            pw_core::encoding::encode(&acf, &s.loaded.registry, &Default::default(), None).unwrap();
        let dir = std::env::temp_dir().join(format!("pw-desktop-calls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("two-way.acf");
        std::fs::write(&path, two_way).unwrap();
        s.open(&path).unwrap();
        let p = s.select("stitch.cli.workspace");
        let d = &p["details"];
        assert!(
            d.contains(">Workspace Store → CLI<") && d.contains("Callback"),
            "{d}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_run_highlights_problem_systems_and_fills_their_errors_tab() {
        use pw_render::canvas::Status;
        let mut s = session();
        let path = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        s.open(&path).unwrap();
        let rollup = |system: &str, errors: u32| pw_run::stats::Rollup {
            system: system.into(),
            errors,
            warnings: 0,
            infos: 0,
            runs: 5,
            passed_runs: 5,
            crashes: errors,
            alerts: 0,
            fault_failures: 0,
            evidence: 6,
        };
        let run = pw_run::Run {
            id: "20261031-000000".into(),
            revision: "abc".into(),
            snapshot: "s".into(),
            toolchain: vec![],
            acf: path.to_string_lossy().into_owned(),
            systems: vec![],
            suites: vec![],
            findings: vec![pw_run::Finding {
                suite: pw_run::Suite::Fuzz,
                system: "sys.isolate".into(),
                stitch: Some("stitch.fuzz.isolate".into()),
                severity: pw_run::Severity::Error,
                title: "Hang in fuzz target `isolate.glob`".into(),
                detail: "one execution ran longer than 2000 ms".into(),
                file: Some("crates/pw-isolate/src/code.rs".into()),
                line: Some(129),
            }],
            stats: vec![],
            rollup: vec![
                rollup("sys.patchwork", 1),
                rollup("sys.isolate", 1),
                rollup("sys.core", 0),
            ],
            rollup_engine: "bend (checked by the Rust mirror)".into(),
            session: None,
            islands: vec![],
            proofs: vec![],
            digests: Default::default(),
            seconds: 1.0,
        };
        // Digests as the code is now, except Isolation's: its code "changed" after the run.
        let mut run = run;
        let root = pw_run::plain(&s.roots[0]);
        run.digests = pw_run::system_digests(&root, &s.membership.as_ref().unwrap().files);
        let fresh = run.clone();
        s.set_run(Some(fresh));
        assert!(
            s.stale.is_empty(),
            "a run of the code as it is is not stale"
        );
        run.digests.insert("sys.isolate".into(), "0".into());
        s.set_run(Some(run));
        assert_eq!(s.stale.iter().collect::<Vec<_>>(), ["sys.isolate"]);
        assert_eq!(s.status_view.get("sys.isolate"), Some(&Status::Error(1)));
        assert_eq!(s.status_view.get("sys.core"), Some(&Status::Ok));
        assert!(
            !s.status_view.contains_key("sys.ui"),
            "no evidence, no halo"
        );

        // The System and its parent get an Errors tab; the finding opens its file.
        s.enter("sys.patchwork");
        s.select("sys.isolate");
        assert!(
            s.overlays(std::time::Instant::now())
                .stale
                .contains(&"sys.isolate".to_owned()),
            "the renderer is told its evidence is stale (it greys its halo)"
        );
        let p = s.set_details_tab(Tab::Errors);
        assert!(
            p["details"].contains("Errors · 1") && p["details"].contains("Hang in fuzz target"),
            "{}",
            p["details"]
        );
        assert!(p["details"].contains("Stale: code in Isolation changed after this run"));
        assert!(p["details"].contains("crates/pw-isolate/src/code.rs:129"));
        s.select("sys.patchwork");
        assert!(
            s.details_html().contains("Errors · 1"),
            "parents show their subtree: {:#?}",
            s.doc.as_ref().map(|d| &d.problems)
        );
        s.select("sys.ui");
        assert!(!s.details_html().contains("Errors"), "no evidence, no tab");

        // The Runs panel lists the finding and the suites to run.
        let p = s.set_left(LeftPanel::Runs);
        assert!(
            p["left"].contains("Hang in fuzz target") && p["left"].contains("Run 20261031-000000")
        );
        assert!(p["left"].contains("run-stale"));
        let p = s.toggle_suite(pw_run::Suite::Zap);
        assert!(!s.run_suites.contains(&pw_run::Suite::Zap) && p["left"].contains("run-suites"));
        assert_eq!(
            s.run_scope(),
            ["sys.ui"],
            "the selection scopes the next run"
        );
    }

    #[test]
    fn ctrl_click_builds_an_island_and_mode_splits_it() {
        let mut s = session();
        let path = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        s.open(&path).unwrap();
        s.enter("sys.patchwork");
        s.select("sys.workspace");
        let p = s.select_with("sys.index", true);
        assert_eq!(
            s.doc.as_ref().unwrap().selection,
            ["sys.workspace", "sys.index"]
        );
        let plan = s.island_plan.as_ref().unwrap();
        assert_eq!(plan.islands.len(), 1);
        assert_eq!(
            plan.islands[0].internal.len(),
            1,
            "the Snapshot Stitch stays live inside the island"
        );
        assert!(
            p["info"].contains("1 island") && p["info"].contains("25 inbound"),
            "{}",
            p["info"]
        );
        let view = s.island_view.as_ref().unwrap();
        assert!(
            view.members.iter().any(|m| m == "sys.index")
                && view.inbound.iter().any(|k| k == "stitch.cli.index@sys.cli")
        );

        let p = s.set_iso_mode(pw_isolate::Mode::Separately);
        assert_eq!(s.island_plan.as_ref().unwrap().islands.len(), 2);
        assert!(p["info"].contains("2 islands"));

        let p = s.set_left(LeftPanel::Isolation);
        assert!(
            p["left"].contains("Inbound · entry points") && p["left"].contains("Workspace Store")
        );
        // Each island shows its code: files and crates, no undeclared crossings in PatchWork.
        assert!(
            p["left"].contains("Code · undeclared crossings") && p["left"].contains("pw-store")
        );
        assert!(!p["left"].contains("Undeclared:"));
        assert!(s.island_code.iter().all(|c| c.undeclared.is_empty()));
        assert!(p["left"].contains("External: Workspace Store → <b>External</b>"));

        // Ctrl-click again removes; a plain click on empty space clears everything.
        s.select_with("sys.index", true);
        assert_eq!(s.doc.as_ref().unwrap().selection, ["sys.workspace"]);
        s.click(None);
        assert!(s.island_plan.is_none() && s.doc.as_ref().unwrap().selection.is_empty());
    }

    #[test]
    fn a_session_saves_into_the_acf_and_loads_back_with_its_policies() {
        let mut s = session();
        let dir = std::env::temp_dir().join(format!("pw-desktop-sessions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("patchwork.acf");
        let before = std::fs::read(
            pw_store::workspace::Workspace::discover(&s.roots[0])
                .acf
                .unwrap(),
        )
        .unwrap();
        std::fs::write(&path, &before).unwrap();
        s.open(&path).unwrap();
        s.set_left(LeftPanel::Isolation);
        s.select("sys.workspace");
        let search = pw_isolate::item_key("stitch.cli.workspace", "sys.cli", "ep.workspace.search");
        let p = s.set_policy(&search, "stub").unwrap();
        assert!(p["left"].contains("Sessions") && p["left"].contains("Save session"));
        assert!(s.set_policy(&search, "nope").is_err());

        assert_eq!(s.save_session().unwrap(), "session.workspace");
        let after = std::fs::read(&path).unwrap();
        // The ACF stays binary: the old blocks stay, the session and its policy are new blocks.
        assert!(after.starts_with(&pw_core::encoding::MAGIC));
        let old = pw_core::encoding::read_document(&before, &s.loaded.registry).unwrap();
        let ids: HashSet<&str> = old.blocks().map(|b| b.id).collect();
        let saved = pw_core::encoding::read_document(&after, &s.loaded.registry).unwrap();
        let added: Vec<_> = saved.blocks().filter(|b| !ids.contains(b.id)).collect();
        assert_eq!(added.len(), 2, "session, policy: {added:#?}");
        assert!(added
            .iter()
            .any(|b| b.fields.get("policy").and_then(|v| v.as_str()) == Some("stub")));

        s.load_session(None);
        s.click(None);
        assert!(s.active_session.is_none() && s.draft_policies.is_empty());
        let p = s.load_session(Some("session.workspace"));
        assert_eq!(s.doc.as_ref().unwrap().selection, ["sys.workspace"]);
        assert_eq!(s.draft_policies[&search], "stub");
        assert!(p["left"].contains("Session <code>session.workspace</code>"));
        // Saving again updates the same session; a new id is only for a new session.
        assert_eq!(s.save_session().unwrap(), "session.workspace");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_open_acf_hot_reloads_in_place_and_survives_a_broken_edit() {
        let mut s = session();
        let dir = std::env::temp_dir().join(format!("pw-desktop-reload-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("patchwork.acf");
        let bytes = std::fs::read(
            pw_store::workspace::Workspace::discover(&s.roots[0])
                .acf
                .unwrap(),
        )
        .unwrap();
        let mut edited = pw_core::encoding::read_acf(&bytes).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        s.open(&path).unwrap();
        s.enter("sys.patchwork");
        s.select("grp.model");
        assert!(
            s.poll_acf().is_none() && s.poll_acf().is_none(),
            "nothing changed"
        );
        // An edit made elsewhere: a new group at this level, and a renamed one.
        edited.blocks.push(serde_json::from_value(serde_json::json!({ "id": "grp.tools", "type": "architecture.group", "name": "Tools", "links": { "includes": ["sys.tooling"] } })).unwrap());
        for b in &mut edited.blocks {
            if b.name == Some("Code Understanding".to_string()) {
                b.name = Some("Code Insight".into());
            }
            for targets in b.links.values_mut() {
                let after = targets
                    .windows(2)
                    .position(|w| w[0] == "sys.isolate" && w[1] == "grp.model");
                if let Some(at) = after {
                    targets.insert(at + 1, "grp.tools".into());
                }
            }
        }
        let edited =
            pw_core::encoding::encode(&edited, &s.loaded.registry, &Default::default(), None)
                .unwrap();
        std::fs::write(&path, &edited).unwrap();
        assert!(
            s.poll_acf().is_none(),
            "waits one poll for the file to settle"
        );
        let p = s.poll_acf().expect("reloaded");
        let d = s.doc.as_ref().unwrap();
        assert_eq!(d.focus.as_deref(), Some("sys.patchwork"), "level kept");
        assert_eq!(d.selection, ["grp.model"], "selection kept");
        assert!(
            shown_ids(&s).contains(&"grp.tools".to_owned()),
            "the renderer was told: it drew the new group"
        );
        assert!(p["tree"].contains("Code Insight"));
        assert!(s.notice.as_deref().is_some_and(|n| n.contains("Reloaded")));

        // A half-written file keeps the last valid version and says so.
        std::fs::write(&path, &edited[..edited.len() / 2]).unwrap();
        s.poll_acf();
        s.poll_acf();
        assert!(s
            .last_error
            .as_deref()
            .is_some_and(|e| e.contains("does not parse")));
        assert!(s
            .doc
            .as_ref()
            .unwrap()
            .acf
            .blocks()
            .any(|b| b.id == "grp.tools"));

        // Fixed again: reloads.
        std::fs::write(&path, &edited).unwrap();
        s.poll_acf();
        assert!(s.poll_acf().is_some());
        assert!(s.last_error.is_none());

        // The desktop's own write (Save session) is not read back.
        s.select("sys.workspace");
        s.save_session().unwrap();
        assert!(s.poll_acf().is_none() && s.poll_acf().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn code_changes_light_the_nodes_and_stitches_that_own_them() {
        use pw_isolate::code::Touch;
        use pw_render::canvas::Pulse;
        let mut s = session();
        let path = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        s.open(&path).unwrap();
        s.enter("sys.patchwork");
        let touch = |block: &str, kind: &str| Touch {
            block: block.into(),
            kind: kind.into(),
            change: "body".into(),
            what: "pw_isolate::plan".into(),
            file: "crates/pw-isolate/src/lib.rs".into(),
            line: 1,
        };
        let facts = s
            .facts
            .borrow()
            .clone()
            .expect("the open ACF was mapped with the pack");
        let m = s.membership.clone();
        let p = s.adopt_code(
            facts,
            m,
            vec![
                touch("sys.isolate", "item"),
                touch("stitch.cli.isolate", "boundary"),
                touch("", "unowned"),
            ],
            (
                [("sys.cli".to_owned(), 1)].into(),
                [("stitch.cli.isolate".to_owned(), 1)].into(),
            ),
        );
        assert!(
            p["status"].contains("Changed: Isolation") && p["status"].contains("no System owns")
        );
        assert!(p["status"].contains("could affect CLI"));
        // The renderer gets the activity by block, in canvas time (the `acf` plugin lifts it
        // onto the nodes that contain each block: its tests).
        let v = s.overlays(std::time::Instant::now()).activity;
        assert!(matches!(
            v.changed.get("sys.isolate"),
            Some((_, Pulse::Change))
        ));
        assert!(!v.changed.contains_key("grp.model"));
        assert!(matches!(
            v.crossed.get("stitch.cli.isolate"),
            Some((_, Pulse::Boundary))
        ));
        // The blast radius: CLI could be affected, one call step away.
        assert!(matches!(v.reach.get("sys.cli"), Some((_, d)) if *d > 0.0));
        assert!(v.reach_crossed.contains_key("stitch.cli.isolate"));
        // Long after, nothing glows.
        let later = std::time::Instant::now() + std::time::Duration::from_secs(600);
        assert!(s.overlays(later).activity.changed.is_empty());
        // Block Details lists the change under the System in its Changes tab, with its code
        // location.
        let p = s.select("sys.isolate");
        assert!(p["details"].contains(">Changes · "));
        let p = s.set_details_tab(Tab::Changes);
        assert!(p["details"].contains("pw_isolate::plan"));
        assert!(p["details"].contains("crates/pw-isolate/src/lib.rs:1"));
    }

    #[test]
    fn a_torn_out_tab_moves_to_the_new_window_only_once_it_acknowledges() {
        let mut src = session();
        let path = pw_store::workspace::Workspace::discover(&src.roots[0])
            .acf
            .unwrap();
        src.open(&path).unwrap();
        src.enter("sys.patchwork");
        src.select("grp.model");

        // The render window's ACF, at its level with its selection.
        let ticket = src.tear_out(None, None, None).unwrap();
        assert!(ticket.exists());
        assert!(src.tear_out(None, None, None).is_err(), "already moving");
        assert!(
            src.finish_transfers().is_none(),
            "nothing moves before the acknowledgement"
        );
        assert!(src.doc.is_some());
        let mut dst = session();
        let p = dst.adopt_transfer(&ticket);
        let d = dst.doc.as_ref().unwrap();
        assert_eq!(d.path, path);
        assert_eq!(d.focus.as_deref(), Some("sys.patchwork"));
        assert_eq!(d.selection, ["grp.model"]);
        assert!(p["status"].contains("Moved here"));
        let p = src.finish_transfers().expect("acknowledged");
        assert!(src.doc.is_none() && p["status"].contains("Moved 1 tab"));
        assert!(!ticket.exists() && src.outgoing.is_empty());

        // A code tab with unsaved text: the draft travels, the tab closes here after.
        let a = src.roots[0].join("Cargo.toml");
        let b = src.roots[0].join("README.md");
        src.open_code(&a);
        src.open_code(&b);
        src.editor_dirty(&a, true);
        let p = src.reorder_tab(&b, Some(&a));
        assert!(p["doc-tabs"].find("README.md") < p["doc-tabs"].find("Cargo.toml"));
        let ticket = src
            .tear_out(Some(&a), Some("[workspace] # draft\n".into()), None)
            .unwrap();
        let mut dst = session();
        let p = dst.adopt_transfer(&ticket);
        assert!(p["@editor"].contains(r#""draft":"[workspace] # draft\n""#));
        let p = src.finish_transfers().unwrap();
        assert_eq!(src.code_tabs.len(), 1);
        assert!(p["@editor"].contains(r#""action":"close""#));
    }

    #[test]
    fn a_tab_dropped_on_another_window_arrives_through_its_inbox() {
        let mut src = session();
        let a = src.roots[0].join("Cargo.toml");
        src.open_code(&a);
        src.editor_dirty(&a, true);
        // Addressed to a window by process id (here the test's own, standing in for it).
        let me = std::process::id();
        let ticket = src
            .tear_out(Some(&a), Some("[workspace] # moved\n".into()), Some(me))
            .unwrap();
        assert!(src
            .notice
            .as_deref()
            .unwrap()
            .contains("to the other window"));
        let mut dst = session();
        let p = dst.poll_inbox().expect("the ticket arrived");
        assert!(p["@editor"].contains("# moved"));
        assert_eq!(dst.code_tabs.len(), 1);
        assert!(dst.poll_inbox().is_none(), "adopted once");
        src.finish_transfers().expect("acknowledged");
        assert!(src.code_tabs.is_empty() && !ticket.exists());
    }

    #[test]
    fn outside_abstractions_explode_one_level_down_until_the_level_changes() {
        let mut s = session();
        let path = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        s.open(&path).unwrap();
        s.set_focus(Some("grp.platform".into()));
        // The renderer draws Verification as context from outside (what it draws is the `acf`
        // plugin's: its tests); its details offer to expand it one level.
        s.select("sys.ui");
        shows(&mut s, &[("sys.ui", true, true, None)], vec![]);
        assert!(s.details_html().contains("Expand one level"));
        s.explode("sys.ui");
        assert_eq!(s.doc.as_ref().unwrap().exploded, ["sys.ui"]);
        // Its sub-System, drawn in its place, folds back into it.
        s.select("sys.ui.graph");
        shows(
            &mut s,
            &[("sys.ui.graph", false, true, Some("sys.ui"))],
            vec![],
        );
        assert!(s.details_html().contains("Collapse to Desktop UI"));
        s.collapse("sys.ui");
        assert!(s.doc.as_ref().unwrap().exploded.is_empty());
        // Not persistent: changing level forgets it.
        s.explode("sys.ui");
        s.set_focus(None);
        s.set_focus(Some("grp.platform".into()));
        assert!(s.doc.as_ref().unwrap().exploded.is_empty());
    }

    #[test]
    fn an_inline_stitch_shows_its_functions_with_view_definition() {
        let mut s = session();
        s.open(
            &pw_store::workspace::Workspace::discover(&s.roots[0])
                .acf
                .unwrap(),
        )
        .unwrap();
        s.select("sys.cli");
        s.set_details_tab(Tab::Connections);
        // Stitches split into Calling (the CLI calls through them) and Callers (others call
        // the CLI through them); a row opens to the functions used in its direction.
        let p = s.toggle_link("out:stitches:calling#stitch.cli.isolate");
        let d = &p["details"];
        // Nothing calls the CLI, so its empty Callers group is not shown at all.
        assert!(d.contains(">Calling<") && !d.contains(">Callers<"), "{d}");
        assert!(d.contains("inline-body"), "{d}");
        assert!(
            d.contains(r#"<button class="inline-name" title="stitch.cli.isolate""#)
                && d.contains(">Isolation</button>"),
            "{d}"
        );
        assert!(
            !d.contains(">CLI → Isolation<"),
            "the group says the direction"
        );
        assert!(!d.contains("inline-leading"), "no icon next to the Stitch");
        assert!(!d.contains("fn-dir"), "one direction: no owner headings");
        assert!(
            d.contains(r#"<span class="fn-ret">Plan</span>"#)
                && d.contains(r#"<span class="fn-args">(acf: &amp;PwDocument"#)
        );
        // The function's name is the link to its definition; its symbol is only the tooltip.
        assert!(
            d.contains(r#"data-cmd="select_block" data-args="{&quot;id&quot;:&quot;ep.isolate.plan&quot;}""#),
            "{d}"
        );
        assert!(!d.contains(">View Definition<") && !d.contains("inline-id-input"));
        assert!(
            !d.contains("inline-conn-h") && !d.contains(">Systems<"),
            "no nested Connections"
        );
        // Hover actions block a direction or one function (Nif Kit's hover row actions).
        assert!(d.contains(r#"title="Block CLI → Isolation""#), "{d}");
        assert!(d.contains(r#"title="Block CLI → plan""#));
        let key = pw_isolate::direction_key("stitch.cli.isolate", "sys.cli");
        let p = s.set_policy(&key, "block").unwrap();
        assert!(p["details"].contains(r#"row-action on" title="Unblock CLI → Isolation""#));
        s.set_policy(&key, "pass").unwrap();
        // External functions are packages: no definition to open.
        let p = s.toggle_link("out:stitches:calling#stitch.cli.external");
        assert!(p["details"].contains("clap") && p["details"].contains("External package"));
        assert!(
            !p["details"].contains("Block CLI → External"),
            "external stays real"
        );
        // Under Callers, the same kind of row lists the System's own functions others use.
        s.select("sys.isolate");
        let p = s.toggle_link("out:stitches:callers#stitch.cli.isolate");
        let d = &p["details"];
        assert!(d.contains(">Callers<"), "{d}");
        assert!(
            d.contains(">CLI</button>") && d.contains("pw_isolate::plan"),
            "{d}"
        );
        // The System's own Endpoints group lists them with the same function component.
        let endpoints = d.split(">Endpoints<").nth(1).unwrap_or_default();
        assert!(
            endpoints
                .contains(r#"<span class="fn-ret">Plan</span><span class="fn-name">plan</span>"#),
            "{endpoints}"
        );
    }

    #[test]
    fn right_click_menus_offer_what_the_target_can_do() {
        let mut s = session();
        s.open(
            &pw_store::workspace::Workspace::discover(&s.roots[0])
                .acf
                .unwrap(),
        )
        .unwrap();
        // A function row: go to it, open its definition, its callers, copy, block this call.
        let key = pw_isolate::item_key("stitch.cli.isolate", "sys.cli", "ep.isolate.plan");
        let m = s.context_menu(
            &MenuTarget::Block {
                id: "ep.isolate.plan".into(),
                key: Some(key.clone()),
            },
            MenuPlace::Panel,
        );
        for item in [
            "Go to Endpoint",
            "Open Definition",
            "Show Callers",
            "Copy Symbol",
        ] {
            assert!(m.contains(item), "{item}: {m}");
        }
        assert!(m.contains(r#"data-copy="pw_isolate::plan""#) && m.contains("Block calls to plan"));
        // The render window: a System at its level offers Explode and blocking all its callers.
        s.set_focus(Some("sys.patchwork".into()));
        assert!(shown_ids(&s).contains(&"sys.isolate".to_owned()));
        let m = s.render_menu("sys.isolate");
        assert!(
            m.contains("Select Isolation") && m.contains("Block all callers of Isolation"),
            "{m}"
        );
        s.block_callers("sys.isolate", true);
        let into: Vec<String> = s.blocked_keys().into_iter().collect();
        assert!(
            !into.is_empty() && into.iter().all(|k| k.contains("isolate")),
            "{into:?}"
        );
        let m = s.render_menu("sys.isolate");
        assert!(m.contains("Unblock all callers of Isolation"));
        s.block_callers("sys.isolate", false);
        assert!(s.blocked_keys().is_empty());
        // A connector offers its directions to block (what it stands for, as the view says).
        let key = pw_isolate::direction_key("stitch.cli.isolate", "sys.cli");
        shows(
            &mut s,
            &[],
            vec![canvas::ViewLink {
                pick: "edge:0".into(),
                from: "sys.cli".into(),
                to: "sys.isolate".into(),
                ids: vec!["stitch.cli.isolate".into()],
                keys: vec![key],
            }],
        );
        let m = s.render_menu("edge:0");
        assert!(m.contains(">Block ") && m.contains("Show Calls"), "{m}");
        // Clicking it selects its Stitch.
        s.click(Some("edge:0"));
        assert_eq!(
            s.doc.as_ref().unwrap().selected.as_deref(),
            Some("stitch.cli.isolate")
        );
        // Explode works on a container of this level; what it was drawn in place of folds back.
        s.set_focus(Some("sys.patchwork".into()));
        let group = "grp.evidence";
        s.explode(group);
        assert_eq!(s.doc.as_ref().unwrap().exploded, [group]);
        shows(&mut s, &[("sys.run", false, false, Some(group))], vec![]);
        assert!(s.render_menu("sys.run").contains("Collapse to Testing"));
        s.collapse(group);
        assert!(s.doc.as_ref().unwrap().exploded.is_empty());
    }

    #[test]
    fn an_object_offers_the_same_menu_wherever_it_is_listed() {
        let mut s = session();
        s.open(
            &pw_store::workspace::Workspace::discover(&s.roots[0])
                .acf
                .unwrap(),
        )
        .unwrap();
        let block = |id: &str| MenuTarget::Block {
            id: id.into(),
            key: None,
        };
        let labels = |m: &str| -> Vec<String> {
            m.split(r#"<span class="menu-label">"#)
                .skip(1)
                .map(|x| x.split('<').next().unwrap_or_default().to_owned())
                .collect()
        };
        // A block has its menu in the Concept Tree without being drawn at this level.
        assert!(!shown_ids(&s).contains(&"sys.isolate".to_owned()));
        let m = s.context_menu(&block("sys.isolate"), MenuPlace::Panel);
        assert!(
            m.contains("Select Isolation") && m.contains("Block all callers of Isolation"),
            "{m}"
        );
        assert!(s
            .context_menu(&block("no.such.block"), MenuPlace::Panel)
            .is_empty());
        // The render window offers all of it, and adds what acts on the level it draws.
        s.set_focus(Some("sys.patchwork".into()));
        let panel = s.context_menu(&block("grp.evidence"), MenuPlace::Panel);
        let render = s.render_menu("grp.evidence");
        assert!(render.contains(">Explode<") && !panel.contains(">Explode<"));
        // Enter is the block's own: a list reaches a level the canvas isn't on, and only what
        // has something inside offers it.
        let top = s.context_menu(&block("sys.patchwork"), MenuPlace::Panel);
        assert!(
            top.contains(">Enter<") && top.contains("enter_block"),
            "{top}"
        );
        assert!(!s
            .context_menu(&block("ep.isolate.plan"), MenuPlace::Panel)
            .contains(">Enter<"));
        s.set_focus(None);
        assert!(!shown_ids(&s).contains(&"grp.evidence".to_owned()));
        s.enter("grp.evidence");
        assert_eq!(
            s.doc.as_ref().unwrap().focus.as_deref(),
            Some("grp.evidence")
        );
        s.set_focus(Some("sys.patchwork".into()));
        let render = labels(&render);
        assert!(
            labels(&panel).iter().all(|l| render.contains(l)),
            "{panel}: {render:?}"
        );
        // A Stitch in a list offers what its connector does.
        let stitch = "stitch.cli.isolate";
        let keys: Vec<String> =
            pw_isolate::crossings(&s.doc.as_ref().unwrap().acf, &s.loaded.registry)
                .iter()
                .filter(|(b, _, _, _)| b == stitch)
                .map(|(b, _, c, _)| pw_isolate::direction_key(b, c))
                .collect();
        assert!(!keys.is_empty());
        shows(
            &mut s,
            &[],
            vec![canvas::ViewLink {
                pick: "edge:9".into(),
                from: "sys.cli".into(),
                to: "sys.isolate".into(),
                ids: vec![stitch.into()],
                keys,
            }],
        );
        let m = s.context_menu(&block(stitch), MenuPlace::Panel);
        assert!(m.contains("Show Calls") && m.contains(">Block "), "{m}");
        assert_eq!(labels(&s.render_menu("edge:9")), labels(&m));
        // An Endpoint in a list is a function, as it is in a Stitch's rows; only the row's
        // direction adds to it.
        let m = s.context_menu(&block("ep.isolate.plan"), MenuPlace::Panel);
        for item in ["Go to Endpoint", "Show Callers", "Copy Symbol"] {
            assert!(m.contains(item), "{item}: {m}");
        }
        assert!(!m.contains("Block calls"), "{m}");
        // Nothing lists a block without its menu.
        s.select_with("sys.isolate", false);
        let patch = s.patch_all();
        assert!(patch.values().any(|h| h.contains("select_block")));
        for html in patch.values() {
            for (at, _) in html.match_indices(r#"data-cmd="select_block""#) {
                let start = html[..at].rfind('<').unwrap_or(0);
                let end = at + html[at..].find('>').unwrap_or(0);
                assert!(
                    html[start..end].contains("data-menu="),
                    "{}",
                    &html[start..end]
                );
            }
        }
    }

    #[test]
    fn background_work_shows_the_header_activity_line_until_it_ends() {
        let mut s = session();
        assert_eq!(
            s.patch_activity()["activity"],
            "",
            "nothing active: no line"
        );
        let p = s.begin_work("code", "Analysing code changes");
        assert!(
            p["activity"].contains("activity-fill")
                && p["activity"].contains("Analysing code changes")
        );
        let p = s.begin_work("run", "Running suites");
        assert!(p["activity"].contains("Analysing code changes, Running suites"));
        s.end_work("code");
        let p = s.end_work("run");
        assert_eq!(p["activity"], "");
        assert!(s.patch_all().contains_key("activity"));
    }

    #[test]
    fn a_stitch_can_be_blocked_for_isolated_testing_from_its_details() {
        let mut s = session();
        let path = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        s.open(&path).unwrap();
        // A Stitch opens on its Calls; its actions are in Details, one per direction: "block
        // Isolation from calling the Indexer".
        s.select("stitch.index.isolate");
        let p = s.set_details_tab(Tab::Details);
        assert!(
            p["details"].contains("Isolated testing")
                && p["details"].contains(r#"title="Block Isolation → Code Graph Indexer""#),
            "{}",
            p["details"]
        );
        let key = pw_isolate::direction_key("stitch.index.isolate", "sys.isolate");
        let p = s.set_policy(&key, "block").unwrap();
        assert!(
            p["details"].contains(r#"title="Unblock Isolation → Code Graph Indexer""#)
                && p["details"].contains("stand-in")
        );
        assert!(s.blocked_keys().contains(&key));
        s.set_policy(&key, "pass").unwrap();
        assert!(s.blocked_keys().is_empty());
        // An Endpoint's own Details has no blocking: one function is blocked from its row in a
        // Stitch (Connections' hover action).
        s.select("ep.index.rust-facts");
        let p = s.set_details_tab(Tab::Details);
        assert!(!p["details"].contains("Isolated testing"));
        // Systems have no such control.
        assert!(!s.select("sys.core")["details"].contains("Isolated testing"));
        // A direction into an External System stays real: a note, no button, and no block.
        let ext = pw_isolate::direction_key("stitch.external.workspace", "sys.workspace");
        s.select("stitch.external.workspace");
        let p = s.set_details_tab(Tab::Details);
        assert!(p["details"].contains("External: stays real") && !p["details"].contains(">Block "));
        assert!(s.set_policy(&ext, "block").is_err());
        assert!(s.set_policy(&ext, "pass").is_ok());
        assert!(s.blocked_keys().is_empty());
    }

    #[test]
    fn explorer_shows_the_whole_repo_and_concepts_list_acf_files() {
        let mut s = session();
        let root = s.roots[0].clone();
        let all = s.patch_all();
        assert!(all["left"].contains("Cargo.toml") && all["left"].contains("README.md"));
        assert!(all["tabs"].contains(">Workspace<") && !all["tabs"].contains("Concept Tree"));

        // Folders expand in place; an ACF file in them is marked and opens in the render window.
        let p = s.toggle_dir(&root.join("examples"));
        assert!(p["left"].contains("aws-shop.acf") && p["left"].contains("ex-badge"));
        let p = s.open_path(&pw_store::workspace::Workspace::discover(&root).acf.unwrap());
        assert!(p["status"].contains("workspace.acf") && s.doc.is_some());

        // Other files open in a code tab; the ACF stays open behind the render tab.
        let p = s.open_path(&root.join("Cargo.toml"));
        assert_eq!(p["@center"], "code");
        assert!(p["doc-tabs"].contains("Cargo.toml") && p["left"].contains("ex-row active"));
        assert!(
            p["@editor"].contains(r#""action":"open""#) && p["@editor"].contains("[workspace]")
        );
        assert!(s.doc.is_some(), "the open ACF stays open");
        // Opening an ACF switches the center lane back to the render window.
        let p = s.open_path(&pw_store::workspace::Workspace::discover(&root).acf.unwrap());
        assert_eq!(p["@center"], "render");
        assert!(
            p["doc-tabs"].contains("Cargo.toml"),
            "the code tab stays open"
        );

        // Explorer search reaches any file; the Concepts panel lists only ACF files.
        assert!(s.explorer_search("session.rs")["left"].contains("apps/desktop/src/session.rs"));
        let p = s.set_left(LeftPanel::Concepts);
        assert!(p["left"].contains("aws-shop.acf") && !p["left"].contains("Cargo.toml"));
    }

    #[test]
    fn a_ticket_for_a_file_already_open_goes_to_that_level_and_says_why() {
        let mut s = session();
        let path = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        s.open(&path).unwrap();
        let dir = std::env::temp_dir().join(format!("pw-desktop-show-{}", std::process::id()));
        let t = crate::transfer::Ticket {
            id: crate::transfer::new_id(),
            kind: "acf".into(),
            path: path.clone(),
            focus: Some("sys.index".into()),
            selection: vec!["sys.index.rust".into()],
            to: Some(1),
            note: Some("claude: look here".into()),
            ..Default::default()
        };
        let ticket = crate::transfer::write(&dir, &t).unwrap();
        s.adopt_transfer(&ticket);
        let d = s.doc.as_ref().unwrap();
        assert_eq!(d.focus.as_deref(), Some("sys.plugins-repo"));
        assert_eq!(d.selection, ["sys.index.rust"]);
        assert_eq!(s.notice.as_deref(), Some("claude: look here"));
        assert!(crate::transfer::ack_path(&ticket).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_ready_button_sends_what_is_pending_and_follows_the_request() {
        use pw_store::influence as inf;
        let dir = std::env::temp_dir().join(format!("pw-desktop-ready-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("PW_DATA_DIR", dir.join("data"));
        let created = pw_store::workspace::create(&dir.join("ws"), Some("Ready")).unwrap();
        std::fs::create_dir_all(dir.join("ws/src")).unwrap();
        std::fs::write(dir.join("ws/src/a.rs"), "a\nb\n").unwrap();
        pw_host::influence::set_caller("user:pat");
        let mut s = Session::new(created.workspace);
        let file = s.roots[0].join("src/a.rs");
        s.open_path(&file);
        s.save_file(&file, "a\nB\n");
        let p = s.poll_ready().expect("the first look renders");
        assert!(p.get("ready").unwrap().contains(">1<"), "{p:?}");
        assert!(s.poll_ready().is_none(), "nothing changed");

        s.set_ready_note("the b line".to_owned());
        let p = s.ready_send();
        assert_eq!(p.get("ready").unwrap(), "Sent");
        assert!(p.contains_key("ready-form"), "the note is cleared");
        let (_, reviews) = inf::stream(&s.ws).unwrap();
        assert_eq!(reviews[0].text.as_deref(), Some("the b line"));
        assert_eq!(reviews[0].established, "desktop");

        // Nothing more to send: said, and the note kept for another try.
        s.set_ready_note(String::new());
        let p = s.ready_send();
        assert!(
            p.get("status").unwrap().contains("influence.request-empty"),
            "{p:?}"
        );
    }

    #[test]
    fn a_persons_code_saves_revise_their_own_proposal_and_withdraw_it() {
        use pw_store::influence as inf;
        let dir = std::env::temp_dir().join(format!("pw-desktop-drafts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Influence editing is on by default; never the user's own preferences.
        std::env::set_var("PW_DATA_DIR", dir.join("data"));
        let created = pw_store::workspace::create(&dir.join("ws"), Some("Drafts")).unwrap();
        let src = dir.join("ws/src");
        std::fs::create_dir_all(&src).unwrap();
        let file = src.join("a.rs");
        std::fs::write(
            &file,
            "a
b
c
d
e
",
        )
        .unwrap();
        pw_host::influence::set_caller("user:pat");
        let mut s = Session::new(created.workspace);
        let file = s.roots[0].join("src/a.rs");
        s.open_path(&file);
        let mine = |s: &Session| -> Vec<inf::Proposal> {
            inf::proposals(&s.ws)
                .unwrap()
                .iter()
                .filter(|p| p.state().lifecycle == "pending")
                .cloned()
                .collect()
        };
        // A Save is a proposal: the file is untouched.
        s.save_file(
            &file,
            "a
B
c
d
e
",
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "a
b
c
d
e
"
        );
        let first = mine(&s);
        assert_eq!(first.len(), 1);
        // The tab now shows the draft; an edit elsewhere is a proposal of its own and leaves
        // the first one as it was (never swept into one region).
        s.save_file(
            &file,
            "a
B
c
D
e
",
        );
        let two = mine(&s);
        assert_eq!(two.len(), 2, "{:?}", s.last_error);
        let p1 = two.iter().find(|p| p.id == first[0].id).unwrap();
        assert_eq!(p1.revisions.len(), 1);
        let p2 = two.iter().find(|p| p.id != first[0].id).unwrap();
        assert_eq!(p2.current().change["text"], "D");
        assert_eq!(p2.current().anchor.before, "d");
        // An edit of the first draft is its new revision.
        s.save_file(
            &file,
            "a
BB
c
D
e
",
        );
        let p1 = mine(&s).into_iter().find(|p| p.id == first[0].id).unwrap();
        assert_eq!(p1.revisions.len(), 2, "{:?}", s.last_error);
        assert_eq!(p1.current().change["text"], "BB");
        // Back to the file's text there: withdrawn, the other one kept.
        s.save_file(
            &file,
            "a
b
c
D
e
",
        );
        let left = mine(&s);
        assert_eq!(left.len(), 1, "{:?}", s.last_error);
        assert_eq!(left[0].id, p2.id);
        // Someone else's proposal after the person's own is marked where the tab shows it, in
        // the editor's offsets, never laid into the text.
        let text = std::fs::read_to_string(&file).unwrap();
        let at = text.find('e').unwrap();
        let anchor = inf::Anchor::code(&s.ws.acf_identity(&file), &text, at, at + 1).unwrap();
        inf::propose(
            pw_host::acf::sessions(),
            &s.ws,
            pw_store::changes::Actor::User,
            &inf::Author::new("claude-opus-5-5", "declared"),
            "code",
            anchor,
            json!({ "text": "E" }),
            vec![],
            None,
            vec![],
        )
        .unwrap();
        let marks = s.others_on(&file, &text);
        assert_eq!(marks.len(), 1, "{marks:?}");
        assert_eq!(marks[0]["from"], at);
        assert_eq!(marks[0]["author"], "claude-opus-5-5");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "a
b
c
d
e
"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn code_tabs_track_dirty_state_save_and_refuse_conflicts() {
        let dir = std::env::temp_dir().join(format!("pw-desktop-tabs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "alpha\r\n").unwrap();
        std::fs::write(dir.join("b.md"), "beta").unwrap();
        let mut s = Session::new(Workspace::implicit(&dir));
        let a = s.roots[0].join("a.txt");
        let b = s.roots[0].join("b.md");

        let p = s.open_path(&a);
        assert!(
            p["@editor"].contains(r#""source":"alpha\r\n""#),
            "exact text, CRLF kept"
        );
        s.open_path(&b);
        assert_eq!(s.code_tabs.len(), 2);
        // Re-opening switches instead of opening twice.
        let p = s.open_path(&a);
        assert_eq!(s.code_tabs.len(), 2);
        assert!(p["@editor"].contains(r#""action":"show""#) && !p["@editor"].contains("open"));

        // Dirty, then a first close only warns; saving clears it and writes the bytes.
        assert!(s.editor_dirty(&a, true)["doc-tabs"].contains("doc-dirty"));
        assert!(s.close_tab(&a)["status"].contains("unsaved changes"));
        assert_eq!(s.code_tabs.len(), 2);
        let p = s.save_file(&a, "ALPHA\r\n");
        assert!(
            p["@editor"].contains(r#""action":"saved""#) && !p["doc-tabs"].contains("doc-dirty")
        );
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "ALPHA\r\n");

        // A change made elsewhere is never overwritten.
        std::fs::write(&a, "changed elsewhere").unwrap();
        assert!(s.save_file(&a, "mine")["status"].contains("conflict"));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "changed elsewhere");

        // Closing the active tab hands over to its left neighbour, then to the render window.
        s.activate_tab(Some(&b));
        let p = s.close_tab(&b);
        assert_eq!(s.active_code.as_deref(), Some(a.as_path()));
        assert!(p["@editor"].contains(r#""action":"close""#));
        let p = s.close_tab(&a);
        assert_eq!(p["@center"], "render");
        assert!(s.code_tabs.is_empty());

        // Binary files are refused with a message, not opened.
        std::fs::write(dir.join("c.bin"), [0u8, 1]).unwrap();
        assert!(s.open_path(&s.roots[0].join("c.bin"))["status"].contains("binary"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn workspace_finds_plugins_and_acf_files() {
        let s = session();
        let names: Vec<_> = s
            .plugin_dirs
            .iter()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        assert!(
            names.iter().any(|n| n.ends_with("/plugins"))
                && names.iter().any(|n| n.ends_with("examples/plugins")),
            "{names:?}"
        );
        assert!(
            s.loaded.diagnostics.is_empty(),
            "{:?}",
            s.loaded.diagnostics
        );
        assert!(s.files.iter().any(|f| f.rel == "examples/aws-shop.acf"));
        // The Work Space ACF is beside the repositories (ADR 0028), so Concepts lists it, and the
        // Explorer's Work Space group holds the root's own files and none of the repositories.
        let acf = Workspace::discover(&s.roots[0]).acf.unwrap();
        assert!(s.files.iter().any(|f| f.abs == acf), "{:?}", s.files);
        let top = s
            .explorer_roots
            .iter()
            .find(|r| r.group == WORK_SPACE_GROUP);
        let top = top.expect("the Work Space root is listed");
        assert!(
            top.exclude.iter().any(|e| e == "PatchWork"),
            "{:?}",
            top.exclude
        );
        assert!(
            !top.exclude.iter().any(|e| e == "architecture"),
            "{:?}",
            top.exclude
        );
        // Reference clones are roots of their own, never scanned as part of the primary repo.
        assert!(s.files.iter().all(|f| !f.rel.starts_with("references/")));
        assert!(
            names.iter().all(|n| !n.contains("/references/")),
            "{names:?}"
        );
    }

    #[test]
    fn references_are_a_collapsible_read_only_group_reached_by_search() {
        let mut s = session();
        assert_eq!(s.ws.name, "PatchWork");
        let refs = s.explorer_roots.iter().filter(|r| r.reference).count();
        let p = s.set_left(LeftPanel::Explorer);
        assert!(
            !p["left"].contains(r#"ex-name">references<"#),
            "clones folder hidden"
        );
        if refs == 0 {
            return; // reference library not cloned here
        }
        assert!(p["left"].contains(">References<") && !p["left"].contains(r#"class="ex-ro""#));
        let p = s.toggle_dir(&pw_ui::explorer::group_key(pw_store::workspace::REFERENCES));
        assert!(p["left"].contains(r#"class="ex-ro""#));
        if s.ws.root("scip").is_some_and(|r| r.exists) {
            assert!(s.explorer_search("scip.proto")["left"].contains("scip/scip.proto"));
            let path = s.ws.root("scip").unwrap().path.join("scip.proto");
            let p = s.open_path(&path);
            assert!(p["@editor"].contains(r#""readOnly":true"#) && p["doc-tabs"].contains("REF"));
            assert!(p["editor-bar"].contains("Read-only reference"));
        }
    }

    #[test]
    fn warnings_dismiss_until_their_content_changes_and_keep_recent_errors() {
        let mut s = session();
        std::sync::Arc::get_mut(&mut s.loaded)
            .expect("no run holds it")
            .diagnostics
            .push(Diagnostic {
                rule: "pack.namespace-valid",
                subject: "bad".into(),
                message: "namespace".into(),
            });
        s.last_error = Some("run failed: no cargo".into());
        assert!(s.problem_count().contains(r#"data-sev="error""#));
        let html = s.problems_html();
        assert!(html.contains("<h3>Plugins</h3>") && html.contains("run failed: no cargo"));
        // Dismissed: hidden while it stays the same; the error is not re-added.
        let p = s.dismiss_warnings("@all");
        assert!(
            p["problems"].contains("No warnings.")
                && p["problem-count"].contains(r#"data-sev="none""#)
        );
        assert!(s.problems_html().contains("No warnings."));
        // New content shows again.
        std::sync::Arc::get_mut(&mut s.loaded)
            .expect("no run holds it")
            .diagnostics
            .push(Diagnostic {
                rule: "pack.namespace-valid",
                subject: "worse".into(),
                message: "namespace".into(),
            });
        assert!(s.problems_html().contains("<b>worse</b>"));
    }

    #[test]
    fn a_plugins_highlighter_colours_code_tabs_of_its_file_type() {
        let mut s = session();
        let acf = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        assert_eq!(
            s.host.highlighter_for(&acf).as_deref(),
            Some("test-stand-ins:highlight")
        );
        let p = s.open_code(&acf);
        // The stand-in marks the outline's first quoted name.
        assert!(
            p["@editor"].contains(r#""tokens":[["#) && p["@editor"].contains(r#","key"]]"#),
            "{}",
            p["@editor"]
        );
        let p = s.open_code(&s.roots[0].join("Cargo.toml"));
        assert!(
            !p["@editor"].contains("tokens"),
            "no highlighter: plain text"
        );
    }

    #[test]
    fn overlay_layers_beside_the_open_file_reach_its_view() {
        let mut s = session();
        let dir = std::env::temp_dir().join(format!("pw-desktop-layers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("patchwork.acf");
        std::fs::copy(
            pw_store::workspace::Workspace::discover(&s.roots[0])
                .acf
                .unwrap(),
            &path,
        )
        .unwrap();
        s.open(&path).unwrap();
        assert!(s.overlays(std::time::Instant::now()).layers.is_empty());
        // Another plugin (or an agent, through `acf-graph:mark`) writes a layer beside the file.
        let mark = canvas::Mark {
            id: "sys.isolate".into(),
            badge: Some("2 alerts".into()),
            tone: canvas::Tone::Bad,
            halo: true,
        };
        canvas::write_layer(&path, "zap", vec![mark.clone()]).unwrap();
        s.poll_acf();
        let o = s.overlays(std::time::Instant::now());
        assert_eq!(o.layers.len(), 1);
        assert_eq!(o.layers[0].marks, [mark]);
        canvas::write_layer(&path, "zap", vec![]).unwrap();
        s.poll_acf();
        assert!(s.overlays(std::time::Instant::now()).layers.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_data_marks_the_node_that_holds_it_and_lists_in_errors() {
        let mut s = session();
        let path = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        s.open(&path).unwrap();
        s.enter("sys.patchwork");
        let d = s.doc.as_mut().unwrap();
        d.problems.push(Diagnostic {
            rule: "system.code-present",
            subject: "sys.cli".into(),
            message: "its code is not in the Work Space".into(),
        });
        // The renderer is told which block holds it and what is missing (the `acf` plugin rings
        // the node that contains it: its tests).
        let o = s.overlays(std::time::Instant::now());
        assert_eq!(
            o.missing.get("sys.cli").map(Vec::as_slice),
            Some(["code missing".to_owned()].as_slice())
        );
        assert!(!o.missing.contains_key("grp.model"));
        s.select("sys.cli");
        s.set_details_tab(Tab::Errors);
        let html = s.details_html();
        assert!(
            html.contains("In this Work Space · 1")
                && html.contains("its code is not in the Work Space")
        );
    }

    #[test]
    fn the_active_view_owns_the_rail_and_files_open_by_type() {
        let mut s = session();
        let acf = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        let p = s.open_path(&acf);
        assert_eq!(
            p["@rail"], "acf",
            "an ACF view shows Concept Tree and Block Details"
        );
        assert_eq!(
            s.graph_view.as_ref().map(|v| v.id()),
            Some("knowledge-graph@1")
        );
        // A source file opens in the text viewer; its rail is the file's facts.
        let lib = s.roots[0].join("crates/pw-host/src/lib.rs");
        let p = s.open_path(&lib);
        assert_eq!(p["@center"], "code");
        assert_eq!(p["@rail"], "file");
        let rail = &p["rail-file"];
        assert!(
            rail.contains("crates/pw-host/src/lib.rs") && rail.contains("Patchwork · PatchWork")
        );
        assert!(
            rail.contains(">Plugin Host<"),
            "the System whose code it is: {rail}"
        );
        assert!(rail.contains(r#"view-chip active" title="text@1""#));
        // An ACF in a code tab offers its graph views; choosing one opens the render window.
        let p = s.open_code(&acf);
        assert!(p["rail-file"].contains("Open in Knowledge graph"));
        let p = s.open_with(&acf, "knowledge-graph@1");
        assert_eq!(p["@center"], "render");
        assert_eq!(p["@rail"], "acf");
    }

    /// A render plugin that records what the core pushes, takes lane input, and asks the core
    /// to select a block when its file opens.
    struct Probe(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

    impl pw_render::RenderPlugin for Probe {
        fn id(&self) -> &'static str {
            "probe@1"
        }
        fn push(&mut self, push: &pw_render::Push, core: &mut dyn pw_render::RenderCore) -> bool {
            let mut log = self.0.lock().unwrap();
            match push {
                pw_render::Push::Open { .. } => {
                    log.push("open".into());
                    core.select("sys.patchwork");
                    core.set_status("probe opened");
                    false
                }
                pw_render::Push::Selection { ids } => {
                    log.push(format!("selection {}", ids.join(",")));
                    false
                }
                pw_render::Push::Command { name, id } => {
                    log.push(format!("{name} {id:?}"));
                    false
                }
                pw_render::Push::Input(_) | pw_render::Push::Pointer { .. } => {
                    log.push("input".into());
                    true
                }
                _ => false,
            }
        }
    }

    #[test]
    fn the_core_pushes_to_the_view_and_applies_its_calls_after_it_returns() {
        let mut s = session();
        let acf = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        s.open(&acf).unwrap();
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        s.graph_view = Some(Box::new(Probe(log.clone())));
        let (taken, p) = s.push_view(ViewSlot::Graph, pw_render::Push::Open { path: &acf });
        assert!(!taken);
        // Its select ran after it returned, and the new selection was not pushed back into it
        // while its calls were applied (no re-entry).
        assert_eq!(
            s.doc.as_ref().unwrap().selected.as_deref(),
            Some("sys.patchwork")
        );
        assert!(p["status"].contains("probe opened"));
        assert_eq!(*log.lock().unwrap(), ["open"]);
        s.select("sys.external");
        assert_eq!(
            log.lock().unwrap().last().unwrap(),
            "selection sys.external"
        );
        // Input it takes is not handled by the core.
        let (taken, _) = s.push_view(
            ViewSlot::Graph,
            pw_render::Push::Input(pw_render::LaneInput::Leave),
        );
        assert!(taken);
    }

    #[test]
    fn a_tag_filters_the_view_and_the_tree_and_the_same_tag_clears_it() {
        let mut s = session();
        let acf = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        s.open(&acf).unwrap();
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        s.graph_view = Some(Box::new(Probe(log.clone())));
        s.tag_filter("tag.partial");
        assert_eq!(s.tree_tag.as_deref(), Some("tag.partial"));
        s.tag_filter("tag.partial");
        assert_eq!(s.tree_tag, None);
        assert_eq!(
            *log.lock().unwrap(),
            [r#"tag-filter Some("tag.partial")"#, "tag-filter None"]
        );
    }

    #[test]
    fn what_a_renderer_holds_beyond_the_file_is_selected_and_kept_like_a_block() {
        let mut s = session();
        let acf = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        s.open(&acf).unwrap();
        s.select("fact:a");
        assert_eq!(s.doc.as_ref().unwrap().selected.as_deref(), Some("fact:a"));
        assert!(s.details_html().contains("a fact"));
        // Not everything goes: nothing holds this id.
        s.select("nothing");
        assert_eq!(s.doc.as_ref().unwrap().selected.as_deref(), Some("fact:a"));
        // Back returns to it, past a block.
        s.select("sys.patchwork");
        s.back();
        assert_eq!(s.doc.as_ref().unwrap().selected.as_deref(), Some("fact:a"));
        // It survives the file changing under it.
        let same = s.doc.as_ref().unwrap().acf.clone();
        s.adopt(same);
        assert_eq!(s.doc.as_ref().unwrap().selected.as_deref(), Some("fact:a"));
    }

    #[test]
    fn a_selector_opens_its_file_at_its_anchor_or_says_it_names_none() {
        let mut s = session();
        let acf = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        s.open(&acf).unwrap();
        s.open_ref("rust:pw_core::registry::Registry");
        assert!(s
            .notice
            .as_deref()
            .unwrap_or_default()
            .contains("names no file"));
        s.notice = None;
        s.open_ref("no/such/file.md#x");
        assert!(s.notice.is_some());
        let p = s.open_ref("docs/contracts/renderer.md#the-canvas-pw_rendercanvas-phase-c2");
        assert!(s.code_tabs.iter().any(|t| t.path.ends_with("renderer.md")));
        assert!(p["@editor"].contains("reveal"), "at the heading");
    }

    #[test]
    fn back_returns_to_the_place_before_each_jump() {
        let mut s = session();
        let path = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        s.open(&path).unwrap();
        let at = |s: &Session| {
            let d = s.doc.as_ref().unwrap();
            (d.focus.clone(), d.selected.clone())
        };
        assert!(
            s.toolbar_html().contains(" disabled"),
            "nothing to go back to yet"
        );
        s.select("sys.patchwork");
        s.enter("sys.patchwork");
        s.select("grp.surfaces");
        // A jump into another level: selecting a System not drawn here moves the graph to it.
        s.select("sys.cli");
        let deep = at(&s);
        assert_eq!(deep.1.as_deref(), Some("sys.cli"));
        assert!(!s.toolbar_html().contains(" disabled"));
        // A deselect is a place too.
        s.click_with(None, false);
        s.back();
        assert_eq!(at(&s), deep);
        s.back();
        assert_eq!(
            at(&s),
            (Some("sys.patchwork".into()), Some("grp.surfaces".into()))
        );
        s.back();
        assert_eq!(
            at(&s),
            (Some("sys.patchwork".into()), Some("sys.patchwork".into()))
        );
        s.back();
        assert_eq!(at(&s), (None, Some("sys.patchwork".into())));
        s.back();
        assert_eq!(at(&s), (None, None));
        // Repeating a place is remembered once; Ctrl-click (additive) is not a jump.
        s.select("sys.patchwork");
        s.select("sys.patchwork");
        assert_eq!(s.doc.as_ref().unwrap().back.len(), 1);
        s.select_with("sys.external", true);
        assert_eq!(s.doc.as_ref().unwrap().back.len(), 1);
    }

    #[test]
    fn open_enter_select_stitch_and_go_up() {
        let mut s = session();
        let path = pw_store::workspace::Workspace::discover(&s.roots[0])
            .acf
            .unwrap();
        let p = s.open(&path).unwrap();
        assert!(p["status"].contains("workspace.acf"));
        let d = s.doc.as_ref().unwrap();
        assert_eq!(d.profile, "acf-graph:knowledge-graph");
        // (What each level draws is the `acf` plugin's: its tests. The core enters what the view
        // says is a container, and keeps the level the view reports.)
        assert!(shown_ids(&s).contains(&"sys.patchwork".to_owned()));
        s.enter("sys.patchwork");
        assert_eq!(
            s.doc.as_ref().unwrap().focus.as_deref(),
            Some("sys.patchwork")
        );
        assert!(p["info"].contains("Top") || s.info_html().contains("Top"));
        assert!(s.info_html().contains("acf-graph:knowledge-graph"));
        s.set_focus(Some("grp.surfaces".into()));

        // (What Connections lists — related links first, Referenced By tags, a Stitch's Systems
        // and Endpoints — is the `acf` plugin's panel content: its tests.)

        // Selecting a Stitch shows it in Details (the Simple tree concealing it, the Full tree
        // listing it under both Systems: the `acf` plugin's tree, its tests).
        let p = s.select("stitch.cli.render");
        assert!(p["details"].contains("pw_render::canvas"));
        assert!(
            !p["details"].contains("&quot;related&quot;"),
            "Stitches have no related tab"
        );
        assert!(
            p["details"].contains("fn-row fn-link"),
            "a Stitch opens on its Calls"
        );

        // Tree search narrows to matching blocks.
        let p = s.tree_search("type:endpoint name:camera");
        assert_eq!(p["tree"].matches("tree-row").count(), 1);
        s.tree_search("");

        // Picking a deeper System from the tree navigates the graph to its level.
        s.select("sys.ui.tree");
        assert!(s.doc.as_ref().unwrap().focus.is_some());
        assert!(shown_ids(&s).contains(&"sys.ui.tree".to_owned()));
        // Up follows the view's breadcrumb to the top.
        for _ in 0..8 {
            if s.doc.as_ref().unwrap().focus.is_none() {
                break;
            }
            s.up();
        }
        assert_eq!(s.doc.as_ref().unwrap().focus, None);
    }
}

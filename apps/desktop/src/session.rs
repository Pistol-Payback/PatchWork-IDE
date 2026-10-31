//! All desktop state, owned by Rust (ADR 0004): Work Space, open ACF, selection, focus, tree
//! expansion, view. Every user action is a method here that returns the [`Patch`] of HTML
//! fragments to swap; the render thread reads the same state to draw.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use pw_core::acf::ConceptFile;
use pw_core::registry::Diagnostic;
use pw_plugins::Loaded;
use pw_render::scene::{self, Point, Scene, SceneInput};
use pw_render::view::{self, Hit, Rect, ViewState};
use pw_ui::details::Tab;
use pw_ui::files::FileEntry;
use pw_ui::{cmd, esc, Patch};
use serde_json::json;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftPanel {
    Files,
    Types,
    Profiles,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainTab {
    Concept,
    Scripts,
    Plugins,
    Settings,
}

pub struct Doc {
    pub path: PathBuf,
    pub acf: ConceptFile,
    pub problems: Vec<Diagnostic>,
    pub profile: String,
    pub focus: Option<String>,
    pub selected: Option<String>,
    pub expanded: HashSet<String>,
    pub scene: Scene,
    pub positions: Vec<Point>,
    pub view: ViewState,
}

pub struct Session {
    pub roots: Vec<PathBuf>,
    pub plugin_dirs: Vec<PathBuf>,
    pub loaded: Loaded,
    pub files: Vec<FileEntry>,
    pub files_truncated: bool,
    pub query: String,
    /// Concept Tree search (UniQuery terms) and Simple/Full row mode.
    pub tree_query: String,
    pub tree_full: bool,
    pub doc: Option<Doc>,
    pub left: LeftPanel,
    pub tab: MainTab,
    pub details_tab: Tab,
    /// Render surface rectangle in its own pixels (`[0, 0, w, h]`).
    pub region: Rect,
    pub hovered: Option<Hit>,
    pub last_error: Option<String>,
}

/// Plugin folders in a Work Space: every directory named `plugins` within two levels of a root.
pub fn find_plugin_dirs(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in roots {
        let mut level = vec![root.clone()];
        for _ in 0..3 {
            let mut next = Vec::new();
            for dir in level {
                let Ok(rd) = std::fs::read_dir(&dir) else {
                    continue;
                };
                let mut subs: Vec<PathBuf> = rd
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                subs.sort();
                for p in subs {
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                    if name == "plugins" {
                        out.push(p);
                    } else if !name.starts_with('.')
                        && !matches!(name, "target" | "node_modules" | "dist")
                    {
                        next.push(p);
                    }
                }
            }
            level = next;
        }
    }
    out
}

impl Session {
    pub fn new(roots: Vec<PathBuf>, plugin_dirs: Vec<PathBuf>) -> Self {
        let loaded = pw_plugins::load(&plugin_dirs);
        let (files, files_truncated) = pw_ui::files::discover(&roots);
        Session {
            roots,
            plugin_dirs,
            loaded,
            files,
            files_truncated,
            query: String::new(),
            doc: None,
            left: LeftPanel::Files,
            tab: MainTab::Concept,
            details_tab: Tab::Details,
            tree_query: String::new(),
            tree_full: false,
            region: [0.0, 0.0, 1.0, 1.0],
            hovered: None,
            last_error: None,
        }
    }

    /// Reload plugins and rescan files (header refresh button).
    pub fn refresh(&mut self) -> Patch {
        self.loaded = pw_plugins::load(&self.plugin_dirs);
        let (files, truncated) = pw_ui::files::discover(&self.roots);
        self.files = files;
        self.files_truncated = truncated;
        if let Some(path) = self.doc.as_ref().map(|d| d.path.clone()) {
            let _ = self.open(&path);
        }
        self.patch_all()
    }

    pub fn open(&mut self, path: &Path) -> Result<Patch, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let acf: ConceptFile =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let problems = acf.validate(&self.loaded.registry);
        let profile = self.loaded.admissions(&acf).1;
        let mut doc = Doc {
            path: path.to_path_buf(),
            acf,
            problems,
            profile,
            focus: None,
            selected: None,
            expanded: HashSet::new(),
            scene: empty_scene(),
            positions: vec![],
            view: ViewState::default(),
        };
        // Expand the roots so the tree is not a single collapsed line.
        for r in pw_ui::tree::roots(&doc.acf, &self.loaded.registry) {
            doc.expanded.insert(r);
        }
        self.doc = Some(doc);
        self.reproject();
        self.last_error = None;
        Ok(self.patch_all())
    }

    fn profile(&self) -> Option<&pw_plugins::RegisteredProfile> {
        let d = self.doc.as_ref()?;
        self.loaded.profiles.iter().find(|p| p.id == d.profile)
    }

    /// Rebuild scene and layout for the current focus.
    pub fn reproject(&mut self) {
        let Some(profile) = self.profile().cloned() else {
            return;
        };
        let Some(d) = self.doc.as_mut() else { return };
        let mut input = SceneInput {
            acf: &d.acf,
            registry: &self.loaded.registry,
            profile_id: &profile.id,
            profile: &profile.profile,
            focus: d.focus.as_deref(),
        };
        let mut reset_focus = false;
        let scene = scene::project(&input).unwrap_or_else(|_| {
            // The focus no longer exists or is not enterable under this profile: go to the top.
            reset_focus = true;
            input.focus = None;
            scene::project(&input).unwrap_or_else(|_| empty_scene())
        });
        if reset_focus {
            d.focus = None;
        }
        let plugin = pw_render::builtin(&profile.profile.plugin)
            .unwrap_or_else(|| Box::new(pw_render::BlockGraph));
        d.positions = plugin.layout(&scene);
        d.scene = scene;
    }

    // ---- actions -------------------------------------------------------------------------

    pub fn select(&mut self, id: &str) -> Patch {
        let Some(profile) = self.profile().cloned() else {
            return Patch::new();
        };
        let reg = &self.loaded.registry;
        let Some(d) = self.doc.as_mut() else {
            return Patch::new();
        };
        if !d.acf.blocks.iter().any(|b| b.id == id) {
            return Patch::new();
        }
        d.selected = Some(id.to_owned());
        let visible = d.scene.nodes.iter().any(|n| n.id == id);
        let is_node = profile.profile.nodes.iter().any(|r| {
            d.acf
                .blocks
                .iter()
                .any(|b| b.id == id && reg.is_a(&b.ty, &r.ty))
        });
        if is_node && !visible {
            // Navigate the graph to the level where this block is a node.
            d.focus = scene::enter_parent(&d.acf, reg, &profile.profile, id);
            d.view = ViewState::default();
        }
        for k in pw_ui::tree::reveal(&d.acf, reg, id) {
            d.expanded.insert(k);
        }
        self.reproject();
        self.patch_selection()
    }

    pub fn enter(&mut self, id: &str) -> Patch {
        let enterable = self
            .doc
            .as_ref()
            .is_some_and(|d| d.scene.nodes.iter().any(|n| n.id == id && n.enterable));
        if !enterable {
            return Patch::new();
        }
        self.set_focus(Some(id.to_owned()))
    }

    pub fn set_focus(&mut self, id: Option<String>) -> Patch {
        let Some(d) = self.doc.as_mut() else {
            return Patch::new();
        };
        d.focus = id;
        d.view = ViewState::default();
        self.reproject();
        self.patch_selection()
    }

    pub fn up(&mut self) -> Patch {
        let Some(d) = self.doc.as_ref() else {
            return Patch::new();
        };
        let crumbs = &d.scene.breadcrumb;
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
            d.view = ViewState::default();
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

    pub fn set_profile(&mut self, id: &str) -> Patch {
        if !self.loaded.profiles.iter().any(|p| p.id == id) {
            return Patch::new();
        }
        if let Some(d) = self.doc.as_mut() {
            d.profile = id.to_owned();
            d.focus = None;
            d.view = ViewState::default();
        }
        self.reproject();
        self.patch_all()
    }

    pub fn search(&mut self, query: &str) -> Patch {
        self.query = query.to_owned();
        let mut p = Patch::new();
        p.insert("left", self.left_body());
        p
    }

    pub fn set_left(&mut self, panel: LeftPanel) -> Patch {
        self.left = panel;
        let mut p = Patch::new();
        p.insert("rail", self.rail_html());
        p.insert("left-head", self.left_head());
        p.insert("left", self.left_body());
        p
    }

    pub fn set_tab(&mut self, tab: MainTab) -> Patch {
        self.tab = tab;
        let mut p = Patch::new();
        p.insert("tabs", self.tabs_html());
        p.insert("tab-page", self.tab_page());
        p.insert(
            "@tab",
            if tab == MainTab::Concept {
                "concept".into()
            } else {
                "page".into()
            },
        );
        p
    }

    /// Render-window click (already hit-tested).
    pub fn click(&mut self, hit: Option<Hit>) -> Patch {
        let Some(d) = self.doc.as_mut() else {
            return Patch::new();
        };
        match hit {
            Some(Hit::Node(i)) => {
                let id = d.scene.nodes[i].id.clone();
                self.select(&id)
            }
            Some(Hit::Edge(k)) => match d.scene.edges[k].blocks.first().cloned() {
                Some(id) => self.select(&id),
                None => Patch::new(),
            },
            None => {
                d.selected = None;
                self.reproject();
                self.patch_selection()
            }
        }
    }

    pub fn double_click(&mut self, hit: Option<Hit>) -> Patch {
        match (hit, self.doc.as_ref()) {
            (Some(Hit::Node(i)), Some(d)) => {
                let id = d.scene.nodes[i].id.clone();
                self.enter(&id)
            }
            _ => Patch::new(),
        }
    }

    // ---- render-window geometry --------------------------------------------------------------

    pub fn camera(&self) -> Option<view::Camera> {
        let d = self.doc.as_ref()?;
        Some(view::camera(self.region, &d.positions, d.view))
    }

    pub fn hit(&self, px: [f32; 2]) -> Option<Hit> {
        let d = self.doc.as_ref()?;
        let cam = self.camera()?;
        view::hit_test(&d.scene, &d.positions, cam, px)
    }

    // ---- fragments ------------------------------------------------------------------------

    pub fn patch_all(&self) -> Patch {
        let mut p = self.patch_selection();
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
        p.insert(
            "@tab",
            if self.tab == MainTab::Concept {
                "concept".into()
            } else {
                "page".into()
            },
        );
        p
    }

    /// Everything that depends on selection or focus.
    pub fn patch_selection(&self) -> Patch {
        let mut p = Patch::new();
        p.insert("tree", self.tree_html());
        p.insert("details", self.details_html());
        p.insert("info", self.info_html());
        p.insert("toolbar", self.toolbar_html());
        p.insert("status", self.status_html());
        p.insert("problems", self.problems_html());
        p.insert("problem-count", self.problem_count());
        if self.left == LeftPanel::Profiles {
            p.insert("left", self.left_body());
        }
        p
    }

    fn workspace_html(&self) -> String {
        let name = self
            .roots
            .first()
            .and_then(|r| r.file_name())
            .map_or("Work Space".to_owned(), |n| {
                n.to_string_lossy().into_owned()
            });
        let roots: Vec<_> = self
            .roots
            .iter()
            .map(|r| esc(&r.to_string_lossy()))
            .collect();
        format!(
            r#"<span class="ws-name" title="{}">{}</span>"#,
            roots.join("\n"),
            esc(&name)
        )
    }

    fn tabs_html(&self) -> String {
        [
            (MainTab::Concept, "Concept Tree", "concept"),
            (MainTab::Scripts, "Scripts", "scripts"),
            (MainTab::Plugins, "Plugins", "plugins"),
            (MainTab::Settings, "Settings", "settings"),
        ]
        .iter()
        .map(|(t, label, id)| {
            let badge = if *t == MainTab::Plugins {
                format!(
                    r#" <span class="badge">{}</span>"#,
                    self.loaded.plugins.len()
                )
            } else {
                String::new()
            };
            format!(
                r#"<button class="tab{}" {}>{label}{badge}</button>"#,
                if *t == self.tab { " active" } else { "" },
                cmd("main_tab", json!({ "tab": id }))
            )
        })
        .collect()
    }

    fn rail_html(&self) -> String {
        [
            (LeftPanel::Files, "🗀", "Explorer", "files"),
            (LeftPanel::Types, "◇", "Block types", "types"),
            (LeftPanel::Profiles, "◎", "Render profiles", "profiles"),
        ]
        .iter()
        .map(|(p, icon, title, id)| {
            format!(
                r#"<button class="rail-btn{}" title="{title}" {}>{icon}</button>"#,
                if *p == self.left { " active" } else { "" },
                cmd("left_panel", json!({ "panel": id }))
            )
        })
        .collect()
    }

    fn left_head(&self) -> String {
        match self.left {
            LeftPanel::Files => format!(
                r#"<input id="file-search" class="search" placeholder="Search name or path" value="{}" data-input-cmd="search_files">"#,
                esc(&self.query)
            ),
            LeftPanel::Types => r#"<div class="lane-title">Block types</div>"#.into(),
            LeftPanel::Profiles => r#"<div class="lane-title">Render profiles</div>"#.into(),
        }
    }

    fn left_body(&self) -> String {
        match self.left {
            LeftPanel::Files => pw_ui::files::render(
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

    fn tab_page(&self) -> String {
        match self.tab {
            MainTab::Concept => String::new(),
            MainTab::Plugins => format!(r#"<div class="page"><h2>Plugins</h2>{}</div>"#, pw_ui::panels::plugins(&self.loaded)),
            MainTab::Scripts => r#"<div class="page"><h2>Scripts</h2><div class="panel-notice">PatchScript (Nif Script for ACF block trees) runs here once <code>pw-script</code> lands: actions from plugins, scoped to block types, against a candidate revision.</div></div>"#.into(),
            MainTab::Settings => {
                let dirs: String = self.plugin_dirs.iter().map(|p| format!("<li><code>{}</code></li>", esc(&p.to_string_lossy()))).collect();
                let roots: String = self.roots.iter().map(|p| format!("<li><code>{}</code></li>", esc(&p.to_string_lossy()))).collect();
                format!(r#"<div class="page"><h2>Settings</h2><h3>Work Space roots</h3><ul>{roots}</ul><h3>Plugin folders</h3><ul>{dirs}</ul><div class="panel-notice">Roots come from the command line (<code>patchwork-desktop [folder|file.acf]…</code>); editing them here is not built yet.</div></div>"#)
            }
        }
    }

    fn tree_html(&self) -> String {
        match &self.doc {
            None => r#"<div class="import-zone"><div class="import-icon">🗀</div><div class="import-title">Open an ACF</div><div class="import-text">Pick an <code>.acf</code> file in the explorer.</div></div>"#.into(),
            Some(d) => {
                let reg = &self.loaded.registry;
                if !self.tree_query.trim().is_empty() {
                    let hits = pw_ui::tree::search(&d.acf, reg, &self.tree_query);
                    return pw_ui::tree::render_results(reg, &hits, d.selected.as_deref(), self.tree_full);
                }
                let (rows, truncated) = pw_ui::tree::rows(&d.acf, reg, &d.expanded);
                let title = d.path.file_name().map_or_else(|| "ACF".into(), |n| n.to_string_lossy());
                pw_ui::tree::render(&d.acf, reg, &title, &rows, truncated, d.selected.as_deref(), self.tree_full)
            }
        }
    }

    fn details_html(&self) -> String {
        match &self.doc {
            None => {
                r#"<div class="panel-empty">Select a block to inspect its details.</div>"#.into()
            }
            Some(d) => {
                let related = d
                    .selected
                    .as_deref()
                    .zip(self.profile())
                    .and_then(|(id, p)| {
                        scene::related(&d.acf, &self.loaded.registry, &p.profile, id)
                    });
                pw_ui::details::render(
                    &d.acf,
                    &self.loaded.registry,
                    d.selected.as_deref(),
                    self.details_tab,
                    related.as_ref(),
                )
            }
        }
    }

    fn info_html(&self) -> String {
        let d = self.doc.as_ref();
        pw_ui::panels::info(
            d.map(|d| &d.acf),
            d.map(|d| &d.scene),
            d.and_then(|d| d.selected.as_deref()),
        )
    }

    fn toolbar_html(&self) -> String {
        let up = self.doc.as_ref().is_some_and(|d| d.focus.is_some());
        format!(
            r#"<button class="tool" title="Up one level (Backspace)" {}{}>⤴</button><button class="tool" title="Fit view (Home)" {}>⛶</button><span class="tool-sep"></span><span class="tool-label">{}</span>"#,
            cmd("go_up", json!({})),
            if up { "" } else { " disabled" },
            cmd("fit_view", json!({})),
            self.doc
                .as_ref()
                .map(|d| esc(&d.profile))
                .unwrap_or_default()
        )
    }

    fn status_html(&self) -> String {
        if let Some(e) = &self.last_error {
            return format!(r#"<span class="warn">{}</span>"#, esc(e));
        }
        let d = self.doc.as_ref();
        pw_ui::panels::status(
            d.map(|d| d.path.as_path()),
            d.map_or(0, |d| d.problems.len()),
        )
    }

    fn problems_html(&self) -> String {
        let mut all: Vec<Diagnostic> = self.loaded.diagnostics.clone();
        if let Some(d) = &self.doc {
            all.extend(d.problems.iter().cloned());
        }
        pw_ui::panels::problems(&all)
    }

    fn problem_count(&self) -> String {
        let n = self.loaded.diagnostics.len() + self.doc.as_ref().map_or(0, |d| d.problems.len());
        if n == 0 {
            String::new()
        } else {
            n.to_string()
        }
    }
}

fn empty_scene() -> Scene {
    Scene {
        profile: String::new(),
        plugin: String::new(),
        focus: None,
        breadcrumb: vec![],
        nodes: vec![],
        edges: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let dirs = find_plugin_dirs(std::slice::from_ref(&root));
        Session::new(vec![root], dirs)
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
        assert!(s
            .files
            .iter()
            .any(|f| f.rel == "architecture/patchwork.acf"));
    }

    #[test]
    fn open_enter_select_stitch_and_go_up() {
        let mut s = session();
        let path = s.roots[0].join("architecture/patchwork.acf");
        let p = s.open(&path).unwrap();
        assert!(p["status"].contains("patchwork.acf"));
        let d = s.doc.as_ref().unwrap();
        assert_eq!(d.profile, "patchwork-architecture:knowledge-graph");
        assert_eq!(d.scene.nodes.len(), 1);

        s.enter("sys.patchwork");
        assert_eq!(s.doc.as_ref().unwrap().scene.nodes.len(), 10);

        // A System's Stitches are a Block Details tab, not a render-window card.
        s.select("sys.cli");
        let p = s.set_details_tab(Tab::Related);
        assert!(p["details"].contains(">Stitches<") && p["details"].contains("As caller"));
        assert!(p["details"].contains("Stitch_ProjectScene"));

        // Selecting a Stitch reveals it in the tree and shows it in Details.
        let p = s.select("stitch.render.scene.cli");
        assert!(p["tree"].contains(r#"tree-row selected"#));
        assert!(p["details"].contains("Stitch_ProjectScene"));
        assert!(
            !p["details"].contains("&quot;related&quot;"),
            "Stitches have no related tab"
        );
        assert!(p["details"].contains(">Endpoints<"));

        // Tree search narrows to matching blocks.
        let p = s.tree_search("type:stitch name:projectscene");
        assert_eq!(p["tree"].matches("tree-row").count(), 2);
        s.tree_search("");

        // Picking a deeper System from the tree navigates the graph to its level.
        s.select("sys.ui.tree");
        let d = s.doc.as_ref().unwrap();
        assert_eq!(d.focus.as_deref(), Some("sys.ui"));
        assert!(d.scene.nodes.iter().any(|n| n.id == "sys.ui.tree"));

        s.up();
        assert_eq!(
            s.doc.as_ref().unwrap().focus.as_deref(),
            Some("sys.patchwork")
        );
        s.up();
        assert_eq!(s.doc.as_ref().unwrap().focus, None);
    }
}

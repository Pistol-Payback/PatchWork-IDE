//! A probe plugin for PatchWork's native loading (ADR 0017), used by `pw-plugin-sdk`'s tests:
//! it registers `probe:echo` and the render plugin `probe-graph@1` (for `*.probe` files), and
//! exercises both directions of the render plugin core.

use std::path::{Path, PathBuf};

use pw_host::{
    text, Accepts, Effects, FunctionDecl, Param, ParamType, Plugin, PluginInfo, Registrar,
    RenderPluginDecl, HOST_API,
};
use pw_render::canvas::{Group, Item, Len, List, Radius, Shape, Update};
use pw_render::panel::{Panel, PanelRequest};
use pw_render::{LaneInput, Push, Rail, RenderCore, RenderPlugin};
use serde_json::json;

pub struct Probe;

impl Plugin for Probe {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            id: "probe".into(),
            version: pw_host::PluginVersion::new(1, 0, 0),
            links: Default::default(),
            api: HOST_API,
        }
    }

    fn load(&self, r: &mut Registrar) -> Result<(), String> {
        r.function(
            FunctionDecl {
                name: "probe:echo".into(),
                version: 1,
                description: "Echo a word and the caller's folder.".into(),
                params: vec![Param::required("word", ParamType::Text, "A word.")],
                returns: "{ word, cwd }".into(),
                effects: Effects::Read,
                shares: None,
                handle: None,
                actions: vec![],
                highlights: vec![],
                output: None,
            },
            Box::new(|ctx, a| Ok(json!({ "word": text(a, "word"), "cwd": ctx.cwd }))),
        )?;
        r.function(
            FunctionDecl {
                name: "probe:walk".into(),
                version: 1,
                description: "Everything a document holds, read from the host's memory.".into(),
                params: vec![Param::required("file", ParamType::Path, "An ACF.")],
                returns: "{ generation, acf }".into(),
                effects: Effects::Read,
                shares: None,
                handle: None,
                actions: vec![],
                highlights: vec![],
                output: None,
            },
            Box::new(|ctx, a| {
                let doc = ctx.acf(text(a, "file").unwrap_or_default())?;
                Ok(json!({
                    "generation": doc.generation,
                    "acf": &*doc,
                    "session": ctx.plugins.session_id(),
                    "plugins": ctx.plugins.plugins.len(),
                }))
            }),
        )?;
        r.function(
            FunctionDecl {
                name: "probe:generation".into(),
                version: 1,
                description: "The number of a document built in this library.".into(),
                params: vec![],
                returns: "{ generation }".into(),
                effects: Effects::Read,
                shares: None,
                handle: None,
                actions: vec![],
                highlights: vec![],
                output: None,
            },
            Box::new(|ctx, _| {
                let draft = pw_core::acf::ConceptFile {
                    schema_version: 1,
                    roots: vec![],
                    blocks: vec![],
                };
                let doc = draft.document(&ctx.plugins.registry)?;
                Ok(json!({ "generation": doc.generation }))
            }),
        )?;
        r.render_plugin(RenderPluginDecl::new(
            "probe-graph@1",
            "Probe graph",
            &["*.probe"],
            Accepts::Any,
            5,
            || Box::new(ProbeGraph::default()),
        ))
    }
}

/// On open, selects `x`, says so and retains a one-disc canvas picking `x`;
/// takes every input; a pointer on `x` toggles it in the selection and sends a delta; ticks move
/// the disc; its rail is the file's facts.
#[derive(Default)]
struct ProbeGraph {
    path: Option<PathBuf>,
    pending: Option<Update>,
    x: f32,
}

fn disc(r: f32) -> Group {
    Group {
        id: "x".into(),
        z: 0,
        items: vec![Item::from(Shape::Disc {
            at: 0,
            r: Len::px(r),
            color: [1.0; 4],
        })
        .pick("x")],
    }
}

impl RenderPlugin for ProbeGraph {
    fn id(&self) -> &'static str {
        "probe-graph@1"
    }

    fn push(&mut self, push: &Push, core: &mut dyn RenderCore) -> bool {
        match push {
            Push::Open { path } => {
                self.path = Some(path.to_path_buf());
                core.select("x");
                core.set_status("probe opened");
                self.pending = Some(Update {
                    list: Some(List {
                        anchors: vec![Radius::default()],
                        groups: vec![disc(5.0)],
                    }),
                    positions: Some(vec![[0.0, 0.0]]),
                    live: Some(true),
                    fit: true,
                    ..Update::default()
                });
                false
            }
            Push::Command {
                name: "session", ..
            } => {
                let said = match core.session() {
                    Ok(s) => format!("{} plugins", s.plugins.len()),
                    Err(e) => e,
                };
                core.set_status(&said);
                true
            }
            Push::Command {
                name: "ask",
                id: Some(function),
            } => {
                let said = match core.call(function, &json!({ "word": "hi" })) {
                    Ok(v) => v["word"].as_str().unwrap_or_default().to_owned(),
                    Err(e) => e,
                };
                core.set_status(&said);
                true
            }
            Push::Pointer {
                input: LaneInput::Down { .. },
                picked: Some(id),
            } => {
                core.toggle_select(id);
                self.pending = Some(Update {
                    upsert: vec![disc(9.0)],
                    ..Update::default()
                });
                true
            }
            Push::Command {
                name: "walk",
                id: Some(file),
            } => {
                if core.session().is_err() {
                    core.set_status("no session");
                    return true;
                }
                let said = core.document(Path::new(file));
                let said = said.map(|d| serde_json::to_string(d).unwrap_or_default());
                core.set_status(&said.unwrap_or_else(|e| e));
                true
            }
            Push::Input(_) | Push::Pointer { .. } => true,
            _ => false,
        }
    }

    fn canvas(&mut self, tick: Option<f32>) -> Result<Option<Update>, String> {
        if let Some(dt) = tick {
            self.x += dt;
            let mut u = self.pending.take().unwrap_or_default();
            u.positions = Some(vec![[self.x, 0.0]]);
            return Ok(Some(u));
        }
        Ok(self.pending.take())
    }

    fn panel(&self, req: &PanelRequest, core: &dyn RenderCore) -> Option<Panel> {
        let PanelRequest::Details { id, .. } = req else {
            return None;
        };
        let doc = core.document(Path::new(id)).ok()?;
        Some(Panel::Keys {
            keys: vec![serde_json::to_string(doc).ok()?],
        })
    }

    fn rail(&self, core: &dyn RenderCore) -> Rail {
        match self.path.as_deref().and_then(|p| core.file_facts(p)) {
            Some(f) => Rail::File(Box::new(f)),
            None => Rail::Empty,
        }
    }
}

pw_plugin_sdk::export_plugin!(Probe);

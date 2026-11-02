//! A probe plugin for PatchWork's native loading (ADR 0017), used by `pw-plugin-sdk`'s tests:
//! it registers `probe:echo` and the render plugin `probe-graph@1` (for `*.probe` files), and
//! exercises both directions of the render plugin core.

use std::path::PathBuf;

use pw_host::{
    text, Accepts, Effects, FunctionDecl, Param, ParamType, Plugin, PluginInfo, Registrar,
    RenderPluginDecl, HOST_API,
};
use pw_render::scene::{Point, Scene};
use pw_render::{Push, Rail, RenderCore, RenderPlugin};
use serde_json::json;

pub struct Probe;

impl Plugin for Probe {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            id: "probe".into(),
            version: "1".into(),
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
                actions: vec![],
            },
            Box::new(|ctx, a| Ok(json!({ "word": text(a, "word"), "cwd": ctx.cwd }))),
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

/// Lays nodes on a line; on open, selects `x` and says so; takes every input; its rail is the
/// file's facts.
#[derive(Default)]
struct ProbeGraph {
    path: Option<PathBuf>,
}

impl RenderPlugin for ProbeGraph {
    fn id(&self) -> &'static str {
        "probe-graph@1"
    }

    fn layout(&self, scene: &Scene) -> Vec<Point> {
        (0..scene.nodes.len())
            .map(|i| Point {
                x: i as f32 * 10.0,
                y: 0.0,
            })
            .collect()
    }

    fn push(&mut self, push: &Push, core: &mut dyn RenderCore) -> bool {
        match push {
            Push::Open { path } => {
                self.path = Some(path.to_path_buf());
                core.select("x");
                core.set_status("probe opened");
                false
            }
            Push::Input(_) => true,
            _ => false,
        }
    }

    fn rail(&self, core: &dyn RenderCore) -> Rail {
        match self.path.as_deref().and_then(|p| core.file_facts(p)) {
            Some(f) => Rail::File(Box::new(f)),
            None => Rail::Empty,
        }
    }
}

pw_plugin_sdk::export_plugin!(Probe);

//! A render plugin opens a file before any function has run: the host's session is there all the
//! same (ADR 0033). On its own, because the first call a process makes is the point.

use std::path::{Path, PathBuf};
use std::process::Command;

use pw_host::Host;
use pw_render::{FileFacts, Push, RenderCore};
use serde_json::json;

#[derive(Default)]
struct Core {
    status: Option<String>,
}

impl RenderCore for Core {
    fn select(&mut self, _: &str) {}
    fn open(&mut self, _: &Path) {}
    fn request_redraw(&mut self) {}
    fn set_status(&mut self, text: &str) {
        self.status = Some(text.to_owned());
    }
    fn report(&mut self, _: pw_render::Problem) {}
    fn file_facts(&self, _: &Path) -> Option<FileFacts> {
        None
    }
}

#[test]
fn a_renderer_reaches_the_session_with_no_function_called_first() {
    let repo: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map(|t| if t.is_absolute() { t } else { repo.join(t) })
        .unwrap_or_else(|| repo.join("target"));
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let built = Command::new(cargo)
        .current_dir(&repo)
        .env("CARGO_TARGET_DIR", &target)
        .args(["build", "-q", "--locked", "-p", "pw-native-probe"])
        .status()
        .expect("cargo")
        .success();
    assert!(built, "the probe library builds");
    let lib = target.join("debug").join(format!(
        "{}pw_native_probe{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));

    let tmp = std::env::temp_dir().join(format!("pw-first-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let probe = tmp.join("plugins/probe");
    std::fs::create_dir_all(probe.join("bin")).unwrap();
    std::fs::write(
        probe.join("plugin.json"),
        json!({ "manifestVersion": 1, "id": "probe", "title": "Probe", "version": "1.0.0",
                "components": [{ "kind": "native", "id": "code", "title": "Probe code",
                                 "library": "bin/pw_native_probe" }] })
        .to_string(),
    )
    .unwrap();
    std::fs::copy(&lib, probe.join("bin").join(lib.file_name().unwrap())).unwrap();
    std::env::set_var("PW_DATA_DIR", tmp.join("user"));
    let dirs = vec![tmp.join("plugins")];
    Host::decide("probe", true, &dirs).unwrap();

    let host = Host::with_plugins(&dirs);
    let _loaded = host.load_plugins(&dirs);
    let mut view = host.render_plugin("probe-graph@1").expect("the probe");
    let mut core = Core::default();
    let ask = Push::Command {
        name: "session",
        id: None,
    };
    assert!(view.push(&ask, &mut core));
    assert!(
        core.status
            .as_deref()
            .is_some_and(|s| s.ends_with("plugins")),
        "{:?}",
        core.status
    );
    drop(view);
    let _ = std::fs::remove_dir_all(&tmp);
}

//! Rebuild, launch and promote (ADR 0018 B1/L1): building the Work Space's repositories into
//! versioned folders and running the result as test copies, so PatchWork (and the plugins being
//! developed) can be rebuilt from inside PatchWork.
//!
//! Under the test root (`tests` on the Work Space):
//! - `builds/<version>/`: each Rebuild, complete (unchanged parts carried over from the current
//!   copy), with `build.json` and per-repository logs; a failed one is left as `<version>.failed`.
//! - `New/`: the latest successful build, launched by Rebuild and Launch.
//! - `Base/`: the copy you trust, replaced only by Promote; run the IDE from it, so a broken
//!   `New` can always be rebuilt.
//!
//! Each copy is configured like any PatchWork install, by its own portable data folder
//! (`<copy>/data`, `pw_store::prefs`): its preferences name the Work Space it opens and its own
//! `plugins` folder, and its consent store is there too. Clicking Rebuild is the user's consent for the plugin
//! libraries that build produced, by their exact bytes, in that copy's store only; the user's own
//! store is never touched. Only folders inside a test root that carries PatchWork's marker are
//! ever deleted.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

use crate::admission::{Decision, Store};
use pw_store::workspace::{Root, Workspace};

/// Marks a folder PatchWork made as a test root; nothing outside one is ever deleted.
pub const MARKER: &str = ".patchwork-test";
/// Most files one copy may hold.
const MAX_FILES: usize = 200_000;

/// The test root's folders.
pub struct Layout {
    pub root: PathBuf,
    pub builds: PathBuf,
    pub new: PathBuf,
    pub base: PathBuf,
    /// Build output per repository (`{target}`), outside every repository.
    pub target: PathBuf,
}

pub fn layout(ws: &Workspace) -> Result<Layout, String> {
    let root = ws.tests.clone().ok_or(
        "the Work Space has no test root: set `tests` on its `core.workspace` block (patchwork.workspace.acf)",
    )?;
    let root = normalize(&root);
    Ok(Layout {
        builds: root.join("builds"),
        new: root.join("New"),
        base: root.join("Base"),
        target: root.join("target"),
        root,
    })
}

/// `J:\PatchWork\..\PatchWork-Test` as `J:\PatchWork-Test`: lexically, so it works before the
/// folder exists and never follows a link.
fn normalize(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir
                if matches!(out.components().next_back(), Some(Component::Normal(_))) =>
            {
                out.pop();
            }
            // `\\?\J:` (a canonicalized path) as `J:`: verbatim paths refuse the `/` recipes
            // write, and many build tools refuse them outright.
            Component::Prefix(p) => match p.kind() {
                std::path::Prefix::VerbatimDisk(d) => out.push(format!("{}:\\", d as char)),
                _ => out.push(c),
            },
            c => out.push(c),
        }
    }
    out
}

fn ensure_root(l: &Layout) -> Result<(), String> {
    let marker = l.root.join(MARKER);
    if l.root.exists()
        && !marker.exists()
        && std::fs::read_dir(&l.root).is_ok_and(|mut d| d.next().is_some())
    {
        return Err(format!(
            "{} exists and is not a PatchWork test root (no {MARKER}); choose another `tests` folder",
            l.root.display()
        ));
    }
    std::fs::create_dir_all(&l.root).map_err(|e| format!("{}: {e}", l.root.display()))?;
    std::fs::write(
        &marker,
        "PatchWork test root (ADR 0018): builds, New, Base.\n",
    )
    .map_err(|e| format!("{}: {e}", marker.display()))
}

/// Delete `dir` — only inside a marked test root.
fn clear(l: &Layout, dir: &Path) -> Result<(), String> {
    if !dir.starts_with(&l.root) || !l.root.join(MARKER).is_file() {
        return Err(format!(
            "refusing to delete {}: not inside a marked test root",
            dir.display()
        ));
    }
    if let Some(f) = in_use(dir) {
        return Err(format!(
            "{} is running ({} is in use): close that PatchWork, then try again; nothing was deleted",
            dir.display(),
            f.display()
        ));
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(())
}

/// A file of copy `dir` a running PatchWork holds open: its executables, or the plugin libraries
/// it loaded from its native cache. Checked before deleting anything, so a copy in use is never
/// left half deleted. (Windows refuses writes to a running image; elsewhere this finds nothing,
/// and deleting a running file is harmless there.)
fn in_use(dir: &Path) -> Option<PathBuf> {
    let files = |d: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .take(10_000)
            .collect()
    };
    let mut candidates: Vec<PathBuf> = files(dir)
        .into_iter()
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(std::env::consts::EXE_EXTENSION))
        })
        .collect();
    candidates.extend(files(&dir.join("data").join("native-cache")));
    candidates
        .into_iter()
        .find(|f| std::fs::OpenOptions::new().write(true).open(f).is_err())
}

/// Copy a folder recursively, skipping what `skip` names; bounded.
fn copy_dir(
    from: &Path,
    to: &Path,
    skip: &dyn Fn(&Path) -> bool,
    count: &mut usize,
) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let rd = std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
    for e in rd.flatten() {
        let p = e.path();
        if skip(&p) {
            continue;
        }
        let dest = to.join(e.file_name());
        if p.is_dir() {
            copy_dir(&p, &dest, skip, count)?;
        } else {
            *count += 1;
            if *count > MAX_FILES {
                return Err(format!("more than {MAX_FILES} files to copy"));
            }
            std::fs::copy(&p, &dest)
                .map_err(|e| format!("{} → {}: {e}", p.display(), dest.display()))?;
        }
    }
    Ok(())
}

/// `YYYYMMDD-HHMMSS` in UTC.
fn version() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn expand(s: &str, target: &Path, build: &Path) -> String {
    s.replace("{target}", &target.to_string_lossy())
        .replace("{build}", &build.to_string_lossy())
        .replace("{exe}", std::env::consts::EXE_SUFFIX)
}

/// The program and arguments of a step: `run`, or the platform's `windows` / `unix` override.
fn step_command(step: &Value) -> Option<Vec<String>> {
    let platform = if cfg!(windows) { "windows" } else { "unix" };
    let v = step.get(platform).or_else(|| step.get("run"))?;
    let parts: Vec<String> = v
        .as_array()?
        .iter()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect();
    (!parts.is_empty()).then_some(parts)
}

/// Plugin folders directly inside `root` (a plugins repository).
fn plugin_folders(root: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(root)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.join("plugin.json").is_file())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// Progress on stderr (the CLI's log stream, which the desktop's console shows live).
fn progress(line: &str) {
    eprintln!("{line}");
}

/// Run a build step, every line of its output on stderr as it comes (prefixed with the
/// repository) and in `log`.
fn run_streamed(
    c: &mut Command,
    repo: &str,
    log: &mut String,
) -> std::io::Result<std::process::ExitStatus> {
    use std::io::BufRead;
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let readers: Vec<_> = [
        child
            .stdout
            .take()
            .map(|o| Box::new(o) as Box<dyn std::io::Read + Send>),
        child
            .stderr
            .take()
            .map(|e| Box::new(e) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    .map(|r| {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(r)
                .split(b'\n')
                .map_while(Result::ok)
            {
                let line = String::from_utf8_lossy(&line)
                    .trim_end_matches('\r')
                    .to_owned();
                if tx.send(line).is_err() {
                    break;
                }
            }
        })
    })
    .collect();
    drop(tx);
    for line in rx {
        progress(&format!("[{repo}] {line}"));
        log.push_str(&line);
        log.push('\n');
    }
    for r in readers {
        let _ = r.join();
    }
    child.wait()
}

/// Build one repository into `build` (the staging folder): run its steps, collect its outputs.
fn build_repo(l: &Layout, root: &Root, build: &Path, logs: &Path) -> Result<Value, String> {
    let recipe = root
        .build
        .as_ref()
        .ok_or_else(|| format!("`{}` has no `build` recipe", root.id))?;
    let target = l.target.join(&root.id);
    std::fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
    let log_path = logs.join(format!("{}.log", root.id));
    let mut log = String::new();
    progress(&format!("building `{}`", root.id));
    for step in recipe["steps"].as_array().into_iter().flatten() {
        let cmd =
            step_command(step).ok_or_else(|| format!("`{}`: a step without `run`", root.id))?;
        let args: Vec<String> = cmd.iter().map(|a| expand(a, &target, build)).collect();
        let mut c = Command::new(&args[0]);
        c.args(&args[1..])
            .current_dir(&root.path)
            .stdin(Stdio::null());
        for (k, v) in step["env"].as_object().into_iter().flatten() {
            c.env(k, expand(v.as_str().unwrap_or_default(), &target, build));
        }
        let line = format!("$ {}", args.join(" "));
        progress(&format!("[{}] {line}", root.id));
        log.push_str(&line);
        log.push('\n');
        let status = run_streamed(&mut c, &root.id, &mut log)
            .map_err(|e| format!("`{}`: {}: {e}", root.id, args[0]))?;
        if !status.success() {
            let _ = std::fs::write(&log_path, &log);
            return Err(format!(
                "`{}` failed ({status}): see {}",
                root.id,
                log_path.display()
            ));
        }
    }
    let _ = std::fs::write(&log_path, &log);
    let mut collected = Vec::new();
    let mut count = 0;
    for o in recipe["outputs"].as_array().into_iter().flatten() {
        if o["plugins"] == json!(true) {
            for folder in plugin_folders(&root.path) {
                let name = folder.file_name().unwrap_or_default();
                let dest = build.join("plugins").join(name);
                if dest.exists() {
                    std::fs::remove_dir_all(&dest)
                        .map_err(|e| format!("{}: {e}", dest.display()))?;
                }
                // The plugin as it is installed: its manifest, data and built libraries; not its
                // sources.
                let skip = |p: &Path| {
                    let n = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                    matches!(n, "native" | "target" | ".git") || n.ends_with(".rs")
                };
                copy_dir(&folder, &dest, &skip, &mut count)?;
                collected.push(json!(format!("plugins/{}", name.to_string_lossy())));
            }
            continue;
        }
        let from = PathBuf::from(expand(
            o["from"].as_str().unwrap_or_default(),
            &target,
            build,
        ));
        let to = build.join(expand(o["to"].as_str().unwrap_or_default(), &target, build));
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::copy(&from, &to)
            .map_err(|e| format!("`{}` output {}: {e}", root.id, from.display()))?;
        collected.push(json!(to.strip_prefix(build).unwrap_or(&to)));
    }
    // Relative to the build folder: the staging folder is renamed once every repository built.
    Ok(json!({ "repo": root.id, "log": format!("logs/{}.log", root.id), "outputs": collected }))
}

/// Admit, in `copy`'s own store, every plugin library in `copy/plugins` by its exact bytes.
fn admit_builds(copy: &Path) -> Result<Vec<Value>, String> {
    let data = copy.join("data");
    let mut store = Store::load_from(&data);
    let mut admitted = Vec::new();
    for folder in plugin_folders(&copy.join("plugins")) {
        let Ok(text) = std::fs::read_to_string(folder.join("plugin.json")) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let id = manifest["id"].as_str().unwrap_or_default().to_owned();
        for c in manifest["components"].as_array().into_iter().flatten() {
            if c["kind"] != "native" {
                continue;
            }
            let lib = folder.join(pw_plugins::library_file(
                c["library"].as_str().unwrap_or_default(),
            ));
            if lib.is_file() {
                let e = store.decide(&id, &lib, Decision::Allow)?;
                admitted.push(json!({ "plugin": id, "sha256": e.sha256 }));
            }
        }
    }
    store.save_to(&data)?;
    Ok(admitted)
}

/// Rebuild `repos` (their ids; empty = every primary root with a `build` recipe) into a new
/// versioned build, install it as `New`, and launch it when asked.
pub fn rebuild(ws: &Workspace, repos: &[String], launch_it: bool) -> Result<Value, String> {
    let l = layout(ws)?;
    ensure_root(&l)?;
    let roots: Vec<&Root> = if repos.is_empty() {
        ws.primary().filter(|r| r.build.is_some()).collect()
    } else {
        repos
            .iter()
            .map(|id| {
                ws.root(id)
                    .filter(|r| r.build.is_some())
                    .ok_or_else(|| format!("no repository `{id}` with a `build` recipe"))
            })
            .collect::<Result<_, _>>()?
    };
    if roots.is_empty() {
        return Err("no repository has a `build` recipe".into());
    }
    let v = version();
    let staging = l.builds.join(format!("{v}.partial"));
    clear(&l, &staging)?;
    // Unchanged parts carry over from the current copy, so a partial rebuild is still complete.
    let seed = [&l.new, &l.base]
        .into_iter()
        .find(|d| d.join("build.json").is_file());
    let mut count = 0;
    if let Some(seed) = seed {
        let skip = |p: &Path| {
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            matches!(n, "data" | "logs" | "build.json")
        };
        copy_dir(seed, &staging, &skip, &mut count)?;
    }
    let logs = staging.join("logs");
    std::fs::create_dir_all(&logs).map_err(|e| format!("{}: {e}", logs.display()))?;
    let mut built = Vec::new();
    for root in &roots {
        match build_repo(&l, root, &staging, &logs) {
            Ok(r) => {
                progress(&format!("built `{}`", root.id));
                built.push(r)
            }
            Err(e) => {
                let failed = l.builds.join(format!("{v}.failed"));
                let _ = std::fs::rename(&staging, &failed);
                let e = e.replace(
                    &staging.display().to_string(),
                    &failed.display().to_string(),
                );
                return Err(format!(
                    "{e} (New and Base are unchanged; the attempt is in {})",
                    failed.display()
                ));
            }
        }
    }
    let info = json!({ "version": v, "repos": built, "seededFrom": seed });
    std::fs::write(
        staging.join("build.json"),
        serde_json::to_string_pretty(&info).unwrap_or_default(),
    )
    .map_err(|e| e.to_string())?;
    let build = l.builds.join(&v);
    std::fs::rename(&staging, &build).map_err(|e| format!("{}: {e}", build.display()))?;
    // Install as New, with its plugins admitted in its own store (the Rebuild click is the
    // consent, for these bytes, in this copy only).
    // New's preferences (its Work Space, recent ones) outlive the copy they configure.
    let kept = pw_store::prefs::load_from(&l.new.join("data"));
    clear(&l, &l.new).map_err(|e| format!("{e} (build {v} is complete in {})", build.display()))?;
    copy_dir(&build, &l.new, &|_| false, &mut 0)?;
    configure(ws, &l.new, kept)?;
    let admitted = admit_builds(&l.new)?;
    progress(&format!(
        "build {v} installed as New ({} native plugin(s) admitted in its store)",
        admitted.len()
    ));
    // The first good build is also the fallback until a Promote replaces it.
    let seeded_base = !l.base.join("build.json").is_file();
    if seeded_base {
        clear(&l, &l.base)?;
        copy_dir(&l.new, &l.base, &|_| false, &mut 0)?;
        configure(ws, &l.base, pw_store::prefs::load_from(&l.new.join("data")))?;
    }
    let launched = if launch_it {
        Some(launch(ws, "new")?)
    } else {
        None
    };
    Ok(json!({
        "version": v, "build": build, "installed": l.new, "repos": built,
        "admitted": admitted, "launched": launched, "seededBase": seeded_base,
    }))
}

/// A copy's preferences (`<copy>/data/preferences.json`): `prefs` (the ones it had) with this
/// Work Space when they name none, and the copy's own `plugins` folder instead of discovery, so
/// it never loads the repositories' freshly built plugins.
fn configure(
    ws: &Workspace,
    copy: &Path,
    mut prefs: pw_store::prefs::Preferences,
) -> Result<(), String> {
    if prefs.workspace.is_none() {
        let target = match &ws.file {
            Some(f) => f.clone(),
            None => folder(ws)?,
        };
        prefs.opened(&target);
    }
    prefs.plugin_dirs = vec![copy.join("plugins")];
    pw_store::prefs::save_to(&copy.join("data"), &prefs)
}

/// The Work Space's folder: where its definition is, else its first primary root.
fn folder(ws: &Workspace) -> Result<PathBuf, String> {
    ws.file
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .or_else(|| ws.primary().next().map(|r| r.path.clone()))
        .ok_or_else(|| "the Work Space has no folder".to_owned())
}

/// Start the `new` or `base` copy on this Work Space; its own data folder gives it its plugins
/// and consent store.
pub fn launch(ws: &Workspace, which: &str) -> Result<Value, String> {
    let l = layout(ws)?;
    let dir = match which {
        "new" => l.new,
        "base" => l.base,
        other => return Err(format!("`{other}`: expected new or base")),
    };
    let exe = dir.join(format!("patchwork-desktop{}", std::env::consts::EXE_SUFFIX));
    if !exe.is_file() {
        return Err(format!(
            "{} is not built yet (Rebuild first)",
            exe.display()
        ));
    }
    let folder = folder(ws)?;
    let child = Command::new(&exe)
        .arg(&folder)
        .current_dir(&folder)
        // The copy's own data folder configures it, never this process's overrides.
        .env_remove("PW_DATA_DIR")
        .env_remove("PW_PLUGIN_DIRS")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{}: {e}", exe.display()))?;
    Ok(json!({ "copy": which, "exe": exe, "pid": child.id() }))
}

/// Make `New` the trusted `Base`.
pub fn promote(ws: &Workspace) -> Result<Value, String> {
    let l = layout(ws)?;
    let info = std::fs::read_to_string(l.new.join("build.json"))
        .map_err(|_| format!("{} holds no build to promote", l.new.display()))?;
    let kept = pw_store::prefs::load_from(&l.base.join("data"));
    clear(&l, &l.base)?;
    copy_dir(&l.new, &l.base, &|_| false, &mut 0)?;
    configure(ws, &l.base, kept)?;
    let v: Value = serde_json::from_str(&info).unwrap_or(Value::Null);
    Ok(json!({ "promoted": v["version"], "base": l.base }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_test_root_is_a_plain_path() {
        let p = normalize(Path::new("work/PatchWork/../PatchWork-Test/./x"));
        assert_eq!(p, Path::new("work").join("PatchWork-Test").join("x"));
        #[cfg(windows)]
        assert_eq!(
            normalize(Path::new(r"\\?\J:\PatchWork\..\PatchWork-Test")),
            Path::new(r"J:\PatchWork-Test")
        );
    }

    #[test]
    fn versions_are_utc_timestamps_and_deletes_stay_inside_a_marked_root() {
        let v = version();
        assert_eq!(v.len(), 15);
        assert_eq!(&v[8..9], "-");
        assert!(v.starts_with("20"));
        let dir = std::env::temp_dir().join(format!("pw-make-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let l = Layout {
            builds: dir.join("builds"),
            new: dir.join("New"),
            base: dir.join("Base"),
            target: dir.join("target"),
            root: dir.clone(),
        };
        // Not marked yet: nothing may be deleted.
        std::fs::create_dir_all(&l.new).unwrap();
        assert!(clear(&l, &l.new).is_err());
        // An existing folder that is not a test root is refused as one.
        std::fs::write(dir.join("other.txt"), "x").unwrap();
        assert!(ensure_root(&l).is_err());
        std::fs::remove_file(dir.join("other.txt")).unwrap();
        std::fs::remove_dir_all(&l.new).unwrap();
        ensure_root(&l).unwrap();
        std::fs::create_dir_all(&l.new).unwrap();
        clear(&l, &l.new).unwrap();
        assert!(!l.new.exists());
        assert!(
            clear(&l, &std::env::temp_dir()).is_err(),
            "outside the root"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn placeholders_and_platform_steps_expand() {
        let t = Path::new("T");
        let b = Path::new("B");
        assert_eq!(
            expand("{target}/release/x{exe}", t, b),
            format!("T/release/x{}", std::env::consts::EXE_SUFFIX)
        );
        let step =
            json!({ "run": ["sh", "build.sh"], "windows": ["powershell", "-File", "build.ps1"] });
        let cmd = step_command(&step).unwrap();
        assert_eq!(cmd[0], if cfg!(windows) { "powershell" } else { "sh" });
    }
}

//! Rebuild and launch (ADR 0018 B1/L1): building the Work Space's repositories into versioned
//! folders, installing the latest, and starting it. Nothing here knows what is being built:
//! each repository's `build` recipe says how (`steps`, `outputs`), what to run (`run`), what an
//! install keeps (`keep`) and what to do once installed (`install`). PatchWork building itself
//! is one such recipe (`patchwork.workspace.json`, and `scripts/dev-copy.*` for its install step).
//!
//! Under the output root (`tests` on the Work Space):
//! - `builds/<version>/`: each Rebuild, complete (unchanged parts carried over from the
//!   installed build), with `build.json` and per-repository logs; a failed one is left as
//!   `<version>.failed`.
//! - `New/`: the latest successful build, installed; Launch starts it.
//! - `target/<repo>/`: each repository's build folder (`{target}`), outside the repository.
//!
//! Only folders inside an output root that carries PatchWork's marker are ever deleted, and an
//! installed build a program is running from is never replaced.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

use pw_store::workspace::{Root, Workspace};

/// Marks a folder PatchWork made as an output root; nothing outside one is ever deleted.
pub const MARKER: &str = ".patchwork-test";
/// Most files one copy may hold.
const MAX_FILES: usize = 200_000;

/// The output root's folders.
pub struct Layout {
    pub root: PathBuf,
    pub builds: PathBuf,
    pub new: PathBuf,
    /// Build output per repository (`{target}`), outside every repository.
    pub target: PathBuf,
}

pub fn layout(ws: &Workspace) -> Result<Layout, String> {
    let root = ws.tests.clone().ok_or(
        "the Work Space has no test root: set `tests` in its definition (patchwork.workspace.json)",
    )?;
    let root = normalize(&root);
    Ok(Layout {
        builds: root.join("builds"),
        new: root.join("New"),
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
        "PatchWork output root (ADR 0018): builds, New, target.\n",
    )
    .map_err(|e| format!("{}: {e}", marker.display()))
}

/// Delete `dir` — only inside a marked test root.
fn clear(l: &Layout, dir: &Path) -> Result<(), String> {
    if !dir.starts_with(&l.root) || !l.root.join(MARKER).is_file() {
        return Err(format!(
            "refusing to delete {}: not inside a marked output root",
            dir.display()
        ));
    }
    if let Some(f) = in_use(dir) {
        return Err(format!(
            "{} is running ({} is in use): close it, then try again; nothing was deleted",
            dir.display(),
            f.display()
        ));
    }
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(())
}

/// A file in `dir` a running program holds open (its executable, a library it loaded): checked
/// before deleting anything, so an installed build in use is never left half deleted. Bounded;
/// opening for writing changes nothing. (Windows refuses writes to a running image; elsewhere
/// this finds nothing, and deleting a running file is harmless there.)
fn in_use(dir: &Path) -> Option<PathBuf> {
    let mut stack = vec![dir.to_path_buf()];
    let mut seen = 0;
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            seen += 1;
            if seen > MAX_FILES {
                return None;
            }
            if std::fs::OpenOptions::new().write(true).open(&p).is_err() {
                return Some(p);
            }
        }
    }
    None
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

/// One `{from, to}` output: a file, or a folder with everything in it.
fn copy_output(from: &Path, to: &Path, count: &mut usize) -> Result<(), String> {
    if from.is_dir() {
        return copy_dir(from, to, &|_| false, count);
    }
    std::fs::copy(from, to).map_err(|e| e.to_string())?;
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

/// Placeholders after install: `{installed}` (the installed build), `{workspace}` (the Work
/// Space's definition, else its folder) and `{exe}`.
fn expand_installed(s: &str, installed: &Path, workspace: &Path) -> String {
    s.replace("{installed}", &installed.to_string_lossy())
        .replace("{workspace}", &workspace.to_string_lossy())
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
            let folders = pw_plugins::plugin_folders(&root.path)
                .map_err(|e| format!("`{}`: {e}", root.id))?;
            for folder in folders {
                let name = folder.file_name().unwrap_or_default();
                let dest = build.join("plugins").join(name);
                if dest.exists() {
                    std::fs::remove_dir_all(&dest)
                        .map_err(|e| format!("{}: {e}", dest.display()))?;
                }
                // The plugin as it is installed: its manifest, data and built libraries; not its
                // sources, nor its repository's own files.
                let skip = |p: &Path| {
                    let n = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                    matches!(n, "native" | "target" | ".git")
                        || n.ends_with(".rs")
                        || p.parent() == Some(folder.as_path())
                            && matches!(
                                n,
                                "Cargo.toml"
                                    | "Cargo.lock"
                                    | "build.ps1"
                                    | "build.sh"
                                    | "check.ps1"
                                    | "check.sh"
                                    | ".gitignore"
                                    | ".gitattributes"
                            )
                };
                copy_dir(&folder, &dest, &skip, &mut count)?;
                collected.push(json!(format!("plugins/{}", name.to_string_lossy())));
            }
            continue;
        }
        // Relative to the repository; `{target}` makes it absolute.
        let from = root.path.join(expand(
            o["from"].as_str().unwrap_or_default(),
            &target,
            build,
        ));
        let to = build.join(expand(o["to"].as_str().unwrap_or_default(), &target, build));
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        copy_output(&from, &to, &mut count)
            .map_err(|e| format!("`{}` output {}: {e}", root.id, from.display()))?;
        collected.push(json!(to.strip_prefix(build).unwrap_or(&to)));
    }
    // Relative to the build folder: the staging folder is renamed once every repository built.
    Ok(json!({ "repo": root.id, "log": format!("logs/{}.log", root.id), "outputs": collected }))
}

/// The repositories `repos` names (empty: every primary root with a `build` recipe).
fn selected<'a>(ws: &'a Workspace, repos: &[String]) -> Result<Vec<&'a Root>, String> {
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
    Ok(roots)
}

/// Rebuild `repos` (their ids; empty = every primary root with a `build` recipe) into a new
/// versioned build, install it as `New` (keeping what the recipes' `keep` names), run the
/// recipes' `install` steps, and launch it when asked.
pub fn rebuild(ws: &Workspace, repos: &[String], launch_it: bool) -> Result<Value, String> {
    let l = layout(ws)?;
    ensure_root(&l)?;
    let roots = selected(ws, repos)?;
    let v = version();
    let staging = l.builds.join(format!("{v}.partial"));
    clear(&l, &staging)?;
    // Unchanged parts carry over from the installed build, so a partial rebuild is complete.
    let keep: Vec<String> = ws
        .primary()
        .filter_map(|r| r.build.as_ref())
        .flat_map(|b| b["keep"].as_array().cloned().unwrap_or_default())
        .filter_map(|k| k.as_str().map(str::to_owned))
        .collect();
    let seeded = l.new.join("build.json").is_file();
    // The installed build's record: what each repository produced. The repositories rebuilt now
    // produce theirs again, so their old outputs are not carried over (a plugin a repository no
    // longer builds must not linger); the others' entries carry forward.
    let previous: Vec<Value> = std::fs::read_to_string(l.new.join("build.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|b| b["repos"].as_array().cloned())
        .unwrap_or_default();
    let rebuilt = |r: &Value| roots.iter().any(|x| r["repo"] == json!(x.id));
    // A repository the Work Space no longer has leaves nothing behind either.
    let gone = |r: &Value| ws.primary().all(|x| r["repo"] != json!(x.id));
    let stale: Vec<PathBuf> = previous
        .iter()
        .filter(|r| rebuilt(r) || gone(r))
        .flat_map(|r| r["outputs"].as_array().cloned().unwrap_or_default())
        .filter_map(|o| o.as_str().map(|s| l.new.join(s)))
        .collect();
    let mut count = 0;
    if seeded {
        let skip = |p: &Path| {
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            matches!(n, "logs" | "build.json")
                || keep.iter().any(|k| k == n)
                || stale.iter().any(|q| q == p)
        };
        copy_dir(&l.new, &staging, &skip, &mut count)?;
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
                    "{e} (New is unchanged; the attempt is in {})",
                    failed.display()
                ));
            }
        }
    }
    let mut repos_record = built.clone();
    repos_record.extend(previous.into_iter().filter(|r| !rebuilt(r) && !gone(r)));
    let info = json!({ "version": v, "repos": repos_record, "seeded": seeded });
    std::fs::write(
        staging.join("build.json"),
        serde_json::to_string_pretty(&info).unwrap_or_default(),
    )
    .map_err(|e| e.to_string())?;
    let build = l.builds.join(&v);
    std::fs::rename(&staging, &build).map_err(|e| format!("{}: {e}", build.display()))?;
    install(&l, &build, &keep)
        .map_err(|e| format!("{e} (build {v} is complete in {})", build.display()))?;
    progress(&format!("build {v} installed as {}", l.new.display()));
    let workspace = workspace_target(ws)?;
    let mut installed_steps = Vec::new();
    for root in &roots {
        installed_steps.extend(run_install_steps(root, &l.new, &workspace)?);
    }
    let launched = if launch_it {
        Some(launch(ws, &repos_of(&roots))?)
    } else {
        None
    };
    Ok(json!({
        "version": v, "build": build, "installed": l.new, "repos": built,
        "installSteps": installed_steps, "launched": launched,
    }))
}

fn repos_of(roots: &[&Root]) -> Vec<String> {
    roots.iter().map(|r| r.id.clone()).collect()
}

/// Replace `New` with `build`, keeping the entries `keep` names (moved aside, then back).
fn install(l: &Layout, build: &Path, keep: &[String]) -> Result<(), String> {
    if let Some(f) = in_use(&l.new) {
        return Err(format!(
            "{} is running ({} is in use): close it, then try again; nothing was deleted",
            l.new.display(),
            f.display()
        ));
    }
    let aside = l.root.join(".keep");
    clear(l, &aside)?;
    std::fs::create_dir_all(&aside).map_err(|e| format!("{}: {e}", aside.display()))?;
    let move_to = |from: &Path, to: &Path| {
        std::fs::rename(from, to).map_err(|e| format!("{} → {}: {e}", from.display(), to.display()))
    };
    for k in keep {
        if l.new.join(k).exists() {
            move_to(&l.new.join(k), &aside.join(k))?;
        }
    }
    clear(l, &l.new)?;
    copy_dir(build, &l.new, &|_| false, &mut 0)?;
    for k in keep {
        if aside.join(k).exists() {
            clear(l, &l.new.join(k))?;
            move_to(&aside.join(k), &l.new.join(k))?;
        }
    }
    clear(l, &aside)
}

/// Run a repository's `install` steps (after the build is installed): each step's output
/// streams like a build step's and goes to `<installed>/logs/<repo>.install.log`.
fn run_install_steps(
    root: &Root,
    installed: &Path,
    workspace: &Path,
) -> Result<Vec<Value>, String> {
    let Some(steps) = root.build.as_ref().and_then(|b| b["install"].as_array()) else {
        return Ok(vec![]);
    };
    let log_path = installed
        .join("logs")
        .join(format!("{}.install.log", root.id));
    let mut log = String::new();
    let mut ran = Vec::new();
    for step in steps {
        let cmd = step_command(step)
            .ok_or_else(|| format!("`{}`: an install step without `run`", root.id))?;
        let args: Vec<String> = cmd
            .iter()
            .map(|a| expand_installed(a, installed, workspace))
            .collect();
        let mut c = Command::new(&args[0]);
        c.args(&args[1..])
            .current_dir(&root.path)
            .stdin(Stdio::null());
        for (k, v) in step["env"].as_object().into_iter().flatten() {
            c.env(
                k,
                expand_installed(v.as_str().unwrap_or_default(), installed, workspace),
            );
        }
        let line = format!("$ {}", args.join(" "));
        progress(&format!("[{}] {line}", root.id));
        log.push_str(&line);
        log.push('\n');
        let status = run_streamed(&mut c, &root.id, &mut log)
            .map_err(|e| format!("`{}`: {}: {e}", root.id, args[0]))?;
        let _ = std::fs::write(&log_path, &log);
        if !status.success() {
            return Err(format!(
                "`{}` install step failed ({status}): see {}",
                root.id,
                log_path.display()
            ));
        }
        ran.push(json!(args));
    }
    Ok(ran)
}

/// What `{workspace}` names: the Work Space's definition, else its folder.
fn workspace_target(ws: &Workspace) -> Result<PathBuf, String> {
    match &ws.file {
        Some(f) => Ok(f.clone()),
        None => folder(ws),
    }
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

/// Start the installed build: each of `repos` (empty: every one) whose recipe says how (`run`:
/// `program` inside `New`, `args`), from the Work Space folder. PatchWork's own overrides
/// (`PW_*`) are not passed on: what it starts configures itself.
pub fn launch(ws: &Workspace, repos: &[String]) -> Result<Value, String> {
    let l = layout(ws)?;
    let workspace = workspace_target(ws)?;
    let dir = folder(ws)?;
    let mut started = Vec::new();
    for root in selected(ws, repos)? {
        let Some(run) = root
            .build
            .as_ref()
            .map(|b| &b["run"])
            .filter(|r| r.is_object())
        else {
            continue;
        };
        let program = l.new.join(expand_installed(
            run["program"].as_str().unwrap_or_default(),
            &l.new,
            &workspace,
        ));
        if !program.is_file() {
            return Err(format!(
                "{} is not built yet (Rebuild first)",
                program.display()
            ));
        }
        let mut c = Command::new(&program);
        for a in run["args"].as_array().into_iter().flatten() {
            c.arg(expand_installed(
                a.as_str().unwrap_or_default(),
                &l.new,
                &workspace,
            ));
        }
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("PW_") {
                c.env_remove(k);
            }
        }
        let child = c
            .current_dir(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{}: {e}", program.display()))?;
        started.push(json!({ "repo": root.id, "program": program, "pid": child.id() }));
    }
    if started.is_empty() {
        return Err(
            "no selected repository says how to run its build (`run` in its `build` recipe)".into(),
        );
    }
    Ok(json!({ "started": started }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_output_is_a_file_or_a_whole_folder() {
        let dir = std::env::temp_dir().join(format!("pw-make-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs/agents")).unwrap();
        std::fs::write(dir.join("docs/agents/setup.md"), "setup").unwrap();
        std::fs::write(dir.join("one.md"), "one").unwrap();
        let build = dir.join("build");
        std::fs::create_dir_all(&build).unwrap();
        let mut count = 0;
        copy_output(&dir.join("one.md"), &build.join("ONE.md"), &mut count).unwrap();
        copy_output(&dir.join("docs"), &build.join("docs"), &mut count).unwrap();
        assert_eq!(
            std::fs::read_to_string(build.join("ONE.md")).unwrap(),
            "one"
        );
        assert_eq!(
            std::fs::read_to_string(build.join("docs/agents/setup.md")).unwrap(),
            "setup"
        );
        assert!(copy_output(&dir.join("missing"), &build.join("x"), &mut count).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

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

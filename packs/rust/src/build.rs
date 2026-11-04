//! Build (ADR 0005 §5, E1): an isolated projection of one package in which each dependency its
//! outbound Stitches reach is replaced by a **facade** crate. A facade re-exports the
//! dependency's public types, traits and constants, and only the functions named by declared
//! Stitches, each under its policy:
//!
//! - `pass` — delegates to the real function;
//! - `stub` — panics with `PatchWork stub: <stitch> (<symbol>)`, so reaching it is observable;
//! - `block` — the real function is not compiled into the island: a stand-in fails at once with
//!   `PatchWork blocked: <stitch> (<symbol>)`, so the rest of the package still builds and the
//!   host sets aside the tests that reach it.
//!
//! Every other function of the dependency is left out too, so code that bypasses the declared
//! Stitches does not compile: the boundary is enforced at build time. The pack only plans; the
//! host runs the returned commands (ADR 0006: packs plan builds, `pw-run` executes them).
//!
//! Limits (reported as `unsupported`, never papered over): methods of re-exported types stay
//! reachable; macros and statics are not re-exported; a Stitch on a method or with patterns in
//! its parameters cannot be passed through; signatures must name types the facade re-exports.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::cargo::{Dep, Unit};
use crate::cut::{Cut, Entity};

#[derive(Debug, Clone, Deserialize)]
pub struct StitchPolicy {
    pub id: String,
    pub symbol: String,
    /// `pass`, `stub` or `block`.
    pub policy: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Facade {
    /// The dependency package to replace.
    pub package: String,
    pub stitches: Vec<StitchPolicy>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Plan {
    /// The package under test.
    pub package: String,
    /// Absolute directory to write the projection into (replaced).
    pub out: String,
    pub facades: Vec<Facade>,
}

fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn abs(root: &Path, rel: &str) -> String {
    root.join(rel)
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/")
}

/// Follow `pub use` re-exports to the defining entity (bounded).
fn entity<'a>(cut: &'a Cut, path: &str) -> Option<&'a Entity> {
    let mut p = path.to_owned();
    for _ in 0..8 {
        let e = cut.entities.iter().find(|e| e.path == p)?;
        match (e.kind(), &e.target) {
            ("reexport", Some(t)) => p = t.clone(),
            _ => return Some(e),
        }
    }
    None
}

/// Parameter names of a `fn` signature, when every parameter is `name: Type` (or `mut name`).
fn param_names(signature: &str) -> Result<Vec<String>, String> {
    let open = signature.find('(').ok_or("no parameter list")?;
    let (mut depth, mut close) = (0i32, None);
    for (i, c) in signature[open..].char_indices() {
        match c {
            '(' | '<' | '[' => depth += 1,
            ')' | '>' | ']' => {
                depth -= 1;
                if depth == 0 && c == ')' {
                    close = Some(open + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let inner = &signature[open + 1..close.ok_or("unbalanced parameters")?];
    let (mut parts, mut cur, mut d) = (Vec::new(), String::new(), 0i32);
    for c in inner.chars() {
        match c {
            '(' | '<' | '[' => d += 1,
            ')' | '>' | ']' => d -= 1,
            ',' if d == 0 => {
                parts.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    parts.push(cur);
    parts
        .iter()
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .map(|p| {
            let pat = p.split(':').next().unwrap_or("").trim();
            let pat = pat.strip_prefix("mut ").unwrap_or(pat).trim();
            if pat.contains("self") {
                Err("a method (self parameter)".to_owned())
            } else if pat.chars().all(|c| c.is_alphanumeric() || c == '_') && !pat.is_empty() {
                Ok(pat.to_owned())
            } else {
                Err(format!("parameter pattern `{pat}`"))
            }
        })
        .collect()
}

/// A module of the facade: re-exported names and Stitch functions, and child modules.
#[derive(Default)]
struct Module {
    /// `use` paths copied from the original files (std/core/alloc and dependency crates only),
    /// so passed-through signatures name the same types.
    imports: BTreeSet<String>,
    reexports: BTreeSet<String>,
    functions: Vec<String>,
    children: BTreeMap<String, Module>,
}

impl Module {
    fn at(&mut self, path: &[String]) -> &mut Module {
        let mut m = self;
        for seg in path {
            m = m.children.entry(seg.clone()).or_default();
        }
        m
    }

    fn render(&self, real: &str, path: &[String], out: &mut String, depth: usize) {
        let pad = "    ".repeat(depth);
        let here = if path.is_empty() {
            real.to_owned()
        } else {
            format!("{real}::{}", path.join("::"))
        };
        // Private glob: names the signatures use resolve, nothing extra becomes reachable.
        let _ = writeln!(out, "{pad}#[allow(unused_imports)]\n{pad}use {here}::*;");
        for i in &self.imports {
            // A name this module already re-exports or defines would be defined twice.
            let last = i.rsplit("::").next().unwrap_or(i);
            let defined = self.reexports.contains(last)
                || self
                    .functions
                    .iter()
                    .any(|f| f.contains(&format!("fn {last}")));
            if !defined {
                let _ = writeln!(out, "{pad}#[allow(unused_imports)]\n{pad}use {i};");
            }
        }
        if !self.reexports.is_empty() {
            let names: Vec<&str> = self.reexports.iter().map(String::as_str).collect();
            let _ = writeln!(out, "{pad}pub use {here}::{{{}}};", names.join(", "));
        }
        for f in &self.functions {
            for line in f.lines() {
                let _ = writeln!(out, "{pad}{line}");
            }
        }
        for (name, child) in &self.children {
            let _ = writeln!(out, "{pad}pub mod {name} {{");
            let mut p = path.to_vec();
            p.push(name.clone());
            child.render(real, &p, out, depth + 1);
            let _ = writeln!(out, "{pad}}}");
        }
    }
}

fn dep_line(root: &Path, d: &Dep, replaced: &BTreeMap<String, String>) -> String {
    if let Some(dir) = replaced.get(&d.package) {
        // The facade answers to the same name the code uses.
        return format!(
            "{} = {{ package = {}, path = {} }}",
            d.name,
            toml_str(&format!("{}-pw-facade", d.package)),
            toml_str(dir)
        );
    }
    let mut fields = vec![format!("package = {}", toml_str(&d.package))];
    match &d.path {
        Some(p) => fields.push(format!("path = {}", toml_str(&abs(root, p)))),
        None => fields.push(format!(
            "version = {}",
            toml_str(if d.req.is_empty() { "*" } else { &d.req })
        )),
    }
    if !d.features.is_empty() {
        let f: Vec<String> = d.features.iter().map(|x| toml_str(x)).collect();
        fields.push(format!("features = [{}]", f.join(", ")));
    }
    if !d.default_features {
        fields.push("default-features = false".into());
    }
    if d.optional {
        fields.push("optional = true".into());
    }
    format!("{} = {{ {} }}", d.name, fields.join(", "))
}

fn deps_section(root: &Path, deps: &[Dep], replaced: &BTreeMap<String, String>) -> String {
    let mut sections: BTreeMap<(Option<String>, String), Vec<String>> = BTreeMap::new();
    for d in deps {
        let table = match d.kind.as_str() {
            "dev" => "dev-dependencies",
            "build" => "build-dependencies",
            _ => "dependencies",
        };
        sections
            .entry((d.target.clone(), table.to_owned()))
            .or_default()
            .push(dep_line(root, d, replaced));
    }
    let mut out = String::new();
    for ((target, table), lines) in sections {
        match target {
            Some(t) => {
                let _ = writeln!(out, "\n[target.{}.{table}]", toml_str(&t));
            }
            None => {
                let _ = writeln!(out, "\n[{table}]");
            }
        }
        for l in lines {
            let _ = writeln!(out, "{l}");
        }
    }
    out
}

fn lib_target(u: &Unit) -> Option<&crate::cargo::UnitTarget> {
    u.targets
        .iter()
        .find(|t| t.kind.iter().any(|k| k == "lib" || k == "rlib"))
}

/// Plan the projection: write the facades and the island manifest under `plan.out` and return
/// what was written, the command the host runs, and every limit met.
pub fn build(params: &Value) -> Result<Value, String> {
    let root = Path::new(params["root"].as_str().ok_or("build: missing `root`")?);
    let plan: Plan =
        serde_json::from_value(params["plan"].clone()).map_err(|e| format!("build plan: {e}"))?;
    let files: Vec<String> = params["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str().map(str::to_owned))
        .collect();
    let (units, problems) = crate::cargo::units(
        root,
        &crate::cargo::manifests(files.iter().map(String::as_str)),
    );
    let mut cut = Cut::default();
    for t in crate::cargo::cut_targets(&units) {
        crate::cut::cut_target(root, &t, &mut cut);
    }
    let unit = units
        .iter()
        .find(|u| u.package == plan.package)
        .ok_or_else(|| format!("no package `{}`", plan.package))?;
    let lib = lib_target(unit).ok_or_else(|| {
        format!(
            "`{}` has no library target (E1 builds libraries and their unit tests)",
            plan.package
        )
    })?;
    let out = PathBuf::from(&plan.out);
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut unsupported: Vec<String> = problems;
    let mut replaced: BTreeMap<String, String> = BTreeMap::new();
    let mut facades_out = Vec::new();

    for f in &plan.facades {
        let dep_unit = units
            .iter()
            .find(|u| u.package == f.package)
            .ok_or_else(|| format!("no package `{}`", f.package))?;
        let dep_lib =
            lib_target(dep_unit).ok_or_else(|| format!("`{}` has no library target", f.package))?;
        let krate = &dep_lib.krate;
        let real = format!("pw_real_{krate}");
        let mut root_mod = Module::default();
        let public_mods: BTreeSet<&str> = cut
            .entities
            .iter()
            .filter(|e| &e.krate == krate && e.kind() == "mod" && e.public)
            .map(|e| e.path.as_str())
            .collect();
        // Reachable from outside only through a chain of `pub mod`s.
        let reachable = |path: &str| {
            let segs: Vec<&str> = path.split("::").collect();
            (2..segs.len()).all(|i| public_mods.contains(segs[..i].join("::").as_str()))
        };
        let mut types = 0usize;
        let mut withheld = Vec::new();
        for e in cut
            .entities
            .iter()
            .filter(|e| &e.krate == krate && e.public && reachable(&e.path))
        {
            let segs: Vec<String> = e.path.split("::").skip(1).map(str::to_owned).collect();
            let Some((name, module)) = segs.split_last() else {
                continue;
            };
            let is_type = match e.kind() {
                "struct" | "enum" | "union" | "trait" | "type-alias" | "const" => true,
                "reexport" => entity(&cut, &e.path).is_some_and(|t| {
                    matches!(
                        t.kind(),
                        "struct" | "enum" | "union" | "trait" | "type-alias" | "const" | "mod"
                    )
                }),
                _ => false,
            };
            if is_type {
                root_mod.at(module).reexports.insert(name.clone());
                types += 1;
            } else if matches!(e.kind(), "fn" | "static" | "reexport") {
                withheld.push(e.path.clone());
            }
        }
        let mut stitches = Vec::new();
        for s in &f.stitches {
            let segs: Vec<String> = s.symbol.split("::").skip(1).map(str::to_owned).collect();
            let Some((name, module)) = segs.split_last() else {
                unsupported.push(format!(
                    "{}: symbol `{}` names a crate, not an item",
                    s.id, s.symbol
                ));
                continue;
            };
            let target = entity(&cut, &s.symbol);
            let kind = target.map(Entity::kind).unwrap_or("");
            withheld.retain(|w| w != &s.symbol);
            if s.policy == "block" && kind != "fn" {
                stitches.push(json!({ "id": s.id, "symbol": s.symbol, "policy": "block" }));
                continue;
            }
            match (target, kind) {
                (Some(t), "fn") => {
                    // The names its signature uses: the original file's imports from std and
                    // from crates the facade also depends on.
                    let externs: BTreeSet<&str> = dep_unit
                        .deps
                        .iter()
                        .filter(|d| d.kind == "normal")
                        .map(|d| d.name.as_str())
                        .chain(["std", "core", "alloc"])
                        .collect();
                    for r in cut
                        .references
                        .iter()
                        .filter(|r| r.kind == "use" && r.file == t.file)
                    {
                        let head = r.text.split("::").next().unwrap_or("");
                        // Crate-relative imports only when they name a type: the facade
                        // re-exports types at the same paths, and importing a function would
                        // reopen the bypass the facade exists to close.
                        let local_type = matches!(head, "crate" | "self" | "super")
                            && r.resolved
                                .as_deref()
                                .and_then(|x| entity(&cut, x))
                                .is_some_and(|e| {
                                    matches!(
                                        e.kind(),
                                        "struct"
                                            | "enum"
                                            | "union"
                                            | "trait"
                                            | "type-alias"
                                            | "const"
                                    )
                                });
                        if externs.contains(head) || local_type {
                            root_mod.at(module).imports.insert(r.text.clone());
                        }
                    }
                    let sig = t.signature.clone().unwrap_or_default();
                    // The definition's name may differ from the symbol's (re-exported `as`).
                    let sig = sig.replacen(&format!("fn {}", t.name), &format!("fn {name}"), 1);
                    let body = match (s.policy.as_str(), param_names(&sig)) {
                        ("pass", Ok(args)) => format!(
                            "{}::{}({})",
                            real,
                            t.path.split("::").skip(1).collect::<Vec<_>>().join("::"),
                            args.join(", ")
                        ),
                        ("pass", Err(why)) => {
                            unsupported.push(format!(
                                "{}: cannot pass `{}` through: {why}; stubbed instead",
                                s.id, s.symbol
                            ));
                            format!(
                                "unimplemented!({})",
                                toml_str(&format!(
                                    "PatchWork stub: {} ({}): pass unsupported",
                                    s.id, s.symbol
                                ))
                            )
                        }
                        ("block", _) => format!(
                            "unimplemented!({})",
                            toml_str(&format!("PatchWork blocked: {} ({})", s.id, s.symbol))
                        ),
                        _ => format!(
                            "unimplemented!({})",
                            toml_str(&format!("PatchWork stub: {} ({})", s.id, s.symbol))
                        ),
                    };
                    root_mod.at(module).functions.push(format!(
                        "#[allow(unused_variables)]\n{sig} {{\n    {body}\n}}"
                    ));
                    stitches.push(json!({ "id": s.id, "symbol": s.symbol, "policy": s.policy, "signature": sig }));
                }
                (Some(_), "struct" | "enum" | "union" | "trait" | "type" | "const") => {
                    root_mod.at(module).reexports.insert(name.clone());
                    stitches.push(json!({ "id": s.id, "symbol": s.symbol, "policy": "pass", "note": "a type: re-exported, policies apply to functions" }));
                }
                (Some(t), k) => {
                    unsupported.push(format!(
                        "{}: `{}` is a {k} ({}); E1 substitutes free functions only",
                        s.id, s.symbol, t.path
                    ));
                }
                (None, _) => unsupported.push(format!(
                    "{}: `{}` not found in `{}`",
                    s.id, s.symbol, f.package
                )),
            }
        }
        let dir = out.join("facades").join(&f.package);
        std::fs::create_dir_all(dir.join("src")).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut src = format!(
            "//! PatchWork E1 facade for `{}`: its public types re-exported and only the declared\n//! Stitches' functions, under their policies. Generated; do not edit.\n#![allow(clippy::all)]\n",
            f.package
        );
        root_mod.render(&real, &[], &mut src, 0);
        std::fs::write(dir.join("src/lib.rs"), src).map_err(|e| e.to_string())?;
        let own: Vec<Dep> = dep_unit
            .deps
            .iter()
            .filter(|d| d.kind == "normal")
            .cloned()
            .collect();
        let manifest = format!(
            "[package]\nname = {}\nversion = {}\nedition = {}\npublish = false\n\n[lib]\nname = {}\npath = \"src/lib.rs\"\n{}{real} = {{ package = {}, path = {} }}\n",
            toml_str(&format!("{}-pw-facade", f.package)),
            toml_str(&dep_unit.version),
            toml_str(if dep_unit.edition.is_empty() { "2021" } else { &dep_unit.edition }),
            toml_str(krate),
            // The real crate's own dependencies, so copied imports resolve.
            if own.is_empty() { "\n[dependencies]\n".to_owned() } else { deps_section(root, &own, &BTreeMap::new()) },
            toml_str(&f.package),
            toml_str(&abs(root, &dep_unit.dir)),
        );
        std::fs::write(dir.join("Cargo.toml"), manifest).map_err(|e| e.to_string())?;
        replaced.insert(f.package.clone(), dir.to_string_lossy().replace('\\', "/"));
        facades_out.push(json!({
            "package": f.package,
            "dir": dir,
            "typesReexported": types,
            "stitches": stitches,
            "withheld": withheld,
        }));
    }

    let has_build = unit
        .targets
        .iter()
        .any(|t| t.kind.iter().any(|k| k == "custom-build"));
    let build_script = unit
        .targets
        .iter()
        .find(|t| t.kind.iter().any(|k| k == "custom-build"));
    // The island is the projection's root package: tests that find files relative to
    // `CARGO_MANIFEST_DIR` keep working when the host places `out` at the package's depth.
    let members = if plan.facades.is_empty() {
        String::new()
    } else {
        "members = [\"facades/*\"]\n".to_owned()
    };
    let island = format!(
        "[workspace]\n{members}resolver = \"2\"\n\n[package]\nname = {}\nversion = {}\nedition = {}\npublish = false\nautobins = false\nautotests = false\nautoexamples = false\nautobenches = false\n{}\n[lib]\nname = {}\npath = {}\n{}",
        toml_str(&unit.package),
        toml_str(&unit.version),
        toml_str(if unit.edition.is_empty() { "2021" } else { &unit.edition }),
        build_script.map(|b| format!("build = {}\n", toml_str(&abs(root, &b.src)))).unwrap_or_default(),
        toml_str(&lib.krate),
        toml_str(&abs(root, &lib.src)),
        deps_section(root, &unit.deps, &replaced),
    );
    std::fs::write(out.join("Cargo.toml"), island).map_err(|e| e.to_string())?;
    // Pin the same dependency versions as the original workspace.
    let lock = root.join(&unit.workspace).join("Cargo.lock");
    if lock.is_file() {
        let _ = std::fs::copy(&lock, out.join("Cargo.lock"));
    }
    if has_build {
        unsupported.push(format!(
            "{}: has a build script; it runs unchanged in the projection",
            unit.package
        ));
    }
    let manifest = out.join("Cargo.toml").to_string_lossy().into_owned();
    Ok(json!({
        "tier": "E1",
        "projection": out,
        "manifest": manifest,
        "package": unit.package,
        "facades": facades_out,
        "commands": [["cargo", "test", "--manifest-path", manifest, "-p", unit.package, "--lib", "--no-fail-fast"]],
        "unsupported": unsupported,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_pass_through_or_say_why_not() {
        assert_eq!(
            param_names("pub fn f(a: u8, mut b: Vec<(u8, u8)>) -> u8").unwrap(),
            ["a", "b"]
        );
        assert_eq!(
            param_names("pub fn f<T: Into<String>>(x: T)").unwrap(),
            ["x"]
        );
        assert!(param_names("pub fn f()").unwrap().is_empty());
        assert!(param_names("pub fn f(&self)")
            .unwrap_err()
            .contains("method"));
        assert!(param_names("pub fn f((a, b): (u8, u8))")
            .unwrap_err()
            .contains("pattern"));
    }
}

//! Cut, syntax tier: Rust items, module paths, `use` maps and references from tree-sitter.
//!
//! Names are resolved the way rustc's path rules allow without type information: `use`
//! declarations (aliases, groups, `self`/`super`/`crate`), items of the current module, and
//! dependency crate names. Method calls, glob imports, macro-generated items and trait dispatch
//! are reported as unresolved (`resolved: None`), never guessed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use tree_sitter::{Node, Parser};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    /// 1-based, inclusive.
    pub start_line: u32,
    pub end_line: u32,
    pub start_byte: usize,
    pub end_byte: usize,
}

/// A Rust item: a function, method, type, trait, impl block, module, constant, macro.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entity {
    /// Root-relative, `/`-separated.
    pub file: String,
    /// Crate (target) name as paths spell it, e.g. `pw_isolate`.
    pub krate: String,
    /// Qualified path: `pw_isolate::code::glob_match`, methods `crate::mod::Type::method`.
    pub path: String,
    pub name: String,
    /// `fn`, `method`, `struct`, `enum`, `union`, `trait`, `impl`, `mod`, `const`, `static`,
    /// `type`, `macro`.
    pub kind: String,
    pub span: Span,
    /// Normalized token hash, excluding comments and the item's own name: equal for a renamed
    /// or reformatted item, different after any body edit. Evidence, not identity.
    pub fingerprint: String,
    /// Text before the body (`pub fn f(a: u8) -> u8`), for functions and methods.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    pub public: bool,
    /// For `kind: "reexport"` (`pub use a::b as c;`): the qualified path it re-exports, when
    /// syntax resolution succeeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// A use of a path inside the code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub file: String,
    pub line: u32,
    /// The innermost function or method containing it (its path), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// `call`, `method`, `macro`, `type`, `path`, `use`.
    pub kind: String,
    /// As written, e.g. `code::glob_match` or `.plan`.
    pub text: String,
    /// The qualified path it names, when syntax resolution succeeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<String>,
}

/// A crate target to walk: its root file and the name its paths use.
#[derive(Debug, Clone)]
pub struct Target {
    pub krate: String,
    /// Root-relative path of `lib.rs` / `main.rs` / a test file.
    pub root_file: String,
    /// Dependency crate names (as paths spell them) visible to this target.
    pub externs: BTreeSet<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cut {
    pub entities: Vec<Entity>,
    pub references: Vec<Reference>,
    /// Files the module walk reached.
    pub files: Vec<String>,
    /// Things not understood: `#[path]` targets missing, files with syntax errors, …
    pub unsupported: Vec<String>,
    /// The same, structured: what each limit is about, so the host never parses the text.
    pub limits: Vec<Limit>,
}

/// One limit of the cut (protocol `limits`): the root-relative `file` or the `krate` it is
/// about, when it is about one; neither means the whole inventory.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    /// `true` for a failure (`problems`), `false` for something not understood (`unsupported`).
    pub problem: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub krate: Option<String>,
    pub text: String,
}

impl Cut {
    /// Record something not understood, as text and structured.
    fn unsupported(&mut self, file: Option<String>, krate: Option<String>, text: String) {
        self.unsupported.push(text.clone());
        self.limits.push(Limit {
            problem: false,
            file,
            krate,
            text,
        });
    }
}

/// FNV-1a 64, hex.
fn fnv(parts: &[&[u8]]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in *p {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn text<'a>(n: Node, src: &'a [u8]) -> &'a str {
    std::str::from_utf8(&src[n.byte_range()]).unwrap_or("")
}

fn span(n: Node) -> Span {
    Span {
        start_line: n.start_position().row as u32 + 1,
        end_line: n.end_position().row as u32 + 1,
        start_byte: n.start_byte(),
        end_byte: n.end_byte(),
    }
}

/// Leaf tokens of `n` except comments and the node `skip` (the item's name).
fn fingerprint(n: Node, skip: Option<Node>, src: &[u8]) -> String {
    let mut tokens: Vec<&[u8]> = Vec::new();
    let mut stack = vec![n];
    while let Some(x) = stack.pop() {
        if x.kind().contains("comment") || skip.is_some_and(|s| s.id() == x.id()) {
            continue;
        }
        if x.child_count() == 0 {
            tokens.push(&src[x.byte_range()]);
            continue;
        }
        let mut c = x.walk();
        let kids: Vec<Node> = x.children(&mut c).collect();
        stack.extend(kids.into_iter().rev());
    }
    fnv(&tokens)
}

/// `use` map of one module scope: alias → qualified path (as written, relative or absolute).
type Uses = BTreeMap<String, String>;

fn collect_use(n: Node, prefix: &str, src: &[u8], out: &mut Uses) {
    let join = |a: &str, b: &str| {
        if a.is_empty() {
            b.to_owned()
        } else {
            format!("{a}::{b}")
        }
    };
    match n.kind() {
        "identifier" | "crate" | "self" | "super" | "metavariable" => {
            let t = text(n, src);
            let full = join(prefix, t);
            let alias = if t == "self" {
                prefix.rsplit("::").next().unwrap_or(t)
            } else {
                t
            };
            out.insert(
                alias.to_owned(),
                if t == "self" { prefix.to_owned() } else { full },
            );
        }
        "scoped_identifier" => {
            let full = join(prefix, text(n, src));
            if let Some(name) = n.child_by_field_name("name") {
                out.insert(text(name, src).to_owned(), full);
            }
        }
        "use_as_clause" => {
            if let (Some(path), Some(alias)) = (
                n.child_by_field_name("path"),
                n.child_by_field_name("alias"),
            ) {
                out.insert(text(alias, src).to_owned(), join(prefix, text(path, src)));
            }
        }
        "scoped_use_list" => {
            let p = n
                .child_by_field_name("path")
                .map(|p| join(prefix, text(p, src)))
                .unwrap_or_else(|| prefix.to_owned());
            if let Some(list) = n.child_by_field_name("list") {
                collect_use(list, &p, src, out);
            }
        }
        "use_list" => {
            let mut c = n.walk();
            for k in n.named_children(&mut c) {
                collect_use(k, prefix, src, out);
            }
        }
        _ => {} // use_wildcard: globs are not resolved
    }
}

struct Walker<'a> {
    krate: &'a str,
    externs: &'a BTreeSet<String>,
    out: &'a mut Cut,
}

/// Items declared directly in a module scope (name → kind), to resolve local paths.
fn local_items(scope: Node, src: &[u8]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut c = scope.walk();
    for k in scope.named_children(&mut c) {
        if let Some(n) = k.child_by_field_name("name") {
            if k.kind() != "impl_item" {
                names.insert(text(n, src).to_owned());
            }
        }
    }
    names
}

impl Walker<'_> {
    /// Resolve a written path (`a::b::c`) in module `module` with `uses` and `locals`.
    fn resolve(
        &self,
        written: &str,
        module: &str,
        uses: &Uses,
        locals: &BTreeSet<String>,
    ) -> Option<String> {
        let segs: Vec<&str> = written.split("::").filter(|s| !s.is_empty()).collect();
        let (first, rest) = segs.split_first()?;
        let tail = |base: &str| {
            if rest.is_empty() {
                base.to_owned()
            } else {
                format!("{base}::{}", rest.join("::"))
            }
        };
        let parent = |m: &str| {
            m.rsplit_once("::")
                .map(|(p, _)| p.to_owned())
                .unwrap_or_else(|| m.to_owned())
        };
        match *first {
            "crate" => Some(tail(self.krate)),
            "self" => Some(tail(module)),
            "super" => Some(tail(&parent(module))),
            f if uses.contains_key(f) => {
                let target = uses[f].clone();
                // The use path itself may be relative (`self::x`, `super::x`, a local module).
                let base = if target.starts_with("crate")
                    || target.starts_with("self")
                    || target.starts_with("super")
                {
                    self.resolve(&target, module, &Uses::new(), locals)?
                } else {
                    let head = target.split("::").next().unwrap_or("");
                    if self.externs.contains(head)
                        || head == self.krate
                        || head == "std"
                        || head == "core"
                        || head == "alloc"
                    {
                        target
                    } else {
                        format!("{module}::{target}")
                    }
                };
                Some(tail(&base))
            }
            f if locals.contains(f) => Some(tail(&format!("{module}::{f}"))),
            f if self.externs.contains(f) || f == "std" || f == "core" || f == "alloc" => {
                Some(written.to_owned())
            }
            _ => None,
        }
    }

    fn reference(&mut self, n: Node, kind: &str, written: &str, ctx: &Ctx) {
        let resolved = if kind == "method" {
            None
        } else {
            self.resolve(written, &ctx.module, &ctx.uses, &ctx.locals)
        };
        self.out.references.push(Reference {
            file: ctx.file.clone(),
            line: n.start_position().row as u32 + 1,
            from: ctx.function.clone(),
            kind: kind.to_owned(),
            text: written.to_owned(),
            resolved,
        });
    }

    /// A bare type name (`ConceptFile` after `use …::ConceptFile`): kept only when it resolves,
    /// so generic parameters and prelude types add no noise.
    fn type_name(&mut self, n: Node, written: &str, ctx: &Ctx) {
        if let Some(resolved) = self.resolve(written, &ctx.module, &ctx.uses, &ctx.locals) {
            self.out.references.push(Reference {
                file: ctx.file.clone(),
                line: n.start_position().row as u32 + 1,
                from: ctx.function.clone(),
                kind: "type".to_owned(),
                text: written.to_owned(),
                resolved: Some(resolved),
            });
        }
    }

    /// Calls written inside a macro's arguments (`json!(a::b(x))`, `format!("{}", f())`):
    /// tree-sitter leaves them as flat tokens, so `path ( … )` and `.name ( … )` are read off
    /// the token sequence. What the macro expands to is still not modelled.
    fn macro_calls(&mut self, tt: Node, src: &[u8], ctx: &Ctx) {
        let mut c = tt.walk();
        let kids: Vec<Node> = tt.children(&mut c).collect();
        let (mut path, mut after_sep, mut after_dot, mut method) =
            (Vec::<Node>::new(), false, false, false);
        for k in kids {
            match k.kind() {
                "identifier" | "self" | "super" | "crate" => {
                    if after_sep && !path.is_empty() {
                        path.push(k);
                    } else {
                        path = vec![k];
                        method = after_dot;
                    }
                    after_sep = false;
                    after_dot = false;
                }
                "::" => after_sep = true,
                "." => {
                    path.clear();
                    after_sep = false;
                    after_dot = true;
                }
                "token_tree" => {
                    if !path.is_empty() && !after_sep && k.child(0).is_some_and(|o| o.kind() == "(")
                    {
                        let written: Vec<&str> = path.iter().map(|n| text(*n, src)).collect();
                        if method {
                            self.reference(path[0], "method", &format!(".{}", written[0]), ctx);
                        } else {
                            self.reference(path[0], "call", &written.join("::"), ctx);
                        }
                    }
                    path.clear();
                    (after_sep, after_dot, method) = (false, false, false);
                }
                _ => {
                    path.clear();
                    (after_sep, after_dot, method) = (false, false, false);
                }
            }
        }
    }

    /// References inside a body or type.
    fn refs(&mut self, n: Node, src: &[u8], ctx: &Ctx) {
        let mut stack = vec![n];
        while let Some(x) = stack.pop() {
            match x.kind() {
                "call_expression" => {
                    if let Some(f) = x.child_by_field_name("function") {
                        let f = if f.kind() == "generic_function" {
                            f.child_by_field_name("function").unwrap_or(f)
                        } else {
                            f
                        };
                        match f.kind() {
                            "identifier" | "scoped_identifier" => {
                                self.reference(f, "call", text(f, src), ctx)
                            }
                            "field_expression" => {
                                if let Some(field) = f.child_by_field_name("field") {
                                    self.reference(
                                        field,
                                        "method",
                                        &format!(".{}", text(field, src)),
                                        ctx,
                                    );
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "macro_invocation" => {
                    if let Some(m) = x.child_by_field_name("macro") {
                        self.reference(m, "macro", text(m, src), ctx);
                    }
                }
                "scoped_type_identifier" => self.reference(x, "type", text(x, src), ctx),
                "type_identifier"
                    if x.parent()
                        .is_none_or(|p| p.kind() != "scoped_type_identifier") =>
                {
                    self.type_name(x, text(x, src), ctx)
                }
                "token_tree" => self.macro_calls(x, src, ctx),
                "scoped_identifier"
                    if x.parent().is_some_and(|p| {
                        p.kind() != "call_expression"
                            && p.kind() != "scoped_identifier"
                            && p.kind() != "generic_function"
                    }) =>
                {
                    self.reference(x, "path", text(x, src), ctx);
                }
                _ => {}
            }
            // Nested items are walked as items, not as references of this body.
            if x.id() != n.id() && is_item(x.kind()) {
                continue;
            }
            let mut c = x.walk();
            let kids: Vec<Node> = x.named_children(&mut c).collect();
            stack.extend(kids.into_iter().rev());
        }
    }

    fn entity(&mut self, n: Node, kind: &str, path: String, name: &str, src: &[u8], ctx: &Ctx) {
        let name_node = n.child_by_field_name("name");
        let signature = matches!(kind, "fn" | "method").then(|| {
            let end = n
                .child_by_field_name("body")
                .map_or(n.end_byte(), |b| b.start_byte());
            String::from_utf8_lossy(&src[n.start_byte()..end])
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        });
        let public = {
            let mut c = n.walk();
            let vis = n
                .children(&mut c)
                .any(|k| k.kind() == "visibility_modifier" && text(k, src) == "pub");
            vis
        };
        self.out.entities.push(Entity {
            file: ctx.file.clone(),
            krate: self.krate.to_owned(),
            path,
            name: name.to_owned(),
            kind: kind.to_owned(),
            span: span(n),
            fingerprint: fingerprint(n, name_node, src),
            signature,
            public,
            target: None,
        });
    }

    /// Walk the items of a module scope (`source_file` or a `declaration_list`).
    fn items(
        &mut self,
        scope: Node,
        src: &[u8],
        ctx: &Ctx,
        files: &mut Vec<(String, String)>,
        dir: &Path,
    ) {
        let mut uses = Uses::new();
        let mut c = scope.walk();
        for k in scope.named_children(&mut c) {
            if k.kind() == "use_declaration" {
                if let Some(arg) = k.child_by_field_name("argument") {
                    collect_use(arg, "", src, &mut uses);
                }
            }
        }
        let ctx = Ctx {
            uses,
            locals: local_items(scope, src),
            ..ctx.clone()
        };
        let mut c = scope.walk();
        let kids: Vec<Node> = scope.named_children(&mut c).collect();
        for (i, k) in kids.iter().enumerate() {
            let k = *k;
            let name = k
                .child_by_field_name("name")
                .map(|n| text(n, src).to_owned());
            let child_path = |n: &str| format!("{}::{n}", ctx.module);
            match k.kind() {
                "function_item" => {
                    let n = name.unwrap_or_default();
                    let path = child_path(&n);
                    self.entity(k, "fn", path.clone(), &n, src, &ctx);
                    let inner = body_ctx(&ctx, path, k, src);
                    self.refs(k, src, &inner);
                }
                "struct_item" | "enum_item" | "union_item" | "trait_item" | "const_item"
                | "static_item" | "type_item" | "macro_definition" => {
                    let n = name.unwrap_or_default();
                    let kind = match k.kind() {
                        "struct_item" => "struct",
                        "enum_item" => "enum",
                        "union_item" => "union",
                        "trait_item" => "trait",
                        "const_item" => "const",
                        "static_item" => "static",
                        "type_item" => "type",
                        _ => "macro",
                    };
                    self.entity(k, kind, child_path(&n), &n, src, &ctx);
                    self.refs(k, src, &ctx);
                }
                "impl_item" => {
                    let ty = k
                        .child_by_field_name("type")
                        .map(|t| {
                            let t = if t.kind() == "generic_type" {
                                t.child_by_field_name("type").unwrap_or(t)
                            } else {
                                t
                            };
                            text(t, src).rsplit("::").next().unwrap_or("").to_owned()
                        })
                        .unwrap_or_default();
                    let trait_name = k
                        .child_by_field_name("trait")
                        .map(|t| text(t, src).to_owned());
                    let impl_path = match &trait_name {
                        Some(tr) => format!("{}::<impl {tr} for {ty}>", ctx.module),
                        None => format!("{}::<impl {ty}>", ctx.module),
                    };
                    self.entity(k, "impl", impl_path, &ty, src, &ctx);
                    if let Some(body) = k.child_by_field_name("body") {
                        let mut bc = body.walk();
                        for m in body.named_children(&mut bc) {
                            if m.kind() == "function_item" {
                                let mn = m
                                    .child_by_field_name("name")
                                    .map(|n| text(n, src).to_owned())
                                    .unwrap_or_default();
                                let path = format!("{}::{ty}::{mn}", ctx.module);
                                self.entity(m, "method", path.clone(), &mn, src, &ctx);
                                let inner = body_ctx(&ctx, path, m, src);
                                self.refs(m, src, &inner);
                            }
                        }
                    }
                    if let Some(t) = k.child_by_field_name("trait") {
                        self.reference(t, "type", text(t, src), &ctx);
                    }
                }
                "mod_item" => {
                    let n = name.unwrap_or_default();
                    let path = child_path(&n);
                    self.entity(k, "mod", path.clone(), &n, src, &ctx);
                    let module_ctx = Ctx {
                        module: path,
                        function: None,
                        ..ctx.clone()
                    };
                    match k.child_by_field_name("body") {
                        Some(body) => self.items(body, src, &module_ctx, files, &dir.join(&n)),
                        None => {
                            // `#[path = "…"]` on the preceding attribute, else `n.rs` / `n/mod.rs`.
                            let attr = kids[..i]
                                .iter()
                                .rev()
                                .take_while(|a| a.kind() == "attribute_item")
                                .find_map(|a| {
                                    let t = text(*a, src);
                                    t.contains("path")
                                        .then(|| t.split('"').nth(1).map(str::to_owned))
                                        .flatten()
                                });
                            let candidates = match attr {
                                Some(p) => vec![dir.join(p)],
                                None => {
                                    vec![dir.join(format!("{n}.rs")), dir.join(&n).join("mod.rs")]
                                }
                            };
                            match candidates.into_iter().find(|c| c.is_file()) {
                                Some(f) => files.push((
                                    f.to_string_lossy().into_owned(),
                                    module_ctx.module.clone(),
                                )),
                                None => self.out.unsupported(
                                    Some(ctx.file.clone()),
                                    None,
                                    format!("{}: module `{n}` has no file", ctx.file),
                                ),
                            }
                        }
                    }
                }
                "use_declaration" => {
                    if let Some(arg) = k.child_by_field_name("argument") {
                        let mut one = Uses::new();
                        collect_use(arg, "", src, &mut one);
                        let public = {
                            let mut vc = k.walk();
                            let vis = k.children(&mut vc).any(|v| {
                                v.kind() == "visibility_modifier" && text(v, src) == "pub"
                            });
                            vis
                        };
                        for (alias, full) in &one {
                            self.reference(
                                arg,
                                "use",
                                full,
                                &Ctx {
                                    function: None,
                                    ..ctx.clone()
                                },
                            );
                            if public {
                                // A re-export is an item of this module naming another one.
                                let target =
                                    self.resolve(full, &ctx.module, &Uses::new(), &ctx.locals);
                                self.out.entities.push(Entity {
                                    file: ctx.file.clone(),
                                    krate: self.krate.to_owned(),
                                    path: child_path(alias),
                                    name: alias.clone(),
                                    kind: "reexport".into(),
                                    span: span(k),
                                    fingerprint: fnv(&[full.as_bytes()]),
                                    signature: None,
                                    public: true,
                                    target,
                                });
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// The context inside function `f` (`path`): the module's, plus `use` declarations written in
/// its body (nested items keep their own).
fn body_ctx(ctx: &Ctx, path: String, f: Node, src: &[u8]) -> Ctx {
    let mut inner = Ctx {
        function: Some(path),
        ..ctx.clone()
    };
    let mut stack: Vec<Node> = f.child_by_field_name("body").into_iter().collect();
    while let Some(x) = stack.pop() {
        if x.kind() == "use_declaration" {
            if let Some(arg) = x.child_by_field_name("argument") {
                collect_use(arg, "", src, &mut inner.uses);
            }
            continue;
        }
        let mut c = x.walk();
        stack.extend(
            x.named_children(&mut c)
                .filter(|k| k.kind() == "use_declaration" || !is_item(k.kind())),
        );
    }
    inner
}

fn is_item(kind: &str) -> bool {
    matches!(
        kind,
        "function_item"
            | "struct_item"
            | "enum_item"
            | "union_item"
            | "trait_item"
            | "impl_item"
            | "mod_item"
            | "const_item"
            | "static_item"
            | "type_item"
            | "macro_definition"
    )
}

#[derive(Clone)]
struct Ctx {
    file: String,
    module: String,
    function: Option<String>,
    uses: Uses,
    locals: BTreeSet<String>,
}

/// Files one target's module walk reads at most; past it the cut says it is incomplete.
pub const MAX_FILES_PER_TARGET: usize = 20_000;

/// Walk one crate target's module tree from its root file. `root` is the Work Space root that
/// `Target::root_file` and the output file paths are relative to.
pub fn cut_target(root: &Path, t: &Target, out: &mut Cut) {
    cut_target_bounded(root, t, out, MAX_FILES_PER_TARGET)
}

/// [`cut_target`] reading at most `max` files; reports the cut as incomplete past it.
pub fn cut_target_bounded(root: &Path, t: &Target, out: &mut Cut, max: usize) {
    let mut parser = Parser::new();
    if parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .is_err()
    {
        out.unsupported(None, None, "tree-sitter-rust grammar could not load".into());
        return;
    }
    let mut queue: Vec<(String, String)> = vec![(
        root.join(&t.root_file).to_string_lossy().into_owned(),
        t.krate.clone(),
    )];
    let mut seen = BTreeSet::new();
    while let Some((abs, module)) = queue.pop() {
        if seen.contains(&abs) {
            continue;
        }
        if seen.len() >= max {
            out.unsupported(
                None,
                Some(t.krate.clone()),
                format!(
                    "{}: module walk stopped after {max} files; the cut is incomplete",
                    t.krate
                ),
            );
            break;
        }
        seen.insert(abs.clone());
        let path = Path::new(&abs);
        let Ok(src) = std::fs::read(path) else {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            out.unsupported(Some(rel), None, format!("{abs}: unreadable"));
            continue;
        };
        let Some(tree) = parser.parse(&src, None) else {
            continue;
        };
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        if tree.root_node().has_error() {
            out.unsupported(
                Some(rel.clone()),
                None,
                format!("{rel}: syntax errors; items around them may be missing"),
            );
        }
        out.files.push(rel.clone());
        // Child modules of `lib.rs`, `main.rs` and `mod.rs` live beside them; of `x.rs` in `x/`.
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parent = path.parent().unwrap_or(root);
        let dir = if matches!(stem.as_str(), "lib" | "main" | "mod")
            || abs == root.join(&t.root_file).to_string_lossy()
        {
            parent.to_path_buf()
        } else {
            parent.join(&stem)
        };
        let ctx = Ctx {
            file: rel,
            module,
            function: None,
            uses: Uses::new(),
            locals: BTreeSet::new(),
        };
        let mut w = Walker {
            krate: &t.krate,
            externs: &t.externs,
            out,
        };
        let mut next = Vec::new();
        w.items(tree.root_node(), &src, &ctx, &mut next, &dir);
        queue.extend(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, body: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    fn fixture(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pw-pack-rust-cut-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn module_tree_items_and_resolved_references() {
        let dir = fixture("tree");
        write(&dir, "src/lib.rs", "pub mod store;\nmod util { pub fn helper() {} }\nuse store::{write as put, Record};\n/// doc\npub fn main_api(r: Record) { put(r); util::helper(); crate::store::read(); dep::go(); r.save(); vec![1]; }\npub fn in_macros<T>(_t: T) { assert!(util::helper() == (), \"{}\", format!(\"{:?}\", crate::store::read())); println!(\"{}\", r.save()); }\npub fn local_use() { use store::inner::deep as d; d(); }\n");
        write(&dir, "src/store.rs", "pub struct Record;\nimpl Record { pub fn save(&self) {} }\npub fn write(_r: Record) {}\npub fn read() {}\npub(crate) mod inner;\n");
        write(
            &dir,
            "src/store/inner.rs",
            "pub fn deep() { super::read(); }\n",
        );
        let t = Target {
            krate: "app".into(),
            root_file: "src/lib.rs".into(),
            externs: ["dep".to_owned()].into(),
        };
        let mut cut = Cut::default();
        cut_target(&dir, &t, &mut cut);
        let paths: Vec<&str> = cut.entities.iter().map(|e| e.path.as_str()).collect();
        for p in [
            "app::store",
            "app::store::Record",
            "app::store::Record::save",
            "app::store::write",
            "app::store::inner::deep",
            "app::util::helper",
            "app::main_api",
        ] {
            assert!(paths.contains(&p), "{p} in {paths:?}");
        }
        assert_eq!(cut.files.len(), 3);
        let refs: Vec<(&str, Option<&str>)> = cut
            .references
            .iter()
            .filter(|r| r.from.as_deref() == Some("app::main_api"))
            .map(|r| (r.text.as_str(), r.resolved.as_deref()))
            .collect();
        assert!(
            refs.contains(&("put", Some("app::store::write"))),
            "alias through `use … as`: {refs:?}"
        );
        assert!(refs.contains(&("util::helper", Some("app::util::helper"))));
        assert!(refs.contains(&("crate::store::read", Some("app::store::read"))));
        assert!(
            refs.contains(&("dep::go", Some("dep::go"))),
            "dependency crates resolve to themselves"
        );
        assert!(
            refs.contains(&(".save", None)),
            "method calls stay unresolved"
        );
        assert!(
            refs.contains(&("Record", Some("app::store::Record"))),
            "a bare type name resolves through `use`: {refs:?}"
        );
        let in_macros: Vec<(&str, Option<&str>)> = cut
            .references
            .iter()
            .filter(|r| r.from.as_deref() == Some("app::in_macros"))
            .map(|r| (r.text.as_str(), r.resolved.as_deref()))
            .collect();
        for want in [
            ("util::helper", Some("app::util::helper")),
            ("crate::store::read", Some("app::store::read")),
            (".save", None),
        ] {
            assert!(
                in_macros.contains(&want),
                "calls inside macro arguments: {in_macros:?}"
            );
        }
        assert!(
            cut.references
                .iter()
                .any(|r| r.from.as_deref() == Some("app::local_use")
                    && r.resolved.as_deref() == Some("app::store::inner::deep")),
            "a `use` inside a function body applies to it"
        );
        assert!(
            !in_macros.iter().any(|(t, _)| *t == "T"),
            "generic parameters are not references"
        );
        let deep: Vec<_> = cut
            .references
            .iter()
            .filter(|r| r.from.as_deref() == Some("app::store::inner::deep"))
            .collect();
        assert_eq!(
            deep[0].resolved.as_deref(),
            Some("app::store::read"),
            "super:: from a file module"
        );
        let f = cut
            .entities
            .iter()
            .find(|e| e.path == "app::main_api")
            .unwrap();
        assert_eq!(f.signature.as_deref(), Some("pub fn main_api(r: Record)"));
        assert!(f.public && f.span.start_line == 5);
        assert!(cut.unsupported.is_empty(), "{:?}", cut.unsupported);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn public_uses_are_reexports_pointing_at_their_targets() {
        let dir = fixture("reexport");
        write(
            &dir,
            "src/lib.rs",
            "mod http;
pub use http::{parse as parse_request, Request};
use http::private;
",
        );
        write(
            &dir,
            "src/http.rs",
            "pub fn parse() {}
pub struct Request;
pub fn private() {}
",
        );
        let t = Target {
            krate: "srv".into(),
            root_file: "src/lib.rs".into(),
            externs: BTreeSet::new(),
        };
        let mut cut = Cut::default();
        cut_target(&dir, &t, &mut cut);
        let re: Vec<(&str, Option<&str>)> = cut
            .entities
            .iter()
            .filter(|e| e.kind == "reexport")
            .map(|e| (e.path.as_str(), e.target.as_deref()))
            .collect();
        assert!(
            re.contains(&("srv::parse_request", Some("srv::http::parse"))),
            "{re:?}"
        );
        assert!(re.contains(&("srv::Request", Some("srv::http::Request"))));
        assert_eq!(re.len(), 2, "private uses are not re-exports");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_named_items_in_different_modules_stay_distinct() {
        let dir = fixture("homonyms");
        write(&dir, "src/lib.rs", "pub mod a { pub fn helper() {} }\npub mod b { pub fn helper() {} }\nuse b::helper;\npub fn run() { a::helper(); helper(); }\n");
        let t = Target {
            krate: "h".into(),
            root_file: "src/lib.rs".into(),
            externs: BTreeSet::new(),
        };
        let mut cut = Cut::default();
        cut_target(&dir, &t, &mut cut);
        let calls: Vec<Option<&str>> = cut
            .references
            .iter()
            .filter(|r| r.kind == "call")
            .map(|r| r.resolved.as_deref())
            .collect();
        assert_eq!(
            calls,
            [Some("h::a::helper"), Some("h::b::helper")],
            "qualified, not by name"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_renamed_dependency_resolves_through_the_name_the_code_uses() {
        let dir = fixture("rename");
        write(&dir, "src/lib.rs", "pub fn run() { store2::write(); }\n");
        // `store2 = { package = "store" }`: cargo metadata gives the code name `store2`.
        let t = Target {
            krate: "r".into(),
            root_file: "src/lib.rs".into(),
            externs: ["store2".to_owned()].into(),
        };
        let mut cut = Cut::default();
        cut_target(&dir, &t, &mut cut);
        assert_eq!(cut.references[0].resolved.as_deref(), Some("store2::write"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bounded_walk_says_it_is_incomplete() {
        let dir = fixture("bounded");
        write(&dir, "src/lib.rs", "mod a;\nmod b;\n");
        write(&dir, "src/a.rs", "pub fn x() {}\n");
        write(&dir, "src/b.rs", "pub fn y() {}\n");
        let t = Target {
            krate: "k".into(),
            root_file: "src/lib.rs".into(),
            externs: BTreeSet::new(),
        };
        let mut cut = Cut::default();
        cut_target_bounded(&dir, &t, &mut cut, 2);
        assert_eq!(cut.files.len(), 2);
        assert!(
            cut.unsupported.iter().any(|u| u.contains("incomplete")),
            "{:?}",
            cut.unsupported
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fingerprints_ignore_names_comments_and_layout_but_not_bodies() {
        let dir = fixture("fp");
        let t = Target {
            krate: "c".into(),
            root_file: "src/lib.rs".into(),
            externs: BTreeSet::new(),
        };
        let fp = |body: &str| {
            write(&dir, "src/lib.rs", body);
            let mut cut = Cut::default();
            cut_target(&dir, &t, &mut cut);
            cut.entities[0].fingerprint.clone()
        };
        let a = fp("fn alpha(x: u8) -> u8 { x + 1 }");
        assert_eq!(
            a,
            fp("fn beta(x: u8) -> u8 {\n    // comment\n    x + 1\n}"),
            "rename + layout"
        );
        assert_ne!(a, fp("fn alpha(x: u8) -> u8 { x + 2 }"), "body edit");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

//! Cut, syntax tier: Rust items, module paths, `use` maps and references from tree-sitter.
//!
//! Names are resolved the way rustc's path rules allow without type information: `use`
//! declarations (aliases, groups, `self`/`super`/`crate`), items of the current module, and
//! dependency crate names. Method calls, glob imports, macro-generated items and trait dispatch
//! are reported as unresolved (`resolved: None`), never guessed.
//!
//! Every declaration the parser sees has an outcome ([`DECLARATIONS`]): mapped to a template, a
//! reference, an attribute on its item, or trivia. One this table doesn't know is reported as a
//! limit, so nothing is dropped silently (ADR 0020's total classification).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use tree_sitter::{Node, Parser};

use crate::templates::{qualified, template};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    /// 1-based, inclusive.
    pub start_line: u32,
    pub end_line: u32,
    pub start_byte: usize,
    pub end_byte: usize,
}

/// A Rust item, or structure under one: anything the plugin has a template for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entity {
    /// Root-relative, `/`-separated.
    pub file: String,
    /// Crate (target) name as paths spell it, e.g. `pw_isolate`.
    pub krate: String,
    /// Qualified path: `pw_isolate::code::glob_match`, methods `crate::mod::Type::method`,
    /// fields `crate::mod::Type.name`, parameters `crate::mod::Type::<T>`, closures
    /// `crate::mod::f::{closure#0}`. A path says where to find it; it's unique only with `file`
    /// and `span` (the same method name in two trait impls).
    pub path: String,
    pub name: String,
    /// Its template's qualified id (`rust.struct`).
    pub template: String,
    /// The block type that template classifies.
    pub base: String,
    /// The template's tags.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    pub span: Span,
    /// Normalized token hash, excluding comments and the item's own name: equal for a renamed
    /// or reformatted item, different after any body edit. Evidence, not identity.
    pub fingerprint: String,
    /// Text before the body or value (`pub fn f(a: u8) -> u8`, `pub struct S<T: Bound>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    pub public: bool,
    /// What it's written in, when that isn't its module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// A visibility narrower than `pub`, as written (`pub(crate)`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
    /// Attributes that change what it means, as written (`cfg(windows)`, `derive(Clone)`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attrs: Vec<String>,
    /// How a function takes `self`, as written (`&mut self`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver: Option<String>,
    /// A function's or closure's modifiers (`async`, `const`, `unsafe`, `extern "C"`, `move`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub qualifiers: Vec<String>,
    /// For a re-export (`pub use a::b as c;`): the qualified path it re-exports, when syntax
    /// resolution succeeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// The type an impl is for: its qualified path, else as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_type: Option<String>,
    /// The trait an impl implements: its qualified path, else as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implements: Option<String>,
}

impl Entity {
    /// Its template's local id (`struct`).
    pub fn kind(&self) -> &str {
        crate::templates::local(&self.template)
    }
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
    /// Closures seen per enclosing item, so each gets a stable ordinal.
    closures: BTreeMap<String, u32>,
    /// Declaration kinds already reported as not understood, per file.
    reported: BTreeSet<(String, String)>,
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
                "closure_expression" => self.closure(x, src, ctx),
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

    /// Record an entity of template `id` (local); its index, to add what only its shape has.
    fn entity(
        &mut self,
        n: Node,
        id: &str,
        path: String,
        name: &str,
        src: &[u8],
        ctx: &Ctx,
    ) -> usize {
        let t = template(id);
        let vis = visibility(n, src);
        let signature = match id {
            "crate" | "macro" | "macro-call" => None,
            _ => Some(header(n, src)),
        };
        self.out.entities.push(Entity {
            file: ctx.file.clone(),
            krate: self.krate.to_owned(),
            path,
            name: name.to_owned(),
            template: qualified(id),
            base: t.base.clone(),
            tags: t.tags.clone(),
            span: span(n),
            fingerprint: fingerprint(n, n.child_by_field_name("name"), src),
            signature,
            public: vis == Some("pub"),
            parent: ctx.parent.clone(),
            visibility: vis.filter(|v| *v != "pub").map(str::to_owned),
            attrs: attributes(n, src),
            ..Entity::default()
        });
        self.out.entities.len() - 1
    }

    /// A function, in any scope: its entity, parameters, references and the items in its body.
    fn callable(
        &mut self,
        k: Node,
        id: &str,
        path: String,
        src: &[u8],
        ctx: &Ctx,
        walk: &mut Walk,
    ) -> usize {
        let name = field_text(k, "name", src);
        let at = self.entity(k, id, path.clone(), &name, src, ctx);
        let params = k.child_by_field_name("parameters");
        self.out.entities[at].receiver = params.and_then(|p| {
            let mut c = p.walk();
            let first = p
                .named_children(&mut c)
                .find(|x| x.kind() != "attribute_item");
            first
                .filter(|x| x.kind() == "self_parameter")
                .map(|x| words(text(x, src)))
        });
        let mut c = k.walk();
        if let Some(m) = k
            .children(&mut c)
            .find(|x| x.kind() == "function_modifiers")
        {
            let mut c = m.walk();
            self.out.entities[at].qualifiers =
                m.children(&mut c).map(|q| words(text(q, src))).collect();
        }
        self.generics(k, &path, src, ctx);
        let inner = body_ctx(ctx, path, k, src);
        self.refs(k, src, &inner);
        if let Some(body) = k.child_by_field_name("body") {
            self.nested(body, src, &inner, walk);
        }
        at
    }

    /// The items written in a function body, wherever in it, under the function's path.
    fn nested(&mut self, body: Node, src: &[u8], ctx: &Ctx, walk: &mut Walk) {
        let mut stack = vec![body];
        while let Some(x) = stack.pop() {
            let mut c = x.walk();
            let kids: Vec<Node> = x.named_children(&mut c).collect();
            for k in kids.into_iter().rev() {
                if is_item(k.kind()) {
                    self.item(k, src, ctx, walk);
                } else {
                    stack.push(k);
                }
            }
        }
    }

    /// The generic parameters `n` declares, as entities under `owner`.
    fn generics(&mut self, n: Node, owner: &str, src: &[u8], ctx: &Ctx) {
        let Some(list) = n.child_by_field_name("type_parameters") else {
            return;
        };
        let ctx = Ctx {
            parent: Some(owner.to_owned()),
            ..ctx.clone()
        };
        let mut c = list.walk();
        for k in list.named_children(&mut c) {
            let id = match k.kind() {
                "type_parameter" => "type-param",
                "lifetime_parameter" => "lifetime-param",
                "const_parameter" => "const-param",
                _ => continue,
            };
            let name = field_text(k, "name", src);
            self.entity(k, id, format!("{owner}::<{name}>"), &name, src, &ctx);
        }
    }

    /// The fields of a struct, union or variant `owner`, from its body.
    fn fields(&mut self, list: Node, owner: &str, src: &[u8], ctx: &Ctx) {
        let ctx = Ctx {
            parent: Some(owner.to_owned()),
            ..ctx.clone()
        };
        match list.kind() {
            "field_declaration_list" => {
                let mut c = list.walk();
                for f in list.named_children(&mut c) {
                    if f.kind() == "field_declaration" {
                        let name = field_text(f, "name", src);
                        self.entity(f, "field", format!("{owner}.{name}"), &name, src, &ctx);
                    }
                }
            }
            "ordered_field_declaration_list" => {
                let mut c = list.walk();
                let types: Vec<Node> = list.children_by_field_name("type", &mut c).collect();
                for (i, t) in types.into_iter().enumerate() {
                    let name = i.to_string();
                    let at = self.entity(t, "field", format!("{owner}.{i}"), &name, src, &ctx);
                    let vis = t
                        .prev_named_sibling()
                        .filter(|p| p.kind() == "visibility_modifier")
                        .map(|p| text(p, src));
                    self.out.entities[at].public = vis == Some("pub");
                    self.out.entities[at].visibility =
                        vis.filter(|v| *v != "pub").map(str::to_owned);
                }
            }
            _ => {}
        }
    }

    /// A closure, under the function or item it's written in. Calls in it stay its function's.
    fn closure(&mut self, n: Node, src: &[u8], ctx: &Ctx) {
        let owner = ctx.function.clone().unwrap_or_else(|| ctx.scope.clone());
        let number = self.closures.entry(owner.clone()).or_default();
        let name = format!("{{closure#{number}}}");
        *number += 1;
        let ctx = Ctx {
            parent: Some(owner.clone()),
            ..ctx.clone()
        };
        let at = self.entity(n, "closure", format!("{owner}::{name}"), &name, src, &ctx);
        let mut c = n.walk();
        self.out.entities[at].qualifiers = n
            .children(&mut c)
            .filter(|k| matches!(k.kind(), "move" | "async"))
            .map(|k| text(k, src).to_owned())
            .collect();
    }

    /// What a trait, impl or extern block declares.
    fn members(&mut self, body: Node, of: &Members, src: &[u8], ctx: &Ctx, walk: &mut Walk) {
        let ctx = Ctx {
            parent: Some(of.parent.clone()),
            ..ctx.clone()
        };
        let mut c = body.walk();
        let kids: Vec<Node> = body.named_children(&mut c).collect();
        for m in kids {
            let name = field_text(m, "name", src);
            let path = format!("{}::{name}", of.prefix);
            let at = match m.kind() {
                "function_item" | "function_signature_item" => {
                    let id = (of.function)(m);
                    self.callable(m, id, path, src, &ctx, walk)
                }
                "const_item" => {
                    let at = self.entity(m, "assoc-const", path, &name, src, &ctx);
                    self.refs(m, src, &ctx);
                    at
                }
                "type_item" | "associated_type" => {
                    let id = if of.foreign {
                        "foreign-type"
                    } else {
                        "assoc-type"
                    };
                    let at = self.entity(m, id, path, &name, src, &ctx);
                    self.refs(m, src, &ctx);
                    at
                }
                "static_item" => {
                    let at = self.entity(m, "foreign-static", path, &name, src, &ctx);
                    self.refs(m, src, &ctx);
                    at
                }
                _ => {
                    self.item(m, src, &ctx, walk);
                    continue;
                }
            };
            if of.inherit_public {
                self.out.entities[at].public = of.public;
            }
        }
    }

    /// A macro invoked where an item goes: mapped, and what it generates stays unknown.
    fn macro_call(&mut self, k: Node, src: &[u8], ctx: &Ctx) {
        let name = k
            .child_by_field_name("macro")
            .map(|m| text(m, src).to_owned())
            .unwrap_or_default();
        self.entity(
            k,
            "macro-call",
            format!("{}::<{name}!>", ctx.scope),
            &name,
            src,
            ctx,
        );
        self.refs(k, src, ctx);
        if name.rsplit("::").next() == Some("include") {
            self.out.unsupported(
                Some(ctx.file.clone()),
                None,
                format!("{}: `include!` is not followed", ctx.file),
            );
        }
    }

    /// A declaration [`Walker::item`] has no arm for, by [`DECLARATIONS`]. One the table doesn't
    /// know is reported once per file, so nothing is dropped silently.
    fn declaration(&mut self, k: Node, src: &[u8], ctx: &Ctx) {
        match classify(k.kind()) {
            Some(Outcome::Attribute) => {
                if k.kind() == "inner_attribute_item" && text(k, src).starts_with("#![cfg(") {
                    self.out.unsupported(
                        Some(ctx.file.clone()),
                        None,
                        format!(
                            "{}: `{}` applies to the whole scope, and is not modelled",
                            ctx.file,
                            text(k, src)
                        ),
                    );
                }
            }
            Some(_) => {}
            None => {
                if self
                    .reported
                    .insert((ctx.file.clone(), k.kind().to_owned()))
                {
                    self.out.unsupported(
                        Some(ctx.file.clone()),
                        None,
                        format!("{}: `{}` is not understood", ctx.file, k.kind()),
                    );
                }
            }
        }
    }

    /// One item in a module, or in a function body.
    fn item(&mut self, k: Node, src: &[u8], ctx: &Ctx, walk: &mut Walk) {
        let name = field_text(k, "name", src);
        let child_path = |n: &str| format!("{}::{n}", ctx.scope);
        match k.kind() {
            "function_item" | "function_signature_item" => {
                let id = free_function(k, src);
                self.callable(k, id, child_path(&name), src, ctx, walk);
            }
            "struct_item" | "union_item" => {
                let id = if k.kind() == "struct_item" {
                    "struct"
                } else {
                    "union"
                };
                let path = child_path(&name);
                self.entity(k, id, path.clone(), &name, src, ctx);
                self.generics(k, &path, src, ctx);
                if let Some(body) = k.child_by_field_name("body") {
                    self.fields(body, &path, src, ctx);
                }
                self.refs(k, src, ctx);
            }
            "enum_item" => {
                let path = child_path(&name);
                let at = self.entity(k, "enum", path.clone(), &name, src, ctx);
                let (public, visibility) = {
                    let e = &self.out.entities[at];
                    (e.public, e.visibility.clone())
                };
                self.generics(k, &path, src, ctx);
                let inner = Ctx {
                    parent: Some(path.clone()),
                    ..ctx.clone()
                };
                if let Some(list) = k.child_by_field_name("body") {
                    let mut c = list.walk();
                    for v in list.named_children(&mut c) {
                        if v.kind() != "enum_variant" {
                            continue;
                        }
                        let vn = field_text(v, "name", src);
                        let vp = format!("{path}::{vn}");
                        let at = self.entity(v, "variant", vp.clone(), &vn, src, &inner);
                        self.out.entities[at].public = public;
                        self.out.entities[at].visibility = visibility.clone();
                        if let Some(body) = v.child_by_field_name("body") {
                            self.fields(body, &vp, src, ctx);
                        }
                    }
                }
                self.refs(k, src, ctx);
            }
            "trait_item" => {
                let path = child_path(&name);
                let at = self.entity(k, "trait", path.clone(), &name, src, ctx);
                let public = self.out.entities[at].public;
                self.generics(k, &path, src, ctx);
                self.refs(k, src, ctx);
                if let Some(body) = k.child_by_field_name("body") {
                    let of = Members {
                        prefix: path.clone(),
                        parent: path,
                        function: |m| {
                            if m.kind() == "function_item" {
                                "provided-method"
                            } else {
                                "required-method"
                            }
                        },
                        foreign: false,
                        inherit_public: true,
                        public,
                    };
                    self.members(body, &of, src, ctx, walk);
                }
            }
            "impl_item" => self.implementation(k, src, ctx, walk),
            "foreign_mod_item" => {
                let abi = {
                    let mut c = k.walk();
                    let m = k.children(&mut c).find(|x| x.kind() == "extern_modifier");
                    m.map_or_else(|| "extern".to_owned(), |m| words(text(m, src)))
                };
                let path = format!("{}::<{abi}>", ctx.scope);
                self.entity(k, "foreign-mod", path.clone(), &abi, src, ctx);
                if let Some(body) = k.child_by_field_name("body") {
                    let of = Members {
                        prefix: ctx.scope.clone(),
                        parent: path,
                        function: |_| "foreign-fn",
                        foreign: true,
                        inherit_public: false,
                        public: false,
                    };
                    self.members(body, &of, src, ctx, walk);
                }
            }
            "const_item" | "static_item" | "type_item" | "associated_type" | "macro_definition" => {
                let id = match k.kind() {
                    "const_item" => "const",
                    "static_item" => "static",
                    "macro_definition" => "macro",
                    _ => "type-alias",
                };
                let path = child_path(&name);
                self.entity(k, id, path.clone(), &name, src, ctx);
                self.generics(k, &path, src, ctx);
                self.refs(k, src, ctx);
            }
            "macro_invocation" => self.macro_call(k, src, ctx),
            "extern_crate_declaration" => {
                let alias = k
                    .child_by_field_name("alias")
                    .map_or_else(|| name.clone(), |a| text(a, src).to_owned());
                let path = child_path(&format!("<extern crate {alias}>"));
                self.entity(k, "extern-crate", path, &alias, src, ctx);
                self.reference(k, "use", &name, ctx);
            }
            "mod_item" => {
                let path = child_path(&name);
                self.entity(k, "mod", path.clone(), &name, src, ctx);
                let module_ctx = Ctx {
                    module: path.clone(),
                    scope: path,
                    parent: None,
                    function: None,
                    ..ctx.clone()
                };
                match k.child_by_field_name("body") {
                    Some(body) => {
                        let dir = walk.dir.join(&name);
                        let mut inner = Walk {
                            files: &mut *walk.files,
                            dir,
                        };
                        self.items(body, src, &module_ctx, &mut inner);
                    }
                    None => {
                        // `#[path = "…"]` on the preceding attribute, else `n.rs` / `n/mod.rs`.
                        let attr = attribute_nodes(k).into_iter().find_map(|a| {
                            let t = text(a, src);
                            t.contains("path")
                                .then(|| t.split('"').nth(1).map(str::to_owned))
                                .flatten()
                        });
                        let dir = &walk.dir;
                        let candidates = match attr {
                            Some(p) => vec![dir.join(p)],
                            None => {
                                vec![
                                    dir.join(format!("{name}.rs")),
                                    dir.join(&name).join("mod.rs"),
                                ]
                            }
                        };
                        match candidates.into_iter().find(|c| c.is_file()) {
                            Some(f) => walk
                                .files
                                .push((f.to_string_lossy().into_owned(), module_ctx.module)),
                            None => self.out.unsupported(
                                Some(ctx.file.clone()),
                                None,
                                format!("{}: module `{name}` has no file", ctx.file),
                            ),
                        }
                    }
                }
            }
            // `make!();` in item position parses as a statement.
            "expression_statement" => {
                let mut c = k.walk();
                let call = k
                    .named_children(&mut c)
                    .find(|x| x.kind() == "macro_invocation");
                if let Some(m) = call {
                    self.macro_call(m, src, ctx);
                }
            }
            "use_declaration" => self.use_declaration(k, src, ctx),
            _ => self.declaration(k, src, ctx),
        }
    }

    fn implementation(&mut self, k: Node, src: &[u8], ctx: &Ctx, walk: &mut Walk) {
        let ty_node = k.child_by_field_name("type").map(|t| {
            if t.kind() == "generic_type" {
                t.child_by_field_name("type").unwrap_or(t)
            } else {
                t
            }
        });
        let ty = ty_node
            .map(|t| text(t, src).rsplit("::").next().unwrap_or("").to_owned())
            .unwrap_or_default();
        let trait_node = k.child_by_field_name("trait");
        let trait_name = trait_node.map(|t| text(t, src).to_owned());
        let impl_path = match &trait_name {
            Some(tr) => format!("{}::<impl {tr} for {ty}>", ctx.scope),
            None => format!("{}::<impl {ty}>", ctx.scope),
        };
        let negative = {
            let mut c = k.walk();
            let n = k.children(&mut c).any(|x| x.kind() == "!");
            n
        };
        let id = match (&trait_name, negative) {
            (None, _) => "impl",
            (Some(_), true) => "negative-impl",
            (Some(_), false) => "trait-impl",
        };
        let at = self.entity(k, id, impl_path.clone(), &ty, src, ctx);
        // Qualified when syntax can tell; as written otherwise, never guessed.
        let named = |w: &Self, n: Option<Node>| {
            let n = n.map(|t| {
                if t.kind() == "generic_type" {
                    t.child_by_field_name("type").unwrap_or(t)
                } else {
                    t
                }
            })?;
            let written = text(n, src);
            Some(
                w.resolve(written, &ctx.module, &ctx.uses, &ctx.locals)
                    .unwrap_or_else(|| written.to_owned()),
            )
        };
        self.out.entities[at].for_type = named(self, ty_node);
        self.out.entities[at].implements = named(self, trait_node);
        self.generics(k, &impl_path, src, ctx);
        if let Some(body) = k.child_by_field_name("body") {
            let of = Members {
                prefix: format!("{}::{ty}", ctx.scope),
                parent: impl_path,
                function: match id {
                    "impl" => |m| {
                        if has_receiver(m) {
                            "method"
                        } else {
                            "assoc-fn"
                        }
                    },
                    _ => |_| "impl-method",
                },
                foreign: false,
                inherit_public: false,
                public: false,
            };
            self.members(body, &of, src, ctx, walk);
        }
        if let Some(t) = trait_node {
            self.reference(t, "type", text(t, src), ctx);
        }
    }

    fn use_declaration(&mut self, k: Node, src: &[u8], ctx: &Ctx) {
        let Some(arg) = k.child_by_field_name("argument") else {
            return;
        };
        let child_path = |n: &str| format!("{}::{n}", ctx.scope);
        let mut one = Uses::new();
        collect_use(arg, "", src, &mut one);
        let public = visibility(k, src) == Some("pub");
        let bare = Ctx {
            function: None,
            ..ctx.clone()
        };
        for (alias, full) in &one {
            self.reference(arg, "use", full, &bare);
            if public {
                // A re-export is an item of this module naming another one.
                let target = self.resolve(full, &ctx.module, &Uses::new(), &ctx.locals);
                let at = self.entity(k, "reexport", child_path(alias), alias, src, ctx);
                let e = &mut self.out.entities[at];
                e.fingerprint = fnv(&[full.as_bytes()]);
                e.target = target;
                e.signature = None;
            }
        }
        // Globs aren't resolved: a reference that says so, and an item when it re-exports.
        let mut globs = Vec::new();
        collect_globs(arg, "", src, &mut globs);
        for g in globs {
            self.out.references.push(Reference {
                file: ctx.file.clone(),
                line: arg.start_position().row as u32 + 1,
                from: None,
                kind: "use".to_owned(),
                text: format!("{g}::*"),
                resolved: None,
            });
            if public {
                let target = self.resolve(&g, &ctx.module, &Uses::new(), &ctx.locals);
                let at = self.entity(
                    k,
                    "glob-reexport",
                    child_path(&format!("{g}::*")),
                    "*",
                    src,
                    ctx,
                );
                let e = &mut self.out.entities[at];
                e.fingerprint = fnv(&[g.as_bytes(), b"*"]);
                e.target = target;
            }
        }
    }

    /// Walk the items of a module scope (`source_file` or a `declaration_list`).
    fn items(&mut self, scope: Node, src: &[u8], ctx: &Ctx, walk: &mut Walk) {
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
        for k in kids {
            self.item(k, src, &ctx, walk);
        }
    }
}

/// What a declaration of the grammar becomes. A walk that meets a kind not listed reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// An entity with a template, in [`Walker::item`].
    Item,
    /// A reference, or a `use` the module's names resolve through.
    Reference,
    /// An attribute, kept on the item it precedes (`attrs`).
    Attribute,
    /// Nothing to map: no name, no effect on what code means.
    Trivia,
}

/// Every declaration kind of tree-sitter-rust. `every_declaration_is_classified` holds this to
/// the grammar, so a new kind can't be dropped by a new parser version.
pub const DECLARATIONS: &[(&str, Outcome)] = &[
    ("associated_type", Outcome::Item),
    ("const_item", Outcome::Item),
    ("enum_item", Outcome::Item),
    ("extern_crate_declaration", Outcome::Item),
    ("foreign_mod_item", Outcome::Item),
    ("function_item", Outcome::Item),
    ("function_signature_item", Outcome::Item),
    ("impl_item", Outcome::Item),
    ("macro_definition", Outcome::Item),
    ("macro_invocation", Outcome::Item),
    ("mod_item", Outcome::Item),
    ("static_item", Outcome::Item),
    ("struct_item", Outcome::Item),
    ("trait_item", Outcome::Item),
    ("type_item", Outcome::Item),
    ("union_item", Outcome::Item),
    ("use_declaration", Outcome::Reference),
    ("attribute_item", Outcome::Attribute),
    ("inner_attribute_item", Outcome::Attribute),
    ("let_declaration", Outcome::Trivia),
    ("empty_statement", Outcome::Trivia),
    ("expression_statement", Outcome::Item),
    ("line_comment", Outcome::Trivia),
    ("block_comment", Outcome::Trivia),
    ("shebang", Outcome::Trivia),
];

fn classify(kind: &str) -> Option<Outcome> {
    DECLARATIONS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, o)| *o)
}

/// Where a module's files are, and the module files it declares.
struct Walk<'f> {
    files: &'f mut Vec<(String, String)>,
    dir: std::path::PathBuf,
}

/// What a trait, impl or extern block's items are, and how they're named.
struct Members {
    /// What their paths start with.
    prefix: String,
    /// What they name as `parent`.
    parent: String,
    /// The template of a function among them.
    function: fn(Node) -> &'static str,
    foreign: bool,
    /// Trait items have no visibility of their own: they're the trait's.
    inherit_public: bool,
    public: bool,
}

/// A function's template, outside a trait, impl or extern block.
fn free_function(k: Node, src: &[u8]) -> &'static str {
    let names: Vec<&str> = attribute_nodes(k)
        .into_iter()
        .filter_map(|a| {
            let mut c = a.walk();
            let inner = a.named_children(&mut c).find(|x| x.kind() == "attribute");
            inner.map(|i| text(i, src))
        })
        .collect();
    let head = |a: &str| a.split('(').next().unwrap_or("").trim().to_owned();
    let last = |a: &str| head(a).rsplit("::").next().unwrap_or("").to_owned();
    if names.iter().any(|a| {
        matches!(
            head(a).as_str(),
            "proc_macro" | "proc_macro_derive" | "proc_macro_attribute"
        )
    }) {
        "proc-macro"
    } else if names.iter().any(|a| last(a) == "test") {
        "test"
    } else {
        "fn"
    }
}

fn has_receiver(k: Node) -> bool {
    k.child_by_field_name("parameters").is_some_and(|p| {
        let mut c = p.walk();
        let has = p
            .named_children(&mut c)
            .any(|x| x.kind() == "self_parameter");
        has
    })
}

fn field_text(n: Node, field: &str, src: &[u8]) -> String {
    n.child_by_field_name(field)
        .map(|f| text(f, src).to_owned())
        .unwrap_or_default()
}

/// Text with its whitespace collapsed.
fn words(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Bytes of a header kept in a signature: enough to read one, and a generated item can't make
/// the fact as long as itself.
const MAX_SIGNATURE: usize = 512;

/// `n` up to its body or value, whitespace collapsed.
fn header(n: Node, src: &[u8]) -> String {
    let end = n
        .child_by_field_name("body")
        .or_else(|| n.child_by_field_name("value"))
        .map_or(n.end_byte(), |b| b.start_byte());
    let mut t = words(&String::from_utf8_lossy(&src[n.start_byte()..end]));
    if t.len() > MAX_SIGNATURE {
        let cut = (0..=MAX_SIGNATURE)
            .rev()
            .find(|i| t.is_char_boundary(*i))
            .unwrap_or(0);
        t.truncate(cut);
        t.push('…');
    }
    t
}

/// `n`'s own visibility, as written.
fn visibility<'a>(n: Node, src: &'a [u8]) -> Option<&'a str> {
    let mut c = n.walk();
    let v = n
        .children(&mut c)
        .find(|k| k.kind() == "visibility_modifier");
    v.map(|k| text(k, src))
}

/// The attribute items written on `n`, nearest first.
fn attribute_nodes(n: Node) -> Vec<Node> {
    let mut out = Vec::new();
    let mut at = n.prev_named_sibling();
    while let Some(p) = at {
        match p.kind() {
            "attribute_item" => out.push(p),
            "line_comment" | "block_comment" => {}
            _ => break,
        }
        at = p.prev_named_sibling();
    }
    out
}

/// Attributes that change what an item means, in source order. Lints, docs and hints don't, and
/// `#[test]` is its template.
fn attributes(n: Node, src: &[u8]) -> Vec<String> {
    let mut out: Vec<String> = attribute_nodes(n)
        .into_iter()
        .filter_map(|a| {
            let mut c = a.walk();
            let inner = a.named_children(&mut c).find(|x| x.kind() == "attribute");
            inner.map(|i| words(text(i, src)))
        })
        .filter(|a| {
            let head = a.split(['(', ' ', '=']).next().unwrap_or("");
            !matches!(
                head,
                "doc"
                    | "allow"
                    | "warn"
                    | "deny"
                    | "forbid"
                    | "expect"
                    | "inline"
                    | "cold"
                    | "must_use"
                    | "test"
                    | "track_caller"
            ) && !head.starts_with("rustfmt::")
                && !head.starts_with("clippy::")
        })
        .collect();
    out.reverse();
    out
}

/// The module paths a `use` argument globs (`a::b` for `use a::b::*`).
fn collect_globs(n: Node, prefix: &str, src: &[u8], out: &mut Vec<String>) {
    let join = |a: &str, b: &str| {
        if a.is_empty() {
            b.to_owned()
        } else {
            format!("{a}::{b}")
        }
    };
    match n.kind() {
        "use_wildcard" => {
            let path = n.named_child(0).map_or("", |p| text(p, src));
            out.push(join(prefix, path));
        }
        "scoped_use_list" => {
            let p = n
                .child_by_field_name("path")
                .map(|p| join(prefix, text(p, src)))
                .unwrap_or_else(|| prefix.to_owned());
            if let Some(list) = n.child_by_field_name("list") {
                collect_globs(list, &p, src, out);
            }
        }
        "use_list" => {
            let mut c = n.walk();
            for k in n.named_children(&mut c) {
                collect_globs(k, prefix, src, out);
            }
        }
        _ => {}
    }
}

/// The context inside function `f` (`path`): the module's, plus `use` declarations written in
/// its body (nested items keep their own).
fn body_ctx(ctx: &Ctx, path: String, f: Node, src: &[u8]) -> Ctx {
    let mut inner = Ctx {
        scope: path.clone(),
        parent: Some(path.clone()),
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
            | "function_signature_item"
            | "struct_item"
            | "enum_item"
            | "union_item"
            | "trait_item"
            | "impl_item"
            | "mod_item"
            | "foreign_mod_item"
            | "const_item"
            | "static_item"
            | "type_item"
            | "associated_type"
            | "macro_definition"
            | "extern_crate_declaration"
    )
}

#[derive(Clone)]
struct Ctx {
    file: String,
    /// The module whose names resolve here.
    module: String,
    /// The path new items are written under: the module, or a function for items in its body.
    scope: String,
    /// What new items name as `parent`: `None` directly in a module.
    parent: Option<String>,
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
            scope: module.clone(),
            module,
            parent: None,
            function: None,
            uses: Uses::new(),
            locals: BTreeSet::new(),
        };
        let mut w = Walker {
            krate: &t.krate,
            externs: &t.externs,
            out,
            closures: BTreeMap::new(),
            reported: BTreeSet::new(),
        };
        if abs == root.join(&t.root_file).to_string_lossy() {
            let (krate, r) = (t.krate.clone(), tree.root_node());
            w.entity(r, "crate", krate.clone(), &krate, &src, &ctx);
        }
        let mut next = Vec::new();
        let mut walk = Walk {
            files: &mut next,
            dir,
        };
        w.items(tree.root_node(), &src, &ctx, &mut walk);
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
            .filter(|e| e.kind() == "reexport")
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
            cut.entities[1].fingerprint.clone()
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

//! Rust's primitives, qualified (`QUALIFICATION.md`, "Primitives"): adversarial fixtures whose
//! expected templates are written here, not read back from the pack, and an independent walk of
//! the parser's output that every declaration must be accounted for against.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tree_sitter::{Node, Parser};

use crate::cut::{cut_target, Cut, Entity, Outcome, Target, DECLARATIONS};
use crate::templates;

const ALL: &str = r#"
#![allow(dead_code)]
extern crate alloc as heap;
pub mod outer {
    pub mod inner { pub fn deep() {} }
}
use std::fmt::Display;
use std::collections::*;
pub use outer::inner::deep as shallow;
pub use outer::*;
pub const LIMIT: usize = 1;
pub static COUNT: u32 = 0;
pub type Alias<T> = Vec<T>;
pub struct Plain<'a, T: Display, const N: usize> { pub name: &'a str, hidden: [T; N] }
pub struct Tuple(pub u8, u16);
pub struct Unit;
pub enum Shape { Dot, Pair(u8, u8), Named { x: u8 } }
pub union Bits { a: u32, b: f32 }
pub trait Speak<T>: Display {
    const LOUD: bool;
    type Out;
    fn say(&self) -> Self::Out;
    fn hum(&self) {}
}
impl Unit {
    pub const ONE: u8 = 1;
    pub fn new() -> Unit { Unit }
    pub fn go(&mut self) {}
}
impl Speak<u8> for Unit {
    const LOUD: bool = true;
    type Out = u8;
    fn say(&self) -> u8 { 1 }
}
impl !Send for Bits {}
extern "C" {
    pub fn ffi(x: i32) -> i32;
    pub static ERRNO: i32;
    type Opaque;
}
macro_rules! make { () => {} }
make!();
#[proc_macro]
pub fn generate(i: TokenStream) -> TokenStream { i }
#[test]
fn works() {}
pub async unsafe fn modified() {}
pub fn outer_fn() {
    fn nested() { outer::inner::deep(); }
    struct Local;
    let f = move |x: u8| x + 1;
    f(1);
}
#[cfg(windows)]
pub fn only_windows() {}
#[derive(Clone)]
pub struct Derived;
pub(crate) fn narrow() {}
"#;

fn fixture(name: &str, source: &str) -> (PathBuf, Cut) {
    let dir = std::env::temp_dir().join(format!("pw-pack-prim-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), source).unwrap();
    let t = Target {
        krate: "app".into(),
        root_file: "src/lib.rs".into(),
        externs: BTreeSet::new(),
    };
    let mut cut = Cut::default();
    cut_target(&dir, &t, &mut cut);
    (dir, cut)
}

fn at<'a>(cut: &'a Cut, path: &str) -> &'a Entity {
    cut.entities
        .iter()
        .find(|e| e.path == path)
        .unwrap_or_else(|| panic!("no entity `{path}`"))
}

#[test]
fn every_construct_maps_to_its_template() {
    let (_, cut) = fixture("all", ALL);
    for (path, template) in [
        ("app", "crate"),
        ("app::outer", "mod"),
        ("app::outer::inner::deep", "fn"),
        ("app::<extern crate heap>", "extern-crate"),
        ("app::shallow", "reexport"),
        ("app::outer::*", "glob-reexport"),
        ("app::LIMIT", "const"),
        ("app::COUNT", "static"),
        ("app::Alias", "type-alias"),
        ("app::Alias::<T>", "type-param"),
        ("app::Plain", "struct"),
        ("app::Plain::<'a>", "lifetime-param"),
        ("app::Plain::<T>", "type-param"),
        ("app::Plain::<N>", "const-param"),
        ("app::Plain.name", "field"),
        ("app::Plain.hidden", "field"),
        ("app::Tuple.0", "field"),
        ("app::Tuple.1", "field"),
        ("app::Shape", "enum"),
        ("app::Shape::Dot", "variant"),
        ("app::Shape::Pair", "variant"),
        ("app::Shape::Pair.1", "field"),
        ("app::Shape::Named.x", "field"),
        ("app::Bits", "union"),
        ("app::Bits.a", "field"),
        ("app::Speak", "trait"),
        ("app::Speak::<T>", "type-param"),
        ("app::Speak::LOUD", "assoc-const"),
        ("app::Speak::Out", "assoc-type"),
        ("app::Speak::say", "required-method"),
        ("app::Speak::hum", "provided-method"),
        ("app::<impl Unit>", "impl"),
        ("app::Unit::ONE", "assoc-const"),
        ("app::Unit::new", "assoc-fn"),
        ("app::Unit::go", "method"),
        ("app::<impl Speak<u8> for Unit>", "trait-impl"),
        ("app::Unit::say", "impl-method"),
        ("app::Unit::Out", "assoc-type"),
        ("app::<impl Send for Bits>", "negative-impl"),
        ("app::<extern \"C\">", "foreign-mod"),
        ("app::ffi", "foreign-fn"),
        ("app::ERRNO", "foreign-static"),
        ("app::Opaque", "foreign-type"),
        ("app::make", "macro"),
        ("app::<make!>", "macro-call"),
        ("app::generate", "proc-macro"),
        ("app::works", "test"),
        ("app::outer_fn::nested", "fn"),
        ("app::outer_fn::Local", "struct"),
        ("app::outer_fn::{closure#0}", "closure"),
    ] {
        assert_eq!(at(&cut, path).kind(), template, "{path}");
    }
    assert!(
        cut.limits.is_empty(),
        "nothing here is unsupported: {:?}",
        cut.limits
    );
}

#[test]
fn every_template_is_declared_and_the_fixture_reaches_it() {
    let (_, cut) = fixture("declared", ALL);
    let seen: BTreeSet<&str> = cut.entities.iter().map(|e| e.template.as_str()).collect();
    let declared = templates::ids();
    let missing: Vec<&String> = declared
        .iter()
        .filter(|t| !seen.contains(t.as_str()))
        .collect();
    assert!(missing.is_empty(), "no fixture reaches {missing:?}");
}

#[test]
fn shapes_carry_what_only_they_have() {
    let (_, cut) = fixture("shapes", ALL);
    let imp = at(&cut, "app::<impl Speak<u8> for Unit>");
    assert_eq!(imp.base, "code.impl");
    assert_eq!(imp.for_type.as_deref(), Some("app::Unit"));
    assert_eq!(imp.implements.as_deref(), Some("app::Speak"));
    assert_eq!(
        at(&cut, "app::Unit::go").receiver.as_deref(),
        Some("&mut self")
    );
    assert_eq!(at(&cut, "app::Unit::new").receiver, None);
    assert_eq!(at(&cut, "app::modified").qualifiers, ["async", "unsafe"]);
    let closure = at(&cut, "app::outer_fn::{closure#0}");
    assert_eq!(closure.qualifiers, ["move"]);
    assert_eq!(closure.parent.as_deref(), Some("app::outer_fn"));
    assert_eq!(closure.base, "code.callable");
    let reexport = at(&cut, "app::shallow");
    assert_eq!(reexport.base, "code.reexport");
    assert_eq!(reexport.target.as_deref(), Some("app::outer::inner::deep"));
    assert_eq!(at(&cut, "app::only_windows").attrs, ["cfg(windows)"]);
    assert_eq!(at(&cut, "app::Derived").attrs, ["derive(Clone)"]);
    assert_eq!(
        at(&cut, "app::narrow").visibility.as_deref(),
        Some("pub(crate)")
    );
    assert!(!at(&cut, "app::narrow").public);
    // Generics and bounds are in the header, and a member names what it's written in.
    let plain = at(&cut, "app::Plain").signature.clone().unwrap();
    assert!(
        plain.contains("<'a, T: Display, const N: usize>"),
        "{plain}"
    );
    assert_eq!(
        at(&cut, "app::Speak::say").parent.as_deref(),
        Some("app::Speak")
    );
    assert_eq!(
        at(&cut, "app::Plain.name").parent.as_deref(),
        Some("app::Plain")
    );
    // A trait item is as public as its trait; a variant as its enum.
    assert!(at(&cut, "app::Speak::say").public);
    assert!(at(&cut, "app::Shape::Dot").public);
    assert!(!at(&cut, "app::Plain.hidden").public);
    assert_eq!(
        at(&cut, "app::Plain.name").signature.as_deref(),
        Some("pub name: &'a str")
    );
}

#[test]
fn a_nested_item_is_walked_and_its_calls_are_its_own() {
    let (_, cut) = fixture("nested", ALL);
    let r = cut
        .references
        .iter()
        .find(|r| r.text == "outer::inner::deep" && r.kind == "call")
        .unwrap();
    assert_eq!(r.from.as_deref(), Some("app::outer_fn::nested"));
}

#[test]
fn a_glob_is_a_reference_that_says_it_is_unresolved() {
    let (_, cut) = fixture("glob", ALL);
    let r = cut
        .references
        .iter()
        .find(|r| r.kind == "use" && r.text == "std::collections::*")
        .unwrap();
    assert_eq!(r.resolved, None);
}

#[test]
fn what_a_macro_generates_is_unknown_and_its_call_is_mapped() {
    let (_, cut) = fixture(
        "expansion",
        "thread_local! { static A: u8 = 0; }\nfns!(hidden);\n",
    );
    assert_eq!(at(&cut, "app::<thread_local!>").kind(), "macro-call");
    assert!(at(&cut, "app::<fns!>")
        .tags
        .iter()
        .any(|t| t == "rust.unknown-expansion"));
    assert!(!cut.entities.iter().any(|e| e.name == "hidden"));
    assert!(!cut.entities.iter().any(|e| e.name == "A"));
    let caps = crate::rpc::capabilities();
    let says = caps["capabilities"]["cut"]["unresolved"].to_string();
    assert!(says.contains("items generated by macros"), "{says}");
    assert!(says.contains("inside a macro's arguments"), "{says}");
}

#[test]
fn what_is_not_modelled_is_a_limit_never_dropped() {
    let (_, cut) = fixture(
        "limits",
        "#![cfg(feature = \"x\")]\ninclude!(\"other.rs\");\nmod missing;\n",
    );
    let says: Vec<&str> = cut.limits.iter().map(|l| l.text.as_str()).collect();
    for want in [
        "`#![cfg(feature = \"x\")]`",
        "`include!`",
        "module `missing` has no file",
    ] {
        assert!(says.iter().any(|s| s.contains(want)), "{want} in {says:?}");
    }
}

#[test]
fn a_declaration_the_table_does_not_know_is_reported() {
    let (_, cut) = fixture("unknown", "fn ok() {}\nfn ( {\n");
    let says: Vec<&str> = cut.limits.iter().map(|l| l.text.as_str()).collect();
    assert!(says.iter().any(|s| s.contains("syntax errors")), "{says:?}");
    assert!(
        says.iter().any(|s| s.contains("`ERROR` is not understood")),
        "{says:?}"
    );
}

/// The grammar's declaration kinds, from its own node types: what a walk can meet.
fn grammar_declarations() -> BTreeSet<String> {
    let types: Value = serde_json::from_str(tree_sitter_rust::NODE_TYPES).unwrap();
    let mut out = BTreeSet::new();
    for t in types.as_array().unwrap() {
        match t["type"].as_str().unwrap() {
            "_declaration_statement" => out.extend(
                t["subtypes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| s["type"].as_str().unwrap().to_owned()),
            ),
            "source_file" | "declaration_list" => out.extend(
                t["children"]["types"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|s| s["named"] == true)
                    .map(|s| s["type"].as_str().unwrap().to_owned()),
            ),
            _ => {}
        }
    }
    out.retain(|k| !k.starts_with('_'));
    out
}

#[test]
fn every_declaration_is_classified() {
    let known: BTreeSet<&str> = DECLARATIONS.iter().map(|(k, _)| *k).collect();
    let grammar = grammar_declarations();
    assert!(grammar.contains("function_item"), "{grammar:?}");
    let missing: Vec<&String> = grammar
        .iter()
        .filter(|k| !known.contains(k.as_str()))
        .collect();
    assert!(missing.is_empty(), "not in DECLARATIONS: {missing:?}");
}

/// Declaration nodes in a parsed file, walked apart from the mapper: every item a person wrote
/// outside a macro's arguments, and every closure.
fn inventory(n: Node, in_item_position: bool, out: &mut Vec<(usize, String)>) {
    let kind = n.kind();
    let mapped = DECLARATIONS
        .iter()
        .any(|(k, o)| *k == kind && *o == Outcome::Item);
    let statement = kind == "expression_statement";
    if kind == "closure_expression"
        || (mapped && !statement && (kind != "macro_invocation" || in_item_position))
    {
        out.push((n.start_byte(), kind.to_owned()));
    }
    let item_position =
        matches!(kind, "source_file" | "declaration_list") || (statement && in_item_position);
    let mut c = n.walk();
    for k in n.named_children(&mut c) {
        inventory(k, item_position, out);
    }
}

fn repo_units() -> (PathBuf, Vec<crate::cargo::Unit>) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let (units, problems) = crate::cargo::units(&root, &["Cargo.toml".to_owned()]);
    assert!(problems.is_empty(), "{problems:?}");
    (root, units)
}

/// Total classification over an inventory the mapper didn't produce (ADR 0020), on real code.
#[test]
fn every_declaration_of_patchwork_has_an_entity() {
    let (root, units) = repo_units();
    let mut cut = Cut::default();
    for t in crate::cargo::cut_targets(&units) {
        crate::cut::cut_target(&root, &t, &mut cut);
    }
    assert!(cut.files.len() > 100, "{} files", cut.files.len());
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .unwrap();
    let starts: BTreeSet<(&str, usize)> = cut
        .entities
        .iter()
        .map(|e| (e.file.as_str(), e.span.start_byte))
        .collect();
    let (mut seen, mut missing) = (0, Vec::new());
    for f in &cut.files {
        let src = std::fs::read(root.join(f)).unwrap();
        let tree = parser.parse(&src, None).unwrap();
        let mut items = Vec::new();
        inventory(tree.root_node(), false, &mut items);
        seen += items.len();
        missing.extend(
            items
                .into_iter()
                .filter(|(at, _)| !starts.contains(&(f.as_str(), *at)))
                .map(|(at, kind)| format!("{f}@{at} {kind}")),
        );
    }
    assert!(seen > 1000, "{seen} declarations");
    assert!(
        missing.is_empty(),
        "{} unmapped: {:?}",
        missing.len(),
        &missing[..missing.len().min(20)]
    );
    let unknown: Vec<&String> = cut
        .unsupported
        .iter()
        .filter(|u| u.contains("is not understood"))
        .collect();
    assert!(unknown.is_empty(), "{unknown:?}");
}

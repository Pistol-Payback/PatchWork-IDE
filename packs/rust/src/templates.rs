//! Rust's primitives (ADR 0024): the plugin's own `blocks.json`, compiled in, so what the pack emits
//! and what the registry resolves are one declaration. The pack answers with a template's id,
//! base and tags; a fact stores the first two.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

const PACK: &str = include_str!("../blocks.json");

#[derive(Debug, Clone, Deserialize)]
pub struct Template {
    /// Local id (`struct`); the registered id is `rust.struct`.
    pub id: String,
    pub base: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Deserialize)]
struct Pack {
    namespace: String,
    templates: Vec<Template>,
}

fn table() -> &'static (String, BTreeMap<String, Template>) {
    static TABLE: OnceLock<(String, BTreeMap<String, Template>)> = OnceLock::new();
    TABLE.get_or_init(|| {
        let p: Pack = serde_json::from_str(PACK).expect("blocks.json parses");
        let by_id = p.templates.into_iter().map(|t| (t.id.clone(), t)).collect();
        (p.namespace, by_id)
    })
}

/// The template `id` names. A template the walker emits is declared: `every_template_is_declared`.
pub fn template(id: &str) -> &'static Template {
    table()
        .1
        .get(id)
        .unwrap_or_else(|| panic!("template `{id}` isn't in blocks.json"))
}

/// Every template's qualified id.
pub fn ids() -> Vec<String> {
    let (ns, by_id) = table();
    by_id.keys().map(|id| format!("{ns}.{id}")).collect()
}

/// `struct` as a registered id.
pub fn qualified(id: &str) -> String {
    format!("{}.{id}", table().0)
}

/// A qualified id as a local one.
pub fn local(qualified: &str) -> &str {
    let ns = &table().0;
    qualified
        .strip_prefix(ns.as_str())
        .and_then(|r| r.strip_prefix('.'))
        .unwrap_or(qualified)
}

//! The panel API (design `ide-canvas-and-acf-plugin.md` §3, phase C3): the right rail's tree and
//! details surfaces are the IDE's; the renderer active in the canvas fills them with rows and
//! sections, and the IDE renders those with `pw-ui` (Rust generates the HTML, ADR 0004). Nothing
//! here names a concept: a tree is rows of ids with labels and depth, details are fields, slots
//! and groups of linked entries. What the IDE adds itself (code calls, run findings, changes,
//! actions) stays the IDE's and is merged around these sections.
//!
//! Bounded (AGENTS rule 6): at most [`MAX_ROWS`] rows per tree or group; the renderer says when it
//! cut (`truncated`, a group's `total`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Most rows a tree panel or a details group carries.
pub const MAX_ROWS: usize = 2000;

/// What the IDE asks a renderer for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "panel", rename_all = "camelCase")]
pub enum PanelRequest {
    /// The tree: rows under the expanded occurrence keys, or search results.
    Tree {
        #[serde(default)]
        expanded: Vec<String>,
        /// Search text (empty: the tree).
        #[serde(default)]
        search: String,
        /// Full mode: every row (Simple conceals supporting blocks).
        #[serde(default)]
        full: bool,
    },
    /// The occurrence keys to expand so `id` shows in the tree.
    Reveal { id: String },
    /// The occurrence keys expanded when a file opens (its roots).
    Roots,
    /// Block Details' sections for `id`, with each group's filter text.
    Details {
        id: String,
        #[serde(default)]
        filters: BTreeMap<String, String>,
    },
}

/// What a renderer answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "panel", rename_all = "camelCase")]
pub enum Panel {
    Tree(TreePanel),
    /// Occurrence keys (for `Reveal` and `Roots`).
    Keys {
        keys: Vec<String>,
    },
    Details(Box<DetailsPanel>),
}

/// One tree row: an occurrence of an id at a depth.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeRow {
    /// Occurrence key: unique per path, stable across rebuilds (what expanding toggles).
    pub key: String,
    pub depth: usize,
    pub id: String,
    pub label: String,
    /// The kind of thing it is, short (a type title) and exact (a type id).
    pub kind: String,
    pub kind_id: String,
    /// How it was reached (a link label), for the row's hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    #[serde(default)]
    pub expandable: bool,
    #[serde(default)]
    pub expanded: bool,
    /// Already on this row's ancestor path: not expanded again.
    #[serde(default)]
    pub cycle: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TreePanel {
    /// The heading (a file name, or "Search results").
    pub title: String,
    /// How many things the heading counts (blocks in the file, hits).
    pub count: usize,
    pub rows: Vec<TreeRow>,
    /// Rows were cut at [`MAX_ROWS`] or the depth bound.
    #[serde(default)]
    pub truncated: bool,
    /// Search results (a flat list) rather than the tree.
    #[serde(default)]
    pub results: bool,
}

/// A linked thing as a details row shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub label: String,
    pub kind: String,
    /// It is named but not there.
    #[serde(default)]
    pub missing: bool,
    /// Its other single-target ends (`(link, name)`, e.g. a crossing's two sides) besides the
    /// block the details are for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ends: Vec<(String, String)>,
    /// Its values, for an inline row opened in place.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<(String, Value)>,
}

/// A field: its display name, a hint (its description), and its value (`None`: unset).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    #[serde(default)]
    pub hint: String,
    pub value: Option<Value>,
}

/// A single-target slot that is set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    pub name: String,
    #[serde(default)]
    pub hint: String,
    pub target: Entry,
}

/// One row of a group: the entry, how it links here (a tag), and the key the IDE's own views
/// for it (bodies, titles, actions) are stored under (`view`: a direction, else the id).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroupRow {
    pub entry: Entry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    pub view: String,
}

/// A collapsible group of linked entries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkGroup {
    pub key: String,
    pub title: String,
    /// Open unless the user flipped it.
    pub open: bool,
    /// Rows expand in place (their values, or the IDE's body for them).
    #[serde(default)]
    pub inline: bool,
    /// Every row before the filter.
    pub total: usize,
    /// The rows under the group's filter (bounded by [`MAX_ROWS`]).
    pub rows: Vec<GroupRow>,
}

/// Block Details' own sections for one id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailsPanel {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub kind_id: String,
    pub fields: Vec<Field>,
    /// How many values the block holds (the Fields count).
    pub field_count: usize,
    pub slots: Vec<Slot>,
    pub groups: Vec<LinkGroup>,
}

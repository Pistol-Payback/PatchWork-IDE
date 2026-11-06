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
    /// What the drawer shows, narrowed by its search box (ADR 0040).
    Drawer {
        #[serde(default)]
        search: String,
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
    Drawer(DrawerPanel),
}

/// What a render plugin puts in the IDE's drawer (ADR 0040).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DrawerPanel {
    pub title: String,
    pub rows: Vec<DrawerRow>,
    /// Said under the rows, or instead of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A row of the drawer. A click sends `Command { name: "drawer-row", id }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DrawerRow {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// What the view is showing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub active: bool,
    /// A click jumps to `id` (ADR 0041) instead of sending a command.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub jump: bool,
}

/// What a chip is, which is how it reads. The renderer says; the IDE only draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChipStyle {
    /// Something people gave it, in its own colour.
    #[default]
    Label,
    /// A label that changes what checks do.
    Role,
    /// What the registry classifies it as.
    Class,
    /// A state of the thing it's on.
    State,
    /// Something can't be resolved.
    Warn,
}

/// A short label on a row.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chip {
    pub text: String,
    #[serde(default)]
    pub style: ChipStyle,
    /// Its colour, `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hint: String,
    /// What clicking it filters by (an id); none: it only says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    /// How many things it's on, in a legend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chips: Vec<Chip>,
    /// A count to see without opening it, and what it counts.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub count: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub count_hint: String,
    /// What it says at a glance (its tooltip).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hint: String,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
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
    /// The file's labels, each with how many things carry it: click one to filter by it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub legend: Vec<Chip>,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chips: Vec<Chip>,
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

/// What classifies a thing, as the identity section states it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Classified {
    pub id: String,
    /// Its label; none when nothing knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Nothing knows it: what it means is unknown, which never reads as "nothing".
    #[serde(default)]
    pub unresolved: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chips: Vec<Chip>,
}

/// One thing said about a block, readable without opening it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextRow {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chips: Vec<Chip>,
    /// What it opens, as `root:path#anchor` or `path#anchor`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opens: Vec<String>,
    /// Where to look: selectors, opened the same way when they name a file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locators: Vec<String>,
    /// Anything else it holds: `(name, value)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<(String, String)>,
    /// What it links to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Entry>,
}

/// Rows of one kind.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextSection {
    pub key: String,
    pub title: String,
    /// Read first: above everything else, as text.
    #[serde(default)]
    pub glance: bool,
    pub rows: Vec<ContextRow>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<Classified>,
    /// The labels it carries.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chips: Vec<Chip>,
    /// A count to see without opening it, and what it counts.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub count: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub count_hint: String,
    /// What's said about it, in reading order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<ContextSection>,
}

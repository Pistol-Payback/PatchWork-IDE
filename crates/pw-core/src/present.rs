//! How a block reads, from the registry alone (ADR 0024: render plugins own drawing, never
//! meaning). Everything that decides what a block is shown as lives here, so the graph, the rail,
//! `acf:get` and scripts give one answer: its label, its template's state, the tags it carries,
//! its notes by how their kind reads, and the open work on it.
//!
//! Nothing here names a type a plugin declares. A note kind says how it reads in its block type
//! pack (`show` on the type, `present` on its fields), and a kind that says nothing still reads:
//! a row, with its text, status and every other field as a labelled line.
//!
//! Bounded (rule 6): a block shows at most [`MAX_NOTES`] notes of [`Presenter::notes`], and lifting
//! open work stops after [`MAX_LIFT`] steps, which [`Presenter::cut`] reports.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;
use serde_json::Value;

use crate::document::PwDocument;
use crate::registry::{
    Classification, FieldPresent, FieldRole, NoteShow, Registry, Role, NOTES, TAG, TAGS,
};
use crate::view::BlockRef;

/// Most notes one block's view carries (`block.notes-bound` allows 256 of each kind).
pub const MAX_NOTES: usize = 512;
/// Most characters of what a note says when it stands for the note's name.
pub const MAX_NAME: usize = 80;
/// Most steps lifting open work onto what holds it takes, over the whole file.
pub const MAX_LIFT: usize = 1 << 20;

/// A tag as it reads on the blocks carrying it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagView {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Its declared colour, when it is one: `#rrggbb`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// What it means to the IDE (its lifecycle role), whatever it is called: it changes checks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
}

/// A block's template, and whether the registry knows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateView {
    pub id: String,
    /// Its label; `None` when it isn't registered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// What it means to a check. Classification, never a `core.tag`.
    pub tags: Vec<String>,
    /// Not registered: what it means is unknown, which never reads as "nothing".
    pub unresolved: bool,
}

/// A single-target link of a note (a to-do's spec).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSlot {
    pub link: String,
    pub id: String,
    pub name: String,
}

/// A note as it reads on its block.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteView {
    pub id: String,
    pub kind: String,
    pub kind_id: String,
    pub show: NoteShow,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Short states: `(field, value)`, in declaration order.
    pub chips: Vec<(String, String)>,
    /// Selectors of where to look.
    pub locators: Vec<String>,
    /// Documents it opens.
    pub docs: Vec<String>,
    /// Every other field set: `(field, value)`.
    pub lines: Vec<(String, Value)>,
    pub slots: Vec<NoteSlot>,
}

/// One answer to "how does this block read?".
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockView {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<TemplateView>,
    pub tags: Vec<TagView>,
    pub notes: Vec<NoteView>,
    /// Open work on the block itself.
    pub open: usize,
    /// Open work on it and everything placed under it.
    pub open_within: usize,
}

/// A colour a tag can declare: `#rgb` or `#rrggbb`, normalized to `#rrggbb`. Anything else isn't
/// one, so no view has to guess.
pub fn tag_color(s: &str) -> Option<String> {
    let hex = s.trim().strip_prefix('#')?;
    if !hex.is_ascii() || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 => Some(
            hex.chars()
                .flat_map(|c| [c, c])
                .fold(String::from("#"), |mut s, c| {
                    s.push(c.to_ascii_lowercase());
                    s
                }),
        ),
        6 => Some(format!("#{}", hex.to_ascii_lowercase())),
        _ => None,
    }
}

/// A block's name, else its id.
pub fn block_name(b: BlockRef<'_>) -> &str {
    b.name.filter(|n| !n.is_empty()).unwrap_or(b.id)
}

/// What a file's blocks read as: built once per file, in one pass.
pub struct Presenter<'a> {
    reg: &'a Registry,
    by_id: HashMap<&'a str, BlockRef<'a>>,
    open: HashMap<&'a str, usize>,
    within: HashMap<&'a str, usize>,
    /// Tag id → how many blocks carry it.
    uses: HashMap<&'a str, usize>,
    tags: Vec<BlockRef<'a>>,
    cut: bool,
}

impl<'a> Presenter<'a> {
    pub fn new(reg: &'a Registry, acf: &'a PwDocument) -> Presenter<'a> {
        let by_id: HashMap<&str, BlockRef<'a>> = acf.blocks().map(|b| (b.id, b)).collect();
        let mut forward: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut parents: HashMap<&str, Vec<&str>> = HashMap::new();
        let mut open: HashMap<&str, usize> = HashMap::new();
        let mut uses: HashMap<&str, usize> = HashMap::new();
        for b in acf.blocks() {
            let labels = forward.entry(b.ty).or_insert_with(|| {
                reg.links(b.ty)
                    .into_iter()
                    .filter(|l| l.role == Role::Forward)
                    .map(|l| l.label.as_str())
                    .collect()
            });
            for label in labels.iter() {
                for t in b.links.get(label).into_iter().flatten() {
                    parents.entry(t).or_default().push(b.id);
                }
            }
            for t in b.links.get(TAGS).into_iter().flatten() {
                *uses.entry(t).or_default() += 1;
            }
            let work = b.links.get(NOTES).into_iter().flatten().filter(|n| {
                by_id
                    .get(n)
                    .is_some_and(|n| reg.note_show(n.ty, n.template) == Some(NoteShow::Work))
            });
            let n = work.count();
            if n > 0 {
                open.insert(b.id, n);
            }
        }
        // Each block's work counts once on everything holding it, however many paths lead there.
        let mut within: HashMap<&str, usize> = HashMap::new();
        let mut steps = 0;
        let mut cut = false;
        for (&id, &n) in &open {
            let mut seen: HashSet<&str> = HashSet::from([id]);
            let mut stack = vec![id];
            while let Some(c) = stack.pop() {
                *within.entry(c).or_default() += n;
                for &p in parents.get(c).into_iter().flatten() {
                    steps += 1;
                    if steps > MAX_LIFT {
                        cut = true;
                        break;
                    }
                    if seen.insert(p) {
                        stack.push(p);
                    }
                }
            }
        }
        let tags = acf.blocks().filter(|b| reg.matches(b.ty, TAG)).collect();
        Presenter {
            reg,
            by_id,
            open,
            within,
            uses,
            tags,
            cut,
        }
    }

    pub fn block(&self, id: &str) -> Option<BlockRef<'a>> {
        self.by_id.get(id).copied()
    }

    /// Open work on the block itself.
    pub fn open(&self, id: &str) -> usize {
        self.open.get(id).copied().unwrap_or(0)
    }

    /// Open work on the block and everything placed under it.
    pub fn open_within(&self, id: &str) -> usize {
        self.within.get(id).copied().unwrap_or(0)
    }

    /// Lifting open work stopped at [`MAX_LIFT`]: counts on what holds it are a lower bound.
    pub fn cut(&self) -> bool {
        self.cut
    }

    /// The file's tags, each with how many blocks carry it, in file order.
    pub fn tags(&self) -> Vec<(TagView, usize)> {
        self.tags
            .iter()
            .map(|t| {
                let uses = self.uses.get(t.id).copied().unwrap_or(0);
                (self.tag(*t), uses)
            })
            .collect()
    }

    /// What a block is called on a row: its name; a note has none, so what it says (bounded);
    /// else its id.
    pub fn name(&self, b: BlockRef<'_>) -> String {
        if b.name.is_some_and(|n| !n.is_empty()) {
            return block_name(b).to_owned();
        }
        let said = self.note(b).and_then(|n| {
            n.text
                .or_else(|| n.docs.first().cloned())
                .or_else(|| n.locators.first().cloned())
        });
        match said {
            Some(t) if t.chars().count() > MAX_NAME => {
                let cut: String = t.chars().take(MAX_NAME).collect();
                format!("{}…", cut.trim_end())
            }
            Some(t) => t,
            None => b.id.to_owned(),
        }
    }

    /// A tag block as it reads.
    pub fn tag(&self, t: BlockRef<'_>) -> TagView {
        let field = |name: &str| t.fields.get(name).and_then(|v| v.as_str());
        TagView {
            id: t.id.to_owned(),
            name: block_name(t).to_owned(),
            description: field("description").unwrap_or_default().to_owned(),
            color: field("color").and_then(tag_color),
            role: self
                .reg
                .role_str(t, FieldRole::Lifecycle)
                .map(str::to_owned),
            root: field("root").map(str::to_owned),
        }
    }

    /// The tags `b` carries. One named but not there, or not a tag, is left out: `check` reports
    /// the link.
    pub fn tags_of(&self, b: BlockRef<'_>) -> Vec<TagView> {
        b.links
            .get(TAGS)
            .into_iter()
            .flatten()
            .filter_map(|t| self.block(t))
            .filter(|t| self.reg.matches(t.ty, TAG))
            .map(|t| self.tag(t))
            .collect()
    }

    /// Whether `b` carries the tag named `query`: its id, or its name.
    pub fn carries(&self, b: BlockRef<'_>, query: &str) -> bool {
        b.links
            .get(TAGS)
            .into_iter()
            .flatten()
            .any(|t| t == query || self.block(t).is_some_and(|t| t.name == Some(query)))
    }

    pub fn template(&self, b: BlockRef<'_>) -> Option<TemplateView> {
        let id = b.template?;
        let classification = self.reg.classification(Some(id));
        Some(TemplateView {
            id: id.to_owned(),
            label: self.reg.template(id).map(|t| t.decl.label.clone()),
            tags: match classification {
                Classification::Resolved(tags) => tags.to_vec(),
                _ => vec![],
            },
            unresolved: matches!(classification, Classification::Unresolved),
        })
    }

    /// `b`'s notes as they read: by how their kind reads (glance, work, pointer, row), then in the
    /// order the block lists them.
    pub fn notes(&self, b: BlockRef<'_>) -> Vec<NoteView> {
        let mut notes: Vec<NoteView> = b
            .links
            .get(NOTES)
            .into_iter()
            .flatten()
            .filter_map(|n| self.block(n))
            .filter_map(|n| self.note(n))
            .take(MAX_NOTES)
            .collect();
        notes.sort_by_key(|n| n.show as u8);
        notes
    }

    /// What a block says at a glance: its first glance note's text.
    pub fn glance(&self, b: BlockRef<'_>) -> Option<&'a str> {
        b.links
            .get(NOTES)
            .into_iter()
            .flatten()
            .filter_map(|n| self.block(n))
            .filter(|n| self.reg.note_show(n.ty, n.template) == Some(NoteShow::Glance))
            .find_map(|n| self.text(n))
    }

    fn text(&self, n: BlockRef<'a>) -> Option<&'a str> {
        let f = self
            .reg
            .fields(n.ty)
            .into_iter()
            .find(|f| f.present == Some(FieldPresent::Text))?;
        n.fields.get(&f.name)?.as_str().filter(|t| !t.is_empty())
    }

    /// One note as it reads; `None` when `n` is not a note.
    pub fn note(&self, n: BlockRef<'_>) -> Option<NoteView> {
        let show = self.reg.note_show(n.ty, n.template)?;
        let mut view = NoteView {
            id: n.id.to_owned(),
            kind: self.reg.label(n).to_owned(),
            kind_id: n.template.unwrap_or(n.ty).to_owned(),
            show,
            text: None,
            chips: vec![],
            locators: vec![],
            docs: vec![],
            lines: vec![],
            slots: vec![],
        };
        let declared = self.reg.fields(n.ty);
        for f in &declared {
            let Some(v) = n.fields.get(&f.name) else {
                continue;
            };
            let s = v.as_str().map(str::to_owned);
            match (f.present, s) {
                (Some(FieldPresent::Hidden), _) => {}
                (Some(FieldPresent::Text), Some(s)) => view.text = Some(s),
                (Some(FieldPresent::Chip), Some(s)) => view.chips.push((f.name.clone(), s)),
                (Some(FieldPresent::Doc), Some(s)) => view.docs.push(s),
                (Some(FieldPresent::Locators), _) => view.locators.extend(
                    v.as_str()
                        .map(|s| vec![s.to_owned()])
                        .or_else(|| {
                            v.as_array().map(|a| {
                                a.iter()
                                    .filter_map(|v| v.as_str())
                                    .map(str::to_owned)
                                    .collect()
                            })
                        })
                        .unwrap_or_default(),
                ),
                _ => view.lines.push((f.name.clone(), v.to_json())),
            }
        }
        // Fields no declaration names (an open kind): lines too, in the block's order.
        let names: BTreeMap<&str, ()> = declared.iter().map(|f| (f.name.as_str(), ())).collect();
        view.lines.extend(
            n.fields
                .iter()
                .filter(|(k, _)| !names.contains_key(k))
                .map(|(k, v)| (k.to_owned(), v.to_json())),
        );
        for l in self.reg.links(n.ty) {
            if l.cardinality == crate::registry::Cardinality::One {
                for t in n.links.get(&l.label).into_iter().flatten() {
                    view.slots.push(NoteSlot {
                        link: l.label.clone(),
                        id: t.to_owned(),
                        name: self.block(t).map_or(t, block_name).to_owned(),
                    });
                }
            }
        }
        Some(view)
    }

    /// Everything about one block.
    pub fn view(&self, b: BlockRef<'_>) -> BlockView {
        BlockView {
            label: self.reg.label(b).to_owned(),
            template: self.template(b),
            tags: self.tags_of(b),
            notes: self.notes(b),
            open: self.open(b.id),
            open_within: self.open_within(b.id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::BlockPack;
    use serde_json::json;

    fn registry() -> Registry {
        let pack: BlockPack = serde_json::from_value(json!({
            "namespace": "p",
            "types": [
                { "id": "thing", "title": "Thing", "links": [
                    { "label": "parts", "kind": "child", "targets": ["*"],
                      "role": "forward", "delete": "back" }] },
                { "id": "work", "title": "Work", "tags": ["core.note"], "show": "work",
                  "fields": [
                      { "name": "text", "type": "string", "present": "text" },
                      { "name": "status", "type": "string", "present": "chip" },
                      { "name": "author", "type": "string", "present": "hidden" },
                      { "name": "class", "type": "string", "present": "chip" },
                      { "name": "where", "type": "stringList", "present": "locators" },
                      { "name": "receipt", "type": "json", "present": "hidden" },
                      { "name": "next", "type": "string" }],
                  "links": [{ "label": "about", "kind": "reference", "targets": ["*"],
                      "role": "back", "delete": "back", "cardinality": "one" }] },
                { "id": "sharper-work", "title": "Sharper work", "tags": ["core.note", "p.work"], "show": "work",
                  "fields": [{ "name": "text", "type": "string", "present": "text" }] },
                { "id": "pointer", "title": "Pointer", "tags": ["core.note"], "show": "pointer",
                  "fields": [{ "name": "text", "type": "string", "present": "text" }, { "name": "doc", "type": "string", "present": "doc" }] },
                { "id": "custom", "title": "Custom", "tags": ["core.note"],
                  "fields": [{ "name": "text", "type": "string", "present": "text" }, { "name": "severity", "type": "string" }] }
            ],
            "templates": [
                { "id": "fn", "base": "p.thing", "label": "Function", "tags": ["p.callable"] }
            ]
        }))
        .unwrap();
        let (reg, diags) = Registry::build([("p".to_owned(), pack)]);
        assert!(diags.is_empty(), "{diags:?}");
        reg
    }

    fn file() -> crate::acf::ConceptFile {
        serde_json::from_value(json!({ "schemaVersion": 1, "blocks": [
            { "id": "top", "type": "p.thing", "links": { "parts": ["a", "b"] } },
            { "id": "other", "type": "p.thing", "links": { "parts": ["b"] } },
            { "id": "a", "type": "p.thing", "name": "A", "template": "p.fn",
              "links": { "parts": ["b"], "notes": ["w1", "w2", "s", "c", "d"], "tags": ["t1", "t2", "gone"] } },
            { "id": "b", "type": "p.thing", "template": "p.gone", "links": { "notes": ["w3"] } },
            { "id": "w1", "type": "p.work", "fields": {
                "text": "Do it", "class": "missing", "status": "draft", "where": ["x.rs#f"],
                "receipt": { "q": 1 }, "next": "Read it", "author": "me" },
              "links": { "about": ["top"] } },
            { "id": "w2", "type": "p.sharper-work" },
            { "id": "w3", "type": "p.work" },
            { "id": "s", "type": "core.note", "template": "core.summary", "fields": { "text": "What it is" } },
            { "id": "c", "type": "p.custom", "fields": { "text": "See", "severity": "high" } },
            { "id": "d", "type": "p.pointer", "fields": { "doc": "docs/x.md#y" } },
            { "id": "t1", "type": "core.tag", "name": "planned", "fields": {
                "lifecycle": "planned", "color": "#ABC", "description": "Not yet" } },
            { "id": "t2", "type": "core.tag", "fields": { "color": "red" } }
        ] }))
        .unwrap()
    }

    #[test]
    fn open_work_counts_once_on_everything_holding_it() {
        let reg = registry();
        let acf = file().document(&reg).unwrap();
        let p = Presenter::new(&reg, &acf);
        assert_eq!(p.open("a"), 2, "a kind that shows as work is work");
        assert_eq!(p.open("b"), 1);
        assert_eq!(p.open_within("a"), 3);
        assert_eq!(p.open_within("other"), 1);
        assert_eq!(p.open_within("top"), 3, "b is reached twice, counted once");
        assert_eq!(p.open_within("w1"), 0);
        assert!(!p.cut());
    }

    #[test]
    fn a_note_reads_by_its_declarations_and_a_new_kind_needs_none() {
        let reg = registry();
        let acf = file().document(&reg).unwrap();
        let p = Presenter::new(&reg, &acf);
        let a = acf.get("a").unwrap();
        let notes = p.notes(a);
        let order: Vec<&str> = notes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(order, ["s", "w1", "w2", "d", "c"], "by how they read");
        assert_eq!(p.glance(a), Some("What it is"));
        let w = &notes[1];
        assert_eq!(w.text.as_deref(), Some("Do it"));
        assert_eq!(w.chips.len(), 2, "status and class: {:?}", w.chips);
        assert_eq!(w.locators, ["x.rs#f"]);
        assert_eq!(w.lines, [("next".to_owned(), json!("Read it"))]);
        assert_eq!(w.slots[0].name, "top");
        assert_eq!(notes[3].docs, ["docs/x.md#y"]);
        // A kind that declares nothing still says everything it holds.
        let c = &notes[4];
        assert_eq!(c.show, NoteShow::Row);
        assert_eq!(c.text.as_deref(), Some("See"));
        assert_eq!(c.lines, [("severity".to_owned(), json!("high"))]);
    }

    #[test]
    fn tags_read_with_their_colour_and_role_and_a_template_states_what_it_is() {
        let reg = registry();
        let acf = file().document(&reg).unwrap();
        let p = Presenter::new(&reg, &acf);
        let by = |id: &str| acf.get(id).unwrap();
        let v = p.view(by("a"));
        assert_eq!(v.label, "Function");
        let t = v.template.unwrap();
        assert_eq!(t.tags, ["p.callable"]);
        assert!(!t.unresolved);
        assert_eq!(v.tags.len(), 2, "a target that isn't there is left out");
        assert_eq!(v.tags[0].color.as_deref(), Some("#aabbcc"));
        assert_eq!(v.tags[0].role.as_deref(), Some("planned"));
        assert_eq!(v.tags[1].color, None, "`red` isn't a colour it can read");
        assert!(p.carries(by("a"), "planned") && p.carries(by("a"), "t2"));
        assert!(!p.carries(by("b"), "planned"));
        // A template that's gone: the base's title, and it says it doesn't know.
        let v = p.view(by("b"));
        assert_eq!(v.label, "Thing");
        let t = v.template.unwrap();
        assert!(t.unresolved && t.label.is_none() && t.tags.is_empty());
        assert_eq!(p.tags()[0].1, 1);
    }

    #[test]
    fn tag_colours_are_what_they_look_like() {
        assert_eq!(tag_color(" #F00 ").as_deref(), Some("#ff0000"));
        assert_eq!(tag_color("#12abEF").as_deref(), Some("#12abef"));
        for bad in ["red", "#12", "#12345", "#gggggg", "", "#é1"] {
            assert_eq!(tag_color(bad), None, "{bad}");
        }
    }

    #[test]
    fn presentation_is_refused_where_it_cannot_apply() {
        let pack: BlockPack = serde_json::from_value(json!({
            "namespace": "p",
            "types": [{ "id": "thing", "title": "Thing", "show": "work", "fields": [
                { "name": "n", "type": "int", "present": "text" },
                { "name": "l", "type": "stringList", "present": "locators" }] }]
        }))
        .unwrap();
        let (_, diags) = Registry::build([("p".to_owned(), pack)]);
        let rules: Vec<&str> = diags.iter().map(|d| d.rule).collect();
        assert!(rules.contains(&"type.show-note"), "{rules:?}");
        assert_eq!(
            rules.iter().filter(|r| **r == "field.present-type").count(),
            1,
            "{rules:?}"
        );
    }
}

//! What a language pack answers `cut` with (ADR 0006), for packs written in Rust. A plugin's
//! crates share these so one program can answer for several plugins (ADR 0036 decision 5). The
//! host's own reading of the answer is `pw_index`.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Where an item is written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    pub start_line: u32,
    pub end_line: u32,
    pub start_byte: usize,
    pub end_byte: usize,
}

impl Span {
    /// The span of `text[start..end]`, given what precedes it.
    pub fn of(lines: &Lines, start: usize, end: usize) -> Span {
        Span {
            start_line: lines.line(start),
            end_line: lines.line(end.saturating_sub(1).max(start)),
            start_byte: start,
            end_byte: end,
        }
    }
}

/// Byte offsets of a file's lines.
#[derive(Debug, Clone)]
pub struct Lines(Vec<usize>);

impl Lines {
    pub fn new(text: &str) -> Lines {
        let mut starts = vec![0];
        starts.extend(
            text.bytes()
                .enumerate()
                .filter(|(_, b)| *b == b'\n')
                .map(|(i, _)| i + 1),
        );
        Lines(starts)
    }

    /// The 1-based line holding byte `at`.
    pub fn line(&self, at: usize) -> u32 {
        self.0.partition_point(|s| *s <= at) as u32
    }
}

/// One item of code.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entity {
    pub file: String,
    pub krate: String,
    pub path: String,
    pub name: String,
    pub template: String,
    pub base: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    pub span: Span,
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    pub public: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attrs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub qualifiers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// A use of an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub file: String,
    pub line: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// `call`, `type`, `path` or `use`.
    pub kind: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<String>,
}

/// What a pack couldn't do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    pub problem: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub krate: Option<String>,
    pub text: String,
}

/// The answer to `cut`, without its build units: these packs have none yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cut {
    pub entities: Vec<Entity>,
    pub references: Vec<Reference>,
    pub files: Vec<String>,
    pub unsupported: Vec<String>,
    pub limits: Vec<Limit>,
}

impl Cut {
    pub fn extend(&mut self, other: Cut) {
        self.entities.extend(other.entities);
        self.references.extend(other.references);
        self.files.extend(other.files);
        self.unsupported.extend(other.unsupported);
        self.limits.extend(other.limits);
    }

    /// Report something the pack read but couldn't map.
    pub fn unsupported(&mut self, file: &str, text: String) {
        self.limits.push(Limit {
            problem: false,
            file: Some(file.to_owned()),
            krate: None,
            text: text.clone(),
        });
        self.unsupported.push(text);
    }
}

#[derive(Debug, Deserialize)]
struct Pack {
    namespace: String,
    #[serde(default)]
    templates: Vec<Template>,
}

#[derive(Debug, Deserialize)]
struct Template {
    id: String,
    base: String,
    #[serde(default)]
    tags: Vec<String>,
}

/// A plugin's templates, read from its `blocks.json`, so what a pack emits and what the registry
/// resolves are one declaration.
#[derive(Debug)]
pub struct Templates {
    namespace: String,
    by_id: HashMap<String, Template>,
}

impl Templates {
    /// `pack` is a `blocks.json`, compiled in. A bad one is a bug in the plugin's own build.
    pub fn parse(pack: &str) -> Templates {
        let p: Pack = serde_json::from_str(pack).expect("the plugin's blocks.json");
        Templates {
            namespace: p.namespace,
            by_id: p.templates.into_iter().map(|t| (t.id.clone(), t)).collect(),
        }
    }

    /// Local ids, qualified.
    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<_> = self
            .by_id
            .keys()
            .map(|i| format!("{}.{i}", self.namespace))
            .collect();
        ids.sort();
        ids
    }

    /// An entity of template `id` (local), with its registered id, base and tags.
    pub fn entity(&self, id: &str) -> Entity {
        let t = self
            .by_id
            .get(id)
            .unwrap_or_else(|| panic!("template `{id}` isn't in {}", self.namespace));
        Entity {
            template: format!("{}.{id}", self.namespace),
            base: t.base.clone(),
            tags: t.tags.clone(),
            ..Entity::default()
        }
    }
}

/// A hash of `text` without its whitespace: equal for a reformatted item.
pub fn fingerprint(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes().filter(|b| !b.is_ascii_whitespace()) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

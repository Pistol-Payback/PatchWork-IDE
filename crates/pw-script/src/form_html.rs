//! Script HTML forms (Nif Kit `script_form_html.rs`, contract `docs/contracts/patchscript.md`
//! "Storage and forms").
//!
//! A script may carry one HTML fragment that lays out its inputs: headings, text, groups,
//! disclosure sections and tables, with form controls bound to declared inputs by
//! `data-pw-input`. The fragment is parsed as a strict HTML subset and re-serialized from the
//! parse, so only allowlisted elements and attributes reach the page: no scripts, event
//! handlers, styles, identifiers or URLs. Bound controls also become form fields, so value
//! checks (types, ranges, options) are the same as for JSON form descriptors. The fragment
//! grants no authority; headless runs never need it.
//!
//! A `<ul>` or `<ol>` bound with `data-pw-input` to an array input holds one `<li>`: the
//! layout of an entry. Controls in it name struct fields with `data-pw-field` (or mark a
//! scalar entry with `data-pw-entry`); nested lists use `<ul data-pw-field>`. The template
//! becomes the list's form field, and the sanitized output keeps only a placeholder
//! (`data-pw-list`) where the host mounts the shared list control.
//!
//! [`render`] is the host's step (no Nif Kit equivalent): it takes sanitized markup, adds the
//! desktop's command attributes and the current values, and fills the list placeholders.
use std::collections::HashSet;

use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::inputs::{
    self, FormDescriptor, FormEntry, FormField, FormOption, ScriptArgument, ScriptMetadata,
};
use crate::{error, Diagnostic};

/// Largest fragment accepted, in bytes.
pub const MAX_FORM_HTML_BYTES: usize = 64 * 1024;
/// Largest markup [`render`] reads: sanitized output may outgrow its source by escaping.
const MAX_RENDER_BYTES: usize = 8 * MAX_FORM_HTML_BYTES;
const MAX_ELEMENTS: usize = 1024;
const MAX_DEPTH: usize = 32;
const MAX_TEXT: usize = 1024;
const CODE: &str = "script.form-html";

/// Elements that never have content.
const VOID: &[&str] = &["br", "hr", "input"];
/// Layout and text elements; each allows only the global attributes plus its own below.
const LAYOUT: &[&str] = &[
    "section", "div", "p", "span", "strong", "em", "code", "small", "h3", "h4", "h5", "ul", "ol",
    "li", "br", "hr", "fieldset", "legend", "details", "summary", "label", "table", "thead",
    "tbody", "tr", "th", "td",
];
/// Author class names; each renders as `pw-sf-<name>` so fragments cannot reach app styles.
const CLASSES: &[&str] = &[
    "row", "columns", "stack", "grid", "muted", "note", "warning",
];
/// The host's own class for text, number, select and textarea controls.
const INPUT_CLASS: &str = "input";

/// The sanitized fragment and the form fields its bound controls declare.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HtmlForm {
    pub html: String,
    pub form: FormDescriptor,
}

#[derive(Debug)]
struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Node>,
    at: usize,
}
#[derive(Debug)]
enum Node {
    Element(Element),
    Text(String),
}

/// A form diagnostic at byte `offset` of the fragment, with its line and column (1-based).
fn at(source: &str, offset: usize, message: impl std::fmt::Display) -> Diagnostic {
    let before = &source[..offset.min(source.len())];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    let mut d = error(CODE, message.to_string());
    d.line = u32::try_from(line).ok();
    d.column = u32::try_from(column).ok();
    d
}

struct Parser<'a> {
    source: &'a str,
    offset: usize,
    elements: usize,
}
impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Self {
        Parser {
            source,
            offset: 0,
            elements: 0,
        }
    }
    fn rest(&self) -> &'a str {
        &self.source[self.offset..]
    }
    fn fail(&self, message: impl std::fmt::Display) -> Diagnostic {
        at(self.source, self.offset, message)
    }
    fn nodes(&mut self, parent: Option<&str>, depth: usize) -> Result<Vec<Node>, Diagnostic> {
        let mut nodes = vec![];
        loop {
            let rest = self.rest();
            if rest.is_empty() {
                return match parent {
                    Some(name) => Err(self.fail(format!("<{name}> is not closed"))),
                    None => Ok(nodes),
                };
            }
            if rest.starts_with("<!--") {
                let end = rest
                    .find("-->")
                    .ok_or_else(|| self.fail("Comment is not closed"))?;
                self.offset += end + 3;
                continue;
            }
            if rest.starts_with("</") {
                let close = rest
                    .find('>')
                    .ok_or_else(|| self.fail("Closing tag is not closed"))?;
                let name = rest[2..close].trim().to_ascii_lowercase();
                return match parent {
                    Some(open) if open == name => {
                        self.offset += close + 1;
                        Ok(nodes)
                    }
                    Some(open) => Err(self.fail(format!("Expected </{open}>, found </{name}>"))),
                    None => Err(self.fail(format!("Unexpected </{name}>"))),
                };
            }
            if rest.starts_with('<') {
                nodes.push(Node::Element(self.element(depth)?));
                continue;
            }
            let end = rest.find('<').unwrap_or(rest.len());
            let text = decode(&rest[..end]).map_err(|message| self.fail(message))?;
            self.offset += end;
            nodes.push(Node::Text(text));
        }
    }
    fn element(&mut self, depth: usize) -> Result<Element, Diagnostic> {
        let start = self.offset;
        if depth >= MAX_DEPTH {
            return Err(self.fail(format!("Elements nest deeper than {MAX_DEPTH} levels")));
        }
        self.elements += 1;
        if self.elements > MAX_ELEMENTS {
            return Err(self.fail(format!("More than {MAX_ELEMENTS} elements")));
        }
        self.offset += 1;
        let name_len = self
            .rest()
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(self.rest().len());
        if name_len == 0 {
            return Err(self.fail("Expected an element name after <"));
        }
        let name = self.rest()[..name_len].to_ascii_lowercase();
        self.offset += name_len;
        if !LAYOUT.contains(&name.as_str())
            && !matches!(name.as_str(), "input" | "select" | "option" | "textarea")
        {
            return Err(at(
                self.source,
                start,
                format!("<{name}> is not allowed in a script form"),
            ));
        }
        let mut attributes: Vec<(String, String)> = vec![];
        let self_closing = loop {
            let trimmed = self.rest().trim_start();
            self.offset = self.source.len() - trimmed.len();
            if trimmed.starts_with("/>") {
                self.offset += 2;
                break true;
            }
            if trimmed.starts_with('>') {
                self.offset += 1;
                break false;
            }
            let Some(first) = trimmed.chars().next() else {
                return Err(self.fail(format!("<{name}> is not closed")));
            };
            let attr_len = trimmed
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .unwrap_or(trimmed.len());
            if attr_len == 0 {
                return Err(self.fail(format!("Unexpected character {first:?} in <{name}>")));
            }
            let attr = trimmed[..attr_len].to_ascii_lowercase();
            self.offset += attr_len;
            let value = if self.rest().trim_start().starts_with('=') {
                let after = self.rest().trim_start()[1..].trim_start();
                self.offset = self.source.len() - after.len();
                let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'');
                let raw = match quote {
                    Some(q) => {
                        let end = after[1..]
                            .find(q)
                            .ok_or_else(|| self.fail("Attribute value is not closed"))?;
                        self.offset += end + 2;
                        &after[1..end + 1]
                    }
                    None => {
                        let end = after
                            .find(|c: char| {
                                c.is_whitespace() || matches!(c, '>' | '"' | '\'' | '<' | '=' | '`')
                            })
                            .unwrap_or(after.len());
                        self.offset += end;
                        &after[..end]
                    }
                };
                decode(raw).map_err(|message| self.fail(message))?
            } else {
                String::new()
            };
            if attributes.iter().any(|(existing, _)| *existing == attr) {
                return Err(self.fail(format!("Attribute {attr} appears twice")));
            }
            attributes.push((attr, value));
        };
        let void = VOID.contains(&name.as_str());
        if self_closing && !void {
            return Err(at(
                self.source,
                start,
                format!("<{name}/> must have a closing tag"),
            ));
        }
        let children = if void {
            vec![]
        } else {
            self.nodes(Some(&name), depth + 1)?
        };
        Ok(Element {
            name,
            attributes,
            children,
            at: start,
        })
    }
}

/// Decodes the entities HTML authors commonly write; anything else is rejected rather than guessed.
fn decode(raw: &str) -> Result<String, String> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp + 1..];
        let end = tail
            .find(';')
            .filter(|e| *e <= 10)
            .ok_or("An & must start an entity such as &amp;")?;
        let entity = &tail[..end];
        let decoded = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" | "#39" => '\'',
            "nbsp" => '\u{a0}',
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or("Invalid character reference")?
            }
            _ if entity.starts_with('#') => entity[1..]
                .parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .ok_or("Invalid character reference")?,
            _ => return Err(format!("Unknown entity &{entity};")),
        };
        if decoded.is_control() && !matches!(decoded, '\n' | '\t') {
            return Err("Character references cannot produce control characters".into());
        }
        out.push(decoded);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
fn plain_text(value: &str) -> bool {
    value.len() <= MAX_TEXT
        && !value
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
}
fn text_of(nodes: &[Node], out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => out.push_str(text),
            Node::Element(e) if !matches!(e.name.as_str(), "input" | "select" | "textarea") => {
                text_of(&e.children, out)
            }
            Node::Element(_) => {}
        }
    }
}
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn attribute<'e>(element: &'e Element, name: &str) -> Option<&'e str> {
    element
        .attributes
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// A control's widget and the attributes it keeps, from its element and input type.
fn widget_of(
    name: &str,
    control_type: &str,
    bit: bool,
    kind: &str,
) -> Result<(&'static str, &'static [&'static str]), String> {
    Ok(match (name, control_type) {
        // One bit of an int input, for flag words.
        ("input", "checkbox") if bit => ("bit", &["type", "data-pw-input", "data-pw-bit"]),
        ("input", "text") => ("text", &["type", "data-pw-input", "placeholder"]),
        ("input", "number") => (
            if kind == "float" {
                "decimal"
            } else {
                "integer"
            },
            &["type", "data-pw-input", "min", "max", "step", "placeholder"],
        ),
        ("input", "range") => ("slider", &["type", "data-pw-input", "min", "max", "step"]),
        ("input", "checkbox") => ("checkbox", &["type", "data-pw-input"]),
        ("input", other) => {
            return Err(format!(
                "<input type={other:?}> is not supported; use text, number, range or checkbox"
            ))
        }
        ("textarea", _) => ("textarea", &["data-pw-input", "rows", "placeholder"]),
        _ => ("select", &["data-pw-input"]),
    })
}

struct Builder<'a> {
    source: &'a str,
    metadata: &'a ScriptMetadata,
    fields: Vec<FormField>,
    bound: HashSet<String>,
}
impl Builder<'_> {
    /// Checks every attribute against the element's allowlist and renders the kept ones in order.
    fn attributes(
        &self,
        element: &Element,
        extra: &[&str],
        classes: &[&str],
    ) -> Result<String, Diagnostic> {
        let mut out = String::new();
        let mut class_names: Vec<String> = classes.iter().map(|c| (*c).to_string()).collect();
        for (name, value) in &element.attributes {
            match name.as_str() {
                "class" => {
                    for token in value.split_whitespace() {
                        if !CLASSES.contains(&token) {
                            return Err(at(
                                self.source,
                                element.at,
                                format!(
                                    "Class {token:?} is not available; use one of {}",
                                    CLASSES.join(", ")
                                ),
                            ));
                        }
                        class_names.push(format!("pw-sf-{token}"));
                    }
                }
                "title" | "aria-label" => {
                    if !plain_text(value) {
                        return Err(at(
                            self.source,
                            element.at,
                            format!("{name} exceeds 1024 bytes or contains control characters"),
                        ));
                    }
                    out.push_str(&format!(" {name}=\"{}\"", escape(value)));
                }
                _ if extra.contains(&name.as_str()) => {}
                _ => {
                    let why = if name.starts_with("on") {
                        "event handlers are not allowed"
                    } else if matches!(
                        name.as_str(),
                        "style" | "id" | "href" | "src" | "action" | "form" | "name"
                    ) {
                        "styles, identifiers, links and form wiring are not allowed"
                    } else {
                        "it is not allowed here"
                    };
                    return Err(at(
                        self.source,
                        element.at,
                        format!("Attribute {name} on <{}>: {why}", element.name),
                    ));
                }
            }
        }
        if !class_names.is_empty() {
            out.insert_str(0, &format!(" class=\"{}\"", class_names.join(" ")));
        }
        Ok(out)
    }
    /// A `<select>`'s options, typed by the input kind, and their sanitized markup.
    fn options(
        &self,
        element: &Element,
        kind: &str,
    ) -> Result<(Vec<FormOption>, String), Diagnostic> {
        let mut options = vec![];
        let mut rendered = String::new();
        for child in &element.children {
            match child {
                Node::Text(text) if text.trim().is_empty() => {}
                Node::Element(option) if option.name == "option" => {
                    let value = attribute(option, "value")
                        .ok_or_else(|| at(self.source, option.at, "<option> needs a value"))?;
                    if option.attributes.iter().any(|(key, _)| key != "value") {
                        return Err(at(
                            self.source,
                            option.at,
                            "<option> takes only value; defaults come from the script",
                        ));
                    }
                    let mut text = String::new();
                    text_of(&option.children, &mut text);
                    let label = collapse(&text);
                    let argument = if kind == "bool" {
                        match value {
                            "true" => ScriptArgument::Bool(true),
                            "false" => ScriptArgument::Bool(false),
                            _ => {
                                return Err(at(
                                    self.source,
                                    option.at,
                                    "A bool option's value must be true or false",
                                ))
                            }
                        }
                    } else {
                        ScriptArgument::Text(value.to_string())
                    };
                    rendered.push_str(&format!(
                        "<option value=\"{}\">{}</option>",
                        escape(value),
                        escape(&label)
                    ));
                    options.push(FormOption {
                        label,
                        value: argument,
                    });
                }
                _ => {
                    return Err(at(
                        self.source,
                        element.at,
                        "<select> may contain only <option> elements",
                    ))
                }
            }
        }
        Ok((options, rendered))
    }
    /// Entry-count bounds from `data-pw-min-items` and `data-pw-max-items`.
    fn items(&self, element: &Element, name: &str) -> Result<Option<u32>, Diagnostic> {
        attribute(element, name)
            .map(|v| {
                v.parse::<u32>().map_err(|_| {
                    at(
                        self.source,
                        element.at,
                        format!("{name} must be a whole number"),
                    )
                })
            })
            .transpose()
    }
    /// The single `<li>` that lays out one entry of a bound list.
    fn template<'e>(&self, list: &'e Element) -> Result<&'e Element, Diagnostic> {
        let mut items = list
            .children
            .iter()
            .filter(|n| !matches!(n, Node::Text(t) if t.trim().is_empty()));
        match (items.next(), items.next()) {
            (Some(Node::Element(li)), None) if li.name == "li" => {
                self.attributes(li, &[], &[])?;
                Ok(li)
            }
            _ => Err(at(
                self.source,
                list.at,
                format!(
                    "A bound <{}> holds exactly one <li>: the layout of one entry",
                    list.name
                ),
            )),
        }
    }
    /// The kind a control in an entry of `item` edits: a struct field's, or the scalar entry's.
    fn entry_kind(
        &self,
        element: &Element,
        item: &str,
        field: Option<&str>,
        is_entry: bool,
    ) -> Result<String, Diagnostic> {
        let struct_fields = self
            .metadata
            .structs
            .iter()
            .find(|s| s.name == item)
            .map(|s| &s.fields);
        match (struct_fields, field, is_entry) {
            (Some(fields), Some(field), false) => fields
                .iter()
                .find(|f| f.name == field)
                .map(|f| f.kind.clone())
                .ok_or_else(|| {
                    at(
                        self.source,
                        element.at,
                        format!("{item} has no field {field}"),
                    )
                }),
            (Some(_), _, _) => Err(at(
                self.source,
                element.at,
                format!("Controls in a {item} entry name a field with data-pw-field"),
            )),
            (None, None, true) => Ok(item.to_string()),
            (None, _, _) => Err(at(
                self.source,
                element.at,
                format!("The control of a list of {item} is marked data-pw-entry"),
            )),
        }
    }
    /// The controls of an entry template, as form entries for a list of `item` kind.
    fn entry_controls(
        &self,
        nodes: &[Node],
        item: &str,
        label: Option<&str>,
        found: &mut Vec<FormEntry>,
    ) -> Result<(), Diagnostic> {
        for node in nodes {
            let Node::Element(element) = node else {
                continue;
            };
            let name = element.name.as_str();
            let field = attribute(element, "data-pw-field");
            let is_entry = attribute(element, "data-pw-entry").is_some();
            if attribute(element, "data-pw-input").is_some() {
                return Err(at(
                    self.source,
                    element.at,
                    "Controls inside a list entry use data-pw-field or data-pw-entry, not data-pw-input",
                ));
            }
            match name {
                "input" | "select" | "textarea" => {
                    let kind = self.entry_kind(element, item, field, is_entry)?;
                    if inputs::item_kind(&kind).is_some() {
                        return Err(at(
                            self.source,
                            element.at,
                            format!(
                                "Field {} is a list; lay it out with <ul data-pw-field>",
                                field.unwrap_or_default()
                            ),
                        ));
                    }
                    let control_type = attribute(element, "type").unwrap_or(if name == "input" {
                        "text"
                    } else {
                        ""
                    });
                    let (widget, extra) = widget_of(name, control_type, false, &kind)
                        .map_err(|m| at(self.source, element.at, m))?;
                    let mut allowed: Vec<&str> = extra
                        .iter()
                        .copied()
                        .filter(|a| *a != "data-pw-input")
                        .collect();
                    allowed.extend(["data-pw-field", "data-pw-entry"]);
                    self.attributes(element, &allowed, &[])?;
                    for kept in ["min", "max", "step", "placeholder"] {
                        if attribute(element, kept).is_some_and(|v| !plain_text(v) || v.len() > 120)
                        {
                            return Err(at(
                                self.source,
                                element.at,
                                format!("{kept} is too long or contains control characters"),
                            ));
                        }
                    }
                    if name == "textarea" && !element.children.is_empty() {
                        return Err(at(
                            self.source,
                            element.at,
                            "<textarea> must be empty; its value comes from the script",
                        ));
                    }
                    let options = if name == "select" {
                        Some(self.options(element, &kind)?.0)
                    } else {
                        None
                    };
                    let keep = |a: &str| {
                        attribute(element, a)
                            .filter(|_| extra.contains(&a))
                            .map(str::to_string)
                    };
                    found.push(FormEntry {
                        field: field.map(str::to_string),
                        widget: widget.into(),
                        label: label
                            .filter(|t| !t.is_empty())
                            .map(|t| t.chars().take(120).collect()),
                        hint: attribute(element, "title").map(str::to_string),
                        min: keep("min"),
                        max: keep("max"),
                        step: keep("step"),
                        options,
                        min_items: None,
                        max_items: None,
                        entry: None,
                        fields: None,
                    });
                }
                "ul" | "ol" if field.is_some() => {
                    let kind = self.entry_kind(element, item, field, is_entry)?;
                    let nested = inputs::item_kind(&kind)
                        .ok_or_else(|| {
                            at(
                                self.source,
                                element.at,
                                format!("Field {} is not a list", field.unwrap_or_default()),
                            )
                        })?
                        .to_string();
                    self.attributes(
                        element,
                        &["data-pw-field", "data-pw-min-items", "data-pw-max-items"],
                        &[],
                    )?;
                    let template = self.template(element)?;
                    let mut inner = Vec::new();
                    self.entry_controls(&template.children, &nested, None, &mut inner)?;
                    let (entry, fields) = self.assemble(element, &nested, inner)?;
                    found.push(FormEntry {
                        field: field.map(str::to_string),
                        widget: "list".into(),
                        label: attribute(element, "aria-label")
                            .or(label)
                            .filter(|t| !t.is_empty())
                            .map(|t| t.chars().take(120).collect()),
                        hint: attribute(element, "title").map(str::to_string),
                        min: None,
                        max: None,
                        step: None,
                        options: None,
                        min_items: self.items(element, "data-pw-min-items")?,
                        max_items: self.items(element, "data-pw-max-items")?,
                        entry: entry.map(Box::new),
                        fields,
                    });
                }
                _ => {
                    // The same rule as rendered markup: layout elements only; an <option>
                    // belongs inside <select>.
                    if !LAYOUT.contains(&name) {
                        return Err(at(
                            self.source,
                            element.at,
                            format!("<{name}> is not allowed in a list entry"),
                        ));
                    }
                    let extra: &[&str] = match name {
                        "details" => &["open"],
                        "th" | "td" => &["colspan", "rowspan"],
                        _ => &[],
                    };
                    self.attributes(element, extra, &[])?;
                    let mut own = String::new();
                    let label_text = if name == "label" {
                        text_of(&element.children, &mut own);
                        Some(collapse(&own))
                    } else {
                        None
                    };
                    self.entry_controls(
                        &element.children,
                        item,
                        label_text.as_deref().or(label),
                        found,
                    )?;
                }
            }
        }
        Ok(())
    }
    /// An entry's controls as a list's `entry` (scalar items) or `fields` (struct items).
    fn assemble(
        &self,
        list: &Element,
        item: &str,
        mut found: Vec<FormEntry>,
    ) -> Result<(Option<FormEntry>, Option<Vec<FormEntry>>), Diagnostic> {
        if self.metadata.structs.iter().any(|s| s.name == item) {
            return Ok((None, Some(found)));
        }
        match found.len() {
            1 => Ok((found.pop(), None)),
            0 => Err(at(
                self.source,
                list.at,
                "A list entry needs one control marked data-pw-entry",
            )),
            _ => Err(at(
                self.source,
                list.at,
                format!("A list of {item} has one control per entry"),
            )),
        }
    }
    /// A list bound to an array input: its template becomes the input's form field, and a
    /// placeholder marks where the host mounts the list.
    fn list(
        &mut self,
        element: &Element,
        label: Option<&str>,
        out: &mut String,
    ) -> Result<(), Diagnostic> {
        let input_name = attribute(element, "data-pw-input").unwrap_or_default();
        let input = self
            .metadata
            .inputs
            .iter()
            .find(|input| input.name == input_name)
            .ok_or_else(|| {
                at(
                    self.source,
                    element.at,
                    format!("data-pw-input {input_name:?} is not an input of this script"),
                )
            })?;
        let item = inputs::item_kind(&input.kind)
            .ok_or_else(|| {
                at(
                    self.source,
                    element.at,
                    format!(
                        "A bound <{}> needs an array input; {} is {}",
                        element.name, input.name, input.kind
                    ),
                )
            })?
            .to_string();
        if !self.bound.insert(input.name.clone()) {
            return Err(at(
                self.source,
                element.at,
                format!("Input {} is already laid out", input.name),
            ));
        }
        let attributes = self.attributes(
            element,
            &["data-pw-input", "data-pw-min-items", "data-pw-max-items"],
            &["pw-sf-list"],
        )?;
        let template = self.template(element)?;
        let mut found = Vec::new();
        self.entry_controls(&template.children, &item, None, &mut found)?;
        let (entry, fields) = self.assemble(element, &item, found)?;
        let field = FormField {
            input: input.name.clone(),
            widget: "list".into(),
            label: attribute(element, "aria-label")
                .or(label)
                .filter(|t| !t.is_empty())
                .map(|t| t.chars().take(120).collect()),
            hint: attribute(element, "title").map(str::to_string),
            group: None,
            min: None,
            max: None,
            step: None,
            options: None,
            min_items: self.items(element, "data-pw-min-items")?,
            max_items: self.items(element, "data-pw-max-items")?,
            entry,
            fields,
        };
        let single = FormDescriptor {
            version: 2,
            fields: vec![field.clone()],
        };
        inputs::check_form(self.metadata, &single)
            .map_err(|d| at(self.source, element.at, d.message))?;
        self.fields.push(field);
        out.push_str(&format!(
            "<div{attributes} data-pw-list=\"{}\"></div>",
            escape(&input.name)
        ));
        Ok(())
    }
    fn span(&self, element: &Element, name: &str) -> Result<Option<String>, Diagnostic> {
        match attribute(element, name) {
            None => Ok(None),
            Some(value) => match value.parse::<u32>() {
                Ok(n) if (1..=32).contains(&n) => Ok(Some(format!(" {name}=\"{n}\""))),
                _ => Err(at(
                    self.source,
                    element.at,
                    format!("{name} must be a whole number from 1 to 32"),
                )),
            },
        }
    }
    fn nodes(
        &mut self,
        nodes: &[Node],
        label: Option<&str>,
        out: &mut String,
    ) -> Result<(), Diagnostic> {
        for node in nodes {
            match node {
                Node::Text(text) => out.push_str(&escape(text)),
                Node::Element(element) => self.element(element, label, out)?,
            }
        }
        Ok(())
    }
    fn element(
        &mut self,
        element: &Element,
        label: Option<&str>,
        out: &mut String,
    ) -> Result<(), Diagnostic> {
        let name = element.name.as_str();
        match name {
            "input" | "select" | "textarea" => return self.control(element, label, out),
            "option" => {
                return Err(at(
                    self.source,
                    element.at,
                    "<option> belongs inside <select>",
                ))
            }
            "ul" | "ol" if attribute(element, "data-pw-input").is_some() => {
                return self.list(element, label, out)
            }
            _ => {}
        }
        let extra: &[&str] = match name {
            "details" => &["open"],
            "th" | "td" => &["colspan", "rowspan"],
            _ => &[],
        };
        let mut attributes = self.attributes(element, extra, &[])?;
        if name == "details" && attribute(element, "open").is_some() {
            attributes.push_str(" open");
        }
        if matches!(name, "th" | "td") {
            for span in ["colspan", "rowspan"] {
                if let Some(rendered) = self.span(element, span)? {
                    attributes.push_str(&rendered);
                }
            }
        }
        out.push_str(&format!("<{name}{attributes}>"));
        if VOID.contains(&name) {
            return Ok(());
        }
        // A <label>'s own text names the control inside it.
        let mut own = String::new();
        let label_text = if name == "label" {
            text_of(&element.children, &mut own);
            Some(collapse(&own))
        } else {
            None
        };
        self.nodes(&element.children, label_text.as_deref().or(label), out)?;
        out.push_str(&format!("</{name}>"));
        Ok(())
    }
    fn control(
        &mut self,
        element: &Element,
        label: Option<&str>,
        out: &mut String,
    ) -> Result<(), Diagnostic> {
        let name = element.name.as_str();
        let input_name = attribute(element, "data-pw-input").ok_or_else(|| {
            at(
                self.source,
                element.at,
                format!("<{name}> needs data-pw-input naming one of the script's inputs"),
            )
        })?;
        let input = self
            .metadata
            .inputs
            .iter()
            .find(|input| input.name == input_name)
            .ok_or_else(|| {
                at(
                    self.source,
                    element.at,
                    format!("data-pw-input {input_name:?} is not an input of this script"),
                )
            })?;
        // An input may have several controls (a number box and a slider); the first defines its field.
        let first = self.bound.insert(input.name.clone());
        let kind = input.kind.as_str();
        let control_type =
            attribute(element, "type").unwrap_or(if name == "input" { "text" } else { "" });
        let bit = attribute(element, "data-pw-bit");
        let (widget, extra) = widget_of(name, control_type, bit.is_some(), kind)
            .map_err(|m| at(self.source, element.at, m))?;
        let classes: &[&str] = match widget {
            "checkbox" | "bit" => &[],
            "slider" => &["pw-sf-range"],
            _ => &[INPUT_CLASS],
        };
        let mut attributes = self.attributes(element, extra, classes)?;
        for kept in ["type", "min", "max", "step", "placeholder", "rows"] {
            if let Some(value) = attribute(element, kept).filter(|_| extra.contains(&kept)) {
                if !plain_text(value) || value.len() > 120 {
                    return Err(at(
                        self.source,
                        element.at,
                        format!("{kept} is too long or contains control characters"),
                    ));
                }
                if kept == "rows" && !value.parse::<u32>().is_ok_and(|n| (1..=40).contains(&n)) {
                    return Err(at(
                        self.source,
                        element.at,
                        "rows must be a whole number from 1 to 40",
                    ));
                }
                attributes.push_str(&format!(" {kept}=\"{}\"", escape(value)));
            }
        }
        attributes.push_str(&format!(" data-pw-input=\"{}\"", escape(&input.name)));
        if let Some(bit) = bit.filter(|_| widget == "bit") {
            if kind != "int" {
                return Err(at(
                    self.source,
                    element.at,
                    "A data-pw-bit checkbox needs an int input",
                ));
            }
            let index = bit.parse::<u8>().ok().filter(|n| *n <= 62).ok_or_else(|| {
                at(
                    self.source,
                    element.at,
                    "data-pw-bit must be a whole number from 0 to 62",
                )
            })?;
            attributes.push_str(&format!(" data-pw-bit=\"{index}\""));
        }
        let hint = attribute(element, "title").map(str::to_string);
        let options = if name == "select" {
            let (options, rendered) = self.options(element, kind)?;
            out.push_str(&format!("<select{attributes}>{rendered}</select>"));
            Some(options)
        } else {
            if name == "textarea" && !element.children.is_empty() {
                return Err(at(
                    self.source,
                    element.at,
                    "<textarea> must be empty; its value comes from the script",
                ));
            }
            out.push_str(&if name == "textarea" {
                format!("<textarea{attributes}></textarea>")
            } else {
                format!("<input{attributes}>")
            });
            None
        };
        // A bit checkbox's label names the bit, not the input; its field is the int itself.
        let label = label
            .filter(|text| !text.is_empty() && widget != "bit")
            .map(str::to_string);
        let field = FormField {
            input: input.name.clone(),
            widget: if widget == "bit" {
                "integer".into()
            } else {
                widget.into()
            },
            label: label.map(|text| text.chars().take(120).collect()),
            hint: hint.filter(|_| widget != "bit"),
            group: None,
            min: attribute(element, "min")
                .filter(|_| extra.contains(&"min"))
                .map(str::to_string),
            max: attribute(element, "max")
                .filter(|_| extra.contains(&"max"))
                .map(str::to_string),
            step: attribute(element, "step")
                .filter(|_| extra.contains(&"step"))
                .map(str::to_string),
            options,
            min_items: None,
            max_items: None,
            entry: None,
            fields: None,
        };
        // Checked here so type, range and option errors point at this control.
        let single = FormDescriptor {
            version: 1,
            fields: vec![field.clone()],
        };
        inputs::check_form(self.metadata, &single)
            .map_err(|d| at(self.source, element.at, d.message))?;
        if first {
            self.fields.push(field);
        }
        Ok(())
    }
}

/// Parses and sanitizes a script's HTML form against its declared inputs: the markup to
/// insert (through [`render`]) and the form descriptor its bound controls derive.
pub fn html_form(metadata: &ScriptMetadata, source: &str) -> Result<HtmlForm, Diagnostic> {
    if source.len() > MAX_FORM_HTML_BYTES {
        return Err(error("script.form-limit", "Form HTML exceeds 64 KiB"));
    }
    let nodes = Parser::new(source).nodes(None, 0)?;
    let mut builder = Builder {
        source,
        metadata,
        fields: vec![],
        bound: HashSet::new(),
    };
    let mut html = String::new();
    builder.nodes(&nodes, None, &mut html)?;
    // Version 2 only when a list is laid out, so forms without lists derive as before.
    let version = if builder.fields.iter().any(|f| f.widget == "list") {
        2
    } else {
        1
    };
    let form = FormDescriptor {
        version,
        fields: builder.fields,
    };
    // The same type, range and option checks as a JSON form descriptor.
    inputs::check_form(metadata, &form).map_err(|d| error(CODE, d.message))?;
    Ok(HtmlForm { html, form })
}

/// What the host fills in while rendering: the current values, extra select choices and the
/// list controls.
struct Host<'a> {
    values: &'a Map<String, Value>,
    choices: &'a [(String, Vec<(String, String)>)],
    list: &'a dyn Fn(&str) -> String,
}

/// An argument as control text: strings as written, booleans and numbers spelled out, lists
/// and records empty (they have no scalar control).
fn value_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}
fn value_int(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::String(s) => s.trim().parse().ok(),
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}
fn args_attribute(args: &Value) -> String {
    format!(" data-args=\"{}\"", escape(&args.to_string()))
}

/// The attributes the sanitizer emits for `element`; anything else is dropped.
fn host_kept(element: &str, attribute: &str) -> bool {
    match attribute {
        "class" | "title" | "aria-label" => true,
        "open" => element == "details",
        "colspan" | "rowspan" => matches!(element, "th" | "td"),
        "type" | "data-pw-bit" => element == "input",
        "min" | "max" | "step" => element == "input",
        "placeholder" => matches!(element, "input" | "textarea"),
        "rows" => element == "textarea",
        "data-pw-input" => matches!(element, "input" | "select" | "textarea"),
        "data-pw-list" => element == "div",
        _ => false,
    }
}
/// Class tokens the sanitizer emits: the author classes as `pw-sf-*` and the host's own.
fn host_class(token: &str) -> bool {
    token == INPUT_CLASS
        || token
            .strip_prefix("pw-sf-")
            .is_some_and(|name| CLASSES.contains(&name) || matches!(name, "range" | "list"))
}

impl Host<'_> {
    /// Re-serializes `element`'s sanitizer attributes, escaped; drops everything else.
    fn kept(element: &Element) -> String {
        let mut out = String::new();
        for (name, value) in &element.attributes {
            if !host_kept(&element.name, name) {
                continue;
            }
            match name.as_str() {
                "class" => {
                    let tokens: Vec<&str> =
                        value.split_whitespace().filter(|t| host_class(t)).collect();
                    if !tokens.is_empty() {
                        out.push_str(&format!(" class=\"{}\"", escape(&tokens.join(" "))));
                    }
                }
                "open" => out.push_str(" open"),
                "type" if !matches!(value.as_str(), "text" | "number" | "range" | "checkbox") => {}
                _ => out.push_str(&format!(" {name}=\"{}\"", escape(value))),
            }
        }
        out
    }
    fn nodes(&self, nodes: &[Node], out: &mut String) {
        for node in nodes {
            match node {
                Node::Text(text) => out.push_str(&escape(text)),
                Node::Element(element) => self.element(element, out),
            }
        }
    }
    fn element(&self, element: &Element, out: &mut String) {
        let name = element.name.as_str();
        if matches!(name, "input" | "select" | "textarea") {
            return self.control(element, out);
        }
        // An option outside a select is not the sanitizer's; it is dropped.
        if name == "option" {
            return;
        }
        let attributes = Self::kept(element);
        out.push_str(&format!("<{name}{attributes}>"));
        if VOID.contains(&name) {
            return;
        }
        match attribute(element, "data-pw-list").filter(|_| name == "div") {
            Some(input) => out.push_str(&(self.list)(input)),
            None => self.nodes(&element.children, out),
        }
        out.push_str(&format!("</{name}>"));
    }
    fn control(&self, element: &Element, out: &mut String) {
        let name = element.name.as_str();
        // Every sanitized control is bound; an unbound one is not the sanitizer's.
        let Some(input) = attribute(element, "data-pw-input") else {
            return;
        };
        let value = self.values.get(input);
        let mut attributes = Self::kept(element);
        let control_type = attribute(element, "type").unwrap_or("text");
        match name {
            "input" if control_type == "checkbox" => {
                match attribute(element, "data-pw-bit").and_then(|b| b.parse::<u8>().ok()) {
                    Some(bit) if bit <= 62 => {
                        attributes.push_str(" data-cmd=\"script_arg_bit\"");
                        attributes.push_str(&args_attribute(&json!({"name": input, "bit": bit})));
                        if value_int(value).is_some_and(|v| (v >> bit) & 1 == 1) {
                            attributes.push_str(" checked");
                        }
                    }
                    Some(_) => return,
                    None => {
                        attributes.push_str(" data-cmd=\"script_arg_toggle\"");
                        attributes.push_str(&args_attribute(&json!({"name": input})));
                        if value_text(value) == "true" {
                            attributes.push_str(" checked");
                        }
                    }
                }
                out.push_str(&format!("<input{attributes}>"));
            }
            "input" => {
                attributes.push_str(" data-input-cmd=\"script_arg\"");
                attributes.push_str(&args_attribute(&json!({"name": input})));
                attributes.push_str(&format!(" value=\"{}\"", escape(&value_text(value))));
                out.push_str(&format!("<input{attributes}>"));
            }
            "textarea" => {
                attributes.push_str(" data-input-cmd=\"script_arg\"");
                attributes.push_str(&args_attribute(&json!({"name": input})));
                out.push_str(&format!(
                    "<textarea{attributes}>{}</textarea>",
                    escape(&value_text(value))
                ));
            }
            _ => {
                attributes.push_str(" data-input-cmd=\"script_arg\"");
                attributes.push_str(&args_attribute(&json!({"name": input})));
                let current = value_text(value);
                let mut options: Vec<(String, String)> = vec![];
                for child in &element.children {
                    if let Node::Element(option) = child {
                        if let Some(v) =
                            attribute(option, "value").filter(|_| option.name == "option")
                        {
                            let mut text = String::new();
                            text_of(&option.children, &mut text);
                            options.push((v.to_string(), collapse(&text)));
                        }
                    }
                }
                let extra = self
                    .choices
                    .iter()
                    .filter(|(name, _)| name == input)
                    .flat_map(|(_, choices)| choices);
                for (v, label) in extra {
                    if !options.iter().any(|(existing, _)| existing == v) {
                        options.push((v.clone(), label.clone()));
                    }
                }
                // A current value no option lists stays selectable as itself.
                if !current.is_empty() && !options.iter().any(|(v, _)| *v == current) {
                    options.push((current.clone(), current.clone()));
                }
                let mut selected = false;
                let rendered: String = options
                    .iter()
                    .map(|(v, label)| {
                        let this = !selected && *v == current;
                        selected |= this;
                        format!(
                            "<option value=\"{}\"{}>{}</option>",
                            escape(v),
                            if this { " selected" } else { "" },
                            escape(label)
                        )
                    })
                    .collect();
                out.push_str(&format!("<select{attributes}>{rendered}</select>"));
            }
        }
    }
}

/// Renders sanitized form markup ([`html_form`]) for the desktop: every bound control gets the
/// host's command attributes and its current value from `values` (the argument wire), selects
/// also get `choices` for their input (a current value not listed stays as an extra option),
/// and each `data-pw-list` placeholder gets `list(input)` as its content.
///
/// Text and number boxes, sliders and textareas carry `data-input-cmd="script_arg"`, checkboxes
/// `data-cmd="script_arg_toggle"`, bit checkboxes `data-cmd="script_arg_bit"` (with `bit`);
/// `data-args` is the JSON `{"name": input}`. The markup is parsed and re-serialized, keeping
/// only the attributes the sanitizer emits, so nothing an author wrote is re-admitted. Markup
/// that does not parse, or exceeds eight times [`MAX_FORM_HTML_BYTES`], renders as nothing.
/// `list` is trusted host markup and is inserted as is.
pub fn render(
    form_html: &str,
    values: &Map<String, Value>,
    choices: &[(String, Vec<(String, String)>)],
    list: &dyn Fn(&str) -> String,
) -> String {
    if form_html.len() > MAX_RENDER_BYTES {
        return String::new();
    }
    let Ok(nodes) = Parser::new(form_html).nodes(None, 0) else {
        return String::new();
    };
    let mut out = String::with_capacity(form_html.len() * 2);
    Host {
        values,
        choices,
        list,
    }
    .nodes(&nodes, &mut out);
    out
}

//! Source-owned input schemas (scalars, arrays and arrays of script structs) and host-owned
//! presentation descriptors (Nif Kit `script_inputs.rs`). Types come from the source alone; a
//! form presents them and may only narrow their limits. The argument wire is a named map of
//! strings (numbers as exact decimal text) and booleans.
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::parser::{self, Type};
use crate::value::RuntimeValue;
use crate::{error, Diagnostic, ScopeKind};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ScriptArgument {
    Text(String),
    Bool(bool),
    /// An array input or field: one argument per entry.
    List(Vec<ScriptArgument>),
    /// A struct entry: one argument per field, by field name.
    Record(BTreeMap<String, ScriptArgument>),
}
/// Entries an array input or field may hold.
pub const MAX_INPUT_ENTRIES: usize = parser::MAX_ENTRIES;
/// Scalar values all inputs of one run may hold together.
pub const MAX_INPUT_VALUES: usize = 10_000;
/// Lists an input may nest: a list of structs whose fields hold one more list.
pub const MAX_LIST_DEPTH: usize = 2;
pub type ScriptArguments = BTreeMap<String, ScriptArgument>;
/// Arguments bound to a script's inputs ([`crate::bind_arguments`]): normalized, defaults
/// applied, and fenced to the input schema they were bound against.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Arguments {
    pub values: ScriptArguments,
    pub schema_fingerprint: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputMetadata {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<ScriptArgument>,
    /// Array inputs: the declared entry count limits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_items: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_items: Option<usize>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldMetadata {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<ScriptArgument>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_items: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_items: Option<usize>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StructMetadata {
    pub name: String,
    pub fields: Vec<FieldMetadata>,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub scope: ScopeKind,
    pub inputs: Vec<InputMetadata>,
    /// Structs the inputs use, in declaration order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structs: Vec<StructMetadata>,
    /// Whether the script has a `Scope Configure` handler that fills its form.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub configure: bool,
    /// A `Scope Function`'s name, inputs (its parameters) and result.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function: Option<FunctionMetadata>,
    pub schema_fingerprint: String,
}
/// What other scripts of the namespace call: `name(inputs...)`, returning `returns`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionMetadata {
    pub name: String,
    pub inputs: Vec<FunctionInputMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub returns: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FunctionInputMetadata {
    pub name: String,
    /// The input's type as written in source (`block`, `array<float>`).
    #[serde(rename = "type")]
    pub ty: String,
    /// False when the input has a default, so callers may leave it out.
    pub required: bool,
}
/// A type as script source writes it.
pub(crate) fn type_text(ty: &Type) -> String {
    match ty {
        Type::Block => "block".into(),
        Type::File => "file".into(),
        Type::Int => "int".into(),
        Type::Float => "float".into(),
        Type::Bool => "bool".into(),
        Type::String => "string".into(),
        Type::Json => "json".into(),
        Type::Untyped => "null".into(),
        Type::Array(item) => format!("array<{}>", type_text(item)),
        Type::Nullable(inner) => format!("{}?", type_text(inner)),
        Type::Struct(name) => name.clone(),
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FormDescriptor {
    pub version: u32,
    pub fields: Vec<FormField>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FormOption {
    pub label: String,
    pub value: ScriptArgument,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FormField {
    pub input: String,
    pub widget: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<FormOption>>,
    /// List widgets (form version 2): entry count bounds, which may only narrow the
    /// declared ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_items: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_items: Option<u32>,
    /// Lists of scalars: the control repeated for each entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<FormEntry>,
    /// Lists of structs: one control per struct field, by `field` name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<FormEntry>>,
}
/// A control inside a list entry: the entry itself for a list of scalars, or one struct
/// field (named by `field`) for a list of structs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FormEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    pub widget: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<FormOption>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_items: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_items: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Box<FormEntry>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<FormEntry>>,
}
fn fail(message: impl Into<String>) -> Diagnostic {
    error("script.input", message)
}
fn form_error(message: impl Into<String>) -> Diagnostic {
    error("script.form", message)
}
fn scalar(kind: &str) -> bool {
    matches!(kind, "string" | "int" | "float" | "bool")
}
/// The entry kind of an array kind.
pub(crate) fn item_kind(kind: &str) -> Option<&str> {
    kind.strip_prefix("array<")?.strip_suffix('>')
}
fn find<'a>(structs: &'a [StructMetadata], name: &str) -> Option<&'a StructMetadata> {
    structs.iter().find(|s| s.name == name)
}
/// The metadata spelling of a declarable type: a scalar, a known struct, or an array of either.
fn kind_of(ty: &Type, structs: &[StructMetadata]) -> Result<String, Diagnostic> {
    Ok(match ty {
        Type::String => "string".into(),
        Type::Int => "int".into(),
        Type::Float => "float".into(),
        Type::Bool => "bool".into(),
        Type::Struct(name) if find(structs, name).is_some() => name.clone(),
        Type::Struct(name) => return Err(fail(format!("Unknown type {name}; declare its Struct first"))),
        Type::Array(item) => match item.as_ref() {
            Type::Array(_) => {
                return Err(fail("Arrays of arrays cannot be inputs or fields; use an array of a struct"))
            }
            other => {
                let item = kind_of(other, structs)?;
                format!("array<{item}>")
            }
        },
        _ => {
            return Err(fail(
                "Inputs and struct fields hold string, int, float, bool, or arrays of those or of structs",
            ))
        }
    })
}
/// A struct field reachable from `kind` that holds one struct, as (struct, field). Script
/// code can nest structs this way; input forms carry only arrays of them.
fn single_struct_field(kind: &str, structs: &[StructMetadata]) -> Option<(String, String)> {
    let decl = find(structs, item_kind(kind).unwrap_or(kind))?;
    decl.fields.iter().find_map(|field| {
        if find(structs, &field.kind).is_some() {
            Some((decl.name.clone(), field.name.clone()))
        } else {
            single_struct_field(&field.kind, structs)
        }
    })
}
/// How many lists deep a kind reaches.
fn depth(kind: &str, structs: &[StructMetadata]) -> usize {
    if let Some(item) = item_kind(kind) {
        return 1 + depth(item, structs);
    }
    find(structs, kind).map_or(0, |s| {
        s.fields
            .iter()
            .map(|f| depth(&f.kind, structs))
            .max()
            .unwrap_or(0)
    })
}
fn bounds_of(bounds: Option<parser::Bounds>) -> (Option<usize>, Option<usize>) {
    bounds.map_or((None, None), |b| (Some(b.min), Some(b.max)))
}
fn decimal(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E'))
}
/// A scalar argument as a script value, by scalar kind.
pub(crate) fn value(kind: &str, input: &ScriptArgument) -> Result<RuntimeValue, Diagnostic> {
    match (kind, input) {
        ("string", ScriptArgument::Text(v)) => Ok(RuntimeValue::Str(v.clone())),
        ("bool", ScriptArgument::Bool(v)) => Ok(RuntimeValue::Bool(*v)),
        ("int", ScriptArgument::Text(v)) if decimal(v) => v
            .parse::<i64>()
            .map(RuntimeValue::Int)
            .map_err(|_| fail("Expected an exact signed 64-bit integer string")),
        ("float", ScriptArgument::Text(v)) if decimal(v) => {
            let n = v
                .parse::<f64>()
                .map_err(|_| fail("Expected a finite decimal float string"))?;
            if !n.is_finite() {
                return Err(fail("Expected a finite decimal float string"));
            }
            Ok(RuntimeValue::Float(n))
        }
        _ => Err(fail(format!(
            "Expected {kind} input (numbers use decimal strings; bool uses JSON boolean)"
        ))),
    }
}
/// A scalar's normalized argument form: numbers as their shortest decimal text.
fn normal(value: &RuntimeValue) -> ScriptArgument {
    match value {
        RuntimeValue::Bool(b) => ScriptArgument::Bool(*b),
        RuntimeValue::Int(i) => ScriptArgument::Text(i.to_string()),
        RuntimeValue::Float(f) => ScriptArgument::Text(format!("{f:?}")),
        RuntimeValue::Str(s) => ScriptArgument::Text(s.clone()),
        _ => unreachable!("inputs bind scalars only"),
    }
}
/// The storage size of normalized arguments: text by its bytes plus a fixed cost per value
/// and field name, for the bound-arguments limit.
fn argument_bytes(arg: &ScriptArgument) -> usize {
    match arg {
        ScriptArgument::Text(t) => t.len() + 2,
        ScriptArgument::Bool(_) => 5,
        ScriptArgument::List(items) => {
            items.iter().map(|a| argument_bytes(a) + 1).sum::<usize>() + 2
        }
        ScriptArgument::Record(fields) => {
            fields
                .iter()
                .map(|(k, a)| k.len() + 4 + argument_bytes(a))
                .sum::<usize>()
                + 2
        }
    }
}
/// Checks one argument against a kind and its declared limits; returns its script value
/// and its normalized argument form.
struct Binder<'a> {
    structs: &'a [StructMetadata],
    values: usize,
}
impl Binder<'_> {
    fn bind(
        &mut self,
        kind: &str,
        min: Option<usize>,
        max: Option<usize>,
        arg: &ScriptArgument,
    ) -> Result<(RuntimeValue, ScriptArgument), Diagnostic> {
        if let Some(item) = item_kind(kind) {
            let ScriptArgument::List(entries) = arg else {
                return Err(fail(format!("Expected {kind} input as a JSON array")));
            };
            let max = max.unwrap_or(MAX_INPUT_ENTRIES);
            if entries.len() > max {
                return Err(fail(format!("At most {max} entries are allowed")));
            }
            let min = min.unwrap_or(0);
            if entries.len() < min {
                return Err(fail(format!("At least {min} entries are required")));
            }
            let (values, normalized) = entries
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    self.bind(item, None, None, entry)
                        .map_err(|d| fail(format!("Entry {}: {}", index + 1, d.message)))
                })
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .unzip();
            return Ok((
                RuntimeValue::Array(values),
                ScriptArgument::List(normalized),
            ));
        }
        if let Some(decl) = find(self.structs, kind) {
            let ScriptArgument::Record(values) = arg else {
                return Err(fail(format!("Expected a {kind} entry as a JSON object")));
            };
            if let Some(unknown) = values
                .keys()
                .find(|k| !decl.fields.iter().any(|f| &f.name == *k))
            {
                return Err(fail(format!("{kind} has no field {unknown}")));
            }
            let mut fields = Vec::with_capacity(decl.fields.len());
            let mut normalized = BTreeMap::new();
            for field in &decl.fields {
                let value = values
                    .get(&field.name)
                    .or(field.default.as_ref())
                    .ok_or_else(|| fail(format!("Field {} is missing", field.name)))?;
                let (bound, arg) = self
                    .bind(&field.kind, field.min_items, field.max_items, value)
                    .map_err(|d| fail(format!("Field {}: {}", field.name, d.message)))?;
                fields.push(bound);
                normalized.insert(field.name.clone(), arg);
            }
            let names: Arc<[String]> = decl.fields.iter().map(|f| f.name.clone()).collect();
            return Ok((
                RuntimeValue::Record(names, fields),
                ScriptArgument::Record(normalized),
            ));
        }
        self.values += 1;
        if self.values > MAX_INPUT_VALUES {
            return Err(error(
                "script.input-limit",
                format!("Inputs hold at most {MAX_INPUT_VALUES} values"),
            ));
        }
        let bound = value(kind, arg)?;
        let arg = normal(&bound);
        Ok((bound, arg))
    }
}
/// A declared literal default in its normalized argument form.
fn wire(
    kind: &str,
    value: &parser::Literal,
    structs: &[StructMetadata],
) -> Result<ScriptArgument, Diagnostic> {
    use parser::Literal;
    if let Some(item) = item_kind(kind) {
        let Literal::Array(entries) = value else {
            return Err(fail(format!("Default must be a {kind} literal")));
        };
        return Ok(ScriptArgument::List(
            entries
                .iter()
                .map(|entry| wire(item, entry, structs))
                .collect::<Result<_, _>>()?,
        ));
    }
    if find(structs, kind).is_some() {
        return Err(fail(format!(
            "{kind} values have no literal form; a struct field starts at its fields' defaults and an array of structs defaults to []"
        )));
    }
    let arg = match (kind, value) {
        ("string", Literal::Str(s)) => ScriptArgument::Text(s.clone()),
        ("bool", Literal::Bool(v)) => ScriptArgument::Bool(*v),
        ("int", Literal::Int(n)) => ScriptArgument::Text(n.to_string()),
        ("float", Literal::Float(f)) => normal(&RuntimeValue::Float(*f)),
        _ => return Err(fail(format!("Default must be a {kind} literal"))),
    };
    self::value(kind, &arg)?;
    Ok(arg)
}
/// A declared literal default, checked against its kind and limits.
fn default_of(
    kind: &str,
    literal: &parser::Literal,
    min: Option<usize>,
    max: Option<usize>,
    structs: &[StructMetadata],
) -> Result<ScriptArgument, Diagnostic> {
    let arg = wire(kind, literal, structs)?;
    Binder { structs, values: 0 }.bind(kind, min, max, &arg)?;
    Ok(arg)
}
pub(crate) fn metadata(program: &parser::Program) -> Result<ScriptMetadata, Diagnostic> {
    // Each struct may use only structs declared before it, so none can contain itself.
    let mut structs: Vec<StructMetadata> = Vec::new();
    for decl in &program.structs {
        if find(&structs, &decl.name).is_some() {
            return Err(fail(format!("Struct {} is declared twice", decl.name)));
        }
        let mut fields: Vec<FieldMetadata> = Vec::new();
        for field in &decl.fields {
            if fields.iter().any(|f| f.name == field.name) {
                return Err(fail(format!(
                    "{} declares field {} twice",
                    decl.name, field.name
                )));
            }
            let kind = kind_of(&field.ty, &structs)
                .map_err(|d| fail(format!("Field {}.{}: {}", decl.name, field.name, d.message)))?;
            let (min_items, max_items) = bounds_of(field.bounds);
            let default = field
                .default
                .as_ref()
                .map(|v| default_of(&kind, v, min_items, max_items, &structs))
                .transpose()
                .map_err(|d| fail(format!("Field {}.{}: {}", decl.name, field.name, d.message)))?;
            // Without a default an array field starts empty, so an array of scalars with a
            // minimum above zero needs a default that meets it. Arrays of structs have no
            // literal form; their minimum applies where values are bound, and a script-built
            // record starts them empty.
            let scalar_items = item_kind(&kind).is_some_and(scalar);
            if default.is_none() && scalar_items && min_items.is_some_and(|min| min > 0) {
                return Err(fail(format!(
                    "Field {}.{} needs a default with at least {} entries, since it starts empty otherwise",
                    decl.name,
                    field.name,
                    min_items.unwrap_or(0)
                )));
            }
            fields.push(FieldMetadata {
                name: field.name.clone(),
                kind,
                default,
                min_items,
                max_items,
            });
        }
        if fields.is_empty() {
            return Err(fail(format!(
                "Struct {} needs at least one field",
                decl.name
            )));
        }
        structs.push(StructMetadata {
            name: decl.name.clone(),
            fields,
        });
    }
    if let Some(head) = &program.function {
        // A function's inputs are parameters other scripts pass, never form values.
        let inputs = program
            .inputs
            .iter()
            .map(|i| FunctionInputMetadata {
                name: i.name.clone(),
                ty: type_text(&i.ty),
                required: i.default.is_none(),
            })
            .collect::<Vec<_>>();
        let returns = head.returns.as_ref().map(type_text);
        let signature = format!(
            "{}({}){}",
            head.name,
            inputs
                .iter()
                .map(|i| i.ty.as_str())
                .collect::<Vec<_>>()
                .join(","),
            returns
                .as_deref()
                .map_or(String::new(), |r| format!(":{r}"))
        );
        return Ok(ScriptMetadata {
            name: program.name.clone(),
            scope: ScopeKind::Function,
            configure: false,
            inputs: Vec::new(),
            structs: Vec::new(),
            function: Some(FunctionMetadata {
                name: head.name.clone(),
                inputs,
                returns,
            }),
            schema_fingerprint: digest(signature.as_bytes()),
        });
    }
    let inputs = program
        .inputs
        .iter()
        .map(|input| {
            if matches!(input.ty, Type::Struct(_)) {
                return Err(fail(format!(
                    "Input {} holds one struct; declare it as an array of that struct",
                    input.name
                )));
            }
            let kind = kind_of(&input.ty, &structs)
                .map_err(|d| fail(format!("Input {}: {}", input.name, d.message)))?;
            if let Some((owner, field)) = single_struct_field(&kind, &structs) {
                return Err(fail(format!(
                    "Input {} uses {owner}, whose field {field} holds one struct; inputs carry arrays of structs",
                    input.name
                )));
            }
            if depth(&kind, &structs) > MAX_LIST_DEPTH {
                return Err(fail(format!(
                    "Input {} nests lists more than {MAX_LIST_DEPTH} deep",
                    input.name
                )));
            }
            let (min_items, max_items) = bounds_of(input.bounds);
            Ok(InputMetadata {
                name: input.name.clone(),
                required: input.default.is_none(),
                default: input
                    .default
                    .as_ref()
                    .map(|v| default_of(&kind, v, min_items, max_items, &structs))
                    .transpose()
                    .map_err(|d| fail(format!("Input {}: {}", input.name, d.message)))?,
                kind,
                min_items,
                max_items,
            })
        })
        .collect::<Result<Vec<_>, Diagnostic>>()?;
    // Only structs that inputs use are part of the input schema.
    let mut used: Vec<StructMetadata> = Vec::new();
    fn mark(kind: &str, all: &[StructMetadata], used: &mut Vec<StructMetadata>) {
        let base = item_kind(kind).unwrap_or(kind);
        if let Some(decl) = find(all, base) {
            for field in &decl.fields {
                mark(&field.kind, all, used);
            }
            if find(used, base).is_none() {
                used.push(decl.clone());
            }
        }
    }
    for input in &inputs {
        mark(&input.kind, &structs, &mut used);
    }
    // The schema fingerprint is the digest of the typed declarations' JSON encoding.
    let encoded = if used.is_empty() {
        serde_json::to_vec(&inputs)
    } else {
        serde_json::to_vec(&(&inputs, &used))
    }
    .map_err(|e| fail(e.to_string()))?;
    let schema_fingerprint = digest(&encoded);
    Ok(ScriptMetadata {
        name: program.name.clone(),
        scope: match program.scope {
            parser::Scope::File => ScopeKind::File,
            parser::Scope::Block => ScopeKind::Block,
            parser::Scope::Function => ScopeKind::Function,
            parser::Scope::Run => ScopeKind::Run,
        },
        configure: program.configure.is_some(),
        inputs,
        structs: used,
        function: None,
        schema_fingerprint,
    })
}
pub(crate) fn parse_arguments(json: &str) -> Result<ScriptArguments, Diagnostic> {
    if json.len() > 65536 {
        return Err(error("script.input-limit", "Input arguments exceed 64 KiB"));
    }
    struct ArgumentsVisitor;
    impl<'de> serde::de::Visitor<'de> for ArgumentsVisitor {
        type Value = ScriptArguments;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a named input map")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> Result<Self::Value, M::Error> {
            let mut args = BTreeMap::new();
            while let Some((name, value)) = map.next_entry::<String, ScriptArgument>()? {
                if args.contains_key(&name) {
                    return Err(serde::de::Error::custom("Duplicate input argument"));
                }
                if args.len() >= 32 {
                    return Err(serde::de::Error::custom("At most 32 inputs allowed"));
                }
                args.insert(name, value);
            }
            Ok(args)
        }
    }
    let mut deserializer = serde_json::Deserializer::from_str(json);
    let args = serde::Deserializer::deserialize_map(&mut deserializer, ArgumentsVisitor)
        .map_err(|e| fail(e.to_string()))?;
    deserializer.end().map_err(|e| fail(e.to_string()))?;
    if args.len() > 32 {
        return Err(error(
            "script.input-limit",
            "At most 32 input arguments are allowed",
        ));
    }
    Ok(args)
}
/// A form descriptor from JSON text: at most 64 KiB, unknown keys refused.
pub(crate) fn parse_form(json: &str) -> Result<FormDescriptor, Diagnostic> {
    if json.len() > 65536 {
        return Err(error("script.form-limit", "Form descriptor exceeds 64 KiB"));
    }
    serde_json::from_str(json).map_err(|e| form_error(e.to_string()))
}
/// The schema fingerprint of encoded declarations: lowercase SHA-256 hex.
fn digest(bytes: &[u8]) -> String {
    pw_core::encoding::pack_identity("", bytes)
        .sha256
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn input_failure(name: &str, message: impl Into<String>) -> Diagnostic {
    let mut d = fail(message);
    d.input = Some(name.into());
    d
}
pub(crate) fn bind(
    metadata: &ScriptMetadata,
    args: ScriptArguments,
) -> Result<(ScriptArguments, Vec<RuntimeValue>), Diagnostic> {
    for name in args.keys() {
        if !metadata.inputs.iter().any(|i| &i.name == name) {
            return Err(input_failure(name, format!("Unknown input {name}")));
        }
    }
    let mut binder = Binder {
        structs: &metadata.structs,
        values: 0,
    };
    let mut normalized = BTreeMap::new();
    let mut values = Vec::new();
    for input in &metadata.inputs {
        let arg = args
            .get(&input.name)
            .or(input.default.as_ref())
            .ok_or_else(|| {
                input_failure(
                    &input.name,
                    format!("Required input {} is missing", input.name),
                )
            })?;
        let (parsed, arg) = binder
            .bind(&input.kind, input.min_items, input.max_items, arg)
            .map_err(|d| {
                let mut failure =
                    input_failure(&input.name, format!("Input {}: {}", input.name, d.message));
                failure.code = d.code;
                failure
            })?;
        normalized.insert(input.name.clone(), arg);
        values.push(parsed);
    }
    let bytes: usize = normalized
        .iter()
        .map(|(k, a)| k.len() + 4 + argument_bytes(a))
        .sum();
    if bytes > 65536 {
        return Err(error("script.input-limit", "Bound arguments exceed 64 KiB"));
    }
    Ok((normalized, values))
}
fn compare(
    kind: &str,
    a: &ScriptArgument,
    b: &ScriptArgument,
) -> Result<std::cmp::Ordering, Diagnostic> {
    let a = value(kind, a)?;
    let b = value(kind, b)?;
    match kind {
        "int" => Ok(a.integer()?.cmp(&b.integer()?)),
        "float" => a
            .number()?
            .partial_cmp(&b.number()?)
            .ok_or_else(|| fail("Non-finite comparison")),
        _ => Err(fail("Numeric field requires int or float")),
    }
}
fn bounded_text(value: &Option<String>, limit: usize) -> bool {
    value
        .as_ref()
        .is_none_or(|v| v.len() <= limit && !v.chars().any(char::is_control))
}
/// A list's form bounds: within the declared ones, and minimum no more than maximum.
fn check_bounds(
    declared: (Option<usize>, Option<usize>),
    min_items: Option<u32>,
    max_items: Option<u32>,
) -> Result<(), Diagnostic> {
    let (low, high) = (
        declared.0.unwrap_or(0),
        declared.1.unwrap_or(MAX_INPUT_ENTRIES),
    );
    let min = min_items.map_or(low, |v| v as usize);
    let max = max_items.map_or(high, |v| v as usize);
    if min > max || min < low || max > high {
        return Err(form_error(format!(
            "List entry bounds must satisfy {low} <= minItems <= maxItems <= {high}"
        )));
    }
    Ok(())
}
/// A list control against its declared item kind: `entry` for scalar items, `fields` for
/// struct items (every struct field exactly once).
#[allow(clippy::too_many_arguments)]
fn check_list(
    structs: &[StructMetadata],
    item: &str,
    declared: (Option<usize>, Option<usize>),
    min_items: Option<u32>,
    max_items: Option<u32>,
    entry: Option<&FormEntry>,
    fields: Option<&Vec<FormEntry>>,
) -> Result<(), Diagnostic> {
    check_bounds(declared, min_items, max_items)?;
    if let Some(decl) = find(structs, item) {
        if entry.is_some() {
            return Err(form_error(format!(
                "A list of {item} lays out its fields, not an entry"
            )));
        }
        let Some(fields) = fields else {
            return Ok(());
        };
        let mut seen = HashSet::new();
        for control in fields {
            let name = control
                .field
                .as_deref()
                .ok_or_else(|| form_error(format!("Each {item} control names its field")))?;
            let field = decl
                .fields
                .iter()
                .find(|f| f.name == name)
                .ok_or_else(|| form_error(format!("{item} has no field {name}")))?;
            if !seen.insert(name) {
                return Err(form_error(format!("Field {name} appears twice")));
            }
            check_control(
                structs,
                &field.kind,
                (field.min_items, field.max_items),
                control,
            )
            .map_err(|d| form_error(format!("Field {name}: {}", d.message)))?;
        }
        if let Some(missing) = decl.fields.iter().find(|f| !seen.contains(f.name.as_str())) {
            return Err(form_error(format!(
                "The {item} list does not lay out field {}",
                missing.name
            )));
        }
        return Ok(());
    }
    if fields.is_some() {
        return Err(form_error(format!(
            "A list of {item} has one entry control, not fields"
        )));
    }
    if let Some(entry) = entry {
        if entry.field.is_some() {
            return Err(form_error("A list entry control names no field"));
        }
        check_control(structs, item, (None, None), entry)?;
    }
    Ok(())
}
/// One entry control against its kind: a scalar widget, or a nested list.
fn check_control(
    structs: &[StructMetadata],
    kind: &str,
    declared: (Option<usize>, Option<usize>),
    control: &FormEntry,
) -> Result<(), Diagnostic> {
    if !bounded_text(&control.label, 120) || !bounded_text(&control.hint, 1024) {
        return Err(form_error(
            "Entry label or hint exceeds its text limit or contains controls",
        ));
    }
    let list_parts = control.min_items.is_some()
        || control.max_items.is_some()
        || control.entry.is_some()
        || control.fields.is_some();
    match item_kind(kind) {
        Some(item) => {
            if control.widget != "list" {
                return Err(form_error(format!("{kind} needs a list widget")));
            }
            if control.min.is_some()
                || control.max.is_some()
                || control.step.is_some()
                || control.options.is_some()
            {
                return Err(form_error("List constraints belong to its entry control"));
            }
            check_list(
                structs,
                item,
                declared,
                control.min_items,
                control.max_items,
                control.entry.as_deref(),
                control.fields.as_ref(),
            )
        }
        None => {
            if list_parts {
                return Err(form_error("Only list widgets have entries"));
            }
            check_widget(
                kind,
                &control.widget,
                &control.min,
                &control.max,
                &control.step,
                &control.options,
            )
        }
    }
}
/// Checks a form (a JSON descriptor or one derived from an HTML form) against the inputs.
pub(crate) fn check_form(
    metadata: &ScriptMetadata,
    form: &FormDescriptor,
) -> Result<(), Diagnostic> {
    if !matches!(form.version, 1 | 2) || form.fields.len() > 32 {
        return Err(form_error(
            "Expected form version 1 or 2 and at most 32 fields",
        ));
    }
    let mut names = HashSet::new();
    for field in &form.fields {
        let input = metadata
            .inputs
            .iter()
            .find(|i| i.name == field.input)
            .ok_or_else(|| form_error(format!("Unknown form input {}", field.input)))?;
        if !names.insert(&field.input) {
            return Err(form_error("Duplicate input field"));
        }
        if !bounded_text(&field.label, 120)
            || !bounded_text(&field.hint, 1024)
            || !bounded_text(&field.group, 120)
        {
            return Err(form_error(
                "Form label, hint or group exceeds its text limit or contains controls",
            ));
        }
        let list_parts = field.min_items.is_some()
            || field.max_items.is_some()
            || field.entry.is_some()
            || field.fields.is_some();
        match item_kind(&input.kind) {
            Some(item) => {
                if field.widget != "list" {
                    return Err(form_error(format!(
                        "Input {} is {} and needs a list widget",
                        input.name, input.kind
                    )));
                }
                if form.version < 2 {
                    return Err(form_error("List widgets need form version 2"));
                }
                if field.min.is_some()
                    || field.max.is_some()
                    || field.step.is_some()
                    || field.options.is_some()
                {
                    return Err(form_error("List constraints belong to its entry control"));
                }
                check_list(
                    &metadata.structs,
                    item,
                    (input.min_items, input.max_items),
                    field.min_items,
                    field.max_items,
                    field.entry.as_ref(),
                    field.fields.as_ref(),
                )?;
            }
            None => {
                if field.widget == "list" {
                    return Err(form_error(format!(
                        "Widget list is incompatible with {}",
                        input.kind
                    )));
                }
                if list_parts {
                    return Err(form_error("Only list widgets have entries"));
                }
                check_widget(
                    &input.kind,
                    &field.widget,
                    &field.min,
                    &field.max,
                    &field.step,
                    &field.options,
                )?;
            }
        }
    }
    Ok(())
}
/// One control's widget and constraints against a scalar kind.
fn check_widget(
    kind: &str,
    widget: &str,
    min: &Option<String>,
    max: &Option<String>,
    step: &Option<String>,
    options: &Option<Vec<FormOption>>,
) -> Result<(), Diagnostic> {
    if !scalar(kind) {
        return Err(form_error(format!(
            "Widget {widget} is incompatible with {kind}"
        )));
    }
    let numeric = matches!(widget, "integer" | "decimal" | "slider");
    let valid = match widget {
        "text" | "textarea" => kind == "string",
        "integer" => kind == "int",
        "decimal" => kind == "float",
        "slider" => matches!(kind, "int" | "float"),
        "checkbox" => kind == "bool",
        "select" => true,
        _ => false,
    };
    if !valid {
        return Err(form_error(format!(
            "Widget {widget} is incompatible with {kind}"
        )));
    }
    if !numeric && (min.is_some() || max.is_some() || step.is_some()) {
        return Err(form_error("Numeric constraints require a numeric widget"));
    }
    for n in [min, max, step].into_iter().flatten() {
        value(kind, &ScriptArgument::Text(n.clone()))?;
    }
    if let (Some(min), Some(max)) = (min, max) {
        if compare(
            kind,
            &ScriptArgument::Text(min.clone()),
            &ScriptArgument::Text(max.clone()),
        )?
        .is_gt()
        {
            return Err(form_error("Minimum exceeds maximum"));
        }
    }
    if let Some(step) = step {
        if !compare(
            kind,
            &ScriptArgument::Text(step.clone()),
            &ScriptArgument::Text("0".into()),
        )?
        .is_gt()
        {
            return Err(form_error("Step must be positive"));
        }
    }
    if widget == "slider" && (min.is_none() || max.is_none()) {
        return Err(form_error("Sliders require explicit minimum and maximum"));
    }
    if widget == "select" {
        let options = options
            .as_ref()
            .ok_or_else(|| form_error("Select requires options"))?;
        if options.is_empty() || options.len() > 256 {
            return Err(form_error("Select requires 1..256 options"));
        }
        let mut seen = HashSet::new();
        for option in options {
            if option.label.is_empty() || !bounded_text(&Some(option.label.clone()), 120) {
                return Err(form_error("Option label exceeds its text limit"));
            }
            let v = value(kind, &option.value)?;
            if !seen.insert(format!("{v:?}")) {
                return Err(form_error("Duplicate option value"));
            }
        }
    } else if options.is_some() {
        return Err(form_error("Only select widgets may declare options"));
    }
    Ok(())
}
/// One value against its control's minimum, maximum and options; the failure is the
/// rest of a sentence about the input.
fn check_value(
    kind: &str,
    current: &ScriptArgument,
    min: &Option<String>,
    max: &Option<String>,
    options: &Option<Vec<FormOption>>,
) -> Result<(), String> {
    if let Some(min) = min {
        if compare(kind, current, &ScriptArgument::Text(min.clone()))
            .map_err(|d| d.message)?
            .is_lt()
        {
            return Err("is below its form minimum".into());
        }
    }
    if let Some(max) = max {
        if compare(kind, current, &ScriptArgument::Text(max.clone()))
            .map_err(|d| d.message)?
            .is_gt()
        {
            return Err("exceeds its form maximum".into());
        }
    }
    if let Some(options) = options {
        let current = value(kind, current).map_err(|d| d.message)?;
        if !options
            .iter()
            .any(|o| value(kind, &o.value).is_ok_and(|v| v == current))
        {
            return Err("is not one of the declared options".into());
        }
    }
    Ok(())
}
/// A list's bound values against its form: entry counts, then each entry's controls.
fn check_list_values(
    structs: &[StructMetadata],
    item: &str,
    min_items: Option<u32>,
    max_items: Option<u32>,
    entry: Option<&FormEntry>,
    fields: Option<&Vec<FormEntry>>,
    entries: &[ScriptArgument],
) -> Result<(), String> {
    let min = min_items.unwrap_or(0) as usize;
    if entries.len() < min {
        return Err(format!("needs at least {min} entries"));
    }
    if let Some(max) = max_items {
        if entries.len() > max as usize {
            return Err(format!("allows at most {max} entries"));
        }
    }
    for (index, current) in entries.iter().enumerate() {
        let at = |m: String| format!("entry {} {m}", index + 1);
        if find(structs, item).is_some() {
            let (Some(fields), ScriptArgument::Record(values)) = (fields, current) else {
                continue;
            };
            let decl = find(structs, item).unwrap();
            for control in fields {
                let name = control.field.as_deref().unwrap_or_default();
                let (Some(field), Some(value)) = (
                    decl.fields.iter().find(|f| f.name == name),
                    values.get(name).or_else(|| {
                        decl.fields
                            .iter()
                            .find(|f| f.name == name)
                            .and_then(|f| f.default.as_ref())
                    }),
                ) else {
                    continue;
                };
                check_control_value(structs, &field.kind, control, value)
                    .map_err(|m| at(format!("field {name} {m}")))?;
            }
        } else if let Some(entry) = entry {
            check_control_value(structs, item, entry, current).map_err(at)?;
        }
    }
    Ok(())
}
fn check_control_value(
    structs: &[StructMetadata],
    kind: &str,
    control: &FormEntry,
    value: &ScriptArgument,
) -> Result<(), String> {
    match (item_kind(kind), value) {
        (Some(item), ScriptArgument::List(entries)) => check_list_values(
            structs,
            item,
            control.min_items,
            control.max_items,
            control.entry.as_deref(),
            control.fields.as_ref(),
            entries,
        ),
        (Some(_), _) => Ok(()),
        (None, _) => check_value(kind, value, &control.min, &control.max, &control.options),
    }
}
pub(crate) fn check_form_values(
    metadata: &ScriptMetadata,
    form: &FormDescriptor,
    args: &ScriptArguments,
) -> Result<(), Diagnostic> {
    for field in &form.fields {
        let input = metadata
            .inputs
            .iter()
            .find(|i| i.name == field.input)
            .unwrap();
        let current = &args[&input.name];
        let name = &input.name;
        match (item_kind(&input.kind), current) {
            (Some(item), ScriptArgument::List(entries)) => check_list_values(
                &metadata.structs,
                item,
                field.min_items,
                field.max_items,
                field.entry.as_ref(),
                field.fields.as_ref(),
                entries,
            )
            .map_err(|m| input_failure(name, format!("Input {name} {m}")))?,
            _ => check_value(&input.kind, current, &field.min, &field.max, &field.options)
                .map_err(|m| input_failure(name, format!("Input {name} {m}")))?,
        }
    }
    Ok(())
}

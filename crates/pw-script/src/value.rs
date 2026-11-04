//! Script values (Nif Kit `RuntimeValue`, `script_values.rs`): scalars, arrays, `json`,
//! structs and handles. Their text form for `report` and `toString` is their serialization.
use std::sync::Arc;

use serde::ser::{Error as _, SerializeMap};
use serde::{Serialize, Serializer};
use serde_json::Value as Json;

use crate::{error, Diagnostic};

/// A script value. Block handles are block ids in the run's candidate; `File` is the one file
/// a run works on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RuntimeValue {
    /// `null`: the `null` literal in untyped positions.
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Block(String),
    File,
    Array(Vec<RuntimeValue>),
    /// A script `json` value and its compact text size, kept for storage limits.
    Json(Arc<Json>, usize),
    /// A struct value: field names (shared with its declaration) and values, in order.
    Record(Arc<[String]>, Vec<RuntimeValue>),
}

pub(crate) fn runtime_error(msg: impl Into<String>) -> Diagnostic {
    error("script.runtime", msg)
}

impl RuntimeValue {
    /// A host's JSON argument as a value of `ty`, if it is one.
    pub(crate) fn of_argument(value: &Json, ty: &crate::parser::Type) -> Option<RuntimeValue> {
        use crate::parser::Type;
        Some(match (ty, value) {
            (Type::Int, Json::Number(n)) => RuntimeValue::Int(n.as_i64()?),
            (Type::Float, Json::Number(n)) => RuntimeValue::Float(n.as_f64()?),
            (Type::Bool, Json::Bool(b)) => RuntimeValue::Bool(*b),
            (Type::String, Json::String(s)) => RuntimeValue::Str(s.clone()),
            (Type::Json, v) => crate::functions::json_value(v.clone()).ok()?,
            (Type::Array(item), Json::Array(items)) => RuntimeValue::Array(
                items
                    .iter()
                    .map(|v| RuntimeValue::of_argument(v, item))
                    .collect::<Option<_>>()?,
            ),
            _ => return None,
        })
    }
    /// Storage size for the script's memory limits: text by its bytes, other scalars by
    /// their fixed size.
    pub(crate) fn bytes(&self) -> usize {
        match self {
            Self::Null | Self::Bool(_) | Self::File => 1,
            Self::Int(_) | Self::Float(_) => 8,
            Self::Str(s) | Self::Block(s) => s.len(),
            Self::Json(_, bytes) => *bytes,
            Self::Record(names, values) => values
                .iter()
                .zip(names.iter())
                .fold(0usize, |total, (v, n)| {
                    total.saturating_add(v.bytes()).saturating_add(n.len() + 16)
                }),
            Self::Array(a) => a.iter().fold(0usize, |total, v| {
                total.saturating_add(v.bytes()).saturating_add(32)
            }),
        }
    }
    pub(crate) fn boolean(&self) -> Result<bool, Diagnostic> {
        match self {
            Self::Bool(v) => Ok(*v),
            _ => Err(error("script.type", "Expected bool")),
        }
    }
    pub(crate) fn integer(&self) -> Result<i64, Diagnostic> {
        match self {
            Self::Int(v) => Ok(*v),
            _ => Err(error("script.type", "Expected int")),
        }
    }
    /// A number where floats are expected; ints are accepted.
    pub(crate) fn number(&self) -> Result<f64, Diagnostic> {
        match self {
            Self::Int(v) => Ok(*v as f64),
            Self::Float(v) => Ok(*v),
            _ => Err(runtime_error("Expected float")),
        }
    }
    /// Text: a string, or a block handle's id.
    pub(crate) fn text(&self) -> Result<&str, Diagnostic> {
        match self {
            Self::Str(s) | Self::Block(s) => Ok(s),
            _ => Err(runtime_error("Expected string")),
        }
    }
    /// A block handle's id.
    pub(crate) fn block(&self) -> Result<&str, Diagnostic> {
        match self {
            Self::Block(id) => Ok(id),
            _ => Err(runtime_error("Expected a block")),
        }
    }
    /// A source literal as a script value. The compiler refuses `Big` before evaluation.
    pub(crate) fn from_literal(literal: crate::parser::Literal) -> Self {
        use crate::parser::Literal;
        match literal {
            Literal::Null => Self::Null,
            Literal::Bool(b) => Self::Bool(b),
            Literal::Int(i) => Self::Int(i),
            Literal::Big(u) => Self::Float(u as f64),
            Literal::Float(f) => Self::Float(f),
            Literal::Str(s) => Self::Str(s),
            Literal::Array(items) => {
                Self::Array(items.into_iter().map(Self::from_literal).collect())
            }
        }
    }
    /// The value as JSON: what `SetField` stores and registered functions receive. Block
    /// handles become their ids; floats must be finite (they always are in a script).
    pub(crate) fn to_json(&self) -> Result<Json, Diagnostic> {
        serde_json::to_value(self).map_err(|e| runtime_error(e.to_string()))
    }
    /// Renames every handle to block `from` held inside this value (after `Rename`).
    pub(crate) fn retarget(&mut self, from: &str, to: &str) {
        match self {
            Self::Block(id) if id == from => *id = to.to_owned(),
            Self::Array(items) | Self::Record(_, items) => {
                for item in items {
                    item.retarget(from, to);
                }
            }
            _ => {}
        }
    }
}

impl Serialize for RuntimeValue {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Null => s.serialize_unit(),
            Self::Bool(b) => s.serialize_bool(*b),
            Self::Int(i) => s.serialize_i64(*i),
            Self::Float(f) => s.serialize_f64(*f),
            Self::Str(text) | Self::Block(text) => s.serialize_str(text),
            Self::Array(items) => s.collect_seq(items),
            Self::Json(v, _) => v.serialize(s),
            Self::Record(names, values) => {
                // Field names sorted, as every serialized object is.
                let mut order: Vec<usize> = (0..names.len()).collect();
                order.sort_by(|a, b| names[*a].cmp(&names[*b]));
                let mut map = s.serialize_map(Some(order.len()))?;
                for i in order {
                    map.serialize_entry(&names[i], &values[i])?;
                }
                map.end()
            }
            Self::File => Err(S::Error::custom("A file handle has no value form")),
        }
    }
}

//! Built-in script functions (Nif Kit `script_functions.rs`): strings, numbers, conversion,
//! arrays and `json`. Pure and bounded; documents are reached through handles instead.
use std::sync::Arc;

use serde_json::Value;

use crate::parser::Type;
use crate::value::RuntimeValue;
use crate::{error, Diagnostic};

const MAX_TEXT_BYTES: usize = 1024 * 1024;
const MAX_ITEMS: usize = 10000;

fn failure(msg: impl Into<String>) -> Diagnostic {
    error("script.type", msg)
}
fn runtime(msg: impl Into<String>) -> Diagnostic {
    error("script.runtime", msg)
}
fn numeric(ty: &Type) -> bool {
    matches!(ty, Type::Int | Type::Float)
}
fn scalar(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Int | Type::Float | Type::Bool | Type::String | Type::Block
    )
}
fn expect(name: &str, args: &[Type], count: usize) -> Result<(), Diagnostic> {
    if args.len() != count {
        return Err(failure(format!(
            "{name} takes {count} argument{}",
            if count == 1 { "" } else { "s" }
        )));
    }
    Ok(())
}
fn check(
    name: &str,
    args: &[Type],
    wanted: &[fn(&Type) -> bool],
    what: &str,
) -> Result<(), Diagnostic> {
    expect(name, args, wanted.len())?;
    if args.iter().zip(wanted).any(|(ty, ok)| !ok(ty)) {
        return Err(failure(format!("{name} expects {what}")));
    }
    Ok(())
}
fn is_string(ty: &Type) -> bool {
    *ty == Type::String
}
fn is_int(ty: &Type) -> bool {
    *ty == Type::Int
}

/// Names of the built-in functions, for diagnostics and reserved words.
pub(crate) const NAMES: &[&str] = &[
    "length",
    "lower",
    "upper",
    "trim",
    "contains",
    "startsWith",
    "endsWith",
    "indexOf",
    "substring",
    "replace",
    "split",
    "join",
    "abs",
    "min",
    "max",
    "floor",
    "ceil",
    "round",
    "sqrt",
    "sin",
    "cos",
    "tan",
    "asin",
    "acos",
    "atan",
    "atan2",
    "degrees",
    "radians",
    "toInt",
    "toFloat",
    "toString",
    "toHex",
    "toFixed",
    "range",
    "append",
    "sort",
    "report",
    "print",
    "warn",
    "error",
    "pass",
    "emit",
    "fail",
    "toJson",
    "jsonQuote",
];

/// Nif Script functions PatchScript does not carry over (yet): math, animation transfer,
/// outputs and Jev. A call to one is diagnosed by name.
pub(crate) const NOT_CARRIED: &[&str] = &[
    "vec3",
    "quat",
    "transform",
    "dot",
    "cross",
    "normalize",
    "inverse",
    "rotate",
    "slerp",
    "quatFromEuler",
    "eulerFromQuat",
    "quatFromMatrix",
    "matrixFromQuat",
    "compose",
    "apply",
    "frameRotation",
    "skeletonOf",
    "boneNames",
    "boneParent",
    "boneRest",
    "hasBone",
    "boneWorld",
    "attachSkeleton",
    "addBone",
    "setBoneRest",
    "clipOf",
    "clipTracks",
    "clipSpan",
    "clipEvents",
    "worldPoses",
    "poseFrames",
    "poseTime",
    "poseWorld",
    "measureTransfer",
    "metricsPassed",
    "metricsValue",
    "applyTransferPlan",
    "rigOf",
    "rigMatch",
    "rigBones",
    "rigPart",
    "rigBone",
    "jev",
];

fn is_json(ty: &Type) -> bool {
    *ty == Type::Json
}

/// Accessors on a `json` receiver, compiled as `json.<Name>(receiver, path)`.
fn json_accessor(name: &str, args: &[Type]) -> Result<Type, Diagnostic> {
    let accessor = name.trim_start_matches("json.");
    let returns = match accessor {
        "Has" => Type::Bool,
        "Type" | "GetString" => Type::String,
        "Get" => Type::Json,
        "GetFloat" => Type::Float,
        "GetInt" | "Count" => Type::Int,
        "GetBool" => Type::Bool,
        "Keys" => Type::Array(Box::new(Type::String)),
        _ => {
            return Err(error(
                "script.unknown-function",
                format!("json has no accessor {accessor}"),
            ))
        }
    };
    if args.len() != 2 || !is_string(&args[1]) {
        return Err(failure(format!(
            "json {accessor} takes one JSON Pointer path string"
        )));
    }
    Ok(returns)
}

/// The result type of a call, checking argument types. Ints are accepted where floats
/// are expected.
pub(crate) fn signature(name: &str, args: &[Type]) -> Result<Type, Diagnostic> {
    if NOT_CARRIED.contains(&name) {
        return Err(error(
            "script.unsupported",
            format!("{name} is a Nif Script function PatchScript does not carry over (math, animation and Jev are not part of it)"),
        ));
    }
    let float_like = |ty: &Type| numeric(ty);
    Ok(match name {
        "length" => {
            expect(name, args, 1)?;
            if !matches!(args[0], Type::String | Type::Array(_)) {
                return Err(failure("length expects a string or an array"));
            }
            Type::Int
        }
        "lower" | "upper" | "trim" => {
            check(name, args, &[is_string], "a string")?;
            Type::String
        }
        "contains" | "startsWith" | "endsWith" => {
            check(name, args, &[is_string, is_string], "two strings")?;
            Type::Bool
        }
        "indexOf" => {
            check(name, args, &[is_string, is_string], "two strings")?;
            Type::Int
        }
        "substring" => {
            check(
                name,
                args,
                &[is_string, is_int, is_int],
                "a string, a start and a count",
            )?;
            Type::String
        }
        "replace" => {
            check(
                name,
                args,
                &[is_string, is_string, is_string],
                "three strings",
            )?;
            Type::String
        }
        "split" => {
            check(
                name,
                args,
                &[is_string, is_string],
                "a string and a separator",
            )?;
            Type::Array(Box::new(Type::String))
        }
        "join" => {
            expect(name, args, 2)?;
            if args[0] != Type::Array(Box::new(Type::String)) || args[1] != Type::String {
                return Err(failure("join expects array<string> and a separator"));
            }
            Type::String
        }
        "abs" => {
            check(name, args, &[numeric], "an int or float")?;
            args[0].clone()
        }
        "min" | "max" => {
            check(name, args, &[numeric, numeric], "two numbers")?;
            if args[0] == Type::Int && args[1] == Type::Int {
                Type::Int
            } else {
                Type::Float
            }
        }
        "floor" | "ceil" | "round" | "sqrt" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan"
        | "degrees" | "radians" => {
            check(name, args, &[float_like], "a number")?;
            Type::Float
        }
        "atan2" => {
            check(name, args, &[float_like, float_like], "two numbers")?;
            Type::Float
        }
        "toInt" => {
            check(
                name,
                args,
                &[|t: &Type| matches!(t, Type::Int | Type::Float | Type::String | Type::Bool)],
                "a number, string or bool",
            )?;
            Type::Int
        }
        "toFloat" => {
            check(
                name,
                args,
                &[|t: &Type| matches!(t, Type::Int | Type::Float | Type::String)],
                "a number or string",
            )?;
            Type::Float
        }
        "toString" => {
            check(
                name,
                args,
                &[|t: &Type| scalar(t) || is_json(t) || matches!(t, Type::Struct(_))],
                "a scalar, json or struct value",
            )?;
            Type::String
        }
        "toJson" => {
            check(name, args, &[is_string], "JSON text")?;
            Type::Json
        }
        "jsonQuote" => {
            check(name, args, &[is_string], "a string")?;
            Type::String
        }
        _ if name.starts_with("json.") => json_accessor(name, args)?,
        "toHex" => {
            check(name, args, &[is_int], "an int")?;
            Type::String
        }
        "toFixed" => {
            check(
                name,
                args,
                &[float_like, is_int],
                "a number and a digit count",
            )?;
            Type::String
        }
        "range" => {
            check(name, args, &[is_int], "a count")?;
            Type::Array(Box::new(Type::Int))
        }
        "append" => {
            expect(name, args, 2)?;
            match &args[0] {
                Type::Array(item) if **item == args[1] => args[0].clone(),
                _ => {
                    return Err(failure(
                        "append expects an array and a value of its item type",
                    ))
                }
            }
        }
        "sort" => {
            expect(name, args, 1)?;
            if args[0] != Type::Array(Box::new(Type::Int))
                && args[0] != Type::Array(Box::new(Type::String))
            {
                return Err(failure("sort expects array<int> or array<string>"));
            }
            args[0].clone()
        }
        "report" | "print" | "warn" | "error" | "emit" => {
            return Err(failure(format!("{name} is a statement: {name}(value)")))
        }
        "pass" => return Err(failure("pass is a statement: pass()")),
        "fail" => return Err(failure("fail is a statement: fail(message)")),
        _ => {
            return Err(error(
                "script.unknown-function",
                format!("Function {name} is not defined"),
            ))
        }
    })
}

fn text(value: &RuntimeValue) -> Result<&str, Diagnostic> {
    value.text()
}
fn number(value: &RuntimeValue) -> Result<f64, Diagnostic> {
    match value {
        RuntimeValue::Int(_) | RuntimeValue::Float(_) => value.number(),
        _ => Err(runtime("Expected number")),
    }
}
fn int(value: &RuntimeValue) -> Result<i64, Diagnostic> {
    value.integer()
}
fn string_value(s: String) -> Result<RuntimeValue, Diagnostic> {
    if s.len() > MAX_TEXT_BYTES {
        return Err(error("script.limit", "String exceeds 1 MiB"));
    }
    Ok(RuntimeValue::Str(s))
}
fn float_value(v: f64) -> Result<RuntimeValue, Diagnostic> {
    if !v.is_finite() {
        return Err(runtime("Floating-point result must be finite"));
    }
    Ok(RuntimeValue::Float(v))
}
/// Text form used by toString and report. Struct values are written as compact JSON text
/// with sorted keys: the documented text form.
pub(crate) fn display(value: &RuntimeValue) -> Result<String, Diagnostic> {
    Ok(match value {
        RuntimeValue::Str(s) | RuntimeValue::Block(s) => s.clone(),
        RuntimeValue::Bool(b) => b.to_string(),
        RuntimeValue::Int(i) => i.to_string(),
        // Always show floats as floats, without spurious digits.
        RuntimeValue::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{f:.1}"),
        RuntimeValue::Float(f) => format!("{f}"),
        RuntimeValue::Json(v, _) => v.to_string(),
        RuntimeValue::Record(..) => text_form(value)?,
        RuntimeValue::Array(items) => {
            let parts = items.iter().map(display).collect::<Result<Vec<_>, _>>()?;
            format!("[{}]", parts.join(", "))
        }
        RuntimeValue::Null | RuntimeValue::File => return Err(runtime("Value has no text form")),
    })
}
fn text_form(value: &RuntimeValue) -> Result<String, Diagnostic> {
    serde_json::to_string(value).map_err(|e| runtime(e.to_string()))
}
/// A `json` value, at most 1 MiB of compact text (registered function results too).
pub(crate) fn json_value(value: Value) -> Result<RuntimeValue, Diagnostic> {
    let bytes = value.to_string().len();
    if bytes > MAX_TEXT_BYTES {
        return Err(error("script.limit", "JSON value exceeds 1 MiB"));
    }
    Ok(RuntimeValue::Json(Arc::new(value), bytes))
}
fn json_type(value: Option<&Value>) -> &'static str {
    match value {
        None => "missing",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "bool",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}
/// A `json` accessor. Paths are JSON Pointers (RFC 6901): empty, or starting with `/`.
fn json_call(accessor: &str, a: &[RuntimeValue]) -> Result<RuntimeValue, Diagnostic> {
    let RuntimeValue::Json(root, _) = &a[0] else {
        return Err(runtime("Expected a json value"));
    };
    let path = text(&a[1])?;
    if !path.is_empty() && !path.starts_with('/') {
        return Err(runtime(format!(
            "JSON Pointer {path:?} must be empty or start with /"
        )));
    }
    let found = root.pointer(path);
    let at = || found.ok_or_else(|| runtime(format!("json has no value at {path:?}")));
    let wrong = |wanted: &str| {
        runtime(format!(
            "json value at {path:?} is {}, not {wanted}",
            json_type(found)
        ))
    };
    match accessor {
        "Has" => Ok(RuntimeValue::Bool(found.is_some())),
        "Type" => Ok(RuntimeValue::Str(json_type(found).into())),
        "Get" => json_value(at()?.clone()),
        "GetString" => match at()? {
            Value::String(s) => string_value(s.clone()),
            _ => Err(wrong("a string")),
        },
        "GetBool" => match at()? {
            Value::Bool(b) => Ok(RuntimeValue::Bool(*b)),
            _ => Err(wrong("a bool")),
        },
        "GetFloat" => match at()? {
            Value::Number(n) => float_value(n.as_f64().ok_or_else(|| wrong("a float"))?),
            _ => Err(wrong("a number")),
        },
        "GetInt" => match at()? {
            Value::Number(n) => {
                let i = n.as_i64().or_else(|| {
                    n.as_f64()
                        .filter(|f| f.fract() == 0.0 && (-9.2e18..9.2e18).contains(f))
                        .map(|f| f as i64)
                });
                Ok(RuntimeValue::Int(i.ok_or_else(|| {
                    runtime(format!(
                        "json number at {path:?} is not an integer in the int range"
                    ))
                })?))
            }
            _ => Err(wrong("a number")),
        },
        "Count" => match at()? {
            Value::Array(items) => Ok(RuntimeValue::Int(items.len() as i64)),
            Value::Object(map) => Ok(RuntimeValue::Int(map.len() as i64)),
            _ => Err(wrong("an array or object")),
        },
        "Keys" => match at()? {
            Value::Object(map) => {
                if map.len() > MAX_ITEMS {
                    return Err(error("script.limit", "Keys result exceeds 10000 items"));
                }
                Ok(RuntimeValue::Array(
                    map.keys().map(|k| RuntimeValue::Str(k.clone())).collect(),
                ))
            }
            _ => Err(wrong("an object")),
        },
        _ => Err(error(
            "script.unknown-function",
            format!("json has no accessor {accessor}"),
        )),
    }
}
fn char_slice(s: &str, start: i64, count: i64) -> Result<String, Diagnostic> {
    let total = s.chars().count() as i64;
    if start < 0 || count < 0 || start > total || count > total - start {
        return Err(runtime(format!(
            "substring({start}, {count}) is outside a {total}-character string"
        )));
    }
    Ok(s.chars()
        .skip(start as usize)
        .take(count as usize)
        .collect())
}

/// `append(array, value)`: the array with one more entry (arrays are values).
fn append(mut args: Vec<RuntimeValue>) -> Result<RuntimeValue, Diagnostic> {
    let value = args.pop().unwrap();
    let Some(RuntimeValue::Array(mut items)) = args.pop() else {
        return Err(runtime("append expects an array"));
    };
    if items.len() >= MAX_ITEMS {
        return Err(runtime("Arrays hold at most 10000 entries"));
    }
    items.push(value);
    Ok(RuntimeValue::Array(items))
}
pub(crate) fn call(name: &str, args: Vec<RuntimeValue>) -> Result<RuntimeValue, Diagnostic> {
    if name == "append" {
        return append(args);
    }
    if name == "sort" {
        let Some(RuntimeValue::Array(items)) = args.into_iter().next() else {
            return Err(runtime("sort expects an array"));
        };
        if items.len() > MAX_ITEMS {
            return Err(error("script.limit", "Arrays hold at most 10000 entries"));
        }
        // Stable numeric or Unicode scalar order, with no document side effects.
        return if items
            .first()
            .is_some_and(|v| matches!(v, RuntimeValue::Str(_)))
        {
            let mut values = items
                .iter()
                .map(|v| v.text().map(str::to_owned))
                .collect::<Result<Vec<_>, _>>()?;
            values.sort();
            Ok(RuntimeValue::Array(
                values.into_iter().map(RuntimeValue::Str).collect(),
            ))
        } else {
            let mut values = items
                .iter()
                .map(RuntimeValue::integer)
                .collect::<Result<Vec<_>, _>>()?;
            values.sort();
            Ok(RuntimeValue::Array(
                values.into_iter().map(RuntimeValue::Int).collect(),
            ))
        };
    }
    let a = &args;
    match name {
        "length" => Ok(RuntimeValue::Int(match &a[0] {
            RuntimeValue::Array(items) => items.len() as i64,
            other => text(other)?.chars().count() as i64,
        })),
        "lower" => string_value(text(&a[0])?.to_lowercase()),
        "upper" => string_value(text(&a[0])?.to_uppercase()),
        "trim" => string_value(text(&a[0])?.trim().to_string()),
        "contains" => Ok(RuntimeValue::Bool(text(&a[0])?.contains(text(&a[1])?))),
        "startsWith" => Ok(RuntimeValue::Bool(text(&a[0])?.starts_with(text(&a[1])?))),
        "endsWith" => Ok(RuntimeValue::Bool(text(&a[0])?.ends_with(text(&a[1])?))),
        "indexOf" => {
            let (s, needle) = (text(&a[0])?, text(&a[1])?);
            Ok(RuntimeValue::Int(
                s.find(needle)
                    .map_or(-1, |byte| s[..byte].chars().count() as i64),
            ))
        }
        "substring" => string_value(char_slice(text(&a[0])?, int(&a[1])?, int(&a[2])?)?),
        "replace" => {
            let (s, search, replacement) = (text(&a[0])?, text(&a[1])?, text(&a[2])?);
            if search.is_empty() {
                return Err(runtime("replace needs a non-empty search string"));
            }
            let count = s.matches(search).count();
            if s.len() - count * search.len() + count * replacement.len() > MAX_TEXT_BYTES {
                return Err(error("script.limit", "String exceeds 1 MiB"));
            }
            string_value(s.replace(search, replacement))
        }
        "split" => {
            let (s, separator) = (text(&a[0])?, text(&a[1])?);
            if separator.is_empty() {
                return Err(runtime("split needs a non-empty separator"));
            }
            let parts: Vec<_> = s.split(separator).collect();
            if parts.len() > MAX_ITEMS {
                return Err(error("script.limit", "split result exceeds 10000 items"));
            }
            Ok(RuntimeValue::Array(
                parts
                    .into_iter()
                    .map(|p| RuntimeValue::Str(p.to_owned()))
                    .collect(),
            ))
        }
        "join" => {
            let RuntimeValue::Array(items) = &a[0] else {
                return Err(runtime("Expected array"));
            };
            let parts = items.iter().map(text).collect::<Result<Vec<_>, _>>()?;
            string_value(parts.join(text(&a[1])?))
        }
        "abs" => match &a[0] {
            RuntimeValue::Int(v) => Ok(RuntimeValue::Int(
                v.checked_abs()
                    .ok_or_else(|| runtime("Integer overflow in abs"))?,
            )),
            other => float_value(number(other)?.abs()),
        },
        "min" | "max" => {
            let pick_min = name == "min";
            if a.iter().all(|v| matches!(v, RuntimeValue::Int(_))) {
                let (x, y) = (int(&a[0])?, int(&a[1])?);
                Ok(RuntimeValue::Int(if pick_min {
                    x.min(y)
                } else {
                    x.max(y)
                }))
            } else {
                let (x, y) = (number(&a[0])?, number(&a[1])?);
                float_value(if pick_min { x.min(y) } else { x.max(y) })
            }
        }
        "floor" => float_value(number(&a[0])?.floor()),
        "ceil" => float_value(number(&a[0])?.ceil()),
        "round" => float_value(number(&a[0])?.round()),
        "sqrt" => {
            let x = number(&a[0])?;
            if x < 0.0 {
                return Err(runtime("sqrt of a negative number"));
            }
            float_value(x.sqrt())
        }
        // `libm`, not the platform's library: the same bits on Windows and Linux.
        "sin" => float_value(libm::sin(number(&a[0])?)),
        "cos" => float_value(libm::cos(number(&a[0])?)),
        "tan" => float_value(libm::tan(number(&a[0])?)),
        "asin" | "acos" => {
            let x = number(&a[0])?;
            if !(-1.0..=1.0).contains(&x) {
                return Err(runtime(format!("{name} needs a value between -1 and 1")));
            }
            float_value(if name == "asin" {
                libm::asin(x)
            } else {
                libm::acos(x)
            })
        }
        "atan" => float_value(libm::atan(number(&a[0])?)),
        "atan2" => float_value(libm::atan2(number(&a[0])?, number(&a[1])?)),
        "degrees" => float_value(number(&a[0])?.to_degrees()),
        "radians" => float_value(number(&a[0])?.to_radians()),
        "toInt" => Ok(RuntimeValue::Int(match &a[0] {
            RuntimeValue::Bool(b) => i64::from(*b),
            RuntimeValue::Str(s) => {
                let s = s.trim();
                let parsed = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                    Some(hex) => i64::from_str_radix(hex, 16),
                    None => s.parse::<i64>(),
                };
                parsed.map_err(|_| runtime(format!("toInt cannot read {s:?}")))?
            }
            RuntimeValue::Int(v) => *v,
            other => {
                let f = number(other)?.trunc();
                if !(-9.223_372_036_854_776e18..9.223_372_036_854_776e18).contains(&f) {
                    return Err(runtime("toInt value is outside the int range"));
                }
                f as i64
            }
        })),
        "toFloat" => match &a[0] {
            RuntimeValue::Str(s) => float_value(
                s.trim()
                    .parse::<f64>()
                    .map_err(|_| runtime(format!("toFloat cannot read {s:?}")))?,
            ),
            other => float_value(number(other)?),
        },
        "toString" => string_value(display(&a[0])?),
        "toHex" => string_value(format!("0x{:X}", int(&a[0])?)),
        "toFixed" => {
            let digits = int(&a[1])?;
            if !(0..=10).contains(&digits) {
                return Err(runtime("toFixed digits must be 0..10"));
            }
            let text = format!("{:.*}", digits as usize, number(&a[0])?);
            // Never show a negative zero.
            let zero = text
                .trim_start_matches('-')
                .chars()
                .all(|c| c == '0' || c == '.');
            string_value(if zero {
                text.trim_start_matches('-').to_string()
            } else {
                text
            })
        }
        "range" => {
            let count = int(&a[0])?;
            if !(0..=MAX_ITEMS as i64).contains(&count) {
                return Err(runtime("range count must be 0..10000"));
            }
            Ok(RuntimeValue::Array(
                (0..count).map(RuntimeValue::Int).collect(),
            ))
        }
        "toJson" => {
            let parsed: Value = serde_json::from_str(text(&a[0])?)
                .map_err(|e| runtime(format!("toJson cannot read the text: {e}")))?;
            json_value(parsed)
        }
        "jsonQuote" => {
            string_value(serde_json::to_string(text(&a[0])?).map_err(|e| runtime(e.to_string()))?)
        }
        _ if name.starts_with("json.") => json_call(name.trim_start_matches("json."), a),
        _ => Err(error(
            "script.unknown-function",
            format!("Function {name} is not defined"),
        )),
    }
}

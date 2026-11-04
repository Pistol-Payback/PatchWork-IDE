//! Real envelopes against `schemas/cli-envelope.schema.json`: `check` and `session plan` on
//! PatchWork's own architecture. A small validator for the schema features the envelope uses
//! (`type`, `enum`, `required`, `properties`, `additionalProperties: false`, `items`, `anyOf`,
//! `minimum`), so an unknown the schema requires can never silently disappear from the output.
mod common;

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn type_ok(t: &str, v: &Value) -> bool {
    match t {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        _ => false,
    }
}

/// Errors of `v` against `schema`, at `at`.
fn validate(schema: &Value, v: &Value, at: &str, errors: &mut Vec<String>) {
    if let Some(any) = schema.get("anyOf").and_then(Value::as_array) {
        let ok = any.iter().any(|s| {
            let mut e = Vec::new();
            validate(s, v, at, &mut e);
            e.is_empty()
        });
        if !ok {
            errors.push(format!("{at}: matches no `anyOf` branch"));
        }
        return;
    }
    if let Some(t) = schema.get("type").and_then(Value::as_str) {
        if !type_ok(t, v) {
            errors.push(format!("{at}: expected {t}, got {v}"));
            return;
        }
    }
    if let Some(options) = schema.get("enum").and_then(Value::as_array) {
        if !options.contains(v) {
            errors.push(format!("{at}: {v} is not one of {options:?}"));
        }
    }
    if let (Some(min), Some(n)) = (schema.get("minimum").and_then(Value::as_f64), v.as_f64()) {
        if n < min {
            errors.push(format!("{at}: {n} < {min}"));
        }
    }
    if let Some(obj) = v.as_object() {
        for r in schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !obj.contains_key(r) {
                errors.push(format!("{at}: missing required `{r}`"));
            }
        }
        let props = schema.get("properties").and_then(Value::as_object);
        for (k, x) in obj {
            match props.and_then(|p| p.get(k)) {
                Some(s) => validate(s, x, &format!("{at}.{k}"), errors),
                None if schema.get("additionalProperties") == Some(&Value::Bool(false)) => {
                    errors.push(format!("{at}: unexpected `{k}`"))
                }
                None => {}
            }
        }
    }
    if let (Some(items), Some(arr)) = (schema.get("items"), v.as_array()) {
        for (i, x) in arr.iter().enumerate() {
            validate(items, x, &format!("{at}[{i}]"), errors);
        }
    }
}

fn envelope(args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_patchwork"))
        .args(args)
        .env("PW_LANGUAGE_PACK", common::pack_program())
        .current_dir(repo())
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{args:?}: not one JSON envelope ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

fn assert_valid(v: &Value) {
    let schema: Value = serde_json::from_str(
        &std::fs::read_to_string(repo().join("schemas/cli-envelope.schema.json")).unwrap(),
    )
    .unwrap();
    let mut errors = Vec::new();
    validate(&schema, v, "$", &mut errors);
    assert!(errors.is_empty(), "{errors:#?}");
}

#[test]
fn check_and_session_plan_envelopes_match_the_schema_with_their_unknowns() {
    let check = envelope(&["check", "--require-pack"]);
    assert_eq!(check["status"], "ok", "{}", check["data"]["violations"]);
    assert_valid(&check);
    let code = &check["data"]["code"];
    for k in [
        "unresolved",
        "dangling",
        "packLimits",
        "unattributed",
        "baseline",
        "orphans",
    ] {
        assert!(!code[k].is_null(), "`check` carries `{k}`");
    }
    let plan = envelope(&["session", "plan", "--select", "sys.isolate"]);
    assert_eq!(plan["status"], "ok");
    assert_valid(&plan);
    assert!(plan["data"]["code"][0]["unresolved"].is_array());
}

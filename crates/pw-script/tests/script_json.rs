//! The script `json` type: parsing, JSON Pointer accessors, conversions and diagnostics (Nif
//! Kit `tests/script_json.rs`).
mod common;
use common::Fixture;
use serde_json::json;

fn run(body: &str) -> Result<Vec<String>, String> {
    let f = Fixture::new();
    let source = format!("Scope File\n{body}\nend");
    let report = f.validate(&source);
    assert!(
        report.valid,
        "{source}: {:?}",
        report.diagnostics.first().map(|d| &d.message)
    );
    f.reports(&source, json!({}))
}
fn reports(body: &str) -> Vec<String> {
    run(body).unwrap()
}
fn invalid(body: &str) -> String {
    let report = Fixture::new().validate(&format!("Scope File\n{body}\nend"));
    assert!(!report.valid, "{body} should not compile");
    report.diagnostics[0].message.clone()
}

/// A response shaped like a Jev `systemone` answer, as script text.
const RESPONSE: &str = r#"string text = "{\"answers\": {\"part\": {\"type\": \"choice\", \"choice\": \"arm.L.upper\", \"confidence\": 0.91, \"probabilities\": {\"arm.L.upper\": 0.91, \"none\": 0.09}}, \"helper\": {\"type\": \"noul\", \"noul\": 0.2}, \"fit\": {\"type\": \"score\", \"score\": 2}}, \"model\": \"jev-1.13.0\", \"tags\": [\"a\", \"b/c\"], \"flag\": true, \"empty\": null}"
json r = toJson(text)"#;

#[test]
fn accessors_read_values_by_json_pointer() {
    let body = format!(
        "{RESPONSE}\n{}",
        r#"json part = r.Get("/answers/part")
report(part.GetString("/choice"))
report(part.GetFloat("/confidence"))
report(part.GetFloat("/probabilities/arm.L.upper"))
report(r.GetInt("/answers/fit/score"))
report(r.GetFloat("/answers/fit/score"))
report(r.GetBool("/flag"))
report(r.Has("/answers/helper") && !r.Has("/error"))
report(r.Type("/empty") + " " + r.Type("/tags") + " " + r.Type("/answers") + " " + r.Type("/nothing"))
report(r.Count("/tags"))
report(r.Count("/answers"))
report(join(r.Keys("/answers"), ","))
report(r.GetString("/tags/1"))
report(r.Type(""))
json tag = r.Get("/tags")
report(tag.GetString("/0"))"#
    );
    assert_eq!(
        reports(&body),
        [
            "arm.L.upper",
            "0.91",
            "0.91",
            "2",
            "2.0",
            "true",
            "true",
            "null array object missing",
            "2",
            "3",
            // Object keys come back in sorted order.
            "fit,helper,part",
            "b/c",
            "object",
            "a",
        ]
    );
}

#[test]
fn pointer_escapes_and_conversions() {
    assert_eq!(
        reports(
            r#"json j = toJson("{\"a/b\": 1, \"m~n\": 2, \"s\": \"q\\\"uote\"}")
report(j.GetInt("/a~1b"))
report(j.GetInt("/m~0n"))
report(j.GetString("/s"))
report(toString(j))
report(j)
string quoted = jsonQuote("say \"hi\"\\ \n end")
report(quoted)
json back = toJson("{\"text\": " + quoted + "}")
report(back.GetString("/text") == "say \"hi\"\\ \n end")
report(toString(toJson(" [1, 2.5, true, null] ")))"#
        ),
        [
            "1",
            "2",
            "q\"uote",
            r#"{"a/b":1,"m~n":2,"s":"q\"uote"}"#,
            r#"{"a/b":1,"m~n":2,"s":"q\"uote"}"#,
            r#""say \"hi\"\\ \n end""#,
            "true",
            "[1,2.5,true,null]",
        ]
    );
}

#[test]
fn json_values_live_in_arrays_loops_and_block_fields() {
    assert_eq!(
        reports(
            r#"array<json> items = [toJson("{\"n\": 1}"), toJson("{\"n\": 2}")]
int total = 0
For (json item : items)
    total = total + item.GetInt("/n")
loop
report(total)
json threshold = this.Block("f1").Field("threshold")
report(threshold.Type("") + " " + toString(threshold.GetInt("")))
report(this.Block("f1").Field("missing").Type(""))"#
        ),
        ["3", "number 0", "null"]
    );
}

#[test]
fn static_errors() {
    assert!(invalid(r#"json j = "{}""#).contains("Expected Json, found String"));
    assert!(invalid(
        r#"json j = toJson("{}")
bool same = j == j"#
    )
    .contains("incompatible"));
    assert!(invalid(
        r#"json j = toJson("{}")
j.Has("/a")"#
    )
    .contains("returns a value"));
    assert!(invalid(
        r#"json j = toJson("{}")
bool b = j.Missing("/a")"#
    )
    .contains("no accessor Missing"));
    assert!(invalid(
        r#"json j = toJson("{}")
bool b = j.Has(1)"#
    )
    .contains("JSON Pointer path"));
    assert!(invalid(
        r#"json j = toJson("{}")
bool b = j.Has()"#
    )
    .contains("JSON Pointer path"));
    assert!(invalid("json j = toJson(1)").contains("JSON text"));
    assert!(invalid(r#"string s = jsonQuote(1)"#).contains("a string"));
}

#[test]
fn runtime_errors_name_the_path() {
    let err = |body: &str| run(body).unwrap_err();
    assert!(err(r#"json j = toJson("{oops")"#).contains("toJson cannot read"));
    assert!(err(r#"json j = toJson("{}")
string s = j.GetString("/a")"#)
    .contains("no value at \"/a\""));
    assert!(err(r#"json j = toJson("{\"a\": 1}")
string s = j.GetString("/a")"#)
    .contains("is number, not a string"));
    assert!(err(r#"json j = toJson("{\"a\": 1.5}")
int i = j.GetInt("/a")"#)
    .contains("not an integer"));
    assert!(err(r#"json j = toJson("{\"a\": 1}")
bool b = j.Has("a")"#)
    .contains("must be empty or start with /"));
    assert!(err(r#"json j = toJson("[1]")
array<string> k = j.Keys("")"#)
    .contains("not an object"));
}

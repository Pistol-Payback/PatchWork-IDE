//! Registered function calls (contract "Registered functions"): qualified names on call
//! lines, positional arguments checked against the host's signature, `json` results, and only
//! read functions. New in PatchScript: Nif Kit's named-argument registry calls became these.
mod common;
use common::{file, Fixture};
use serde_json::json;

fn reports(body: &str) -> Vec<String> {
    let f = Fixture::new();
    let result = f.run(&format!("Scope File\n{body}\nend"), json!({}), file());
    assert!(result.error.is_none(), "{body}: {:?}", result.error);
    result.reports()
}
fn invalid(body: &str) -> (String, String) {
    let report = Fixture::new().validate(&format!("Scope File\n{body}\nend"));
    assert!(!report.valid, "{body} should not compile");
    let d = &report.diagnostics[0];
    (d.code.clone(), d.message.clone())
}

#[test]
fn calls_take_positional_arguments_and_return_json() {
    assert_eq!(
        reports(concat!(
            "json r = acf:info(this.Path)\n",
            "report(r)\n",
            "report(r.GetInt(\"/blocks\"))\n",
            "json e = test:echo(\"a\", 2, true, [\"x\", \"y\"])\n",
            "report(e)\n",
            "e = test:echo(this.Block(\"f1\"))\n",
            "report(e)\n",
            "json empty = test:echo(\"b\", 1, false, [])\n",
            "report(empty.Count(\"/items\"))",
        )),
        [
            r#"{"blocks":3,"path":"concepts/container.acf"}"#,
            "3",
            r#"{"count":2,"flag":true,"items":["x","y"],"text":"a"}"#,
            // Missing trailing optional arguments are left out; a block passes its id.
            r#"{"text":"f1"}"#,
            "0",
        ]
    );
}

#[test]
fn a_call_is_one_step_counted_against_the_call_budget() {
    let f = Fixture::new();
    let source = "Scope File\nFor (int i : range(10))\njson r = acf:info(\"x\")\nloop\nend";
    let result = f.run(source, json!({}), file());
    assert_eq!(result.calls, 10);
    let limits = pw_script::Limits {
        calls: 3,
        ..Default::default()
    };
    let result = f.run_limited(source, json!({}), file(), &limits);
    assert_eq!(result.error.unwrap().code, "script.limit");
}

#[test]
fn functions_return_from_calls_on_their_own_lines() {
    let echo = "Input string Text\nScope Function shout returns json\n    return test:echo(upper(Text))\nend";
    let f = Fixture::with(&[echo]);
    let result = f.run(
        "Scope File\njson j = shout(\"hi\")\nreport(j.GetString(\"/text\"))\nend",
        json!({}),
        file(),
    );
    assert_eq!(result.reports(), ["HI"], "{:?}", result.error);
}

#[test]
fn calls_are_checked_when_the_script_compiles() {
    let cases = [
        ("json r = acf:set(\"x\")", "script.write-function", "writes"),
        (
            "json r = acf:nope(\"x\")",
            "script.unknown-function",
            "not a registered function",
        ),
        (
            "json r = acf:info()",
            "script.type",
            "needs its parameter path",
        ),
        (
            "json r = acf:info(\"a\", \"b\")",
            "script.type",
            "at most 1 arguments",
        ),
        (
            "json r = acf:info(1)",
            "script.type",
            "parameter path takes string",
        ),
        (
            "json r = test:echo(\"a\", \"2\")",
            "script.type",
            "parameter count takes int",
        ),
        (
            "json r = test:echo(\"a\", 1, 1)",
            "script.type",
            "parameter flag takes bool",
        ),
        ("json r = test:echo(\"a\", 1, true, [1])", "script.type", ""),
        (
            "string s = acf:info(\"x\")",
            "script.type",
            "returns json, not string",
        ),
        ("report(acf:info(\"x\"))", "script.type", "on its own line"),
        (
            "bool b = acf:info(\"x\").Has(\"/a\")",
            "script.type",
            "on its own line",
        ),
        ("acf:info(\"x\")", "script.type", "unused"),
        ("acf:set(\"x\")", "script.write-function", ""),
    ];
    for (body, code, needle) in cases {
        let (c, message) = invalid(body);
        assert_eq!(c, code, "{body}: {message}");
        assert!(message.contains(needle), "{body}: {message}");
    }
}

#[test]
fn a_failing_call_fails_the_run() {
    let f = Fixture::new();
    let result = f.run(
        "Scope File\nreport(\"start\")\njson r = test:fail()\nend",
        json!({}),
        file(),
    );
    let error = result.error.clone().unwrap();
    assert_eq!(error.code, "script.function");
    assert_eq!(error.message, "test:fail: it failed");
    assert_eq!(result.reports(), ["start"]);
}

#[test]
fn a_loop_variable_against_its_collection_is_not_a_qualified_name() {
    // `s:split(...)` lexes as one qualified name; the For header splits it back.
    assert_eq!(
        reports("string all = \"\"\nFor (string s:split(\"a,b\", \",\"))\nall = all + s\nloop\nreport(all)"),
        ["ab"]
    );
}

#[test]
fn a_function_reads_the_runs_candidate_at_its_edit_generation() {
    // S0: after an edit, a registered function sees the edited candidate, not the saved file,
    // and the generation it was called at; the run records each call as a read.
    let f = Fixture::new();
    let result = f.run(
        concat!(
            "Scope File\n",
            "json a = test:view()\n",
            "report(a.GetInt(\"/generation\"))\n",
            "block b = this.Block(\"f1\")\n",
            "b.Name = \"Renamed\"\n",
            "json c = test:view()\n",
            "report(c.GetString(\"/f1\"))\n",
            "report(c.GetInt(\"/generation\") > a.GetInt(\"/generation\"))\n",
            "json d = test:cut()\n",
            "end"
        ),
        json!({}),
        file(),
    );
    assert!(result.error.is_none(), "{:?}", result.error);
    assert_eq!(result.reports(), ["0", "Renamed", "true"]);
    let reads: Vec<(&str, bool)> = result
        .reads
        .iter()
        .map(|r| (r.function.as_str(), r.complete))
        .collect();
    assert_eq!(
        reads,
        [
            ("test:view", true),
            ("test:view", true),
            ("test:cut", false)
        ]
    );
    assert!(result.reads[1].generation > result.reads[0].generation);
}

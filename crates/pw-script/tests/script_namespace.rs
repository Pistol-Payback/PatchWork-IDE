//! `Scope Function` scripts a namespace offers, called by name (Nif Kit
//! `tests/script_namespace.rs`).
mod common;
use common::{file, Fixture};
use pw_script::Namespace;
use serde_json::json;

/// Runs `source` in the fixture's namespace; its reports and steps, or the first error.
fn run(f: &Fixture, source: &str) -> Result<(Vec<String>, u64), String> {
    let result = f.run(source, json!({}), file());
    match result.error {
        Some(d) => Err(d.message),
        None => Ok((result.reports(), result.steps)),
    }
}

const SCALE: &str = "Input float Value\nInput float By = 2.0\nScope Function scale returns float\n    return Value * By\nend";
const SUM: &str = "Input array<float> Values\nInput float Factor = 1.0\nScope Function scaledSum returns float\n    float total = 0.0\n    For (float v : Values)\n        float s = scale(v, Factor)\n        total = total + s\n    loop\n    return total\nend";
const FIRST_OVER: &str = "Input array<int> Values\nInput int Limit\nScope Function firstOver returns int\n    For (int v : Values)\n        if v > Limit\n            return v\n        endif\n    loop\n    return -1\nend";
const SAY: &str = "Input string Text\nScope Function say\n    report(\"said \" + Text)\nend";

#[test]
fn functions_take_inputs_as_arguments_and_return_values() {
    let f = Fixture::with(&[SCALE, SUM, FIRST_OVER, SAY]);
    let (reports, steps) = run(
        &f,
        "Scope File\n    float a = scale(3.0)\n    float b = scale(3.0, 10.0)\n    float c = scaledSum([1.0, 2.0, 3.0], 2.0)\n    int d = firstOver([1, 5, 9, 12], 6)\n    int e = 0\n    e = firstOver([1, 2], 6)\n    say(\"hi\")\n    report(toString(a) + \" \" + toString(b) + \" \" + toString(c) + \" \" + toString(d) + \" \" + toString(e))\nend",
    )
    .unwrap();
    // Defaults fill missing inputs; functions call functions; return leaves a loop early.
    assert_eq!(reports, ["said hi", "6.0 30.0 12.0 9 -1"]);
    // Function bodies run in the same step-counted VM as the script.
    assert!(steps > 20, "{steps} steps");
}

#[test]
fn a_call_result_may_land_in_any_assignment_target() {
    let f = Fixture::with(&[SCALE]);
    let (reports, _) = run(
        &f,
        "Struct Box\nfloat size = 0.0\nendstruct\nScope File\n    Box box\n    box.size = scale(4.0)\n    array<float> sizes = [0.0, 0.0]\n    sizes[1] = scale(1.5)\n    report(toString(box.size) + \" \" + toString(sizes[1]))\nend",
    )
    .unwrap();
    assert_eq!(reports, ["8.0 3.0"]);
}

#[test]
fn calls_are_checked_when_the_script_compiles() {
    let f = Fixture::with(&[SCALE, SAY]);
    let fails = |source: &str| run(&f, source).unwrap_err();
    assert!(fails("Scope File\n    float a = scale()\nend")
        .contains("needs a value for its input Value"));
    assert!(fails("Scope File\n    float a = scale(1.0, 2.0, 3.0)\nend")
        .contains("at most 2 arguments"));
    assert!(fails("Scope File\n    float a = scale(\"x\")\nend").contains("scale input Value"));
    assert!(fails("Scope File\n    int a = scale(1.0)\nend").contains("returns float, not int"));
    assert!(fails("Scope File\n    float a = 1.0 + scale(1.0)\nend").contains("on its own line"));
    assert!(fails("Scope File\n    string s = say(\"x\")\nend").contains("returns nothing"));
    assert!(fails("Scope File\n    return\nend").contains("return belongs to a Scope Function"));
    assert!(fails("Scope File\n    float a = missing(1.0)\nend").contains("missing"));
    // A call's arguments cannot read the variable it declares.
    assert!(fails("Scope File\n    float a = scale(a)\nend").contains("Unknown variable a"));
}

#[test]
fn functions_do_not_recurse() {
    let ping =
        "Input int N\nScope Function ping returns int\n    int r = pong(N)\n    return r\nend";
    let pong =
        "Input int N\nScope Function pong returns int\n    int r = ping(N)\n    return r\nend";
    let f = Fixture::with(&[ping, pong]);
    let message = run(&f, "Scope File\n    int x = ping(1)\nend").unwrap_err();
    assert!(message.contains("ping -> pong -> ping"), "{message}");
    let own =
        "Input int N\nScope Function down returns int\n    int r = down(N)\n    return r\nend";
    let f = Fixture::with(&[own]);
    let checked = f.validate(own);
    assert!(!checked.valid);
    assert!(
        checked.diagnostics[0].message.contains("down -> down"),
        "{:?}",
        checked.diagnostics
    );
}

#[test]
fn a_function_runs_only_when_called_and_must_return_what_it_declares() {
    let f = Fixture::with(&[SCALE]);
    assert!(run(&f, SCALE)
        .unwrap_err()
        .contains("runs when another script"));
    let silent = "Input bool Answer\nScope Function maybe returns int\n    if Answer\n        return 1\n    endif\nend";
    let f = Fixture::with(&[silent]);
    assert!(run(&f, "Scope File\n    int x = maybe(true)\nend").is_ok());
    assert!(run(&f, "Scope File\n    int x = maybe(false)\nend")
        .unwrap_err()
        .contains("ended without returning"));
}

#[test]
fn calls_nest_at_most_sixteen_deep() {
    // f0 calls f1 ... calls f16: seventeen nested calls.
    let mut sources: Vec<String> = (0..16)
        .map(|i| {
            format!(
                "Input int N\nScope Function f{i} returns int\n    int r = f{}(N)\n    return r\nend",
                i + 1
            )
        })
        .collect();
    sources.push("Input int N\nScope Function f16 returns int\n    return N\nend".into());
    let refs: Vec<&str> = sources.iter().map(String::as_str).collect();
    let f = Fixture::with(&refs);
    let message = run(&f, "Scope File\n    int x = f0(1)\nend").unwrap_err();
    assert!(message.contains("nest deeper than 16"), "{message}");
    let f = Fixture::with(&refs[1..]);
    assert!(run(&f, "Scope File\n    int x = f1(1)\nend").is_ok());
}

#[test]
fn a_namespace_holds_named_functions_only() {
    let mut ns = Namespace::default();
    assert_eq!(ns.insert(SCALE).unwrap(), "scale");
    // The same source again (a saved copy of a plugin's function) is not a conflict; another
    // function of the same name is.
    assert_eq!(ns.insert(SCALE).unwrap(), "scale");
    let other = SCALE.replace("By = 2.0", "By = 3.0");
    assert_ne!(other, SCALE);
    assert!(ns
        .insert(&other)
        .unwrap_err()
        .message
        .contains("already has a function scale"));
    assert!(ns.insert("Scope File\nend").is_err());
    let builtin = "Input float X\nScope Function length returns float\n    return X\nend";
    assert!(ns.insert(builtin).unwrap_err().message.contains("built-in"));
    let resource = "Resource skeleton S = \"meshes/a.nif\"\nScope Function f\nend";
    assert_eq!(
        ns.insert(resource).unwrap_err().code,
        "script.resource-unsupported"
    );
    assert_eq!(ns.names().collect::<Vec<_>>(), ["scale"]);
    // Built from sources, each problem names its origin and the rest still load.
    let (ns, diagnostics) = Namespace::new(&[
        ("a/scale.pws".into(), SCALE.into()),
        ("b/bad.pws".into(), "Scope File\nend".into()),
        ("c/say.pws".into(), SAY.into()),
    ]);
    assert_eq!(ns.names().collect::<Vec<_>>(), ["say", "scale"]);
    assert_eq!(diagnostics.len(), 1);
    assert!(diagnostics[0].message.starts_with("b/bad.pws: "));
    assert_eq!(
        ns.sources()
            .map(|(_, origin, _)| origin)
            .collect::<Vec<_>>(),
        ["c/say.pws", "a/scale.pws"]
    );
}

#[test]
fn a_namespace_holds_at_most_256_functions() {
    let sources: Vec<(String, String)> = (0..257)
        .map(|i| (format!("f{i}"), format!("Scope Function f{i}\nend")))
        .collect();
    let (ns, diagnostics) = Namespace::new(&sources);
    assert_eq!(ns.names().count(), 256);
    assert_eq!(diagnostics.len(), 1);
    assert!(diagnostics[0].message.contains("at most 256"));
}

#[test]
fn validation_reports_a_function_signature() {
    let f = Fixture::with(&[SCALE]);
    let checked = f.validate(SUM);
    assert!(checked.valid, "{:?}", checked.diagnostics);
    let metadata = serde_json::to_value(&checked.metadata).unwrap();
    assert_eq!(metadata["scope"], "function");
    assert_eq!(
        metadata["function"],
        json!({
            "name": "scaledSum",
            "inputs": [
                {"name": "Values", "type": "array<float>", "required": true},
                {"name": "Factor", "type": "float", "required": false}
            ],
            "returns": "float"
        })
    );
    // Without its namespace, the call it makes is unknown.
    let alone = Fixture::new().validate(SUM);
    assert!(!alone.valid);
}

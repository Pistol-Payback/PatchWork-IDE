//! `Input array<T>` bindings: declarations, defaults, argument checks, list form widgets and
//! execution (Nif Kit `tests/script_array_inputs.rs`).
mod common;
use common::Fixture;
use pw_script::check_inputs;
use serde_json::{json, Value};

fn report(f: &Fixture, source: &str, args: Value, form: Option<Value>) -> Value {
    serde_json::to_value(check_inputs(
        source,
        &args.to_string(),
        form.as_ref().map(Value::to_string).as_deref(),
        &f.env(),
    ))
    .unwrap()
}

const SOURCE: &str = "Input array<string> Bones = [\"Bip01 L Hand\", \"Bip01 R Hand\"]\nInput array<int> Levels = [-1, 2]\nInput array<float> Weights\nInput array<bool> Flags = []\nScope File\nreport(join(Bones, \",\"))\nint total = 0\nFor (int level : Levels)\ntotal = total + level\nloop\nreport(total)\nreport(length(Weights))\nreport(length(Flags))\nend";

#[test]
fn declarations_defaults_and_metadata() {
    let f = Fixture::new();
    let r = serde_json::to_value(f.validate(SOURCE)).unwrap();
    assert_eq!(r["valid"], true, "{r}");
    let inputs = &r["metadata"]["inputs"];
    assert_eq!(inputs[0]["type"], "array<string>");
    assert_eq!(
        inputs[0]["default"],
        json!(["Bip01 L Hand", "Bip01 R Hand"])
    );
    // Numbers stay lossless decimal strings on the wire, as scalar inputs do.
    assert_eq!(inputs[1]["default"], json!(["-1", "2"]));
    assert_eq!(inputs[2]["required"], true);
    assert_eq!(inputs[3]["default"], json!([]));
    for bad in [
        "Input array<block> B\nScope File\nend",
        "Input array<array<int>> B\nScope File\nend",
        "Input array<json> B\nScope File\nend",
        "Input array<int> B = [1.5]\nScope File\nend",
        "Input array<int> B = 1\nScope File\nend",
        "Input int B = [1]\nScope File\nend",
        "Input array<string> B = [\"a\",]\nScope File\nend",
    ] {
        assert!(!f.validate(bad).valid, "{bad}");
    }
}

#[test]
fn arguments_bind_and_run_as_script_arrays() {
    let f = Fixture::new();
    let bound = report(
        &f,
        SOURCE,
        json!({"Weights": ["0.5", "1e2"], "Levels": ["9223372036854775807"]}),
        None,
    );
    assert_eq!(bound["valid"], true, "{bound}");
    assert_eq!(
        bound["arguments"]["values"]["Levels"],
        json!(["9223372036854775807"])
    );
    assert_eq!(
        f.reports(
            SOURCE,
            json!({"Weights": ["0.5", "1e2"], "Levels": ["3", "4"]})
        )
        .unwrap(),
        ["Bip01 L Hand,Bip01 R Hand", "7", "2", "0"]
    );
    // Input arrays are immutable like scalar inputs.
    assert!(
        !f.validate("Input array<int> A = [1]\nScope File\nA[0] = 2\nend")
            .valid
    );
}

#[test]
fn entry_values_are_checked_one_by_one() {
    let f = Fixture::new();
    for (args, needle) in [
        (json!({"Weights": "0.5"}), "JSON array"),
        (json!({"Weights": ["0.5", "x"]}), "Entry 2"),
        // A raw JSON number is refused while parsing arguments, as for scalar inputs.
        (json!({"Weights": [0.5]}), "did not match"),
        (json!({"Weights": [], "Flags": ["true"]}), "Entry 1"),
        (
            json!({"Weights": [], "Levels": ["9223372036854775808"]}),
            "Entry 1",
        ),
        (json!({"Weights": [["1"]]}), "Entry 1"),
    ] {
        let r = report(&f, SOURCE, args.clone(), None);
        assert_eq!(r["valid"], false, "{args}");
        let message = r["diagnostics"][0]["message"].as_str().unwrap();
        assert!(message.contains(needle), "{args}: {message}");
    }
    let many: Vec<String> = (0..1001).map(|i| i.to_string()).collect();
    let r = report(&f, SOURCE, json!({"Weights": [], "Levels": many}), None);
    assert!(r["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("At most 1000"));
}

#[test]
fn list_widgets_check_bounds_and_each_entry() {
    let f = Fixture::new();
    let form = |fields: Value| Some(json!({"version": 2, "fields": fields}));
    let good = form(
        json!([{"input": "Levels", "widget": "list", "minItems": 1, "maxItems": 3,
        "entry": {"widget": "integer", "min": "0", "max": "10"}}]),
    );
    assert_eq!(
        report(
            &f,
            SOURCE,
            json!({"Weights": [], "Levels": ["3"]}),
            good.clone()
        )["valid"],
        true
    );
    for (args, needle) in [
        (json!({"Weights": [], "Levels": []}), "at least 1"),
        (
            json!({"Weights": [], "Levels": ["1", "2", "3", "4"]}),
            "at most 3",
        ),
        (
            json!({"Weights": [], "Levels": ["1", "11"]}),
            "entry 2 exceeds",
        ),
        (json!({"Weights": [], "Levels": ["-1"]}), "entry 1 is below"),
    ] {
        let r = report(&f, SOURCE, args.clone(), good.clone());
        assert_eq!(r["diagnostics"][0]["input"], "Levels", "{args}");
        assert!(
            r["diagnostics"][0]["message"]
                .as_str()
                .unwrap()
                .contains(needle),
            "{r}"
        );
    }
    let select = form(json!([{"input": "Bones", "widget": "list",
        "entry": {"widget": "select", "options": [{"label": "Left", "value": "Bip01 L Hand"}, {"label": "Right", "value": "Bip01 R Hand"}]}}]));
    assert_eq!(
        report(&f, SOURCE, json!({"Weights": []}), select.clone())["valid"],
        true
    );
    assert!(report(
        &f,
        SOURCE,
        json!({"Weights": [], "Bones": ["Head"]}),
        select
    )["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("not one of the declared options"));
    for (bad, needle) in [
        (
            json!({"version": 1, "fields": [{"input": "Levels", "widget": "list"}]}),
            "version 2",
        ),
        (
            json!({"version": 2, "fields": [{"input": "Levels", "widget": "integer"}]}),
            "needs a list widget",
        ),
        (
            json!({"version": 2, "fields": [{"input": "Levels", "widget": "list", "min": "1"}]}),
            "entry control",
        ),
        (
            json!({"version": 2, "fields": [{"input": "Levels", "widget": "list", "minItems": 4, "maxItems": 3}]}),
            "entry bounds",
        ),
        (
            json!({"version": 2, "fields": [{"input": "Levels", "widget": "list", "maxItems": 1001}]}),
            "entry bounds",
        ),
        (
            json!({"version": 2, "fields": [{"input": "Levels", "widget": "list", "entry": {"widget": "text"}}]}),
            "incompatible",
        ),
        (json!({"version": 3, "fields": []}), "version 1 or 2"),
    ] {
        let r = report(&f, SOURCE, json!({"Weights": []}), Some(bad.clone()));
        let message = r["diagnostics"][0]["message"].as_str().unwrap_or_default();
        assert!(message.contains(needle), "{bad}: {message}");
    }
    let scalar = "Input int N = 1\nScope File\nend";
    let r = report(
        &f,
        scalar,
        json!({}),
        form(json!([{"input": "N", "widget": "list"}])),
    );
    assert!(r["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("incompatible with int"));
    let r = report(
        &f,
        scalar,
        json!({}),
        form(json!([{"input": "N", "widget": "integer", "maxItems": 2}])),
    );
    assert!(r["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("Only list widgets"));
}

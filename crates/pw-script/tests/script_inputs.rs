//! Declared inputs, argument binding and form descriptors (Nif Kit `tests/script_inputs.rs`).
mod common;
use common::{block, container, file, Fixture};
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
const SOURCE: &str = "Name \"Input test\"\nInput int Threshold = 42\nInput string Label\nInput bool Enabled = true\nInput float Scale = 1.5\nScope Block where this.Is(\"code.function\")\nif Enabled\nthis.SetField(\"threshold\", Threshold)\nendif\nend";

#[test]
fn metadata_required_defaults_lossless_numeric_and_fingerprint() {
    let f = Fixture::new();
    let static_report = serde_json::to_value(f.validate(SOURCE)).unwrap();
    assert_eq!(static_report["valid"], true);
    assert_eq!(static_report["metadata"]["scope"], "block");
    assert_eq!(static_report["metadata"]["inputs"][0]["default"], "42");
    let bound = report(&f, SOURCE, json!({"Label":"🌴"}), None);
    assert_eq!(bound["valid"], true);
    assert_eq!(bound["arguments"]["values"]["Threshold"], "42");
    assert_eq!(bound["arguments"]["values"]["Enabled"], true);
    assert_eq!(bound["arguments"]["values"]["Scale"], "1.5");
    let changed_body = SOURCE.replace("\"threshold\", Threshold", "\"threshold\", 7");
    assert_eq!(
        report(&f, &changed_body, json!({"Label":"x"}), None)["metadata"]["schemaFingerprint"],
        bound["metadata"]["schemaFingerprint"]
    );
    assert_ne!(
        report(
            &f,
            &SOURCE.replace("= 42", "= 43"),
            json!({"Label":"x"}),
            None
        )["metadata"]["schemaFingerprint"],
        bound["metadata"]["schemaFingerprint"]
    );
    for n in ["-9223372036854775808", "9223372036854775807"] {
        let source = format!("Input int Number = {n}\nScope File\nint Copy = Number\nend");
        let r = report(&f, &source, json!({}), None);
        assert_eq!(r["valid"], true, "{r}");
        assert_eq!(r["arguments"]["values"]["Number"], n);
    }
    for source in [
        "Input float F = 1\nScope File\nend",
        "Input int N = 1.5\nScope File\nend",
        "Input bool B = 1\nScope File\nend",
    ] {
        assert!(!f.validate(source).valid);
    }
}

#[test]
fn rejects_missing_unknown_wrong_types_duplicates_and_budgets() {
    let f = Fixture::new();
    let missing = report(&f, SOURCE, json!({}), None);
    assert_eq!(missing["diagnostics"][0]["input"], "Label");
    for args in [
        json!({"Label":"ok","Unknown":true}),
        json!({"Label":"ok","Threshold":42}),
        json!({"Label":"ok","Threshold":"9223372036854775808"}),
        json!({"Label":"ok","Threshold":" 42"}),
        json!({"Label":"ok","Scale":"NaN"}),
        json!({"Label":"ok","Scale":"1e999"}),
        json!({"Label":"ok","Enabled":"true"}),
    ] {
        assert_eq!(
            report(&f, SOURCE, args.clone(), None)["valid"],
            false,
            "{args}"
        );
    }
    let env = f.env();
    assert!(!check_inputs(SOURCE, r#"{"Label":"one","Label":"two"}"#, None, &env).valid);
    assert!(!check_inputs(SOURCE, &" ".repeat(65537), None, &env).valid);
    let too_many = (0..33)
        .map(|i| format!("Input int N{i} = 0\n"))
        .collect::<String>()
        + "Scope File\nend";
    assert!(!f.validate(&too_many).valid);
    for source in [
        "Input int N = 1\nInput int N = 2\nScope File\nend",
        "Input int N = 1\nScope File\nN = 2\nend",
        "Input int N = 1\nScope File\nint N = 2\nend",
        "Input int N = 1 + 2\nScope File\nend",
        // Handles, json and single structs are not inputs.
        "Input array<block> N\nScope File\nend",
        "Input block N\nScope File\nend",
        "Input json N\nScope File\nend",
        "Input int this = 1\nScope File\nend",
    ] {
        assert!(!f.validate(source).valid, "{source}");
    }
}

#[test]
fn descriptor_compatibility_ranges_select_and_no_hidden_authority() {
    let f = Fixture::new();
    let form = json!({"version":1,"fields":[{"input":"Threshold","widget":"slider","min":"0","max":"255","step":"1"}]});
    let missing = report(&f, SOURCE, json!({}), Some(form.clone()));
    assert_eq!(missing["valid"], false);
    assert!(missing.get("form").is_some());
    assert!(missing.get("metadata").is_some());
    let bad = report(
        &f,
        SOURCE,
        json!({"Label":"x","Threshold":"256"}),
        Some(form.clone()),
    );
    assert_eq!(bad["valid"], false);
    assert_eq!(bad["diagnostics"][0]["input"], "Threshold");
    let bad_default = report(
        &f,
        SOURCE,
        json!({"Label":"x"}),
        Some(json!({"version":1,"fields":[{"input":"Threshold","widget":"integer","max":"10"}]})),
    );
    assert_eq!(bad_default["valid"], false);
    for field in [
        json!({"input":"Threshold","widget":"checkbox"}),
        json!({"input":"Threshold","widget":"integer","onclick":"bad"}),
        json!({"input":"Threshold","widget":"slider","min":"9","max":"1"}),
        json!({"input":"Threshold","widget":"integer","step":"0"}),
        json!({"input":"Label","widget":"select","options":[]}),
    ] {
        assert_eq!(
            report(
                &f,
                SOURCE,
                json!({"Label":"x"}),
                Some(json!({"version":1,"fields":[field]}))
            )["valid"],
            false
        );
    }
    let selection = json!({"version":1,"fields":[{"input":"Label","widget":"select","options":[{"label":"One","value":"one"}]}]});
    assert_eq!(
        report(
            &f,
            SOURCE,
            json!({"Label":"other"}),
            Some(selection.clone())
        )["valid"],
        false
    );
    assert_eq!(
        report(&f, SOURCE, json!({"Label":"one"}), Some(selection))["valid"],
        true
    );
}

#[test]
fn bound_execution_is_atomic_and_uses_same_setter() {
    let f = Fixture::new();
    let refused = f.run(SOURCE, json!({"Label":"x","Threshold":"not int"}), file());
    assert_eq!(refused.error.unwrap().input.as_deref(), Some("Threshold"));
    let result = f.run(SOURCE, json!({"Label":"x","Threshold":"73"}), file());
    assert!(result.error.is_none(), "{:?}", result.error);
    assert!(result.changed);
    assert_eq!(block(&result.candidate, "f1").fields["threshold"], 73);
    // Only the block the `where` admits changed.
    assert_eq!(block(&result.candidate, "u2"), block(&container(), "u2"));
    let source = "Input int Bound\nScope File\nif (Bound == 9223372036854775807)\n    report(\"max\")\nendif\nend";
    let result = f.run(source, json!({"Bound":"9223372036854775807"}), file());
    assert_eq!(result.reports(), ["max"]);
}

#[test]
fn defaults_preserve_signed_zero_type_and_reject_nonliteral_parentheses() {
    let f = Fixture::new();
    let integer = report(
        &f,
        "Input int Number = -0\nScope File\nend",
        json!({}),
        None,
    );
    assert_eq!(integer["valid"], true);
    assert_eq!(integer["arguments"]["values"]["Number"], "0");
    assert!(!f.validate("Input float Number = -0\nScope File\nend").valid);
    assert!(
        f.validate("Input float Number = -0.0\nScope File\nend")
            .valid
    );
    for default in [
        "-(9223372036854775808)",
        "(1)",
        "1+2",
        "-9223372036854775809",
    ] {
        assert!(
            !f.validate(&format!("Input int Number = {default}\nScope File\nend"))
                .valid,
            "{default}"
        );
    }
}

#[test]
fn arguments_are_fenced_to_the_schema_they_were_bound_for() {
    let f = Fixture::new();
    let env = f.env();
    let args = pw_script::bind_arguments(SOURCE, r#"{"Label":"x"}"#, &env).unwrap();
    let other = SOURCE.replace("= 42", "= 43");
    let result = pw_script::run(
        &other,
        &args,
        file(),
        &env,
        &Default::default(),
        &Default::default(),
    );
    assert_eq!(result.error.unwrap().code, "script.arguments-stale");
    assert!(!result.changed);
}

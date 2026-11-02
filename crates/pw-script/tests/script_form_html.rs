//! Script HTML forms: sanitized re-serialization, input binding and rejections (Nif Kit
//! `tests/script_form_html.rs`, with `data-pw-*` attributes and `pw-sf-*` classes).
mod common;
use common::Fixture;
use pw_script::check_inputs_html;
use serde_json::{json, Value};

const SCRIPT: &str = "Name \"Form test\"\nInput int Threshold = 42\nInput float Scale = 1.5\nInput bool OnlySelected = false\nInput string Mode = \"fast\"\nInput string Notes = \"\"\nScope File\n  int Unused = 0\nend\n";

fn check(source: &str, html: &str, args: Value) -> Value {
    let f = Fixture::new();
    serde_json::to_value(check_inputs_html(source, &args.to_string(), html, &f.env())).unwrap()
}
fn configure(html: &str, args: Value) -> Value {
    check(SCRIPT, html, args)
}
fn rejection(html: &str) -> (String, Option<u64>, Option<u64>) {
    let report = configure(html, json!({}));
    assert_eq!(report["valid"], false, "{html} should be rejected");
    assert!(
        report.get("formHtml").is_none(),
        "no markup for a rejected form"
    );
    let d = &report["diagnostics"][0];
    (
        d["message"].as_str().unwrap().to_string(),
        d["line"].as_u64(),
        d["column"].as_u64(),
    )
}

#[test]
fn a_valid_form_is_reserialized_and_its_controls_become_form_fields() {
    let html = r#"<section class="stack">
  <h3>Alpha &amp; scale</h3>
  <p class="muted">Blocks below the cutoff become <em>transparent</em>.</p>
  <label>Cutoff <input data-pw-input="Threshold" type="range" min="0" max="255" step="1" title="0-255"></label>
  <label>Scale <input data-pw-input="Scale" type="number" min="0" step="0.5"></label>
  <details open><summary>Advanced</summary>
    <label><input data-pw-input="OnlySelected" type="checkbox"> Only selected</label>
    <label>Mode <select data-pw-input="Mode"><option value="fast">Fast</option><option value="exact">Exact</option></select></label>
    <label>Notes <textarea data-pw-input="Notes" rows="3" placeholder="Why"></textarea></label>
  </details>
  <!-- comments are dropped -->
  <table><tr><th colspan="2">Hi</th></tr></table>
</section>"#;
    let report = configure(
        html,
        json!({"Threshold": "200", "Scale": "2", "OnlySelected": true, "Mode": "exact", "Notes": "x"}),
    );
    assert_eq!(report["valid"], true, "{report:#}");
    let out = report["formHtml"].as_str().unwrap();
    assert!(out.starts_with("<section class=\"pw-sf-stack\">"), "{out}");
    assert!(out.contains("<h3>Alpha &amp; scale</h3>"));
    assert!(out.contains("<input class=\"pw-sf-range\" title=\"0-255\" type=\"range\" min=\"0\" max=\"255\" step=\"1\" data-pw-input=\"Threshold\">"), "{out}");
    assert!(out.contains("<details open><summary>Advanced</summary>"));
    assert!(out.contains("<option value=\"exact\">Exact</option>"));
    assert!(out.contains("<th colspan=\"2\">Hi</th>"));
    assert!(!out.contains("<!--"));
    let fields = report["form"]["fields"].as_array().unwrap();
    let field = |input: &str| fields.iter().find(|f| f["input"] == input).unwrap().clone();
    assert_eq!(
        field("Threshold"),
        json!({"input":"Threshold","widget":"slider","label":"Cutoff","hint":"0-255","min":"0","max":"255","step":"1"})
    );
    assert_eq!(field("Scale")["widget"], "decimal");
    assert_eq!(
        field("OnlySelected"),
        json!({"input":"OnlySelected","widget":"checkbox","label":"Only selected"})
    );
    assert_eq!(
        field("Mode")["options"],
        json!([{"label":"Fast","value":"fast"},{"label":"Exact","value":"exact"}])
    );
    assert_eq!(field("Notes")["widget"], "textarea");
    // Every input is laid out, so none is left for "Other inputs".
    assert_eq!(report["otherInputs"], json!([]));
}

#[test]
fn inputs_the_form_does_not_bind_are_listed_as_other_inputs() {
    let report = configure(r#"<input data-pw-input="Mode">"#, json!({}));
    assert_eq!(report["valid"], true, "{report:#}");
    assert_eq!(
        report["otherInputs"],
        json!(["Threshold", "Scale", "OnlySelected", "Notes"])
    );
    // A bit checkbox binds its int input.
    let report = configure(
        r#"<input data-pw-input="Threshold" type="checkbox" data-pw-bit="1">"#,
        json!({}),
    );
    assert!(!report["otherInputs"]
        .as_array()
        .unwrap()
        .contains(&json!("Threshold")));
    // A rejected form binds nothing and lists nothing.
    assert_eq!(configure("<p>x", json!({}))["otherInputs"], json!([]));
}

#[test]
fn values_are_checked_against_the_forms_ranges_and_options() {
    let html = r#"<input data-pw-input="Threshold" type="range" min="0" max="255"><select data-pw-input="Mode"><option value="fast">Fast</option></select>"#;
    let report = configure(html, json!({"Threshold": "300"}));
    assert_eq!(report["valid"], false);
    assert_eq!(report["diagnostics"][0]["input"], "Threshold");
    // The form is still reported when only the values are wrong.
    assert!(report["formHtml"].is_string());
    let report = configure(html, json!({"Mode": "slow"}));
    assert_eq!(report["diagnostics"][0]["input"], "Mode");
    // Inputs the form leaves out are still accepted as the script declares them.
    assert_eq!(
        configure("<p>Only text</p>", json!({"Threshold": "7"}))["valid"],
        true
    );
}

#[test]
fn one_input_may_have_several_controls_and_the_first_defines_its_field() {
    let report = configure(
        r#"<label>Cutoff <input data-pw-input="Threshold" type="number" min="0" max="255"></label><input data-pw-input="Threshold" type="range" min="0" max="255" aria-label="Cutoff slider">"#,
        json!({}),
    );
    assert_eq!(report["valid"], true, "{report:#}");
    assert_eq!(
        report["form"]["fields"],
        json!([{"input":"Threshold","widget":"integer","label":"Cutoff","min":"0","max":"255"}])
    );
    assert!(report["formHtml"]
        .as_str()
        .unwrap()
        .contains("aria-label=\"Cutoff slider\""));
    // Each control is still checked on its own: a checkbox cannot bind an int.
    let (message, _, _) = rejection(
        r#"<input data-pw-input="Threshold" type="number"><input data-pw-input="Threshold" type="checkbox">"#,
    );
    assert!(message.contains("incompatible"), "{message}");
}

#[test]
fn text_and_attribute_values_are_escaped_on_output() {
    let report = configure(
        r#"<p title='say "hi" &lt;b&gt;'>1 &lt; 2 &#x26; 3</p>"#,
        json!({}),
    );
    assert_eq!(
        report["formHtml"],
        "<p title=\"say &quot;hi&quot; &lt;b&gt;\">1 &lt; 2 &amp; 3</p>"
    );
}

#[test]
fn unsafe_or_unknown_markup_is_rejected_with_its_position() {
    for (html, expected) in [
        ("<script>alert(1)</script>", "<script> is not allowed"),
        ("<style>p{}</style>", "<style> is not allowed"),
        ("<a href=\"x\">x</a>", "<a> is not allowed"),
        ("<img src=\"x\">", "<img> is not allowed"),
        ("<iframe></iframe>", "<iframe> is not allowed"),
        ("<p onclick=\"x()\">x</p>", "event handlers are not allowed"),
        ("<p style=\"color:red\">x</p>", "styles, identifiers, links"),
        ("<p id=\"x\">x</p>", "styles, identifiers, links"),
        (
            "<p class=\"pw-button\">x</p>",
            "Class \"pw-button\" is not available",
        ),
        ("<input type=\"range\">", "needs data-pw-input"),
        (
            "<input data-pw-input=\"Nope\">",
            "is not an input of this script",
        ),
        (
            "<input data-pw-input=\"Threshold\" type=\"checkbox\">",
            "incompatible",
        ),
        (
            "<input data-pw-input=\"Threshold\" type=\"range\">",
            "Sliders require",
        ),
        (
            "<input data-pw-input=\"Threshold\" type=\"file\">",
            "not supported",
        ),
        (
            "<input data-pw-input=\"Mode\" value=\"x\">",
            "Attribute value on <input>",
        ),
        (
            "<textarea data-pw-input=\"Notes\">x</textarea>",
            "must be empty",
        ),
        (
            "<select data-pw-input=\"Mode\"><option>Fast</option></select>",
            "needs a value",
        ),
        // Nif Kit's attribute names are not PatchWork's.
        ("<input data-nk-input=\"Mode\">", "needs data-pw-input"),
        ("<p data-nk-field=\"Mode\">x</p>", "data-nk-field on <p>"),
        ("<p>x &copy; y</p>", "Unknown entity"),
        ("<p>x", "<p> is not closed"),
        ("<p>x</div>", "Expected </p>, found </div>"),
        ("<!DOCTYPE html>", "Expected an element name"),
    ] {
        let (message, line, column) = rejection(html);
        assert!(message.contains(expected), "{html}: {message}");
        assert!(
            line.is_some() && column.is_some(),
            "{html} has a position: {message}"
        );
    }
    let report = configure("<p onclick=\"x\">no</p>", json!({}));
    assert_eq!(report["diagnostics"][0]["code"], "script.form-html");
    let (_, line, column) =
        rejection("<section>\n  <p>ok</p>\n  <p onclick=\"x\">no</p>\n</section>");
    assert_eq!((line, column), (Some(3), Some(3)));
}

#[test]
fn size_and_nesting_limits_apply() {
    let (message, _, _) = rejection(&"<div>".repeat(40));
    assert!(message.contains("deeper than 32"), "{message}");
    let (message, _, _) = rejection(&"<br>".repeat(1025));
    assert!(message.contains("More than 1024 elements"), "{message}");
    let report = configure(&"x".repeat(64 * 1024 + 1), json!({}));
    assert_eq!(report["diagnostics"][0]["code"], "script.form-limit");
}

#[test]
fn bit_checkboxes_bind_single_bits_of_int_inputs() {
    let report = configure(
        r#"<label><input data-pw-input="Threshold" type="checkbox" data-pw-bit="0"> Bit zero</label><label><input data-pw-input="Threshold" type="checkbox" data-pw-bit="7"> Bit seven</label>"#,
        json!({"Threshold": "129"}),
    );
    assert_eq!(report["valid"], true, "{report:#}");
    let out = report["formHtml"].as_str().unwrap();
    assert!(
        out.contains(r#"<input type="checkbox" data-pw-input="Threshold" data-pw-bit="7">"#),
        "{out}"
    );
    // The field is the int input itself; bit labels do not rename it.
    assert_eq!(
        report["form"]["fields"],
        json!([{"input":"Threshold","widget":"integer"}])
    );
    for (html, expected) in [
        (
            r#"<input data-pw-input="OnlySelected" type="checkbox" data-pw-bit="0">"#,
            "needs an int input",
        ),
        (
            r#"<input data-pw-input="Threshold" type="checkbox" data-pw-bit="63">"#,
            "0 to 62",
        ),
        (
            r#"<input data-pw-input="Threshold" type="checkbox" data-pw-bit="x">"#,
            "0 to 62",
        ),
        (r#"<p data-pw-bit="1">x</p>"#, "not allowed"),
    ] {
        let (message, _, _) = rejection(html);
        assert!(message.contains(expected), "{html}: {message}");
    }
}

const LISTS: &str = "Struct Rename\nstring From\nstring To\nint Priority = 50\narray<string, 0..3> Tags\nendstruct\nInput array<Rename, 1..5> Renames\nInput array<int> Levels = [1]\nScope File\nend\n";
fn lists(html: &str, args: Value) -> Value {
    check(LISTS, html, args)
}
const LIST_FORM: &str = r#"<section class="stack">
  <ol data-pw-input="Renames" aria-label="Bone renames" title="One row per bone" data-pw-max-items="3" class="grid">
    <li><div class="row">
      <label>New bone <input type="text" data-pw-field="To" placeholder="LArm_Hand"></label>
      <label>Old bone <select data-pw-field="From"><option value="Bip01 L Hand">Left hand</option><option value="Bip01 R Hand">Right hand</option></select></label>
      <label>Priority <input type="number" data-pw-field="Priority" min="0" max="100"></label>
      <ul data-pw-field="Tags" aria-label="Tags" data-pw-max-items="2"><li><label>Tag <input type="text" data-pw-entry></label></li></ul>
    </div></li>
  </ol>
  <label>Levels</label>
  <ul data-pw-input="Levels"><li><input type="number" data-pw-entry min="0" max="9" title="0-9"></li></ul>
</section>"#;

#[test]
fn bound_lists_become_list_fields_and_leave_a_placeholder() {
    let args = json!({"Renames": [{"From": "Bip01 L Hand", "To": "LArm_Hand", "Tags": []}]});
    let report = lists(LIST_FORM, args);
    assert_eq!(report["valid"], true, "{report}");
    let html = report["formHtml"].as_str().unwrap();
    assert!(html.contains(r#"<div class="pw-sf-list pw-sf-grid" aria-label="Bone renames" title="One row per bone" data-pw-list="Renames"></div>"#), "{html}");
    assert!(html.contains(r#"data-pw-list="Levels""#));
    // The placeholder never carries data-pw-input, so the panel cannot read it as a control.
    assert!(!html.contains("data-pw-input"), "{html}");
    // The entry template is consumed; only the placeholder reaches the page.
    assert!(
        !html.contains("data-pw-field") && !html.contains("<li>"),
        "{html}"
    );
    let form = &report["form"];
    assert_eq!(form["version"], 2);
    let renames = &form["fields"][0];
    assert_eq!(renames["widget"], "list");
    assert_eq!(renames["label"], "Bone renames");
    assert_eq!(renames["maxItems"], 3);
    let names: Vec<&str> = renames["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["To", "From", "Priority", "Tags"]);
    assert_eq!(renames["fields"][0]["label"], "New bone");
    assert_eq!(
        renames["fields"][1]["options"][1],
        json!({"label": "Right hand", "value": "Bip01 R Hand"})
    );
    assert_eq!(renames["fields"][2]["max"], "100");
    assert_eq!(renames["fields"][3]["widget"], "list");
    assert_eq!(
        renames["fields"][3]["entry"],
        json!({"widget": "text", "label": "Tag"})
    );
    assert_eq!(
        form["fields"][1]["entry"],
        json!({"widget": "integer", "hint": "0-9", "min": "0", "max": "9"})
    );
    // Values are checked against the template's controls.
    let bad = lists(
        LIST_FORM,
        json!({"Renames": [{"From": "Head", "To": "x", "Tags": []}], "Levels": ["12"]}),
    );
    assert!(
        bad["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("entry 1 field From is not one of the declared options"),
        "{bad}"
    );
    // Forms without lists still derive version 1.
    assert_eq!(
        configure(r#"<input data-pw-input="Notes">"#, json!({}))["form"]["version"],
        1
    );
}

#[test]
fn list_templates_are_checked_like_any_form() {
    let fails = |html: &str, needle: &str| {
        let report = lists(html, json!({}));
        assert_eq!(report["valid"], false, "{html}");
        let message = report["diagnostics"][0]["message"].as_str().unwrap();
        assert!(message.contains(needle), "{html}: {message}");
    };
    let row = |inner: &str| format!(r#"<ol data-pw-input="Renames"><li>{inner}</li></ol>"#);
    let all = r#"<input data-pw-field="From"><input data-pw-field="To"><input type="number" data-pw-field="Priority"><ul data-pw-field="Tags"><li><input data-pw-entry></li></ul>"#;
    fails(
        &row(&all.replace(r#"<input data-pw-field="To">"#, "")),
        "does not lay out field To",
    );
    fails(
        &row(&format!(r#"{all}<input data-pw-field="Nope">"#)),
        "no field Nope",
    );
    fails(
        &row(&all.replace(
            r#"type="number" data-pw-field="Priority""#,
            r#"data-pw-field="Priority""#,
        )),
        "incompatible with int",
    );
    fails(
        &row(&all.replace(
            r#"<input data-pw-field="From">"#,
            r#"<input data-pw-input="From">"#,
        )),
        "not data-pw-input",
    );
    fails(
        &row(&all.replace(
            r#"<input data-pw-field="From">"#,
            r#"<input data-pw-entry>"#,
        )),
        "name a field",
    );
    fails(
        &row(&all.replace(
            r#"<input data-pw-field="From">"#,
            r#"<input data-pw-field="From" onclick="x()">"#,
        )),
        "event handlers",
    );
    fails(
        &row(&all.replace(
            r#"<ul data-pw-field="Tags"><li><input data-pw-entry></li></ul>"#,
            r#"<input data-pw-field="Tags">"#,
        )),
        "is a list",
    );
    fails(
        &format!(r#"<ol data-pw-input="Renames"><li>{all}</li><li>{all}</li></ol>"#),
        "exactly one <li>",
    );
    fails(
        &format!(r#"<ol data-pw-input="Renames" data-pw-max-items="9"><li>{all}</li></ol>"#),
        "entry bounds",
    );
    fails(
        r#"<ul data-pw-input="Levels"><li><input type="number" data-pw-field="x"></li></ul>"#,
        "data-pw-entry",
    );
    fails(
        r#"<ul data-pw-input="Levels"><li><input type="number" data-pw-entry><input type="number" data-pw-entry></li></ul>"#,
        "one control per entry",
    );
    fails(
        r#"<ul data-pw-input="Levels"><li><p>No control</p></li></ul>"#,
        "needs one control",
    );
    fails(
        r#"<input data-pw-input="Levels" type="number">"#,
        "needs a list widget",
    );
    fails(
        r#"<ul data-pw-input="Levels"><li><input type="number" data-pw-entry></li></ul><ul data-pw-input="Levels"><li><input type="number" data-pw-entry></li></ul>"#,
        "already laid out",
    );
    fails(
        r#"<p><input type="text" data-pw-field="From"></p>"#,
        "data-pw-input",
    );
    fails(
        &row(&format!(r#"{all}<option value="x">x</option>"#)),
        "not allowed in a list entry",
    );
}

#[test]
fn list_templates_admit_layout_around_their_controls() {
    let html = r#"<ol data-pw-input="Renames"><li><details open><summary>Bones</summary><table><tr><td><label>From <input data-pw-field="From"></label></td><td><label>To <input data-pw-field="To"></label></td></tr></table></details><div class="row"><label>Priority <input type="number" data-pw-field="Priority"></label></div><ul data-pw-field="Tags"><li><span><input data-pw-entry></span></li></ul></li></ol>"#;
    let report = lists(
        html,
        json!({"Renames": [{"From": "a", "To": "b", "Tags": []}]}),
    );
    assert_eq!(report["valid"], true, "{report}");
    assert_eq!(
        report["form"]["fields"][0]["fields"][0],
        json!({"field": "From", "widget": "text", "label": "From"})
    );
}

#[test]
fn a_script_that_does_not_compile_reports_no_form() {
    let report = check("Scope File\nnope(\nend\n", "<p>x</p>", json!({}));
    assert_eq!(report["valid"], false);
    assert!(report.get("formHtml").is_none());
    assert!(report.get("form").is_none());
}

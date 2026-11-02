//! The desktop's rendering of sanitized script forms (`form_html::render`): host command
//! attributes, current values, select choices, bits and list placeholders. PatchWork-specific.
mod common;
use common::Fixture;
use pw_script::check_inputs_html;
use pw_script::form_html::render;
use serde_json::{json, Map, Value};

const SCRIPT: &str = "Input int Flags = 0\nInput float Scale = 1.5\nInput bool OnlySelected = false\nInput string Mode = \"fast\"\nInput string Notes = \"\"\nInput array<int> Levels = [1]\nScope File\nend\n";

/// The sanitized markup of `html` against [`SCRIPT`].
fn sanitized(html: &str) -> String {
    let f = Fixture::new();
    let report = serde_json::to_value(check_inputs_html(SCRIPT, "{}", html, &f.env())).unwrap();
    assert_eq!(report["valid"], true, "{report:#}");
    report["formHtml"].as_str().unwrap().to_owned()
}
fn values(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}
fn no_list(_: &str) -> String {
    String::new()
}

#[test]
fn text_number_range_and_textarea_carry_the_argument_command_and_their_value() {
    let html = sanitized(
        r#"<input data-pw-input="Mode"><input data-pw-input="Scale" type="number"><input data-pw-input="Scale" type="range" min="0" max="9"><textarea data-pw-input="Notes" rows="2"></textarea>"#,
    );
    let out = render(
        &html,
        &values(json!({"Mode": "exact", "Scale": "2.5", "Notes": "line"})),
        &[],
        &no_list,
    );
    let args = r#"data-args="{&quot;name&quot;:&quot;Mode&quot;}""#;
    assert!(
        out.contains(&format!(
            r#"<input class="input" data-pw-input="Mode" data-input-cmd="script_arg" {args} value="exact">"#
        )),
        "{out}"
    );
    assert!(
        out.contains(r#"<input class="input" type="number" data-pw-input="Scale" data-input-cmd="script_arg" data-args="{&quot;name&quot;:&quot;Scale&quot;}" value="2.5">"#),
        "{out}"
    );
    assert!(
        out.contains(r#"<input class="pw-sf-range" type="range" min="0" max="9" data-pw-input="Scale" data-input-cmd="script_arg" data-args="{&quot;name&quot;:&quot;Scale&quot;}" value="2.5">"#),
        "{out}"
    );
    assert!(
        out.contains(r#"data-args="{&quot;name&quot;:&quot;Notes&quot;}">line</textarea>"#),
        "{out}"
    );
    // A value the arguments leave out renders empty.
    let out = render(&html, &Map::new(), &[], &no_list);
    assert!(
        out.contains(r#"value="">"#) && out.contains("></textarea>"),
        "{out}"
    );
}

#[test]
fn values_are_html_escaped() {
    let html = sanitized(
        r#"<input data-pw-input="Mode"><textarea data-pw-input="Notes"></textarea><select data-pw-input="Mode"><option value="fast">Fast</option></select>"#,
    );
    let hostile = r#""><script>alert(1)</script>&"#;
    let out = render(
        &html,
        &values(json!({"Mode": hostile, "Notes": "</textarea><img src=x>"})),
        &[],
        &no_list,
    );
    assert!(!out.contains("<script>") && !out.contains("<img"), "{out}");
    assert!(
        out.contains(r#"value="&quot;&gt;&lt;script&gt;alert(1)&lt;/script&gt;&amp;""#),
        "{out}"
    );
    assert!(
        out.contains("&lt;/textarea&gt;&lt;img src=x&gt;</textarea>"),
        "{out}"
    );
    // The unlisted current value stays as an extra option, escaped in value and label.
    assert!(
        out.contains(r#"<option value="&quot;&gt;&lt;script&gt;alert(1)&lt;/script&gt;&amp;" selected>&quot;&gt;&lt;script&gt;"#),
        "{out}"
    );
}

#[test]
fn checkboxes_toggle_and_show_their_state() {
    let html =
        sanitized(r#"<label><input data-pw-input="OnlySelected" type="checkbox"> Only</label>"#);
    let on = render(&html, &values(json!({"OnlySelected": true})), &[], &no_list);
    assert!(
        on.contains(r#"<input type="checkbox" data-pw-input="OnlySelected" data-cmd="script_arg_toggle" data-args="{&quot;name&quot;:&quot;OnlySelected&quot;}" checked>"#),
        "{on}"
    );
    // The wire spelling of a bool is accepted too.
    let text = render(
        &html,
        &values(json!({"OnlySelected": "true"})),
        &[],
        &no_list,
    );
    assert!(text.contains(" checked>"), "{text}");
    let off = render(
        &html,
        &values(json!({"OnlySelected": false})),
        &[],
        &no_list,
    );
    assert!(!off.contains("checked"), "{off}");
}

#[test]
fn bit_checkboxes_toggle_one_bit_of_their_int() {
    let html = sanitized(
        r#"<input data-pw-input="Flags" type="checkbox" data-pw-bit="0"><input data-pw-input="Flags" type="checkbox" data-pw-bit="1"><input data-pw-input="Flags" type="checkbox" data-pw-bit="7">"#,
    );
    let out = render(&html, &values(json!({"Flags": "129"})), &[], &no_list);
    let bit = |n: u8| {
        format!(
            r#"data-pw-bit="{n}" data-cmd="script_arg_bit" data-args="{{&quot;bit&quot;:{n},&quot;name&quot;:&quot;Flags&quot;}}""#
        )
    };
    assert!(out.contains(&format!("{} checked>", bit(0))), "{out}");
    assert!(out.contains(&format!("{}>", bit(1))), "{out}");
    assert!(out.contains(&format!("{} checked>", bit(7))), "{out}");
    // An int that does not parse sets no bit.
    let out = render(&html, &values(json!({"Flags": "x"})), &[], &no_list);
    assert!(!out.contains("checked"), "{out}");
}

#[test]
fn selects_mark_the_current_option_and_add_the_hosts_choices() {
    let html = sanitized(
        r#"<select data-pw-input="Mode"><option value="fast">Fast</option><option value="exact">Exact</option></select>"#,
    );
    let choices = vec![(
        "Mode".to_string(),
        vec![
            ("exact".to_string(), "Duplicate".to_string()),
            ("lazy".to_string(), "Lazy <slow>".to_string()),
        ],
    )];
    let out = render(&html, &values(json!({"Mode": "lazy"})), &choices, &no_list);
    assert_eq!(
        out,
        r#"<select class="input" data-pw-input="Mode" data-input-cmd="script_arg" data-args="{&quot;name&quot;:&quot;Mode&quot;}"><option value="fast">Fast</option><option value="exact">Exact</option><option value="lazy" selected>Lazy &lt;slow&gt;</option></select>"#
    );
    // Choices for other inputs are ignored; a listed value adds no extra option.
    let other = vec![(
        "Notes".to_string(),
        vec![("n".to_string(), "N".to_string())],
    )];
    let out = render(&html, &values(json!({"Mode": "exact"})), &other, &no_list);
    assert!(!out.contains(r#"value="n""#), "{out}");
    assert!(
        out.contains(r#"<option value="exact" selected>Exact</option></select>"#),
        "{out}"
    );
    // A current value nothing lists stays as an extra, selected option.
    let out = render(&html, &values(json!({"Mode": "manual"})), &[], &no_list);
    assert!(
        out.ends_with(r#"<option value="manual" selected>manual</option></select>"#),
        "{out}"
    );
}

#[test]
fn list_placeholders_are_filled_by_the_host() {
    let html = sanitized(
        r#"<section class="stack"><ul data-pw-input="Levels" class="grid"><li><input type="number" data-pw-entry></li></ul></section>"#,
    );
    let out = render(&html, &Map::new(), &[], &|input| {
        format!(r#"<div class="list-host" data-input="{input}"></div>"#)
    });
    assert_eq!(
        out,
        r#"<section class="pw-sf-stack"><div class="pw-sf-list pw-sf-grid" data-pw-list="Levels"><div class="list-host" data-input="Levels"></div></div></section>"#
    );
}

#[test]
fn layout_round_trips_unchanged() {
    let html = sanitized(
        r#"<section class="stack"><h3>A &amp; B</h3><details open><summary>More</summary><table><tr><th colspan="2" title="t">x</th></tr></table></details><p class="muted">1 &lt; 2<br>3</p></section>"#,
    );
    assert_eq!(render(&html, &Map::new(), &[], &no_list), html);
}

#[test]
fn no_author_attribute_survives_rendering() {
    // Markup that never went through the sanitizer: render keeps only what the sanitizer
    // emits and adds only the host's attributes.
    let raw = r#"<p onclick="x()" style="color:red" id="p" class="pw-sf-note evil">t</p><input data-pw-input="Mode" onfocus="x()" value="author" name="n" data-input-cmd="steal" data-args="{}" data-cmd="steal" type="text"><input type="file" data-pw-input="Mode"><div data-cmd="steal">d</div><input onclick="x()"><option value="loose">o</option><textarea data-pw-input="Notes">author</textarea>"#;
    let out = render(
        raw,
        &values(json!({"Mode": "m", "Notes": "n"})),
        &[],
        &no_list,
    );
    for gone in [
        "onclick",
        "onfocus",
        "style",
        "id=",
        "evil",
        "author",
        "name=\"n\"",
        "steal",
        "file",
        "loose",
    ] {
        assert!(!out.contains(gone), "{gone} survived: {out}");
    }
    assert!(out.contains(r#"<p class="pw-sf-note">t</p>"#), "{out}");
    assert!(
        out.contains(r#"value="m""#) && out.contains(">n</textarea>"),
        "{out}"
    );
    // A sanitized form's template attributes are gone before rendering, too.
    let html = sanitized(
        r#"<ul data-pw-input="Levels"><li><input type="number" data-pw-entry></li></ul>"#,
    );
    let out = render(&html, &Map::new(), &[], &no_list);
    assert!(
        !out.contains("data-pw-entry") && !out.contains("<li>"),
        "{out}"
    );
}

#[test]
fn markup_that_does_not_parse_renders_nothing() {
    let none = Map::new();
    assert_eq!(render("<p>open", &none, &[], &no_list), "");
    assert_eq!(render("<script>x</script>", &none, &[], &no_list), "");
    assert_eq!(render(&"<div>".repeat(40), &none, &[], &no_list), "");
}

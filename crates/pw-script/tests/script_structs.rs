//! Script structs and array size limits: declarations, values, assignment through fields,
//! struct inputs with bounds and defaults, and forms that lay out struct fields (Nif Kit
//! `tests/script_structs.rs`).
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
fn invalid(source: &str) -> String {
    let r = Fixture::new().validate(source);
    assert!(!r.valid, "{source} should not compile");
    r.diagnostics[0].message.clone()
}
fn valid(source: &str) -> bool {
    Fixture::new().validate(source).valid
}
fn run(source: &str, args: Value) -> Result<Vec<String>, String> {
    Fixture::new().reports(source, args)
}

const RENAME: &str = "Struct Rename\nstring From\nstring To\nint Priority = 50\narray<string, 0..3> Tags = [\"a\"]\nendstruct\n";

#[test]
fn struct_fields_nest_by_value_and_start_at_their_defaults() {
    let source = [
        "Struct Rule\nstring Mode = \"rest\"\nfloat Scale = 1.0\nendstruct",
        "Struct Bone\nstring Name\nRule Move\nendstruct",
        "Scope File",
        "Bone b",
        "report(b.Move.Mode)",
        "b.Move.Mode = \"sourceDelta\"",
        "Rule r = b.Move",
        "r.Scale = 2.0",
        "report(b.Move.Scale)",
        "b.Move = r",
        "array<Bone> bones = [b]",
        "bones[0].Move.Mode = \"rest\"",
        "report(b)",
        "report(bones[0].Move)",
        "end",
    ]
    .join("\n");
    assert_eq!(
        run(&source, json!({})).unwrap(),
        [
            "rest",
            "1.0",
            r#"{"Move":{"Mode":"sourceDelta","Scale":2.0},"Name":""}"#,
            r#"{"Mode":"rest","Scale":2.0}"#,
        ]
    );
}

#[test]
fn local_structs_read_write_and_copy_by_value() {
    let source = format!(
        "{RENAME}Scope File\n{}\nend",
        [
            "Rename r",
            "report(r.Priority)",
            "report(length(r.Tags))",
            "r.From = \"Bip01 L Hand\"",
            "r.To = \"LArm_Hand\"",
            "r.Tags[0] = \"hand\"",
            "array<Rename> rows = [r, r]",
            "rows[1].Priority = 7",
            "report(rows[0].Priority + rows[1].Priority)",
            "For (Rename row : rows)",
            "row.From = \"changed\"",
            "loop",
            "report(rows[0].From)",
            "report(toString(r))",
            "report(r)",
        ]
        .join("\n")
    );
    assert_eq!(
        run(&source, json!({})).unwrap(),
        [
            "50",
            "1",
            "57",
            // A loop variable is a copy; changing it leaves the array unchanged.
            "Bip01 L Hand",
            r#"{"From":"Bip01 L Hand","Priority":50,"Tags":["hand"],"To":"LArm_Hand"}"#,
            r#"{"From":"Bip01 L Hand","Priority":50,"Tags":["hand"],"To":"LArm_Hand"}"#,
        ]
    );
}

#[test]
fn declaration_and_type_errors() {
    let body = |line: &str| format!("{RENAME}Scope File\n{line}\nend");
    assert!(invalid(&body("Rename r\nstring s = r.Missing")).contains("no field Missing"));
    assert!(invalid(&body("Rename r\nr.Priority = \"x\"")).contains("Expected Int, found String"));
    assert!(invalid(&body("Rename a\nRename b\nbool same = a == b")).contains("incompatible"));
    assert!(invalid(&body("Other o")).contains("Unknown type or statement Other"));
    assert!(invalid(&body("int Rename = 1")).contains("reserved"));
    assert!(invalid(&body("array<string, 2> pair = [\"a\", \"b\"]")).contains("Array sizes belong"));
    assert!(invalid("Struct A\nstring x\nstring x\nendstruct\nScope File\nend").contains("twice"));
    assert!(invalid(
        "Struct A\nstring x\nendstruct\nStruct A\nstring y\nendstruct\nScope File\nend"
    )
    .contains("declared twice"));
    assert!(invalid("Struct A\nendstruct\nScope File\nend").contains("at least one field"));
    assert!(invalid(
        "Struct A\nstring x\nendstruct\nStruct B\nA inner = \"\"\nendstruct\nScope File\nend"
    )
    .contains("no literal form"));
    // Input forms carry arrays of structs, so no struct an input reaches nests a single one.
    assert!(invalid(
        "Struct A\nstring x\nendstruct\nStruct B\nA inner\nendstruct\nInput array<B> rows = []\nScope File\nend"
    )
    .contains("uses B, whose field inner holds one struct"));
    // A struct may use only earlier structs, so it cannot contain itself.
    assert!(
        invalid("Struct A\narray<A> more\nendstruct\nScope File\nend").contains("Unknown type A")
    );
    assert!(invalid("Struct A\njson j\nendstruct\nScope File\nend").contains("hold string"));
    assert!(invalid("Struct int\nstring x\nendstruct\nScope File\nend").contains("reserved"));
    assert!(invalid("Struct A\nstring x\nScope File\nend").contains("endstruct"));
    assert!(
        invalid("Struct A\narray<int, 3..2> x\nendstruct\nScope File\nend").contains("min <= max")
    );
    assert!(
        invalid("Struct A\narray<int, 0..1001> x\nendstruct\nScope File\nend").contains("<= 1000")
    );
    assert!(
        invalid("Struct A\narray<int, 2> x = [1]\nendstruct\nScope File\nend")
            .contains("At least 2")
    );
    // Ranges lex apart from numbers; ordinary floats are unchanged.
    assert!(valid(
        "Struct A\narray<int, 1..3> x = [1]\nfloat f = 1.5\nendstruct\nScope File\nend"
    ));
}

#[test]
fn struct_inputs_bind_with_defaults_bounds_and_paths() {
    let f = Fixture::new();
    let source = format!("{RENAME}Input array<Rename, 1..2> Renames\nScope File\nFor (Rename row : Renames)\nreport(row.From + \">\" + row.To + \" \" + toString(row.Priority) + \" \" + join(row.Tags, \"+\"))\nloop\nend");
    let meta = serde_json::to_value(f.validate(&source)).unwrap()["metadata"].clone();
    assert_eq!(meta["inputs"][0]["type"], "array<Rename>");
    assert_eq!(meta["inputs"][0]["minItems"], 1);
    assert_eq!(meta["inputs"][0]["maxItems"], 2);
    assert_eq!(meta["structs"][0]["name"], "Rename");
    assert_eq!(
        meta["structs"][0]["fields"][2],
        json!({"name": "Priority", "type": "int", "default": "50"})
    );
    assert_eq!(meta["structs"][0]["fields"][3]["maxItems"], 3);
    // Changing a field changes the schema fingerprint.
    let other =
        serde_json::to_value(f.validate(&source.replace("int Priority = 50", "int Priority = 51")))
            .unwrap();
    assert_ne!(
        other["metadata"]["schemaFingerprint"],
        meta["schemaFingerprint"]
    );
    let args = json!({"Renames": [{"From": "a", "To": "b"}, {"From": "c", "To": "d", "Priority": "7", "Tags": []}]});
    let bound = report(&f, &source, args.clone(), None);
    assert_eq!(bound["valid"], true, "{bound}");
    // Omitted fields take their defaults in the normalized arguments.
    assert_eq!(
        bound["arguments"]["values"]["Renames"][0],
        json!({"From": "a", "To": "b", "Priority": "50", "Tags": ["a"]})
    );
    assert_eq!(run(&source, args).unwrap(), ["a>b 50 a", "c>d 7 "]);
    for (args, needle) in [
        (json!({"Renames": []}), "At least 1"),
        (
            json!({"Renames": [{"From": "a", "To": "b"}, {"From": "a", "To": "b"}, {"From": "a", "To": "b"}]}),
            "At most 2",
        ),
        (
            json!({"Renames": [{"From": "a"}]}),
            "Entry 1: Field To is missing",
        ),
        (
            json!({"Renames": [{"From": "a", "To": "b", "Extra": "x"}]}),
            "no field Extra",
        ),
        (
            json!({"Renames": [{"From": "a", "To": "b", "Priority": "x"}]}),
            "Entry 1: Field Priority",
        ),
        (
            json!({"Renames": [{"From": "a", "To": "b", "Tags": ["1", "2", "3", "4"]}]}),
            "Field Tags: At most 3",
        ),
        (json!({"Renames": ["a"]}), "JSON object"),
    ] {
        let r = report(&f, &source, args.clone(), None);
        assert_eq!(r["diagnostics"][0]["input"], "Renames", "{args}");
        let message = r["diagnostics"][0]["message"].as_str().unwrap();
        assert!(message.contains(needle), "{args}: {message}");
    }
    assert!(
        invalid(&format!("{RENAME}Input Rename One\nScope File\nend"))
            .contains("array of that struct")
    );
    assert!(invalid(&format!(
        "{RENAME}Input array<Rename> R = [\"a\"]\nScope File\nend"
    ))
    .contains("defaults to []"));
    assert!(valid(&format!(
        "{RENAME}Input array<Rename> R = []\nScope File\nend"
    )));
    let deep = "Struct Inner\narray<int> xs\nendstruct\nStruct Outer\narray<Inner> inner\nendstruct\nInput array<Outer> O\nScope File\nend";
    assert!(invalid(deep).contains("more than 2 deep"));
    // Scalar arrays accept sizes too.
    let pair = "Input array<string, 2> Pair\nScope File\nend";
    assert_eq!(
        report(&f, pair, json!({"Pair": ["a", "b"]}), None)["valid"],
        true
    );
    assert!(
        report(&f, pair, json!({"Pair": ["a"]}), None)["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("At least 2")
    );
}

#[test]
fn forms_lay_out_every_struct_field_and_only_narrow_bounds() {
    let f = Fixture::new();
    let source = format!("{RENAME}Input array<Rename, 1..5> Renames\nScope File\nend");
    let args = json!({"Renames": [{"From": "a", "To": "b"}]});
    let form = |list: Value| Some(json!({"version": 2, "fields": [list]}));
    let good = json!({"input": "Renames", "widget": "list", "maxItems": 3, "fields": [
        {"field": "To", "widget": "text", "label": "New bone"},
        {"field": "From", "widget": "select", "options": [{"label": "Left hand", "value": "a"}]},
        {"field": "Priority", "widget": "integer", "min": "0", "max": "100"},
        {"field": "Tags", "widget": "list", "maxItems": 2, "entry": {"widget": "text"}}
    ]});
    assert_eq!(
        report(&f, &source, args.clone(), form(good.clone()))["valid"],
        true
    );
    for (args, needle) in [
        (
            json!({"Renames": [{"From": "z", "To": "b"}]}),
            "entry 1 field From is not one of the declared options",
        ),
        (
            json!({"Renames": [{"From": "a", "To": "b", "Priority": "101"}]}),
            "entry 1 field Priority exceeds",
        ),
        (
            json!({"Renames": [{"From": "a", "To": "b", "Tags": ["x", "y", "z"]}]}),
            "entry 1 field Tags allows at most 2",
        ),
    ] {
        let r = report(&f, &source, args.clone(), form(good.clone()));
        let message = r["diagnostics"][0]["message"].as_str().unwrap_or_default();
        assert!(message.contains(needle), "{args}: {message}");
    }
    let with = |change: &dyn Fn(&mut Value)| {
        let mut list = good.clone();
        change(&mut list);
        report(&f, &source, args.clone(), form(list))["diagnostics"][0]["message"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    assert!(with(&|l| {
        l["fields"].as_array_mut().unwrap().pop();
    })
    .contains("does not lay out field Tags"));
    assert!(with(&|l| l["fields"][0]["field"] = json!("Nope")).contains("no field Nope"));
    assert!(with(&|l| l["fields"][0]["field"] = json!("From")).contains("appears twice"));
    assert!(with(&|l| l["fields"][2]["widget"] = json!("text")).contains("incompatible with int"));
    assert!(with(&|l| l["fields"][3]["widget"] = json!("text")).contains("needs a list widget"));
    assert!(with(&|l| l["fields"][3]["maxItems"] = json!(4)).contains("entry bounds"));
    assert!(with(&|l| l["maxItems"] = json!(6)).contains("entry bounds"));
    assert!(with(&|l| l["minItems"] = json!(0)).contains("entry bounds"));
    assert!(with(&|l| l["entry"] = json!({"widget": "text"})).contains("lays out its fields"));
    assert!(with(&|l| {
        l["fields"][1].as_object_mut().unwrap().remove("field");
    })
    .contains("names its field"));
    // Without fields the form still checks bounds; the panel generates the controls.
    assert_eq!(
        report(
            &f,
            &source,
            args.clone(),
            form(json!({"input": "Renames", "widget": "list"}))
        )["valid"],
        true
    );
    let scalars = "Input array<int> Levels\nScope File\nend";
    let r = report(
        &f,
        scalars,
        json!({"Levels": []}),
        form(json!({"input": "Levels", "widget": "list", "fields": []})),
    );
    assert!(r["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("one entry control"));
}

#[test]
fn review_fixes_sized_fields_and_borrowed_reads() {
    // A sized array field starts empty without a default, so a minimum needs one.
    assert!(
        invalid("Struct A\narray<int, 1..3> xs\nendstruct\nScope File\nend")
            .contains("needs a default with at least 1")
    );
    assert!(valid(
        "Struct A\narray<int, 1..3> xs = [7]\nendstruct\nScope File\nA a\nreport(a.xs[0])\nend"
    ));
    // Reads through indexes and fields return copies of just the addressed value.
    let source = format!(
        "{RENAME}Scope File
Rename r
array<Rename> rows = [r, r]
rows[1].Tags[0] = \"deep\"
report(rows[1].Tags[0])
report(rows[0].Tags[0])
string t = rows[1].Tags[0]
t = \"copy\"
report(rows[1].Tags[0])
int i = 2
report(rows[i].From)
end"
    );
    let err = run(&source, json!({})).unwrap_err();
    assert!(err.contains("Array index is out of bounds"), "{err}");
    let ok = source.replace("int i = 2", "int i = 1");
    assert_eq!(run(&ok, json!({})).unwrap(), ["deep", "a", "deep", ""]);
}

#[test]
fn struct_array_fields_bind_their_minimum_and_errors_keep_their_order() {
    let f = Fixture::new();
    // Arrays of structs have no literal default; their minimum applies at binding.
    let nested = "Struct B\nstring n\nendstruct\nStruct A\narray<B, 1..3> items\nendstruct\nInput array<A> As\nScope File\nA local\nreport(length(local.items))\nend";
    assert!(valid(nested));
    assert_eq!(
        report(&f, nested, json!({"As": [{"items": [{"n": "x"}]}]}), None)["valid"],
        true
    );
    let short = report(&f, nested, json!({"As": [{"items": []}]}), None);
    assert!(
        short["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("Field items: At least 1"),
        "{short}"
    );
    assert_eq!(run(nested, json!({"As": []})).unwrap(), ["0"]);
    // The first failing step reports first: an out-of-bounds receiver before a bad index.
    let order = format!("{RENAME}Scope File\nRename r\narray<Rename> rows = [r]\nstring t = rows[9].Tags[toInt(\"x\")]\nend");
    let err = run(&order, json!({})).unwrap_err();
    assert!(err.contains("Array index is out of bounds"), "{err}");
}

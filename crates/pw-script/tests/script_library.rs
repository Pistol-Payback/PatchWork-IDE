//! General language additions: built-in functions, bitwise operators, hex literals, reports
//! and field access on blocks (Nif Kit `tests/script_library.rs`).
mod common;
use common::{block, blocks, file, Fixture};
use serde_json::json;

/// Report lines of a file-scope script body.
fn reports(body: &str) -> Vec<String> {
    let f = Fixture::new();
    let source = format!("Scope File\n{body}\nend");
    let checked = f.validate(&source);
    assert!(
        checked.valid,
        "{source}: {:?}",
        checked.diagnostics.first().map(|d| &d.message)
    );
    f.reports(&source, json!({})).unwrap()
}
fn invalid(body: &str) -> String {
    let report = Fixture::new().validate(&format!("Scope File\n{body}\nend"));
    assert!(!report.valid, "{body} should not compile");
    report.diagnostics[0].message.clone()
}
fn fails(body: &str) -> String {
    Fixture::new()
        .reports(&format!("Scope File\n{body}\nend"), json!({}))
        .unwrap_err()
}

#[test]
fn hex_literals_bitwise_operators_and_precedence() {
    assert_eq!(
        reports("report(0xFF)\nreport(1 | 2 & 3)\nreport(1 + 2 << 1)\nreport(~0 & 0xFF)\nreport(6 ^ 3)\nreport(0x80000000 >> 31)\nreport(-8 >> 1)\nreport(1 << 63)\nreport(toHex(255 | 256))"),
        ["255", "3", "6", "255", "5", "1", "-4", "-9223372036854775808", "0x1FF"]
    );
    // Nested array types still lex with shifts in the language.
    assert!(
        Fixture::new()
            .validate("Scope File\narray<array<int>> grid = [[1 << 2]]\nend")
            .valid
    );
    invalid("int x = 1.5 & 1");
    assert!(invalid("bool b = true | false").contains("incompatible"));
    assert!(fails("int x = 1 << 64").contains("0..63"));
}

#[test]
fn string_number_and_conversion_functions() {
    assert_eq!(
        reports(concat!(
            "string p = \"Textures\\\\Wall_N.dds\"\n",
            "report(lower(p))\nreport(upper(\"ab\"))\nreport(length(p))\nreport(trim(\"  x \"))\n",
            "report(contains(lower(p), \"wall\"))\nreport(startsWith(p, \"Tex\"))\nreport(endsWith(p, \".dds\"))\n",
            "report(indexOf(p, \"\\\\\"))\nreport(substring(p, 9, 4))\nreport(replace(p, \"_N\", \"_d\"))\n",
            "array<string> parts = split(\"a,b,c\", \",\")\nreport(length(parts))\nreport(join(parts, \"+\"))\n",
            "report(abs(-3))\nreport(min(2, 7))\nreport(max(2, 7.5))\nreport(round(2.5))\nreport(floor(-1.5))\n",
            "report(sqrt(16))\nreport(round(degrees(atan2(1, 1))))\nreport(toInt(\"0x10\"))\nreport(toInt(-2.9))\n",
            "report(toFloat(\"1.25\"))\nreport(toString(true))\nreport(\"n=\" + toString(3))\n",
            "report(toFixed(2.3456, 2))\nreport(toFixed(-0.0001, 2))\nreport(length(sort([3, 1, 2])))",
        )),
        [
            "textures\\wall_n.dds", "AB", "19", "x", "true", "true", "true", "8", "Wall",
            "Textures\\Wall_d.dds", "3", "a+b+c", "3", "2", "7.5", "3.0", "-2.0", "4.0", "45.0",
            "16", "-2", "1.25", "true", "n=3", "2.35", "0.00", "3",
        ]
    );
    assert_eq!(
        reports("array<string> s = sort([\"b\", \"a\", \"c\"])\nreport(join(s, \"\"))\narray<int> n = append(range(3), 9)\nreport(length(n))\nreport(n[3])"),
        ["abc", "4", "9"]
    );
    for body in [
        "string s = substring(\"abc\", 2, 5)",
        "float f = sqrt(-1)",
        "int i = toInt(\"x\")",
        "string s = replace(\"a\", \"\", \"b\")",
        "array<int> r = range(10001)",
    ] {
        fails(body);
    }
    assert!(invalid("contains(\"a\", \"b\")").contains("unused"));
    assert!(invalid("int n = length(5)").contains("length"));
    assert!(invalid("int n = nope(1)").contains("not defined"));
    assert!(invalid("int length = 1").contains("reserved"));
    assert!(invalid("report(this)").contains("scalar"));
}

#[test]
fn field_access_reads_and_writes_block_values() {
    let f = Fixture::new();
    let source = concat!(
        "Scope File\n",
        "For (block Entry : this.SelectedBlocks)\n",
        "if Entry.Is(\"code.function\")\n",
        "json t = Entry.Field(\"threshold\")\n",
        "report(toHex(t.GetInt(\"\")))\n",
        "Entry.SetField(\"threshold\", t.GetInt(\"\") | 0x81)\n",
        "Entry.SetField(\"labels\", [\"a\", \"b\"])\n",
        "Entry.SetField(\"extra\", toJson(\"{\\\"k\\\": [1, 2]}\"))\n",
        "endif\n",
        "if Entry.Type == \"code.unit\"\n",
        "report(Entry.Name + \" declared=\" + toString(Entry.Field(\"declared\")))\n",
        "Entry.SetField(\"declared\", null)\n",
        "endif\n",
        "loop\nend",
    );
    let result = f.run(source, json!({}), file());
    assert!(result.error.is_none(), "{:?}", result.error);
    assert!(result.changed);
    assert_eq!(result.reports(), ["0x0", "beta declared=false"]);
    let f1 = block(&result.candidate, "f1");
    assert_eq!(f1.fields["threshold"], 0x81);
    assert_eq!(f1.fields["labels"], json!(["a", "b"]));
    assert_eq!(f1.fields["extra"], json!({"k": [1, 2]}));
    // `null` removes a field.
    assert!(!block(&result.candidate, "u2")
        .fields
        .contains_key("declared"));
}

#[test]
fn edits_that_break_the_block_model_are_refused() {
    let f = Fixture::new();
    for (body, rule) in [
        (
            "this.Block(\"f1\").SetField(\"threshold\", \"high\")",
            "block.field-type",
        ),
        (
            "this.Block(\"f1\").SetField(\"nope\", 1)",
            "block.field-declared",
        ),
        (
            "this.Block(\"f1\").AddLink(\"nope\", this.Block(\"u2\"))",
            "block.link-declared",
        ),
    ] {
        let result = f.run(&format!("Scope File\n{body}\nend"), json!({}), file());
        let error = result.error.expect(body);
        assert_eq!(error.code, "script.invalid-candidate", "{body}");
        assert!(error.message.starts_with(rule), "{body}: {}", error.message);
        assert!(!result.changed);
        assert_eq!(
            result.candidate,
            common::container(),
            "a failed run changes nothing"
        );
    }
}

#[test]
fn block_scope_runs_only_on_selected_blocks() {
    let f = Fixture::new();
    let source = "Scope Block where this.Is(\"code.unit\")\nthis.SetField(\"label\", \"seen \" + this.Id)\nend";
    // Selecting only the module and the function leaves the plain unit out.
    let result = f.run(source, json!({}), blocks(&["f1", "m0"]));
    assert!(result.changed);
    assert_eq!(block(&result.candidate, "f1").fields["label"], "seen f1");
    assert_eq!(block(&result.candidate, "m0").fields["label"], "seen m0");
    assert!(!block(&result.candidate, "u2").fields.contains_key("label"));
    // An empty selection stays empty; a whole file runs on every block.
    let result = f.run(source, json!({}), blocks(&[]));
    assert!(!result.changed && result.error.is_none());
    let result = f.run(source, json!({}), file());
    assert_eq!(block(&result.candidate, "u2").fields["label"], "seen u2");
}

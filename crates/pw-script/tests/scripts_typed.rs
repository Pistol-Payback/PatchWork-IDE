//! Typed values, definite assignment, receivers and bounds (Nif Kit `tests/scripts_typed.rs`).
mod common;
use common::{block, container, file, Fixture};
use serde_json::json;

fn name_of(f: &Fixture, source: &str) -> String {
    let result = f.run(source, json!({}), file());
    assert!(result.error.is_none(), "{source}: {:?}", result.error);
    block(&result.candidate, "f1")
        .name
        .clone()
        .unwrap_or_default()
}

#[test]
fn object_property_method_and_scopes_are_equivalent() {
    let f = Fixture::new();
    for source in [
        "Name \"Rename\"\nScope Block where this.Type == \"code.function\"\nthis.Name = \"x\"\nend",
        "Scope Block where this.Type() == \"code.function\"\nstring previous = this.Name()\nthis.Name = \"x\"\nend",
        "Scope File\nstring wanted = \"code.function\"\nFor (block Entry : this.SelectedBlocks)\nif (Entry.Type == wanted)\nEntry.Name = \"x\"\nendif\nloop\nend",
    ] {
        assert!(f.validate(source).valid, "{source}");
        assert_eq!(name_of(&f, source), "x");
    }
}

#[test]
fn locals_arrays_conditionals_checked_arithmetic() {
    let f = Fixture::new();
    let source = "Scope File\narray<int> values = [1, 2, 3]\nvalues[1] = 21\nint result\nif true\nresult = values[1] * 2\nelse\nresult = 0\nendif\nblock Entry\nFor (Entry : this.SelectedBlocks)\nif Entry.Is(\"code.function\")\nEntry.SetField(\"threshold\", result)\nendif\nloop\nend";
    let result = f.run(source, json!({}), file());
    assert_eq!(block(&result.candidate, "f1").fields["threshold"], 42);
    for expr in [
        "9223372036854775807 + 1",
        "-9223372036854775808 / -1",
        "1 / 0",
    ] {
        let source = format!("Scope File\nint n = {expr}\nend");
        assert!(f.validate(&source).valid);
        let result = f.run(&source, json!({}), file());
        assert!(result.error.is_some(), "{expr}");
        assert_eq!(result.candidate, container());
    }
    for expr in ["1.0 / 0.0", "1e308 * 1e308"] {
        let result = f.run(
            &format!("Scope File\nfloat n = {expr}\nend"),
            json!({}),
            file(),
        );
        assert!(result.error.is_some(), "{expr}");
    }
}

#[test]
fn definite_assignment_and_type_errors_even_with_no_targets() {
    let f = Fixture::new();
    for body in [
        "int x\nint y = x",
        "int x\nif true\nx = 1\nendif\nint y = x",
        "int x\nFor (block e : this.SelectedBlocks)\nx = 1\nloop\nint y = x",
        "int x = true",
        "bool x = 1",
        "int x = 1\nif x\nendif",
        "block e = \"f1\"",
        "this = this",
        "int x = 1\nif true\nint x = 2\nendif",
        "array<int> x = [1, false]",
        "string x = this.Type",
        "For (int x : this.SelectedBlocks)\nloop",
    ] {
        let source = format!("Scope File\n{body}\nend");
        assert!(!f.validate(&source).valid, "accepted {source}");
    }
    assert!(
        !f.validate("Scope Block\nthis.Type = \"code.unit\"\nend")
            .valid
    );
    assert!(!f.validate("Scope Block\nthis.Id = \"x\"\nend").valid);
    assert!(!f.validate("Scope Block\nthis.Name = true\nend").valid);
    assert!(!f.validate("Scope Block\nthis.Is(\"code.unit\")\nend").valid);
    assert!(
        !f.validate("Scope Block\nbool b = this.Rename(\"x\")\nend")
            .valid
    );
}

#[test]
fn empty_scope_stays_empty_and_short_circuit_avoids_invalid_reads() {
    let f = Fixture::new();
    let result = f.run(
        "Scope Block\nthis.Name = \"x\"\nend",
        json!({}),
        common::blocks(&[]),
    );
    assert_eq!(result.candidate, container());
    // `GetInt` on a missing field would fail; `&&` never reaches it.
    let source = "Scope Block\nif this.Is(\"code.function\") && this.Field(\"threshold\").GetInt(\"\") >= 0\nthis.Name = \"x\"\nendif\nif false && this.Field(\"threshold\").GetInt(\"\") > 0\nthis.Name = \"y\"\nendif\nend";
    assert_eq!(name_of(&f, source), "x");
}

#[test]
fn bounded_source_expressions_and_arrays() {
    let f = Fixture::new();
    let long = format!("Scope File\nint x = {}\nend", vec!["1"; 1000].join(" + "));
    assert!(!f.validate(&long).valid);
    let deep = format!(
        "Scope File\nint x = {}1{}\nend",
        "(".repeat(40),
        ")".repeat(40)
    );
    assert!(!f.validate(&deep).valid);
    assert!(f.validate("Scope File\nint low = -9223372036854775808\narray<string> names = []\nfloat f = -2.5\nend").valid);
    for source in [
        "Scope File\narray<int> x = [1]\nint y = x[-1]\nend",
        "Scope File\narray<int> x = [1]\nx[2] = 42\nend",
    ] {
        assert!(f.run(source, json!({}), file()).error.is_some(), "{source}");
    }
}

#[test]
fn array_repetition_is_bounded_before_bulk_allocation() {
    let f = Fixture::new();
    let literal = "x".repeat(60000);
    let source = format!("Scope File\nstring text = \"{literal}\"\narray<string> a = [text,text,text,text,text,text,text,text]\narray<array<string>> b = [a,a,a,a,a,a,a,a,a,a,a,a,a,a,a,a]\nend");
    assert!(f.validate(&source).valid);
    let result = f.run(&source, json!({}), file());
    assert!(
        result.error.unwrap().message.contains("4194304 bytes"),
        "storage is bounded at 4 MiB"
    );
    assert_eq!(result.candidate, container());
}

#[test]
fn indexed_and_parenthesized_receivers_share_property_and_method_access() {
    let f = Fixture::new();
    for setter in [
        "Entries[1].Name = \"x\"",
        "Entries[1].SetField(\"label\", \"x\")",
        "(Entries[1]).SetField(\"label\", \"x\")",
        "this.SelectedBlocks[1].SetField(\"label\", \"x\")",
        "this.SelectedBlocks()[1].Name = \"x\"",
        "this.Block(\"f1\").SetField(\"label\", \"x\")",
    ] {
        let source = format!("Scope File\narray<block> Entries = this.SelectedBlocks\n{setter}\nstring name = Entries[1].Name()\nend");
        let checked = f.validate(&source);
        assert!(checked.valid, "{setter}: {:?}", checked.diagnostics);
        let result = f.run(&source, json!({}), file());
        assert!(result.changed, "{setter}: {:?}", result.error);
        let f1 = block(&result.candidate, "f1");
        assert!(
            f1.name.as_deref() == Some("x") || f1.fields.get("label") == Some(&json!("x")),
            "{setter}"
        );
    }
    assert_eq!(
        name_of(
            &f,
            "Scope Block where this.Is(\"code.function\")\n(this).Name = \"x\"\nend"
        ),
        "x"
    );
    assert_eq!(
        name_of(
            &f,
            "Scope Block where this.Is(\"code.function\")\n(this).SetField(\"label\", \"y\")\nthis.Name = \"x\"\nend"
        ),
        "x"
    );
}

//! Static validation (Nif Kit `tests/script_validation.rs`).
mod common;
use common::{container, file, Fixture};
use serde_json::json;

#[test]
fn validates_without_a_document_including_empty_loops() {
    let f = Fixture::new();
    assert!(f.validate("Scope Block\nstring t = this.Type\nend").valid);
    assert!(
        f.validate("Scope File\narray<block> all = this.Blocks\nend")
            .valid
    );
    assert!(
        f.validate("Scope File\nFor (block Entry : this.SelectedBlocks)\nloop\nend")
            .valid
    );
    for source in [
        "Scope Block\nthis.SetField(\"threshold\")\nend",
        "Scope File\nthis.Rename(\"x\")\nend",
        "Scope File\nstring s = this.Type\nend",
        "Scope File\nunregistered()\nend",
        "Scope File\nbool b = unknown.Is(\"x\")\nend",
        "Scope File\nFor (block Entry : walk(42, \"tree\"))\nloop\nend",
        "Scope File\nFor (block Entry : walk(this, \"tree\"))\nloop\nend",
        "Scope Block\nbool b = this.Is(1)\nend",
        "Scope Block\nthis.AddLink(\"members\", \"f1\")\nend",
    ] {
        assert!(!f.validate(source).valid, "{source}");
    }
}

#[test]
fn reports_parser_location_and_utf8_byte_limits() {
    let f = Fixture::new();
    let report = f.validate("# comment\nend");
    assert!(!report.valid);
    assert_eq!(report.diagnostics[0].code, "script.parse");
    assert_eq!(report.diagnostics[0].line, Some(2));
    assert_eq!(report.diagnostics[0].column, Some(1));
    assert!(
        f.validate(&format!("Scope File\n#{}\nend", "a".repeat(65519)))
            .valid
    );
    assert!(!f.validate(&format!("#{}", "a".repeat(65536))).valid);
    assert!(!f.validate(&format!("#{}", "🌴".repeat(16384))).valid);
}

#[test]
fn validation_and_execution_compile_share_rejection_before_any_mutation() {
    let f = Fixture::new();
    let source = "Scope Block\nthis.SetField(\"threshold\", this)\nthis.Rename(1)\nend";
    let report = f.validate(source);
    assert!(!report.valid);
    let result = f.run(source, json!({}), file());
    assert_eq!(result.error.unwrap().code, report.diagnostics[0].code);
    assert!(!result.changed);
    assert_eq!(result.candidate, container());
}

#[test]
fn nif_script_features_not_carried_over_are_diagnosed() {
    let f = Fixture::new();
    let code = |source: &str| f.validate(source).diagnostics[0].code.clone();
    assert_eq!(
        code("Resource skeleton Body = \"a.nif\"\nScope Run\nend"),
        "script.resource-unsupported"
    );
    for source in [
        "Scope File\nvec3 v\nend",
        "Scope File\narray<quat> q = []\nend",
        "Input transform T\nScope File\nend",
    ] {
        let report = f.validate(source);
        assert!(!report.valid, "{source}");
        assert!(
            report.diagnostics[0]
                .message
                .contains("math or engine type"),
            "{source}: {:?}",
            report.diagnostics
        );
    }
    for call in ["float d = dot(1, 2)", "json j = jev(\"x\")"] {
        let report = f.validate(&format!("Scope File\n{call}\nend"));
        assert_eq!(report.diagnostics[0].code, "script.unsupported", "{call}");
    }
}

#[test]
fn scripts_and_functions_have_no_presentation_or_headless_capabilities() {
    // Nif Kit `script_screenshot.rs`: absent from the language, whatever calls them.
    let f = Fixture::new();
    for call in ["screenshot(\"x\")", "navigate(\"x\")"] {
        assert!(
            !f.validate(&format!("Scope File\n{call}\nend")).valid,
            "{call}"
        );
    }
    let mut namespace = pw_script::Namespace::default();
    assert!(namespace
        .insert("Scope Function shoot\nscreenshot(\"x\")\nend")
        .is_ok());
    let env = pw_script::Env {
        namespace: &namespace,
        ..f.env()
    };
    let report = pw_script::validate("Scope File\nshoot()\nend", &env);
    assert!(!report.valid);
}

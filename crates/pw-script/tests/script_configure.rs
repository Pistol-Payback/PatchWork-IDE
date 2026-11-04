//! `Scope Configure` handlers and `Scope Run` scripts (Nif Kit `tests/script_configure.rs`).
mod common;
use common::{file, Fixture};
use pw_script::{configure, FileInfo, Target};
use serde_json::json;

const CONFIGURED: &str = r#"Name "Pick"
Input string Kind = ""
Input array<string> Source = []
Input string Main = ""
Input int Count = 0

Scope Configure
    array<string> picked = []
    array<string> names = []
    For (FileInfo f : Files)
        if f.blocks > 2
            set(Main, f.ref)
        else
            if f.selected
                picked = append(picked, f.ref)
            endif
        endif
        names = append(names, f.name)
    loop
    if length(picked) > 0
        set(Source, picked)
    endif
    For (FileInfo f : Files)
        if f.kind == "acf"
            set(Kind, f.kind)
        endif
    loop
    set(Count, length(Files))
    choices(Kind, ["acf", "unknown"], ["Concept file", "Other"])
    choices(Main, names)
    report("configured")
end

Scope Run
    report(toString(length(Source)) + " " + Main + " " + this.Path)
    report(length(this.Blocks))
end
"#;

fn info(name: &str, kind: &str, blocks: i64, selected: bool) -> FileInfo {
    FileInfo {
        name: name.into(),
        reference: format!("sel:{name}"),
        kind: kind.into(),
        blocks,
        selected,
    }
}

#[test]
fn a_configuration_handler_sets_inputs_and_choices_from_the_files() {
    let f = Fixture::new();
    let checked = f.validate(CONFIGURED);
    assert!(checked.valid, "{:?}", checked.diagnostics);
    let metadata = checked.metadata.unwrap();
    assert!(metadata.configure);
    assert_eq!(metadata.scope, pw_script::ScopeKind::Run);
    let files = [
        info("a.acf", "acf", 1, true),
        info("big.acf", "acf", 9, true),
        info("notes.txt", "unknown", 0, true),
        info("extra.acf", "acf", 0, false),
    ];
    let configured = configure(CONFIGURED, "{}", &files, &f.env());
    assert!(
        configured.diagnostics.is_empty(),
        "{:?}",
        configured.diagnostics
    );
    assert_eq!(configured.values["Kind"], "acf");
    assert_eq!(configured.values["Main"], "sel:big.acf");
    assert_eq!(
        configured.values["Source"],
        json!(["sel:a.acf", "sel:notes.txt"])
    );
    assert_eq!(configured.values["Count"], "4");
    assert_eq!(configured.reports, ["configured"]);
    let kinds: Vec<_> = configured.choices[0]
        .options
        .iter()
        .map(|c| (c.value.as_str(), c.label.as_str()))
        .collect();
    assert_eq!(configured.choices[0].input, "Kind");
    assert_eq!(kinds, [("acf", "Concept file"), ("unknown", "Other")]);
    assert_eq!(configured.choices[1].input, "Main");
    assert_eq!(configured.choices[1].options.len(), 4);
    assert_eq!(configured.choices[1].options[0].label, "a.acf");
    // A script without a handler configures nothing.
    assert_eq!(
        configure("Scope File\nend", "{}", &files, &f.env()),
        Default::default()
    );
    // FileInfo serializes `reference` as `ref`.
    assert_eq!(serde_json::to_value(&files[0]).unwrap()["ref"], "sel:a.acf");
}

#[test]
fn configuration_failures_are_reported_and_set_nothing() {
    let f = Fixture::new();
    let looping = "Scope Configure\n    For (int i : range(10000))\n        For (int j : range(100))\n        loop\n    loop\nend\nScope File\nend";
    let out = configure(looping, "{}", &[], &f.env());
    assert!(out.values.is_empty());
    assert_eq!(out.diagnostics[0].code, "script.limit");
    assert!(
        out.diagnostics[0].message.contains("100000"),
        "{:?}",
        out.diagnostics
    );
    let required = "Input string S\nScope Configure\n    set(S, \"x\")\nend\nScope File\nend";
    assert_eq!(
        configure(required, "{}", &[], &f.env()).diagnostics[0]
            .input
            .as_deref(),
        Some("S")
    );
    let many: Vec<FileInfo> = (0..1001)
        .map(|i| info(&i.to_string(), "acf", 0, true))
        .collect();
    assert!(configure(CONFIGURED, "{}", &many, &f.env()).diagnostics[0]
        .message
        .contains("1000 files"));
}

#[test]
fn configuration_handlers_are_checked_like_scripts() {
    let f = Fixture::new();
    let refused = |source: &str, needle: &str| {
        let checked = f.validate(source);
        assert!(!checked.valid, "{source}");
        let message = &checked.diagnostics[0].message;
        assert!(message.contains(needle), "{message}");
    };
    refused(
        "Scope Configure\n    set(Missing, \"x\")\nend\nScope File\nend",
        "Missing is not an Input",
    );
    refused(
        "Input int N = 0\nScope Configure\n    set(N, \"x\")\nend\nScope File\nend",
        "",
    );
    refused(
        "Input bool B = false\nScope Configure\n    choices(B, [\"a\"])\nend\nScope File\nend",
        "string",
    );
    refused("Scope File\nend\nScope Configure\nend", "one script");
    refused(
        "Scope Configure\nend\nScope Configure\nend",
        "Scope Configure comes once",
    );
    refused(
        "Struct FileInfo\nstring a\nendstruct\nScope Configure\nend\nScope File\nend",
        "FileInfo is the built-in",
    );
    refused(
        "Input string S = \"\"\nScope File\n    set(S, \"x\")\nend",
        "set",
    );
    refused(
        "Scope Configure\nend\nScope Function f\nend",
        "no Scope Configure",
    );
    refused("Scope Run where true\nend", "");
    refused("Scope Run\n    report(this)\nend", "scalar");
}

#[test]
fn a_run_script_runs_once_on_the_scratch_document() {
    let f = Fixture::new();
    let result = f.run(
        CONFIGURED,
        json!({"Source": ["a", "b", "c"], "Main": "m"}),
        Target::Scratch,
    );
    assert!(result.error.is_none(), "{:?}", result.error);
    assert!(!result.changed);
    assert_eq!(result.reports(), ["3 m ", "0"]);
    // A run script needs the scratch document; it never runs over a file.
    let refused = f.run(CONFIGURED, json!({}), file());
    assert_eq!(refused.error.unwrap().code, "script.target");
    // A run script may build a document from nothing.
    let built = f.run(
        "Scope Run\n    block m = this.NewBlock(\"code.module\", \"m\")\n    m.Name = \"made\"\nend",
        json!({}),
        Target::Scratch,
    );
    assert!(built.changed, "{:?}", built.error);
    assert_eq!(built.candidate.blocks[0].name.as_deref(), Some("made"));
}

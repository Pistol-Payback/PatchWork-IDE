//! Indexed, registry-typed field accessors (design `patchscript-acf-runtime.md` §3, §4), Nif
//! Kit's general maintenance methods, and notes and tags.
mod common;
use common::{block, file, Fixture};
use pw_core::acf::ConceptFile;
use pw_script::Target;
use serde_json::json;

fn reports(body: &str) -> Vec<String> {
    let result = Fixture::new().run(&format!("Scope File\n{body}\nend"), json!({}), file());
    assert!(result.error.is_none(), "{body}: {:?}", result.error);
    result.reports()
}
fn code(body: &str) -> String {
    let report = Fixture::new().validate(body);
    report
        .diagnostics
        .first()
        .map_or_else(String::new, |d| d.code.clone())
}

#[test]
fn every_field_is_a_sequence_of_values() {
    let body = concat!(
        "block f = this.Block(\"f1\")\n",
        "report(f.Has(\"threshold\"))\n",
        "report(f.Has(\"label\"))\n",
        "report(f.Size(\"threshold\"))\n",
        "report(f.Size(\"label\"))\n",
        "report(f.TypeOf(\"threshold\"))\n",
        "report(f.TypeOf(\"threshold\", 1))\n",
        "report(f.TypeOf(\"label\"))\n",
        "report(f.GetInt(\"threshold\"))",
    );
    assert_eq!(
        reports(body),
        ["true", "false", "1", "0", "int", "none", "none", "0"]
    );
}

#[test]
fn a_list_reads_and_writes_by_index() {
    let body = concat!(
        "block f = this.Block(\"f1\")\n",
        "f.Append(\"labels\", \"a\")\n",
        "f.Set(\"labels\", \"b\", 1)\n",
        "f.Set(\"labels\", \"c\", 0)\n",
        "report(f.Size(\"labels\"))\n",
        "report(f.GetString(\"labels\", 0))\n",
        "report(f.Get(\"labels\", 1))\n",
        "f.RemoveAt(\"labels\", 0)\n",
        "report(f.GetString(\"labels\"))\n",
        "f.Clear(\"labels\")\n",
        "report(f.Has(\"labels\"))",
    );
    assert_eq!(reports(body), ["2", "c", "\"b\"", "b", "false"]);
}

#[test]
fn a_missing_value_fails_with_its_field() {
    let f = Fixture::new();
    let r = f.run(
        "Scope File\nreport(this.Block(\"f1\").GetString(\"label\"))\nend",
        json!({}),
        file(),
    );
    assert!(r.error.unwrap().message.contains("label"));
}

#[test]
fn the_registry_types_a_set_at_run_time() {
    let f = Fixture::new();
    let run = |body: &str| {
        f.run(&format!("Scope File\n{body}\nend"), json!({}), file())
            .error
            .map(|d| d.code)
    };
    let f1 = "block f = this.Block(\"f1\")\n";
    assert_eq!(
        run(&format!("{f1}f.Set(\"threshold\", \"text\")")).as_deref(),
        Some("script.field-type")
    );
    assert_eq!(
        run(&format!("{f1}f.Set(\"nope\", 1)")).as_deref(),
        Some("script.unknown-field")
    );
    assert_eq!(run(&format!("{f1}f.Set(\"threshold\", 3)")), None);
    assert_eq!(
        run(&format!("{f1}f.Set(\"labels\", \"x\", 5)")).as_deref(),
        Some("script.document")
    );
}

#[test]
fn a_known_type_is_checked_when_it_compiles() {
    let f = "Scope Block where this.Type == \"code.function\"\n";
    assert_eq!(
        code(&format!("{f}string s = this.GetString(\"nope\")\nend")),
        "script.unknown-field"
    );
    assert_eq!(
        code(&format!("{f}this.Set(\"threshold\", \"text\")\nend")),
        "script.field-type"
    );
    // `Get` has the field's type, nullable when it's optional, so this needs no conversion.
    assert_eq!(
        code(&format!("{f}int? n = this.Get(\"threshold\")\nend")),
        ""
    );
    let narrowed = concat!(
        "Scope File\n",
        "block b = this.Block(\"f1\")\n",
        "if b.Type == \"code.unit\"\n",
        "b.Set(\"declared\", 3)\n",
        "endif\n",
        "end"
    );
    assert_eq!(code(narrowed), "script.field-type");
    // `Is` classifies: another type can carry that tag with other fields, so it's known at run time.
    let tag = "Scope Block where this.Is(\"code.function\")
this.Set(\"threshold\", \"text\")
end";
    assert_eq!(code(tag), "");
    // Past the branch nothing is known, so it's checked when it runs.
    let after = "Scope File\nblock b = this.Block(\"f1\")\nif b.Type == \"code.unit\"\nendif\nb.Set(\"declared\", 3)\nend";
    assert_eq!(code(after), "");
}

#[test]
fn links_read_by_index_within_the_document() {
    let body = concat!(
        "block u = this.Block(\"u2\")\n",
        "report(u.LinkCount(\"uses\"))\n",
        "report(u.Link(\"uses\", 0).Id)",
    );
    assert_eq!(reports(body), ["1", "f1"]);
}

#[test]
fn a_file_reports_its_diagnostics_scope_and_blocks_by_position() {
    let body = concat!(
        "report(length(this.GetDiagnostics()))\n",
        "report(this.GetScopeKind())\n",
        "report(this.GetBlock(1).Id)\n",
        "report(this.Block(\"u2\").GetIndex())",
    );
    assert_eq!(reports(body), ["1", "document", "f1", "2"]);
    let f = Fixture::new();
    let selected = f.run(
        "Scope File\nreport(this.GetScopeKind())\nend",
        json!({}),
        Target::File {
            acf: common::container(),
            path: "c.acf".into(),
            selected: vec!["f1".into()],
        },
    );
    assert_eq!(selected.reports(), ["blocks"]);
}

fn twins() -> ConceptFile {
    serde_json::from_value(json!({
        "schemaVersion": 1, "roots": ["m"],
        "blocks": [
            { "id": "m", "type": "code.module", "links": { "members": ["a", "b", "c"] } },
            { "id": "a", "type": "code.unit", "name": "same", "fields": { "threshold": 1 } },
            { "id": "b", "type": "code.unit", "name": "same", "fields": { "threshold": 1 } },
            { "id": "c", "type": "code.unit", "name": "other", "links": { "uses": ["b"] } }
        ]
    }))
    .unwrap()
}

#[test]
fn an_equivalent_block_is_replaced_everywhere_atomically() {
    let f = Fixture::new();
    let target = |selected: Vec<String>| Target::File {
        acf: twins(),
        path: "c.acf".into(),
        selected,
    };
    let source = concat!(
        "Scope File\n",
        "block a = this.Block(\"a\")\n",
        "block b = this.Block(\"b\")\n",
        "report(a.IsEquivalent(b))\n",
        "report(a.IsEquivalent(this.Block(\"c\")))\n",
        "b.ReplaceEquivalent(a)\n",
        "end"
    );
    let r = f.run(source, json!({}), target(vec![]));
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.reports(), ["true", "false"]);
    assert!(r.candidate.blocks.iter().all(|b| b.id != "b"));
    assert_eq!(block(&r.candidate, "c").links["uses"], ["a"]);
    assert_eq!(block(&r.candidate, "m").links["members"], ["a", "c"]);
    // It needs the whole document: a partial view can't see every reference.
    let r = f.run(source, json!({}), target(vec!["a".into(), "b".into()]));
    assert!(r.error.unwrap().message.contains("whole document"));
}

fn noted() -> ConceptFile {
    serde_json::from_value(json!({
        "schemaVersion": 1, "roots": ["m"],
        "blocks": [
            { "id": "m", "type": "code.module",
              "links": { "notes": ["m.summary", "m.intent"], "tags": ["t"], "members": ["t"] } },
            { "id": "m.summary", "type": "core.note", "template": "core.summary", "fields": { "text": "What it is." } },
            { "id": "m.intent", "type": "core.note", "template": "core.intent", "fields": { "text": "What it's for." } },
            { "id": "t", "type": "core.tag", "name": "deprecated" }
        ]
    }))
    .unwrap()
}

#[test]
fn notes_and_tags_read_by_kind_and_name() {
    let f = Fixture::new();
    let body = concat!(
        "block m = this.Block(\"m\")\n",
        "report(m.Note(\"summary\"))\n",
        "report(m.Note(\"reason\"))\n",
        "report(length(m.Notes(\"\")))\n",
        "report(join(m.Notes(\"core.intent\"), \",\"))\n",
        "report(m.Tagged(\"deprecated\"))\n",
        "report(m.HasTag(\"t\"))\n",
        "report(m.Tagged(\"legacy\"))",
    );
    let r = f.run(
        &format!("Scope File\n{body}\nend"),
        json!({}),
        Target::File {
            acf: noted(),
            path: "c.acf".into(),
            selected: vec![],
        },
    );
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(
        r.reports(),
        [
            "What it is.",
            "",
            "2",
            "What it's for.",
            "true",
            "true",
            "false"
        ]
    );
}

#[test]
fn a_note_is_written_under_its_owner_and_kept_one_per_kind() {
    let f = Fixture::new();
    let body = concat!(
        "block m = this.Block(\"m\")\n",
        "m.SetNote(\"reason\", \"Because.\")\n",
        "m.SetNote(\"summary\", \"New.\")\n",
        "report(m.Note(\"reason\"))\n",
        "report(m.Note(\"summary\"))",
    );
    let r = f.run(
        &format!("Scope File\n{body}\nend"),
        json!({}),
        Target::File {
            acf: noted(),
            path: "c.acf".into(),
            selected: vec![],
        },
    );
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.reports(), ["Because.", "New."]);
    assert_eq!(
        block(&r.candidate, "m.reason").template.as_deref(),
        Some("core.reason")
    );
    assert_eq!(block(&r.candidate, "m").links["notes"].len(), 3);
    let bad = f.run(
        "Scope File\nthis.Block(\"m0\").SetNote(\"code.unit\", \"x\")\nend",
        json!({}),
        file(),
    );
    assert!(bad.error.unwrap().message.contains("not a kind of note"));
}

#[test]
fn a_header_names_what_a_script_binds_and_moves_with_it() {
    let fx = Fixture::new();
    let source =
        "Scope Block where this.Type == \"code.function\"\nint? n = this.Get(\"threshold\")\nend";
    let header = pw_script::header(source, &fx.env()).unwrap();
    assert_eq!(header.types.len(), 1);
    assert!(header.types.contains_key("code.function"));
    let other = pw_script::header(&format!("{source}\n"), &fx.env()).unwrap();
    assert_ne!(header.source, other.source);
    assert_eq!(header.types, other.types);
    // `Is` binds nothing, so it depends on no type.
    let tagged = "Scope Block where this.Is(\"code.function\")\nreport(this.Id)\nend";
    assert!(pw_script::header(tagged, &fx.env())
        .unwrap()
        .types
        .is_empty());
}

#[test]
fn direct_fields_are_get_and_set_with_nullable_reads() {
    let f = "Scope Block where this.Type == \"code.function\"\n";
    // An optional field is `T?`: it needs a check or a fallback before it's a `T`.
    assert_eq!(
        code(&format!("{f}int n = this.threshold\nend")),
        "script.type"
    );
    assert_eq!(code(&format!("{f}int? n = this.threshold\nend")), "");
    assert_eq!(code(&format!("{f}int n = this.threshold ?? 7\nend")), "");
    assert_eq!(
        code(&format!(
            "{f}if this.Has(\"threshold\") {{\nint n = this.threshold\n}}\nend"
        )),
        ""
    );
    assert_eq!(
        code(&format!(
            "{f}if this.threshold != null {{\nint n = this.threshold\n}}\nend"
        )),
        ""
    );
    assert_eq!(
        code(&format!(
            "{f}if this.Has(\"threshold\") && this.threshold == 1 {{\npass()\n}}\nend"
        )),
        ""
    );
    // A write could change it, so the check doesn't survive one.
    assert_eq!(
        code(&format!(
            "{f}if this.Has(\"threshold\") {{\nthis.threshold = 2\nint n = this.threshold\n}}\nend"
        )),
        "script.type"
    );
    assert_eq!(
        code(&format!("{f}this.threshold = \"text\"\nend")),
        "script.field-type"
    );
    assert_eq!(
        code(&format!("{f}this.nope = 1\nend")),
        "script.unknown-field"
    );
    // A condition is a bool: an optional one isn't.
    assert_eq!(
        code(&format!("{f}if this.declared {{\npass()\n}}\nend")),
        "script.type"
    );
    assert_eq!(
        code(&format!("{f}if this.declared ?? false {{\npass()\n}}\nend")),
        ""
    );
    // A plain block's field is `json?`.
    assert_eq!(code("Scope Block\njson? v = this.threshold\nend"), "");
}

#[test]
fn a_direct_field_reads_writes_and_clears_at_run_time() {
    let body = concat!(
        "block f = this.Block(\"f1\")\n",
        "report(f.Has(\"label\"))\n",
        "f.Set(\"label\", \"x\")\n",
        "report(f.Has(\"label\"))\n",
        "f.Set(\"label\", null)\n",
        "report(f.Has(\"label\"))",
    );
    assert_eq!(reports(body), ["false", "true", "false"]);
}

#[test]
fn a_run_on_rows_reads_the_same_and_builds_no_draft_unless_it_writes() {
    let fx = Fixture::new();
    let doc = std::sync::Arc::new(common::container().document(&common::registry()).unwrap());
    let rows = || Target::Rows {
        doc: doc.clone(),
        path: "concepts/container.acf".into(),
        selected: vec![],
        file: true,
    };
    let read = "Scope File\nblock f = this.Block(\"f1\")\nreport(f.Id + \" \" + f.Type)\nreport(this.Has(\"f1\"))\nend";
    let (on_rows, on_draft) = (
        fx.run(read, json!({}), rows()),
        fx.run(read, json!({}), common::file()),
    );
    assert!(on_rows.error.is_none(), "{:?}", on_rows.error);
    assert_eq!(on_rows.reports(), on_draft.reports());
    assert!(!on_rows.changed);
    assert!(
        on_rows.candidate.blocks.is_empty(),
        "no draft to say nothing changed"
    );
    // A write takes a draft of its own, and the rows are untouched.
    let write = "Scope File\nthis.Block(\"f1\").Set(\"label\", \"x\")\nend";
    let wrote = fx.run(write, json!({}), rows());
    assert!(wrote.error.is_none(), "{:?}", wrote.error);
    assert!(wrote.changed);
    assert_eq!(
        common::block(&wrote.candidate, "f1").fields["label"],
        json!("x")
    );
    assert!(doc.get("f1").unwrap().fields.get("label").is_none());
}

#[test]
fn reassigning_a_block_drops_what_was_known_about_it() {
    let head = "Scope File\nblock b = this.Block(\"f1\")\n";
    // Narrowed, a field has its type.
    assert_eq!(
        code(&format!(
            "{head}if b.Type == \"code.function\" {{\nint? n = b.threshold\n}}\nend"
        )),
        ""
    );
    // Reassigned, it's a plain block again, in that branch and after it.
    assert_eq!(
        code(&format!(
            "{head}if b.Type == \"code.function\" {{\nb = this.Block(\"m0\")\nint? n = b.threshold\n}}\nend"
        )),
        "script.type"
    );
    let nested = "Scope Block where this.Type == \"code.function\"\nblock b = this\nif b.Type == \"code.function\" {\nif b.Id == \"x\" {\nb = this\n}\nint? n = b.threshold\n}\nend";
    assert_eq!(code(nested), "script.type");
    // A loop's later statements run before its earlier ones on the next pass.
    let looped = "Scope File\nblock b = this.Block(\"f1\")\nif b.Type == \"code.function\" {\nFor (block e : walk(b, \"tree\"))\nint? n = b.threshold\nb = e\nloop\n}\nend";
    assert_eq!(code(looped), "script.type");
}

#[test]
fn a_nested_write_keeps_a_presence_check_invalidated() {
    let f = "Scope Block where this.Type == \"code.function\"\n";
    assert_eq!(
        code(&format!(
            "{f}if this.Has(\"label\") {{\nif this.Id == \"x\" {{\nthis.label = null\n}}\nstring s = this.label\n}}\nend"
        )),
        "script.type"
    );
    // Either path counts, so the else side does too.
    assert_eq!(
        code(&format!(
            "{f}if this.Has(\"label\") {{\nif this.Id == \"x\" {{\npass()\n}} else {{\nthis.label = null\n}}\nstring s = this.label\n}}\nend"
        )),
        "script.type"
    );
    // A branch that writes nothing leaves it standing.
    assert_eq!(
        code(&format!(
            "{f}if this.Has(\"label\") {{\nif this.Id == \"x\" {{\nstring t = \"a\"\n}}\nstring s = this.label\n}}\nend"
        )),
        ""
    );
}

#[test]
fn no_index_replaces_a_whole_list() {
    let f = "Scope Block where this.Type == \"code.function\"\n";
    assert_eq!(code(&format!("{f}this.labels = [\"a\", \"b\"]\nend")), "");
    assert_eq!(
        code(&format!("{f}this.Set(\"labels\", [\"a\", \"b\"])\nend")),
        ""
    );
    assert_eq!(
        code(&format!("{f}this.labels = \"a\"\nend")),
        "script.field-type"
    );
    assert_eq!(code(&format!("{f}this.Set(\"labels\", \"a\", 0)\nend")), "");
    let body = concat!(
        "block f = this.Block(\"f1\")\n",
        "f.Set(\"labels\", [\"a\", \"b\"])\n",
        "report(f.Size(\"labels\"))\n",
        "f.Set(\"labels\", [\"c\"])\n",
        "report(f.Size(\"labels\"))\n",
        "report(f.GetString(\"labels\", 0))",
    );
    assert_eq!(reports(body), ["2", "1", "c"]);
}

#[test]
fn an_input_is_never_nullable() {
    // An input is a value the form gives; absence is a default, so `T?` is refused with why.
    assert_eq!(
        code(
            "Input string? Who
Scope File
pass()
end"
        ),
        "script.input"
    );
}

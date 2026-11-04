//! Block and file handles over the candidate (contract "Handles: blocks and files over a
//! candidate") and `walk`. New in PatchScript: Nif Kit's handles were NIF blocks.
mod common;
use common::{block, container, file, Fixture};
use pw_script::{Limits, Target};
use serde_json::json;

fn reports(body: &str) -> Vec<String> {
    let f = Fixture::new();
    let result = f.run(&format!("Scope File\n{body}\nend"), json!({}), file());
    assert!(result.error.is_none(), "{body}: {:?}", result.error);
    result.reports()
}
fn fails(body: &str) -> String {
    Fixture::new()
        .reports(&format!("Scope File\n{body}\nend"), json!({}))
        .unwrap_err()
}
fn ids(list: &str) -> String {
    // Each list in its own block, so its accumulator is a new variable.
    format!(
        "if true\nstring s = \"\"\nFor (block b : {list})\ns = s + b.Id + \" \"\nloop\nreport(s)\nendif"
    )
}

#[test]
fn block_members_read_the_candidate() {
    assert_eq!(
        reports(concat!(
            "block f = this.Block(\"f1\")\n",
            "report(f.Id + \" \" + f.Name + \" \" + f.Type)\n",
            "report(f.Is(\"code.function\"))\n",
            "report(f.Is(\"code.unit\"))\n",
            "report(f.Is(\"core.abstract\"))\n",
            "report(f.Is(\"code.module\"))\n",
            "report(f.Field(\"threshold\"))\n",
            "report(join(f.GetLinkFields(), \",\"))\n",
            "report(join(this.Block(\"u2\").GetLinkFields(), \",\"))\n",
            "report(this.Path)\n",
            "report(this.Has(\"u2\") && !this.Has(\"nope\"))\n",
            "report(this.Block(\"m0\") == this.Blocks[0])",
        )),
        [
            "f1 alpha code.function",
            "true",
            "true",
            "true",
            "false",
            "0",
            "calls",
            "uses",
            "concepts/container.acf",
            "true",
            "true"
        ]
    );
}

#[test]
fn links_skip_other_acfs_and_incoming_is_derived() {
    assert_eq!(
        reports(
            &[
                ids("this.Block(\"u2\").GetLinks(\"uses\")"),
                ids("this.Block(\"m0\").GetLinks(\"members\")"),
                ids("this.Block(\"m0\").GetLinks(\"none\")"),
                ids("this.Block(\"u2\").Incoming(\"calls\")"),
                ids("this.Block(\"u2\").Incoming(\"\")"),
                ids("this.Block(\"f1\").Incoming(\"\")"),
            ]
            .join("\n")
        ),
        ["f1 ", "f1 u2 ", "", "f1 ", "m0 f1 ", "m0 u2 "]
    );
}

#[test]
fn link_edits_replace_append_and_remove() {
    let f = Fixture::new();
    let source = "Scope File\nblock m = this.Block(\"m0\")\nblock u = this.Block(\"u2\")\nthis.Block(\"f1\").AddLink(\"uses\", u)\nthis.Block(\"f1\").AddLink(\"uses\", u)\nthis.Block(\"f1\").SetLinks(\"calls\", [])\nm.SetLinks(\"members\", [u, this.Block(\"f1\")])\nend";
    let result = f.run(source, json!({}), file());
    assert!(result.changed, "{:?}", result.error);
    let f1 = block(&result.candidate, "f1");
    assert_eq!(f1.links["uses"], ["u2"]);
    assert!(
        !f1.links.contains_key("calls"),
        "an empty SetLinks removes the label"
    );
    assert_eq!(
        block(&result.candidate, "m0").links["members"],
        ["u2", "f1"]
    );
    assert!(fails("this.Block(\"f1\").AddLink(\"\", this.Block(\"u2\"))").contains("link label"));
}

#[test]
fn rename_moves_every_link_and_handle_to_the_new_id() {
    let f = Fixture::new();
    let source = "Scope Block where this.Is(\"code.unit\") && this.Id == \"u2\"\nblock before = this\narray<block> all = [this]\nthis.Rename(\"unit-2\")\nreport(this.Id + \" \" + before.Id + \" \" + all[0].Id)\nreport(this.Incoming(\"calls\")[0].Id)\nend";
    let result = f.run(source, json!({}), file());
    assert!(result.error.is_none(), "{:?}", result.error);
    assert_eq!(result.reports(), ["unit-2 unit-2 unit-2", "f1"]);
    let c = &result.candidate;
    assert_eq!(block(c, "f1").links["calls"], ["unit-2"]);
    assert_eq!(block(c, "m0").links["members"], ["f1", "unit-2"]);
    assert!(c.blocks.iter().all(|b| b.id != "u2"));
    for (body, needle) in [
        (
            "this.Block(\"f1\").Rename(\"u2\")",
            "already has a block u2",
        ),
        ("this.Block(\"f1\").Rename(\"\")", "1 to 1024 bytes"),
        ("this.Block(\"f1\").Rename(\"other/x\")", "without"),
    ] {
        assert!(fails(body).contains(needle), "{body}");
    }
    // Roots follow too.
    let result = f.run(
        "Scope File\nthis.Block(\"m0\").Rename(\"top\")\nend",
        json!({}),
        file(),
    );
    assert_eq!(result.candidate.roots, ["top"]);
}

#[test]
fn new_and_removed_blocks() {
    let f = Fixture::new();
    let source = "Scope File\nblock n = this.NewBlock(\"code.function\", \"f3\")\nn.Name = \"gamma\"\nthis.Block(\"m0\").AddLink(\"members\", n)\nthis.Remove(this.Block(\"u2\"))\nreport(length(this.Blocks))\nreport(this.Has(\"u2\"))\nend";
    let result = f.run(source, json!({}), file());
    assert!(result.error.is_none(), "{:?}", result.error);
    assert_eq!(result.reports(), ["3", "false"]);
    let c = &result.candidate;
    assert_eq!(block(c, "f3").ty, "code.function");
    assert_eq!(block(c, "m0").links["members"], ["f1", "f3"]);
    assert!(
        !block(c, "f1").links.contains_key("calls"),
        "links to a removed block go"
    );
    assert!(fails("block b = this.NewBlock(\"no.such\", \"x\")").contains("not registered"));
    assert!(fails("block b = this.NewBlock(\"code.unit\", \"f1\")").contains("already has"));
    // A removed block's handle is stale.
    assert!(
        fails("block u = this.Block(\"u2\")\nthis.Remove(u)\nstring n = u.Name")
            .contains("no block u2")
    );
    assert!(fails("block b = this.Block(\"missing\")").contains("no block missing"));
}

#[test]
fn selected_blocks_follow_the_target() {
    let f = Fixture::new();
    let source = format!("Scope File\n{}\nend", ids("this.SelectedBlocks"));
    let run = |target| f.run(&source, json!({}), target).reports();
    assert_eq!(run(file()), ["m0 f1 u2 "]);
    // In document order, each once, missing ids left out.
    assert_eq!(run(common::blocks(&["u2", "m0", "u2", "zz"])), ["m0 u2 "]);
    assert_eq!(
        run(Target::File {
            acf: container(),
            path: String::new(),
            selected: vec!["f1".into()],
        }),
        ["f1 "]
    );
    assert_eq!(run(Target::Scratch), [""]);
}

#[test]
fn walks_follow_tree_links_all_references_or_one_label() {
    assert_eq!(
        reports(
            &[
                ids("walk(this.Block(\"m0\"), \"tree\")"),
                ids("walk(\"f1\", \"allReferences\")"),
                ids("walk(\"u2\", \"uses\")"),
                ids("walk(\"u2\", \"tree\")"),
                ids("walk(\"m0\", \"calls\")"),
            ]
            .join("\n")
        ),
        ["m0 f1 u2 ", "f1 u2 ", "u2 f1 ", "u2 ", "m0 "]
    );
    assert!(fails("array<block> w = walk(\"nope\", \"tree\")").contains("no block nope"));
    assert!(!Fixture::new()
        .validate("Scope File\nstring kind = \"tree\"\narray<block> w = walk(this.Block(\"m0\"), kind)\nend")
        .valid);
}

#[test]
fn walks_are_bounded() {
    let f = Fixture::new();
    // A chain of 300 blocks, each calling the next.
    let mut blocks = vec![json!({"id": "c0", "type": "code.unit"})];
    for i in 1..300 {
        blocks.push(json!({"id": format!("c{i}"), "type": "code.unit", "links": {"calls": [format!("c{}", i - 1)]}}));
    }
    let acf: pw_core::acf::ConceptFile =
        serde_json::from_value(json!({"schemaVersion": 1, "blocks": blocks})).unwrap();
    let target = || Target::File {
        acf: acf.clone(),
        path: String::new(),
        selected: vec![],
    };
    let source = "Scope File\nreport(length(walk(\"c299\", \"calls\")))\nend";
    let depth = f.run(source, json!({}), target());
    assert!(depth.error.unwrap().message.contains("256 levels"));
    let limits = Limits {
        walk_depth: 1000,
        walk_visits: 100,
        ..Limits::default()
    };
    let visits = f.run_limited(source, json!({}), target(), &limits);
    assert!(visits.error.unwrap().message.contains("100 blocks"));
    let limits = Limits {
        walk_depth: 1000,
        ..Limits::default()
    };
    assert_eq!(
        f.run_limited(source, json!({}), target(), &limits)
            .reports(),
        ["300"]
    );
    let limits = Limits {
        walk_depth: 1000,
        walk_edges: 10,
        ..Limits::default()
    };
    let edges = f.run_limited(source, json!({}), target(), &limits);
    assert!(edges.error.unwrap().message.contains("10 edges"));
}

#[test]
fn edits_are_bounded() {
    let f = Fixture::new();
    let limits = Limits {
        edit_bytes: 1000,
        ..Limits::default()
    };
    let source = "Scope File\nFor (int i : range(100))\nthis.Block(\"f1\").SetField(\"label\", \"0123456789\")\nloop\nend";
    let result = f.run_limited(source, json!({}), file(), &limits);
    assert!(result
        .error
        .unwrap()
        .message
        .contains("Edits exceed 1000 bytes"));
    assert_eq!(result.candidate, container());
}

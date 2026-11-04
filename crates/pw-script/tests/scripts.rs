//! Runs over a candidate: edits, scopes, failures, cancellation and output bounds (Nif Kit
//! `tests/scripts.rs` and `tests/script_run.rs`).
mod common;
use std::sync::atomic::AtomicBool;

use common::{block, blocks, container, file, Fixture};
use pw_script::{bind_arguments, run, Limits};
use serde_json::json;

const EDIT: &str = "Scope Block where this.Is(\"code.function\")\nthis.SetField(\"threshold\", 42)\nthis.Name = \"edited\"\nend";

#[test]
fn text_loop_edits_the_candidate_and_reports_once() {
    let f = Fixture::new();
    let result = f.run(EDIT, json!({}), file());
    assert!(result.error.is_none(), "{:?}", result.error);
    assert!(result.changed);
    // Only f1 is a function, so only f1 is a job: `where` filters the capture and spends no step.
    assert!(result.steps >= 3, "{}", result.steps);
    let f1 = block(&result.candidate, "f1");
    assert_eq!(f1.fields["threshold"], 42);
    assert_eq!(f1.name.as_deref(), Some("edited"));
    // Running again on the result changes nothing.
    let again = f.run(
        EDIT,
        json!({}),
        pw_script::Target::File {
            acf: result.candidate,
            path: "c.acf".into(),
            selected: vec![],
        },
    );
    assert!(!again.changed && again.error.is_none());
}

#[test]
fn walks_read_anywhere_and_empty_selection_stays_empty() {
    let f = Fixture::new();
    // PatchScript writes are not limited to the selection: the contract's "Claim modules"
    // example links its target from every selected block.
    let code = "Scope File\nFor (block Entry : walk(this.Block(\"m0\"), \"tree\"))\nif Entry.Is(\"code.function\")\nEntry.SetField(\"threshold\", 7)\nendif\nloop\nend";
    let result = f.run(code, json!({}), blocks(&["m0"]));
    assert!(result.changed, "{:?}", result.error);
    assert_eq!(block(&result.candidate, "f1").fields["threshold"], 7);
    let result = f.run(EDIT, json!({}), blocks(&[]));
    assert!(!result.changed && result.error.is_none());
    assert_eq!(result.candidate, container());
}

#[test]
fn errors_and_cancellation_do_not_publish_partial_results() {
    let f = Fixture::new();
    for source in [
        "for b in selected",
        "Scope File\nunknown.command()\nend",
        "Scope File\nnot a statement\nend",
    ] {
        let result = f.run(source, json!({}), file());
        assert!(result.error.is_some(), "{source}");
        assert_eq!(result.steps, 0, "an invalid script loads nothing");
    }
    let failing = EDIT.replace("\nend", "\nint Zero = 0\nint Bad = 1 / Zero\nend");
    let result = f.run(&failing, json!({}), file());
    assert_eq!(result.error.unwrap().code, "script.runtime");
    assert!(!result.changed);
    assert_eq!(result.candidate, container());
    let failed = f.run(
        "Scope File\nreport(\"before\")\nfail(\"stop here\")\nend",
        json!({}),
        file(),
    );
    let error = failed.error.clone().unwrap();
    assert_eq!(
        (error.code.as_str(), error.message.as_str()),
        ("script.failed", "stop here")
    );
    // Reports up to the failure stay, for the console.
    assert_eq!(failed.reports(), ["before"]);
    // A run cancelled before it starts loads nothing.
    let env = f.env();
    let args = bind_arguments(EDIT, "{}", &env).unwrap();
    let cancelled = run(
        EDIT,
        &args,
        file(),
        &env,
        &Limits::default(),
        &AtomicBool::new(true),
    );
    assert_eq!(cancelled.error.unwrap().code, "script.cancelled");
    assert_eq!((cancelled.steps, cancelled.changed), (0, false));
}

#[test]
fn step_observes_the_cancel_flag_before_every_vm_step() {
    // Nif Kit `script_run.rs`: a flag set from another thread stops the run at the next step.
    let f = Fixture::new();
    let env = f.env();
    let source =
        "Scope File\nFor (int i : range(10000))\nFor (int j : range(10000))\nloop\nloop\nend";
    let args = bind_arguments(source, "{}", &env).unwrap();
    let cancel = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        let limits = Limits {
            steps: u32::MAX,
            ..Limits::default()
        };
        run(source, &args, file(), &env, &limits, &cancel)
    });
    assert_eq!(result.error.unwrap().code, "script.cancelled");
    assert!(result.steps > 0);
    assert_eq!(result.candidate, container());
}

#[test]
fn nested_loops_hit_the_step_and_call_budgets_without_changes() {
    let f = Fixture::new();
    let source = "Scope File\nFor (block a : this.Blocks)\nFor (block b : this.Blocks)\nFor (block c : this.Blocks)\nFor (block d : this.Blocks)\nFor (block e : this.Blocks)\nFor (block g : this.Blocks)\nFor (block h : this.Blocks)\nFor (block i : this.Blocks)\nthis.Block(\"f1\").SetField(\"threshold\", 1)\nloop\nloop\nloop\nloop\nloop\nloop\nloop\nloop\nend";
    let limits = Limits {
        steps: 10_000,
        ..Limits::default()
    };
    let result = f.run_limited(source, json!({}), file(), &limits);
    let error = result.error.unwrap();
    assert_eq!(error.code, "script.limit");
    assert!(
        error.message.contains("10000 VM steps"),
        "{}",
        error.message
    );
    assert_eq!(result.candidate, container());
    let walks = "Scope File\nFor (int i : range(100))\narray<block> all = walk(this.Block(\"m0\"), \"tree\")\nloop\nend";
    let limits = Limits {
        calls: 50,
        ..Limits::default()
    };
    let result = f.run_limited(walks, json!({}), file(), &limits);
    assert!(result.error.unwrap().message.contains("50 function calls"));
    assert_eq!(result.calls, 50);
}

#[test]
fn print_and_report_share_bounded_non_mutating_output() {
    let f = Fixture::new();
    let source =
        "Scope File\nprint(\"hello\")\nprint(42)\nprint(true)\nreport(\"legacy report\")\nprint(this.Block(\"f1\"))\nend";
    let result = f.run(source, json!({}), file());
    assert_eq!(
        result.reports(),
        ["hello", "42", "true", "legacy report", "f1"]
    );
    assert!(!result.changed);
    for body in [
        "print()",
        "print(1, 2)",
        "int x = print(1)",
        "print([1, 2])",
        "print(this)",
    ] {
        let code = format!("Scope File\n{body}\nend");
        assert!(!f.validate(&code).valid, "{body}");
    }
    let source = format!("Scope File\nprint(\"{}\")\nend", "x".repeat(16385));
    let result = f.run(&source, json!({}), file());
    assert_eq!(result.reports()[0].len(), 16384);
    // A document keeps 200 lines and counts the rest.
    let result = f.run(
        "Scope File\nFor (int i : range(250))\nprint(i)\nloop\nend",
        json!({}),
        file(),
    );
    assert!(result.error.is_none());
    assert_eq!((result.reports().len(), result.reports_dropped), (200, 50));
    assert_eq!(result.reports()[199], "199");
    // Past 10,000 lines in all the run fails.
    let result = f.run(
        "Scope File\nFor (int i : range(10000))\nprint(i)\nprint(i)\nloop\nend",
        json!({}),
        file(),
    );
    assert_eq!(result.error.unwrap().code, "script.limit");
}

#[test]
fn contract_examples_run() {
    let f = Fixture::new();
    // The contract's "Undeclared stitches", over the fixture's types: blocks calling a unit
    // that has not been declared.
    let undeclared = "Name \"Undeclared callers\"\nScope Block where this.Is(\"code.unit\")\n    For (block S : this.Incoming(\"calls\"))\n        if this.Field(\"declared\").Type(\"\") == \"bool\" && !this.Field(\"declared\").GetBool(\"\")\n            report(S.Name + \" calls \" + this.Name)\n        endif\n    loop\nend";
    let result = f.run(undeclared, json!({}), file());
    assert_eq!(result.reports(), ["alpha calls beta"], "{:?}", result.error);
    // "Claim modules": every unit whose name starts with a prefix becomes a member of a target.
    let claim = "Name \"Claim units\"\nInput string Prefix = \"b\"\nInput string Target = \"m0\"\nScope Block where this.Is(\"code.unit\") && startsWith(this.Name, Prefix)\n    block target = this.Block(Target)\nend";
    assert!(!f.validate(claim).valid, "a block has no member Block");
    let claim = "Name \"Claim units\"\nInput string Prefix = \"\"\nInput string Target = \"m0\"\nScope File\n    block target = this.Block(Target)\n    For (block b : this.SelectedBlocks)\n        if b.Is(\"code.function\") && startsWith(b.Name, Prefix)\n            target.AddLink(\"members\", b)\n        endif\n    loop\nend";
    let result = f.run(claim, json!({"Prefix": "al"}), file());
    assert!(result.error.is_none(), "{:?}", result.error);
    // f1 already was a member: AddLink appends only what is missing.
    assert!(!result.changed);
}

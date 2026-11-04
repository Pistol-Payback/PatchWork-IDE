//! One outcome, set from facts (ADR 0025 decision 8; `docs/design/cross-repo-testing.md` §5 and
//! the harness table of §8), and `execute` as a declared, previewable effect.
mod common;
use common::{file, Fixture};
use pw_script::{Limits, Outcome, ReadRecord, Target};
use serde_json::json;

fn outcome(body: &str) -> Outcome {
    Fixture::new()
        .run(
            &format!("Scope Run\n{body}\nend"),
            json!({}),
            Target::Scratch,
        )
        .outcome
}
fn executing() -> Fixture {
    let mut f = Fixture::new();
    f.execute = true;
    f
}
fn run(f: &Fixture, body: &str) -> pw_script::RunResult {
    f.run(
        &format!("Scope Run\n{body}\nend"),
        json!({}),
        Target::Scratch,
    )
}

#[test]
fn a_run_passes_only_on_a_declared_pass_with_no_error() {
    assert_eq!(outcome("pass()"), Outcome::Passed);
    // Returning early, or a last line saying all is good, isn't a verdict.
    assert_eq!(outcome("print(\"all good\")"), Outcome::Inconclusive);
    assert_eq!(outcome("error(\"e\")\npass()"), Outcome::Failed);
    assert_eq!(outcome("pass()\nerror(\"e\")"), Outcome::Failed);
    assert_eq!(outcome("warn(\"w\")\npass()"), Outcome::Passed);
    assert_eq!(outcome("fail(\"no\")\npass()"), Outcome::Failed);
}

#[test]
fn printing_success_then_crashing_is_a_crash() {
    let body = "print(\"all good\")\npass()\nint z = 0\nint x = 1 / z";
    assert_eq!(outcome(body), Outcome::Crashed);
    let body = "pass()\nFor (int i : range(10000))\nFor (int j : range(10000))\nloop\nloop";
    let limits = Limits {
        steps: 1000,
        ..Limits::default()
    };
    let r = Fixture::new().run_limited(
        &format!("Scope Run\n{body}\nend"),
        json!({}),
        Target::Scratch,
        &limits,
    );
    assert_eq!(r.outcome, Outcome::Crashed);
}

#[test]
fn an_error_past_the_line_cap_still_fails_the_run() {
    let body =
        "For (int i : range(500))\nprint(\"noise\")\nloop\nerror(\"the one that matters\")\npass()";
    let r = run(&Fixture::new(), body);
    assert_eq!(r.messages.len(), 200);
    assert_eq!(r.reports_dropped, 301);
    assert_eq!(r.counts.errors, 1);
    assert_eq!(r.counts.info, 500);
    assert_eq!(r.outcome, Outcome::Failed);
}

#[test]
fn a_failed_document_publishes_nothing_and_an_inconclusive_one_does() {
    let f = Fixture::new();
    let edit = "this.Block(\"f1\").SetField(\"label\", \"x\")";
    let r = f.run(
        &format!("Scope File\n{edit}\nerror(\"e\")\nend"),
        json!({}),
        file(),
    );
    assert!(!r.changed);
    assert_eq!(r.outcome, Outcome::Failed);
    let r = f.run(&format!("Scope File\n{edit}\nend"), json!({}), file());
    assert!(r.changed);
    assert_eq!(r.outcome, Outcome::Inconclusive);
}

#[test]
fn an_unknown_block_is_a_crash_and_a_bad_candidate_a_failure() {
    let f = Fixture::new();
    let r = f.run(
        "Scope File\nblock b = this.Block(\"none\")\npass()\nend",
        json!({}),
        file(),
    );
    assert_eq!(r.outcome, Outcome::Crashed);
    let invalid = "Scope File\nthis.Block(\"m0\").SetField(\"threshold\", \"text\")\npass()\nend";
    let r = f.run(invalid, json!({}), file());
    assert_eq!(r.error.as_ref().unwrap().code, "script.invalid-candidate");
    assert_eq!(r.outcome, Outcome::Failed);
}

#[test]
fn execute_functions_need_the_actions_declaration() {
    let f = Fixture::new();
    let report = f.validate("Scope Run\njson r = test:run()\nend");
    assert_eq!(report.diagnostics[0].code, "script.write-function");
    assert!(
        executing()
            .validate("Scope Run\njson r = test:run()\nend")
            .valid
    );
    // A function runs in its caller's job, so it has what its caller has.
    let lib = "Scope Function go\njson r = test:run()\nend";
    let mut with = Fixture::with(&[lib]);
    assert!(!with.validate("Scope Run\ngo()\nend").valid);
    with.execute = true;
    assert!(with.validate("Scope Run\ngo()\nend").valid);
}

#[test]
fn execute_is_declared_at_any_scope() {
    let f = executing();
    for scope in ["Run", "File", "Block"] {
        let v = f.validate(&format!("Scope {scope}\njson r = test:run()\nend"));
        assert!(v.valid, "{scope}");
    }
}

#[test]
fn a_write_function_stays_refused_with_execute() {
    let report = executing().validate("Scope File\njson r = acf:set(\"x\")\nend");
    assert_eq!(report.diagnostics[0].code, "script.write-function");
}

#[test]
fn preview_calls_no_execute_function_and_marks_what_follows() {
    let f = executing();
    let source = concat!(
        "Scope Run\n",
        "json before = test:echo(\"read\")\n",
        "json r = test:run()\n",
        "json after = test:echo(\"read again\")\n",
        "int n = r.GetInt(\"/count\")\n",
        "pass()\n",
        "end"
    );
    let b = f.batch(source, vec![Target::Scratch], &Limits::default(), 1, true);
    let reads: &[ReadRecord] = &b.documents[0].reads;
    let summary: Vec<(&str, bool, bool)> = reads
        .iter()
        .map(|r| (r.function.as_str(), r.skipped, r.conditional))
        .collect();
    assert_eq!(
        summary,
        [
            ("test:echo", false, false),
            ("test:run", true, false),
            ("test:echo", false, true)
        ]
    );
    // It stopped on a result it never got, which is no finding: a real run might not.
    assert_eq!(b.outcome, Outcome::Inconclusive);
    let passes = "Scope Run\njson r = test:run()\npass()\nend";
    let b = f.batch(passes, vec![Target::Scratch], &Limits::default(), 1, true);
    assert_eq!(b.outcome, Outcome::Inconclusive);
}

#[test]
fn a_refused_execute_call_is_a_result_the_script_reads() {
    let f = executing();
    let r = run(
        &f,
        "json r = test:refused()\nif !r.GetBool(\"/ok\")\nreport(r.GetString(\"/error\"))\nendif\npass()",
    );
    assert_eq!(r.reports(), ["it failed"]);
    assert_eq!(r.outcome, Outcome::Passed);
    // A read function's failure stops the job, as it always did.
    let r = run(&f, "json r = test:fail()\npass()");
    assert_eq!(r.outcome, Outcome::Crashed);
}

#[test]
fn a_handle_never_waited_for_is_inconclusive() {
    let f = executing();
    let r = run(&f, "json h = test:start(\"a\")\npass()");
    assert_eq!(r.outcome, Outcome::Inconclusive);
    let r = run(
        &f,
        "json h = test:start(\"a\")\njson r = test:wait(h.GetString(\"/handle\"))\npass()",
    );
    assert_eq!(r.outcome, Outcome::Passed);
}

#[test]
fn a_wait_spends_no_steps() {
    let f = executing();
    let start = "json h = test:start(\"a\")\n";
    let once = run(&f, &format!("{start}json r = test:wait(\"a\")\npass()"));
    let twice = run(
        &f,
        &format!("{start}json r = test:wait(\"a\")\nr = test:wait(\"a\")\npass()"),
    );
    // The second wait adds the assignment of its result, and no step of its own.
    assert_eq!(twice.steps, once.steps + 1);
}

#[test]
fn an_expected_result_reports_no_error_and_a_different_one_does() {
    let f = executing();
    let r = run(
        &f,
        "json h = test:start(\"a\")\njson r = test:expect(\"a\", \"failed\")\npass()",
    );
    assert_eq!(r.counts.expected, 1);
    assert_eq!(r.outcome, Outcome::Passed);
    let r = run(
        &f,
        "json h = test:start(\"a\")\njson r = test:expect(\"a\", \"passed\")\npass()",
    );
    assert_eq!(r.outcome, Outcome::Failed);
}

#[test]
fn a_cancelled_job_stops_what_it_started() {
    let f = executing();
    let source = "Scope Run\njson h = test:start(\"worker\")\njson r = test:stop()\npass()\nend";
    let b = f.batch(source, vec![Target::Scratch], &Limits::default(), 1, false);
    assert_eq!(b.outcome, Outcome::Cancelled);
    assert_eq!(*f.functions.stopped.lock().unwrap(), ["worker"]);
}

#[test]
fn a_run_emits_validated_documents_within_bounds() {
    let f = Fixture::new();
    let source = concat!(
        "Scope Run\n",
        "block b = this.NewBlock(\"code.unit\", \"u\")\n",
        "emit(this, \"first\")\n",
        "emit(this, \"second.acf\")\n",
        "pass()\n",
        "end"
    );
    let r = f.run(source, json!({}), Target::Scratch);
    assert!(r.error.is_none(), "{:?}", r.error);
    let names: Vec<&str> = r.outputs.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["first.acf", "second.acf"]);
    let bad = f.run(
        "Scope Run\nemit(this, \"a/b\")\nend",
        json!({}),
        Target::Scratch,
    );
    assert_eq!(bad.outcome, Outcome::Crashed);
    assert!(!f.validate("Scope File\nemit(this, \"x\")\nend").valid);
}

#[test]
fn function_input_and_output_are_bounded_across_a_job() {
    let f = Fixture::new();
    let limits = Limits {
        io_bytes: 100,
        ..Limits::default()
    };
    let source = "Scope File\nFor (int i : range(100))\njson r = test:echo(\"a long enough piece of text\")\nloop\nend";
    let r = f.run_limited(source, json!({}), file(), &limits);
    assert_eq!(r.error.unwrap().code, "script.limit");
}

#[test]
fn time_is_bounded_by_default_and_a_looping_script_stops() {
    assert!(Limits::default().time.is_some());
    assert!(Limits::default().run.wall_clock.is_some());
    let limits = Limits {
        steps: u32::MAX,
        time: Some(std::time::Duration::from_millis(20)),
        ..Limits::default()
    };
    let spin = "For (int a : range(10000))\nFor (int b : range(10000))\nint c = 1\nloop\nloop";
    let r = Fixture::new().run_limited(
        &format!("Scope File\n{spin}\nend"),
        json!({}),
        file(),
        &limits,
    );
    assert_eq!(r.error.as_ref().unwrap().code, "script.limit");
    assert_eq!(r.outcome, Outcome::Crashed);
}

#[test]
fn trigonometry_gives_the_same_bits_everywhere() {
    let r = Fixture::new().run(
        "Scope File\nreport(toString(sin(1.0)))\nreport(toString(atan2(1.0, 2.0)))\nend",
        json!({}),
        file(),
    );
    assert!(r.error.is_none(), "{:?}", r.error);
    assert_eq!(r.reports(), ["0.8414709848078965", "0.4636476090008061"]);
}

#[test]
fn execute_calls_have_their_own_limit_apart_from_calls() {
    let f = executing();
    let limits = Limits {
        calls: 1,
        ..Limits::default()
    };
    let source = "Scope Run\nFor (int i : range(5))\njson r = test:run()\nloop\npass()\nend";
    let r = f.run_limited(source, json!({}), Target::Scratch, &limits);
    assert_eq!(r.outcome, Outcome::Passed);
    let limits = Limits {
        execute_calls: 2,
        ..Limits::default()
    };
    let r = f.run_limited(source, json!({}), Target::Scratch, &limits);
    assert_eq!(r.error.unwrap().code, "script.limit");
}

#[test]
fn a_required_suite_never_started_leaves_the_run_inconclusive() {
    let mut f = executing();
    f.functions.suite = true;
    let required = [("rust:test".to_owned(), "a".to_owned())];
    let run = |text: &str| {
        let env = f.env();
        let source = format!("Scope Run\njson h = test:start(\"{text}\")\njson r = test:wait(\"{text}\")\npass()\nend");
        let args = pw_script::bind_arguments(&source, "{}", &env).unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let limits = Limits::default();
        let mut options = pw_script::Options::new(&limits, &cancel);
        options.requires = &required;
        pw_script::run_batch(&source, &args, vec![Target::Scratch], &env, options)
    };
    let b = run("b");
    assert_eq!(b.outcome, Outcome::Inconclusive);
    assert_eq!(b.missing, required);
    let b = run("a");
    assert_eq!(b.outcome, Outcome::Passed);
    assert!(b.missing.is_empty());
}

#[test]
fn block_types_are_authority_for_an_execute_action() {
    let f = executing();
    let env = f.env();
    let source = "Scope Block\njson r = test:run()\npass()\nend";
    let args = pw_script::bind_arguments(source, "{}", &env).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let limits = Limits::default();
    let run = |types: &[String]| {
        let mut options = pw_script::Options::new(&limits, &cancel);
        options.block_types = Some(types);
        let target = vec![common::blocks(&["m0", "f1"])];
        pw_script::run_batch(source, &args, target, &env, options)
    };
    let b = run(&["code.function".to_owned()]);
    assert_eq!(
        b.documents[0].error.as_ref().unwrap().code,
        "script.execute-scope"
    );
    assert_eq!(b.outcome, Outcome::Crashed);
    assert_eq!(run(&["code.unit".to_owned()]).outcome, Outcome::Passed);
    assert_eq!(run(&["All".to_owned()]).outcome, Outcome::Passed);
}

#[test]
fn a_blocked_call_can_see_cancel() {
    // `test:blocked` waits as `run:wait` will: it returns `cancelled` once the run's Cancel fires.
    let f = executing();
    let source = "Scope Run\njson r = test:blocked()\nreport(r)\npass()\nend";
    let b = f.batch(source, vec![Target::Scratch], &Limits::default(), 1, false);
    assert_eq!(b.outcome, Outcome::Cancelled);
}

#[test]
fn only_a_terminal_answer_closes_a_handle() {
    let f = executing();
    // Still running: the handle stays open, so the run can't pass.
    let start = "json h = test:start(\"running\")\n";
    let r = run(
        &f,
        &format!("{start}json r = test:wait(\"running\")\npass()"),
    );
    assert_eq!(r.outcome, Outcome::Inconclusive);
    // An answer that doesn't say how the work ended is an error, not a completion.
    let start = "json h = test:start(\"silent\")\n";
    let r = run(
        &f,
        &format!("{start}json r = test:wait(\"silent\")\npass()"),
    );
    assert_eq!(r.outcome, Outcome::Failed);
}

#[test]
fn an_expectation_needs_an_explicit_match() {
    let f = executing();
    let r = run(
        &f,
        "json h = test:start(\"silent\")\njson r = test:expect(\"silent\", \"failed\")\npass()",
    );
    assert_eq!(r.counts.expected, 0);
    assert_eq!(r.outcome, Outcome::Failed);
}

#[test]
fn a_failed_expect_call_doesnt_count_as_expected() {
    // `test:refused` isn't a handle function, so this is the plain failed-call shape a worker's
    // refusal takes: nothing in it says `terminal`, so nothing closes.
    let f = executing();
    let r = run(
        &f,
        "json h = test:start(\"a\")\njson r = test:refused()\npass()",
    );
    assert_eq!(r.outcome, Outcome::Inconclusive);
}

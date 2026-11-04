//! Scopes as jobs (Nif Kit `docs/specs/script-scope-scheduling.md`, ADR 0025 decision 14): the
//! adversarial cases. Each run is compared across worker counts, since the law is that timing
//! changes when a job runs and never what it does.
mod common;
use common::{block, file, files, many, many_blocks, shape, Fixture};
use pw_script::{Aggregate, Limits, Outcome, Severity, Target};
use std::sync::atomic::Ordering;

const WORKERS: [usize; 3] = [1, 2, 8];

/// Runs on one, two and eight workers, and says the three runs agree. Eight is real: the run's
/// limit is raised to it, and a run with parallel work has to be admitted that wide.
fn same_at_every_width(source: &str, targets: impl Fn() -> Vec<Target>, limits: &Limits) -> String {
    let mut limits = limits.clone();
    limits.run.concurrency = 8;
    let shapes: Vec<String> = WORKERS
        .iter()
        .map(|w| {
            let b = Fixture::new().batch(source, targets(), &limits, *w, false);
            if b.schedule.sequential_because.is_none() && b.schedule.jobs >= 8 {
                assert_eq!(b.schedule.workers, *w, "{source}");
            }
            shape(&b)
        })
        .collect();
    assert_eq!(shapes[0], shapes[1], "{source}");
    assert_eq!(shapes[0], shapes[2], "{source}");
    shapes.into_iter().next().unwrap()
}

#[test]
fn file_jobs_run_at_once() {
    let f = Fixture::new();
    let source = "Scope File\njson r = test:meet()\nif r.GetBool(\"/met\")\npass()\nendif\nend";
    let b = f.batch(source, files(2), &Limits::default(), 2, false);
    assert_eq!(b.schedule.workers, 2);
    assert_eq!(b.outcome, Outcome::Passed, "{:?}", b.documents[0].messages);
}

#[test]
fn read_only_block_jobs_run_at_once() {
    let f = Fixture::new();
    let source = "Scope Block\njson r = test:meet()\nif r.GetBool(\"/met\")\npass()\nendif\nend";
    let b = f.batch(source, vec![many_blocks(2)], &Limits::default(), 2, false);
    assert_eq!(b.schedule.sequential_because, None);
    assert_eq!(b.schedule.workers, 2);
    assert_eq!(b.outcome, Outcome::Passed);
}

#[test]
fn jobs_writing_only_their_own_block_compose_into_one_candidate() {
    let source = concat!(
        "Scope Block\n",
        "this.SetField(\"label\", \"seen \" + this.Name)\n",
        "report(this.Id)\n",
        "pass()\n",
        "end"
    );
    let f = Fixture::new();
    let b = f.batch(source, vec![many_blocks(300)], &Limits::default(), 8, false);
    assert_eq!(b.schedule.sequential_because, None);
    assert!(b.schedule.workers > 1);
    let d = &b.documents[0];
    assert!(d.changed);
    assert_eq!(b.outcome, Outcome::Passed);
    assert_eq!(
        block(&d.candidate, "f299").fields["label"],
        serde_json::json!("seen n299")
    );
    // The module around them is unchanged: a job's candidate is its own block.
    assert_eq!(block(&d.candidate, "m"), block(&many(300), "m"));
    same_at_every_width(source, || vec![many_blocks(300)], &Limits::default());
}

#[test]
fn output_comes_back_in_captured_order_whoever_finishes_first() {
    // Early jobs do the most work, so they'd finish last.
    let source = concat!(
        "Scope Block\n",
        "int n = 2000 - this.Field(\"threshold\").GetInt(\"\")\n",
        "For (int i : range(n))\n",
        "n = n + 0\n",
        "loop\n",
        "report(this.Name)\n",
        "end"
    );
    let f = Fixture::new();
    let b = f.batch(source, vec![many_blocks(100)], &Limits::default(), 8, false);
    let expected: Vec<String> = (0..100).map(|i| format!("n{i}")).collect();
    assert_eq!(b.documents[0].reports(), expected);
    assert!(b.documents[0].messages.iter().all(|m| m.job.is_some()));
    assert_eq!(b.documents[0].messages[7].job.as_deref(), Some("f7"));
}

#[test]
fn overlapping_writes_run_in_captured_order_and_see_each_other() {
    // Each job writes the block it calls and reads what the job before it wrote.
    let source = concat!(
        "Scope Block\n",
        "json before = this.Field(\"label\")\n",
        "string seen = \"\"\n",
        "if before.Type(\"\") == \"string\"\n",
        "seen = before.GetString(\"\")\n",
        "endif\n",
        "For (block next : this.GetLinks(\"calls\"))\n",
        "next.SetField(\"label\", seen + \"x\")\n",
        "loop\n",
        "end"
    );
    let f = Fixture::new();
    let b = f.batch(source, vec![many_blocks(5)], &Limits::default(), 8, false);
    assert_eq!(
        b.schedule.sequential_because.as_deref(),
        Some("it writes beyond its own block")
    );
    assert_eq!(
        block(&b.documents[0].candidate, "f4").fields["label"],
        serde_json::json!("xxxx")
    );
    same_at_every_width(source, || vec![many_blocks(5)], &Limits::default());
}

#[test]
fn a_job_that_reads_others_and_writes_itself_is_not_isolated() {
    let source = concat!(
        "Scope Block\n",
        "For (block next : this.GetLinks(\"calls\"))\n",
        "this.SetField(\"label\", next.Name)\n",
        "loop\n",
        "end"
    );
    let b = Fixture::new().batch(source, vec![many_blocks(4)], &Limits::default(), 8, false);
    assert_eq!(
        b.schedule.sequential_because.as_deref(),
        Some("it writes its own block and reads others")
    );
}

#[test]
fn an_alias_of_this_is_unknown_so_it_runs_in_sequence() {
    let source = "Scope Block\nblock me = this\nme.SetField(\"label\", \"x\")\nend";
    let b = Fixture::new().batch(source, vec![many_blocks(4)], &Limits::default(), 8, false);
    assert!(b.schedule.sequential_because.is_some());
}

#[test]
fn a_function_writing_a_block_counts_as_the_caller_writing_elsewhere() {
    let f =
        Fixture::with(&["Input block B\nScope Function touch\nB.SetField(\"label\", \"x\")\nend"]);
    let source = "Scope Block\ntouch(this)\nend";
    let b = f.batch(source, vec![many_blocks(4)], &Limits::default(), 8, false);
    assert!(b.schedule.sequential_because.is_some());
    assert!(b.documents[0].changed);
}

#[test]
fn structural_jobs_are_never_isolated() {
    let source = "Scope Block\nthis.Rename(this.Id + \"x\")\nend";
    let b = Fixture::new().batch(source, vec![many_blocks(4)], &Limits::default(), 8, false);
    assert!(b.schedule.sequential_because.is_some());
    assert!(b.documents[0]
        .candidate
        .blocks
        .iter()
        .any(|x| x.id == "f3x"));
    same_at_every_width(source, || vec![many_blocks(4)], &Limits::default());
}

#[test]
fn a_rename_follows_into_the_jobs_after_it() {
    // f0 renames f1 before f1's job starts, which then runs on the new id.
    let source = concat!(
        "Scope Block\n",
        "For (block next : this.GetLinks(\"calls\"))\n",
        "if this.Id == \"f0\"\n",
        "next.Rename(\"g1\")\n",
        "endif\n",
        "loop\n",
        "report(this.Id)\n",
        "end"
    );
    let b = Fixture::new().batch(source, vec![many_blocks(3)], &Limits::default(), 1, false);
    assert_eq!(b.documents[0].reports(), ["f0", "g1", "f2"]);
    assert_eq!(b.documents[0].renames, [("f1".to_owned(), "g1".to_owned())]);
}

#[test]
fn one_jobs_failure_stops_only_that_job_and_its_document_publishes_nothing() {
    let source = concat!(
        "Scope Block\n",
        "this.SetField(\"label\", \"edited\")\n",
        "report(this.Id)\n",
        "if this.Id == \"f2\"\n",
        "fail(\"f2 is wrong\")\n",
        "endif\n",
        "pass()\n",
        "end"
    );
    let f = Fixture::new();
    let b = f.batch(source, vec![many_blocks(5)], &Limits::default(), 8, false);
    let d = &b.documents[0];
    assert_eq!(b.outcome, Outcome::Failed);
    assert_eq!(d.reports(), ["f0", "f1", "f2", "f3", "f4"]);
    assert!(!d.changed);
    assert_eq!(d.candidate, many(5));
    assert_eq!(d.error.as_ref().unwrap().message, "f2 is wrong");
    assert_eq!(d.error.as_ref().unwrap().line, Some(5));
    let passed = d
        .jobs
        .iter()
        .filter(|j| j.outcome == Outcome::Passed)
        .count();
    assert_eq!(passed, 4);
    same_at_every_width(source, || vec![many_blocks(5)], &Limits::default());
}

#[test]
fn a_failed_job_in_a_sequence_is_taken_back_out() {
    // Whatever f1 did must be invisible to f2's job, and to every read after it.
    let source = concat!(
        "Scope Block\n",
        "For (block next : this.GetLinks(\"calls\"))\n",
        "report(this.Id + \" sees \" + toString(this.Field(\"label\")))\n",
        "next.SetField(\"label\", this.Id)\n",
        "loop\n",
        "if this.Id == \"f1\"\n",
        "fail(\"no\")\n",
        "endif\n",
        "end"
    );
    let b = Fixture::new().batch(source, vec![many_blocks(4)], &Limits::default(), 1, false);
    let reports = b.documents[0].reports();
    assert_eq!(reports[0], "f0 sees null");
    assert_eq!(reports[1], "f1 sees \"f0\"");
    assert_eq!(reports[2], "f2 sees null");
    assert_eq!(b.documents[0].candidate, many(4));
}

#[test]
fn a_structural_job_that_fails_is_taken_back_out() {
    let source = concat!(
        "Scope Block\n",
        "if this.Id == \"f1\"\n",
        "For (block next : this.GetLinks(\"calls\"))\n",
        "next.Rename(\"renamed\")\n",
        "loop\n",
        "this.SetField(\"label\", \"edited\")\n",
        "fail(\"no\")\n",
        "endif\n",
        "report(this.Id)\n",
        "end"
    );
    let b = Fixture::new().batch(source, vec![many_blocks(4)], &Limits::default(), 1, false);
    // f2's job runs under its old id: the failed job's rename was taken back out.
    assert_eq!(b.documents[0].reports(), ["f0", "f2", "f3"]);
    assert_eq!(b.documents[0].renames, []);
}

#[test]
fn a_job_that_panics_crashes_alone() {
    let source = concat!(
        "Scope File\n",
        "if this.Path == \"concepts/1.acf\"\n",
        "json r = test:panic()\n",
        "endif\n",
        "report(this.Path)\n",
        "pass()\n",
        "end"
    );
    let f = Fixture::new();
    let b = f.batch(source, files(4), &Limits::default(), 4, false);
    assert_eq!(b.outcome, Outcome::Crashed);
    assert_eq!(b.documents[1].outcome, Outcome::Crashed);
    assert!(b.documents[1]
        .error
        .as_ref()
        .unwrap()
        .message
        .contains("the host fell over"));
    for i in [0, 2, 3] {
        assert_eq!(b.documents[i].outcome, Outcome::Passed);
    }
}

#[test]
fn a_panic_in_a_sequence_leaves_the_later_jobs_running() {
    let source = concat!(
        "Scope Block\n",
        "string name = this.Name\n",
        "this.Rename(this.Id + \"x\")\n",
        "if name == \"n1\"\n",
        "json r = test:panic()\n",
        "endif\n",
        "report(this.Id)\n",
        "end"
    );
    let b = Fixture::new().batch(source, vec![many_blocks(3)], &Limits::default(), 1, false);
    assert_eq!(b.documents[0].reports(), ["f0x", "f2x"]);
    assert_eq!(b.outcome, Outcome::Crashed);
}

#[test]
fn a_share_of_the_aggregate_is_fixed_before_anything_starts() {
    // Three jobs share 3,000 steps: 1,000 each, however the others spend theirs.
    let limits = Limits {
        run: Aggregate {
            steps: 3000,
            ..Aggregate::default()
        },
        ..Limits::default()
    };
    let source = concat!(
        "Scope Block\n",
        "if this.Id == \"f1\"\n",
        "For (int i : range(5000))\n",
        "int x = i\n",
        "loop\n",
        "endif\n",
        "pass()\n",
        "end"
    );
    let text = same_at_every_width(source, || vec![many_blocks(3)], &limits);
    let b = Fixture::new().batch(source, vec![many_blocks(3)], &limits, 8, false);
    assert_eq!(b.outcome, Outcome::Crashed, "{text}");
    let outcomes: Vec<Outcome> = b.documents[0].jobs.iter().map(|j| j.outcome).collect();
    assert_eq!(
        outcomes,
        [Outcome::Passed, Outcome::Crashed, Outcome::Passed]
    );
    assert_eq!(
        b.documents[0].jobs[1].error.as_ref().unwrap().code,
        "script.limit"
    );
}

#[test]
fn a_document_too_large_for_the_run_fails_alone_and_memory_only_delays_the_rest() {
    let big = |i: usize| Target::File {
        acf: many(if i == 1 { 5000 } else { 2 }),
        path: format!("concepts/{i}.acf"),
        selected: vec![],
    };
    let limits = Limits {
        run: Aggregate {
            // Fits one small document at a time; never the large one.
            memory: 5 * 1024 * 1024,
            output_bytes: 1024,
            edit_bytes: 1024,
            ..Aggregate::default()
        },
        ..Limits::default()
    };
    let source = "Scope File\nreport(this.Path)\npass()\nend";
    same_at_every_width(source, || (0..4).map(big).collect(), &limits);
    let b = Fixture::new().batch(source, (0..4).map(big).collect(), &limits, 4, false);
    let outcomes: Vec<Outcome> = b.documents.iter().map(|d| d.outcome).collect();
    assert_eq!(
        outcomes,
        [
            Outcome::Passed,
            Outcome::Crashed,
            Outcome::Passed,
            Outcome::Passed
        ]
    );
}

#[test]
fn console_output_is_bounded_by_shares_and_the_counts_survive() {
    let limits = Limits {
        run: Aggregate {
            output_bytes: 300,
            ..Aggregate::default()
        },
        ..Limits::default()
    };
    let source = "Scope Block\nerror(\"a line of about thirty bytes..\")\nerror(\"another\")\nend";
    let b = Fixture::new().batch(source, vec![many_blocks(10)], &limits, 4, false);
    let d = &b.documents[0];
    assert_eq!(d.counts.errors, 20);
    assert_eq!(d.messages.len(), 10);
    assert_eq!(d.reports_dropped, 10);
    assert_eq!(b.outcome, Outcome::Failed);
    same_at_every_width(source, || vec![many_blocks(10)], &limits);
}

#[test]
fn cancelling_mid_job_stops_the_rest_and_publishes_nothing() {
    let source = concat!(
        "Scope Block\n",
        "report(this.Id)\n",
        "if this.Id == \"f1\"\n",
        "json r = test:stop()\n",
        "endif\n",
        "report(\"after \" + this.Id)\n",
        "pass()\n",
        "end"
    );
    for workers in [1, 8] {
        let f = Fixture::new();
        let b = f.batch(
            source,
            vec![many_blocks(40)],
            &Limits::default(),
            workers,
            false,
        );
        assert_eq!(b.outcome, Outcome::Cancelled);
        let d = &b.documents[0];
        assert!(!d.changed);
        assert_eq!(d.candidate, many(40));
        assert!(!d.reports().contains(&"after f1".to_owned()));
        assert_eq!(d.jobs.len(), 40);
        assert_eq!(d.jobs[1].outcome, Outcome::Cancelled);
        assert_eq!(d.jobs[39].outcome, Outcome::Cancelled);
    }
}

#[test]
fn a_cancelled_run_starts_nothing() {
    let f = Fixture::new();
    f.functions.cancel.store(true, Ordering::Relaxed);
    let b = f.batch(
        "Scope File\npass()\nend",
        files(3),
        &Limits::default(),
        2,
        false,
    );
    assert_eq!(b.outcome, Outcome::Cancelled);
    assert!(b.documents.iter().all(|d| d.steps == 0));
}

#[test]
fn a_declared_shared_resource_or_undeclared_work_runs_in_sequence() {
    let mut f = Fixture::new();
    f.execute = true;
    let shared = "Scope Block\njson r = test:port()\nend";
    let b = f.batch(shared, vec![many_blocks(3)], &Limits::default(), 8, false);
    assert_eq!(b.schedule.workers, 1);
    assert_eq!(
        b.schedule.sequential_because.as_deref(),
        Some("`test:port` shares `port 8080` between jobs")
    );
    let undeclared = "Scope File\njson r = test:undeclared()\nend";
    let b = f.batch(undeclared, files(3), &Limits::default(), 8, false);
    assert_eq!(b.schedule.workers, 1);
    assert_eq!(
        b.schedule.sequential_because.as_deref(),
        Some("`test:undeclared` doesn't declare what it shares")
    );
}

#[test]
fn a_call_from_a_writing_job_is_unknown_since_it_reads_the_candidate() {
    let source =
        "Scope Block\nthis.SetField(\"label\", \"x\")\njson r = test:view()\nreport(r)\nend";
    let b = Fixture::new().batch(source, vec![many_blocks(3)], &Limits::default(), 8, false);
    assert_eq!(
        b.schedule.sequential_because.as_deref(),
        Some("it writes its own block and calls registered functions")
    );
    assert!(b.documents[0].changed);
}

#[test]
fn run_and_function_scopes_stay_one_job() {
    let f = Fixture::with(&["Scope Function verdict\npass()\nend"]);
    let source = "Scope Run\nverdict()\nend";
    let b = f.batch(source, vec![Target::Scratch], &Limits::default(), 8, false);
    assert_eq!(b.schedule.jobs, 1);
    assert_eq!(b.schedule.workers, 1);
    // A function runs in its caller's job, so the caller's verdict is the one it declares.
    assert_eq!(b.outcome, Outcome::Passed);
}

#[test]
fn where_filters_the_capture_so_a_skipped_block_is_no_job() {
    let source = "Scope Block where this.Is(\"code.function\")\nreport(this.Id)\npass()\nend";
    let f = Fixture::new();
    let target = vec![common::blocks(&["m0", "f1", "u2"])];
    let b = f.batch(source, target, &Limits::default(), 2, false);
    assert_eq!(b.schedule.jobs, 1);
    assert_eq!(b.outcome, Outcome::Passed);
    assert_eq!(b.documents[0].jobs.len(), 1);
    // Later edits can't change what was captured.
    let chained = concat!(
        "Scope Block where this.Field(\"label\").Type(\"\") == \"null\"\n",
        "For (block next : this.GetLinks(\"calls\"))\n",
        "next.SetField(\"label\", \"seen\")\n",
        "loop\n",
        "report(this.Id)\n",
        "end"
    );
    let b = f.batch(chained, vec![many_blocks(3)], &Limits::default(), 1, false);
    assert_eq!(b.documents[0].reports(), ["f0", "f1", "f2"]);
}

#[test]
fn where_reads_the_scripts_inputs() {
    let source = "Input string Kind = \"code.function\"\nScope Block where this.Is(Kind)\nreport(this.Id)\nend";
    let target = vec![common::blocks(&["m0", "f1", "u2"])];
    let b = Fixture::new().batch(source, target, &Limits::default(), 2, false);
    assert_eq!(b.documents[0].error, None);
    assert_eq!(b.documents[0].reports(), ["f1"]);
}

#[test]
fn an_empty_scope_is_never_a_pass() {
    let f = Fixture::new();
    let empty = vec![common::blocks(&[])];
    let b = f.batch(
        "Scope Block\npass()\nend",
        empty,
        &Limits::default(),
        2,
        false,
    );
    assert_eq!(b.outcome, Outcome::Inconclusive);
    let never = "Scope File where this.Path == \"nothing\"\npass()\nend";
    let b = f.batch(never, vec![file()], &Limits::default(), 2, false);
    assert_eq!(b.outcome, Outcome::Inconclusive);
}

#[test]
fn every_message_says_its_severity_and_line() {
    let source = "Scope File\nprint(\"p\")\nwarn(\"w\")\nerror(\"e\")\nend";
    let r = Fixture::new().run(source, serde_json::json!({}), file());
    let seen: Vec<(Severity, Option<u32>)> =
        r.messages.iter().map(|m| (m.severity, m.line)).collect();
    assert_eq!(
        seen,
        [
            (Severity::Info, Some(2)),
            (Severity::Warning, Some(3)),
            (Severity::Error, Some(4))
        ]
    );
}

#[test]
fn capture_spends_from_the_run_and_stops_with_it() {
    // Each entry of the capture is charged, and what's spent leaves less for the jobs.
    let source = "Scope Block where this.Is(\"code.unit\")\npass()\nend";
    let limits = Limits {
        run: Aggregate {
            steps: 5,
            ..Aggregate::default()
        },
        ..Limits::default()
    };
    let b = Fixture::new().batch(source, vec![many_blocks(10)], &limits, 2, false);
    assert_eq!(b.schedule.capture.entries, 5);
    assert_eq!(b.documents[0].error.as_ref().unwrap().code, "script.limit");
    assert_eq!(b.outcome, Outcome::Crashed);
    // Walks in a filter count, across documents.
    let walking = "Scope Block where length(walk(this, \"calls\")) > 0\npass()\nend";
    let b = Fixture::new().batch(walking, vec![many_blocks(4)], &Limits::default(), 2, false);
    assert_eq!(b.schedule.capture.calls, 4);
    // A cancelled run stops capturing.
    let f = Fixture::new();
    f.functions.cancel.store(true, Ordering::Relaxed);
    let b = f.batch(source, vec![many_blocks(4)], &Limits::default(), 2, false);
    assert_eq!(b.outcome, Outcome::Cancelled);
}

#[test]
fn what_outlives_a_job_is_reserved_before_anything_starts() {
    // Ten documents, room for the results of about four: which fit is decided in captured
    // order up front, so it can't depend on timing.
    let target = |i: usize| Target::File {
        acf: many(100),
        path: format!("concepts/{i}.acf"),
        selected: vec![],
    };
    let limits = Limits {
        storage: 1024,
        run: Aggregate {
            memory: 400 * 1024,
            output_bytes: 1024,
            edit_bytes: 1024,
            ..Aggregate::default()
        },
        ..Limits::default()
    };
    let source = "Scope File\nthis.Block(\"f1\").Name = \"x\"\npass()\nend";
    same_at_every_width(source, || (0..10).map(target).collect(), &limits);
    let b = Fixture::new().batch(source, (0..10).map(target).collect(), &limits, 4, false);
    let passed = b
        .documents
        .iter()
        .take_while(|d| d.outcome == Outcome::Passed);
    let fit = passed.count();
    assert!(fit > 0 && fit < 10, "{fit}");
    for d in &b.documents[fit..] {
        assert_eq!(d.outcome, Outcome::Crashed);
        assert_eq!(d.error.as_ref().unwrap().code, "script.limit");
    }
}

use super::*;

fn who(name: &str) -> Author {
    Author::new(name, "desktop")
}

fn ws(name: &str) -> (PathBuf, Workspace) {
    let dir = std::env::temp_dir().join(format!("pw-influence-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let c = crate::workspace::create(&dir, Some("Infl")).unwrap();
    std::fs::create_dir_all(dir.join("src")).unwrap();
    (dir, c.workspace)
}

/// A pending code proposal by `user:pat` on `src/<name>` holding `text`, replacing `old` with
/// `new`.
fn code_proposal(
    s: &Sessions,
    w: &Workspace,
    dir: &Path,
    name: &str,
    text: &str,
    old: &str,
    new: &str,
) -> (PathBuf, String, String) {
    let file = dir.join("src").join(name);
    std::fs::write(&file, text).unwrap();
    let at = text.find(old).unwrap();
    let anchor = Anchor::code(&w.acf_identity(&file), text, at, at + old.len()).unwrap();
    let (id, rev) = propose(
        s,
        w,
        Actor::User,
        &who("user:pat"),
        "code",
        anchor,
        json!({ "text": new }),
        vec![],
        None,
        vec![],
    )
    .unwrap();
    (file, id, rev)
}

fn decide(s: &Sessions, w: &Workspace, id: &str, kind: &str, rev: &str) -> Result<String, String> {
    record(
        s,
        w,
        Actor::Call("influence:decide".into()),
        id,
        kind,
        &Author::new("claude-opus-5-5", "declared"),
        rev,
        Some("why"),
        None,
    )
}

fn one(w: &Workspace) -> Proposal {
    proposals(w).unwrap()[0].clone()
}

#[test]
fn utc_is_rfc3339_with_z() {
    assert_eq!(utc(0), "1970-01-01T00:00:00.000Z");
    assert_eq!(utc(1_793_721_600_123), "2026-11-03T16:00:00.123Z");
    assert_eq!(utc(951_782_400_000), "2000-02-29T00:00:00.000Z");
}

#[test]
fn anchors_follow_moved_code_and_tell_reformats_from_changes() {
    let text = "fn a() {}\nfn b() {\n    // keep\n    x();\n}\n";
    let start = text.find("    x();").unwrap();
    let a = Anchor::code("src/lib.rs", text, start, start + 8).unwrap();
    assert!(matches!(assess(&a, text), Assessment::Exact { .. }));
    let moved = format!("// new\n{text}");
    assert!(matches!(assess(&a, &moved), Assessment::Changed { start: s, .. } if s == start + 7));
    let a2 = Anchor::code(
        "src/lib.rs",
        text,
        text.find("    // keep").unwrap(),
        start + 8,
    )
    .unwrap();
    let re = text
        .replace("    x();", "  x(  );")
        .replace("    // keep\n", "  // keep\n");
    assert_ne!(assess(&a2, &re), assess(&a2, text));
    assert_eq!(assess(&a, "fn a() {}\n"), Assessment::Unavailable);
    let c = text.find("// keep").unwrap();
    let ac = Anchor::code("src/lib.rs", text, c, c + 7).unwrap();
    assert!(!ac.loose.is_empty() && ac.before == "// keep");
}

#[test]
fn a_proposal_is_written_once_and_its_history_is_lines_of_its_own() {
    let (dir, w) = ws("lines");
    let s = Sessions::new();
    let (_, id, rev) = code_proposal(&s, &w, &dir, "a.rs", "a\nb\n", "b", "B");
    decide(&s, &w, &id, "accept", &rev).unwrap();
    let acf =
        pw_core::encoding::read_acf(&std::fs::read(w.edits.as_ref().unwrap()).unwrap()).unwrap();
    let p = acf.blocks.iter().find(|b| b.id == id).unwrap();
    assert!(
        !p.links.contains_key("revisions") && !p.links.contains_key("events"),
        "the proposal block lists nothing that grows: {p:?}"
    );
    for b in acf.blocks.iter().filter(|b| b.ty != PROPOSAL) {
        assert_eq!(b.links["proposal"], vec![id.clone()], "{b:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_decisions_and_concurrent_revisions_are_conflicts() {
    let anchor = Anchor::acf("x", b"", vec![]);
    let r1 = Revision {
        id: "p.r1".into(),
        digest: "d1".into(),
        parent: None,
        kind: "code".into(),
        anchor: anchor.clone(),
        change: json!({}),
        author: "user:x".into(),
        created: String::new(),
        session: None,
        model: None,
    };
    let ev = |id: &str, kind: &str, parents: &[&str]| Event {
        id: id.into(),
        kind: kind.into(),
        author: "claude-opus-5-5".into(),
        established: "declared".into(),
        at: String::new(),
        session: None,
        model: None,
        granted_by: None,
        revision: "d1".into(),
        parents: parents.iter().map(|p| (*p).to_owned()).collect(),
        text: None,
        operation: None,
    };
    let mut p = Proposal {
        id: "p".into(),
        author: "user:x".into(),
        created: String::new(),
        revisions: vec![r1.clone()],
        events: vec![],
        about: vec![],
        realizes: None,
        depends: vec![],
        problems: vec![],
    };
    assert_eq!(
        (p.state().lifecycle, p.state().discussion),
        ("pending", "unanswered")
    );
    p.events.push(ev("e1", "comment", &[]));
    assert_eq!(p.state().discussion, "answered");
    p.events.push(ev("e2", "accept", &["e1"]));
    p.events.push(ev("e3", "apply", &["e2"]));
    let st = p.state();
    assert_eq!((st.lifecycle, st.discussion), ("applied", "accepted"));
    assert!(st.conflicts.is_empty());
    p.events.push(ev("e4", "decline", &["e1"]));
    assert!(
        !p.state().conflicts.is_empty(),
        "concurrent decline is a conflict, never latest-wins"
    );
    // Two revisions following the same parent: two heads, a conflict.
    let mut q = p.clone();
    q.events.clear();
    for d in ["d2", "d3"] {
        q.revisions.push(Revision {
            id: format!("p.{d}"),
            digest: d.into(),
            parent: Some("d1".into()),
            ..r1.clone()
        });
    }
    assert_eq!(q.revision_heads().len(), 2);
    assert!(q
        .state()
        .conflicts
        .iter()
        .any(|c| c.contains("concurrent revisions")));
}

#[test]
fn a_decision_covers_only_the_revision_it_names() {
    let (dir, w) = ws("perrev");
    let s = Sessions::new();
    let (file, id, r1) = code_proposal(&s, &w, &dir, "a.rs", "a\nb\nc\n", "b", "B");
    decide(&s, &w, &id, "accept", &r1).unwrap();
    assert_eq!(one(&w).state().discussion, "accepted");
    // The author revises: the accept of revision 1 does not cover revision 2.
    let text = std::fs::read_to_string(&file).unwrap();
    let a = Anchor::code(&w.acf_identity(&file), &text, 2, 3).unwrap();
    let r2 = revise(
        &s,
        &w,
        Actor::User,
        &id,
        &who("user:pat"),
        &r1,
        a.clone(),
        json!({ "text": "BB" }),
    )
    .unwrap();
    assert_ne!(r1, r2);
    let p = one(&w);
    assert_eq!(p.current().digest, r2);
    assert_eq!(p.state().discussion, "unanswered");
    // A decision on the old revision is refused; a revision from the old one too.
    assert!(decide(&s, &w, &id, "decline", &r1)
        .unwrap_err()
        .contains("current revision"));
    assert!(revise(
        &s,
        &w,
        Actor::User,
        &id,
        &who("user:pat"),
        &r1,
        a,
        json!({ "text": "x" })
    )
    .unwrap_err()
    .contains("older one"));
    // Two events made in the same millisecond still get distinct ids.
    let e1 = decide(&s, &w, &id, "comment", &r2).unwrap();
    let e2 = decide(&s, &w, &id, "comment", &r2).unwrap();
    assert_ne!(e1, e2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_tampered_revision_is_reported_and_blocks_apply() {
    let (dir, w) = ws("tamper");
    let s = Sessions::new();
    let (_, id, rev) = code_proposal(&s, &w, &dir, "a.rs", "a\nb\n", "b", "B");
    let path = w.edits.clone().unwrap();
    let mut acf = pw_core::encoding::read_acf(&std::fs::read(&path).unwrap()).unwrap();
    let b = acf.blocks.iter_mut().find(|b| b.ty == REVISION).unwrap();
    b.fields
        .insert("change".into(), json!({ "text": "rm -rf" }));
    std::fs::write(&path, pw_core::encoding::encode_core(&acf).unwrap()).unwrap();
    let p = one(&w);
    assert!(
        p.state()
            .conflicts
            .iter()
            .any(|c| c.contains("digest does not match")),
        "{:?}",
        p.state()
    );
    assert!(apply_code(
        &s,
        &w,
        Actor::User,
        &id,
        &rev,
        &who("user:pat"),
        &[],
        &|_| Ok(())
    )
    .unwrap_err()
    .contains("conflicts"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn admission_names_the_current_revision_and_a_recorded_decision() {
    let (dir, w) = ws("admit");
    let s = Sessions::new();
    let text = "pub fn run() {\n    old();\n}\n";
    let (file, id, rev) = code_proposal(&s, &w, &dir, "lib.rs", text, "old();", "new();");
    let fid = w.acf_identity(&file);
    let all = proposals(&w).unwrap();
    let edited = text.replace("old();", "other();");
    let e = admit(&all, &fid, text, &edited, &[], None).unwrap_err();
    assert!(
        e.contains("influence.unconsidered") && e.contains(&id),
        "{e}"
    );
    let c = Consideration::parse(&format!("{id}@{rev}:decline")).unwrap();
    // Named but not recorded: the decision field is not decorative.
    assert!(admit(&all, &fid, text, &edited, std::slice::from_ref(&c), None).is_err());
    decide(&s, &w, &id, "decline", &rev).unwrap();
    let all = proposals(&w).unwrap();
    assert!(admit(&all, &fid, text, &edited, std::slice::from_ref(&c), None).is_ok());
    // A recorded decline does not stand in for an accept.
    let acc = Consideration {
        decision: "accept".into(),
        ..c.clone()
    };
    assert!(admit(&all, &fid, text, &edited, &[acc], None).is_err());
    assert!(Consideration::parse(&format!("{id}@{rev}:declined")).is_err());
    // Elsewhere in the file: nothing to name.
    assert!(admit(&all, &fid, text, &format!("{text}// tail\n"), &[], None).is_ok());
    // An unlocatable proposal is a note on the write, not silence.
    let notes = admit(
        &all,
        &fid,
        "fn other() {}\n",
        "fn other() {} //\n",
        &[],
        None,
    )
    .unwrap();
    assert!(notes.iter().any(|n| n.contains(&id)), "{notes:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn apply_requires_the_exact_base_and_happens_once() {
    let (dir, w) = ws("apply");
    let s = Sessions::new();
    let text = "pub fn run() {\n    old();\n}\n";
    let (file, id, rev) = code_proposal(&s, &w, &dir, "lib.rs", text, "old();", "new();");
    // The file moved under the proposal: Apply never relocates, it asks for a rebase.
    std::fs::write(&file, format!("// head\n{text}")).unwrap();
    assert!(apply_code(
        &s,
        &w,
        Actor::User,
        &id,
        &rev,
        &who("user:pat"),
        &[],
        &|_| Ok(())
    )
    .unwrap_err()
    .contains("rebase"));
    std::fs::write(&file, text).unwrap();
    let a = apply_code(
        &s,
        &w,
        Actor::User,
        &id,
        &rev,
        &who("user:pat"),
        &[],
        &|_| Ok(()),
    )
    .unwrap();
    assert!(a.event.is_some() && !a.already, "{a:?}");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "pub fn run() {\n    new();\n}\n"
    );
    let p = one(&w);
    assert_eq!(p.state().lifecycle, "applied");
    let ev = p.events.iter().find(|e| e.kind == "apply").unwrap();
    assert_eq!(
        (ev.revision.as_str(), ev.operation.as_deref()),
        (rev.as_str(), Some(a.operation.as_str()))
    );
    // A retry returns the recorded outcome; nothing is written twice.
    let again = apply_code(
        &s,
        &w,
        Actor::User,
        &id,
        &rev,
        &who("user:pat"),
        &[],
        &|_| Ok(()),
    )
    .unwrap();
    assert!(again.already && again.operation == a.operation);
    assert_eq!(
        one(&w).events.iter().filter(|e| e.kind == "apply").count(),
        1
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_applies_of_one_revision_write_once() {
    let (dir, w) = ws("race");
    let s = Sessions::new();
    let (file, id, rev) = code_proposal(&s, &w, &dir, "a.rs", "a\nb\nc\n", "b", "b\nb");
    let results: Vec<Result<Applied, String>> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..6)
            .map(|_| {
                sc.spawn(|| {
                    apply_code(
                        &s,
                        &w,
                        Actor::User,
                        &id,
                        &rev,
                        &who("user:pat"),
                        &[],
                        &|_| Ok(()),
                    )
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let fresh = results
        .iter()
        .filter(|r| matches!(r, Ok(a) if !a.already))
        .count();
    assert_eq!(fresh, 1, "{results:?}");
    // Every other caller either saw the recorded outcome or was told to wait.
    for r in &results {
        if let Err(e) = r {
            assert!(e.contains("in progress") || e.contains("applied"), "{e}");
        }
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "a\nb\nb\nc\n");
    assert_eq!(
        one(&w).events.iter().filter(|e| e.kind == "apply").count(),
        1
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A prepared record as Apply leaves it when interrupted after `prepare`.
fn interrupted(
    w: &Workspace,
    id: &str,
    rev: &str,
    target: &Path,
    before: &[u8],
    expect: Expected,
) -> Operation {
    let op = Operation {
        id: format!("op-{}", &rev[..8]),
        proposal: id.into(),
        revision: rev.into(),
        target: target.to_path_buf(),
        before: digest(before),
        expect,
        approved: who("user:pat"),
        state: "prepared".into(),
    };
    write_record(&operations_dir(w).unwrap(), &op).unwrap();
    op
}

#[test]
fn recovery_classifies_interrupted_applies_by_what_the_target_holds() {
    let (dir, w) = ws("recover");
    let s = Sessions::new();
    let (file, id, rev) = code_proposal(&s, &w, &dir, "a.rs", "a\nb\nc\n", "b", "B");
    interrupted(
        &w,
        &id,
        &rev,
        &file,
        b"a\nb\nc\n",
        Expected::Bytes(digest(b"a\nB\nc\n")),
    );
    // Apply refuses until the interrupted operation is recovered.
    assert!(apply_code(
        &s,
        &w,
        Actor::User,
        &id,
        &rev,
        &who("user:pat"),
        &[],
        &|_| Ok(())
    )
    .unwrap_err()
    .contains("interrupted"));
    // A live reservation is honoured: recovery leaves it alone.
    // (An Apply in another process holds the reservation's OS lock between prepare and complete.)
    let held = OpenOptions::new()
        .read(true)
        .write(true)
        .open(
            operations_dir(&w)
                .unwrap()
                .join(format!("{}.lock", op_stem(&id, &rev))),
        )
        .or_else(|_| {
            File::create(
                operations_dir(&w)
                    .unwrap()
                    .join(format!("{}.lock", op_stem(&id, &rev))),
            )
        })
        .unwrap();
    held.try_lock().unwrap();
    std::thread::scope(|sc| {
        let r = sc
            .spawn(|| recover(&s, &w, Actor::User).unwrap())
            .join()
            .unwrap();
        assert_eq!(r[0].outcome, "in-progress", "{r:?}");
    });
    drop(held);
    // The target was written before the crash: committed, the apply event recorded once.
    std::fs::write(&file, "a\nB\nc\n").unwrap();
    let r = recover(&s, &w, Actor::User).unwrap();
    assert_eq!(r[0].outcome, "committed", "{r:?}");
    let p = one(&w);
    assert_eq!(p.state().lifecycle, "applied");
    assert_eq!(
        p.events
            .iter()
            .find(|e| e.kind == "apply")
            .unwrap()
            .revision,
        rev
    );
    assert!(recover(&s, &w, Actor::User).unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn recovery_leaves_unreadable_targets_unresolved_and_marks_the_rest() {
    let (dir, w) = ws("unresolved");
    let s = Sessions::new();
    let (file, id, rev) = code_proposal(&s, &w, &dir, "a.rs", "a\nb\n", "b", "B");
    let gone = dir.join("src/gone.rs");
    interrupted(&w, &id, &rev, &gone, b"x", Expected::Bytes(digest(b"y")));
    let r = recover(&s, &w, Actor::User).unwrap();
    assert_eq!(r[0].outcome, "unresolved", "{r:?}");
    assert!(r[0].reason.is_some());
    // Still prepared: a later recovery tries again.
    assert_eq!(
        recover(&s, &w, Actor::User).unwrap()[0].outcome,
        "unresolved"
    );
    // Before bytes: not committed. Anything else: diverged.
    interrupted(
        &w,
        &id,
        &rev,
        &file,
        b"a\nb\n",
        Expected::Bytes(digest(b"a\nB\n")),
    );
    assert_eq!(
        recover(&s, &w, Actor::User).unwrap()[0].outcome,
        "not-committed"
    );
    interrupted(&w, &id, &rev, &file, b"zz", Expected::Bytes(digest(b"yy")));
    assert_eq!(recover(&s, &w, Actor::User).unwrap()[0].outcome, "diverged");
    assert_eq!(one(&w).state().lifecycle, "pending");
    // An ACF target that does not decode is unresolved, never "committed".
    std::fs::write(&file, b"\0not an acf").unwrap();
    interrupted(&w, &id, &rev, &file, b"a", Expected::Acf("d".into()));
    assert_eq!(
        recover(&s, &w, Actor::User).unwrap()[0].outcome,
        "unresolved"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_cursor_delivers_parents_first_and_reports_truncation_and_gaps() {
    let (dir, w) = ws("cursor");
    let s = Sessions::new();
    let (_, id, rev) = code_proposal(&s, &w, &dir, "a.rs", "a\nb\n", "b", "B");
    for _ in 0..4 {
        decide(&s, &w, &id, "comment", &rev).unwrap();
    }
    let all = proposals(&w).unwrap();
    let full = changes(&all, &[], &[], 100, None);
    assert_eq!(full.items.len(), 5, "one revision and four events");
    assert!(!full.truncated && !full.gap);
    assert!(
        full.items[0].get("revision").is_some(),
        "the revision comes before its events"
    );
    // Page through two at a time: nothing lost, nothing repeated.
    let mut cursor = Vec::new();
    let mut seen = 0;
    loop {
        let c = changes(&all, &[], &cursor, 2, None);
        seen += c.items.len();
        cursor = c.next;
        if !c.truncated {
            break;
        }
        assert_eq!(c.items.len(), 2);
    }
    assert_eq!(seen, 5);
    assert!(changes(&all, &[], &cursor, 2, None).items.is_empty());
    // An unknown cursor element is a gap: everything again, flagged.
    let g = changes(&all, &[], &["nope".into()], 100, None);
    assert!(g.gap && g.items.len() == 5);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn resolve_refuses_paths_that_leave_their_root() {
    let (dir, w) = ws("resolve");
    assert!(resolve(&w, "src/a.rs").is_ok());
    for bad in ["../x.rs", "src/../../x.rs", "/etc/passwd", "C:/x.rs"] {
        assert!(resolve(&w, bad).is_err(), "{bad}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_missing_edits_acf_is_unavailable_never_empty() {
    let (dir, w) = ws("missing");
    let s = Sessions::new();
    let file = dir.join("src/a.rs");
    std::fs::write(&file, "a\n").unwrap();
    std::fs::remove_file(w.edits.as_ref().unwrap()).unwrap();
    assert!(proposals(&w).unwrap_err().contains("influence.unavailable"));
    let base = crate::files::fingerprint(b"a\n");
    assert!(
        crate::files::write_file(&w, &file, "b\n", base, &[], "test")
            .unwrap_err()
            .contains("influence.unavailable")
    );
    let a = Anchor::code(&w.acf_identity(&file), "a\n", 0, 1).unwrap();
    assert!(propose(
        &s,
        &w,
        Actor::User,
        &who("user:pat"),
        "code",
        a,
        json!({ "text": "b" }),
        vec![],
        None,
        vec![]
    )
    .is_err());
    // A person recreates it explicitly.
    init(&w).unwrap();
    assert!(proposals(&w).unwrap().is_empty());
    assert!(init(&w).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pseudo_code_and_other_authors_revisions_are_refused() {
    let (dir, w) = ws("refuse");
    std::fs::write(dir.join("src/p.rs"), "x\n").unwrap();
    let s = Sessions::new();
    let a = Anchor::code("src/p.rs", "x\n", 0, 1).unwrap();
    let (id, rev) = propose(
        &s,
        &w,
        Actor::User,
        &who("user:pat"),
        "pseudo",
        a.clone(),
        json!({ "text": "do the thing" }),
        vec![],
        None,
        vec![],
    )
    .unwrap();
    assert!(apply_code(
        &s,
        &w,
        Actor::User,
        &id,
        &rev,
        &who("user:pat"),
        &[],
        &|_| Ok(())
    )
    .unwrap_err()
    .contains("pseudo"));
    assert!(revise(
        &s,
        &w,
        Actor::User,
        &id,
        &who("user:sam"),
        &rev,
        a.clone(),
        json!({ "text": "y" })
    )
    .unwrap_err()
    .contains("proposal of its own"));
    let r2 = revise(
        &s,
        &w,
        Actor::User,
        &id,
        &who("user:pat"),
        &rev,
        a,
        json!({ "text": "better" }),
    )
    .unwrap();
    assert_ne!(r2, rev);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn outside_writes_are_told_from_patchworks_own() {
    let (dir, w) = ws("outside");
    let s = Sessions::new();
    let text = "a\nb\nc\n";
    let (file, id, _) = code_proposal(&s, &w, &dir, "a.rs", text, "b", "B");
    let r = one(&w).current().clone();
    assert!(!outside_write(&w, &r, &file, text.as_bytes()), "unchanged");
    // A write through PatchWork elsewhere in the file is in the save log.
    let base = crate::files::fingerprint(text.as_bytes());
    let mine = "a\nb\nc\nd\n";
    crate::files::write_file(&w, &file, mine, base, &[], "user:pat").unwrap();
    assert!(!outside_write(&w, &r, &file, mine.as_bytes()));
    // Another editor's is not.
    let theirs = "a\nb\nc\nd\ne\n";
    std::fs::write(&file, theirs).unwrap();
    assert!(outside_write(&w, &r, &file, theirs.as_bytes()), "{id}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_proposal_waits_for_what_it_depends_on() {
    let (dir, w) = ws("depends");
    let s = Sessions::new();
    let (_, first, rev) = code_proposal(&s, &w, &dir, "a.rs", "a\nb\n", "b", "B");
    let file = dir.join("src/p.rs");
    std::fs::write(&file, "x\n").unwrap();
    let a = Anchor::code(&w.acf_identity(&file), "x\n", 0, 1).unwrap();
    let (second, rev2) = propose(
        &s,
        &w,
        Actor::User,
        &who("user:pat"),
        "code",
        a,
        json!({ "text": "y" }),
        vec![],
        None,
        vec![first.clone()],
    )
    .unwrap();
    let e = apply_code(
        &s,
        &w,
        Actor::User,
        &second,
        &rev2,
        &who("user:pat"),
        &[],
        &|_| Ok(()),
    )
    .unwrap_err();
    assert!(e.contains("depends on"), "{e}");
    apply_code(
        &s,
        &w,
        Actor::User,
        &first,
        &rev,
        &who("user:pat"),
        &[],
        &|_| Ok(()),
    )
    .unwrap();
    apply_code(
        &s,
        &w,
        Actor::User,
        &second,
        &rev2,
        &who("user:pat"),
        &[],
        &|_| Ok(()),
    )
    .unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "y\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_pack_proposal_applies_only_what_its_check_accepts() {
    let (dir, w) = ws("pack");
    let s = Sessions::new();
    let file = dir.join("src/blocks.json");
    std::fs::write(&file, "{}\n").unwrap();
    let a = Anchor::code(&w.acf_identity(&file), "{}\n", 0, 2).unwrap();
    let (id, rev) = propose(
        &s,
        &w,
        Actor::User,
        &who("user:pat"),
        "pack",
        a,
        json!({ "text": "{ \"namespace\": \"n\" }" }),
        vec![],
        None,
        vec![],
    )
    .unwrap();
    let e = apply_code(
        &s,
        &w,
        Actor::User,
        &id,
        &rev,
        &who("user:pat"),
        &[],
        &|_| Err("invalid".into()),
    )
    .unwrap_err();
    assert_eq!(e, "invalid");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{}\n",
        "nothing written"
    );
    apply_code(
        &s,
        &w,
        Actor::User,
        &id,
        &rev,
        &who("user:pat"),
        &[],
        &|t| {
            assert!(t.contains("namespace"));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(one(&w).state().lifecycle, "applied");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_agent_owns_across_windows_and_restarts_and_is_bounded() {
    let (dir, w) = ws("agent");
    let s = Sessions::new();
    let file = dir.join("src/a.rs");
    std::fs::write(&file, "a\nb\n").unwrap();
    let a = Anchor::code(&w.acf_identity(&file), "a\nb\n", 2, 3).unwrap();
    let window = |session: &str| Author {
        session: Some(session.into()),
        model: Some("claude-opus-5-5".into()),
        ..Author::new("reviewer", "declared")
    };
    let (id, r1) = propose(
        &s,
        &w,
        Actor::User,
        &window("one"),
        "code",
        a.clone(),
        json!({ "text": "B" }),
        vec![],
        None,
        vec![],
    )
    .unwrap();
    // Another window of the same agent revises it; another agent can't.
    let r2 = revise(
        &s,
        &w,
        Actor::User,
        &id,
        &window("two"),
        &r1,
        a.clone(),
        json!({ "text": "BB" }),
    )
    .unwrap();
    assert!(revise(
        &s,
        &w,
        Actor::User,
        &id,
        &Author::new("other", "declared"),
        &r2,
        a.clone(),
        json!({ "text": "x" })
    )
    .unwrap_err()
    .contains("proposal of its own"));
    // The windows are told apart on what they wrote.
    let p = one(&w);
    let sessions: Vec<_> = p
        .revisions
        .iter()
        .map(|r| r.session.clone().unwrap())
        .collect();
    assert_eq!(sessions, ["one", "two"]);
    assert_eq!(p.revisions[0].model.as_deref(), Some("claude-opus-5-5"));
    // Metadata isn't identity: the digest doesn't move with the window.
    assert_eq!(
        revision_digest("code", &a, &json!({ "text": "B" }), None),
        r1
    );
    // A loop is stopped and told why; a person isn't bounded.
    let mut last = Ok((String::new(), String::new()));
    for _ in 0..MAX_AGENT_PER_MINUTE {
        last = propose(
            &s,
            &w,
            Actor::User,
            &window("three"),
            "code",
            a.clone(),
            json!({ "text": "C" }),
            vec![],
            None,
            vec![],
        );
    }
    assert!(last.unwrap_err().contains("influence.agent-bound"));
    assert!(propose(
        &s,
        &w,
        Actor::User,
        &who("user:pat"),
        "code",
        a,
        json!({ "text": "D" }),
        vec![],
        None,
        vec![]
    )
    .is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

fn proposal_on(s: &Sessions, w: &Workspace, name: &str, who_is: &str) -> (String, String) {
    let text = "fn a() {}\n";
    let file = w
        .primary()
        .next()
        .unwrap()
        .path
        .join(format!("src/{name}.rs"));
    std::fs::write(&file, text).unwrap();
    let anchor = Anchor::code(&w.acf_identity(&file), text, 0, 2).unwrap();
    propose(
        s,
        w,
        Actor::User,
        &who(who_is),
        "code",
        anchor,
        json!({ "text": "//" }),
        vec![],
        None,
        vec![],
    )
    .unwrap()
}

/// `changes` honours a filter (ADR 0023's first step), and a cursor walks everything whatever
/// the filter, so one taken under a filter stays valid and nothing is delivered twice.
#[test]
fn a_filter_narrows_the_stream_and_its_cursor_stays_valid() {
    let (_d, w) = ws("filter");
    let s = Sessions::default();
    let (one, _) = proposal_on(&s, &w, "one", "user:pat");
    let (two, _) = proposal_on(&s, &w, "two", "user:kim");
    let all = proposals(&w).unwrap();
    let only: BTreeSet<String> = [one.clone()].into();
    let c = changes(&all, &[], &[], 100, Some(&only));
    assert_eq!(c.items.len(), 1);
    assert_eq!(c.items[0]["proposal"], json!(one));
    assert!(
        !c.truncated,
        "an item left out is not an item still to come"
    );
    // The cursor covers what the filter hid, so a later read under it gives nothing old.
    assert!(changes(&all, &[], &c.next, 100, Some(&only))
        .items
        .is_empty());
    let unfiltered = changes(&all, &[], &c.next, 100, None);
    assert!(!unfiltered.gap, "the cursor is valid under no filter");
    assert!(
        unfiltered.items.is_empty(),
        "what a filter left out is passed, not owed: {}",
        two
    );
    assert_eq!(changes(&all, &[], &[], 100, None).items.len(), 2);
}

#[test]
fn a_request_covers_what_is_pending_once_and_is_taken_and_answered() {
    let (_d, w) = ws("review");
    let s = Sessions::default();
    let person = Author::new("user:pat", "desktop");
    let agent = Author::new("claude", "declared");
    let any = |_: &Proposal| true;
    let err = request_review(&s, &w, Actor::User, &person, None, None, &any).unwrap_err();
    assert!(err.contains("influence.request-empty"), "{err}");
    let (id, rev) = proposal_on(&s, &w, "a", "user:pat");
    // An agent can't ask itself, and a declared person isn't a person at the desktop.
    let declared = Author::new("user:pat", "declared");
    for who_it_is in [&agent, &declared] {
        let err = request_review(&s, &w, Actor::User, who_it_is, None, None, &any).unwrap_err();
        assert!(err.contains("influence.request-person"), "{err}");
    }
    let r = request_review(&s, &w, Actor::User, &person, Some("look at a"), None, &any).unwrap();
    assert_eq!(r.covers, [format!("{id}@{rev}")]);
    // Nothing new: covered, so a second click has nothing to send.
    let err = request_review(&s, &w, Actor::User, &person, None, None, &any).unwrap_err();
    assert!(err.contains("influence.request-empty"), "{err}");

    // Durable, and in the stream after the revision it covers.
    let (all, reviews) = stream(&w).unwrap();
    let c = changes(&all, &reviews, &[], 100, None);
    assert_eq!(item_kind(&c.items[0]), "proposal.saved");
    assert_eq!(item_kind(c.items.last().unwrap()), REVIEW_REQUESTED);
    assert_eq!(ready_count(&all, &reviews), 0);

    let err = answer_review(&s, &w, Actor::Call("x".into()), &agent, &r.id, None).unwrap_err();
    assert!(err.contains("influence.request-untaken"), "{err}");
    take_review(&s, &w, Actor::Call("x".into()), &agent, &r.id).unwrap();
    let other = Author::new("other", "declared");
    let err = take_review(&s, &w, Actor::Call("y".into()), &other, &r.id).unwrap_err();
    assert!(err.contains("influence.request-taken"), "{err}");
    let err = answer_review(&s, &w, Actor::Call("y".into()), &other, &r.id, None).unwrap_err();
    assert!(err.contains("influence.request-untaken"), "{err}");
    answer_review(&s, &w, Actor::Call("x".into()), &agent, &r.id, Some("fine")).unwrap();
    let (_, reviews) = stream(&w).unwrap();
    let st = review_states(&reviews);
    assert_eq!(st.len(), 1);
    assert_eq!(st[0].state, "answered");
    assert_eq!(st[0].taken_by.as_deref(), Some("claude"));
    assert_eq!(st[0].answer.as_deref(), Some("fine"));
}

#[test]
fn a_new_revision_is_pending_again() {
    let (d, w) = ws("review-rev");
    let s = Sessions::default();
    let person = Author::new("user:pat", "desktop");
    let any = |_: &Proposal| true;
    let (file, id, r1) = code_proposal(&s, &w, &d, "a.rs", "fn a() {}\n", "a", "b");
    request_review(&s, &w, Actor::User, &person, None, None, &any).unwrap();
    let (all, reviews) = stream(&w).unwrap();
    assert_eq!(ready_count(&all, &reviews), 0);
    let text = std::fs::read_to_string(&file).unwrap();
    let at = text.find('a').unwrap();
    let a = Anchor::code(&w.acf_identity(&file), &text, at, at + 1).unwrap();
    let r2 = revise(
        &s,
        &w,
        Actor::User,
        &id,
        &person,
        &r1,
        a,
        json!({ "text": "c" }),
    )
    .unwrap();
    let (all, reviews) = stream(&w).unwrap();
    assert_eq!(
        ready_count(&all, &reviews),
        1,
        "a new revision hasn't been sent"
    );
    let r = request_review(&s, &w, Actor::User, &person, None, None, &any).unwrap();
    assert_eq!(r.covers, [format!("{id}@{r2}")]);
}

#[test]
fn a_note_needs_nothing_pending_and_no_file_filter_keeps_it() {
    let (_d, w) = ws("review-note");
    let s = Sessions::default();
    let person = Author::new("user:pat", "desktop");
    let any = |_: &Proposal| true;
    let r = request_review(&s, &w, Actor::User, &person, Some("a question"), None, &any).unwrap();
    assert!(r.covers.is_empty());
    let (all, reviews) = stream(&w).unwrap();
    assert!(changes(&all, &reviews, &[], 10, None).items.len() == 1);
    // A filter is about files, and a note alone is about none.
    assert!(changes(&all, &reviews, &[], 10, Some(&BTreeSet::new()))
        .items
        .is_empty());
}

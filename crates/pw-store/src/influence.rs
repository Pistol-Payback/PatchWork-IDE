//! Influence proposals (ADR 0022): a person's edit held in the Work Space's edits ACF as a
//! proposal the AI reads and decides on before it is applied to the real documents.
//!
//! - **Identity.** A proposal (`core.influence`) is written once. Its **revisions**
//!   (`core.influence-revision`) and **events** (`core.influence-event`) are blocks of their own
//!   that name it, so two branches adding to one proposal add lines and merge by union. A
//!   revision's id comes from its digest (kind, anchor, change, parent), which is recomputed on
//!   every read; two concurrent revisions are two heads, reported as a conflict.
//! - **State** is derived per proposal: lifecycle (applied, rejected, superseded, pending) from its
//!   events, and discussion (unanswered, answered, accepted, declined) from the events about its
//!   **current revision only**, so a decision on revision 1 never covers revision 2. Concurrent
//!   incompatible events are conflicts, never resolved by time.
//! - **Writes** to the edits ACF read and check its state inside its session's edit (the edits
//!   lock), so a decision names the revision current at that moment.
//! - **Anchors** keep the write guard (the file's digest, the exact span and its context) apart from
//!   the whitespace-normalised digest that only tells a reformat from a change. Apply requires the
//!   exact base: a moved span is rebased as a new revision, never relocated by Apply.
//! - **Apply** is one protocol for code and ACF targets: an OS-locked reservation per exact
//!   revision (at most once; a retry returns the recorded outcome), a prepared record with a typed
//!   expectation, one canonical replacement, an idempotent apply event about that exact revision,
//!   a completed record. [`recover`] honours live reservations and classifies an interrupted
//!   operation by what its target holds; an unreadable target stays unresolved.
//! - **Admission:** a canonical write touching what a pending proposal anchors must carry a
//!   [`Consideration`] naming the proposal's current revision and a decision that is recorded as
//!   an event. Lock order: the target's save lock, then the edits ACF's.
//! - **Outside writes** are detected, not prevented: a target that is not a revision's base and
//!   that neither log records was written outside PatchWork ([`outside_write`]).
//! - A configured edits ACF that is missing makes influence state **unavailable**: writes and
//!   saves are refused and reported, never quietly turned into direct writes.
//!
//! Core types named here are `core.*` (the built-in block type pack's), as the Work Space view's are.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use pw_core::acf::{Block, ConceptFile};
use pw_core::registry::Registry;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::changes::Actor;
use crate::mount::{Edit, Mount, SaveLock, Sessions};
use crate::workspace::Workspace;

pub const PROPOSAL: &str = "core.influence";
pub const REVISION: &str = "core.influence-revision";
pub const EVENT: &str = "core.influence-event";
pub const REVIEW: &str = "core.influence-review";

/// Bytes of one revision's change.
pub const MAX_CHANGE_BYTES: usize = 256 << 10;
/// Bytes of an event's text.
pub const MAX_TEXT_BYTES: usize = 4096;
/// Bytes of the whole edits ACF: well below the codec's bound until there is an index.
pub const MAX_EDITS_BYTES: u64 = 32 << 20;
/// Blocks of the edits ACF read at most.
pub const MAX_BLOCKS: usize = 200_000;
/// Lines of context kept on each side of an anchor.
pub const CONTEXT_LINES: usize = 3;
/// Occurrences an anchor search looks for before calling a span ambiguous.
pub const MAX_CANDIDATES: usize = 64;
/// Bytes of the save log before it rotates.
pub const MAX_SAVE_LOG_BYTES: u64 = 4 << 20;
/// Pending proposals one agent may hold.
pub const MAX_AGENT_PENDING: usize = 200;
/// Proposals one agent may make in a minute.
pub const MAX_AGENT_PER_MINUTE: usize = 30;
/// Changes one cursor read returns at most.
pub const MAX_CHANGES: usize = 10_000;

pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `ms` (milliseconds since the Unix epoch) as RFC 3339 in UTC with milliseconds and `Z`.
pub fn utc(ms: u64) -> String {
    let secs = ms / 1000;
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        ms % 1000
    )
}

fn now() -> String {
    utc(crate::changes::now_ms())
}

/// A process-unique suffix for ids made in one millisecond.
fn unique() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}/{}/{}",
        crate::changes::now_ms(),
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

/// Whitespace collapsed to single spaces, everything else (comments included) kept.
fn loose(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Who did something: the stable identity that owns it (a person, or an agent across restarts and
/// windows), how that was established, and metadata that never decides ownership.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Author {
    pub name: String,
    /// `desktop`, `delegated`, `declared` or `process`.
    pub established: String,
    /// The window it came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The person whose delegation it acted under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granted_by: Option<String>,
}

impl Author {
    pub fn new(name: &str, established: &str) -> Author {
        Author {
            name: name.to_owned(),
            established: established.to_owned(),
            session: None,
            model: None,
            granted_by: None,
        }
    }

    fn is_person(&self) -> bool {
        self.name.starts_with("user:")
    }

    /// Its metadata, onto a block's fields.
    fn stamp(&self, f: &mut Value) {
        for (k, v) in [
            ("session", &self.session),
            ("model", &self.model),
            ("grantedBy", &self.granted_by),
        ] {
            if let Some(v) = v {
                f[k] = json!(v);
            }
        }
    }
}

/// Where a proposal applies (ADR 0022 D8).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Anchor {
    /// The file's Work Space identity, `<root id>:<path>` ([`Workspace::acf_identity`]).
    pub file: String,
    /// Write guard: SHA-256 of the whole file as the proposal was made.
    pub base: String,
    /// The span in those bytes (empty for an insertion).
    pub start: usize,
    pub end: usize,
    /// The exact span text, and the lines around it (for insertions and relocation).
    pub before: String,
    pub context_before: String,
    pub context_after: String,
    /// Whitespace-normalised digest of the span, comments kept: tells a reformat from a change.
    pub loose: String,
    /// Locator: the enclosing item and its fingerprint (the pack's), when known. Suggests only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// For ACF proposals: the block keys it touches.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
}

fn line_start(text: &str, at: usize, lines: usize) -> usize {
    let mut i = at.min(text.len());
    for _ in 0..=lines {
        match text[..i].rfind('\n') {
            Some(p) if i > 0 => i = p,
            _ => return 0,
        }
    }
    i + 1
}

fn line_end(text: &str, at: usize, lines: usize) -> usize {
    let mut i = at.min(text.len());
    for _ in 0..lines {
        match text[i..].find('\n') {
            Some(p) => i += p + 1,
            None => return text.len(),
        }
    }
    i
}

impl Anchor {
    /// An anchor on bytes `start..end` of `text` (a file's current content).
    pub fn code(file: &str, text: &str, start: usize, end: usize) -> Result<Anchor, String> {
        if start > end
            || end > text.len()
            || !text.is_char_boundary(start)
            || !text.is_char_boundary(end)
        {
            return Err(format!("span {start}..{end} is not inside {file}"));
        }
        let cb = line_start(text, start, CONTEXT_LINES);
        let ca = line_end(text, end, CONTEXT_LINES);
        Ok(Anchor {
            file: file.to_owned(),
            base: digest(text.as_bytes()),
            start,
            end,
            before: text[start..end].to_owned(),
            context_before: text[cb..start].to_owned(),
            context_after: text[end..ca].to_owned(),
            loose: digest(loose(&text[start..end]).as_bytes()),
            item: None,
            fingerprint: None,
            keys: Vec::new(),
        })
    }

    /// An anchor on blocks `keys` of an ACF whose bytes were `bytes`.
    pub fn acf(file: &str, bytes: &[u8], keys: Vec<String>) -> Anchor {
        Anchor {
            file: file.to_owned(),
            base: digest(bytes),
            start: 0,
            end: 0,
            before: String::new(),
            context_before: String::new(),
            context_after: String::new(),
            loose: String::new(),
            item: None,
            fingerprint: None,
            keys,
        }
    }
}

/// How an anchor stands against a file's current bytes (computed, never stored).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Assessment {
    /// The file is the one the proposal was made on.
    Exact { start: usize, end: usize },
    /// The file changed, but the exact span is found once, here: rebase before applying.
    Changed { start: usize, end: usize },
    /// The span is there only up to whitespace.
    Reformatted,
    /// The span is found more than once: no position is chosen.
    Ambiguous { candidates: usize },
    /// The span is gone.
    Unavailable,
}

impl Assessment {
    pub fn located(&self) -> Option<(usize, usize)> {
        match self {
            Assessment::Exact { start, end } | Assessment::Changed { start, end } => {
                Some((*start, *end))
            }
            _ => None,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Assessment::Exact { .. } => "exact",
            Assessment::Changed { .. } => "changed",
            Assessment::Reformatted => "reformatted",
            Assessment::Ambiguous { .. } => "ambiguous",
            Assessment::Unavailable => "unavailable",
        }
    }
}

/// Where `a`'s span is in `current`.
pub fn assess(a: &Anchor, current: &str) -> Assessment {
    if digest(current.as_bytes()) == a.base {
        return Assessment::Exact {
            start: a.start,
            end: a.end,
        };
    }
    let needle = format!("{}{}{}", a.context_before, a.before, a.context_after);
    let found: Vec<usize> = if !needle.is_empty() {
        current
            .match_indices(needle.as_str())
            .take(MAX_CANDIDATES)
            .map(|(i, _)| i + a.context_before.len())
            .collect()
    } else {
        Vec::new()
    };
    let found = if found.is_empty() && !a.before.is_empty() {
        current
            .match_indices(a.before.as_str())
            .take(MAX_CANDIDATES)
            .map(|(i, _)| i)
            .collect()
    } else {
        found
    };
    match found.len() {
        1 => Assessment::Changed {
            start: found[0],
            end: found[0] + a.before.len(),
        },
        0 => {
            if !a.before.trim().is_empty() && loose(current).contains(&loose(&a.before)) {
                Assessment::Reformatted
            } else {
                Assessment::Unavailable
            }
        }
        n => Assessment::Ambiguous { candidates: n },
    }
}

/// One immutable revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    pub id: String,
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub kind: String,
    pub anchor: Anchor,
    pub change: Value,
    pub author: String,
    pub created: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// One immutable event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: String,
    pub kind: String,
    pub author: String,
    /// How the author was established: `process`, `desktop`, `delegated` or `declared`.
    pub established: String,
    pub at: String,
    pub revision: String,
    pub parents: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granted_by: Option<String>,
}

/// A person asking for review (ADR 0023 decision 9), and an agent taking and answering it.
pub const REVIEW_REQUESTED: &str = "review.requested";
pub const REVIEW_TAKEN: &str = "review.taken";
pub const REVIEW_ANSWERED: &str = "review.answered";

/// One immutable step of a review: not about one proposal, so a block of its own in the same
/// causal stream as revisions and events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub id: String,
    /// [`REVIEW_REQUESTED`], [`REVIEW_TAKEN`] or [`REVIEW_ANSWERED`].
    pub kind: String,
    pub author: String,
    pub established: String,
    pub at: String,
    /// The request a taken or answered step belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// What the review is of: `proposal@revision`, exactly.
    pub covers: Vec<String>,
    pub parents: Vec<String>,
    /// The request's note, or the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The file or System it was sent from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// A request and where it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewState {
    pub request: Review,
    /// `sent`, `taken` or `answered`.
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taken_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taken_in: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

/// Every request of `reviews` with its state, oldest first (by its id's place in the file).
pub fn review_states(reviews: &[Review]) -> Vec<ReviewState> {
    reviews
        .iter()
        .filter(|r| r.kind == REVIEW_REQUESTED)
        .map(|r| {
            let step = |kind: &str| {
                reviews
                    .iter()
                    .find(|x| x.kind == kind && x.request.as_deref() == Some(r.id.as_str()))
            };
            let (taken, answered) = (step(REVIEW_TAKEN), step(REVIEW_ANSWERED));
            ReviewState {
                request: r.clone(),
                state: match (taken, answered) {
                    (_, Some(_)) => "answered",
                    (Some(_), None) => "taken",
                    (None, None) => "sent",
                },
                taken_by: taken.map(|t| t.author.clone()),
                taken_in: taken.and_then(|t| t.session.clone()),
                answer: answered.and_then(|a| a.text.clone()),
            }
        })
        .collect()
}

/// One proposal as read from the edits ACF.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub id: String,
    pub author: String,
    pub created: String,
    /// In causal order (parents first).
    pub revisions: Vec<Revision>,
    pub events: Vec<Event>,
    pub about: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub realizes: Option<String>,
    pub depends: Vec<String>,
    /// Problems found reading it (a digest that does not match its content, a missing parent).
    pub problems: Vec<String>,
}

/// A proposal's derived state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    /// `pending`, `applied`, `rejected` or `superseded`.
    pub lifecycle: &'static str,
    /// About the current revision only: `unanswered`, `answered`, `accepted` or `declined`.
    pub discussion: &'static str,
    /// Concurrent incompatible events, concurrent revisions, invalid content.
    pub conflicts: Vec<String>,
}

/// Event kinds, and which pairs of them cannot both stand when concurrent.
pub const EVENT_KINDS: &[&str] = &[
    "comment",
    "accept",
    "decline",
    "apply",
    "reject",
    "supersede",
];

fn incompatible(a: &str, b: &str) -> bool {
    let pair = |x: &str, y: &str| (a == x && b == y) || (a == y && b == x);
    pair("apply", "reject")
        || pair("apply", "decline")
        || pair("apply", "supersede")
        || pair("accept", "decline")
        || pair("accept", "reject")
}

impl Proposal {
    /// The revisions no other revision follows.
    pub fn revision_heads(&self) -> Vec<&Revision> {
        let followed: BTreeSet<&str> = self
            .revisions
            .iter()
            .filter_map(|r| r.parent.as_deref())
            .collect();
        self.revisions
            .iter()
            .filter(|r| !followed.contains(r.digest.as_str()))
            .collect()
    }

    /// The current revision: the one head (with several heads, the latest in causal order,
    /// reported as a conflict by [`Proposal::state`]).
    pub fn current(&self) -> &Revision {
        self.revision_heads()
            .last()
            .copied()
            .or(self.revisions.last())
            .expect("a proposal has a revision")
    }

    pub fn revision(&self, digest: &str) -> Option<&Revision> {
        self.revisions.iter().find(|r| r.digest == digest)
    }

    fn ancestors(&self, id: &str) -> BTreeSet<String> {
        let by: BTreeMap<&str, &Event> = self.events.iter().map(|e| (e.id.as_str(), e)).collect();
        let mut out = BTreeSet::new();
        let mut stack: Vec<&str> = by
            .get(id)
            .map(|e| e.parents.iter().map(String::as_str).collect())
            .unwrap_or_default();
        while let Some(p) = stack.pop() {
            if out.len() > MAX_BLOCKS {
                break;
            }
            if out.insert(p.to_owned()) {
                if let Some(e) = by.get(p) {
                    stack.extend(e.parents.iter().map(String::as_str));
                }
            }
        }
        out
    }

    /// The events no other event follows (the parents of the next one).
    pub fn heads(&self) -> Vec<String> {
        let followed: BTreeSet<&str> = self
            .events
            .iter()
            .flat_map(|e| e.parents.iter().map(String::as_str))
            .collect();
        self.events
            .iter()
            .filter(|e| !followed.contains(e.id.as_str()))
            .map(|e| e.id.clone())
            .collect()
    }

    /// Whether an event of `kind` about revision `rev` is recorded.
    pub fn decided(&self, kind: &str, rev: &str) -> bool {
        self.events
            .iter()
            .any(|e| e.kind == kind && e.revision == rev)
    }

    pub fn state(&self) -> State {
        let mut conflicts = self.problems.clone();
        let heads = self.revision_heads();
        if heads.len() > 1 {
            conflicts.push(format!(
                "{} concurrent revisions ({}): revise again to choose",
                heads.len(),
                heads
                    .iter()
                    .map(|r| r.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        for (i, a) in self.events.iter().enumerate() {
            for b in &self.events[i + 1..] {
                if a.revision == b.revision
                    && incompatible(&a.kind, &b.kind)
                    && !self.ancestors(&a.id).contains(&b.id)
                    && !self.ancestors(&b.id).contains(&a.id)
                {
                    conflicts.push(format!(
                        "`{}` by {} and `{}` by {} were made concurrently ({} and {})",
                        a.kind, a.author, b.kind, b.author, a.id, b.id
                    ));
                }
            }
        }
        let has = |k: &str| self.events.iter().any(|e| e.kind == k);
        let lifecycle = if has("apply") {
            "applied"
        } else if has("reject") {
            "rejected"
        } else if has("supersede") {
            "superseded"
        } else {
            "pending"
        };
        let cur = self.current().digest.clone();
        let about: Vec<&Event> = self.events.iter().filter(|e| e.revision == cur).collect();
        // The latest decision about this revision, causally (concurrent ones are conflicts).
        let decision = about
            .iter()
            .filter(|e| e.kind == "accept" || e.kind == "decline")
            .find(|e| {
                !about.iter().any(|f| {
                    (f.kind == "accept" || f.kind == "decline")
                        && f.id != e.id
                        && self.ancestors(&f.id).contains(&e.id)
                })
            });
        let discussion = match decision.map(|e| e.kind.as_str()) {
            Some("decline") => "declined",
            Some(_) => "accepted",
            None if about
                .iter()
                .any(|e| e.kind == "comment" && e.author != self.author) =>
            {
                "answered"
            }
            None => "unanswered",
        };
        State {
            lifecycle,
            discussion,
            conflicts,
        }
    }
}

fn str_field(b: &Block, k: &str) -> String {
    b.fields
        .get(k)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn opt_field(b: &Block, k: &str) -> Option<String> {
    b.fields.get(k).and_then(Value::as_str).map(str::to_owned)
}

fn revision_digest(kind: &str, anchor: &Anchor, change: &Value, parent: Option<&str>) -> String {
    digest(
        json!({ "kind": kind, "anchor": anchor, "change": change, "parent": parent })
            .to_string()
            .as_bytes(),
    )
}

/// Every proposal in an edits ACF, validated: revision digests are recomputed, parents and the
/// proposal a revision or event names must exist; what does not hold is a problem on the proposal.
pub fn read(acf: &ConceptFile) -> Result<Vec<Proposal>, String> {
    if acf.blocks.len() > MAX_BLOCKS {
        return Err(format!(
            "the edits ACF has {} blocks, over its {MAX_BLOCKS}-block bound",
            acf.blocks.len()
        ));
    }
    let link = |b: &Block, l: &str| b.links.get(l).cloned().unwrap_or_default();
    let mut out: BTreeMap<String, Proposal> = BTreeMap::new();
    for b in acf.blocks.iter().filter(|b| b.ty == PROPOSAL) {
        out.insert(
            b.id.clone(),
            Proposal {
                id: b.id.clone(),
                author: str_field(b, "author"),
                created: str_field(b, "created"),
                revisions: vec![],
                events: vec![],
                about: link(b, "about"),
                realizes: link(b, "realizes").into_iter().next(),
                depends: link(b, "depends"),
                problems: vec![],
            },
        );
    }
    for b in &acf.blocks {
        let Some(owner) = link(b, "proposal").into_iter().next() else {
            continue;
        };
        let Some(p) = out.get_mut(&owner) else {
            continue;
        };
        if b.ty == REVISION {
            let anchor: Anchor = match serde_json::from_value(
                b.fields.get("anchor").cloned().unwrap_or(Value::Null),
            ) {
                Ok(a) => a,
                Err(e) => {
                    p.problems.push(format!("{}: anchor: {e}", b.id));
                    continue;
                }
            };
            let kind = str_field(b, "kind");
            let change = b.fields.get("change").cloned().unwrap_or(Value::Null);
            let parent = b
                .fields
                .get("parent")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let d = str_field(b, "digest");
            if revision_digest(&kind, &anchor, &change, parent.as_deref()) != d {
                p.problems.push(format!(
                    "{}: its digest does not match its content (edited by hand, or a bad merge)",
                    b.id
                ));
            }
            p.revisions.push(Revision {
                id: b.id.clone(),
                digest: d,
                parent,
                kind,
                anchor,
                change,
                author: str_field(b, "author"),
                created: str_field(b, "created"),
                session: opt_field(b, "session"),
                model: opt_field(b, "model"),
            });
        } else if b.ty == EVENT {
            p.events.push(Event {
                id: b.id.clone(),
                kind: str_field(b, "kind"),
                author: str_field(b, "author"),
                established: b
                    .fields
                    .get("established")
                    .and_then(Value::as_str)
                    .unwrap_or("declared")
                    .to_owned(),
                at: str_field(b, "at"),
                revision: str_field(b, "revision"),
                parents: b
                    .fields
                    .get("parents")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                text: b
                    .fields
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                operation: opt_field(b, "operation"),
                session: opt_field(b, "session"),
                model: opt_field(b, "model"),
                granted_by: opt_field(b, "grantedBy"),
            });
        }
    }
    let mut list = Vec::new();
    for (_, mut p) in out {
        if p.revisions.is_empty() {
            return Err(format!("{}: a proposal with no revision", p.id));
        }
        // Causal order: a revision after its parent.
        let mut ordered: Vec<Revision> = Vec::new();
        let mut left = std::mem::take(&mut p.revisions);
        while !left.is_empty() {
            let known: BTreeSet<String> = ordered.iter().map(|r| r.digest.clone()).collect();
            let (ready, rest): (Vec<_>, Vec<_>) = left
                .into_iter()
                .partition(|r| r.parent.as_ref().is_none_or(|x| known.contains(x)));
            if ready.is_empty() {
                for r in &rest {
                    p.problems
                        .push(format!("{}: its parent revision is missing", r.id));
                }
                ordered.extend(rest);
                break;
            }
            ordered.extend(ready);
            left = rest;
        }
        p.revisions = ordered;
        let revs: BTreeSet<&str> = p.revisions.iter().map(|r| r.digest.as_str()).collect();
        for e in &p.events {
            if !revs.contains(e.revision.as_str()) {
                p.problems
                    .push(format!("{}: about an unknown revision", e.id));
            }
        }
        list.push(p);
    }
    Ok(list)
}

/// The review steps in an edits ACF, in file order.
pub fn read_reviews(acf: &ConceptFile) -> Vec<Review> {
    let list = |b: &Block, k: &str| -> Vec<String> {
        b.fields
            .get(k)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    acf.blocks
        .iter()
        .filter(|b| b.ty == REVIEW)
        .map(|b| Review {
            id: b.id.clone(),
            kind: str_field(b, "kind"),
            author: str_field(b, "author"),
            established: str_field(b, "established"),
            at: str_field(b, "at"),
            request: opt_field(b, "request"),
            covers: list(b, "covers"),
            parents: list(b, "parents"),
            text: opt_field(b, "text"),
            scope: opt_field(b, "scope"),
            session: opt_field(b, "session"),
            model: opt_field(b, "model"),
        })
        .collect()
}

/// The edits ACF of `ws`, or why there is none. `Ok(None)`: the Work Space names none (no
/// influence state). A named one that is missing is **unavailable**, an error: never empty.
pub fn edits_path(ws: &Workspace) -> Result<Option<PathBuf>, String> {
    match ws.edits.clone() {
        None => Ok(None),
        Some(p) if p.is_file() => Ok(Some(p)),
        Some(p) => Err(format!(
            "influence.unavailable: the edits ACF {} is missing (deleted, on another branch, or not merged): pending proposals cannot be checked, so nothing is written; restore it, or create an empty one with influence:init",
            p.display()
        )),
    }
}

/// What the edits ACF holds, parsed.
type Parsed = (Arc<Vec<Proposal>>, Arc<Vec<Review>>);
type Cached = Option<(String, Parsed)>;

/// Parsed proposals by the edits ACF's content digest (admission and the desktop read it on every
/// save).
fn cache() -> &'static Mutex<Cached> {
    static C: std::sync::OnceLock<Mutex<Cached>> = std::sync::OnceLock::new();
    C.get_or_init(Default::default)
}

/// The proposals in the edits ACF at `path` as on disk, bounded.
pub fn read_file(path: &Path) -> Result<Arc<Vec<Proposal>>, String> {
    Ok(read_parsed(path)?.0)
}

fn read_parsed(path: &Path) -> Result<Parsed, String> {
    let len = std::fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if len > MAX_EDITS_BYTES {
        return Err(format!(
            "{}: {len} bytes, over the edits ACF's {MAX_EDITS_BYTES}-byte bound",
            path.display()
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let d = digest(&bytes);
    if let Ok(c) = cache().lock() {
        if let Some((k, v)) = c.as_ref() {
            if *k == d {
                return Ok(v.clone());
            }
        }
    }
    let acf =
        pw_core::encoding::read_acf(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let v = (Arc::new(read(&acf)?), Arc::new(read_reviews(&acf)));
    if let Ok(mut c) = cache().lock() {
        *c = Some((d, v.clone()));
    }
    Ok(v)
}

/// Every proposal of `ws` as on disk (none when the Work Space names no edits ACF).
pub fn proposals(ws: &Workspace) -> Result<Arc<Vec<Proposal>>, String> {
    match edits_path(ws)? {
        Some(p) => read_file(&p),
        None => Ok(Arc::new(Vec::new())),
    }
}

/// Every proposal and review step of `ws` as on disk.
pub fn stream(ws: &Workspace) -> Result<Parsed, String> {
    match edits_path(ws)? {
        Some(p) => read_parsed(&p),
        None => Ok((Arc::new(Vec::new()), Arc::new(Vec::new()))),
    }
}

/// One write to the edits ACF: `f` reads the proposals as the session holds them (inside the
/// session's edit, so under the edits lock) and returns the blocks to add.
fn transact<R>(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    note: &str,
    f: impl FnOnce(&[Proposal]) -> Result<(Vec<Block>, Vec<String>, R), String>,
) -> Result<R, String> {
    transact_reviews(sessions, ws, actor, note, |all, _| f(all))
}

/// [`transact`], with the review steps as the session holds them.
fn transact_reviews<R>(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    note: &str,
    f: impl FnOnce(&[Proposal], &[Review]) -> Result<(Vec<Block>, Vec<String>, R), String>,
) -> Result<R, String> {
    let path = edits_path(ws)?.ok_or("the Work Space names no edits ACF (`edits`)")?;
    let reg = Registry::with_core();
    let packs = BTreeMap::new();
    let (r, log) = sessions.edit(&path, &reg, actor, Some(note), |m: &mut Mount| {
        let draft = m.acf.to_concept_file();
        let all = read(&draft)?;
        let reviews = read_reviews(&draft);
        let (blocks, roots, r) = f(&all, &reviews)?;
        let bytes: usize = blocks
            .iter()
            .map(|b| serde_json::to_string(b).map_or(0, |t| t.len()))
            .sum();
        let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if len + bytes as u64 > MAX_EDITS_BYTES {
            return Err(format!(
                "{}: the edits ACF would pass its {MAX_EDITS_BYTES}-byte bound: apply, reject or archive proposals first",
                path.display()
            ));
        }
        m.apply(
            m.revision,
            Edit::Upsert { blocks, roots },
            &reg,
            |acf: &pw_core::document::Document| acf.validate(&reg),
        )
        .map_err(|d| {
            d.iter()
                .map(|x| format!("{} {}: {}", x.rule, x.subject, x.message))
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        m.save(ws, &reg, &packs)?;
        Ok(r)
    })?;
    if let Some(e) = log {
        eprintln!("[influence] {e}");
    }
    Ok(r)
}

fn block(id: String, ty: &str, fields: Value, links: BTreeMap<String, Vec<String>>) -> Block {
    Block {
        id,
        ty: ty.to_owned(),
        template: None,
        name: None,
        fields: match fields {
            Value::Object(m) => m,
            _ => Default::default(),
        },
        links,
    }
}

const KINDS: &[&str] = &["code", "pseudo", "acf", "pack"];

fn revision_block(
    proposal: &str,
    kind: &str,
    anchor: &Anchor,
    change: &Value,
    parent: Option<&str>,
    who: &Author,
) -> (Block, String) {
    let d = revision_digest(kind, anchor, change, parent);
    let mut f = json!({ "digest": d, "kind": kind, "anchor": anchor, "change": change, "author": who.name, "created": now() });
    who.stamp(&mut f);
    if let Some(p) = parent {
        f["parent"] = json!(p);
    }
    let mut links = BTreeMap::new();
    links.insert("proposal".to_owned(), vec![proposal.to_owned()]);
    (
        block(format!("{proposal}.r{}", &d[..16]), REVISION, f, links),
        d,
    )
}

/// Refused when an agent is proposing past its bound (rule 6): a loop would otherwise run until
/// the edits ACF's byte bound stopped everyone. A person isn't bounded here.
fn agent_bound(all: &[Proposal], who: &Author) -> Result<(), String> {
    if who.is_person() {
        return Ok(());
    }
    let pending = all
        .iter()
        .filter(|p| p.author == who.name && p.state().lifecycle == "pending")
        .count();
    if pending >= MAX_AGENT_PENDING {
        return Err(format!(
            "influence.agent-bound: {} has {pending} pending proposals, its limit: wait for decisions, or supersede some",
            who.name
        ));
    }
    let since = utc(crate::changes::now_ms().saturating_sub(60_000));
    let recent = all
        .iter()
        .filter(|p| p.author == who.name && p.created >= since)
        .count();
    if recent >= MAX_AGENT_PER_MINUTE {
        return Err(format!(
            "influence.agent-bound: {} made {recent} proposals in the last minute, its limit",
            who.name
        ));
    }
    Ok(())
}

/// A new proposal by `author`: its first revision. Returns its id and the revision's digest.
#[allow(clippy::too_many_arguments)]
pub fn propose(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    who: &Author,
    kind: &str,
    anchor: Anchor,
    change: Value,
    about: Vec<String>,
    realizes: Option<String>,
    depends: Vec<String>,
) -> Result<(String, String), String> {
    if !KINDS.contains(&kind) {
        return Err(format!("`{kind}` is not a proposal kind ({KINDS:?})"));
    }
    if change.to_string().len() > MAX_CHANGE_BYTES {
        return Err(format!(
            "the change is over the {MAX_CHANGE_BYTES}-byte bound"
        ));
    }
    if who.name.trim().is_empty() {
        return Err("a proposal needs its author".into());
    }
    let id = format!(
        "inf.{}",
        &digest(format!("{}/{}/{}", who.name, unique(), anchor.base).as_bytes())[..16]
    );
    let (rb, rev) = revision_block(&id, kind, &anchor, &change, None, who);
    let mut links: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if !about.is_empty() {
        links.insert("about".into(), about);
    }
    if let Some(r) = realizes {
        links.insert("realizes".into(), vec![r]);
    }
    if !depends.is_empty() {
        links.insert("depends".into(), depends);
    }
    let p = block(
        id.clone(),
        PROPOSAL,
        json!({ "author": who.name, "created": now() }),
        links,
    );
    let pid = id.clone();
    transact(sessions, ws, actor, &format!("propose {id}"), move |all| {
        agent_bound(all, who)?;
        Ok((vec![p, rb], vec![pid.clone()], ()))
    })?;
    Ok((id, rev))
}

/// A new revision of `id` by its own author, following `parent` (the revision the edit was made
/// from: refused when it is no longer the current one). Another author's edit is another
/// proposal.
#[allow(clippy::too_many_arguments)]
pub fn revise(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    id: &str,
    who: &Author,
    parent: &str,
    anchor: Anchor,
    change: Value,
) -> Result<String, String> {
    if change.to_string().len() > MAX_CHANGE_BYTES {
        return Err(format!(
            "the change is over the {MAX_CHANGE_BYTES}-byte bound"
        ));
    }
    transact(sessions, ws, actor, &format!("revise {id}"), |all| {
        let p = all
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| format!("no proposal `{id}`"))?;
        if p.author != who.name {
            return Err(format!(
                "`{id}` is {}'s: {}'s edit of the same region is a proposal of its own",
                p.author, who.name
            ));
        }
        let st = p.state();
        if st.lifecycle != "pending" {
            return Err(format!(
                "`{id}` is {}: it takes no new revision",
                st.lifecycle
            ));
        }
        let cur = p.current();
        if cur.digest != parent {
            return Err(format!(
                "`{id}`'s current revision is {}, not {parent}: the edit was made from an older one",
                cur.digest
            ));
        }
        let (rb, d) = revision_block(id, &cur.kind, &anchor, &change, Some(parent), who);
        Ok((vec![rb], vec![], d))
    })
}

/// Append an event of `kind` by `author` about revision `revision` of `id`, after its current
/// heads. A decision (accept, decline, reject, supersede) must be about the current revision; an
/// apply event names its operation and is recorded once per operation.
#[allow(clippy::too_many_arguments)]
pub fn record(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    id: &str,
    kind: &str,
    who: &Author,
    revision: &str,
    text: Option<&str>,
    operation: Option<&str>,
) -> Result<String, String> {
    if !EVENT_KINDS.contains(&kind) {
        return Err(format!("`{kind}` is not an event kind ({EVENT_KINDS:?})"));
    }
    if text.is_some_and(|t| t.len() > MAX_TEXT_BYTES) {
        return Err(format!("the text is over the {MAX_TEXT_BYTES}-byte bound"));
    }
    transact(sessions, ws, actor, &format!("{kind} {id}"), |all| {
        let p = all
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| format!("no proposal `{id}`"))?;
        if p.revision(revision).is_none() {
            return Err(format!("`{id}` has no revision {revision}"));
        }
        if let Some(op) = operation {
            if let Some(e) = p.events.iter().find(|e| e.operation.as_deref() == Some(op)) {
                return Ok((vec![], vec![], e.id.clone()));
            }
        }
        let decision = matches!(kind, "accept" | "decline" | "reject" | "supersede");
        if decision && p.current().digest != revision {
            return Err(format!(
                "`{id}`'s current revision is {}, not {revision}: decide on the one you read",
                p.current().digest
            ));
        }
        let at = now();
        let parents = p.heads();
        let eid = format!(
            "{id}.e{}",
            &digest(format!("{kind}/{}/{revision}/{parents:?}/{}", who.name, unique()).as_bytes())
                [..16]
        );
        let mut f = json!({ "kind": kind, "author": who.name, "established": who.established, "at": at, "revision": revision, "parents": parents });
        who.stamp(&mut f);
        if let Some(t) = text {
            f["text"] = json!(t);
        }
        if let Some(o) = operation {
            f["operation"] = json!(o);
        }
        let mut links = BTreeMap::new();
        links.insert("proposal".to_owned(), vec![id.to_owned()]);
        Ok((vec![block(eid.clone(), EVENT, f, links)], vec![], eid))
    })
}

fn review_block(r: &Review, who: &Author) -> Block {
    let mut f = json!({ "kind": r.kind, "author": r.author, "established": r.established, "at": r.at,
        "covers": r.covers, "parents": r.parents });
    who.stamp(&mut f);
    for (k, v) in [
        ("request", &r.request),
        ("text", &r.text),
        ("scope", &r.scope),
    ] {
        if let Some(v) = v {
            f[k] = json!(v);
        }
    }
    block(r.id.clone(), REVIEW, f, BTreeMap::new())
}

fn review_step(kind: &str, who: &Author, parents: Vec<String>, covers: Vec<String>) -> Review {
    let at = now();
    let id = format!(
        "review.{}",
        &digest(format!("{kind}/{}/{parents:?}/{}", who.name, unique()).as_bytes())[..16]
    );
    Review {
        id,
        kind: kind.to_owned(),
        author: who.name.clone(),
        established: who.established.clone(),
        at,
        request: None,
        covers,
        parents,
        text: None,
        scope: None,
        session: who.session.clone(),
        model: who.model.clone(),
    }
}

/// A person sends their finished edits for review (ADR 0023 decision 9): a durable request naming
/// every pending proposal of a person's that no earlier request covers at its current revision,
/// narrowed by `wanted`. Only a person at the desktop can: an agent can't ask itself.
pub fn request_review(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    who: &Author,
    note: Option<&str>,
    scope: Option<&str>,
    wanted: &dyn Fn(&Proposal) -> bool,
) -> Result<Review, String> {
    if !who.is_person() || who.established != "desktop" {
        return Err(format!(
            "influence.request-person: `{}` ({}) can't send a review request: a person at the desktop does",
            who.name, who.established
        ));
    }
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    if note.is_some_and(|t| t.len() > MAX_TEXT_BYTES) {
        return Err(format!("the note is over the {MAX_TEXT_BYTES}-byte bound"));
    }
    transact_reviews(sessions, ws, actor, "review requested", |all, reviews| {
        let sent: BTreeSet<&str> = reviews
            .iter()
            .filter(|r| r.kind == REVIEW_REQUESTED)
            .flat_map(|r| r.covers.iter().map(String::as_str))
            .collect();
        let mut covers = Vec::new();
        let mut parents = BTreeSet::new();
        for p in unsent(all, &sent).into_iter().filter(|p| wanted(p)) {
            covers.push(format!("{}@{}", p.id, p.current().digest));
            parents.extend(p.heads());
        }
        if covers.is_empty() && note.is_none() {
            return Err(
                "influence.request-empty: nothing is pending that a request hasn't covered, and there's no note".to_owned(),
            );
        }
        let mut r = review_step(REVIEW_REQUESTED, who, parents.into_iter().collect(), covers);
        r.text = note.map(str::to_owned);
        r.scope = scope.map(str::to_owned);
        Ok((vec![review_block(&r, who)], vec![], r))
    })
}

/// Pending proposals of a person's that `sent` doesn't cover at their current revision.
fn unsent<'a>(all: &'a [Proposal], sent: &BTreeSet<&str>) -> Vec<&'a Proposal> {
    all.iter()
        .filter(|p| p.state().lifecycle == "pending" && p.author.starts_with("user:"))
        .filter(|p| !sent.contains(format!("{}@{}", p.id, p.current().digest).as_str()))
        .collect()
}

/// How many proposals the next request would cover.
pub fn ready_count(all: &[Proposal], reviews: &[Review]) -> usize {
    let sent: BTreeSet<&str> = reviews
        .iter()
        .filter(|r| r.kind == REVIEW_REQUESTED)
        .flat_map(|r| r.covers.iter().map(String::as_str))
        .collect();
    unsent(all, &sent).len()
}

/// An agent takes a request. The first one holds it: a second window sees that and stays quiet.
pub fn take_review(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    who: &Author,
    request: &str,
) -> Result<Review, String> {
    transact_reviews(sessions, ws, actor, "review taken", |_, reviews| {
        let states = review_states(reviews);
        let s = states
            .iter()
            .find(|s| s.request.id == request)
            .ok_or_else(|| format!("no review request `{request}`"))?;
        if s.state != "sent" {
            return Err(format!(
                "influence.request-taken: `{request}` is already {} by {}",
                s.state,
                s.taken_by.as_deref().unwrap_or("someone")
            ));
        }
        let mut r = review_step(
            REVIEW_TAKEN,
            who,
            vec![request.to_owned()],
            s.request.covers.clone(),
        );
        r.request = Some(request.to_owned());
        Ok((vec![review_block(&r, who)], vec![], r))
    })
}

/// The agent that took a request ends it, its comments on the proposals being the real answer.
pub fn answer_review(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    who: &Author,
    request: &str,
    text: Option<&str>,
) -> Result<Review, String> {
    if text.is_some_and(|t| t.len() > MAX_TEXT_BYTES) {
        return Err(format!("the text is over the {MAX_TEXT_BYTES}-byte bound"));
    }
    transact_reviews(sessions, ws, actor, "review answered", |_, reviews| {
        let states = review_states(reviews);
        let s = states
            .iter()
            .find(|s| s.request.id == request)
            .ok_or_else(|| format!("no review request `{request}`"))?;
        if s.state != "taken" || s.taken_by.as_deref() != Some(who.name.as_str()) {
            return Err(format!(
                "influence.request-untaken: `{request}` is {}, and only who took it can answer it",
                s.state
            ));
        }
        let taken = reviews
            .iter()
            .find(|x| x.kind == REVIEW_TAKEN && x.request.as_deref() == Some(request))
            .map(|t| t.id.clone());
        let mut r = review_step(
            REVIEW_ANSWERED,
            who,
            taken.into_iter().collect(),
            s.request.covers.clone(),
        );
        r.request = Some(request.to_owned());
        r.text = text.map(str::to_owned);
        Ok((vec![review_block(&r, who)], vec![], r))
    })
}

/// A node of the change stream: a revision (after its parent) or an event (after its parents).
fn nodes(p: &Proposal) -> Vec<(String, Vec<String>, Value)> {
    let by_digest: BTreeMap<&str, &str> = p
        .revisions
        .iter()
        .map(|r| (r.digest.as_str(), r.id.as_str()))
        .collect();
    let mut out: Vec<(String, Vec<String>, Value)> = p
        .revisions
        .iter()
        .map(|r| {
            (
                r.id.clone(),
                r.parent
                    .as_deref()
                    .and_then(|d| by_digest.get(d))
                    .map(|x| vec![(*x).to_owned()])
                    .unwrap_or_default(),
                json!({ "proposal": p.id, "revision": r }),
            )
        })
        .collect();
    out.extend(p.events.iter().map(|e| {
        // An event follows its parents and the revision it is about.
        let mut parents = e.parents.clone();
        if let Some(r) = by_digest.get(e.revision.as_str()) {
            parents.push((*r).to_owned());
        }
        (
            e.id.clone(),
            parents,
            json!({ "proposal": p.id, "event": e }),
        )
    }));
    out
}

/// What a cursor read returns.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Changes {
    /// New revisions and events, each after everything it follows.
    pub items: Vec<Value>,
    /// The cursor for the next read: the frontier of what this and earlier reads delivered.
    pub next: Vec<String>,
    /// More remain beyond `limit`: read again with `next`.
    pub truncated: bool,
    /// A cursor element is unknown (rewritten history or another branch): everything is returned.
    pub gap: bool,
}

/// What a stream item is, as a filter names it: `proposal.saved`, `proposal.revised`,
/// `proposal.applied`, `proposal.<event kind>`, or a review step's kind.
pub fn item_kind(item: &Value) -> String {
    if let Some(r) = item.get("review") {
        return r["kind"].as_str().unwrap_or("review").to_owned();
    }
    if let Some(r) = item.get("revision") {
        let first = r.get("parent").is_none_or(Value::is_null);
        return if first {
            "proposal.saved"
        } else {
            "proposal.revised"
        }
        .to_owned();
    }
    match item["event"]["kind"].as_str() {
        Some("apply") => "proposal.applied".to_owned(),
        Some(k) => format!("proposal.{k}"),
        None => "unknown".to_owned(),
    }
}

/// The proposals a stream item is about.
fn item_proposals(item: &Value) -> Vec<&str> {
    match item.get("proposal").and_then(Value::as_str) {
        Some(p) => vec![p],
        None => item["review"]["covers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c.as_str()?.split('@').next())
            .collect(),
    }
}

/// The revisions, events and review steps not yet delivered to `cursor`, at most `limit`, parents
/// first. `keep` narrows what's delivered to those proposals; the cursor still walks everything,
/// so `next` is valid under any filter, and an item left out is never delivered later. A review
/// step covering nothing is dropped by a filter: it's about no file.
pub fn changes(
    all: &[Proposal],
    reviews: &[Review],
    cursor: &[String],
    limit: usize,
    keep: Option<&BTreeSet<String>>,
) -> Changes {
    let mut graph: Vec<(String, Vec<String>, Value)> = all.iter().flat_map(nodes).collect();
    graph.extend(
        reviews
            .iter()
            .map(|r| (r.id.clone(), r.parents.clone(), json!({ "review": r }))),
    );
    let wanted = |v: &Value| keep.is_none_or(|k| item_proposals(v).iter().any(|p| k.contains(*p)));
    let parents: BTreeMap<&str, &Vec<String>> =
        graph.iter().map(|(i, p, _)| (i.as_str(), p)).collect();
    let gap = cursor.iter().any(|c| !parents.contains_key(c.as_str()));
    let mut seen: BTreeSet<String> = BTreeSet::new();
    if !gap {
        let mut stack: Vec<&str> = cursor.iter().map(String::as_str).collect();
        while let Some(n) = stack.pop() {
            if seen.insert(n.to_owned()) {
                if let Some(ps) = parents.get(n) {
                    stack.extend(ps.iter().map(String::as_str));
                }
            }
        }
    }
    // Parents first: repeatedly take what has every parent delivered.
    let mut delivered: Vec<&(String, Vec<String>, Value)> = Vec::new();
    let mut done = seen.clone();
    let mut left: Vec<&(String, Vec<String>, Value)> =
        graph.iter().filter(|(i, _, _)| !seen.contains(i)).collect();
    let cap = limit.min(MAX_CHANGES);
    while !left.is_empty() && delivered.len() < cap {
        let mut progressed = false;
        let mut rest = Vec::new();
        for n in left {
            if delivered.len() < cap
                && n.1
                    .iter()
                    .all(|p| done.contains(p) || !parents.contains_key(p.as_str()))
            {
                done.insert(n.0.clone());
                if wanted(&n.2) {
                    delivered.push(n);
                }
                progressed = true;
            } else {
                rest.push(n);
            }
        }
        left = rest;
        if !progressed {
            break;
        }
    }
    // Undelivered nodes (beyond the limit, or in a cycle of a malformed file) are reported.
    let truncated = !left.is_empty();
    let all_known: BTreeSet<&str> = done.iter().map(String::as_str).collect();
    let followed: BTreeSet<&str> = all_known
        .iter()
        .filter_map(|n| parents.get(n))
        .flat_map(|ps| ps.iter().map(String::as_str))
        .collect();
    let next = all_known
        .iter()
        .filter(|n| !followed.contains(*n))
        .map(|n| (*n).to_owned())
        .collect();
    Changes {
        items: delivered.into_iter().map(|(_, _, v)| v.clone()).collect(),
        next,
        truncated,
        gap,
    }
}

/// A writer's statement that it decided on a proposal's revision: `decision` must be recorded as
/// an event about that revision (accept or decline).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Consideration {
    pub proposal: String,
    pub revision: String,
    pub decision: String,
}

impl Consideration {
    /// `id@revision:decision`, the CLI's form; the decision is accept or decline.
    pub fn parse(t: &str) -> Result<Consideration, String> {
        let bad = || format!("`{t}` is not `proposal@revision:accept|decline`");
        let (p, rest) = t.split_once('@').ok_or_else(bad)?;
        let (r, d) = rest.split_once(':').ok_or_else(bad)?;
        if !matches!(d, "accept" | "decline") {
            return Err(bad());
        }
        Ok(Consideration {
            proposal: p.to_owned(),
            revision: r.to_owned(),
            decision: d.to_owned(),
        })
    }
}

/// The byte range of `old` that a write replacing it with `new` changes.
pub fn changed_region(old: &[u8], new: &[u8]) -> (usize, usize) {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let max = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(max)
        .take_while(|(a, b)| a == b)
        .count();
    (prefix, old.len() - suffix)
}

fn considered(p: &Proposal, rev: &str, c: &[Consideration]) -> bool {
    c.iter()
        .any(|c| c.proposal == p.id && c.revision == rev && p.decided(&c.decision, rev))
}

/// Admission of a write to `file` changing `old` into `new`: every pending code proposal whose
/// span the write touches (or that cannot be located with certainty) must be considered at its
/// current revision, with its decision recorded. Returns notes about pending proposals on the
/// file that no longer locate (orphans), for the write's result. `except` is the proposal being
/// applied.
pub fn admit(
    all: &[Proposal],
    file: &str,
    old: &str,
    new: &str,
    considered_: &[Consideration],
    except: Option<&str>,
) -> Result<Vec<String>, String> {
    let (a, b) = changed_region(old.as_bytes(), new.as_bytes());
    let mut missing = Vec::new();
    let mut notes = Vec::new();
    for p in all
        .iter()
        .filter(|p| Some(p.id.as_str()) != except && p.state().lifecycle == "pending")
    {
        let r = p.current();
        if r.anchor.file != file || r.kind == "acf" {
            continue;
        }
        let touches = match assess(&r.anchor, old) {
            Assessment::Exact { start, end } | Assessment::Changed { start, end } => {
                a <= end.max(start + 1) && start <= b
            }
            Assessment::Ambiguous { .. } | Assessment::Reformatted => true,
            Assessment::Unavailable => {
                notes.push(format!(
                    "pending proposal {} by {} no longer locates in {file}: reattach or reject it",
                    p.id, p.author
                ));
                false
            }
        };
        if touches && !considered(p, &r.digest, considered_) {
            missing.push(format!("{}@{} by {}", p.id, r.digest, p.author));
        }
    }
    admitted(file, missing).map(|()| notes)
}

/// Admission of an ACF write changing blocks `keys` of `file`.
pub fn admit_acf(
    all: &[Proposal],
    file: &str,
    keys: &BTreeSet<String>,
    considered_: &[Consideration],
    except: Option<&str>,
) -> Result<(), String> {
    let mut missing = Vec::new();
    for p in all
        .iter()
        .filter(|p| Some(p.id.as_str()) != except && p.state().lifecycle == "pending")
    {
        let r = p.current();
        if r.anchor.file != file || r.kind != "acf" {
            continue;
        }
        let touches = r.anchor.keys.is_empty() || r.anchor.keys.iter().any(|k| keys.contains(k));
        if touches && !considered(p, &r.digest, considered_) {
            missing.push(format!("{}@{} by {}", p.id, r.digest, p.author));
        }
    }
    admitted(file, missing)
}

/// The block keys (and root keys) that differ between two versions of an ACF.
pub fn changed_keys(before: &ConceptFile, after: &ConceptFile) -> BTreeSet<String> {
    let old: BTreeMap<&str, &Block> = before.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let new: BTreeMap<&str, &Block> = after.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let mut keys: BTreeSet<String> = old
        .keys()
        .chain(new.keys())
        .filter(|k| old.get(*k) != new.get(*k))
        .map(|k| (*k).to_owned())
        .collect();
    let (r0, r1): (BTreeSet<&String>, BTreeSet<&String>) =
        (before.roots.iter().collect(), after.roots.iter().collect());
    keys.extend(r0.symmetric_difference(&r1).map(|r| (*r).clone()));
    keys
}

/// An `acf` proposal's change: blocks to create or replace, keys to remove, roots to add.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AcfChange {
    #[serde(default)]
    pub upserts: Vec<Block>,
    #[serde(default)]
    pub removes: Vec<String>,
    #[serde(default)]
    pub roots: Vec<String>,
}

impl AcfChange {
    pub fn from_value(v: &Value) -> Result<AcfChange, String> {
        serde_json::from_value(v.clone()).map_err(|e| format!("an ACF change: {e}"))
    }

    pub fn is_empty(&self) -> bool {
        self.upserts.is_empty() && self.removes.is_empty() && self.roots.is_empty()
    }

    /// The keys it touches.
    pub fn keys(&self) -> Vec<String> {
        let mut k: Vec<String> = self.upserts.iter().map(|b| b.id.clone()).collect();
        k.extend(self.removes.iter().cloned());
        k.extend(self.roots.iter().cloned());
        k.sort();
        k.dedup();
        k
    }

    /// `acf` with the change made: the whole candidate (blocks, removals and roots together).
    pub fn applied_to(&self, acf: &ConceptFile) -> ConceptFile {
        let mut c = acf.clone();
        for b in &self.upserts {
            match c.blocks.iter_mut().find(|x| x.id == b.id) {
                Some(x) => *x = b.clone(),
                None => c.blocks.push(b.clone()),
            }
        }
        for r in &self.roots {
            if !c.roots.contains(r) {
                c.roots.push(r.clone());
            }
        }
        c.blocks.retain(|b| !self.removes.contains(&b.id));
        c.roots.retain(|r| !self.removes.contains(r));
        c
    }
}

fn admitted(file: &str, missing: Vec<String>) -> Result<(), String> {
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "influence.unconsidered: {} pending proposal(s) anchor what this write changes in {file}; decide on each (influence:decide accept or decline on its current revision), then name it as `considered` (proposal@revision:decision): {}",
            missing.len(),
            missing.join(", ")
        ))
    }
}

/// What a prepared Apply expects its target to hold once written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "digest", rename_all = "camelCase")]
pub enum Expected {
    /// These exact bytes (a code target).
    Bytes(String),
    /// A document with this content (an ACF target, whatever its encoding writes).
    Acf(String),
}

/// An Apply operation's durable record (`.patchwork/influence/operations/<proposal>-<rev>.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Operation {
    pub id: String,
    pub proposal: String,
    pub revision: String,
    pub target: PathBuf,
    pub before: String,
    pub expect: Expected,
    pub approved: Author,
    /// `prepared`, `completed`, `abandoned`, `diverged`.
    pub state: String,
}

/// The digest of an ACF's content, as an [`Expected::Acf`] names it.
pub fn content_digest(acf: &ConceptFile) -> Result<String, String> {
    serde_json::to_string(acf)
        .map(|t| digest(t.as_bytes()))
        .map_err(|e| e.to_string())
}

fn operations_dir(ws: &Workspace) -> Result<PathBuf, String> {
    let base = ws
        .file
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .or_else(|| ws.primary().next().map(|r| r.path.clone()))
        .ok_or("the Work Space has no folder")?;
    Ok(base.join(".patchwork/influence/operations"))
}

fn op_stem(proposal: &str, revision: &str) -> String {
    format!("{proposal}-{}", &revision[..revision.len().min(16)])
}

fn write_record(dir: &Path, op: &Operation) -> Result<(), String> {
    use std::io::Write as _;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(format!("{}.json", op_stem(&op.proposal, &op.revision)));
    let tmp = dir.join(format!(".{}.{}.tmp", op.id, unique().replace('/', "-")));
    let bytes = serde_json::to_vec_pretty(op).map_err(|e| e.to_string())?;
    let mut f = File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    f.write_all(&bytes)
        .and_then(|()| f.sync_all())
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    drop(f);
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

fn read_record(dir: &Path, proposal: &str, revision: &str) -> Option<Operation> {
    std::fs::read(dir.join(format!("{}.json", op_stem(proposal, revision))))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
}

/// An exclusive hold on Apply of one exact revision (an OS lock: released if its holder dies).
pub struct Reservation {
    _lock: File,
    dir: PathBuf,
}

/// What reserving found.
pub enum Reserved {
    /// Nothing recorded: this caller applies.
    Fresh(Reservation),
    /// Already applied: the recorded operation.
    Done(Operation),
    /// A prepared operation was interrupted: recover it first.
    Interrupted(Operation),
}

/// Reserve Apply of `proposal`'s `revision`: at most one caller applies it, ever.
pub fn reserve(ws: &Workspace, proposal: &str, revision: &str) -> Result<Reserved, String> {
    let dir = operations_dir(ws)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let lp = dir.join(format!("{}.lock", op_stem(proposal, revision)));
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lp)
        .map_err(|e| format!("{}: {e}", lp.display()))?;
    if lock.try_lock().is_err() {
        return Err(format!(
            "Apply of {proposal}@{revision} is in progress elsewhere: wait for it"
        ));
    }
    match read_record(&dir, proposal, revision) {
        Some(op) if op.state == "completed" => Ok(Reserved::Done(op)),
        Some(op) if op.state == "prepared" => Ok(Reserved::Interrupted(op)),
        _ => Ok(Reserved::Fresh(Reservation { _lock: lock, dir })),
    }
}

/// The durable prepared record (under a reservation, before the target is written).
#[allow(clippy::too_many_arguments)]
pub fn prepare(
    r: &Reservation,
    proposal: &str,
    revision: &str,
    target: &Path,
    before: &str,
    expect: Expected,
    approved: &Author,
) -> Result<Operation, String> {
    let op = Operation {
        id: format!(
            "op-{}",
            &digest(format!("{proposal}/{revision}/{}", unique()).as_bytes())[..16]
        ),
        proposal: proposal.to_owned(),
        revision: revision.to_owned(),
        target: target.to_path_buf(),
        before: before.to_owned(),
        expect,
        approved: approved.clone(),
        state: "prepared".into(),
    };
    write_record(&r.dir, &op)?;
    Ok(op)
}

/// After the target is written: the apply event about the operation's own revision (once), then
/// the completed record. When the event cannot be recorded the operation stays prepared, for
/// [`recover`]; the reason is returned.
pub fn complete(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    op: &Operation,
) -> (Option<String>, Option<String>) {
    match record(
        sessions,
        ws,
        actor,
        &op.proposal,
        "apply",
        &op.approved,
        &op.revision,
        None,
        Some(&op.id),
    ) {
        Ok(e) => {
            let done = Operation {
                state: "completed".into(),
                ..op.clone()
            };
            // The durable outcome, beside the edits ACF. The event stands either way.
            let receipt = ws.edits.as_deref().map(|edits| {
                crate::siblings::append_receipt(
                    edits,
                    &json!({
                        "kind": "apply", "at": now(), "proposal": op.proposal,
                        "revision": op.revision, "operation": op.id, "target": op.target,
                        "before": op.before, "expect": op.expect, "approved": op.approved,
                        "event": e,
                    }),
                )
            });
            let written = operations_dir(ws).and_then(|d| write_record(&d, &done));
            match written.and(receipt.unwrap_or(Ok(()))) {
                Ok(()) => (Some(e), None),
                Err(w) => (Some(e), Some(w)),
            }
        }
        Err(e) => (None, Some(e)),
    }
}

/// The file a Work Space path names: `<root id>:<path>` as [`Workspace::acf_identity`] writes it,
/// or unqualified for the home root. Refused when it leaves its root (`..`, an absolute path, or a
/// canonical path outside the root's).
pub fn resolve(ws: &Workspace, file: &str) -> Result<PathBuf, String> {
    let (q, rest) = crate::workspace::split_qualified(file);
    let root = match q {
        Some(q) => ws
            .root(q)
            .ok_or_else(|| format!("`{file}` names no root `{q}` of this Work Space"))?,
        None => ws
            .primary()
            .next()
            .ok_or("the Work Space has no primary root")?,
    };
    let rel = Path::new(rest);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(format!("`{file}` leaves its root"));
    }
    let path = root.path.join(rel);
    if let (Ok(c), Ok(r)) = (path.canonicalize(), root.path.canonicalize()) {
        if !c.starts_with(&r) {
            return Err(format!("`{file}` resolves outside its root (a link?)"));
        }
    }
    Ok(path)
}

/// What applying did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    pub operation: String,
    pub target: PathBuf,
    pub before: String,
    pub expect: Expected,
    pub event: Option<String>,
    /// The apply event could not be recorded: [`recover`] completes it.
    pub pending_record: Option<String>,
    /// Applied before: this is the recorded outcome.
    pub already: bool,
}

/// The pending proposal `id`, refused unless it can be applied at `revision` now.
pub fn applicable<'a>(
    all: &'a [Proposal],
    id: &str,
    revision: &str,
) -> Result<&'a Proposal, String> {
    let p = all
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("no proposal `{id}`"))?;
    let st = p.state();
    if !st.conflicts.is_empty() {
        return Err(format!("`{id}` has conflicts: {}", st.conflicts.join("; ")));
    }
    if st.lifecycle != "pending" {
        return Err(format!("`{id}` is {}: nothing to apply", st.lifecycle));
    }
    if p.current().digest != revision {
        return Err(format!(
            "`{id}`'s current revision is {}, not {revision}: review it again",
            p.current().digest
        ));
    }
    let waiting: Vec<&str> = p
        .depends
        .iter()
        .filter(|d| {
            !all.iter()
                .any(|q| q.id == **d && q.state().lifecycle == "applied")
        })
        .map(String::as_str)
        .collect();
    if !waiting.is_empty() {
        return Err(format!(
            "`{id}` depends on {} being applied first",
            waiting.join(", ")
        ));
    }
    Ok(p)
}

/// Whether `bytes` (a proposal's target now) got there outside PatchWork (D10 layer 2): not the
/// revision's base, and neither the save log (code) nor the change log (an ACF) records a write
/// that left the file this way. Computed, never stored; a reformat by another tool counts.
pub fn outside_write(ws: &Workspace, r: &Revision, path: &Path, bytes: &[u8]) -> bool {
    let now = digest(bytes);
    if now == r.anchor.base {
        return false;
    }
    if r.kind == "acf" {
        let fp = crate::changes::fingerprint_text(crate::files::fingerprint(bytes));
        return crate::changes::last_fingerprint(path).as_deref() != Some(fp.as_str());
    }
    let Ok(dir) = operations_dir(ws) else {
        return false;
    };
    let Some(dir) = dir.parent() else {
        return false;
    };
    let logged = |name: &str| {
        std::fs::read_to_string(dir.join(name)).is_ok_and(|t| {
            t.lines()
                .filter_map(|l| serde_json::from_str::<SaveEntry>(l).ok())
                .any(|e| e.path == r.anchor.file && e.after == now)
        })
    };
    !logged("saves.jsonl") && !logged("saves.1.jsonl")
}

/// Apply a `code` or `pack` proposal's revision `revision` to its file, approved by `approved`.
/// Other pending proposals the write touches need `considered`.
/// `check` sees the file's text as it would be, under the target's lock (a block type pack's
/// validity).
#[allow(clippy::too_many_arguments)]
pub fn apply_code(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    id: &str,
    revision: &str,
    approved: &Author,
    considered_: &[Consideration],
    check: &dyn Fn(&str) -> Result<(), String>,
) -> Result<Applied, String> {
    let res = match reserve(ws, id, revision)? {
        Reserved::Done(op) => {
            return Ok(Applied {
                operation: op.id,
                target: op.target,
                before: op.before,
                expect: op.expect,
                event: None,
                pending_record: None,
                already: true,
            })
        }
        Reserved::Interrupted(op) => {
            return Err(format!(
                "Apply {} of `{id}` was interrupted: run influence:recover",
                op.id
            ))
        }
        Reserved::Fresh(r) => r,
    };
    let path = edits_path(ws)?.ok_or("no edits ACF")?;
    // Lock order: the target's save lock, then the edits ACF (read here, written by `complete`).
    let first = read_file(&path)?;
    let r0 = applicable(&first, id, revision)?.current().clone();
    match r0.kind.as_str() {
        "code" | "pack" => {}
        "pseudo" => {
            return Err(format!(
                "`{id}` is pseudo-code: it is realized by a code proposal, never applied"
            ))
        }
        k => {
            return Err(format!(
                "`{id}` is a `{k}` proposal: apply it through its own path"
            ))
        }
    }
    let target = resolve(ws, &r0.anchor.file)?;
    let owner = ws
        .owner_of(
            &target
                .canonicalize()
                .map_err(|e| format!("{}: {e}", target.display()))?,
        )
        .ok_or_else(|| format!("{} is outside the Work Space", target.display()))?;
    if owner.read_only || owner.role == crate::workspace::Role::Reference {
        return Err(format!(
            "{} is in the read-only root `{}`: the proposal stays a wish",
            target.display(),
            owner.id
        ));
    }
    let lock = SaveLock::take(&target)?;
    // Re-read under the target's lock: what was checked is what is applied.
    let all = read_file(&path)?;
    let p = applicable(&all, id, revision)?;
    let r = p.current();
    let current =
        std::fs::read_to_string(&target).map_err(|e| format!("{}: {e}", target.display()))?;
    if digest(current.as_bytes()) != r.anchor.base {
        return Err(format!(
            "{} changed since `{id}` was made: rebase it (a new revision from the current text) before applying",
            target.display()
        ));
    }
    let text = r.change["text"]
        .as_str()
        .ok_or_else(|| format!("{}: its change has no `text`", r.id))?;
    let next = format!(
        "{}{}{}",
        &current[..r.anchor.start],
        text,
        &current[r.anchor.end..]
    );
    check(&next)?;
    admit(&all, &r.anchor.file, &current, &next, considered_, Some(id))?;
    let op = prepare(
        &res,
        id,
        revision,
        &target,
        &digest(current.as_bytes()),
        Expected::Bytes(digest(next.as_bytes())),
        approved,
    )?;
    crate::files::replace_locked(&target, &next)?;
    let (event, pending_record) = complete(sessions, ws, actor, &op);
    drop(lock);
    Ok(Applied {
        operation: op.id,
        target,
        before: op.before,
        expect: op.expect,
        event,
        pending_record,
        already: false,
    })
}

/// What [`recover`] found for each interrupted operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recovered {
    pub operation: String,
    /// `committed` (the target holds what was expected: the apply event is recorded now),
    /// `not-committed` (the before bytes: abandoned), `diverged` (neither), `in-progress` (its
    /// reservation is held), `unresolved` (the target cannot be read or decoded: left prepared).
    pub outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Finish or classify every prepared Apply operation of `ws`, honouring live reservations.
pub fn recover(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
) -> Result<Vec<Recovered>, String> {
    let dir = operations_dir(ws)?;
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for e in rd.flatten().take(10_000) {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Ok(op) = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|b| serde_json::from_slice::<Operation>(&b).map_err(|e| e.to_string()))
        else {
            continue;
        };
        if op.state != "prepared" {
            continue;
        }
        let lp = dir.join(format!("{}.lock", op_stem(&op.proposal, &op.revision)));
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lp)
            .map_err(|e| format!("{}: {e}", lp.display()))?;
        if lock.try_lock().is_err() {
            out.push(Recovered {
                operation: op.id,
                outcome: "in-progress",
                reason: None,
            });
            continue;
        }
        let bytes = match std::fs::read(&op.target) {
            Ok(b) => b,
            Err(e) => {
                out.push(Recovered {
                    operation: op.id,
                    outcome: "unresolved",
                    reason: Some(format!("{}: {e}", op.target.display())),
                });
                continue;
            }
        };
        let holds = match &op.expect {
            Expected::Bytes(d) => Ok(digest(&bytes) == *d),
            Expected::Acf(d) => pw_core::encoding::read_acf(&bytes)
                .map_err(|e| e.to_string())
                .and_then(|a| content_digest(&a))
                .map(|c| c == *d),
        };
        let outcome = match holds {
            Err(e) => {
                out.push(Recovered {
                    operation: op.id,
                    outcome: "unresolved",
                    reason: Some(format!("{}: {e}", op.target.display())),
                });
                continue;
            }
            Ok(true) => {
                let (_, err) = complete(sessions, ws, actor.clone(), &op);
                if let Some(e) = err {
                    out.push(Recovered {
                        operation: op.id,
                        outcome: "unresolved",
                        reason: Some(e),
                    });
                    continue;
                }
                "committed"
            }
            Ok(false) if digest(&bytes) == op.before => {
                write_record(
                    &dir,
                    &Operation {
                        state: "abandoned".into(),
                        ..op.clone()
                    },
                )?;
                "not-committed"
            }
            Ok(false) => {
                write_record(
                    &dir,
                    &Operation {
                        state: "diverged".into(),
                        ..op.clone()
                    },
                )?;
                "diverged"
            }
        };
        out.push(Recovered {
            operation: op.id,
            outcome,
            reason: None,
        });
    }
    Ok(out)
}

/// One save, as the save log records it (D13): observational, local, never the authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveEntry {
    pub path: String,
    pub before: String,
    pub after: String,
    pub actor: String,
    /// `direct`, `apply`, `proposal`.
    pub channel: String,
    pub at: String,
}

/// Append to `ws`'s save log (`.patchwork/influence/saves.jsonl`, rotated past its bound).
pub fn log_save(ws: &Workspace, entry: &SaveEntry) -> Result<(), String> {
    use std::io::Write as _;
    let dir = operations_dir(ws)?
        .parent()
        .map(Path::to_path_buf)
        .ok_or("no folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join("saves.jsonl");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_SAVE_LOG_BYTES) {
        let _ = std::fs::rename(&path, dir.join("saves.1.jsonl"));
    }
    let line = serde_json::to_string(entry).map_err(|e| e.to_string())?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| writeln!(f, "{line}"))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Create an empty edits ACF where the Work Space names one and none is (a person's explicit
/// recovery from `influence.unavailable`).
pub fn init(ws: &Workspace) -> Result<PathBuf, String> {
    let p = ws
        .edits
        .clone()
        .ok_or("the Work Space names no edits ACF (`edits`)")?;
    if p.exists() {
        return Err(format!("{} exists: nothing to create", p.display()));
    }
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    std::fs::write(&p, pw_core::encoding::empty_acf())
        .map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(p)
}

#[cfg(test)]
mod tests;

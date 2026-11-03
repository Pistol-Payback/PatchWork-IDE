//! Influence proposals (ADR 0022): a person's edit held in the Work Space's edits ACF as a
//! proposal the AI reads and decides on before it is applied to the real documents.
//!
//! - A **proposal** (`core.influence`) has immutable **revisions** (`core.influence-revision`:
//!   kind, anchor, change, keyed by their digest) and appended **events**
//!   (`core.influence-event`: comment, accept, decline, apply, reject, supersede), each naming
//!   its causal parents and the exact revision it is about. Its state is derived, never stored, in
//!   three dimensions: lifecycle, discussion and (against current bytes) the anchor's assessment.
//!   Concurrent incompatible events (one branch applied, another declined) are a **conflict**,
//!   never resolved by time.
//! - **Anchors** keep three mechanisms apart: the exact base digest and before-span text guard the
//!   write; the locator (file, item) says where to look; the whitespace-normalised span digest
//!   (comments kept) tells a reformat from a change and only ever suggests, never permits.
//! - **Admission:** a canonical write to a region a pending proposal anchors must carry a
//!   [`Consideration`] of that proposal's current revision. Lock order: the target's save lock,
//!   then the edits ACF's.
//! - **Apply** is an operation: a durable prepared record before the target is written, the
//!   apply event and a completed record after; [`recover`] classifies an interrupted one as
//!   committed, not committed or diverged.
//! - Every save can be logged in the Work Space's save log ([`log_save`]): observational,
//!   local, never the authority.
//!
//! Core types named here are `core.*` (the core pack's), as the Work Space view's are.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use pw_core::acf::{Block, ConceptFile};
use pw_core::registry::Registry;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::changes::Actor;
use crate::mount::{Edit, Mount, SaveLock, Sessions, View};
use crate::workspace::Workspace;

pub const PROPOSAL: &str = "core.influence";
pub const REVISION: &str = "core.influence-revision";
pub const EVENT: &str = "core.influence-event";

/// Bytes of one revision's change.
pub const MAX_CHANGE_BYTES: usize = 256 << 10;
/// Bytes of an event's text.
pub const MAX_TEXT_BYTES: usize = 4096;
/// Bytes of the whole edits ACF (below the codec's 256 MiB file bound).
pub const MAX_EDITS_BYTES: u64 = 128 << 20;
/// Lines of context kept on each side of an anchor.
pub const CONTEXT_LINES: usize = 3;
/// Occurrences an anchor search looks for before calling a span ambiguous.
pub const MAX_CANDIDATES: usize = 64;
/// Bytes of the save log before it rotates.
pub const MAX_SAVE_LOG_BYTES: u64 = 4 << 20;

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

/// Whitespace collapsed to single spaces, everything else (comments included) kept.
fn loose(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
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

    /// An anchor on blocks `keys` of an ACF (bytes `bytes`).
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
    /// The file changed, but the exact span is found once, here.
    Changed { start: usize, end: usize },
    /// The span is there only up to whitespace: applying needs a merge.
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
}

/// Where `a`'s span is in `current`.
pub fn assess(a: &Anchor, current: &str) -> Assessment {
    if digest(current.as_bytes()) == a.base {
        return Assessment::Exact {
            start: a.start,
            end: a.end,
        };
    }
    // Search the span with its context first (an insertion has nothing else), then alone.
    let needle = format!("{}{}{}", a.context_before, a.before, a.context_after);
    let found: Vec<usize> = if a.before.is_empty() || !needle.is_empty() {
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
    pub kind: String,
    pub anchor: Anchor,
    pub change: Value,
    pub author: String,
    pub created: String,
}

/// One immutable event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: String,
    pub kind: String,
    pub author: String,
    pub at: String,
    pub revision: String,
    pub parents: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
}

/// One proposal as read from the edits ACF.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub id: String,
    pub author: String,
    pub created: String,
    pub revisions: Vec<Revision>,
    pub events: Vec<Event>,
    pub about: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub realizes: Option<String>,
    pub depends: Vec<String>,
}

/// A proposal's derived state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    /// `pending`, `applied`, `rejected` or `superseded`.
    pub lifecycle: &'static str,
    /// `unanswered`, `answered`, `accepted` or `declined`.
    pub discussion: &'static str,
    /// Concurrent incompatible events, each named.
    pub conflicts: Vec<String>,
}

/// Event kinds and which pairs of them cannot both stand when concurrent.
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
    /// The latest revision (revisions only grow).
    pub fn current(&self) -> &Revision {
        self.revisions.last().expect("a proposal has a revision")
    }

    fn ancestors(&self, id: &str) -> BTreeSet<String> {
        let by: BTreeMap<&str, &Event> = self.events.iter().map(|e| (e.id.as_str(), e)).collect();
        let mut out = BTreeSet::new();
        let mut stack: Vec<&str> = by
            .get(id)
            .map(|e| e.parents.iter().map(String::as_str).collect())
            .unwrap_or_default();
        while let Some(p) = stack.pop() {
            if out.len() > 100_000 {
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

    pub fn state(&self) -> State {
        let mut conflicts = Vec::new();
        for (i, a) in self.events.iter().enumerate() {
            for b in &self.events[i + 1..] {
                if incompatible(&a.kind, &b.kind)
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
        // The discussion's latest word, causally: an event no later event of a decision kind
        // follows. Concurrent decisions are already conflicts.
        let decided = |k: &str| {
            self.events.iter().any(|e| {
                e.kind == k
                    && !self.events.iter().any(|f| {
                        (f.kind == "accept" || f.kind == "decline")
                            && f.id != e.id
                            && self.ancestors(&f.id).contains(&e.id)
                    })
            })
        };
        let discussion = if decided("decline") {
            "declined"
        } else if decided("accept") {
            "accepted"
        } else if self
            .events
            .iter()
            .any(|e| e.kind == "comment" && e.author != self.author)
        {
            "answered"
        } else {
            "unanswered"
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

/// Every proposal in an edits ACF.
pub fn read(view: &View) -> Result<Vec<Proposal>, String> {
    let by: BTreeMap<&str, &Block> = view.acf.blocks.iter().map(|b| (b.id.as_str(), b)).collect();
    let mut out = Vec::new();
    for b in view.acf.blocks.iter().filter(|b| b.ty == PROPOSAL) {
        let links = |l: &str| b.links.get(l).cloned().unwrap_or_default();
        let mut revisions = Vec::new();
        for r in links("revisions") {
            let rb = by
                .get(r.as_str())
                .ok_or_else(|| format!("{}: revision `{r}` is missing", b.id))?;
            revisions.push(Revision {
                id: rb.id.clone(),
                digest: str_field(rb, "digest"),
                kind: str_field(rb, "kind"),
                anchor: serde_json::from_value(
                    rb.fields.get("anchor").cloned().unwrap_or(Value::Null),
                )
                .map_err(|e| format!("{}: anchor: {e}", rb.id))?,
                change: rb.fields.get("change").cloned().unwrap_or(Value::Null),
                author: str_field(rb, "author"),
                created: str_field(rb, "created"),
            });
        }
        if revisions.is_empty() {
            return Err(format!("{}: a proposal with no revision", b.id));
        }
        let mut events = Vec::new();
        for e in links("events") {
            let eb = by
                .get(e.as_str())
                .ok_or_else(|| format!("{}: event `{e}` is missing", b.id))?;
            events.push(Event {
                id: eb.id.clone(),
                kind: str_field(eb, "kind"),
                author: str_field(eb, "author"),
                at: str_field(eb, "at"),
                revision: str_field(eb, "revision"),
                parents: eb
                    .fields
                    .get("parents")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                text: eb
                    .fields
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                operation: eb
                    .fields
                    .get("operation")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            });
        }
        out.push(Proposal {
            id: b.id.clone(),
            author: str_field(b, "author"),
            created: str_field(b, "created"),
            revisions,
            events,
            about: links("about"),
            realizes: links("realizes").into_iter().next(),
            depends: links("depends"),
        });
    }
    Ok(out)
}

/// The edits ACF of `ws`, or why it has none.
pub fn edits_path(ws: &Workspace) -> Result<PathBuf, String> {
    ws.edits.clone().ok_or_else(|| {
        "the Work Space names no edits ACF (`edits` in patchwork.workspace.json)".to_owned()
    })
}

/// Every proposal of `ws` as this process sees its edits ACF.
pub fn proposals(sessions: &Sessions, ws: &Workspace) -> Result<Vec<Proposal>, String> {
    let path = edits_path(ws)?;
    let len = std::fs::metadata(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .len();
    if len > MAX_EDITS_BYTES {
        return Err(format!(
            "{}: {len} bytes, over the edits ACF bound",
            path.display()
        ));
    }
    read(&sessions.read(&path)?)
}

/// Write blocks into the edits ACF through its session (validated against the core types).
fn upsert(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    note: &str,
    blocks: Vec<Block>,
    roots: Vec<String>,
) -> Result<(), String> {
    let path = edits_path(ws)?;
    let reg = Registry::with_core();
    let packs = BTreeMap::new();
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
    let (_, log) = sessions.edit(&path, &reg, &packs, actor, Some(note), |m: &mut Mount| {
        m.apply(
            m.revision,
            Edit::Upsert { blocks, roots },
            |acf: &ConceptFile| acf.validate(&reg),
        )
        .map_err(|d| {
            d.iter()
                .map(|x| format!("{} {}: {}", x.rule, x.subject, x.message))
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        m.save(ws, &reg, &packs)
    })?;
    if let Some(e) = log {
        eprintln!("[influence] {e}");
    }
    Ok(())
}

fn block(id: String, ty: &str, fields: Value, links: BTreeMap<String, Vec<String>>) -> Block {
    Block {
        id,
        ty: ty.to_owned(),
        name: None,
        fields: match fields {
            Value::Object(m) => m,
            _ => Default::default(),
        },
        links,
    }
}

fn revision_digest(kind: &str, anchor: &Anchor, change: &Value) -> String {
    digest(
        json!({ "kind": kind, "anchor": anchor, "change": change })
            .to_string()
            .as_bytes(),
    )
}

const KINDS: &[&str] = &["code", "pseudo", "acf", "pack"];

/// A new proposal by `author`: its first revision. Returns its id and the revision's digest.
#[allow(clippy::too_many_arguments)]
pub fn propose(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    author: &str,
    kind: &str,
    anchor: Anchor,
    change: Value,
    about: Vec<String>,
    realizes: Option<String>,
) -> Result<(String, String), String> {
    if !KINDS.contains(&kind) {
        return Err(format!("`{kind}` is not a proposal kind ({KINDS:?})"));
    }
    if change.to_string().len() > MAX_CHANGE_BYTES {
        return Err(format!(
            "the change is over the {MAX_CHANGE_BYTES}-byte bound"
        ));
    }
    if author.trim().is_empty() {
        return Err("a proposal needs its author".into());
    }
    let created = now();
    let rev = revision_digest(kind, &anchor, &change);
    let id = format!(
        "inf.{}",
        &digest(format!("{author}\0{created}\0{rev}").as_bytes())[..16]
    );
    let rid = format!("{id}.r1");
    let mut links: BTreeMap<String, Vec<String>> = BTreeMap::new();
    links.insert("revisions".into(), vec![rid.clone()]);
    if !about.is_empty() {
        links.insert("about".into(), about);
    }
    if let Some(r) = realizes {
        links.insert("realizes".into(), vec![r]);
    }
    let p = block(
        id.clone(),
        PROPOSAL,
        json!({ "author": author, "created": created }),
        links,
    );
    let r = block(
        rid,
        REVISION,
        json!({ "digest": rev, "kind": kind, "anchor": anchor, "change": change, "author": author, "created": created }),
        BTreeMap::new(),
    );
    upsert(
        sessions,
        ws,
        actor,
        &format!("propose {id}"),
        vec![p, r],
        vec![id.clone()],
    )?;
    Ok((id, rev))
}

/// A new revision of `id` by its own author (another author's edit is another proposal).
pub fn revise(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    id: &str,
    author: &str,
    anchor: Anchor,
    change: Value,
) -> Result<String, String> {
    let all = proposals(sessions, ws)?;
    let p = all
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("no proposal `{id}`"))?;
    if p.author != author {
        return Err(format!(
            "`{id}` is {}'s: {author}'s edit of the same region is a proposal of its own",
            p.author
        ));
    }
    if p.state().lifecycle != "pending" {
        return Err(format!(
            "`{id}` is {}: it takes no new revision",
            p.state().lifecycle
        ));
    }
    let kind = p.current().kind.clone();
    if change.to_string().len() > MAX_CHANGE_BYTES {
        return Err(format!(
            "the change is over the {MAX_CHANGE_BYTES}-byte bound"
        ));
    }
    let rev = revision_digest(&kind, &anchor, &change);
    let rid = format!("{id}.r{}", p.revisions.len() + 1);
    let mut links: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut revs: Vec<String> = p.revisions.iter().map(|r| r.id.clone()).collect();
    revs.push(rid.clone());
    links.insert("revisions".into(), revs);
    let events: Vec<String> = p.events.iter().map(|e| e.id.clone()).collect();
    if !events.is_empty() {
        links.insert("events".into(), events);
    }
    if !p.about.is_empty() {
        links.insert("about".into(), p.about.clone());
    }
    if let Some(r) = &p.realizes {
        links.insert("realizes".into(), vec![r.clone()]);
    }
    if !p.depends.is_empty() {
        links.insert("depends".into(), p.depends.clone());
    }
    let pb = block(
        id.to_owned(),
        PROPOSAL,
        json!({ "author": p.author, "created": p.created }),
        links,
    );
    let r = block(
        rid,
        REVISION,
        json!({ "digest": rev, "kind": kind, "anchor": anchor, "change": change, "author": author, "created": now() }),
        BTreeMap::new(),
    );
    upsert(
        sessions,
        ws,
        actor,
        &format!("revise {id}"),
        vec![pb, r],
        vec![],
    )?;
    Ok(rev)
}

/// Append an event of `kind` about `id`'s current revision, after its current heads.
#[allow(clippy::too_many_arguments)]
pub fn record(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    id: &str,
    kind: &str,
    author: &str,
    text: Option<&str>,
    operation: Option<&str>,
) -> Result<String, String> {
    if !EVENT_KINDS.contains(&kind) {
        return Err(format!("`{kind}` is not an event kind ({EVENT_KINDS:?})"));
    }
    if text.is_some_and(|t| t.len() > MAX_TEXT_BYTES) {
        return Err(format!("the text is over the {MAX_TEXT_BYTES}-byte bound"));
    }
    let all = proposals(sessions, ws)?;
    let p = all
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("no proposal `{id}`"))?;
    let at = now();
    let revision = p.current().digest.clone();
    let parents = p.heads();
    let eid = format!(
        "{id}.e{}",
        &digest(format!("{kind}\0{author}\0{at}\0{revision}\0{parents:?}").as_bytes())[..12]
    );
    let mut f = json!({ "kind": kind, "author": author, "at": at, "revision": revision, "parents": parents });
    if let Some(t) = text {
        f["text"] = json!(t);
    }
    if let Some(o) = operation {
        f["operation"] = json!(o);
    }
    let mut links: BTreeMap<String, Vec<String>> = BTreeMap::new();
    links.insert(
        "revisions".into(),
        p.revisions.iter().map(|r| r.id.clone()).collect(),
    );
    let mut events: Vec<String> = p.events.iter().map(|e| e.id.clone()).collect();
    events.push(eid.clone());
    links.insert("events".into(), events);
    if !p.about.is_empty() {
        links.insert("about".into(), p.about.clone());
    }
    if let Some(r) = &p.realizes {
        links.insert("realizes".into(), vec![r.clone()]);
    }
    if !p.depends.is_empty() {
        links.insert("depends".into(), p.depends.clone());
    }
    let pb = block(
        id.to_owned(),
        PROPOSAL,
        json!({ "author": p.author, "created": p.created }),
        links,
    );
    let e = block(eid.clone(), EVENT, f, BTreeMap::new());
    upsert(
        sessions,
        ws,
        actor,
        &format!("{kind} {id}"),
        vec![pb, e],
        vec![],
    )?;
    Ok(eid)
}

/// A writer's statement that it considered a proposal's revision and what it decided.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Consideration {
    pub proposal: String,
    pub revision: String,
    pub decision: String,
}

impl Consideration {
    /// `id@revision:decision`, the CLI's form.
    pub fn parse(t: &str) -> Result<Consideration, String> {
        let bad = || format!("`{t}` is not `proposal@revision:decision`");
        let (p, rest) = t.split_once('@').ok_or_else(bad)?;
        let (r, d) = rest.split_once(':').ok_or_else(bad)?;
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

/// Admission of a write to `file` (its Work Space path) changing `old` into `new`: every pending
/// code proposal whose span the write touches (or that cannot be located with certainty) must be
/// considered at its current revision. `except` is the proposal being applied.
pub fn admit(
    all: &[Proposal],
    file: &str,
    old: &str,
    new: &str,
    considered: &[Consideration],
    except: Option<&str>,
) -> Result<(), String> {
    let (a, b) = changed_region(old.as_bytes(), new.as_bytes());
    let mut missing = Vec::new();
    for p in all
        .iter()
        .filter(|p| Some(p.id.as_str()) != except && p.state().lifecycle == "pending")
    {
        let r = p.current();
        if r.anchor.file != file || !(r.kind == "code" || r.kind == "pseudo") {
            continue;
        }
        let touches = match assess(&r.anchor, old) {
            Assessment::Exact { start, end } | Assessment::Changed { start, end } => {
                // An empty span (insertion) is touched by a write at or around its position.
                a <= end.max(start + 1) && start <= b
            }
            Assessment::Ambiguous { .. } | Assessment::Reformatted => true,
            Assessment::Unavailable => false,
        };
        if touches
            && !considered
                .iter()
                .any(|c| c.proposal == p.id && c.revision == r.digest)
        {
            missing.push(format!("{}@{} by {}", p.id, r.digest, p.author));
        }
    }
    admitted(file, missing)
}

/// Admission of an ACF write changing blocks `keys` of `file`.
pub fn admit_acf(
    all: &[Proposal],
    file: &str,
    keys: &BTreeSet<String>,
    considered: &[Consideration],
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
        if touches
            && !considered
                .iter()
                .any(|c| c.proposal == p.id && c.revision == r.digest)
        {
            missing.push(format!("{}@{} by {}", p.id, r.digest, p.author));
        }
    }
    admitted(file, missing)
}

fn admitted(file: &str, missing: Vec<String>) -> Result<(), String> {
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "influence.unconsidered: {} pending proposal(s) anchor what this write changes in {file}; name each as `considered` (proposal@revision:decision) after deciding on it: {}",
            missing.len(),
            missing.join(", ")
        ))
    }
}

/// An Apply operation's durable record (`.patchwork/influence/operations/<id>.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Operation {
    pub id: String,
    pub proposal: String,
    pub revision: String,
    pub target: PathBuf,
    pub before: String,
    pub after: String,
    /// For an ACF target: the digest of the applied document's content (its canonical JSON),
    /// by which recovery recognizes it whatever the file's encoding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic: Option<String>,
    pub approved_by: String,
    /// `prepared`, `completed`, `abandoned` or `diverged`.
    pub state: String,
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

fn write_record(dir: &Path, op: &Operation) -> Result<(), String> {
    use std::io::Write as _;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(format!("{}.json", op.id));
    let tmp = dir.join(format!(".{}.{}.tmp", op.id, std::process::id()));
    let bytes = serde_json::to_vec_pretty(op).map_err(|e| e.to_string())?;
    let mut f = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    f.write_all(&bytes)
        .and_then(|()| f.sync_all())
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    drop(f);
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// A durable prepared record for an Apply (written before any target is).
#[allow(clippy::too_many_arguments)]
pub fn prepare(
    ws: &Workspace,
    proposal: &str,
    revision: &str,
    target: &Path,
    before: &str,
    after: &str,
    semantic: Option<String>,
    approved_by: &str,
) -> Result<Operation, String> {
    let seed = format!(
        "{proposal}/{revision}/{}/{}",
        crate::changes::now_ms(),
        std::process::id()
    );
    let op = Operation {
        id: format!("op-{}", &digest(seed.as_bytes())[..16]),
        proposal: proposal.to_owned(),
        revision: revision.to_owned(),
        target: target.to_path_buf(),
        before: before.to_owned(),
        after: after.to_owned(),
        semantic,
        approved_by: approved_by.to_owned(),
        state: "prepared".into(),
    };
    write_record(&operations_dir(ws)?, &op)?;
    Ok(op)
}

/// After the target is written: the apply event, then the completed record. When the event
/// cannot be recorded the operation stays prepared, for [`recover`]; the reason is returned.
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
        &op.approved_by,
        None,
        Some(&op.id),
    ) {
        Ok(e) => {
            let done = Operation {
                state: "completed".into(),
                ..op.clone()
            };
            match operations_dir(ws).and_then(|d| write_record(&d, &done)) {
                Ok(()) => (Some(e), None),
                Err(w) => (Some(e), Some(w)),
            }
        }
        Err(e) => (None, Some(e)),
    }
}

/// The file a Work Space path names: `<root id>:<path>` as [`Workspace::acf_identity`] writes it,
/// or unqualified for the home root.
pub fn resolve(ws: &Workspace, file: &str) -> Result<PathBuf, String> {
    match crate::workspace::split_qualified(file) {
        (Some(q), rest) => ws
            .root(q)
            .map(|r| r.path.join(rest))
            .ok_or_else(|| format!("`{file}` names no root `{q}` of this Work Space")),
        (None, rest) => ws
            .primary()
            .next()
            .map(|r| r.path.join(rest))
            .ok_or_else(|| "the Work Space has no primary root".to_owned()),
    }
}

/// What applying did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    pub operation: String,
    pub target: PathBuf,
    pub before: String,
    pub after: String,
    pub event: Option<String>,
    /// The apply event could not be recorded: [`recover`] completes it.
    pub pending_record: Option<String>,
}

/// Apply a `code` proposal's current revision to its file: the person approving it is
/// `approved_by`; other pending proposals the write touches need `considered`. A durable
/// prepared record precedes the write; the apply event and a completed record follow it.
pub fn apply_code(
    sessions: &Sessions,
    ws: &Workspace,
    actor: Actor,
    id: &str,
    revision: &str,
    approved_by: &str,
    considered: &[Consideration],
) -> Result<Applied, String> {
    let all = proposals(sessions, ws)?;
    let p = all
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("no proposal `{id}`"))?;
    let st = p.state();
    if !st.conflicts.is_empty() {
        return Err(format!(
            "`{id}` has conflicting decisions: {}",
            st.conflicts.join("; ")
        ));
    }
    if st.lifecycle != "pending" {
        return Err(format!("`{id}` is {}: nothing to apply", st.lifecycle));
    }
    let r = p.current();
    if r.digest != revision {
        return Err(format!(
            "`{id}`'s current revision is {}, not {revision}: review it again",
            r.digest
        ));
    }
    match r.kind.as_str() {
        "code" => {}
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
    let text = r.change["text"]
        .as_str()
        .ok_or_else(|| format!("{}: its change has no `text`", r.id))?;
    let target = resolve(ws, &r.anchor.file)?;
    let owner = ws
        .owner_of(&target.canonicalize().unwrap_or_else(|_| target.clone()))
        .or_else(|| ws.owner_of(&target))
        .ok_or_else(|| format!("{} is outside the Work Space", target.display()))?;
    if owner.read_only || owner.role == crate::workspace::Role::Reference {
        return Err(format!(
            "{} is in the read-only root `{}`: the proposal stays a wish",
            target.display(),
            owner.id
        ));
    }
    // Lock order: the target's save lock, then (inside `record`) the edits ACF's.
    let _lock = SaveLock::take(&target)?;
    let current =
        std::fs::read_to_string(&target).map_err(|e| format!("{}: {e}", target.display()))?;
    let (start, end) = match assess(&r.anchor, &current) {
        a @ (Assessment::Exact { .. } | Assessment::Changed { .. }) => {
            a.located().unwrap_or_default()
        }
        a => {
            return Err(format!(
                "`{id}`'s anchor is {}: reattach or rebase it before applying",
                serde_json::to_value(&a)
                    .ok()
                    .and_then(|v| v["state"].as_str().map(str::to_owned))
                    .unwrap_or_default()
            ))
        }
    };
    let next = format!("{}{}{}", &current[..start], text, &current[end..]);
    admit(&all, &r.anchor.file, &current, &next, considered, Some(id))?;
    let op = prepare(
        ws,
        id,
        revision,
        &target,
        &digest(current.as_bytes()),
        &digest(next.as_bytes()),
        None,
        approved_by,
    )?;
    crate::files::replace_locked(&target, &next)?;
    drop(_lock);
    let (event, pending_record) = complete(sessions, ws, actor, &op);
    Ok(Applied {
        operation: op.id,
        target,
        before: op.before,
        after: op.after,
        event,
        pending_record,
    })
}

/// What [`recover`] found for each interrupted operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recovered {
    pub operation: String,
    /// `committed` (the target has the after bytes: the apply event is recorded now),
    /// `not-committed` (the before bytes: abandoned) or `diverged` (neither: reported).
    pub outcome: &'static str,
}

/// Finish or classify every prepared Apply operation of `ws`.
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
        let now = std::fs::read(&op.target)
            .map(|b| digest(&b))
            .unwrap_or_default();
        let content = op.semantic.as_ref().and_then(|_| {
            View::open(&op.target)
                .ok()
                .and_then(|v| serde_json::to_string(&v.acf).ok())
                .map(|t| digest(t.as_bytes()))
        });
        let applied_now = now == op.after || (op.semantic.is_some() && content == op.semantic);
        let outcome = if applied_now {
            let applied = proposals(sessions, ws)?
                .iter()
                .find(|p| p.id == op.proposal)
                .is_some_and(|p| {
                    p.events
                        .iter()
                        .any(|e| e.operation.as_deref() == Some(op.id.as_str()))
                });
            if !applied {
                record(
                    sessions,
                    ws,
                    actor.clone(),
                    &op.proposal,
                    "apply",
                    &op.approved_by,
                    None,
                    Some(&op.id),
                )?;
            }
            write_record(
                &dir,
                &Operation {
                    state: "completed".into(),
                    ..op.clone()
                },
            )?;
            "committed"
        } else if now == op.before {
            write_record(
                &dir,
                &Operation {
                    state: "abandoned".into(),
                    ..op.clone()
                },
            )?;
            "not-committed"
        } else {
            write_record(
                &dir,
                &Operation {
                    state: "diverged".into(),
                    ..op.clone()
                },
            )?;
            "diverged"
        };
        out.push(Recovered {
            operation: op.id,
            outcome,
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
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| writeln!(f, "{line}"))
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(name: &str) -> (PathBuf, Workspace) {
        let dir = std::env::temp_dir().join(format!("pw-influence-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let c = crate::workspace::create(&dir, Some("Infl")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        (dir, c.workspace)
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
        // Lines added above: found again, moved.
        let moved = format!("// new\n{text}");
        assert!(
            matches!(assess(&a, &moved), Assessment::Changed { start: s, .. } if s == start + 7)
        );
        // Reformatted only.
        let re = text.replace("    x();", "  x(  );");
        let a2 = Anchor::code(
            "src/lib.rs",
            text,
            text.find("    // keep").unwrap(),
            start + 8,
        )
        .unwrap();
        let re2 = re.replace("    // keep\n", "  // keep\n");
        assert_ne!(assess(&a2, &re2), assess(&a2, text));
        // Gone.
        assert_eq!(assess(&a, "fn a() {}\n"), Assessment::Unavailable);
        // A doc-comment edit is anchored too (the span keeps comments).
        let c = text.find("// keep").unwrap();
        let ac = Anchor::code("src/lib.rs", text, c, c + 7).unwrap();
        assert!(!ac.loose.is_empty() && ac.before == "// keep");
    }

    #[test]
    fn events_derive_state_and_concurrent_decisions_are_conflicts() {
        let rev = |d: &str| Revision {
            id: "p.r1".into(),
            digest: d.into(),
            kind: "code".into(),
            anchor: Anchor::acf("x", b"", vec![]),
            change: json!({}),
            author: "user:x".into(),
            created: String::new(),
        };
        let ev = |id: &str, kind: &str, author: &str, parents: &[&str]| Event {
            id: id.into(),
            kind: kind.into(),
            author: author.into(),
            at: String::new(),
            revision: "d".into(),
            parents: parents.iter().map(|p| (*p).to_owned()).collect(),
            text: None,
            operation: None,
        };
        let mut p = Proposal {
            id: "p".into(),
            author: "user:x".into(),
            created: String::new(),
            revisions: vec![rev("d")],
            events: vec![],
            about: vec![],
            realizes: None,
            depends: vec![],
        };
        assert_eq!(
            (p.state().lifecycle, p.state().discussion),
            ("pending", "unanswered")
        );
        p.events.push(ev("e1", "comment", "claude-opus-5-5", &[]));
        assert_eq!(p.state().discussion, "answered");
        p.events
            .push(ev("e2", "accept", "claude-opus-5-5", &["e1"]));
        p.events.push(ev("e3", "apply", "user:x", &["e2"]));
        let s = p.state();
        assert_eq!((s.lifecycle, s.discussion), ("applied", "accepted"));
        assert!(s.conflicts.is_empty());
        // Another branch declined it concurrently (after e1 only): a conflict, never "latest wins".
        p.events
            .push(ev("e4", "decline", "claude-opus-5-5", &["e1"]));
        let s = p.state();
        assert_eq!(s.lifecycle, "applied", "a historical application stands");
        assert!(!s.conflicts.is_empty(), "{s:?}");
    }

    #[test]
    fn propose_comment_apply_and_admission_end_to_end() {
        let (dir, w) = ws("flow");
        let file = dir.join("src/lib.rs");
        std::fs::write(&file, "pub fn run() {\n    old();\n}\n").unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let s = text.find("old();").unwrap();
        let sessions = Sessions::new();
        let fid = w.acf_identity(&file);
        let anchor = Anchor::code(&fid, &text, s, s + 6).unwrap();
        let (id, rev) = propose(
            &sessions,
            &w,
            Actor::User,
            "user:pat",
            "code",
            anchor,
            json!({ "text": "new();" }),
            vec![],
            None,
        )
        .unwrap();
        let all = proposals(&sessions, &w).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].state().lifecycle, "pending");
        // The real file is untouched by a proposal.
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        // An AI's write over the proposal's span is refused until it names it.
        let edited = text.replace("old();", "other();");
        let e = admit(&all, &fid, &text, &edited, &[], None).unwrap_err();
        assert!(
            e.contains("influence.unconsidered") && e.contains(&id),
            "{e}"
        );
        let c = Consideration {
            proposal: id.clone(),
            revision: rev.clone(),
            decision: "declined".into(),
        };
        assert!(admit(&all, &fid, &text, &edited, std::slice::from_ref(&c), None).is_ok());
        // A consideration of another revision does not cover this one.
        let stale = Consideration {
            revision: "x".into(),
            ..c.clone()
        };
        assert!(admit(&all, &fid, &text, &edited, &[stale], None).is_err());
        // A write elsewhere in the file needs nothing.
        let elsewhere = format!("{text}// tail\n");
        assert!(admit(&all, &fid, &text, &elsewhere, &[], None).is_ok());
        // The AI comments; the person applies.
        record(
            &sessions,
            &w,
            Actor::Call("influence:comment".into()),
            &id,
            "comment",
            "claude-opus-5-5",
            Some("fine"),
            None,
        )
        .unwrap();
        let applied = apply_code(&sessions, &w, Actor::User, &id, &rev, "user:pat", &[]).unwrap();
        assert!(applied.event.is_some(), "{applied:?}");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "pub fn run() {\n    new();\n}\n"
        );
        let p = proposals(&sessions, &w).unwrap().remove(0);
        assert_eq!(
            (p.state().lifecycle, p.state().discussion),
            ("applied", "answered")
        );
        // Applying twice is refused.
        assert!(apply_code(&sessions, &w, Actor::User, &id, &rev, "user:pat", &[]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_interrupted_apply_is_recovered_by_what_the_target_holds() {
        let (dir, w) = ws("recover");
        let file = dir.join("src/a.rs");
        std::fs::write(&file, "a\nb\nc\n").unwrap();
        let sessions = Sessions::new();
        let text = std::fs::read_to_string(&file).unwrap();
        let anchor = Anchor::code(&w.acf_identity(&file), &text, 2, 3).unwrap();
        let (id, rev) = propose(
            &sessions,
            &w,
            Actor::User,
            "user:pat",
            "code",
            anchor,
            json!({ "text": "B" }),
            vec![],
            None,
        )
        .unwrap();
        // A crash after the target was written and before the event: committed on recovery.
        let opdir = operations_dir(&w).unwrap();
        let op = Operation {
            id: "op-test".into(),
            proposal: id.clone(),
            revision: rev,
            target: file.clone(),
            before: digest(text.as_bytes()),
            after: digest(b"a\nB\nc\n"),
            semantic: None,
            approved_by: "user:pat".into(),
            state: "prepared".into(),
        };
        write_record(&opdir, &op).unwrap();
        std::fs::write(&file, "a\nB\nc\n").unwrap();
        let r = recover(&sessions, &w, Actor::User).unwrap();
        assert_eq!(r[0].outcome, "committed");
        assert_eq!(
            proposals(&sessions, &w).unwrap()[0].state().lifecycle,
            "applied"
        );
        // Run again: nothing is applied twice.
        assert!(recover(&sessions, &w, Actor::User).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pseudo_code_and_other_authors_revisions_are_refused() {
        let (dir, w) = ws("refuse");
        std::fs::write(dir.join("src/p.rs"), "x\n").unwrap();
        let sessions = Sessions::new();
        let a = Anchor::code("src/p.rs", "x\n", 0, 1).unwrap();
        let (id, rev) = propose(
            &sessions,
            &w,
            Actor::User,
            "user:pat",
            "pseudo",
            a.clone(),
            json!({ "text": "do the thing" }),
            vec![],
            None,
        )
        .unwrap();
        assert!(
            apply_code(&sessions, &w, Actor::User, &id, &rev, "user:pat", &[])
                .unwrap_err()
                .contains("pseudo")
        );
        assert!(revise(
            &sessions,
            &w,
            Actor::User,
            &id,
            "user:sam",
            a.clone(),
            json!({ "text": "y" })
        )
        .unwrap_err()
        .contains("proposal of its own"));
        let r2 = revise(
            &sessions,
            &w,
            Actor::User,
            &id,
            "user:pat",
            a,
            json!({ "text": "do it better" }),
        )
        .unwrap();
        assert_ne!(r2, rev);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

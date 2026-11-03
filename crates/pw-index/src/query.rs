//! Bounded reads of one pinned fact generation (ADR 0021 decisions 5 and 7): entities,
//! references and build units, filtered, paged by a cursor bound to the generation, and
//! capped inside the scan (rows, bytes, records scanned, time), never only on output.
//!
//! Every page names its generation, coverage, consumed budget and unknowns. An empty answer
//! over incomplete coverage says so: absence is only evidence when every root was indexed.

use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};

use crate::generations::Coverage;
use crate::Facts;

/// What a read may consume.
#[derive(Debug, Clone)]
pub struct Budget {
    pub rows: usize,
    pub bytes: usize,
    pub scanned: usize,
    pub time: Duration,
}

/// The most any read may ask for.
pub const MAX_ROWS: usize = 10_000;
pub const MAX_BYTES: usize = 4 << 20;
pub const MAX_SCANNED: usize = 2_000_000;

impl Default for Budget {
    fn default() -> Self {
        Budget {
            rows: 200,
            bytes: 1 << 20,
            scanned: MAX_SCANNED,
            time: Duration::from_secs(5),
        }
    }
}

impl Budget {
    /// `rows` rows (clamped to [`MAX_ROWS`]), the other bounds at their defaults.
    pub fn rows(rows: usize) -> Budget {
        Budget {
            rows: rows.clamp(1, MAX_ROWS),
            ..Budget::default()
        }
    }
}

/// Which facts to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Entities,
    References,
    Units,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Entities => "entities",
            Kind::References => "references",
            Kind::Units => "units",
        }
    }
}

/// Filters; every one given must match.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Qualified path prefix (`pw_core::acf`): an entity's path, a reference's caller, a unit's
    /// package.
    pub path: Option<String>,
    /// Exact (qualified) file.
    pub file: Option<String>,
    /// Inclusive line range within `file`: entities overlapping it, references on it.
    pub lines: Option<(u32, u32)>,
    /// Entity or reference kind (`fn`, `call`).
    pub kind: Option<String>,
    /// An entity's crate.
    pub krate: Option<String>,
    /// A reference's resolved target prefix.
    pub to: Option<String>,
}

/// Where a page stops: the generation, the kind, the filter's digest and the offset (the next
/// record to scan, so a later page never rescans earlier ones).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    pub generation: u64,
    pub kind: String,
    pub filter: String,
    pub offset: usize,
}

impl Cursor {
    pub fn text(&self) -> String {
        format!(
            "g{}:{}:{}:{}",
            self.generation, self.kind, self.filter, self.offset
        )
    }

    pub fn parse(t: &str) -> Result<Cursor, String> {
        let bad = || format!("`{t}` is not a facts cursor");
        let mut it = t.splitn(4, ':');
        let generation = it
            .next()
            .and_then(|g| g.strip_prefix('g'))
            .and_then(|g| g.parse().ok())
            .ok_or_else(bad)?;
        let kind = it.next().ok_or_else(bad)?.to_owned();
        let filter = it.next().ok_or_else(bad)?.to_owned();
        let offset = it.next().and_then(|o| o.parse().ok()).ok_or_else(bad)?;
        Ok(Cursor {
            generation,
            kind,
            filter,
            offset,
        })
    }
}

impl Filter {
    /// A short digest naming this filter, so a cursor is refused for another query.
    pub fn digest(&self) -> String {
        let t = format!("{self:?}");
        crate::generations::digest(t.as_bytes())[..12].to_owned()
    }

    fn path_ok(&self, p: Option<&str>) -> bool {
        self.path
            .as_deref()
            .is_none_or(|w| p.is_some_and(|p| p == w || p.starts_with(&format!("{w}::"))))
    }

    fn file_ok(&self, f: &str) -> bool {
        self.file.as_deref().is_none_or(|w| w == f)
    }
}

/// How much a read consumed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Consumed {
    pub rows: usize,
    pub bytes: usize,
    pub scanned: usize,
    pub ms: u64,
}

/// One page of a read.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub generation: u64,
    pub kind: String,
    pub rows: Vec<Value>,
    /// The cursor for the next page, when there is more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// Which bound stopped the read early (`rows`, `bytes`, `scanned`, `time`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated: Option<String>,
    pub consumed: Consumed,
    pub coverage: Coverage,
    pub unknowns: Vec<String>,
}

/// Read one page of `kind` from `facts` (generation `generation` with `coverage`), from
/// `offset`, within `budget`.
pub fn read(
    facts: &Facts,
    generation: u64,
    coverage: &Coverage,
    kind: Kind,
    filter: &Filter,
    offset: usize,
    budget: &Budget,
) -> Page {
    let started = Instant::now();
    let mut c = Consumed::default();
    let mut rows = Vec::new();
    let mut truncated = None;
    let mut next_at = None;
    let total = match kind {
        Kind::Entities => facts.entities.len(),
        Kind::References => facts.references.len(),
        Kind::Units => facts.units.len(),
    };
    for i in offset.min(total)..total {
        if c.scanned >= budget.scanned.min(MAX_SCANNED) {
            truncated = Some("scanned".to_owned());
            next_at = Some(i);
            break;
        }
        if started.elapsed() > budget.time {
            truncated = Some("time".to_owned());
            next_at = Some(i);
            break;
        }
        c.scanned += 1;
        let row = match kind {
            Kind::Entities => {
                let e = &facts.entities[i];
                let ok = filter.path_ok(Some(&e.path))
                    && filter.file_ok(&e.file)
                    && filter.kind.as_deref().is_none_or(|k| k == e.kind)
                    && filter.krate.as_deref().is_none_or(|k| k == e.krate)
                    && filter
                        .lines
                        .is_none_or(|(a, b)| e.span.start_line <= b && e.span.end_line >= a);
                ok.then(|| serde_json::to_value(e).unwrap_or(Value::Null))
            }
            Kind::References => {
                let r = &facts.references[i];
                let ok = filter.path_ok(r.from.as_deref())
                    && filter.file_ok(&r.file)
                    && filter.kind.as_deref().is_none_or(|k| k == r.kind)
                    && filter.lines.is_none_or(|(a, b)| r.line >= a && r.line <= b)
                    && filter.to.as_deref().is_none_or(|t| {
                        r.resolved
                            .as_deref()
                            .is_some_and(|x| x == t || x.starts_with(&format!("{t}::")))
                    });
                ok.then(|| serde_json::to_value(r).unwrap_or(Value::Null))
            }
            Kind::Units => {
                let u = &facts.units[i];
                let pkg = u.package.replace('-', "_");
                let ok = filter
                    .path
                    .as_deref()
                    .is_none_or(|p| p == pkg || p == u.package)
                    && filter.file.as_deref().is_none_or(|f| f == u.manifest);
                ok.then(|| serde_json::to_value(u).unwrap_or(Value::Null))
            }
        };
        let Some(row) = row else { continue };
        let size = row.to_string().len();
        if rows.len() >= budget.rows.min(MAX_ROWS) {
            truncated = Some("rows".to_owned());
            next_at = Some(i);
            break;
        }
        if c.bytes + size > budget.bytes.min(MAX_BYTES) && !rows.is_empty() {
            truncated = Some("bytes".to_owned());
            next_at = Some(i);
            break;
        }
        c.bytes += size;
        rows.push(row);
    }
    c.rows = rows.len();
    c.ms = started.elapsed().as_millis() as u64;
    let mut unknowns: Vec<String> = Vec::new();
    if !coverage.complete {
        let missing: Vec<&str> = coverage
            .roots
            .iter()
            .filter(|r| !r.indexed || !r.problems.is_empty())
            .map(|r| {
                if r.prefix.is_empty() {
                    "the home root"
                } else {
                    r.prefix.as_str()
                }
            })
            .collect();
        unknowns.push(format!(
            "coverage is incomplete ({}): an absent {} is not evidence of absence",
            missing.join(", "),
            kind.name()
        ));
    }
    if kind == Kind::References {
        let unresolved = facts
            .references
            .iter()
            .filter(|r| r.resolved.is_none())
            .count();
        if unresolved > 0 && filter.to.is_some() {
            unknowns.push(format!(
                "{unresolved} reference(s) in this generation are unresolved and never match `to`"
            ));
        }
    }
    unknowns.extend(facts.problems.iter().take(20).cloned());
    let next = next_at.map(|o| {
        Cursor {
            generation,
            kind: kind.name().to_owned(),
            filter: filter.digest(),
            offset: o,
        }
        .text()
    });
    Page {
        generation,
        kind: kind.name().to_owned(),
        rows,
        next,
        truncated,
        consumed: c,
        coverage: coverage.clone(),
        unknowns,
    }
}

/// A page as the JSON a registered function answers.
pub fn page_json(p: &Page) -> Value {
    serde_json::to_value(p).unwrap_or_else(|e| json!({ "error": e.to_string() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Entity, Span};

    fn facts(n: usize) -> Facts {
        Facts {
            entities: (0..n)
                .map(|i| Entity {
                    file: format!("src/f{}.rs", i % 3),
                    krate: "k".into(),
                    path: format!("k::m{}::f{i}", i % 2),
                    name: format!("f{i}"),
                    kind: "fn".into(),
                    span: Span {
                        start_line: i as u32 * 10 + 1,
                        end_line: i as u32 * 10 + 5,
                        start_byte: 0,
                        end_byte: 1,
                    },
                    fingerprint: String::new(),
                    signature: None,
                    public: true,
                    target: None,
                })
                .collect(),
            ..Facts::default()
        }
    }

    fn complete() -> Coverage {
        Coverage {
            complete: true,
            ..Coverage::default()
        }
    }

    #[test]
    fn pages_follow_a_cursor_to_the_end_and_never_repeat() {
        let f = facts(25);
        let filter = Filter {
            path: Some("k::m0".into()),
            ..Filter::default()
        };
        let mut seen = Vec::new();
        let mut offset = 0;
        loop {
            let p = read(
                &f,
                7,
                &complete(),
                Kind::Entities,
                &filter,
                offset,
                &Budget::rows(5),
            );
            seen.extend(
                p.rows
                    .iter()
                    .map(|r| r["path"].as_str().unwrap().to_owned()),
            );
            match p.next {
                Some(n) => {
                    let c = Cursor::parse(&n).unwrap();
                    assert_eq!(
                        (c.generation, c.filter.as_str()),
                        (7, filter.digest().as_str())
                    );
                    assert_eq!(p.truncated.as_deref(), Some("rows"));
                    offset = c.offset;
                }
                None => break,
            }
        }
        assert_eq!(seen.len(), 13);
        let mut d = seen.clone();
        d.dedup();
        assert_eq!(d, seen);
    }

    #[test]
    fn budgets_stop_inside_the_scan() {
        let f = facts(1000);
        let b = Budget {
            scanned: 100,
            ..Budget::rows(MAX_ROWS)
        };
        let p = read(
            &f,
            1,
            &complete(),
            Kind::Entities,
            &Filter::default(),
            0,
            &b,
        );
        assert_eq!(p.consumed.scanned, 100);
        assert_eq!(p.truncated.as_deref(), Some("scanned"));
        assert!(p.next.is_some());
        let b = Budget {
            bytes: 2000,
            ..Budget::rows(MAX_ROWS)
        };
        let p = read(
            &f,
            1,
            &complete(),
            Kind::Entities,
            &Filter::default(),
            0,
            &b,
        );
        assert!(p.consumed.bytes <= 2000);
        assert_eq!(p.truncated.as_deref(), Some("bytes"));
    }

    #[test]
    fn a_file_range_and_incomplete_coverage_are_honest() {
        let f = facts(10);
        let filter = Filter {
            file: Some("src/f0.rs".into()),
            lines: Some((25, 35)),
            ..Filter::default()
        };
        let p = read(
            &f,
            1,
            &complete(),
            Kind::Entities,
            &filter,
            0,
            &Budget::default(),
        );
        let names: Vec<&str> = p.rows.iter().map(|r| r["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["f3"]);
        assert!(p.unknowns.is_empty());
        let mut partial = complete();
        partial.complete = false;
        partial.roots.push(crate::generations::RootCoverage {
            prefix: "plugins:".into(),
            indexed: false,
            files: 3,
            problems: vec![],
        });
        let none = Filter {
            path: Some("nothing".into()),
            ..Filter::default()
        };
        let p = read(
            &f,
            1,
            &partial,
            Kind::Entities,
            &none,
            0,
            &Budget::default(),
        );
        assert!(p.rows.is_empty());
        assert!(
            p.unknowns[0].contains("not evidence of absence"),
            "{:?}",
            p.unknowns
        );
    }
}

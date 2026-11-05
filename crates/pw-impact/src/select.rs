//! Test selection (`docs/design/cross-repo-testing.md`): from the items a change touches to the
//! Stitch Endpoints they reach and the tests that exercise each one.
//!
//! The crossings come from the membership's calls, not from the paths of [`crate::reach`]: a walk
//! keeps one path to each item, so a Stitch crossed only by a second path to it would be lost.
//! **A crossing with no Stitch, or one `check` holds to an Endpoint (`needs_endpoint`) with none,
//! is an error in the ACF** ([`Missing`]): Stitches are the whole map of what crosses, so it's never
//! a gap in coverage. Reach runs through callers: what a reached caller also calls isn't reached.
//!
//! A test is an item the pack marks `code.test` that calls its way to the Endpoint. The syntax tier
//! resolves neither a glob-imported name nor a method, which is how most tests in a module reach
//! the code above them, so a test in the item's crate with an unresolved reference spelling its
//! name counts too, marked [`TestRef::by_name`]: such a test is run, and it's a likely cover, not a
//! proved one. [`EndpointReach::dynamic`] says when finding none means nothing.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use pw_index::class;
use pw_isolate::code::needs_endpoint;
use schemars::JsonSchema;
use serde::Serialize;

use crate::{callers_index, walk, Input};

/// Which way a change reaches a Stitch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    /// The Endpoint is reached: its callers feel the change.
    Inbound,
    /// Changed code calls the Endpoint: the change is on the calling side.
    Outbound,
}

/// A test that calls its way to an Endpoint.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TestRef {
    /// Its qualified path.
    pub path: String,
    /// The path without its crate: what a test runner calls it.
    pub name: String,
    /// Its file, qualified by root when it isn't in the home root.
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    /// Found by name: an unresolved reference in its crate spells the item, nothing proves it's
    /// the same one.
    pub by_name: bool,
}

/// One Endpoint of a Stitch, as a change reaches it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EndpointReach {
    pub stitch: String,
    pub endpoint: String,
    pub symbol: String,
    pub consumer: String,
    pub provider: String,
    pub direction: Direction,
    pub tests: Vec<TestRef>,
    /// It's called through a receiver or a trait, so the tests found can be too few: none found
    /// says nothing.
    pub dynamic: bool,
}

/// A crossing the ACF doesn't declare: an error, whatever else a selection finds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Missing {
    pub from: String,
    pub to: String,
    pub consumer: String,
    pub provider: String,
    pub file: String,
    pub line: u32,
    pub kind: String,
    /// What's missing: `stitch` (nothing joins the two Systems) or `endpoint`.
    pub needs: String,
}

/// What a change reaches across Stitches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    pub endpoints: Vec<EndpointReach>,
    pub missing: Vec<Missing>,
    /// A bound cut a walk: there may be more of everything here.
    pub truncated: bool,
}

/// The Stitch Endpoints `start` items reach and the tests of each, bounded per walk.
pub fn select(input: &Input, start: &[String], max_depth: u32, max_items: usize) -> Selection {
    let m = input.membership;
    let callers = callers_index(input.facts);
    let (items, mut truncated) = walk(input, &callers, start, max_depth, max_items);
    let changed: BTreeSet<&str> = start.iter().map(String::as_str).collect();
    let reached: BTreeSet<&str> = changed
        .iter()
        .copied()
        .chain(items.iter().map(|(i, _, _)| i.as_str()))
        .collect();

    let named = named_by_tests(input);
    let mut tests_from: HashMap<&str, Vec<TestRef>> = HashMap::new();
    let mut rows: BTreeMap<(String, String, String, Direction), EndpointReach> = BTreeMap::new();
    let mut missing = Vec::new();
    for c in &m.calls {
        let direction = if reached.contains(c.to.as_str()) {
            Direction::Inbound
        } else if changed.contains(c.from.as_str()) {
            Direction::Outbound
        } else {
            continue;
        };
        let (Some(stitch), Some(endpoint)) = (&c.stitch, &c.endpoint) else {
            if c.declared_by.is_empty() || needs_endpoint(c) {
                missing.push(Missing {
                    from: c.from.clone(),
                    to: c.to.clone(),
                    consumer: c.consumer.clone(),
                    provider: c.provider.clone(),
                    file: c.file.clone(),
                    line: c.line,
                    kind: c.kind.clone(),
                    needs: if c.declared_by.is_empty() {
                        "stitch".into()
                    } else {
                        "endpoint".into()
                    },
                });
            }
            continue;
        };
        // What a test must reach: the Endpoint, or the changed caller on its way there.
        let from = match direction {
            Direction::Inbound => c.to.as_str(),
            Direction::Outbound => c.from.as_str(),
        };
        let tests = tests_from.entry(from).or_insert_with(|| {
            let (found, cut) = tests_of(input, &callers, &named, from, max_depth, max_items);
            truncated |= cut;
            found
        });
        let row = rows
            .entry((
                stitch.clone(),
                endpoint.clone(),
                c.consumer.clone(),
                direction,
            ))
            .or_insert_with(|| EndpointReach {
                stitch: stitch.clone(),
                endpoint: endpoint.clone(),
                symbol: c.to.clone(),
                consumer: c.consumer.clone(),
                provider: c.provider.clone(),
                direction,
                tests: vec![],
                dynamic: is_dynamic(input, &c.to),
            });
        row.tests.extend(tests.iter().cloned());
    }
    let mut endpoints: Vec<EndpointReach> = rows.into_values().collect();
    for e in &mut endpoints {
        // Proved before named, so a test found both ways stays proved.
        e.tests.sort_by_key(|t| (t.path.clone(), t.by_name));
        e.tests.dedup_by(|a, b| a.path == b.path);
    }
    Selection {
        endpoints,
        missing,
        truncated,
    }
}

fn is_dynamic(input: &Input, item: &str) -> bool {
    input
        .facts
        .entity(item)
        .is_some_and(|e| e.is(class::METHOD) || e.is(class::INTERFACE))
}

/// The last segment of a path or a method as written (`a::b`, `.b`).
fn last_segment(text: &str) -> &str {
    text.rsplit("::")
        .next()
        .unwrap_or(text)
        .trim_start_matches('.')
}

/// The crate a qualified path is in.
fn crate_of(path: &str) -> &str {
    path.split("::").next().unwrap_or(path)
}

/// Tests by the names their unresolved references spell: `(crate, name)` to test paths.
fn named_by_tests<'a>(input: &'a Input) -> BTreeMap<(&'a str, &'a str), BTreeSet<&'a str>> {
    let mut out: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
    for r in input.facts.references.iter() {
        let Some(from) = r
            .from
            .as_deref()
            .filter(|_| r.resolved.is_none() && r.kind != "use")
        else {
            continue;
        };
        if input.facts.entity(from).is_some_and(|e| e.is(class::TEST)) {
            out.entry((crate_of(from), last_segment(&r.text)))
                .or_default()
                .insert(from);
        }
    }
    out
}

/// The tests that call their way to `item`, and whether a bound cut the walk.
fn tests_of(
    input: &Input,
    callers: &BTreeMap<String, Vec<String>>,
    named: &BTreeMap<(&str, &str), BTreeSet<&str>>,
    item: &str,
    max_depth: u32,
    max_items: usize,
) -> (Vec<TestRef>, bool) {
    let start = [item.to_owned()];
    let (items, cut) = walk(input, callers, &start, max_depth, max_items);
    let walked: Vec<&str> = items
        .iter()
        .map(|(i, _, _)| i.as_str())
        .chain([item])
        .collect();
    let test_ref = |path: &str, by_name: bool| {
        let e = input.facts.entity(path).filter(|e| e.is(class::TEST))?;
        Some(TestRef {
            path: e.path.clone(),
            name: e
                .path
                .split_once("::")
                .map_or_else(|| e.path.clone(), |(_, rest)| rest.to_owned()),
            file: e.file.clone(),
            system: input.membership.entity_owner.get(&e.path).cloned(),
            by_name,
        })
    };
    let proved = walked.iter().filter_map(|p| test_ref(p, false));
    let spelled = walked
        .iter()
        .filter_map(|p| named.get(&(crate_of(p), last_segment(p))))
        .flatten()
        .filter_map(|p| test_ref(p, true));
    (proved.chain(spelled).collect(), cut)
}

//! What a plugin says it needs (ADR 0032, Plugins Plus's `KitInfo`), and the pass that turns that
//! into a load order: conflicts, then masters, then positions. It runs before anything loads, so
//! it is pure: every plugin's answer goes in, and what loads, in what order, comes out.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use pw_core::registry::Diagnostic;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::diag;

/// `major.minor.patch`, compared field by field, so 1.1.0 is newer than 1.0.200.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct PluginVersion {
    pub major: u16,
    pub minor: u8,
    pub patch: u8,
}

impl PluginVersion {
    pub const fn new(major: u16, minor: u8, patch: u8) -> PluginVersion {
        PluginVersion {
            major,
            minor,
            patch,
        }
    }

    /// `major.minor.patch`, each fitting its field; `None` for anything else.
    pub fn parse(s: &str) -> Option<PluginVersion> {
        let mut parts = s.split('.');
        let v = PluginVersion {
            major: parts.next()?.parse().ok()?,
            minor: parts.next()?.parse().ok()?,
            patch: parts.next()?.parse().ok()?,
        };
        parts.next().is_none().then_some(v)
    }
}

impl fmt::Display for PluginVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl Serialize for PluginVersion {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for PluginVersion {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        PluginVersion::parse(&s)
            .ok_or_else(|| serde::de::Error::custom(format!("`{s}` isn't major.minor.patch")))
    }
}

/// A plugin another one requires, at this version or newer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginMaster {
    pub id: String,
    #[schemars(with = "String")]
    pub min_version: PluginVersion,
}

/// What a plugin needs of the others. A plugin with a query passes this in its `PluginInfo`, and
/// any other puts it in its manifest's `info`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginLinks {
    /// Required plugins. One missing, or older than its minimum, keeps this plugin out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub masters: Vec<PluginMaster>,
    /// Plugins it can't run beside, at any version.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<String>,
    /// Order only: a plugin named here that isn't installed is ignored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub load_after: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub load_before: Vec<String>,
}

/// One plugin going into the pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub version: PluginVersion,
    pub links: PluginLinks,
    /// A native plugin waiting for consent: it has no info yet, and nothing that needs it can run.
    pub waiting: bool,
}

/// What the pass decided.
#[derive(Debug, Default)]
pub struct Resolved {
    /// What loads, in order.
    pub order: Vec<String>,
    /// Whether that isn't the order that came in, leaving out what stayed out.
    pub corrected: bool,
    pub left_out: BTreeSet<String>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Conflicts, then masters, then positions. `built_in` is what's always there. A plugin left out
/// is gone for everything that named it, so the checks run again until nothing changes.
pub fn resolve(candidates: &[Candidate], built_in: &[(String, PluginVersion)]) -> Resolved {
    let mut r = Resolved::default();
    let by_id: BTreeMap<&str, &Candidate> = candidates.iter().map(|c| (c.id.as_str(), c)).collect();
    let built_in: BTreeMap<&str, PluginVersion> =
        built_in.iter().map(|(id, v)| (id.as_str(), *v)).collect();
    while let Some((id, rule, message)) = refused(candidates, &by_id, &built_in, &r.left_out) {
        r.diagnostics.push(diag(rule, &id, message));
        r.left_out.insert(id);
    }
    let active: Vec<&Candidate> = (candidates.iter())
        .filter(|c| !r.left_out.contains(&c.id))
        .collect();
    let (order, warnings) = positions(&active);
    r.diagnostics.extend(warnings);
    r.corrected = active.iter().map(|c| &c.id).ne(order.iter());
    r.order = order;
    r
}

/// The next plugin to leave out, and why: every conflict comes before any master, as Plugins
/// Plus's pass does.
fn refused(
    candidates: &[Candidate],
    by_id: &BTreeMap<&str, &Candidate>,
    built_in: &BTreeMap<&str, PluginVersion>,
    out: &BTreeSet<String>,
) -> Option<(String, &'static str, String)> {
    let active = || candidates.iter().filter(|c| !out.contains(&c.id));
    let here = |id: &str| by_id.get(id).copied().filter(|c| !out.contains(&c.id));
    for c in active() {
        let named = c.links.conflicts.iter().find(|x| here(x).is_some());
        if let Some(x) = named {
            return Some((
                c.id.clone(),
                "plugin.conflict",
                format!("it conflicts with `{x}`, so it stays out"),
            ));
        }
    }
    for c in active() {
        for m in &c.links.masters {
            let found = built_in
                .get(m.id.as_str())
                .copied()
                .map(|v| (v, false))
                .or_else(|| here(&m.id).map(|x| (x.version, x.waiting)));
            let say = |rule, text: String| Some((c.id.clone(), rule, text));
            match found {
                None => {
                    return say(
                        "plugin.master-missing",
                        format!("it requires `{}`, which isn't installed", m.id),
                    )
                }
                Some((_, true)) => {
                    return say(
                        "plugin.master-waiting",
                        format!("it requires `{}`, which is waiting for consent", m.id),
                    )
                }
                Some((v, _)) if v < m.min_version => {
                    return say(
                        "plugin.master-version",
                        format!(
                            "it requires `{}` {} or newer, and has {v}",
                            m.id, m.min_version
                        ),
                    )
                }
                Some(_) => {}
            }
        }
    }
    // A cycle has no first plugin to load, so everything in it stays out.
    active().find(|c| reaches(c, &c.id, &here)).map(|c| {
        (
            c.id.clone(),
            "plugin.master-cycle",
            "its masters come back to it, so it stays out".to_owned(),
        )
    })
}

/// Whether `from`'s masters lead to `to`.
fn reaches<'a>(
    from: &'a Candidate,
    to: &str,
    here: &impl Fn(&str) -> Option<&'a Candidate>,
) -> bool {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut stack = vec![from];
    while let Some(c) = stack.pop() {
        for m in &c.links.masters {
            if m.id == to {
                return true;
            }
            if seen.insert(m.id.as_str()) {
                stack.extend(here(&m.id));
            }
        }
    }
    false
}

/// A stable order: each plugin as early as what must come first allows, so nothing moves without
/// a reason. Masters always hold; a load hint in a cycle gives way, with a warning.
fn positions(active: &[&Candidate]) -> (Vec<String>, Vec<Diagnostic>) {
    let here: BTreeSet<&str> = active.iter().map(|c| c.id.as_str()).collect();
    let mut hard: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut soft: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for c in active {
        let id = c.id.as_str();
        for m in c
            .links
            .masters
            .iter()
            .filter(|m| here.contains(m.id.as_str()))
        {
            hard.entry(id).or_default().insert(&m.id);
        }
        for x in c
            .links
            .load_after
            .iter()
            .filter(|x| here.contains(x.as_str()))
        {
            soft.entry(id).or_default().insert(x);
        }
        for x in c
            .links
            .load_before
            .iter()
            .filter(|x| here.contains(x.as_str()))
        {
            soft.entry(x).or_default().insert(id);
        }
    }
    let mut left: Vec<&str> = active.iter().map(|c| c.id.as_str()).collect();
    let mut order = Vec::with_capacity(left.len());
    let mut warnings = Vec::new();
    while !left.is_empty() {
        let waits = |map: &BTreeMap<&str, BTreeSet<&str>>, id: &str| {
            map.get(id)
                .is_some_and(|s| s.iter().any(|x| left.contains(x)))
        };
        let ready = left
            .iter()
            .position(|id| !waits(&hard, id) && !waits(&soft, id));
        let at = ready.unwrap_or_else(|| {
            // Only hints can be stuck: master cycles are already out.
            let at = left.iter().position(|id| !waits(&hard, id)).unwrap_or(0);
            warnings.push(diag(
                "plugin.load-hint-cycle",
                left[at],
                "its load hints form a cycle, so they're ignored",
            ));
            at
        });
        order.push(left.remove(at).to_owned());
    }
    (order, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1: PluginVersion = PluginVersion::new(1, 0, 0);

    fn c(id: &str, links: PluginLinks) -> Candidate {
        Candidate {
            id: id.to_owned(),
            version: V1,
            links,
            waiting: false,
        }
    }

    fn masters(ids: &[&str]) -> PluginLinks {
        PluginLinks {
            masters: ids
                .iter()
                .map(|id| PluginMaster {
                    id: (*id).to_owned(),
                    min_version: V1,
                })
                .collect(),
            ..PluginLinks::default()
        }
    }

    fn rules(r: &Resolved) -> Vec<&str> {
        r.diagnostics.iter().map(|d| d.rule).collect()
    }

    #[test]
    fn versions_parse_exactly_and_compare_by_field() {
        assert_eq!(
            PluginVersion::parse("1.2.3"),
            Some(PluginVersion::new(1, 2, 3))
        );
        for bad in ["1", "1.2", "1.2.3.4", "1.256.0", "a.b.c", ""] {
            assert_eq!(PluginVersion::parse(bad), None, "{bad}");
        }
        // Plugins Plus packs these into one number, where 1.0.100 and 1.1.0 tie.
        assert!(PluginVersion::new(1, 1, 0) > PluginVersion::new(1, 0, 200));
    }

    #[test]
    fn a_master_loads_first_and_nothing_else_moves() {
        let r = resolve(
            &[
                c("a", masters(&["c"])),
                c("b", PluginLinks::default()),
                c("c", PluginLinks::default()),
            ],
            &[],
        );
        assert_eq!(r.order, ["b", "c", "a"]);
        assert!(r.corrected && r.diagnostics.is_empty());
        let r = resolve(
            &[c("a", PluginLinks::default()), c("b", masters(&["a"]))],
            &[],
        );
        assert!(!r.corrected);
    }

    #[test]
    fn a_missing_old_or_waiting_master_keeps_a_plugin_out_and_that_cascades() {
        let r = resolve(&[c("a", masters(&["gone"])), c("b", masters(&["a"]))], &[]);
        assert_eq!(
            rules(&r),
            ["plugin.master-missing", "plugin.master-missing"]
        );
        assert!(r.order.is_empty());

        let mut old = c("o", PluginLinks::default());
        old.version = PluginVersion::new(0, 9, 0);
        let r = resolve(&[old, c("a", masters(&["o"]))], &[]);
        assert_eq!(rules(&r), ["plugin.master-version"]);
        assert_eq!(r.order, ["o"]);

        let mut waiting = c("w", PluginLinks::default());
        waiting.waiting = true;
        let r = resolve(&[waiting, c("a", masters(&["w"]))], &[]);
        assert_eq!(rules(&r), ["plugin.master-waiting"]);

        let r = resolve(&[c("a", masters(&["code"]))], &[("code".to_owned(), V1)]);
        assert_eq!(r.order, ["a"], "a built-in is always there");
    }

    #[test]
    fn a_conflict_keeps_out_the_plugin_that_declares_it() {
        let links = PluginLinks {
            conflicts: vec!["b".into(), "gone".into()],
            ..PluginLinks::default()
        };
        let r = resolve(&[c("a", links), c("b", PluginLinks::default())], &[]);
        assert_eq!(rules(&r), ["plugin.conflict"]);
        assert_eq!(r.order, ["b"]);
    }

    #[test]
    fn masters_in_a_cycle_stay_out_where_plugins_plus_would_loop() {
        let r = resolve(
            &[
                c("a", masters(&["b"])),
                c("b", masters(&["a"])),
                c("x", PluginLinks::default()),
            ],
            &[],
        );
        assert_eq!(rules(&r)[0], "plugin.master-cycle");
        assert_eq!(r.order, ["x"]);
    }

    #[test]
    fn load_hints_order_plugins_and_a_cycle_of_them_gives_way() {
        let after = |x: &str| PluginLinks {
            load_after: vec![x.to_owned()],
            ..PluginLinks::default()
        };
        let before = PluginLinks {
            load_before: vec!["a".into()],
            ..PluginLinks::default()
        };
        let r = resolve(&[c("a", after("gone")), c("b", before)], &[]);
        assert_eq!(r.order, ["b", "a"]);
        let r = resolve(&[c("a", after("b")), c("b", after("a"))], &[]);
        assert_eq!(rules(&r), ["plugin.load-hint-cycle"]);
        assert_eq!(r.order.len(), 2);
    }
}

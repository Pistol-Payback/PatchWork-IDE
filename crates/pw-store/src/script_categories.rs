//! Script organization (Nif Kit `docs/contracts/script-organization.md`,
//! `scriptCategoryModel.ts`): the user's flat, ordered script categories, kept apart from the
//! preferences in the data folder's `script-categories.json`. It is presentation only: it
//! never changes what a script (a registered function, ADR 0017) does or may touch.
//!
//! A reference is a function's stable name (`patchwork:rebuild`), independent of category
//! titles. A reference may be in several categories, at most once in each; references to
//! functions no loaded plugin registers are kept (shown as unavailable). Uncategorized is
//! derived: the registered functions in no category. Pack groups are seeded once
//! ([`Categories::seed`]); a deleted category never comes back on its own.
//!
//! Bounded ([`MAX_CATEGORIES`], [`MAX_MEMBERSHIPS`], [`MAX_FILE_BYTES`]); writes compare the
//! committed revision, so a stale window's change is refused rather than lost.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The record inside the data folder.
pub const FILE: &str = "script-categories.json";
pub const VERSION: u32 = 1;
pub const MAX_CATEGORIES: usize = 256;
/// Category memberships in all, across categories.
pub const MAX_MEMBERSHIPS: usize = 20_000;
pub const MAX_TITLE: usize = 256;
pub const MAX_REFERENCE: usize = 256;
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Category {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub scripts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Categories {
    pub version: u32,
    /// Bumped by every committed write.
    pub revision: u64,
    /// Pack groups were seeded once; later scripts start Uncategorized.
    pub initialized: bool,
    pub categories: Vec<Category>,
}

impl Default for Categories {
    fn default() -> Self {
        Categories {
            version: VERSION,
            revision: 0,
            initialized: false,
            categories: vec![],
        }
    }
}

/// A function name usable as a reference: `<plugin>:<name>`, no spaces or control characters.
pub fn valid_reference(r: &str) -> bool {
    r.len() <= MAX_REFERENCE
        && r.split_once(':')
            .is_some_and(|(p, n)| !p.is_empty() && !n.is_empty())
        && !r.chars().any(|c| c.is_whitespace() || c.is_control())
}

impl Categories {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err(format!(
                "script categories version {} (expected {VERSION})",
                self.version
            ));
        }
        if self.categories.len() > MAX_CATEGORIES {
            return Err(format!("at most {MAX_CATEGORIES} script categories"));
        }
        let members: usize = self.categories.iter().map(|c| c.scripts.len()).sum();
        if members > MAX_MEMBERSHIPS {
            return Err(format!(
                "at most {MAX_MEMBERSHIPS} script memberships in all"
            ));
        }
        let mut ids = std::collections::BTreeSet::new();
        for c in &self.categories {
            if c.id.is_empty() || c.id.len() > MAX_TITLE || !ids.insert(c.id.as_str()) {
                return Err(format!(
                    "category id `{}` is empty, too long or repeated",
                    c.id
                ));
            }
            let t = c.title.trim();
            if t.is_empty() || c.title.len() > MAX_TITLE || t != c.title {
                return Err(format!(
                    "category title `{}` must be 1 to {MAX_TITLE} bytes, trimmed",
                    c.title
                ));
            }
            let mut seen = std::collections::BTreeSet::new();
            for r in &c.scripts {
                if !valid_reference(r) || !seen.insert(r.as_str()) {
                    return Err(format!("`{r}` in `{}` is malformed or repeated", c.title));
                }
            }
        }
        Ok(())
    }

    /// How many categories hold `reference`.
    pub fn memberships(&self, reference: &str) -> usize {
        self.categories
            .iter()
            .filter(|c| c.scripts.iter().any(|s| s == reference))
            .count()
    }

    /// The registered `functions` in no category, in their order.
    pub fn uncategorized<'a>(&self, functions: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
        functions
            .into_iter()
            .filter(|f| self.memberships(f) == 0)
            .collect()
    }

    fn next_id(&self) -> String {
        let n = self
            .categories
            .iter()
            .filter_map(|c| c.id.strip_prefix("cat-")?.parse::<u64>().ok())
            .max()
            .map_or(1, |n| n + 1);
        format!("cat-{n}")
    }

    fn checked(mut self) -> Result<Categories, String> {
        self.categories.iter_mut().for_each(|c| {
            c.title = c.title.trim().to_owned();
        });
        self.validate()?;
        Ok(self)
    }

    /// A new, empty category at the end: the changed record and its id.
    pub fn create(&self, title: &str) -> Result<(Categories, String), String> {
        let id = self.next_id();
        let mut next = self.clone();
        next.categories.push(Category {
            id: id.clone(),
            title: title.to_owned(),
            scripts: vec![],
        });
        Ok((next.checked()?, id))
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<Categories, String> {
        let mut next = self.clone();
        next.categories
            .iter_mut()
            .find(|c| c.id == id)
            .ok_or_else(|| format!("no category `{id}`"))?
            .title = title.to_owned();
        next.checked()
    }

    /// Delete categories; their scripts stay wherever else they are (or become Uncategorized).
    pub fn delete(&self, ids: &[&str]) -> Categories {
        let mut next = self.clone();
        next.categories.retain(|c| !ids.contains(&c.id.as_str()));
        next
    }

    /// Move categories `ids` (in their current order) before or `after` `destination`
    /// (Nif Kit `reorderCategories`); a destination among them moves nothing.
    pub fn reorder(&self, ids: &[&str], destination: &str, after: bool) -> Categories {
        if ids.contains(&destination) {
            return self.clone();
        }
        let (moved, mut rest): (Vec<Category>, Vec<Category>) = self
            .categories
            .iter()
            .cloned()
            .partition(|c| ids.contains(&c.id.as_str()));
        let Some(i) = rest.iter().position(|c| c.id == destination) else {
            return self.clone();
        };
        let at = i + usize::from(after);
        rest.splice(at..at, moved);
        Categories {
            categories: rest,
            ..self.clone()
        }
    }

    /// Move category `id` by `delta` places (↑ / ↓).
    pub fn shift(&self, id: &str, delta: i64) -> Categories {
        let Some(i) = self.categories.iter().position(|c| c.id == id) else {
            return self.clone();
        };
        let j = (i as i64 + delta).clamp(0, self.categories.len() as i64 - 1) as usize;
        if i == j {
            return self.clone();
        }
        let dest = self.categories[j].id.clone();
        self.reorder(&[id], &dest, j > i)
    }

    /// Add `references` to `destination` (deduplicated); with `moving`, take each one out of
    /// `from` — the category its selected occurrence was in (Nif Kit `transferReferences`:
    /// every other membership survives).
    pub fn transfer(
        &self,
        references: &[&str],
        from: Option<&str>,
        destination: &str,
        moving: bool,
    ) -> Result<Categories, String> {
        if !self.categories.iter().any(|c| c.id == destination) {
            return Err("the destination category is unavailable".into());
        }
        let mut next = self.clone();
        for c in &mut next.categories {
            if c.id == destination {
                for r in references {
                    if !c.scripts.iter().any(|s| s == r) {
                        c.scripts.push((*r).to_owned());
                    }
                }
            } else if moving && Some(c.id.as_str()) == from {
                c.scripts.retain(|s| !references.contains(&s.as_str()));
            }
        }
        next.checked()
    }

    /// Take `references` out of category `id` only.
    pub fn remove(&self, id: &str, references: &[&str]) -> Categories {
        let mut next = self.clone();
        if let Some(c) = next.categories.iter_mut().find(|c| c.id == id) {
            c.scripts.retain(|s| !references.contains(&s.as_str()));
        }
        next
    }

    /// Create a category per group (a plugin's title → its functions) unless one with that
    /// title already holds all of them (Nif Kit's "Create categories…" for a pack). With
    /// `once`, nothing is added after the first seeding.
    pub fn seed(&self, groups: &[(String, Vec<String>)], once: bool) -> Result<Categories, String> {
        if once && self.initialized {
            return Ok(self.clone());
        }
        let mut next = self.clone();
        next.initialized = true;
        for (title, scripts) in groups {
            let present = next
                .categories
                .iter()
                .any(|c| c.title == *title && scripts.iter().all(|s| c.scripts.contains(s)));
            if !present && !scripts.is_empty() {
                let id = next.next_id();
                next.categories.push(Category {
                    id,
                    title: title.clone(),
                    scripts: scripts.clone(),
                });
            }
        }
        next.checked()
    }
}

/// The record in data folder `dir` (defaults when there is none), or why it cannot be used: a
/// malformed record is reported and never replaced by an edit.
pub fn load_from(dir: &Path) -> Result<Categories, String> {
    let file = dir.join(FILE);
    let len = match std::fs::metadata(&file) {
        Ok(m) => m.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Categories::default()),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    if len > MAX_FILE_BYTES {
        return Err(format!(
            "{}: {len} bytes exceeds the {MAX_FILE_BYTES}-byte limit",
            file.display()
        ));
    }
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let c: Categories =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    c.validate()
        .map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(c)
}

/// Commit `next` if the record on disk is still at `next.revision` (the one it was made from):
/// the committed record, with its revision bumped. Replaced whole (written beside, renamed).
pub fn commit_to(dir: &Path, next: &Categories) -> Result<Categories, String> {
    next.validate()?;
    let on_disk = load_from(dir)?;
    if on_disk.revision != next.revision {
        return Err(
            "script categories changed in another window: reopen Scripts to see them".into(),
        );
    }
    let mut stamped = next.clone();
    stamped.revision += 1;
    let text = serde_json::to_string_pretty(&stamped).map_err(|e| e.to_string())? + "\n";
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(format!(
            "script categories exceed the {MAX_FILE_BYTES}-byte limit"
        ));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join(FILE);
    let tmp = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &file).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(stamped)
}

/// This process's record ([`crate::prefs::data_dir`]).
pub fn load() -> Result<Categories, String> {
    load_from(&crate::prefs::data_dir())
}

pub fn commit(next: &Categories) -> Result<Categories, String> {
    commit_to(&crate::prefs::data_dir(), next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cats(spec: &[(&str, &[&str])]) -> Categories {
        Categories {
            categories: spec
                .iter()
                .map(|(id, s)| Category {
                    id: (*id).to_owned(),
                    title: id.to_uppercase(),
                    scripts: s.iter().map(|x| (*x).to_owned()).collect(),
                })
                .collect(),
            ..Default::default()
        }
    }

    fn ids(c: &Categories) -> Vec<&str> {
        c.categories.iter().map(|c| c.id.as_str()).collect()
    }

    // Nif Kit scriptCategoryModel `transferReferences`: moving takes only the selected
    // occurrence's membership; adding keeps every membership.
    #[test]
    fn transfers_keep_every_other_membership() {
        let c = cats(&[("a", &["p:x", "p:y"]), ("b", &["p:x"]), ("c", &[])]);
        let moved = c.transfer(&["p:x"], Some("a"), "c", true).unwrap();
        assert_eq!(moved.categories[0].scripts, ["p:y"]);
        assert_eq!(moved.categories[1].scripts, ["p:x"], "b keeps it");
        assert_eq!(moved.categories[2].scripts, ["p:x"]);
        let added = c.transfer(&["p:x", "p:y"], None, "b", false).unwrap();
        assert_eq!(added.categories[1].scripts, ["p:x", "p:y"], "deduplicated");
        assert_eq!(added.memberships("p:x"), 2);
        assert!(c.transfer(&["p:x"], None, "gone", false).is_err());
        assert_eq!(c.remove("a", &["p:x"]).memberships("p:x"), 1);
        assert_eq!(c.uncategorized(["p:x", "p:z"]), ["p:z"]);
    }

    // Nif Kit `reorderCategories`.
    #[test]
    fn categories_reorder_and_shift() {
        let c = cats(&[("a", &[]), ("b", &[]), ("c", &[]), ("d", &[])]);
        assert_eq!(
            ids(&c.reorder(&["a", "c"], "d", true)),
            ["b", "d", "a", "c"]
        );
        assert_eq!(ids(&c.reorder(&["d"], "a", false)), ["d", "a", "b", "c"]);
        assert_eq!(ids(&c.reorder(&["a"], "a", true)), ["a", "b", "c", "d"]);
        assert_eq!(ids(&c.shift("a", 1)), ["b", "a", "c", "d"]);
        assert_eq!(ids(&c.shift("d", 1)), ["a", "b", "c", "d"]);
        assert_eq!(ids(&c.shift("c", -2)), ["c", "a", "b", "d"]);
        assert_eq!(ids(&c.delete(&["b", "c"])), ["a", "d"]);
    }

    #[test]
    fn categories_are_created_seeded_once_and_bounded() {
        let (c, id) = Categories::default().create("  Build ").unwrap();
        assert_eq!(c.categories[0].title, "Build");
        assert_eq!(id, "cat-1");
        assert!(c.create("   ").is_err(), "a title is required");
        assert!(c.rename(&id, &"x".repeat(MAX_TITLE + 1)).is_err());
        let groups = vec![("PatchWork".to_owned(), vec!["patchwork:rebuild".to_owned()])];
        let seeded = c.seed(&groups, true).unwrap();
        assert_eq!(seeded.categories.len(), 2);
        assert!(seeded.initialized);
        assert_eq!(
            seeded.seed(&groups, false).unwrap(),
            seeded,
            "already there"
        );
        let gone = seeded.delete(&["cat-2"]);
        assert_eq!(gone.seed(&groups, true).unwrap(), gone, "never reappears");
        let mut big = Categories::default();
        for i in 0..=MAX_CATEGORIES {
            big.categories.push(Category {
                id: format!("cat-{i}"),
                title: "t".into(),
                scripts: vec![],
            });
        }
        assert!(big.validate().is_err());
        assert!(!valid_reference("no-colon"));
        assert!(!valid_reference("a: b"));
        assert!(valid_reference("patchwork:rebuild"));
    }

    // Nif Kit: writes compare the committed revision; malformed records are reported, not
    // replaced.
    #[test]
    fn commits_compare_revisions_and_keep_malformed_records() {
        let dir = std::env::temp_dir().join(format!("pw-scripts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let start = load_from(&dir).unwrap();
        let (one, _) = start.create("One").unwrap();
        let committed = commit_to(&dir, &one).unwrap();
        assert_eq!(committed.revision, 1);
        let stale = commit_to(&dir, &one);
        let back = load_from(&dir).unwrap();
        std::fs::write(dir.join(FILE), "{broken").unwrap();
        let broken = load_from(&dir);
        let refused = commit_to(&dir, &back);
        let kept = std::fs::read_to_string(dir.join(FILE)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(stale.unwrap_err().contains("another window"));
        assert_eq!(back, committed);
        assert!(broken.is_err());
        assert!(refused.is_err());
        assert_eq!(kept, "{broken", "a malformed record is never replaced");
    }
}
